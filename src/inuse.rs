//! Detecção de "em uso": um app com processo rodando a partir do seu diretório de instalação.

use crate::{tr, ts};
use std::path::{Component, Path, PathBuf};

use crate::installed::ArpEntry;

/// Forma comparável: minúsculas, `\` como separador, sem barra final.
fn norm(p: &Path) -> String {
    let s = p.to_string_lossy().to_lowercase().replace('/', "\\");
    s.trim_end_matches('\\').to_string()
}

fn is_drive_root(p: &Path) -> bool {
    !p.components().any(|c| matches!(c, Component::Normal(_) | Component::ParentDir))
}

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Diretórios genéricos exatos (`exact`) e raízes cujo conteúdo todo é genérico (`under`).
fn generic_dirs() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut exact: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "APPDATA"].iter().filter_map(|n| env_dir(n)).collect();
    if let Some(local) = env_dir("LOCALAPPDATA") {
        exact.push(local.join("Programs"));
        exact.push(local);
    }
    let under = env_dir("windir").into_iter().chain(env_dir("SystemRoot")).collect();
    (exact, under)
}

/// Diretório do app: `install_location`, senão o pai de `display_icon`; `None` se for genérico.
pub fn app_dir(e: &ArpEntry) -> Option<PathBuf> {
    let (exact, under) = generic_dirs();
    app_dir_with(e, &exact, &under)
}

/// Expande `%VAR%` em `loc` (ex.: `DefaultInstallLocation` do manifest); `None` se alguma
/// variável não existir ou se o resultado for um diretório genérico (mesmas regras de [`app_dir`]).
pub fn expand_install_location(loc: &str) -> Option<PathBuf> {
    let (exact, under) = generic_dirs();
    let mut out = String::new();
    let mut rest = loc.trim();
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let j = tail.find('%')?;
        let val = std::env::var(&tail[..j]).ok().filter(|v| !v.is_empty())?;
        out.push_str(&val);
        rest = &tail[j + 1..];
    }
    out.push_str(rest);
    let dir = PathBuf::from(out);
    generic_filter(dir, &exact, &under)
}

/// Descarta diretório vazio, raiz de unidade ou genérico.
fn generic_filter(dir: PathBuf, exact: &[PathBuf], under: &[PathBuf]) -> Option<PathBuf> {
    let n = norm(&dir);
    if n.is_empty() || is_drive_root(&dir) {
        return None;
    }
    if exact.iter().any(|g| norm(g) == n) || under.iter().any(|g| contains(&norm(g), &n)) {
        return None;
    }
    Some(dir)
}

/// Como [`app_dir`], com os diretórios genéricos informados (testável sem depender da máquina).
pub fn app_dir_with(e: &ArpEntry, exact: &[PathBuf], under: &[PathBuf]) -> Option<PathBuf> {
    let dir = match &e.install_location {
        Some(l) if !norm(l).is_empty() => l.clone(),
        _ => e.display_icon.as_ref()?.parent()?.to_path_buf(),
    };
    generic_filter(dir, exact, under)
}

/// `path` (normalizado) é `dir` ou está abaixo dele, respeitando o limite de componente.
fn contains(dir: &str, path: &str) -> bool {
    path == dir || (path.starts_with(dir) && path.as_bytes().get(dir.len()) == Some(&b'\\'))
}

/// Algum executável em `running` está dentro de `dir`.
pub fn is_in_use(dir: &Path, running: &[PathBuf]) -> bool {
    let d = norm(dir);
    !d.is_empty() && running.iter().any(|r| contains(&d, &norm(r)))
}

/// `exe` é exatamente um dos executáveis em `running` (sem diferenciar maiúsculas).
pub fn is_running(exe: &Path, running: &[PathBuf]) -> bool {
    let n = norm(exe);
    !n.is_empty() && running.iter().any(|r| norm(r) == n)
}

/// Detecção de "em uso" comum a `update` e `remove`: processo rodando do diretório do app,
/// do diretório padrão do manifest (`default_loc`, pode ter `%VAR%`) ou, para portáteis, de
/// `apps\<id>` (`portable_dir`) ou de um alias em `bin\` (hard link: o processo aparece com o
/// caminho do link). Devolve os processos encontrados; vazio se o app está fechado.
pub fn app_processes(
    entry: &ArpEntry,
    default_loc: Option<&str>,
    portable_dir: Option<&Path>,
    links: &[PathBuf],
    running: &[PathBuf],
) -> Vec<PathBuf> {
    // MSI sem InstallLocation/DisplayIcon: o manifest informa o diretório padrão.
    let dirs = [app_dir(entry), default_loc.and_then(expand_install_location), portable_dir.map(Path::to_path_buf)];
    running
        .iter()
        .filter(|r| {
            let one = std::slice::from_ref(*r);
            dirs.iter().flatten().any(|d| is_in_use(d, one)) || links.iter().any(|l| is_running(l, one))
        })
        .cloned()
        .collect()
}

/// Quantos processos diferentes a mensagem cita pelo nome.
const NAMED_PROCESSES: usize = 3;

/// Motivo do pulo, com o que fechar: "em uso por git.exe e bash.exe; feche e repita o comando".
/// `None` se o app está fechado.
pub fn in_use_reason(processes: &[PathBuf]) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    for p in processes {
        let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned();
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    if names.len() > NAMED_PROCESSES {
        let rest = names.len() - NAMED_PROCESSES;
        names.truncate(NAMED_PROCESSES);
        names.push(tr!("mais {rest}", "{rest} more"));
    }
    let them = if names.len() > 1 { "them" } else { "it" };
    let last = names.pop()?;
    let list = if names.is_empty() { last } else { format!("{} {} {last}", names.join(", "), ts!("e", "and")) };
    Some(tr!("em uso por {list}; feche e repita o comando", "in use by {list}; close {them} and run the command again"))
}

/// Executáveis dos processos em execução (os que não puderem ser abertos são ignorados).
pub fn running_executables() -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    struct Handle(HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    let mut out = Vec::new();
    let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return out };
    let snap = Handle(snap);
    let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    if unsafe { Process32FirstW(snap.0, &mut e) }.is_err() {
        return out;
    }
    loop {
        if let Ok(h) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) } {
            let h = Handle(h);
            let mut buf = vec![0u16; 32768];
            let mut len = buf.len() as u32;
            let ok = unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_FORMAT(0), PWSTR(buf.as_mut_ptr()), &mut len) };
            if ok.is_ok() {
                out.push(PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize])));
            }
        }
        if unsafe { Process32NextW(snap.0, &mut e) }.is_err() {
            break;
        }
    }
    out
}
