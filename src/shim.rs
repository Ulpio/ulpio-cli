//! Atalho de comando para apps portáteis que têm arquivos ao lado do `.exe` (DLLs, dados).
//!
//! Um hardlink em `bin\` faria o Windows procurar as DLLs em `bin\` (o diretório do caminho
//! usado para iniciar o processo) e o app não abriria (`0xC0000135`). Nesse caso o atalho é o
//! próprio `ulpio.exe` (hardlink ou cópia em `bin\<alias>.exe`) com `bin\<alias>.shim` contendo o
//! caminho do exe real: rodando com outro nome, o ulpio só repassa a linha de comando, a
//! entrada/saída e o código de saída.

use crate::tr;
use std::path::{Path, PathBuf};

/// Extensão do arquivo com o caminho do exe real, ao lado do atalho.
pub const SHIM_EXT: &str = "shim";

/// Caminho do exe real gravado num `.shim` (UTF-8, uma linha). `None` se não existe ou é inválido.
pub fn read_shim(shim: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(shim).ok()?;
    let line = text.lines().next()?.trim();
    let p = PathBuf::from(line);
    p.is_absolute().then_some(p)
}

/// Grava o `.shim` de `alias` em `bin` apontando para `target`.
pub fn write_shim(bin: &Path, alias: &str, target: &Path) -> std::io::Result<()> {
    std::fs::write(bin.join(format!("{alias}.{SHIM_EXT}")), format!("{}\n", target.display()))
}

/// Os argumentos da linha de comando do Windows sem o `argv[0]`, como foram digitados (as
/// regras de aspas do programa de destino podem não ser as do Rust; repassar cru é o seguro).
pub fn args_tail(cmdline: &str) -> &str {
    let s = cmdline.trim_start_matches([' ', '\t']);
    let rest = match s.strip_prefix('"') {
        Some(q) => q.find('"').map_or("", |i| &q[i + 1..]),
        None => s.find([' ', '\t']).map_or("", |i| &s[i..]),
    };
    rest.trim_start_matches([' ', '\t'])
}

extern "system" fn swallow_ctrl(_: u32) -> windows::core::BOOL {
    // O filho recebe o Ctrl-C sozinho (mesmo console); o atalho só espera ele terminar.
    windows::core::BOOL(1)
}

/// Roda `cmd` no mesmo console e devolve o código de saída. Daqui em diante o Ctrl-C fica por
/// conta do filho: este processo só espera.
pub fn run_waiting(mut cmd: std::process::Command) -> std::io::Result<i32> {
    // Uma rotina própria (não `NULL`): ignorar com `NULL` seria herdado pelo filho.
    unsafe {
        let _ = windows::Win32::System::Console::SetConsoleCtrlHandler(Some(swallow_ctrl), true);
    }
    Ok(cmd.status()?.code().unwrap_or(1))
}

/// Roda `target` com `tail` como argumentos crus, herdando console e diretório, e devolve o
/// código de saída dele; `Err` se não conseguiu iniciar.
pub fn run_shim(target: &Path, tail: &str) -> std::io::Result<i32> {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(target);
    if !tail.is_empty() {
        cmd.raw_arg(tail);
    }
    run_waiting(cmd)
}

/// Se este processo é um atalho (`bin\<alias>.exe` com `<alias>.shim` ao lado), roda o exe real
/// e devolve o código de saída. `None`: é o ulpio de verdade. Só o `main` chama: numa falha, escolhe
/// o idioma do processo, que nenhum comando escolheu ainda.
pub fn run_if_shim() -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    if exe.file_stem()?.to_string_lossy().eq_ignore_ascii_case("ulpio") {
        return None;
    }
    let target = read_shim(&exe.with_extension(SHIM_EXT))?;
    let cmdline = unsafe { windows::Win32::System::Environment::GetCommandLineW().to_string() }.unwrap_or_default();
    Some(run_shim(&target, args_tail(&cmdline)).unwrap_or_else(|e| {
        crate::lang::init();
        eprintln!("{}", tr!("ulpio: não foi possível executar {}: {e}", "ulpio: could not run {}: {e}", target.display()));
        1
    }))
}
