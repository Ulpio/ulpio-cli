//! Manifests do winget: busca (`versionData` → `rP`), verificação de SHA256, cache e parse.

use crate::{tr, ts};
use std::path::{Component, Path};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use super::CatalogSource;
use super::index::CatalogPackage;
use super::mszip;
use crate::paths::Paths;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionEntry {
    pub version: String,
    pub rel_path: String,
    pub sha256: [u8; 32],
    /// Pacote de tap: o manifest já está aqui, sem nada a baixar.
    pub yaml: Option<String>,
}

#[derive(Deserialize)]
struct VersionData {
    #[serde(rename = "vD", default)]
    entries: Vec<RawEntry>,
}

#[derive(Deserialize)]
struct RawEntry {
    v: String,
    #[serde(rename = "rP")]
    rp: String,
    #[serde(rename = "s256H")]
    s256h: String,
}

/// Baixa e decodifica o `versionData` (sem cache; é pequeno) e devolve a entrada de `pkg.latest_version`.
pub async fn fetch_version_entry(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    pkg: &CatalogPackage,
) -> Result<VersionEntry> {
    if let Some(tap) = &pkg.tap {
        let yaml = crate::taps::manifest_of(paths, tap, &pkg.id, &pkg.latest_version)?;
        return Ok(VersionEntry { version: pkg.latest_version.clone(), rel_path: String::new(), sha256: [0; 32], yaml: Some(yaml) });
    }
    find_entry(&fetch_version_data(client, src, pkg).await?, pkg)
}

/// Todas as versões do pacote no catálogo, da mais nova para a mais antiga.
pub async fn fetch_versions(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    pkg: &CatalogPackage,
) -> Result<Vec<String>> {
    if let Some(tap) = &pkg.tap {
        return crate::taps::versions_of(paths, tap, &pkg.id);
    }
    Ok(newest_first(&parse_version_data(&fetch_version_data(client, src, pkg).await?)?))
}

fn newest_first(vd: &VersionData) -> Vec<String> {
    let mut v: Vec<String> = vd.entries.iter().map(|e| e.v.clone()).collect();
    v.sort_by(|a, b| crate::version::compare(b, a));
    v
}

async fn fetch_version_data(client: &reqwest::Client, src: &CatalogSource, pkg: &CatalogPackage) -> Result<Vec<u8>> {
    let url = pkg.version_data_url(&src.base_url);
    let bytes = crate::net::get_bytes(client, &url).await?;
    // `packages.hash` do índice é o SHA256 do arquivo versionData bruto.
    let got = Sha256::digest(&bytes);
    if got.as_slice() != pkg.hash {
        bail!(tr!("SHA256 do versionData diverge do índice: esperado {}, obtido {}", "versionData SHA256 does not match the index: expected {}, got {}",
            hex::encode(pkg.hash),
            hex::encode(got)
        ));
    }
    mszip::decompress(&bytes).with_context(|| tr!("decodificando {url}", "decoding {url}"))
}

fn parse_version_data(yaml: &[u8]) -> Result<VersionData> {
    std::str::from_utf8(yaml).map_err(Into::into).and_then(crate::yaml::from_str).context(ts!("versionData inválido", "invalid versionData"))
}

fn find_entry(yaml: &[u8], pkg: &CatalogPackage) -> Result<VersionEntry> {
    let vd = parse_version_data(yaml)?;
    let Some(i) = vd.entries.iter().position(|e| e.v.eq_ignore_ascii_case(&pkg.latest_version)) else {
        let mut known = newest_first(&vd);
        known.truncate(5);
        bail!(tr!("a versão {} não existe no catálogo; as mais novas: {}", "version {} is not in the catalog; the newest ones: {}", pkg.latest_version, known.join(", ")));
    };
    let e = vd.entries.into_iter().nth(i).expect("posição achada acima");
    Ok(VersionEntry { version: e.v, rel_path: e.rp, sha256: parse_sha(&e.s256h).context(ts!("s256H inválido", "invalid s256H"))?, yaml: None })
}

/// Baixa o manifest (`{base}/{rel_path}`), confere o SHA256 e guarda em `manifest_cache()/{rel_path}`.
/// Um arquivo em cache com SHA256 correto é reusado sem rede; com SHA divergente é ignorado.
/// Em divergência de hash nada é gravado no cache.
pub async fn fetch_manifest(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    e: &VersionEntry,
) -> Result<Manifest> {
    if let Some(yaml) = &e.yaml {
        return parse_manifest(yaml);
    }
    check_rel_path(&e.rel_path)?;
    let cached = paths.manifest_cache().join(&e.rel_path);
    if let Ok(bytes) = std::fs::read(&cached)
        && Sha256::digest(&bytes).as_slice() == e.sha256
    {
        return parse_bytes(&bytes);
    }
    let url = format!("{}/{}", src.base_url.trim_end_matches('/'), e.rel_path);
    let bytes = crate::net::get_bytes(client, &url).await?;
    let got = Sha256::digest(&bytes);
    if got.as_slice() != e.sha256 {
        bail!(tr!("SHA256 do manifest diverge: esperado {}, obtido {}", "manifest SHA256 mismatch: expected {}, got {}", hex::encode(e.sha256), hex::encode(got)));
    }
    let m = parse_bytes(&bytes)?;
    // O cache é só atalho: falhar ao gravá-lo (antivírus, disco, outro processo) não derruba o pacote.
    let _ = write_cache(&cached, &bytes);
    Ok(m)
}

fn write_cache(cached: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = cached.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = crate::state::unique_tmp(cached);
    let r = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, cached));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// `rP` vem da rede: só aceita caminhos relativos sem `..`, para não escapar do cache.
fn check_rel_path(p: &str) -> Result<()> {
    let ok = !p.is_empty() && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)));
    if !ok || p.contains('\\') || p.contains(':') {
        bail!(tr!("caminho de manifest inválido: {p}", "invalid manifest path: {p}"));
    }
    Ok(())
}

fn parse_sha(s: &str) -> Result<[u8; 32]> {
    let v = hex::decode(s.trim()).context(ts!("hex inválido", "invalid hex"))?;
    v.try_into().map_err(|_| anyhow::anyhow!(tr!("SHA256 deve ter 32 bytes", "SHA256 must be 32 bytes long")))
}

fn parse_bytes(b: &[u8]) -> Result<Manifest> {
    parse_manifest(std::str::from_utf8(b).context(ts!("manifest não é UTF-8", "the manifest is not UTF-8"))?)
}

pub fn parse_manifest(yaml: &str) -> Result<Manifest> {
    crate::yaml::from_str(yaml).context(ts!("manifest inválido", "invalid manifest"))
}

// ---------------------------------------------------------------------------------------------
// Tipos
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallerType {
    Msi,
    Wix,
    Burn,
    Inno,
    Nullsoft,
    Exe,
    Msix,
    Appx,
    Zip,
    Portable,
    Pwa,
    Font,
    /// Tipo não reconhecido; a seleção o trata como não suportado.
    Unknown(String),
}

impl<'de> Deserialize<'de> for InstallerType {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Ok(match s.to_ascii_lowercase().as_str() {
            "msi" => Self::Msi,
            "wix" => Self::Wix,
            "burn" => Self::Burn,
            "inno" => Self::Inno,
            "nullsoft" => Self::Nullsoft,
            "exe" => Self::Exe,
            "msix" => Self::Msix,
            "appx" => Self::Appx,
            "zip" => Self::Zip,
            "portable" => Self::Portable,
            "pwa" => Self::Pwa,
            "font" => Self::Font,
            _ => Self::Unknown(s),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Arch {
    X86,
    X64,
    Arm,
    Arm64,
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    User,
    Machine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Elevation {
    ElevationRequired,
    ElevationProhibited,
    ElevatesSelf,
}

/// Valor desconhecido/ inválido vira `None` em vez de derrubar o parse do manifest inteiro.
fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

impl Arch {
    fn parse(s: &str) -> Option<Arch> {
        Some(match s.to_ascii_lowercase().as_str() {
            "x86" => Arch::X86,
            "x64" => Arch::X64,
            "arm" => Arch::Arm,
            "arm64" => Arch::Arm64,
            "neutral" => Arch::Neutral,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct InstallerSwitches {
    pub silent: Option<String>,
    pub silent_with_progress: Option<String>,
    pub custom: Option<String>,
    pub upgrade: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct NestedFile {
    pub relative_file_path: String,
    pub portable_command_alias: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AppsAndFeaturesEntry {
    pub display_version: Option<String>,
    /// Tipo da entrada registrada, quando difere do instalador (um exe que embrulha um MSI).
    #[serde(default, deserialize_with = "lenient")]
    pub installer_type: Option<InstallerType>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct InstallationMetadata {
    pub default_install_location: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Installer {
    pub installation_metadata: Option<InstallationMetadata>,
    pub apps_and_features_entries: Option<Vec<AppsAndFeaturesEntry>>,
    #[serde(default)]
    pub architecture: Option<String>,
    pub installer_type: Option<InstallerType>,
    pub nested_installer_type: Option<InstallerType>,
    pub nested_installer_files: Option<Vec<NestedFile>>,
    #[serde(default, deserialize_with = "lenient")]
    pub scope: Option<Scope>,
    pub installer_switches: Option<InstallerSwitches>,
    #[serde(default, deserialize_with = "lenient")]
    pub elevation_requirement: Option<Elevation>,
    pub require_explicit_upgrade: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    pub upgrade_behavior: Option<String>,
    pub installer_success_codes: Option<Vec<i64>>,
    pub product_code: Option<String>,
    pub commands: Option<Vec<String>>,
    pub install_modes: Option<Vec<String>>,
    pub installer_url: Option<String>,
    pub installer_sha256: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub dependencies: Option<Dependencies>,
    pub installer_locale: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Manifest {
    pub installation_metadata: Option<InstallationMetadata>,
    pub package_identifier: String,
    pub package_version: String,
    pub apps_and_features_entries: Option<Vec<AppsAndFeaturesEntry>>,
    pub installer_type: Option<InstallerType>,
    pub nested_installer_type: Option<InstallerType>,
    pub nested_installer_files: Option<Vec<NestedFile>>,
    #[serde(default, deserialize_with = "lenient")]
    pub scope: Option<Scope>,
    pub installer_switches: Option<InstallerSwitches>,
    #[serde(default, deserialize_with = "lenient")]
    pub elevation_requirement: Option<Elevation>,
    pub require_explicit_upgrade: Option<bool>,
    #[serde(default, deserialize_with = "lenient")]
    pub upgrade_behavior: Option<String>,
    pub installer_success_codes: Option<Vec<i64>>,
    pub product_code: Option<String>,
    pub commands: Option<Vec<String>>,
    pub install_modes: Option<Vec<String>>,
    pub installer_locale: Option<String>,
    #[serde(default)]
    pub installers: Vec<Installer>,
    #[serde(default, deserialize_with = "lenient")]
    pub dependencies: Option<Dependencies>,
    /// Textos no idioma padrão do manifest.
    #[serde(flatten)]
    pub texts: Texts,
    /// Os mesmos textos traduzidos (`Localization`); pode faltar qualquer campo.
    #[serde(default, deserialize_with = "lenient")]
    pub localization: Option<Vec<Texts>>,
}

/// Textos de apresentação do pacote num idioma (só para `ulpio info`): um campo com formato
/// inesperado vira `None` em vez de invalidar o manifest.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Texts {
    #[serde(default, deserialize_with = "lenient")]
    pub package_locale: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub publisher: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub short_description: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub package_url: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub publisher_url: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub license: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    pub release_notes_url: Option<String>,
}

/// `Dependencies` do manifest: só `PackageDependencies` interessa ao Ulpio.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Dependencies {
    #[serde(default)]
    pub package_dependencies: Vec<RawPackageDependency>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct RawPackageDependency {
    pub package_identifier: String,
    #[serde(default, deserialize_with = "scalar_text")]
    pub minimum_version: Option<String>,
}

/// Texto de um escalar: `MinimumVersion: 14.0` chega como número quando passa por `lenient`.
fn scalar_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Option::<serde_json::Value>::deserialize(d)? {
        Some(serde_json::Value::String(s)) => Some(s),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

/// Pacote do catálogo que precisa estar instalado (na versão mínima, se houver) antes deste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageDependency {
    pub id: String,
    pub minimum_version: Option<String>,
}

/// Junta as listas sem repetir IDs (sem diferenciar maiúsculas); um ID repetido fica com a
/// maior `MinimumVersion` declarada.
fn merge_dependencies<'a>(lists: impl IntoIterator<Item = &'a Option<Dependencies>>) -> Vec<PackageDependency> {
    let mut out: Vec<PackageDependency> = Vec::new();
    for d in lists.into_iter().flatten().flat_map(|d| &d.package_dependencies) {
        let id = d.package_identifier.trim();
        if id.is_empty() {
            continue;
        }
        let min = d.minimum_version.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(String::from);
        match out.iter_mut().find(|o| o.id.eq_ignore_ascii_case(id)) {
            Some(o) => {
                if let Some(m) = min
                    && o.minimum_version.as_deref().is_none_or(|cur| crate::version::compare(&m, cur).is_gt())
                {
                    o.minimum_version = Some(m);
                }
            }
            None => out.push(PackageDependency { id: id.to_string(), minimum_version: min }),
        }
    }
    out
}

impl Manifest {
    /// Um texto no idioma do usuário (`pt-BR`) ou no mesmo idioma de outro país; sem tradução,
    /// o do idioma padrão do manifest.
    pub fn text(&self, user: &str, field: impl Fn(&Texts) -> Option<&String>) -> Option<String> {
        let lang = |l: &str| l.split('-').next().unwrap_or_default().to_ascii_lowercase();
        let all = || std::iter::once(&self.texts).chain(self.localization.iter().flatten());
        let find = |matches: &dyn Fn(&str) -> bool| {
            all().filter(|t| t.package_locale.as_deref().is_some_and(matches)).find_map(&field)
        };
        find(&|l| l.eq_ignore_ascii_case(user))
            .or_else(|| find(&|l| lang(l) == lang(user)))
            .or_else(|| field(&self.texts))
            .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
            // O texto vem do catálogo: nada de sequências de escape no terminal.
            .map(|s| s.chars().filter(|c| !c.is_control()).collect::<String>())
            .filter(|s| !s.is_empty())
    }

    /// Todos os `AppsAndFeaturesEntries[].DisplayVersion` não vazios (raiz e instaladores).
    pub fn arp_display_versions(&self) -> Vec<String> {
        let root = self.apps_and_features_entries.iter().flatten();
        let inst = self.installers.iter().flat_map(|i| i.apps_and_features_entries.iter().flatten());
        root.chain(inst)
            .filter_map(|e| e.display_version.as_deref())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(String::from)
            .collect()
    }

    /// `Dependencies.PackageDependencies` da raiz e de todos os instaladores, sem duplicatas.
    /// As de um instalador efetivo ficam em [`EffectiveInstaller::package_dependencies`].
    pub fn package_dependencies(&self) -> Vec<PackageDependency> {
        merge_dependencies(std::iter::once(&self.dependencies).chain(self.installers.iter().map(|i| &i.dependencies)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveInstaller {
    pub arch: Arch,
    pub installer_type: InstallerType,
    pub nested_type: Option<InstallerType>,
    pub nested_files: Vec<NestedFile>,
    pub scope: Option<Scope>,
    pub url: String,
    pub sha256: [u8; 32],
    pub silent: Option<String>,
    pub custom: Option<String>,
    /// Argumentos a mais quando o instalador roda por cima de uma versão antiga.
    pub upgrade: Option<String>,
    /// `UpgradeBehavior: deny`: o instalador não atualiza por cima.
    pub denies_upgrade: bool,
    /// `AppsAndFeaturesEntries[].InstallerType`: o que o instalador registra no Windows.
    pub registers: Vec<InstallerType>,
    pub elevation: Option<Elevation>,
    pub success_codes: Vec<i64>,
    pub commands: Vec<String>,
    pub install_modes: Vec<String>,
    pub require_explicit_upgrade: bool,
    /// `InstallationMetadata.DefaultInstallLocation` (pode conter `%VAR%`).
    pub default_install_location: Option<String>,
    /// `PackageDependencies` da raiz e deste instalador, sem duplicatas.
    pub package_dependencies: Vec<PackageDependency>,
    /// `InstallerLocale` (ex.: `pt-BR`): idioma da interface do app instalado.
    pub locale: Option<String>,
}

impl Manifest {
    /// Resolve cada item de `Installers` com fallback para a raiz (switches campo a campo).
    /// Itens inutilizáveis (arquitetura desconhecida, sem URL, `InstallerSha256` inválido, sem
    /// `InstallerType`) são omitidos aqui; `skipped_installers` explica cada omissão.
    pub fn effective_installers(&self) -> Vec<EffectiveInstaller> {
        self.resolve_all().into_iter().filter_map(Result::ok).collect()
    }

    /// Um motivo (pt-BR) por instalador omitido de `effective_installers`; `#n` é a posição (1-based).
    pub fn skipped_installers(&self) -> Vec<String> {
        self.resolve_all().into_iter().filter_map(Result::err).collect()
    }

    fn resolve_all(&self) -> Vec<Result<EffectiveInstaller, String>> {
        self.installers
            .iter()
            .enumerate()
            .map(|(n, i)| self.resolve(i).map_err(|r| tr!("instalador #{}: {r}", "installer #{}: {r}", n + 1)))
            .collect()
    }

    fn resolve(&self, i: &Installer) -> Result<EffectiveInstaller, String> {
        let arch = match i.architecture.as_deref() {
            None => return Err(ts!("sem Architecture", "no Architecture").into()),
            Some(a) => Arch::parse(a).ok_or_else(|| tr!("arquitetura desconhecida '{a}'", "unknown architecture '{a}'"))?,
        };
        let installer_type = i
            .installer_type
            .clone()
            .or_else(|| self.installer_type.clone())
            .ok_or(ts!("sem InstallerType", "no InstallerType"))?;
        let url = i.installer_url.clone().ok_or(ts!("sem InstallerUrl", "no InstallerUrl"))?;
        let sha256 = i
            .installer_sha256
            .as_deref()
            .and_then(|s| parse_sha(s).ok())
            .ok_or(ts!("InstallerSha256 inválido", "invalid InstallerSha256"))?;
        let sw = |f: fn(&InstallerSwitches) -> &Option<String>| {
            i.installer_switches
                .as_ref()
                .and_then(|s| f(s).clone())
                .or_else(|| self.installer_switches.as_ref().and_then(|s| f(s).clone()))
        };
        Ok(EffectiveInstaller {
            arch,
            installer_type,
            nested_type: i.nested_installer_type.clone().or_else(|| self.nested_installer_type.clone()),
            nested_files: i
                .nested_installer_files
                .clone()
                .or_else(|| self.nested_installer_files.clone())
                .unwrap_or_default(),
            scope: i.scope.or(self.scope),
            url,
            sha256,
            silent: sw(|s| &s.silent),
            custom: sw(|s| &s.custom),
            upgrade: sw(|s| &s.upgrade),
            denies_upgrade: i
                .upgrade_behavior
                .as_ref()
                .or(self.upgrade_behavior.as_ref())
                .is_some_and(|b| b.eq_ignore_ascii_case("deny")),
            registers: i
                .apps_and_features_entries
                .as_ref()
                .or(self.apps_and_features_entries.as_ref())
                .into_iter()
                .flatten()
                .filter_map(|e| e.installer_type.clone())
                .collect(),
            elevation: i.elevation_requirement.or(self.elevation_requirement),
            success_codes: i
                .installer_success_codes
                .clone()
                .or_else(|| self.installer_success_codes.clone())
                .unwrap_or_default(),
            commands: i.commands.clone().or_else(|| self.commands.clone()).unwrap_or_default(),
            install_modes: i.install_modes.clone().or_else(|| self.install_modes.clone()).unwrap_or_default(),
            require_explicit_upgrade: i.require_explicit_upgrade.or(self.require_explicit_upgrade).unwrap_or(false),
            default_install_location: i
                .installation_metadata
                .as_ref()
                .and_then(|m| m.default_install_location.clone())
                .or_else(|| self.installation_metadata.as_ref().and_then(|m| m.default_install_location.clone())),
            package_dependencies: merge_dependencies([&self.dependencies, &i.dependencies]),
            locale: i.installer_locale.clone().or_else(|| self.installer_locale.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(latest: &str) -> CatalogPackage {
        CatalogPackage { id: "A.B".into(), name: "AB".into(), moniker: None, latest_version: latest.into(), hash: [0; 32], arp_versions: Vec::new(), tap: None }
    }

    #[test]
    fn version_data_versions_keep_original_text() {
        let y = format!("vD:
- v: 1.10
  rP: m/a
  s256H: {0}
- v: 25.00
  rP: m/b
  s256H: {0}
", "00".repeat(32));
        assert_eq!(find_entry(y.as_bytes(), &pkg("1.10")).unwrap().rel_path, "m/a");
        let e = find_entry(y.as_bytes(), &pkg("25.00")).unwrap();
        assert_eq!((e.version.as_str(), e.rel_path.as_str()), ("25.00", "m/b"));
    }
}
