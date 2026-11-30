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

pub fn install(paths: &Paths, job_id: &str, files: &[PortableFile], src: &Path, from_zip: bool) -> Result<()> {
    let id = safe_segment(job_id)?;
    // Valida tudo antes de tocar no disco.
    let mut targets = Vec::new();
    let dest = paths.apps_dir().join(id);
    for f in files {
        let alias = safe_segment(&f.alias)?;
        let target = if from_zip {
            let rel = f.rel_path.as_deref().context("caminho do executável dentro do zip não informado")?;
            rel_to_path(&dest, rel)?
        } else {
            dest.join(format!("{alias}.exe"))
        };
        targets.push((alias, target));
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
