//! Entrada em Apps & Features (HKCU) para apps portáteis instalados pelo Ulpio.

use std::path::PathBuf;

use anyhow::Result;
use winreg::RegKey;

pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableArp {
    pub id: String,
    pub name: String,
    pub version: String,
    pub install_dir: PathBuf,
    pub ulpio_exe: PathBuf,
}

/// Cria (ou sobrescreve) a subchave `Ulpio_<id>` sob `base`.
pub fn write_portable_entry(base: &RegKey, rec: &PortableArp) -> Result<()> {
    let (k, _) = base.create_subkey(format!("Ulpio_{}", rec.id))?;
    k.set_value("DisplayName", &rec.name)?;
    k.set_value("DisplayVersion", &rec.version)?;
    k.set_value("Publisher", &"Ulpio")?;
    k.set_value("InstallLocation", &rec.install_dir.display().to_string())?;
    k.set_value(
        "UninstallString",
        &format!("\"{}\" remove {}", rec.ulpio_exe.display(), rec.id),
    )?;
    k.set_value("NoModify", &1u32)?;
    k.set_value("NoRepair", &1u32)?;
    // Entradas do P2 traziam `NoRemove=1`; agora o Desinstalar chama `ulpio remove`.
    match k.delete_value("NoRemove") {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    k.set_value("UlpioPackageId", &rec.id)?;
    Ok(())
}

/// Apaga `NoRemove` de toda subchave `Ulpio_*` sob `base` (entradas do P2 não tinham botão
/// Desinstalar) e devolve quantas mudou. Falha numa chave não impede as outras.
pub fn clear_legacy_no_remove(base: &RegKey) -> usize {
    use winreg::enums::{KEY_READ, KEY_SET_VALUE};
    let mut changed = 0;
    for name in base.enum_keys().flatten().filter(|n| n.starts_with("Ulpio_")) {
        let Ok(k) = base.open_subkey_with_flags(&name, KEY_READ | KEY_SET_VALUE) else { continue };
        if k.delete_value("NoRemove").is_ok() {
            changed += 1;
        }
    }
    changed
}

/// Apaga a subchave `Ulpio_<id>` sob `base`; ausente não é erro.
pub fn delete_portable_entry(base: &RegKey, id: &str) -> Result<()> {
    match base.delete_subkey_all(format!("Ulpio_{id}")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
