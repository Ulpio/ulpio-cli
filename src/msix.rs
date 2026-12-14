//! Pacotes MSIX/AppX do usuário: inventário (via `PackageManager`) e conversão para `ArpEntry`.

use crate::{tr, ts};
use std::path::{Path, PathBuf};

use windows::ApplicationModel::{Package, PackageSignatureKind};
use windows::Foundation::Uri;
use windows::Management::Deployment::{DeploymentOptions, DeploymentResult, PackageManager, PackageTypes};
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

fn entry(p: MsixPackage) -> ArpEntry {
    ArpEntry {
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
    }
}

/// Entradas de inventário dos pacotes: sem frameworks, pacotes de recursos e componentes do sistema.
pub fn to_entries(pkgs: Vec<MsixPackage>) -> Vec<ArpEntry> {
    pkgs.into_iter().filter(|p| !p.is_framework && !p.is_resource && !p.system).map(entry).collect()
}

/// Entradas só dos frameworks (`Microsoft.UI.Xaml.*`, `Microsoft.VCLibs.*`...), para conferir
/// dependências; ficam fora do inventário de `list`, `update` e `remove`.
pub fn framework_entries(pkgs: Vec<MsixPackage>) -> Vec<ArpEntry> {
    pkgs.into_iter().filter(|p| p.is_framework && !p.is_resource).map(entry).collect()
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

/// Só os frameworks MSIX instalados para o usuário atual (consulta filtrada pelo
/// `PackageManager`, sem reler o inventário todo). Qualquer erro devolve lista vazia.
pub fn read_frameworks() -> Vec<MsixPackage> {
    let Ok(pm) = PackageManager::new() else {
        return Vec::new();
    };
    let Ok(found) = pm.FindPackagesByUserSecurityIdWithPackageTypes(&HSTRING::new(), PackageTypes::Framework) else {
        return Vec::new();
    };
    found.into_iter().filter_map(|p| read_package(&p).ok()).collect()
}

/// `file:///` do caminho absoluto `file`: barras normais e `%`, espaço, `#` e `?` codificados
/// (o perfil do usuário pode ter espaços).
pub fn file_uri(file: &Path) -> String {
    let mut uri = String::from("file:///");
    for c in file.to_string_lossy().replace('\\', "/").chars() {
        match c {
            '%' => uri.push_str("%25"),
            ' ' => uri.push_str("%20"),
            '#' => uri.push_str("%23"),
            '?' => uri.push_str("%3F"),
            c => uri.push(c),
        }
    }
    uri
}

/// Texto do erro e HRESULT em hexadecimal.
fn describe(error_text: &str, code: windows::core::HRESULT) -> String {
    let text = error_text.trim();
    let text = if text.is_empty() { ts!("falha na implantação do pacote", "package deployment failed") } else { text };
    format!("{text} (0x{:08X})", code.0 as u32)
}

fn finish(r: windows::core::Result<DeploymentResult>) -> Result<(), String> {
    match r {
        Err(e) => Err(describe(&e.message(), e.code())),
        Ok(res) => {
            // Sem o código não há como saber se a implantação deu certo: conta como falha.
            let code = match res.ExtendedErrorCode() {
                Ok(c) => c,
                Err(e) => return Err(describe(ts!("não foi possível ler o resultado da implantação", "could not read the deployment result"), e.code())),
            };
            if code.is_ok() {
                Ok(())
            } else {
                Err(describe(&res.ErrorText().map(|s| s.to_string_lossy()).unwrap_or_default(), code))
            }
        }
    }
}

/// Extrai só a entrada `rel` de `zip` para `dest_dir\<nome do arquivo>` e devolve o caminho.
/// `rel` casa com `\` trocado por `/` e sem diferenciar maiúsculas; o caminho nunca sai de `dest_dir`.
pub fn extract_nested(zip: &Path, rel: &str, dest_dir: &Path) -> Result<PathBuf, String> {
    let norm = |s: &str| s.replace('\\', "/").to_ascii_lowercase();
    let invalid = || tr!("caminho inválido no zip: {rel}", "invalid path in the zip: {rel}");
    let want = norm(rel);
    if want.split('/').any(|c| c == "..") {
        return Err(invalid());
    }
    let file = std::fs::File::open(zip).map_err(|e| tr!("abrindo {}: {e}", "opening {}: {e}", zip.display()))?;
    let mut archive = ::zip::ZipArchive::new(file).map_err(|e| tr!("zip inválido: {e}", "invalid zip: {e}"))?;
    let idx = (0..archive.len())
        .find(|&i| archive.by_index_raw(i).is_ok_and(|e| !e.is_dir() && e.name().is_ok_and(|n| norm(&n) == want)))
        .ok_or_else(|| tr!("arquivo {rel} não encontrado no zip", "file {rel} not found in the zip"))?;
    let mut entry = archive.by_index(idx).map_err(|e| tr!("lendo {rel} do zip: {e}", "reading {rel} from the zip: {e}"))?;
    let name = entry
        .enclosed_name()
        .and_then(|p| p.file_name().map(|n| n.to_owned()))
        .ok_or_else(invalid)?;
    std::fs::create_dir_all(dest_dir).map_err(|e| tr!("criando {}: {e}", "creating {}: {e}", dest_dir.display()))?;
    let out = dest_dir.join(name);
    let mut f = std::fs::File::create(&out).map_err(|e| tr!("criando {}: {e}", "creating {}: {e}", out.display()))?;
    std::io::copy(&mut entry, &mut f).map_err(|e| tr!("extraindo {rel}: {e}", "extracting {rel}: {e}"))?;
    Ok(out)
}

/// Instala (ou atualiza) o pacote em `file` para o usuário atual, fechando o app se estiver aberto.
/// Bloqueante.
pub fn add_package(file: &Path) -> Result<(), String> {
    let run = || -> windows::core::Result<DeploymentResult> {
        let uri = Uri::CreateUri(&HSTRING::from(file_uri(file)))?;
        PackageManager::new()?.AddPackageAsync(&uri, None, DeploymentOptions::ForceTargetApplicationShutdown)?.join()
    };
    finish(run())
}

/// Remove o pacote `full_name` (PackageFullName) do usuário atual. Bloqueante.
pub fn remove_package(full_name: &str) -> Result<(), String> {
    let run = || -> windows::core::Result<DeploymentResult> {
        PackageManager::new()?.RemovePackageAsync(&HSTRING::from(full_name))?.join()
    };
    finish(run())
}
