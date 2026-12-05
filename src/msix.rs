//! Pacotes MSIX/AppX do usuário: inventário (via `PackageManager`) e conversão para `ArpEntry`.

use std::path::PathBuf;

use windows::ApplicationModel::{Package, PackageSignatureKind};
use windows::Management::Deployment::PackageManager;
use windows::core::HSTRING;

use crate::catalog::manifest::Scope;
use crate::installed::ArpEntry;

/// Um pacote MSIX instalado para o usuário atual.
#[derive(Debug, Clone)]
pub struct MsixPackage {
    pub family_name: String,
    pub full_name: String,
    pub display_name: String,
    pub publisher: String,
    /// `a.b.c.d`.
    pub version: String,
    pub install_location: Option<PathBuf>,
    pub is_framework: bool,
    pub is_resource: bool,
    /// Assinatura de sistema (componentes do Windows).
    pub system: bool,
}

/// Entradas de inventário dos pacotes: sem frameworks, pacotes de recursos e componentes do sistema.
pub fn to_entries(pkgs: Vec<MsixPackage>) -> Vec<ArpEntry> {
    pkgs.into_iter()
        .filter(|p| !p.is_framework && !p.is_resource && !p.system)
        .map(|p| ArpEntry {
            key_name: p.full_name,
            display_name: p.display_name,
            display_version: Some(p.version),
            publisher: Some(p.publisher).filter(|s| !s.is_empty()),
            install_location: p.install_location,
            display_icon: None,
            scope: Scope::User,
            ulpio_id: None,
            msi: false,
            wow32: false,
            msix: Some(p.family_name),
            uninstall: Default::default(),
        })
        .collect()
}

fn read_package(p: &Package) -> windows::core::Result<MsixPackage> {
    let id = p.Id()?;
    let v = id.Version()?;
    Ok(MsixPackage {
        family_name: id.FamilyName()?.to_string_lossy(),
        full_name: id.FullName()?.to_string_lossy(),
        // DisplayName/PublisherDisplayName falham em pacotes sem manifesto visual: caem para o nome.
        display_name: p.DisplayName().map(|s| s.to_string_lossy()).ok().filter(|s| !s.is_empty()).unwrap_or(id.Name()?.to_string_lossy()),
        publisher: p.PublisherDisplayName().map(|s| s.to_string_lossy()).unwrap_or_default(),
        version: format!("{}.{}.{}.{}", v.Major, v.Minor, v.Build, v.Revision),
        install_location: p.InstalledPath().ok().map(|s| PathBuf::from(s.to_string_lossy())).filter(|p| !p.as_os_str().is_empty()),
        is_framework: p.IsFramework()?,
        is_resource: p.IsResourcePackage()?,
        system: p.SignatureKind()? == PackageSignatureKind::System,
    })
}

/// Pacotes MSIX instalados para o usuário atual. Qualquer erro devolve lista vazia; um pacote
/// que não pode ser lido é pulado.
pub fn read_packages() -> Vec<MsixPackage> {
    let Ok(pm) = PackageManager::new() else {
        return Vec::new();
    };
    let Ok(found) = pm.FindPackagesByUserSecurityId(&HSTRING::new()) else {
        return Vec::new();
    };
    found.into_iter().filter_map(|p| read_package(&p).ok()).collect()
}
