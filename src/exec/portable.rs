//! Instalação de apps portáteis: cópia/extração para `apps/{id}` e, em `bin/`, hardlinks (exe
//! sozinho na pasta) ou atalhos [`crate::shim`] (exe com DLLs/arquivos ao lado).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::paths::{Paths, safe_segment};
use crate::select::PortableFile;
use crate::shim::{SHIM_EXT, read_shim, write_shim};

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

/// `.shim` de `bin/` que aponta para dentro de `dest` (um atalho deste pacote).
fn shim_into(shim: &Path, dest: &Path) -> bool {
    read_shim(shim).is_some_and(|t| t.starts_with(dest))
}

/// Um link em `bin/` só pode ser substituído se for hardlink de um arquivo em `apps/{id}` ou
/// atalho com `.shim` para `apps/{id}` (a instalação anterior deste mesmo pacote); qualquer
/// outro arquivo pertence a outro programa.
fn check_alias_free(link: &Path, alias: &str, owned: &[(u32, u64)], dest: &Path) -> Result<()> {
    let shim = link.with_extension(SHIM_EXT);
    if shim.exists() {
        return if shim_into(&shim, dest) { Ok(()) } else { bail!("o comando '{alias}' já pertence a outro programa") };
    }
    if !link.exists() {
        return Ok(());
    }
    match file_identity(link) {
        Some(id) if owned.contains(&id) => Ok(()),
        _ => bail!("o comando '{alias}' já pertence a outro programa"),
    }
}

/// O exe tem outros arquivos na mesma pasta (DLLs, dados): um hardlink em `bin/` não os acharia.
fn needs_shim(target: &Path) -> bool {
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else { return false };
    std::fs::read_dir(dir)
        .map(|rd| rd.flatten().any(|e| !e.file_name().eq_ignore_ascii_case(name)))
        .unwrap_or(false)
}

/// `bin/<alias>.exe` como atalho: o próprio ulpio (hardlink; cópia se estiver em outro volume)
/// mais `bin/<alias>.shim` com o caminho do exe real.
fn make_shim(bin: &Path, alias: &str, link: &Path, target: &Path) -> Result<()> {
    let me = std::env::current_exe().context("localizando o ulpio.exe para o atalho")?;
    if std::fs::hard_link(&me, link).is_err() {
        std::fs::copy(&me, link).with_context(|| format!("criando atalho {}", link.display()))?;
    }
    write_shim(bin, alias, target).with_context(|| format!("criando {}.{SHIM_EXT}", alias))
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
        check_alias_free(&paths.bin_dir().join(format!("{alias}.exe")), alias, &owned, &dest)?;
    }

    // A versão nova vai para uma pasta à parte e só troca de lugar com a antiga depois de
    // extraída e conferida: um zip ruim ou um disco cheio não deixam o usuário sem o app.
    let apps = paths.apps_dir();
    std::fs::create_dir_all(&apps)?;
    remove_leftovers(&apps, id);
    let staging = apps.join(format!(".new-{id}-{}", std::process::id()));
    let staged = (|| -> Result<()> {
        std::fs::create_dir_all(&staging)?;
        if from_zip {
            extract_zip(src, &staging)?;
        } else {
            for (alias, _) in &targets {
                let t = staging.join(format!("{alias}.exe"));
                std::fs::copy(src, &t).with_context(|| format!("copiando para {}", t.display()))?;
            }
        }
        for (_, target) in &targets {
            let rel = target.strip_prefix(&dest).expect("alvo dentro do diretório do app");
            if !staging.join(rel).is_file() {
                bail!("arquivo não encontrado após a instalação: {}", target.display());
            }
        }
        Ok(())
    })();
    if let Err(e) = staged {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let old = apps.join(format!(".old-{id}-{}", std::process::id()));
    if dest.exists()
        && let Err(e) = std::fs::rename(&dest, &old)
    {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e).with_context(|| format!("substituindo {} (algum arquivo dele está em uso?)", dest.display()));
    }
    if let Err(e) = std::fs::rename(&staging, &dest) {
        let _ = std::fs::rename(&old, &dest);
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e).with_context(|| format!("instalando em {}", dest.display()));
    }
    let _ = std::fs::remove_dir_all(&old);

    std::fs::create_dir_all(paths.bin_dir())?;
    for (alias, target) in &targets {
        let link = paths.bin_dir().join(format!("{alias}.exe"));
        let shim = link.with_extension(SHIM_EXT);
        for old in [&link, &shim] {
            if old.exists() {
                std::fs::remove_file(old).with_context(|| format!("removendo {}", old.display()))?;
            }
        }
        if from_zip && needs_shim(target) {
            make_shim(&paths.bin_dir(), alias, &link, target)?;
        } else {
            std::fs::hard_link(target, &link).with_context(|| format!("criando link {}", link.display()))?;
        }
    }
    Ok(())
}

/// Pastas `.new-<id>-*` e `.old-<id>-*` de uma instalação interrompida (queda, Ctrl-C duplo).
fn remove_leftovers(apps: &Path, id: &str) {
    let Ok(rd) = std::fs::read_dir(apps) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let lid = id.to_lowercase();
        let ours = [".new-", ".old-"].iter().any(|p| {
            name.strip_prefix(p)
                .and_then(|r| r.strip_prefix(&lid))
                .and_then(|r| r.strip_prefix('-'))
                .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
        });
        if ours {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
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
        .filter(|p| {
            if !p.is_file() {
                return false;
            }
            let is_shim = p.extension().is_some_and(|e| e.eq_ignore_ascii_case(SHIM_EXT));
            let shim = if is_shim { p.clone() } else { p.with_extension(SHIM_EXT) };
            if shim.exists() {
                // Atalho: o .exe é o próprio ulpio; quem diz o dono é o .shim.
                return shim_into(&shim, &dest);
            }
            file_identity(p).is_some_and(|i| owned.contains(&i))
        })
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
