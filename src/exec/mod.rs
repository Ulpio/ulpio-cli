//! Execução local de instalações: instaladores silenciosos, apps portáteis, MSIX e o
//! fallback pelo winget.

pub mod arp;
pub mod env_path;
pub mod portable;
pub mod portable_files;
pub mod uninstall;
pub mod winget;

use crate::{tr, ts};
use std::fs::File;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::paths::{Paths, safe_segment};
use crate::select::{InstallJob, JobAction};

pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InstallOutcome {
    Success,
    SuccessRebootRequired,
    Failed { code: Option<i64>, reason: String },
}

/// Executa o job localmente. Bloqueante: quem chama deve usar `spawn_blocking`.
pub fn run_job(paths: &Paths, job: &InstallJob, file: &Path) -> InstallOutcome {
    let id = match safe_segment(&job.package_id) {
        Ok(id) => id,
        Err(e) => return InstallOutcome::Failed { code: None, reason: e.to_string() },
    };
    match &job.action {
        JobAction::Portable { from_zip, files } => {
            match portable::install(paths, id, files, file, *from_zip) {
                Ok(()) => InstallOutcome::Success,
                Err(e) => InstallOutcome::Failed { code: None, reason: format!("{e:#}") },
            }
        }
        JobAction::Msix { nested } => {
            let res = match nested {
                None => crate::msix::add_package(file),
                Some(rel) => {
                    // Extrai só o pacote para `<arquivo>.d\` e apaga a pasta com sucesso ou falha.
                    let mut dir = file.as_os_str().to_owned();
                    dir.push(".d");
                    let dir = PathBuf::from(dir);
                    let r = crate::msix::extract_nested(file, rel, &dir).and_then(|p| crate::msix::add_package(&p));
                    let _ = std::fs::remove_dir_all(&dir);
                    r
                }
            };
            match res {
                Ok(()) => InstallOutcome::Success,
                Err(reason) => InstallOutcome::Failed { code: None, reason },
            }
        }
        JobAction::Winget { .. } => winget::run(job),
        JobAction::Run { via_msiexec, raw_args } => {
            let log = log_path(paths, id);
            // Log que o usuário deve consultar numa falha: o do msiexec (`/l*v`) ou a saída capturada.
            let (outcome, shown_log) = if *via_msiexec {
                let msi_log = msi_log_path(paths, id);
                let args = msiexec_args(file, raw_args, &msi_log);
                (
                    run_installer_logged(&msiexec_path(), &args, &job.success_codes, log.as_deref()),
                    Some(msi_log),
                )
            } else {
                // Inno não escreve em stdout: pede o log por `/LOG=` num arquivo próprio. Não pode
                // ser o da captura de stdout: o Inno abre o log negando escrita compartilhada e,
                // com o handle da captura aberto, falha ao inicializar (código 1).
                let setup_log = log.as_ref().map(|_| setup_log_path(paths, id));
                let args = match &setup_log {
                    Some(l) => inno_log_args(raw_args, l),
                    None => raw_args.clone(),
                };
                let shown = if args != *raw_args { setup_log } else { log.clone() };
                (run_installer_logged(file, &args, &job.success_codes, log.as_deref()), shown)
            };
            match (outcome, shown_log) {
                (InstallOutcome::Failed { code, reason }, Some(l)) => {
                    InstallOutcome::Failed { code, reason: format!("{reason} (log: {})", l.display()) }
                }
                (o, _) => o,
            }
        }
    }
}

/// `msiexec.exe` por caminho absoluto (`%SystemRoot%\System32`), sem busca no PATH nem na pasta do ulpio.
pub fn msiexec_path() -> PathBuf {
    let root = std::env::var_os("SystemRoot").filter(|v| !v.is_empty()).unwrap_or_else(|| r"C:\Windows".into());
    PathBuf::from(root).join("System32").join("msiexec.exe")
}

/// Argumentos do `msiexec` para instalar `file` com log verboso em `log`.
pub fn msiexec_args(file: &Path, raw_args: &str, log: &Path) -> String {
    format!("/i \"{}\" {} /l*v \"{}\"", file.display(), raw_args, log.display())
}

/// Instaladores Inno (reconhecidos pelo switch `/SILENT` ou `/VERYSILENT`) ganham `/LOG="..."`
/// quando ainda não têm um; os demais ficam intactos.
pub fn inno_log_args(raw_args: &str, log: &Path) -> String {
    let is_inno = raw_args
        .split_whitespace()
        .any(|a| a.eq_ignore_ascii_case("/VERYSILENT") || a.eq_ignore_ascii_case("/SILENT"));
    let has_log = raw_args.split_whitespace().any(|a| a.to_ascii_uppercase().starts_with("/LOG"));
    if is_inno && !has_log {
        format!("{raw_args} /LOG=\"{}\"", log.display())
    } else {
        raw_args.to_string()
    }
}

fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn log_path(paths: &Paths, id: &str) -> Option<PathBuf> {
    std::fs::create_dir_all(paths.logs_dir()).ok()?;
    Some(paths.logs_dir().join(format!("{id}-{}.log", timestamp())))
}

fn setup_log_path(paths: &Paths, id: &str) -> PathBuf {
    paths.logs_dir().join(format!("{id}-{}-setup.log", timestamp()))
}

fn msi_log_path(paths: &Paths, id: &str) -> PathBuf {
    let _ = std::fs::create_dir_all(paths.logs_dir());
    paths.logs_dir().join(format!("{id}-{}-msi.log", timestamp()))
}

/// Executa um instalador com argumentos crus, janela oculta, e classifica o código de saída.
pub fn run_installer(program: &Path, raw_args: &str, success_codes: &[i64]) -> InstallOutcome {
    run_installer_logged(program, raw_args, success_codes, None)
}

fn run_installer_logged(
    program: &Path,
    raw_args: &str,
    success_codes: &[i64],
    log: Option<&Path>,
) -> InstallOutcome {
    let mut cmd = Command::new(program);
    cmd.raw_arg(raw_args).creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
    match log.and_then(|p| File::create(p).ok()) {
        Some(f) => {
            match f.try_clone() {
                Ok(f2) => cmd.stdout(f).stderr(f2),
                Err(_) => cmd.stdout(f).stderr(Stdio::null()),
            };
        }
        None => {
            cmd.stdout(Stdio::null()).stderr(Stdio::null());
        }
    }
    let status = match cmd.status() {
        Ok(s) => s,
        // O exe exige administrador (manifest) e o catálogo o deu como `user`: um UAC só para ele.
        Err(e) if e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED) => {
            return match crate::elevate::run_runas_and_wait(program, raw_args) {
                Ok(code) => outcome_of(code as i32, success_codes),
                Err(crate::elevate::ElevationError::Denied) => InstallOutcome::Failed {
                    code: None,
                    reason: ts!("o instalador exige administrador e a permissão foi negada", "the installer needs administrator rights and permission was denied").into(),
                },
                Err(e) => InstallOutcome::Failed { code: None, reason: tr!("o instalador exige administrador: {e}", "the installer needs administrator rights: {e}") },
            };
        }
        Err(e) => {
            return InstallOutcome::Failed {
                code: None,
                reason: tr!("não foi possível executar o instalador: {e}", "could not run the installer: {e}"),
            };
        }
    };
    let Some(raw) = status.code() else {
        return InstallOutcome::Failed { code: None, reason: ts!("instalador encerrado sem código de saída", "the installer ended without an exit code").into() };
    };
    outcome_of(raw, success_codes)
}

/// `CreateProcess` recusou: o exe pede elevação no manifest.
const ERROR_ELEVATION_REQUIRED: i32 = 740;

fn outcome_of(raw: i32, success_codes: &[i64]) -> InstallOutcome {
    let code = raw as u32 as i64;
    let reboot = matches!(code, 3010 | 1641);
    // O manifest pode trazer códigos negativos (i32); compara os dois lados como u32.
    let listed = success_codes.iter().any(|c| *c as u32 == raw as u32);
    if !reboot && !listed && code != 0 {
        return InstallOutcome::Failed { code: Some(code), reason: tr!("instalador retornou código {code}", "the installer returned code {code}") };
    }
    if reboot {
        InstallOutcome::SuccessRebootRequired
    } else {
        InstallOutcome::Success
    }
}
