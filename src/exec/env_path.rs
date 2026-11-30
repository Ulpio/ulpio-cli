//! Edição do PATH do usuário (HKCU\Environment).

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
        .context("abrindo HKCU\\Environment")?;
    let (existing, vtype) = match key.get_raw_value("Path") {
        Ok(v) => {
            let s = String::from_utf16_lossy(
                &v.bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>(),
            );
            (s.trim_end_matches('\0').to_string(), v.vtype)
        }
        Err(_) => (String::new(), REG_EXPAND_SZ),
    };
    let Some(new) = path_with_dir(&existing, &dir.to_string_lossy()) else {
        return Ok(false);
    };
    let vtype = if vtype == REG_SZ { REG_SZ } else { REG_EXPAND_SZ };
    let mut bytes: Vec<u8> = new.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect();
    bytes.shrink_to_fit();
    key.set_raw_value("Path", &RegValue { bytes: bytes.into(), vtype })
        .context("gravando PATH do usuário")?;
    broadcast_environment_change();
    Ok(true)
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
