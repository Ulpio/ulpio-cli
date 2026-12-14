//! Plano e execução de desinstalações silenciosas.

use crate::{tr, ts};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{InstallOutcome, portable, run_installer_logged, timestamp};
use crate::catalog::manifest::InstallerType;
use crate::detect::is_winget_portable;
use crate::installed::{ArpEntry, ArpKey, UninstallInfo, read_uninstall_info};
use crate::paths::{Paths, safe_segment};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UninstallAction {
    Portable,
    Msi { product_code: String },
    Quiet { key: ArpKey },
    Command { key: ArpKey, switches: String },
    /// Pacote MSIX/AppX do usuário (`PackageFullName`); nunca vai ao helper elevado.
    Msix { full_name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallJob {
    pub package_id: String,
    pub action: UninstallAction,
    pub elevated: bool,
}

/// "Produto não instalado" do msiexec: a desinstalação já está feita.
pub const UNINSTALL_SUCCESS_CODES: &[i64] = &[1605];

const INNO_SWITCHES: &str = "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART";

/// Únicos switches que podem ser acrescentados ao `UninstallString` (todo valor de
/// `silent_uninstall_switches`); o helper elevado e `uninstall_command` recusam qualquer outro.
pub const KNOWN_UNINSTALL_SWITCHES: &[&str] = &[INNO_SWITCHES, "/S", "/quiet /norestart"];

pub fn silent_uninstall_switches(t: &InstallerType) -> Option<&'static str> {
    match t {
        InstallerType::Inno => Some(INNO_SWITCHES),
        InstallerType::Nullsoft => Some("/S"),
        InstallerType::Burn => Some("/quiet /norestart"),
        _ => None,
    }
}

/// `{8-4-4-4-12}` hexadecimal.
pub fn is_guid(s: &str) -> bool {
    let Some(inner) = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')) else { return false };
    let parts: Vec<&str> = inner.split('-').collect();
    parts.len() == 5
        && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

fn is_inno_key(e: &ArpEntry) -> bool {
    e.key_name.to_lowercase().ends_with("_is1")
}

pub fn plan_uninstall(e: &ArpEntry, installer_type: Option<&InstallerType>) -> Result<UninstallAction, String> {
    if e.msix.is_some() {
        return Ok(UninstallAction::Msix { full_name: e.key_name.clone() });
    }
    if e.ulpio_id.is_some() {
        return Ok(UninstallAction::Portable);
    }
    if is_winget_portable(e) {
        return Err(ts!("portátil instalado pelo winget (use winget uninstall --id <id>)", "portable app installed by winget (use winget uninstall --id <id>)").into());
    }
    if e.uninstall.quiet.is_some() {
        return Ok(UninstallAction::Quiet { key: e.key() });
    }
    if e.msi && is_guid(&e.key_name) {
        return Ok(UninstallAction::Msi { product_code: e.key_name.clone() });
    }
    if is_inno_key(e) {
        return Ok(UninstallAction::Command { key: e.key(), switches: INNO_SWITCHES.into() });
    }
    if let Some(s) = installer_type.and_then(silent_uninstall_switches) {
        return Ok(UninstallAction::Command { key: e.key(), switches: s.into() });
    }
    if e.uninstall.command.is_none() {
        Err(ts!("entrada sem comando de desinstalação", "entry without an uninstall command").into())
    } else {
        Err(ts!("sem desinstalação silenciosa conhecida para este instalador", "no known silent uninstall for this installer").into())
    }
}

/// `true` só quando os passos 1 a 5 de `plan_uninstall` não decidem: só então vale buscar o manifest.
pub fn needs_installer_type(e: &ArpEntry) -> bool {
    !(e.msix.is_some()
        || e.ulpio_id.is_some()
        || is_winget_portable(e)
        || e.uninstall.quiet.is_some()
        || (e.msi && is_guid(&e.key_name))
        || is_inno_key(e))
}

/// Separa programa e argumentos de uma linha de comando do registro.
pub fn split_command(cmd: &str) -> Option<(PathBuf, String)> {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        let end = rest.find('"')?;
        return Some((PathBuf::from(&rest[..end]), rest[end + 1..].trim().to_string()));
    }
    let end = cmd.to_ascii_lowercase().find(".exe")? + 4;
    Some((PathBuf::from(&cmd[..end]), cmd[end..].trim().to_string()))
}

/// Expande `%VAR%` (valores REG_EXPAND_SZ chegam crus do registro).
fn expand_env(s: &str) -> Result<String, String> {
    let unknown = || ts!("variável de ambiente desconhecida no comando de desinstalação", "unknown environment variable in the uninstall command").to_string();
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let j = tail.find('%').ok_or_else(unknown)?;
        let val = std::env::var(&tail[..j]).ok().filter(|v| !v.is_empty()).ok_or_else(unknown)?;
        out.push_str(&val);
        rest = &tail[j + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

pub fn uninstall_command(
    job: &UninstallJob,
    info: Option<&UninstallInfo>,
    log: &Path,
) -> Result<(PathBuf, String), String> {
    let gone = || ts!("o app não está mais registrado", "the app is no longer registered").to_string();
    let parse = |c: &str| {
        let (prog, args) =
            split_command(c).ok_or_else(|| tr!("comando de desinstalação não reconhecido: {c}", "unrecognized uninstall command: {c}"))?;
        Ok::<_, String>((PathBuf::from(expand_env(&prog.to_string_lossy())?), args))
    };
    match &job.action {
        UninstallAction::Portable => Err(ts!("desinstalação portátil não usa comando", "a portable uninstall does not use a command").into()),
        UninstallAction::Msix { .. } => Err(ts!("desinstalação MSIX não usa comando", "an MSIX uninstall does not use a command").into()),
        UninstallAction::Msi { product_code } if !is_guid(product_code) => {
            Err(tr!("código de produto inválido: {product_code}", "invalid product code: {product_code}"))
        }
        UninstallAction::Msi { product_code } => Ok((
            super::msiexec_path(),
            format!("/x {product_code} /qn /norestart /l*v \"{}\"", log.display()),
        )),
        UninstallAction::Quiet { .. } => {
            let q = info.ok_or_else(gone)?.quiet.as_deref().ok_or_else(gone)?;
            parse(q)
        }
        UninstallAction::Command { switches, .. } if !KNOWN_UNINSTALL_SWITCHES.contains(&switches.as_str()) => {
            Err(ts!("switches de desinstalação não permitidos", "uninstall switches not allowed").into())
        }
        UninstallAction::Command { switches, .. } => {
            let c = info.ok_or_else(gone)?.command.as_deref().ok_or_else(gone)?;
            let (prog, args) = parse(c)?;
            Ok((prog, format!("{args} {switches}").trim().to_string()))
        }
    }
}

fn key_of(action: &UninstallAction) -> Option<&ArpKey> {
    match action {
        UninstallAction::Quiet { key } | UninstallAction::Command { key, .. } => Some(key),
        _ => None,
    }
}

/// Executa a desinstalação. Bloqueante: quem chama deve usar `spawn_blocking`.
pub fn run_uninstall(paths: &Paths, job: &UninstallJob) -> InstallOutcome {
    let fail = |reason: String| InstallOutcome::Failed { code: None, reason };
    let id = match safe_segment(&job.package_id) {
        Ok(id) => id,
        Err(e) => return fail(e.to_string()),
    };
    if job.action == UninstallAction::Portable {
        return match portable::uninstall(paths, id) {
            Ok(()) => InstallOutcome::Success,
            Err(e) => fail(format!("{e:#}")),
        };
    }
    if let UninstallAction::Msix { full_name } = &job.action {
        return match crate::msix::remove_package(full_name) {
            Ok(()) => InstallOutcome::Success,
            Err(reason) => fail(reason),
        };
    }
    let info = key_of(&job.action).and_then(read_uninstall_info);
    let _ = std::fs::create_dir_all(paths.logs_dir());
    let log = paths.logs_dir().join(format!("{id}-{}-uninstall.log", timestamp()));
    let (program, args) = match uninstall_command(job, info.as_ref(), &log) {
        Ok(c) => c,
        Err(e) => return fail(e),
    };
    // O msiexec escreve o próprio log (`/l*v`); os demais têm a saída capturada no arquivo.
    let (codes, capture): (&[i64], Option<&Path>) = match job.action {
        UninstallAction::Msi { .. } => (UNINSTALL_SUCCESS_CODES, None),
        _ => (&[], Some(&log)),
    };
    match run_installer_logged(&program, &args, codes, capture) {
        InstallOutcome::Failed { code, reason } => {
            InstallOutcome::Failed { code, reason: format!("{reason} (log: {})", log.display()) }
        }
        o => o,
    }
}
