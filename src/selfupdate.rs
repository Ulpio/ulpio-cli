//! Auto-atualização: `ulpio update` também troca o próprio `ulpio.exe` pelo último release do GitHub.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::version::compare;

pub const RELEASES_API: &str = "https://api.github.com/repos/Ulpio/ulpio-cli/releases/latest";

const EXE_ASSET: &str = "ulpio.exe";
const SHA_ASSET: &str = "ulpio.exe.sha256";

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
        .with_context(|| format!("consultando {api}"))?
        .json()
        .await
        .context("resposta inválida da API de releases")?;
    let url_of = |name: &str| r.assets.iter().find(|a| a.name == name).map(|a| a.browser_download_url.clone());
    let (Some(exe_url), Some(sha_url)) = (url_of(EXE_ASSET), url_of(SHA_ASSET)) else {
        bail!("release sem os arquivos ulpio.exe/ulpio.exe.sha256");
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
    let sha_text = client
        .get(&release.sha_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .context("baixando ulpio.exe.sha256")?
        .text()
        .await
        .context("lendo ulpio.exe.sha256")?;
    let expected = sha_text.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("ulpio.exe.sha256 inválido");
    }

    let mut resp = client
        .get(&release.exe_url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .context("baixando ulpio.exe")?;
    let mut file = tokio::fs::File::create(new).await.with_context(|| format!("criando {}", new.display()))?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = resp.chunk().await.context("baixando ulpio.exe")? {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    if hex::encode(hasher.finalize()) != expected {
        bail!("SHA256 do ulpio.exe baixado não confere");
    }

    // O Windows deixa renomear um .exe em execução, mas não apagá-lo: o `.old` some no próximo comando.
    let old = sibling(exe, ".old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).with_context(|| format!("renomeando {}", exe.display()))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e).with_context(|| format!("instalando {}", exe.display()));
    }
    Ok(())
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
