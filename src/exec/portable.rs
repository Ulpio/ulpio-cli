//! Instalação de apps portáteis: cópia/extração para `apps/{id}` e, em `bin/`, hardlinks (exe
//! sozinho na pasta) ou atalhos [`crate::shim`] (exe com DLLs/arquivos ao lado).

use crate::{tr, ts};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::exec::portable_files::{self, Record};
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
        bail!(tr!("caminho relativo vazio", "empty relative path"));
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
        return if shim_into(&shim, dest) { Ok(()) } else { bail!(tr!("o comando '{alias}' já pertence a outro programa", "the command '{alias}' already belongs to another program")) };
    }
    if !link.exists() {
        return Ok(());
    }
    match file_identity(link) {
        Some(id) if owned.contains(&id) => Ok(()),
        _ => bail!(tr!("o comando '{alias}' já pertence a outro programa", "the command '{alias}' already belongs to another program")),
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
    let me = std::env::current_exe().context(ts!("localizando o ulpio.exe para o atalho", "locating ulpio.exe for the shortcut"))?;
    link_exe(&me, link).with_context(|| tr!("criando atalho {}", "creating shortcut {}", link.display()))?;
    write_shim(bin, alias, target).with_context(|| tr!("criando {}.{SHIM_EXT}", "creating {}.{SHIM_EXT}", alias))
}

/// Hardlink de `exe` em `link`, ou cópia se estiver em outro volume. O winget abre o ulpio por um
/// link simbólico, e um hardlink dele seria outro link simbólico, que quebra quando o winget remove
/// o ulpio: por isso vale o arquivo real.
fn link_exe(exe: &Path, link: &Path) -> std::io::Result<()> {
    let exe = exe.canonicalize()?;
    if std::fs::hard_link(&exe, link).is_err() {
        std::fs::copy(&exe, link)?;
    }
    Ok(())
}

pub fn install(paths: &Paths, job_id: &str, files: &[PortableFile], src: &Path, from_zip: bool) -> Result<()> {
    let id = safe_segment(job_id)?;
    // Valida tudo antes de tocar no disco.
    let mut targets: Vec<(&str, PathBuf)> = Vec::new();
    let dest = paths.apps_dir().join(id);
    for f in files {
        let alias = safe_segment(&f.alias)?;
        if alias.eq_ignore_ascii_case("ulpio") {
            bail!(tr!("o comando 'ulpio' é reservado e não pode ser usado como alias", "the command 'ulpio' is reserved and cannot be used as an alias"));
        }
        let target = if from_zip {
            let rel = f.rel_path.as_deref().context(ts!("caminho do executável dentro do zip não informado", "the path of the executable inside the zip was not given"))?;
            rel_to_path(&dest, rel)?
        } else {
            dest.join(format!("{alias}.exe"))
        };
        // O mesmo comando declarado duas vezes: vale o último.
        targets.retain(|(a, _)| !a.eq_ignore_ascii_case(alias));
        targets.push((alias, target));
    }

    // A versão nova vai para uma pasta à parte e só troca de lugar com a antiga depois de
    // extraída e conferida: um zip ruim ou um disco cheio não deixam o usuário sem o app.
    let apps = paths.apps_dir();
    std::fs::create_dir_all(&apps)?;
    std::fs::create_dir_all(paths.bin_dir())?;
    recover(paths, id)?;
    remove_leftovers(&apps, &paths.bin_dir(), id);

    let mut owned = Vec::new();
    collect_identities(&dest, &mut owned);
    for (alias, _) in &targets {
        check_alias_free(&paths.bin_dir().join(format!("{alias}.exe")), alias, &owned, &dest)?;
    }
    let links = owned_links(paths, id);

    let staging = staging_dir(&apps, id);
    let staged = (|| {
        std::fs::create_dir_all(&staging)?;
        if from_zip {
            extract_zip(src, &staging)?;
        } else {
            for (alias, _) in &targets {
                let t = staging.join(format!("{alias}.exe"));
                std::fs::copy(src, &t).with_context(|| tr!("copiando para {}", "copying to {}", t.display()))?;
            }
        }
        for (_, target) in &targets {
            let rel = target.strip_prefix(&dest).expect("alvo dentro do diretório do app");
            if !staging.join(rel).is_file() {
                bail!(tr!("arquivo não encontrado após a instalação: {}", "file not found after the installation: {}", target.display()));
            }
        }
        // O que o app gravou na própria pasta acompanha a versão nova.
        let record = portable_files::snapshot(&staging)?;
        let mine = portable_files::user_files(paths, id, &dest, &links)?;
        portable_files::carry(&mine, &dest, &staging)?;
        Ok(record)
    })();
    let record = match staged {
        Ok(r) => r,
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    let alone = |target: &Path| {
        let rel = target.strip_prefix(&dest).expect("alvo dentro do diretório do app");
        !(from_zip && needs_shim(&staging.join(rel)))
    };
    let kinds: Vec<bool> = targets.iter().map(|(_, t)| alone(t)).collect();
    // Um link do usuário não pode tirar do lugar a pasta de um executável do pacote.
    let mut moves = portable_files::user_links(&dest)?;
    moves.retain(|rel| !targets.iter().any(|(_, t)| t.starts_with(dest.join(rel))));
    swap(paths, id, &staging, &links, moves, Some(record), || {
        for ((alias, target), alone) in targets.iter().zip(&kinds) {
            let link = paths.bin_dir().join(format!("{alias}.exe"));
            if *alone {
                std::fs::hard_link(target, &link).with_context(|| tr!("criando link {}", "creating link {}", link.display()))?;
            } else {
                make_shim(&paths.bin_dir(), alias, &link, target)?;
            }
        }
        Ok(())
    })
}

fn staging_dir(apps: &Path, id: &str) -> PathBuf {
    apps.join(format!(".new-{id}-{}", std::process::id()))
}

/// O que uma troca de versão está fazendo, gravado antes de mexer em qualquer coisa: depois de uma
/// queda, [`recover`] sabe se termina a troca ou se volta a versão anterior.
#[derive(Serialize, Deserialize)]
struct Journal {
    /// Nome em `apps\` da pasta da versão anterior durante a troca; `None`: não havia.
    old: Option<String>,
    /// Comandos tirados de `bin\`: (nome, nome provisório).
    aside: Vec<(String, String)>,
    /// Links e junções do usuário, que passam da pasta antiga para a nova.
    moves: Vec<PathBuf>,
    /// Arquivos da versão nova; `None` num `remove`.
    record: Option<Record>,
}

fn journal_file(paths: &Paths, id: &str) -> PathBuf {
    paths.portable_files_dir().join(format!("{id}.{JOURNAL_EXT}"))
}

const JOURNAL_EXT: &str = "swap";

/// Põe `staging` no lugar de `apps\<id>` e troca os comandos: tira `links` de `bin\` (renomear
/// funciona até com o exe rodando, apagar não) e chama `relink` para criar os novos. Qualquer
/// falha desfaz tudo e devolve a versão anterior.
fn swap(
    paths: &Paths,
    id: &str,
    staging: &Path,
    links: &[PathBuf],
    moves: Vec<PathBuf>,
    record: Option<Record>,
    relink: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let apps = paths.apps_dir();
    let (bin, dest) = (paths.bin_dir(), apps.join(id));
    let pid = std::process::id();
    let name = |l: &PathBuf| l.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let journal = Journal {
        old: dest.exists().then(|| format!("{BACKUP_PREFIX}{id}-{pid}")),
        aside: links.iter().enumerate().map(|(n, l)| (name(l), format!("{ASIDE_PREFIX}{pid}-{n}-{id}"))).collect(),
        moves,
        record,
    };
    let old = journal.old.as_ref().map(|o| apps.join(o));
    let file = journal_file(paths, id);
    let mut swapped = false;
    let mut moved: Vec<&PathBuf> = Vec::new();
    let result = (|| -> Result<()> {
        crate::state::atomic_write(&file, &serde_json::to_string(&journal)?)?;
        for (name, to) in &journal.aside {
            std::fs::rename(bin.join(name), bin.join(to)).with_context(|| tr!("substituindo o comando {name}", "replacing the command {name}"))?;
        }
        if let Some(old) = &old {
            std::fs::rename(&dest, old)
                .with_context(|| tr!("substituindo {} (algum arquivo dele está em uso?)", "replacing {} (is one of its files in use?)", dest.display()))?;
        }
        std::fs::rename(staging, &dest).with_context(|| tr!("instalando em {}", "installing to {}", dest.display()))?;
        swapped = true;
        if let Some(old) = &old {
            for rel in &journal.moves {
                portable_files::move_link(rel, old, &dest)?;
                moved.push(rel);
            }
        }
        relink()
    })();
    if let Err(e) = result {
        if swapped {
            for l in owned_links(paths, id) {
                let _ = std::fs::remove_file(l);
            }
            for rel in moved {
                let _ = std::fs::rename(dest.join(rel), old.as_ref().expect("veio de lá").join(rel));
            }
            let _ = std::fs::rename(&dest, staging);
        }
        // Se a volta falhar, o diário fica e o próximo comando tenta de novo.
        let _ = roll_back(paths, id, &journal);
        let _ = std::fs::remove_dir_all(staging);
        return Err(e);
    }
    commit(paths, id, &journal)
}

/// A versão nova está no lugar: grava os arquivos dela e apaga a anterior.
fn commit(paths: &Paths, id: &str, j: &Journal) -> Result<()> {
    // Sem o registro, o próximo update decide pelas datas; o da versão anterior não pode ficar.
    if !j.record.as_ref().is_some_and(|r| portable_files::save_record(paths, id, r).is_ok()) {
        portable_files::forget_record(paths, id);
    }
    let file = journal_file(paths, id);
    std::fs::remove_file(&file).with_context(|| tr!("apagando {}", "deleting {}", file.display()))?;
    // O que ainda estiver em uso sai na próxima instalação.
    if let Some(old) = &j.old {
        let _ = std::fs::remove_dir_all(paths.apps_dir().join(old));
    }
    for (_, to) in &j.aside {
        let _ = std::fs::remove_file(paths.bin_dir().join(to));
    }
    Ok(())
}

/// A versão nova não está no lugar: volta a anterior, se saiu, e os comandos dela.
fn roll_back(paths: &Paths, id: &str, j: &Journal) -> Result<()> {
    let (apps, bin) = (paths.apps_dir(), paths.bin_dir());
    if let Some(old) = j.old.as_ref().map(|o| apps.join(o)).filter(|o| o.exists()) {
        std::fs::rename(&old, apps.join(id)).with_context(|| tr!("devolvendo a versão anterior de {id}", "restoring the previous version of {id}"))?;
    }
    for (name, to) in &j.aside {
        let (link, to) = (bin.join(name), bin.join(to));
        if to.exists() && !link.exists() {
            std::fs::rename(&to, &link).with_context(|| tr!("devolvendo o comando {name}", "restoring the command {name}"))?;
        }
    }
    let file = journal_file(paths, id);
    std::fs::remove_file(&file).with_context(|| tr!("apagando {}", "deleting {}", file.display()))
}

/// Comandos antigos tirados de `bin\` durante uma troca (sem extensão `.exe`: não são comandos).
const ASIDE_PREFIX: &str = ".ulpio-old-";

/// Pasta da versão anterior durante a troca. Sem um diário que fale dela, é lixo.
const BACKUP_PREFIX: &str = ".bak-";

/// Pastas `<prefixo><id>-<pid>` de `apps\`.
fn leftovers(apps: &Path, id: &str, prefix: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(apps) else { return Vec::new() };
    let lid = id.to_lowercase();
    rd.flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            name.strip_prefix(prefix)
                .and_then(|r| r.strip_prefix(&lid))
                .and_then(|r| r.strip_prefix('-'))
                .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(|e| e.path())
        .collect()
}

/// Queda no meio de uma troca: com a versão nova já no lugar, termina; senão, volta a anterior.
/// Um erro aqui impede a instalação: seguir em frente apagaria a pasta com os dados do usuário.
fn recover(paths: &Paths, id: &str) -> Result<()> {
    let apps = paths.apps_dir();
    let dest = apps.join(id);
    let journal = std::fs::read_to_string(journal_file(paths, id)).ok().and_then(|t| serde_json::from_str::<Journal>(&t).ok());
    if let Some(j) = journal {
        let old = j.old.as_ref().map(|o| apps.join(o));
        if !dest.exists() || old.as_ref().is_some_and(|o| !o.exists()) {
            return roll_back(paths, id, &j);
        }
        for rel in &j.moves {
            let old = old.as_ref().expect("os links vieram da versão anterior");
            if portable_files::link_exists(&old.join(rel)) {
                portable_files::move_link(rel, old, &dest)?;
            }
        }
        return commit(paths, id, &j);
    }
    // Interrompida numa v0.5.0, que não gravava o diário.
    if !dest.exists()
        && let Some(old) = leftovers(&apps, id, ".old-").first()
    {
        std::fs::rename(old, &dest).with_context(|| tr!("devolvendo a versão anterior de {id}", "restoring the previous version of {id}"))?;
    }
    Ok(())
}

/// Termina ou desfaz as trocas que uma queda deixou pela metade. Chamado com a trava do estado.
pub fn recover_all(paths: &Paths) {
    let Ok(rd) = std::fs::read_dir(paths.portable_files_dir()) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(id) = name.strip_suffix(&format!(".{JOURNAL_EXT}"))
            && let Err(e) = recover(paths, id)
        {
            eprintln!("{}", tr!("aviso: a troca de versão de {id} foi interrompida e não pôde ser concluída: {e:#}", "warning: the version change of {id} was interrupted and could not be completed: {e:#}"));
        }
    }
}

/// Sobras de uma instalação interrompida (queda, Ctrl-C duplo) ou de comandos que rodavam.
fn remove_leftovers(apps: &Path, bin: &Path, id: &str) {
    for prefix in [".new-", ".old-", BACKUP_PREFIX] {
        for p in leftovers(apps, id, prefix) {
            let _ = std::fs::remove_dir_all(p);
        }
    }
    let Ok(rd) = std::fs::read_dir(bin) else { return };
    for e in rd.flatten() {
        // Só os deste pacote: outro pode estar no meio da própria troca.
        let name = e.file_name().to_string_lossy().into_owned();
        let owner = name.strip_prefix(ASIDE_PREFIX).and_then(|r| r.splitn(3, '-').nth(2));
        if owner.is_some_and(|o| o.eq_ignore_ascii_case(id)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn extract_zip(src: &Path, dest: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(src)?).context(ts!("abrindo zip", "opening the zip"))?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(rel) = entry.enclosed_name() else {
            bail!(tr!("entrada de zip com caminho inseguro: {:?}", "zip entry with an unsafe path: {:?}", entry.name()));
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
            // Não `!is_file()`: um atalho que é link simbólico quebrado também é do pacote.
            if p.is_dir() {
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
/// programas ficam intactos. Diretório ausente não é erro. Os arquivos do usuário
/// ([`portable_files::user_files`]) continuam em `apps/{id}`. App travado: nada muda.
pub fn uninstall(paths: &Paths, id: &str) -> Result<()> {
    let id = safe_segment(id)?;
    let apps = paths.apps_dir();
    recover(paths, id)?;
    let dest = apps.join(id);
    if !dest.exists() {
        return Ok(());
    }
    remove_leftovers(&apps, &paths.bin_dir(), id);
    let links = owned_links(paths, id);
    let mine = portable_files::user_files(paths, id, &dest, &links)?;
    let staging = staging_dir(&apps, id);
    let staged = std::fs::create_dir_all(&staging)
        .map_err(anyhow::Error::from)
        .and_then(|()| portable_files::carry(&mine, &dest, &staging));
    if let Err(e) = staged {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    let moves = portable_files::user_links(&dest)?;
    swap(paths, id, &staging, &links, moves, None, || Ok(()))?;
    let _ = std::fs::remove_dir(&dest); // só se ficou vazia
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shim_exe_survives_the_symlink_it_was_started_from() {
        let d = tempfile::tempdir().unwrap();
        let (real, started, shim) = (d.path().join("real.exe"), d.path().join("ulpio.exe"), d.path().join("app.exe"));
        std::fs::write(&real, b"ulpio").unwrap();
        // Sem o modo de desenvolvedor, criar link simbólico exige administrador (o CI tem).
        if std::os::windows::fs::symlink_file(&real, &started).is_err() {
            eprintln!("sem permissão para criar link simbólico: teste pulado");
            return;
        }
        link_exe(&started, &shim).unwrap();
        std::fs::remove_file(&started).unwrap();
        std::fs::remove_file(&real).unwrap();
        assert_eq!(std::fs::read(&shim).unwrap(), b"ulpio");
    }
}
