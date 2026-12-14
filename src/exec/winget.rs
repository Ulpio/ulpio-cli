//! Fallback pelo `winget.exe` para instaladores que o Ulpio não sabe rodar. Só o código de
//! saída é lido (a saída sai no idioma do Windows). A linha de comando é montada aqui, com o
//! ID e a versão validados: o helper elevado nunca executa argumentos vindos do pipe.

use crate::{tr, ts};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use crate::catalog::manifest::Scope;
use crate::exec::{CREATE_NO_WINDOW, InstallOutcome};
use crate::select::{InstallJob, JobAction, WingetMode};

/// Reinicialização necessária para concluir a instalação (`INSTALL_REBOOT_REQUIRED_TO_FINISH`).
const REBOOT_TO_FINISH: u32 = 0x8A15_0109;
/// O instalador concluiu e já iniciou a reinicialização (`INSTALL_REBOOT_INITIATED`).
const REBOOT_INITIATED: u32 = 0x8A15_010B;

/// Códigos conhecidos do winget (`doc/windows/package-manager/winget/returnCodes.md`).
const KNOWN_CODES: &[(u32, crate::lang::Text)] = &[
    (0x8A15_0010, crate::lang::Text::new("nenhum instalador aplicável a este sistema", "no installer applies to this system")),
    (0x8A15_0011, crate::lang::Text::new("hash do instalador diverge do manifest", "the installer hash does not match the manifest")),
    (0x8A15_0014, crate::lang::Text::new("pacote não encontrado", "package not found")),
    (0x8A15_002B, crate::lang::Text::new("nenhuma atualização aplicável", "no applicable update")),
    (0x8A15_003A, crate::lang::Text::new("bloqueado por política de grupo", "blocked by group policy")),
    (0x8A15_0056, crate::lang::Text::new("o instalador não pode rodar como administrador", "the installer cannot run as administrator")),
    (0x8A15_0061, crate::lang::Text::new("o pacote já está instalado", "the package is already installed")),
    (0x8A15_0101, crate::lang::Text::new("o aplicativo está em execução", "the application is running")),
    (0x8A15_0103, crate::lang::Text::new("arquivo em uso", "file in use")),
    (0x8A15_0104, crate::lang::Text::new("dependência ausente", "missing dependency")),
    (0x8A15_0105, crate::lang::Text::new("disco cheio", "disk full")),
    (0x8A15_0107, crate::lang::Text::new("sem conexão com a internet", "no internet connection")),
    (0x8A15_010A, crate::lang::Text::new("reinicie o PC e tente de novo", "restart the PC and try again")),
    (0x8A15_010B, crate::lang::Text::new("reinicialização iniciada", "restart started")),
    (0x8A15_010C, crate::lang::Text::new("instalação cancelada", "installation cancelled")),
    (0x8A15_010D, crate::lang::Text::new("outra versão já está instalada", "another version is already installed")),
    (0x8A15_010E, crate::lang::Text::new("uma versão mais nova já está instalada", "a newer version is already installed")),
    (0x8A15_010F, crate::lang::Text::new("bloqueado por política da organização", "blocked by organization policy")),
    (0x8A15_0110, crate::lang::Text::new("falha ao instalar as dependências", "could not install the dependencies")),
];

/// Motivo de falha de um job do fallback cujo ID ou versão o winget não aceitaria.
pub const INVALID_ARGS: crate::lang::Text = crate::lang::Text::new(
    "ID ou versão inválidos para o winget",
    "invalid ID or version for winget",
);

/// ID do pacote do winget no catálogo (o App Installer, que provê o `winget.exe`).
pub const WINGET_PACKAGE_ID: &str = "Microsoft.AppInstaller";

/// Motivo de falha de um job do fallback quando o winget não existe.
pub fn not_found_reason(reason: &str) -> String {
    tr!("instalador não suportado ({reason}) e o winget não foi encontrado para o fallback; rode ulpio repair winget", "unsupported installer ({reason}) and winget was not found for the fallback; run ulpio repair winget"
    )
}

/// `%LOCALAPPDATA%\Microsoft\WindowsApps\winget.exe` (o alias do App Installer) ou, sem ele,
/// o primeiro `winget.exe` do PATH.
pub fn winget_path() -> Option<PathBuf> {
    let alias = std::env::var_os("LOCALAPPDATA")
        .filter(|v| !v.is_empty())
        .map(|d| PathBuf::from(d).join(r"Microsoft\WindowsApps\winget.exe"));
    // O alias é um reparse point que só o CreateProcess resolve: confere a entrada, sem segui-la.
    let exists = |p: &PathBuf| p.is_absolute() && std::fs::symlink_metadata(p).is_ok();
    alias.filter(exists).or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join("winget.exe")).find(exists)
    })
}

/// Prazo do `winget --version`: um alias quebrado ou o primeiro uso pedindo aceite de termos
/// não pode travar o `install`/`repair`.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// Roda `cmd` (stdin nulo, stdout capturado, stderr descartado, sem janela) e devolve a saída se
/// ele terminar dentro de `limit`; senão mata o processo e devolve `None`. Erro ao iniciar: `None`.
/// Só para saídas curtas: o stdout não é lido durante a espera, então um filho que encha o pipe
/// trava e acaba morto como se tivesse estourado o prazo.
pub fn output_with_timeout(cmd: &mut Command, limit: Duration) -> Option<Output> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return child.wait_with_output().ok(),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Saída aparada de `winget --version` (exit 0), ou `None` se não há `winget.exe`, ele falha ou
/// passa de [`VERSION_TIMEOUT`].
pub fn version() -> Option<String> {
    let out = output_with_timeout(Command::new(winget_path()?).arg("--version"), VERSION_TIMEOUT)?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// ID e versão aceitos na linha de comando: `^[A-Za-z0-9][A-Za-z0-9._+-]*$`.
pub fn valid_token(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// Argumentos do winget para o job; `None` se não for um job do winget ou se o ID ou a
/// versão forem inválidos.
pub fn args(job: &InstallJob) -> Option<Vec<String>> {
    let JobAction::Winget { mode, scope } = &job.action else { return None };
    if !valid_token(&job.package_id) || !valid_token(&job.version) {
        return None;
    }
    let verb = match mode {
        WingetMode::Install => "install",
        WingetMode::Upgrade => "upgrade",
    };
    let mut a = vec![
        verb,
        "--id",
        &job.package_id,
        "--exact",
        "--version",
        &job.version,
        "--source",
        "winget",
        "--silent",
        "--disable-interactivity",
        "--accept-package-agreements",
        "--accept-source-agreements",
    ];
    match scope {
        Some(Scope::User) => a.extend(["--scope", "user"]),
        Some(Scope::Machine) => a.extend(["--scope", "machine"]),
        None => {}
    }
    Some(a.into_iter().map(String::from).collect())
}

/// Traduz o código de saída do winget.
pub fn outcome(code: i64) -> InstallOutcome {
    let code = code as u32;
    match code {
        0 => InstallOutcome::Success,
        REBOOT_TO_FINISH | REBOOT_INITIATED => InstallOutcome::SuccessRebootRequired,
        _ => {
            let mut reason = tr!("winget falhou (0x{code:08X})", "winget failed (0x{code:08X})");
            if let Some((_, name)) = KNOWN_CODES.iter().find(|(c, _)| *c == code) {
                reason.push_str(": ");
                reason.push_str(name.get());
            }
            InstallOutcome::Failed { code: Some(i64::from(code)), reason }
        }
    }
}

/// Roda o winget para o job, sem janela e sem ler a saída. Bloqueante.
pub fn run(job: &InstallJob) -> InstallOutcome {
    let Some(args) = args(job) else {
        return InstallOutcome::Failed { code: None, reason: INVALID_ARGS.into() };
    };
    let Some(winget) = winget_path() else {
        let reason = job.fallback_reason.as_deref().unwrap_or(ts!("motivo desconhecido", "unknown reason"));
        return InstallOutcome::Failed { code: None, reason: not_found_reason(reason) };
    };
    let status = Command::new(&winget)
        .args(&args)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status {
        Ok(s) => match s.code() {
            Some(c) => outcome(i64::from(c)),
            None => InstallOutcome::Failed { code: None, reason: ts!("winget encerrado sem código de saída", "winget ended without an exit code").into() },
        },
        Err(e) => InstallOutcome::Failed { code: None, reason: tr!("não foi possível executar o winget: {e}; rode ulpio repair winget", "could not run winget: {e}; run ulpio repair winget") },
    }
}
