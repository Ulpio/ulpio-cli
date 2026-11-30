//! Execução local de instalações: instaladores silenciosos e apps portáteis.

pub mod env_path;
pub mod portable;

use std::fs::File;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};

use crate::paths::{Paths, safe_segment};
use crate::select::{InstallJob, JobAction};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
        JobAction::Run { via_msiexec, raw_args } => {
            let log = log_path(paths, id);
            if *via_msiexec {
                let args = format!(
                    "/i \"{}\" {} /l*v \"{}\"",
                    file.display(),
                    raw_args,
                    msi_log_path(paths, id).display()
                );
                run_installer_logged(Path::new("msiexec.exe"), &args, &job.success_codes, log.as_deref())
            } else {
                run_installer_logged(file, raw_args, &job.success_codes, log.as_deref())
            }
        }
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
        Err(e) => {
            return InstallOutcome::Failed {
                code: None,
                reason: format!("não foi possível executar o instalador: {e}"),
            };
        }
    };
    let Some(raw) = status.code() else {
        return InstallOutcome::Failed { code: None, reason: "instalador encerrado sem código de saída".into() };
    };
    let code = raw as u32 as i64;
    let reboot = matches!(code, 3010 | 1641);
    if !reboot && !success_codes.contains(&code) && code != 0 {
        return InstallOutcome::Failed { code: Some(code), reason: format!("instalador retornou código {code}") };
    }
    if reboot {
        InstallOutcome::SuccessRebootRequired
    } else {
        InstallOutcome::Success
    }
}
