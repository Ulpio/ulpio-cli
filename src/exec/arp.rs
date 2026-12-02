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
    // Até o `ulpio remove` existir (P3), o Desinstalar de Configurações falharia.
    k.set_value("NoRemove", &1u32)?;
    k.set_value("UlpioPackageId", &rec.id)?;
    Ok(())
}
