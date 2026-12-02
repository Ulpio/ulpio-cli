//! Instalação de apps portáteis: cópia/extração para `apps/{id}` e hardlinks em `bin/`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::paths::{Paths, safe_segment};
use crate::select::PortableFile;

fn rel_to_path(base: &Path, rel: &str) -> Result<PathBuf> {
    let mut p = base.to_path_buf();
    let mut any = false;
    for seg in rel.split(['/', '\\']) {
        p.push(safe_segment(seg)?);
        any = true;
    }
    if !any {
        bail!("caminho relativo vazio");
    }
    Ok(p)
}

/// Identidade de um arquivo no volume (serial do volume + índice): dois hardlinks do mesmo
/// arquivo têm a mesma identidade.
fn file_identity(path: &Path) -> Option<(u32, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let f = std::fs::File::open(path).ok()?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut info) }.ok()?;
    Some((info.dwVolumeSerialNumber, (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow)))
}

fn collect_identities(dir: &Path, out: &mut Vec<(u32, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => collect_identities(&p, out),
            Ok(t) if t.is_file() => out.extend(file_identity(&p)),
            _ => {}
        }
    }
}

/// Um link em `bin/` só pode ser substituído se for hardlink de um arquivo em `apps/{id}`
/// (a instalação anterior deste mesmo pacote); qualquer outro arquivo pertence a outro programa.
fn check_alias_free(link: &Path, alias: &str, owned: &[(u32, u64)]) -> Result<()> {
    if !link.exists() {
        return Ok(());
    }
    match file_identity(link) {
        Some(id) if owned.contains(&id) => Ok(()),
        _ => bail!("o comando '{alias}' já pertence a outro programa"),
    }
}

pub fn install(paths: &Paths, job_id: &str, files: &[PortableFile], src: &Path, from_zip: bool) -> Result<()> {
    let id = safe_segment(job_id)?;
    // Valida tudo antes de tocar no disco.
    let mut targets = Vec::new();
    let dest = paths.apps_dir().join(id);
    for f in files {
        let alias = safe_segment(&f.alias)?;
        if alias.eq_ignore_ascii_case("ulpio") {
            bail!("o comando 'ulpio' é reservado e não pode ser usado como alias");
        }
        let target = if from_zip {
            let rel = f.rel_path.as_deref().context("caminho do executável dentro do zip não informado")?;
            rel_to_path(&dest, rel)?
        } else {
            dest.join(format!("{alias}.exe"))
        };
        targets.push((alias, target));
    }

    let mut owned = Vec::new();
    collect_identities(&dest, &mut owned);
    for (alias, _) in &targets {
        check_alias_free(&paths.bin_dir().join(format!("{alias}.exe")), alias, &owned)?;
    }

    if dest.exists() {
        std::fs::remove_dir_all(&dest).with_context(|| format!("removendo {}", dest.display()))?;
    }
    std::fs::create_dir_all(&dest)?;
    if from_zip {
        extract_zip(src, &dest)?;
    } else {
        for (_, target) in &targets {
            std::fs::copy(src, target).with_context(|| format!("copiando para {}", target.display()))?;
        }
    }

    std::fs::create_dir_all(paths.bin_dir())?;
    for (alias, target) in &targets {
        if !target.is_file() {
            bail!("arquivo não encontrado após a instalação: {}", target.display());
        }
        let link = paths.bin_dir().join(format!("{alias}.exe"));
        if link.exists() {
            std::fs::remove_file(&link).with_context(|| format!("removendo {}", link.display()))?;
        }
        std::fs::hard_link(target, &link).with_context(|| format!("criando link {}", link.display()))?;
    }
    Ok(())
}

fn extract_zip(src: &Path, dest: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(src)?).context("abrindo zip")?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else {
            bail!("entrada de zip com caminho inseguro: {:?}", entry.name());
        };
        let out = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
        } else {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut f = std::fs::File::create(&out)?;
            std::io::copy(&mut entry, &mut f)?;
        }
    }
    Ok(())
}

/// Links de `bin/` que são hardlinks de arquivos em `apps/{id}` (os aliases do pacote).
/// Vazio se o diretório não existe ou o ID é inválido.
pub fn owned_links(paths: &Paths, id: &str) -> Vec<PathBuf> {
    let Ok(id) = safe_segment(id) else { return Vec::new() };
    let dest = paths.apps_dir().join(id);
    let mut owned = Vec::new();
    collect_identities(&dest, &mut owned);
    if owned.is_empty() {
        return Vec::new();
    }
    let Ok(rd) = std::fs::read_dir(paths.bin_dir()) else { return Vec::new() };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && file_identity(p).is_some_and(|i| owned.contains(&i)))
        .collect()
}

/// Remove `apps/{id}` e os links de `bin/` que apontam para arquivos dele; links de outros
/// programas ficam intactos. Diretório ausente não é erro. O diretório sai primeiro: se o app
/// estiver travado, os links continuam no lugar.
pub fn uninstall(paths: &Paths, id: &str) -> Result<()> {
    let id = safe_segment(id)?;
    let dest = paths.apps_dir().join(id);
    if !dest.exists() {
        return Ok(());
    }
    let links = owned_links(paths, id);
    std::fs::remove_dir_all(&dest).with_context(|| format!("removendo {}", dest.display()))?;
    for p in links {
        std::fs::remove_file(&p).with_context(|| format!("removendo {}", p.display()))?;
    }
    Ok(())
}
