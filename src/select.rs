//! Seleção do instalador adequado ao host e montagem do job de instalação.

use serde::{Deserialize, Serialize};

use crate::autopin::{is_known_self_updating, should_auto_pin};
use crate::catalog::manifest::{Arch, Elevation, EffectiveInstaller, InstallerType, Manifest, Scope};
use crate::installed::ArpEntry;

#[derive(Debug, thiserror::Error)]
pub enum SelectError {
    #[error("{msg}: {0}", msg = crate::ts!("tipo de instalador não suportado", "unsupported installer type"))]
    Unsupported(String),
    #[error("{}", crate::ts!("instalador exe sem switch silencioso (Silent) no manifest", "exe installer without a silent switch (Silent) in the manifest"))]
    NoSilentSwitch,
    #[error("{msg} {arch}{}", fmt_reasons(.reasons), msg = crate::ts!("nenhum instalador compatível com", "no installer compatible with"))]
    NoInstaller { arch: String, reasons: Vec<String> },
    #[error("{msg} {0}", msg = crate::ts!("nenhum instalador para o escopo", "no installer for the scope"))]
    NoInstallerForScope(String),
    #[error("{msg} ({0})", msg = crate::ts!("sem instalador compatível com a instalação atual", "no installer compatible with the current installation"))]
    NoInstallerForTech(String),
}

fn fmt_reasons(r: &[String]) -> String {
    if r.is_empty() { String::new() } else { format!(": {}", r.join("; ")) }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PortableFile {
    pub rel_path: Option<String>,
    pub alias: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum JobAction {
    Run { via_msiexec: bool, raw_args: String },
    Portable { from_zip: bool, files: Vec<PortableFile> },
    /// Pacote MSIX/AppX: instalado por usuário pelo `PackageManager`, nunca no helper elevado.
    /// `nested`: caminho (`RelativeFilePath`) do pacote dentro de um zip; `None` é o arquivo
    /// `.msix`/`.msixbundle` baixado direto.
    Msix { nested: Option<String> },
    /// Fallback pelo `winget.exe`, para instaladores que o Ulpio não sabe rodar. Sem download:
    /// o winget baixa e confere o hash por conta própria.
    Winget { mode: WingetMode, scope: Option<Scope> },
}

/// Subcomando do winget no fallback: `install` (install/restore) ou `upgrade` (update).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum WingetMode {
    Install,
    Upgrade,
}

/// Fila do scheduler em que o job instala.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Lane {
    /// Até 3 em paralelo.
    #[default]
    General,
    /// MSI/WiX/Burn e o winget: um de cada vez (o Windows Installer só roda um por vez).
    Msi,
    /// `exe` genérico (Squirrel e afins): um de cada vez, ocupando também uma vaga geral.
    /// Dois instaladores Squirrel juntos dividem `%LOCALAPPDATA%\SquirrelTemp` e se corrompem,
    /// às vezes com código de saída 0.
    Exe,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstallJob {
    pub package_id: String,
    pub version: String,
    pub url: String,
    pub sha256: [u8; 32],
    pub file_ext: String,
    pub action: JobAction,
    pub elevated: bool,
    #[serde(default)]
    pub lane: Lane,
    pub success_codes: Vec<i64>,
    pub auto_pin: bool,
    /// Job do fallback: por que o Ulpio não instala sozinho (motivo da seleção).
    #[serde(default)]
    pub fallback_reason: Option<String>,
    /// IDs que precisam terminar com sucesso antes de este job começar a instalar (o download
    /// não espera). Só contam os IDs presentes entre os jobs da mesma execução.
    #[serde(default)]
    pub after: Vec<String>,
}

pub fn host_arch() -> Arch {
    match std::env::consts::ARCH {
        "aarch64" => Arch::Arm64,
        "x86" => Arch::X86,
        _ => Arch::X64,
    }
}

fn arch_order(host: Arch) -> Vec<Arch> {
    match host {
        Arch::Arm64 => vec![Arch::Arm64, Arch::X64, Arch::X86, Arch::Neutral],
        Arch::X86 => vec![Arch::X86, Arch::Neutral],
        _ => vec![Arch::X64, Arch::X86, Arch::Neutral],
    }
}

fn type_name(t: &InstallerType) -> String {
    match t {
        InstallerType::Unknown(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

fn is_supported(i: &EffectiveInstaller) -> bool {
    match &i.installer_type {
        InstallerType::Msi
        | InstallerType::Wix
        | InstallerType::Burn
        | InstallerType::Inno
        | InstallerType::Nullsoft
        | InstallerType::Exe
        | InstallerType::Msix
        | InstallerType::Appx
        | InstallerType::Portable => true,
        InstallerType::Zip => i.nested_type == Some(InstallerType::Portable) || zip_nested_msix(i).is_some(),
        _ => false,
    }
}

/// Zip com exatamente um MSIX/AppX aninhado: o caminho dele dentro do zip.
fn zip_nested_msix(i: &EffectiveInstaller) -> Option<&str> {
    let nested = matches!(i.nested_type, Some(InstallerType::Msix | InstallerType::Appx));
    match (&i.installer_type, nested, i.nested_files.as_slice()) {
        (InstallerType::Zip, true, [f]) => Some(f.relative_file_path.as_str()),
        _ => None,
    }
}

fn is_msix(i: &EffectiveInstaller) -> bool {
    matches!(i.installer_type, InstallerType::Msix | InstallerType::Appx) || zip_nested_msix(i).is_some()
}

/// Switch silencioso do instalador que roda por linha de comando: o `Silent` do manifest, o
/// padrão do tipo ou, para exe com `InstallModes: silent`, nenhum (já é silencioso). `None`:
/// o [`build_job`] falharia com `NoSilentSwitch`.
fn silent_switch(i: &EffectiveInstaller) -> Option<String> {
    let t = &i.installer_type;
    match i.silent.clone().filter(|s| !s.trim().is_empty()) {
        Some(s) => Some(s),
        None => match default_silent(t) {
            Some(d) => Some(d.to_string()),
            // Semântica do winget: InstallModes com `silent` => o instalador já é silencioso.
            None if *t == InstallerType::Exe && i.install_modes.iter().any(|m| m.eq_ignore_ascii_case("silent")) => {
                Some(String::new())
            }
            None => None,
        },
    }
}

/// Instalador suportado que mesmo assim não monta job (exe sem switch silencioso).
fn lacks_silent(i: &EffectiveInstaller) -> bool {
    let runs = !is_msix(i) && !matches!(i.installer_type, InstallerType::Zip | InstallerType::Portable);
    is_supported(i) && runs && silent_switch(i).is_none()
}

/// Idioma da interface do Windows do usuário (`HKCU\\Control Panel\\International\\LocaleName`,
/// ex.: `pt-BR`); vazio se não der para ler.
pub fn user_locale() -> String {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey("Control Panel\\International")
        .and_then(|k| k.get_value::<String, _>("LocaleName"))
        .unwrap_or_default()
}

/// Preferência pelo `InstallerLocale` (menor é melhor), como no winget: o idioma exato do
/// usuário, depois o mesmo idioma de outro país (`pt-PT` para `pt-BR`), depois instaladores sem
/// idioma declarado (em geral multilíngues), depois inglês, depois qualquer outro.
pub fn locale_rank(installer: Option<&str>, user: &str) -> u8 {
    let lang = |l: &str| l.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    match installer {
        None => 2,
        Some(l) if !user.is_empty() && l.eq_ignore_ascii_case(user) => 0,
        Some(l) if !user.is_empty() && lang(l) == lang(user) => 1,
        Some(l) if lang(l) == "en" => 3,
        Some(_) => 4,
    }
}

fn scope_rank(s: Option<Scope>) -> u8 {
    match s {
        Some(Scope::User) => 0,
        None => 1,
        Some(Scope::Machine) => 2,
    }
}

/// Tecnologia da instalação existente. Como no winget, o update a mantém: uma instalação MSI
/// só aceita MSI/WiX (Burn registra outra entrada, a do bundle), uma MSIX só aceita MSIX/AppX
/// e uma não-MSI não aceita MSI/WiX nem MSIX/AppX; do contrário o app fica duplicado em
/// Apps & Features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tech {
    Msi,
    Msix,
    NonMsi,
}

impl Tech {
    pub fn of_entry(e: &ArpEntry) -> Tech {
        if e.msix.is_some() {
            Tech::Msix
        } else if e.msi {
            Tech::Msi
        } else {
            Tech::NonMsi
        }
    }
    fn label(self) -> &'static str {
        match self {
            Tech::Msi => "msi",
            Tech::Msix => "msix",
            Tech::NonMsi => "exe",
        }
    }
    fn accepts(self, i: &EffectiveInstaller) -> bool {
        let msi = matches!(i.installer_type, InstallerType::Msi | InstallerType::Wix);
        match self {
            // Um exe que embrulha um MSI registra a entrada do MSI (ex.: VC++ 2010).
            Tech::Msi => {
                msi || (!is_msix(i) && i.registers.iter().any(|t| matches!(t, InstallerType::Msi | InstallerType::Wix)))
            }
            Tech::Msix => is_msix(i),
            Tech::NonMsi => !msi && !is_msix(i),
        }
    }
}

/// Com `want`, descarta instaladores de escopo oposto e prefere o escopo pedido ao não declarado.
pub fn select_installer(m: &Manifest, host: Arch, want: Option<Scope>) -> Result<EffectiveInstaller, SelectError> {
    select_installer_for(m, host, want, None)
}

/// Como [`select_installer`]; com `tech`, descarta também os instaladores de outra tecnologia
/// (a da instalação existente, no `update`).
pub fn select_installer_for(
    m: &Manifest,
    host: Arch,
    want: Option<Scope>,
    tech: Option<Tech>,
) -> Result<EffectiveInstaller, SelectError> {
    select_installer_in(m, host, want, tech, &user_locale())
}

/// Como [`select_installer_for`], com o idioma do usuário explícito (`locale`, ex.: `pt-BR`).
pub fn select_installer_in(
    m: &Manifest,
    host: Arch,
    want: Option<Scope>,
    tech: Option<Tech>,
    locale: &str,
) -> Result<EffectiveInstaller, SelectError> {
    let all = m.effective_installers();
    let rank = |s: Option<Scope>| match want {
        Some(w) => u8::from(s != Some(w)),
        None => scope_rank(s),
    };
    let order = arch_order(host);
    let in_arch = |i: &&EffectiveInstaller| order.contains(&i.arch);
    // MSIX é sempre por usuário: o `Scope` do manifest não o exclui.
    let in_scope = |i: &&EffectiveInstaller| want.is_none_or(|w| is_msix(i) || i.scope.is_none_or(|s| s == w));
    let in_tech = |i: &&EffectiveInstaller| tech.is_none_or(|t| t.accepts(i));
    let best = all
        .iter()
        .filter(in_scope)
        .filter(in_tech)
        .filter_map(|i| order.iter().position(|a| *a == i.arch).map(|r| (i, r)))
        // Exe sem switch silencioso não monta job: perde para qualquer outro suportado. MSIX
        // vem depois dos demais: só entra quando o manifest não tem outro instalador utilizável.
        .min_by_key(|(i, r)| {
            let wrapped = tech == Some(Tech::Msi) && !matches!(i.installer_type, InstallerType::Msi | InstallerType::Wix);
            (!is_supported(i), lacks_silent(i), is_msix(i), wrapped, *r, rank(i.scope), locale_rank(i.locale.as_deref(), locale))
        });
    match best {
        Some((i, _)) if is_supported(i) => Ok(i.clone()),
        Some((i, _)) => Err(SelectError::Unsupported(type_name(&i.installer_type))),
        None if tech.is_some() && all.iter().filter(in_arch).any(|i| in_scope(&i)) => {
            Err(SelectError::NoInstallerForTech(tech.map_or("", Tech::label).into()))
        }
        None if want.is_some() && all.iter().any(|i| in_arch(&i)) => {
            Err(SelectError::NoInstallerForScope(match want {
                Some(Scope::Machine) => "machine",
                _ => "user",
            }
            .into()))
        }
        None => Err(SelectError::NoInstaller {
            arch: format!("{host:?}").to_lowercase(),
            reasons: m.skipped_installers(),
        }),
    }
}

fn default_silent(t: &InstallerType) -> Option<&'static str> {
    match t {
        InstallerType::Inno => Some("/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART"),
        InstallerType::Nullsoft => Some("/S"),
        InstallerType::Msi | InstallerType::Wix | InstallerType::Burn => Some("/quiet /norestart"),
        _ => None,
    }
}

fn file_name_of_url(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().unwrap_or(path)
}

fn file_stem_of_url(url: &str) -> String {
    strip_ext(file_name_of_url(url))
}

/// Extensão do arquivo MSIX/AppX: a da URL quando é `msix`, `msixbundle`, `appx` ou
/// `appxbundle` (o `PackageManager` distingue o bundle pela extensão); senão `msix`.
fn msix_ext(url: &str) -> String {
    let ext = file_name_of_url(url).rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some(e @ ("msix" | "msixbundle" | "appx" | "appxbundle")) => e.to_string(),
        _ => "msix".to_string(),
    }
}

/// O comando sem o `.exe` que alguns manifests trazem (o link em `bin\` já ganha um).
fn strip_exe(alias: &str) -> String {
    match alias.len().checked_sub(4).and_then(|n| alias.split_at_checked(n)) {
        Some((base, ext)) if !base.is_empty() && ext.eq_ignore_ascii_case(".exe") => base.to_string(),
        _ => alias.to_string(),
    }
}

fn strip_ext(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    match name.rfind('.') {
        Some(p) if p > 0 => name[..p].to_string(),
        _ => name.to_string(),
    }
}

/// `args` já contém `flag` (comparação sem caixa; `CHAVE=valor` casa pela chave).
fn has_flag(args: &str, flag: &str) -> bool {
    let key = flag.split_once('=').map(|(k, _)| format!("{k}="));
    args.split_whitespace().any(|t| match &key {
        Some(k) => t.len() >= k.len() && t[..k.len()].eq_ignore_ascii_case(k),
        None => t.eq_ignore_ascii_case(flag),
    })
}

pub fn build_job(m: &Manifest, inst: &EffectiveInstaller) -> Result<InstallJob, SelectError> {
    build_job_for_scope(m, inst, None)
}

/// Como [`build_job`], forçando o escopo efetivo (o da instalação existente, no `update`).
/// `None` usa o `Scope` do instalador. Escopo `User` pede a instalação por usuário (Inno
/// `/CURRENTUSER`, MSI `ALLUSERS=2 MSIINSTALLPERUSER=1`) e só eleva se o manifest exigir.
pub fn build_job_for_scope(
    m: &Manifest,
    inst: &EffectiveInstaller,
    scope: Option<Scope>,
) -> Result<InstallJob, SelectError> {
    let t = &inst.installer_type;
    let forced = scope;
    let scope = forced.or(inst.scope);
    let is_zip = *t == InstallerType::Zip;
    let is_portable = *t == InstallerType::Portable;
    if !is_supported(inst) {
        return Err(SelectError::Unsupported(type_name(t)));
    }
    let via_msiexec = matches!(t, InstallerType::Msi | InstallerType::Wix);
    let is_msix = is_msix(inst);
    let file_ext = if via_msiexec {
        "msi".to_string()
    } else if is_msix && is_zip {
        "zip".to_string()
    } else if is_msix {
        msix_ext(&inst.url)
    } else if is_zip {
        "zip".to_string()
    } else {
        "exe".to_string()
    };

    let action = if is_msix {
        JobAction::Msix { nested: zip_nested_msix(inst).map(str::to_string) }
    } else if is_zip {
        let files = inst
            .nested_files
            .iter()
            .map(|f| PortableFile {
                rel_path: Some(f.relative_file_path.clone()),
                alias: f
                    .portable_command_alias
                    .as_deref()
                    .map(strip_exe)
                    .unwrap_or_else(|| strip_ext(&f.relative_file_path)),
            })
            .collect();
        JobAction::Portable { from_zip: true, files }
    } else if is_portable {
        let alias = inst.commands.first().map(|c| strip_exe(c)).unwrap_or_else(|| file_stem_of_url(&inst.url));
        JobAction::Portable { from_zip: false, files: vec![PortableFile { rel_path: None, alias }] }
    } else {
        let Some(silent) = silent_switch(inst) else { return Err(SelectError::NoSilentSwitch) };
        let scope_flags: &[&str] = match (t, scope) {
            (InstallerType::Inno, Some(Scope::User)) => &["/CURRENTUSER"],
            (InstallerType::Inno, Some(Scope::Machine)) => &["/ALLUSERS"],
            (InstallerType::Msi | InstallerType::Wix, Some(Scope::User)) if forced == Some(Scope::User) => {
                &["ALLUSERS=2", "MSIINSTALLPERUSER=1"]
            }
            _ => &[],
        };
        let custom = inst.custom.clone().unwrap_or_default();
        let given = format!("{silent} {custom}");
        let scope_flag =
            scope_flags.iter().filter(|f| !has_flag(&given, f)).copied().collect::<Vec<_>>().join(" ");
        // O `Silent` do manifest substitui o padrão do tipo e pode vir sem `/NORESTART`: sem ele o
        // Inno (e MSI/Burn que pedem reinício) reinicia o PC no meio do lote, matando os outros jobs.
        let restart_flags = ["/norestart", "/promptrestart", "/forcerestart", "REBOOT="];
        let no_restart = match t {
            InstallerType::Inno if !has_flag(&given, "/NORESTART") => "/NORESTART",
            InstallerType::Msi | InstallerType::Wix | InstallerType::Burn
                if !restart_flags.iter().any(|f| has_flag(&given, f)) =>
            {
                "/norestart"
            }
            _ => "",
        };
        let raw_args = [silent.as_str(), no_restart, scope_flag.as_str(), custom.as_str()]
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        JobAction::Run { via_msiexec, raw_args }
    };

    let clearly_user = scope == Some(Scope::User) || is_portable || is_zip;
    // `elevationProhibited` nunca vai ao helper elevado, mesmo sem Scope.
    let elevated = !is_msix
        && inst.elevation != Some(Elevation::ElevationProhibited)
        && !(clearly_user && !matches!(inst.elevation, Some(Elevation::ElevationRequired | Elevation::ElevatesSelf)));
    let lane = match t {
        InstallerType::Msi | InstallerType::Wix | InstallerType::Burn => Lane::Msi,
        InstallerType::Exe => Lane::Exe,
        _ => Lane::General,
    };

    // O `PackageManager` só distingue sucesso de falha: o manifest não acrescenta códigos.
    let mut success_codes = if is_msix { vec![0] } else { vec![0, 3010, 1641] };
    if !is_msix {
        for c in &inst.success_codes {
            if !success_codes.contains(c) {
                success_codes.push(*c);
            }
        }
    }

    Ok(InstallJob {
        package_id: m.package_identifier.clone(),
        version: m.package_version.clone(),
        url: inst.url.clone(),
        sha256: inst.sha256,
        file_ext,
        action,
        elevated,
        lane,
        success_codes,
        auto_pin: should_auto_pin(&m.package_identifier, inst),
        fallback_reason: None,
        after: Vec::new(),
    })
}

/// Job do fallback pelo winget, só quando a seleção falhou por um motivo que o winget pode
/// resolver (`Unsupported`, `NoSilentSwitch`, `NoInstaller`). Escopo ou tecnologia
/// incompatível com a instalação existente nunca cai aqui: o app ficaria duplicado.
pub fn fallback_job(m: &Manifest, reason: &SelectError, mode: WingetMode, scope: Option<Scope>) -> Option<InstallJob> {
    if !matches!(reason, SelectError::Unsupported(_) | SelectError::NoSilentSwitch | SelectError::NoInstaller { .. }) {
        return None;
    }
    Some(InstallJob {
        package_id: m.package_identifier.clone(),
        version: m.package_version.clone(),
        url: String::new(),
        sha256: [0; 32],
        file_ext: String::new(),
        action: JobAction::Winget { mode, scope },
        elevated: scope != Some(Scope::User),
        // O winget roda um por vez.
        lane: Lane::Msi,
        success_codes: vec![0],
        auto_pin: is_known_self_updating(&m.package_identifier),
        fallback_reason: Some(reason.to_string()),
        after: Vec::new(),
    })
}
