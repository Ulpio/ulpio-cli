//! Edição do PATH do usuário (HKCU\Environment).

use crate::ts;
use std::path::Path;

use anyhow::{Context, Result};
use winreg::RegKey;
use winreg::RegValue;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ};

fn norm(s: &str) -> String {
    s.trim().trim_end_matches(['\\', '/']).to_lowercase()
}

/// Devolve o novo valor de PATH com `dir` anexado, ou `None` se já estiver presente.
pub fn path_with_dir(existing: &str, dir: &str) -> Option<String> {
    let want = norm(dir);
    if existing.split(';').any(|e| !e.trim().is_empty() && norm(e) == want) {
        return None;
    }
    let base = existing.trim_end_matches(';');
    Some(if base.is_empty() { dir.to_string() } else { format!("{base};{dir}") })
}

/// Garante que `dir` está no PATH do usuário. Devolve `true` se alterou.
pub fn ensure_user_path_contains(dir: &Path) -> Result<bool> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)
        .context(ts!("abrindo HKCU\\Environment", "opening HKCU\\Environment"))?;
    let (existing, vtype) = existing_path(key.get_raw_value("Path"))?;
    let Some(new) = path_with_dir(&existing, &dir.to_string_lossy()) else {
        return Ok(false);
    };
    let vtype = if vtype == REG_SZ { REG_SZ } else { REG_EXPAND_SZ };
    let mut bytes: Vec<u8> = new.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
    bytes.shrink_to_fit();
    key.set_raw_value("Path", &RegValue { bytes: bytes.into(), vtype })
        .context(ts!("gravando PATH do usuário", "writing the user PATH"))?;
    broadcast_environment_change();
    Ok(true)
}

/// `dir` está no PATH do usuário ou no deste processo (que inclui o da máquina).
pub fn is_on_path(dir: &Path) -> Result<bool> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey("Environment").context(ts!("abrindo HKCU\\Environment", "opening HKCU\\Environment"))?;
    let (user, _) = existing_path(key.get_raw_value("Path"))?;
    let process = std::env::var("PATH").unwrap_or_default();
    let dir = dir.to_string_lossy();
    Ok([user, process].iter().any(|p| path_with_dir(p, &dir).is_none()))
}

fn broadcast_environment_change() {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };
    let env: Vec<u16> = "Environment".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(env.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            5000,
            None,
        );
    }
}

/// Interpreta a leitura do valor `Path`: só "não encontrado" vale como PATH vazio;
/// qualquer outro erro aborta para nunca sobrescrever o PATH do usuário.
fn existing_path(r: std::io::Result<RegValue<'static>>) -> Result<(String, winreg::enums::RegType)> {
    match r {
        Ok(v) => {
            let s = String::from_utf16_lossy(
                &v.bytes.as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).collect::<Vec<_>>(),
            );
            Ok((s.trim_end_matches('\0').to_string(), v.vtype))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((String::new(), REG_EXPAND_SZ)),
        Err(e) => Err(e).context(ts!("lendo PATH do usuário", "reading the user PATH")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error, ErrorKind};

    #[test]
    fn not_found_is_empty_other_errors_abort() {
        let (s, t) = existing_path(Err(Error::from(ErrorKind::NotFound))).unwrap();
        assert!(s.is_empty() && t == REG_EXPAND_SZ);
        assert!(existing_path(Err(Error::from(ErrorKind::PermissionDenied))).is_err());
        let v = RegValue { bytes: "abc".encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>().into(), vtype: REG_SZ };
        assert_eq!(existing_path(Ok(v)).unwrap().0, "abc");
    }
}
