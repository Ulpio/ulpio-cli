//! Taps: repositórios de terceiros com receitas (manifests singleton do winget em `packages\`).
//! O zip baixado é validado e compilado para `catalog\taps\<usuário>+<repositório>.json`, que o
//! [`Catalog`](crate::catalog::index::Catalog) consulta depois do índice do winget.

use crate::{tr, ts};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::catalog::index::{REFRESH_BACKOFF, is_recent};
use crate::catalog::manifest::parse_manifest;
use crate::installed::{normalize_name, normalize_publisher};
use crate::paths::{Paths, safe_segment};
use crate::select::build_job;
use crate::version;

const MAX_ZIP: usize = 32 * 1024 * 1024;
const MAX_RECIPES: usize = 5000;
const MAX_RECIPE: u64 = 1024 * 1024;

/// Uma receita aceita: os campos de busca e de detecção, e o manifest como veio.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Recipe {
    pub id: String,
    pub name: String,
    pub version: String,
    pub moniker: Option<String>,
    /// Tags e comandos, em minúsculas (só para a busca).
    pub keywords: Vec<String>,
    pub product_codes: Vec<String>,
    pub pfns: Vec<String>,
    /// Nome e editor normalizados, como em `norm_names2` e `norm_publishers2` do índice.
    pub apps: Vec<(String, String)>,
    pub arp_versions: Vec<String>,
    pub yaml: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tap {
    /// `usuário/repositório`.
    pub name: String,
    pub url: String,
    /// Ordem em que foi adicionada: entre taps com o mesmo ID, vale a primeira.
    pub order: u32,
    pub recipes: Vec<Recipe>,
}

impl Tap {
    /// Os IDs da tap, sem repetir versões.
    pub fn ids(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self.recipes.iter().map(|r| r.id.as_str()).collect();
        ids.sort_by_key(|i| i.to_lowercase());
        ids.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        ids
    }
}

/// `usuário/repositório`, só com caracteres que o GitHub aceita.
pub fn valid_name(name: &str) -> bool {
    let ok = |s: &str| safe_segment(s).is_ok() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    matches!(name.split_once('/'), Some((user, repo)) if ok(user) && ok(repo))
}

pub fn default_url(name: &str) -> String {
    format!("https://codeload.github.com/{name}/zip/HEAD")
}

/// `https`, ou `http` nesta máquina (para testar uma tap antes de publicar).
pub fn allowed_url(url: &str) -> bool {
    match reqwest::Url::parse(url) {
        Ok(u) => u.scheme() == "https" || (u.scheme() == "http" && u.host_str() == Some("127.0.0.1")),
        Err(_) => false,
    }
}

/// Cliente para baixar taps. O zip não tem hash que o proteja: cada redirecionamento passa pela
/// mesma regra do endereço, e um endereço da internet não leva a um `http` desta máquina.
fn client() -> Result<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        let local = attempt.previous().first().is_some_and(|u| u.scheme() == "http");
        if !(attempt.url().scheme() == "https" || (local && allowed_url(attempt.url().as_str()))) {
            attempt.error(ts!("redirecionamento para um endereço que não é https", "redirect to an address that is not https"))
        } else if attempt.previous().len() >= 10 {
            attempt.error(ts!("redirecionamentos demais", "too many redirects"))
        } else {
            attempt.follow()
        }
    });
    Ok(reqwest::Client::builder()
        .user_agent(concat!("ulpio/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .redirect(policy)
        .build()?)
}

/// Caractere que muda o que o terminal mostra (escape, quebra de linha, inversão de direção).
fn is_hidden(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Texto de uma tap para mostrar no terminal.
fn visible(s: &str) -> String {
    s.chars().map(|c| if is_hidden(c) { '?' } else { c }).collect()
}

fn file_of(paths: &Paths, name: &str) -> PathBuf {
    paths.taps_dir().join(format!("{}.json", name.to_lowercase().replace('/', "+")))
}

/// As taps gravadas em `dir`, na ordem em que foram adicionadas. Uma ilegível fica de fora.
pub fn load_dir(dir: &Path) -> Vec<Tap> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut taps: Vec<Tap> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .filter_map(|p| serde_json::from_slice(&std::fs::read(p).ok()?).ok())
        .collect();
    taps.sort_by_key(|t| t.order);
    taps
}

pub fn load(paths: &Paths, name: &str) -> Option<Tap> {
    serde_json::from_slice(&std::fs::read(file_of(paths, name)).ok()?).ok()
}

pub fn save(paths: &Paths, tap: &Tap) -> Result<()> {
    crate::state::atomic_write(&file_of(paths, &tap.name), &serde_json::to_string(tap)?)
}

/// `false`: a tap não existia.
pub fn delete(paths: &Paths, name: &str) -> Result<bool> {
    let file = file_of(paths, name);
    let _ = std::fs::remove_file(file.with_extension("failed"));
    match std::fs::remove_file(&file) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).with_context(|| tr!("apagando {}", "deleting {}", file.display())),
    }
}

fn recipes_of(paths: &Paths, tap: &str, id: &str) -> Result<Vec<Recipe>> {
    let t = load(paths, tap).with_context(|| tr!("a tap {tap} não está adicionada", "the tap {tap} is not added"))?;
    Ok(t.recipes.into_iter().filter(|r| r.id.eq_ignore_ascii_case(id)).collect())
}

/// O manifest de `id` na versão pedida.
pub fn manifest_of(paths: &Paths, tap: &str, id: &str, version: &str) -> Result<String> {
    let recipes = recipes_of(paths, tap, id)?;
    match recipes.iter().find(|r| r.version.eq_ignore_ascii_case(version)) {
        Some(r) => Ok(r.yaml.clone()),
        None => bail!(tr!("a versão {version} não existe na tap {tap}; tem: {}", "version {version} is not in the tap {tap}; available: {}", newest_first(&recipes).join(", "))),
    }
}

pub fn versions_of(paths: &Paths, tap: &str, id: &str) -> Result<Vec<String>> {
    Ok(newest_first(&recipes_of(paths, tap, id)?))
}

fn newest_first(recipes: &[Recipe]) -> Vec<String> {
    let mut v: Vec<String> = recipes.iter().map(|r| r.version.clone()).collect();
    v.sort_by(|a, b| version::compare(b, a));
    v
}

/// Campos que só as taps usam, lidos à parte do [`Manifest`](crate::catalog::manifest::Manifest).
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Extra {
    package_name: Option<String>,
    publisher: Option<String>,
    moniker: Option<String>,
    manifest_type: Option<String>,
    tags: Option<Vec<String>>,
    commands: Option<Vec<String>>,
    product_code: Option<String>,
    package_family_name: Option<String>,
    apps_and_features_entries: Option<Vec<ExtraApp>>,
    installers: Option<Vec<ExtraInstaller>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ExtraInstaller {
    installer_url: Option<String>,
    commands: Option<Vec<String>>,
    product_code: Option<String>,
    package_family_name: Option<String>,
    apps_and_features_entries: Option<Vec<ExtraApp>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ExtraApp {
    display_name: Option<String>,
    publisher: Option<String>,
    product_code: Option<String>,
}

/// Minúsculas, em ordem e sem repetições.
fn lower_set<'a>(items: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut v: Vec<String> = items.map(|s| s.to_lowercase()).collect();
    v.sort();
    v.dedup();
    v
}

fn valid_id(id: &str) -> bool {
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'));
    id.len() <= 128 && id.contains('.') && id.split('.').all(ok) && safe_segment(id).is_ok()
}

/// Valida uma receita. O erro diz a quem publica o que corrigir.
pub fn parse_recipe(yaml: &str) -> Result<Recipe> {
    let m = parse_manifest(yaml)?;
    let x: Extra = crate::yaml::from_str(yaml).context(ts!("manifest inválido", "invalid manifest"))?;
    if let Some(t) = x.manifest_type.as_deref().filter(|t| !t.eq_ignore_ascii_case("singleton")) {
        bail!(tr!("ManifestType {t}: use um manifest singleton, com tudo num arquivo só", "ManifestType {t}: use a singleton manifest, with everything in one file"));
    }
    let id = m.package_identifier.clone();
    if !valid_id(&id) {
        bail!(tr!("PackageIdentifier inválido: {id:?} (use Editor.Pacote)", "invalid PackageIdentifier: {id:?} (use Publisher.Package)"));
    }
    let version = m.package_version.clone();
    if safe_segment(&version).is_err() {
        bail!(tr!("PackageVersion inválido: {version:?}", "invalid PackageVersion: {version:?}"));
    }
    let Some(name) = x.package_name.clone().filter(|n| !n.trim().is_empty()) else { bail!(tr!("falta PackageName", "PackageName is missing")) };
    let shown = [Some(&name), x.publisher.as_ref(), x.moniker.as_ref()];
    if shown.into_iter().flatten().any(|s| s.chars().any(is_hidden)) {
        bail!(tr!("PackageName, Publisher e Moniker não podem ter caracteres invisíveis ou de controle", "PackageName, Publisher and Moniker cannot have invisible or control characters"));
    }
    let extra: &[ExtraInstaller] = x.installers.as_deref().unwrap_or_default();
    for url in extra.iter().filter_map(|i| i.installer_url.as_deref()) {
        if !allowed_url(url) {
            bail!(tr!("InstallerUrl precisa ser https: {url}", "InstallerUrl must be https: {url}"));
        }
    }
    let installers = m.effective_installers();
    if installers.is_empty() {
        bail!(tr!("nenhum instalador utilizável ({})", "no usable installer ({})", m.skipped_installers().join("; ")));
    }
    // O winget não conhece o ID: sem fallback, ao menos um instalador tem de ser suportado.
    let errors: Vec<String> = installers.iter().filter_map(|i| build_job(&m, i).err()).map(|e| e.to_string()).collect();
    if errors.len() == installers.len() {
        bail!(tr!("nenhum instalador suportado: {}", "no supported installer: {}", errors[0]));
    }

    let publisher = x.publisher.clone().unwrap_or_default();
    let entries = || {
        x.apps_and_features_entries.iter().flatten().chain(extra.iter().flat_map(|i| i.apps_and_features_entries.iter().flatten()))
    };
    let mut apps = vec![(normalize_name(&name), normalize_publisher(&publisher))];
    apps.extend(entries().map(|a| {
        let n = a.display_name.as_deref().unwrap_or(&name);
        (normalize_name(n), normalize_publisher(a.publisher.as_deref().unwrap_or(&publisher)))
    }));
    apps.retain(|(n, p)| !n.is_empty() && !p.is_empty());
    apps.sort();
    apps.dedup();
    let commands = x.commands.iter().chain(extra.iter().filter_map(|i| i.commands.as_ref())).flatten();
    Ok(Recipe {
        keywords: lower_set(x.tags.iter().flatten().chain(commands)),
        product_codes: lower_set(
            x.product_code
                .iter()
                .chain(extra.iter().filter_map(|i| i.product_code.as_ref()))
                .chain(entries().filter_map(|a| a.product_code.as_ref())),
        ),
        pfns: lower_set(x.package_family_name.iter().chain(extra.iter().filter_map(|i| i.package_family_name.as_ref()))),
        id,
        name,
        version,
        moniker: x.moniker.clone(),
        apps,
        arp_versions: m.arp_display_versions(),
        yaml: yaml.to_string(),
    })
}

/// Receitas aceitas e `(arquivo, motivo)` das recusadas.
pub type Compiled = (Vec<Recipe>, Vec<(String, String)>);

fn add(file: String, yaml: Result<String>, out: &mut Compiled) {
    let file = visible(&file);
    let same = |a: &Recipe, b: &Recipe| a.id.eq_ignore_ascii_case(&b.id) && a.version.eq_ignore_ascii_case(&b.version);
    match yaml.and_then(|y| parse_recipe(&y)) {
        Ok(r) if out.0.iter().any(|o| same(o, &r)) => {
            out.1.push((file, tr!("{} {} já está em outro arquivo", "{} {} is already in another file", r.id, r.version)));
        }
        Ok(r) => out.0.push(r),
        Err(e) => out.1.push((file, visible(&format!("{e:#}")))),
    }
}

fn read_limited(r: impl Read) -> Result<String> {
    let mut s = String::new();
    r.take(MAX_RECIPE + 1).read_to_string(&mut s).context(ts!("não é um texto UTF-8", "is not UTF-8 text"))?;
    if s.len() as u64 > MAX_RECIPE {
        bail!(tr!("maior que 1 MB", "larger than 1 MB"));
    }
    Ok(s)
}

/// `packages/**/*.yaml`, na raiz do zip ou dentro da pasta única que o GitHub cria. O
/// `Compress-Archive` do PowerShell 5.1 separa as pastas com `\`.
fn is_recipe(name: &str) -> bool {
    let parts: Vec<&str> = name.split(['/', '\\']).collect();
    let at = parts.iter().take(2).position(|p| *p == "packages");
    let file = parts.last().copied().unwrap_or_default().to_ascii_lowercase();
    at.is_some_and(|i| i + 1 < parts.len()) && (file.ends_with(".yaml") || file.ends_with(".yml"))
}

pub fn compile_zip(bytes: &[u8]) -> Result<Compiled> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).context(ts!("a tap não é um ZIP válido", "the tap is not a valid ZIP"))?;
    let mut names: Vec<String> = zip.file_names().flatten().filter(|n| is_recipe(n)).map(|n| n.into_owned()).collect();
    names.sort();
    if names.len() > MAX_RECIPES {
        bail!(tr!("a tap tem mais de {MAX_RECIPES} receitas", "the tap has more than {MAX_RECIPES} recipes"));
    }
    let mut out = Compiled::default();
    for n in names {
        let text = zip.by_name(&n).map_err(anyhow::Error::from).and_then(read_limited);
        add(n, text, &mut out);
    }
    Ok(out)
}

/// As receitas de uma pasta local, com as mesmas regras do zip.
pub fn compile_dir(dir: &Path) -> Result<Compiled> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            if e.file_type()?.is_dir() {
                walk(&e.path(), out)?;
            } else {
                out.push(e.path());
            }
        }
        Ok(())
    }
    let root = dir.join("packages");
    let mut files = Vec::new();
    walk(&root, &mut files).with_context(|| tr!("lendo {}", "reading {}", root.display()))?;
    files.sort();
    let mut out = Compiled::default();
    for f in files {
        let rel = f.strip_prefix(dir).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        if is_recipe(&rel) {
            add(rel, std::fs::File::open(&f).map_err(anyhow::Error::from).and_then(read_limited), &mut out);
        }
    }
    Ok(out)
}

pub async fn download(url: &str) -> Result<Compiled> {
    if !allowed_url(url) {
        bail!(tr!("a tap precisa ser https: {url}", "the tap must be https: {url}"));
    }
    let (recipes, bad) = compile_zip(&crate::net::get_bytes_up_to(&client()?, url, MAX_ZIP).await?)?;
    if recipes.is_empty() {
        match bad.first() {
            Some((f, why)) => bail!(tr!("nenhuma receita válida; {f}: {why}", "no valid recipe; {f}: {why}")),
            None => bail!(tr!("nenhuma receita em packages/", "no recipes in packages/")),
        }
    }
    Ok((recipes, bad))
}

/// Renova as taps mais velhas que `max_age`. Falhou: vale a cópia local, com aviso, e a próxima
/// tentativa automática espera [`REFRESH_BACKOFF`].
pub async fn refresh(paths: &Paths, max_age: Duration) {
    for tap in load_dir(&paths.taps_dir()) {
        let file = file_of(paths, &tap.name);
        let failed = file.with_extension("failed");
        if !max_age.is_zero() && (is_recent(&file, max_age) || is_recent(&failed, REFRESH_BACKOFF)) {
            continue;
        }
        let r = match download(&tap.url).await {
            // Durante o download, outro ulpio pode ter removido a tap ou trocado o endereço dela.
            Ok((recipes, _)) => match load(paths, &tap.name) {
                Some(now) if now.url == tap.url => save(paths, &Tap { recipes, ..now }),
                _ => continue,
            },
            Err(e) => Err(e),
        };
        match r {
            Ok(()) => {
                let _ = std::fs::remove_file(&failed);
            }
            Err(e) => {
                eprintln!("{}", tr!("aviso: não foi possível atualizar a tap {} ({e:#}); usando a cópia local", "warning: could not update the tap {} ({e:#}); using the local copy", tap.name));
                let _ = std::fs::write(&failed, b"");
            }
        }
    }
}
