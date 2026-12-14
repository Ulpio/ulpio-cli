//! Auto-atualização: `ulpio update` também troca o próprio `ulpio.exe` pelo último release do GitHub.
//!
//! A troca vem antes dos pacotes, e quem os atualiza já é a versão nova: uma correção no `update`
//! vale para a execução que a baixou.

use crate::{tr, ts};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::commands::restore::list_client;
use crate::history::Action;
use crate::paths::Paths;
use crate::ui::Ui;
use crate::version::compare;

pub const RELEASES_API: &str = "https://api.github.com/repos/Ulpio/ulpio-cli/releases/latest";

const EXE_ASSET: &str = "ulpio.exe";
const SHA_ASSET: &str = "ulpio.exe.sha256";

/// O Ulpio no catálogo do winget.
pub const PACKAGE_ID: &str = "Ulpio.Ulpio";

/// `name` é o próprio Ulpio. Ele nunca é tratado como pacote: quem o atualiza é [`before_update`]
/// (ou o winget), e o comando `ulpio` é reservado.
pub fn is_ulpio(name: &str) -> bool {
    name.eq_ignore_ascii_case("ulpio") || name.eq_ignore_ascii_case(PACKAGE_ID)
}

/// Linha dos pulados quando o próprio Ulpio é pedido como pacote.
pub fn skipped_line() -> String {
    tr!("{PACKAGE_ID}: é o próprio Ulpio; para atualizá-lo, rode {}", "{PACKAGE_ID}: that is Ulpio itself; to update it, run {}", update_command())
}

fn update_command() -> &'static str {
    if Paths::self_from_winget() { "winget upgrade Ulpio.Ulpio" } else { "ulpio update" }
}

/// Endereço da API de releases: `ULPIO_RELEASES_URL` se definida, senão `RELEASES_API`.
pub fn releases_url() -> String {
    match std::env::var("ULPIO_RELEASES_URL") {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => RELEASES_API.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Versão sem o `v` da tag.
    pub version: String,
    pub exe_url: String,
    pub sha_url: String,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
}

pub async fn fetch_latest(client: &reqwest::Client, api: &str) -> Result<Release> {
    let r: ApiRelease = client
        .get(api)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .with_context(|| tr!("consultando {api}", "querying {api}"))?
        .json()
        .await
        .context(ts!("resposta inválida da API de releases", "invalid answer from the releases API"))?;
    let url_of = |name: &str| r.assets.iter().find(|a| a.name == name).map(|a| a.browser_download_url.clone());
    let (Some(exe_url), Some(sha_url)) = (url_of(EXE_ASSET), url_of(SHA_ASSET)) else {
        bail!(tr!("release sem os arquivos ulpio.exe/ulpio.exe.sha256", "release without the files ulpio.exe/ulpio.exe.sha256"));
    };
    let version = r.tag_name.strip_prefix('v').unwrap_or(&r.tag_name).to_string();
    Ok(Release { version, exe_url, sha_url })
}

fn sibling(exe: &Path, ext: &str) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(ext);
    exe.with_file_name(name)
}

/// Baixa o release para `<exe>.new`, confere o SHA256 e troca os executáveis. `Ok(None)` se o
/// release não é mais novo que `current`.
pub async fn self_update(
    client: &reqwest::Client,
    release: &Release,
    current: &str,
    exe: &Path,
) -> Result<Option<String>> {
    if compare(&release.version, current) != Ordering::Greater {
        return Ok(None);
    }
    let new = sibling(exe, ".new");
    let result = download_and_swap(client, release, exe, &new).await;
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result?;
    Ok(Some(release.version.clone()))
}

async fn download_and_swap(client: &reqwest::Client, release: &Release, exe: &Path, new: &Path) -> Result<()> {
    let sha_text = crate::net::get_bytes(client, &release.sha_url).await?;
    let sha_text = String::from_utf8_lossy(&sha_text);
    let expected = sha_text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!(tr!("ulpio.exe.sha256 inválido", "invalid ulpio.exe.sha256"));
    }

    let mut resp = crate::net::retry(|| async { client.get(&release.exe_url).send().await?.error_for_status() })
        .await
        .map_err(|e| crate::net::explain(&e, &release.exe_url))?;
    let mut file = tokio::fs::File::create(new).await.with_context(|| tr!("criando {}", "creating {}", new.display()))?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = resp.chunk().await.context(ts!("baixando ulpio.exe", "downloading ulpio.exe"))? {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    if hex::encode(hasher.finalize()) != expected {
        bail!(tr!("SHA256 do ulpio.exe baixado não confere", "the SHA256 of the downloaded ulpio.exe does not match"));
    }

    // O Windows deixa renomear um .exe em execução, mas não apagá-lo: o `.old` some no próximo comando.
    let old = sibling(exe, ".old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).with_context(|| tr!("renomeando {}", "renaming {}", exe.display()))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e).with_context(|| tr!("instalando {}", "installing {}", exe.display()));
    }
    Ok(())
}

const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Presente no processo que [`rerun`] abre: ele não procura versão nova outra vez. Sem isso, um
/// release com a tag diferente da versão do exe faria o ulpio se atualizar sem parar.
const UPDATED_VAR: &str = "ULPIO_SELF_UPDATED";

/// Diz se este processo veio de [`rerun`] e apaga a marca, para os instaladores não a herdarem.
/// Chame no começo do `main`.
pub fn take_updated_mark() -> bool {
    let marked = std::env::var_os(UPDATED_VAR).is_some();
    if marked {
        // SAFETY: o `main` chama antes de criar qualquer thread.
        unsafe { std::env::remove_var(UPDATED_VAR) };
    }
    marked
}

/// Atualiza o ulpio.exe (só a cópia instalada em `bin\`) e devolve o caminho dele se foi trocado.
/// Com `dry_run`, ou se quem cuida do exe é o winget, só avisa que há versão nova. Falha vira aviso: os pacotes não dependem disso.
pub async fn before_update(paths: &Paths, dry_run: bool, ui: &dyn Ui) -> Option<PathBuf> {
    let exe = paths.self_exe_in_bin();
    if exe.is_none() && !Paths::self_from_winget() {
        return None;
    }
    match check_and_update(paths, exe.as_deref(), dry_run, ui).await {
        // Sem o prefixo `\\?\` do caminho canônico, que o processo novo herdaria como o dele.
        Ok(updated) => exe.filter(|_| updated).map(|e| paths.bin_dir().join(e.file_name().unwrap_or_default())),
        Err(e) => {
            ui.line(&tr!("aviso: não foi possível verificar/atualizar o ulpio: {e:#}", "warning: could not check for or install an ulpio update: {e:#}"));
            None
        }
    }
}

/// `exe`: a cópia a trocar; `None` se ela é do winget.
async fn check_and_update(paths: &Paths, exe: Option<&Path>, dry_run: bool, ui: &dyn Ui) -> Result<bool> {
    let client = list_client()?;
    let release = tokio::time::timeout(CHECK_TIMEOUT, fetch_latest(&client, &releases_url()))
        .await
        .map_err(|_| anyhow::anyhow!(tr!("tempo esgotado consultando os releases", "timed out querying the releases")))??;
    let current = env!("CARGO_PKG_VERSION");
    let Some(exe) = exe.filter(|_| !dry_run) else {
        if compare(&release.version, current) == Ordering::Greater {
            // O catálogo do winget pode receber a versão dias depois do GitHub.
            let how = if exe.is_none() { ts!("; quando chegar ao winget: winget upgrade Ulpio.Ulpio", "; once it reaches winget: winget upgrade Ulpio.Ulpio") } else { "" };
            ui.line(&tr!(":: ulpio {current} → {} disponível{how}", ":: ulpio {current} → {} available{how}", release.version));
        }
        return Ok(false);
    };
    let updated = self_update(&client, &release, current, exe).await?;
    if let Some(new) = &updated {
        ui.line(&tr!(":: ulpio atualizado: {current} → {new}", ":: ulpio updated: {current} → {new}"));
        crate::history::record(paths, ui, Action::Update, "ulpio", Some(current), Some(new));
    }
    Ok(updated.is_some())
}

/// Roda de novo o comando atual com o `exe` já trocado e devolve o código de saída dele. Solte
/// antes a trava de estado: quem altera os pacotes é o processo novo.
pub fn rerun(exe: &Path) -> Result<i32> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(std::env::args_os().skip(1)).env(UPDATED_VAR, "1");
    crate::shim::run_waiting(cmd)
        .with_context(|| tr!("o ulpio foi atualizado, mas não foi possível abrir {}; rode o comando de novo", "ulpio was updated, but {} could not be opened; run the command again", exe.display()))
}

/// Apaga o `<exe>.old` que sobrou de uma auto-atualização e os `<exe>.old.<id>` que o
/// install.ps1 cria quando o `.old` está travado por um ulpio antigo ainda rodando.
pub fn cleanup_old(exe: &Path) {
    let _ = std::fs::remove_file(sibling(exe, ".old"));
    let (Some(dir), Some(name)) = (exe.parent(), exe.file_name()) else { return };
    let prefix = format!("{}.old.", name.to_string_lossy()).to_lowercase();
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().to_lowercase().starts_with(&prefix) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}
