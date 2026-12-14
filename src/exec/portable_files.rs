//! Quais arquivos de `apps\<id>` são do usuário (config, perfis, bancos que o app portátil grava
//! ao lado do exe) e não do pacote: o update os leva para a versão nova e o remove os mantém.

use crate::tr;
use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::paths::Paths;
use crate::shim::SHIM_EXT;

/// Sufixo da versão do pacote quando o usuário alterou o mesmo arquivo (o do usuário fica).
pub const NEW_SUFFIX: &str = "novo";

/// Código do programa: numa versão nova vale sempre o do pacote.
const PROGRAM_EXTS: &[&str] = &["exe", "dll", "com", "sys", "pyd", "node", "ocx"];

/// 100 ns, a unidade do FILETIME.
const SECOND: u64 = 10_000_000;

/// Tamanho e data de gravação de cada arquivo extraído, por caminho relativo em minúsculas.
pub type Record = BTreeMap<String, (u64, u64)>;

fn key(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn is_program(p: &Path) -> bool {
    p.extension().is_some_and(|e| PROGRAM_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Arquivos comuns sob `dir` (caminho relativo e metadados); links não são seguidos.
fn walk(dir: &Path) -> std::io::Result<Vec<(PathBuf, std::fs::Metadata)>> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<(PathBuf, std::fs::Metadata)>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_dir() {
                go(base, &e.path(), out)?;
            } else if kind.is_file() {
                // Pelo caminho: os metadados da listagem podem estar atrasados no NTFS.
                let md = std::fs::metadata(e.path())?;
                out.push((e.path().strip_prefix(base).expect("sob a base").to_path_buf(), md));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    go(dir, dir, &mut out)?;
    Ok(out)
}

/// Links simbólicos e junções sob `dir`, relativos a ele, sem entrar neles. Um zip não cria
/// nenhum: são todos do usuário (dados em outro disco, dotfiles).
pub fn user_links(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    fn go(base: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for e in std::fs::read_dir(dir)? {
            let e = e?;
            let kind = e.file_type()?;
            if kind.is_symlink() {
                out.push(e.path().strip_prefix(base).expect("sob a base").to_path_buf());
            } else if kind.is_dir() {
                go(base, &e.path(), out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    if dir.is_dir() {
        go(dir, dir, &mut out)?;
    }
    Ok(out)
}

/// Existe em `p` algo (mesmo um link quebrado)?
pub fn link_exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

/// Passa um link do usuário de `from` para `to`. Renomear vale para qualquer tipo de link, sem
/// admin. Se o pacote novo traz algo com esse nome, vira `<nome>.novo`, como em [`carry`].
pub fn move_link(rel: &Path, from: &Path, to: &Path) -> Result<()> {
    let (src, dst) = (from.join(rel), to.join(rel));
    if link_exists(&dst) {
        let mut aside = dst.clone().into_os_string();
        aside.push(format!(".{NEW_SUFFIX}"));
        let aside = PathBuf::from(aside);
        if !link_exists(&aside) {
            std::fs::rename(&dst, &aside)
        } else if dst.is_dir() {
            std::fs::remove_dir_all(&dst)
        } else {
            std::fs::remove_file(&dst)
        }
        .with_context(|| tr!("guardando {}", "setting {} aside", dst.display()))?;
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(&src, &dst).with_context(|| tr!("mantendo {}", "keeping {}", src.display()))
}

/// O que há em `dir` logo depois da extração.
pub fn snapshot(dir: &Path) -> std::io::Result<Record> {
    Ok(walk(dir)?.into_iter().map(|(rel, md)| (key(&rel), (md.file_size(), md.last_write_time()))).collect())
}

fn record_file(paths: &Paths, id: &str) -> PathBuf {
    paths.portable_files_dir().join(format!("{id}.json"))
}

pub fn save_record(paths: &Paths, id: &str, r: &Record) -> Result<()> {
    crate::state::atomic_write(&record_file(paths, id), &serde_json::to_string(r)?)
}

pub fn forget_record(paths: &Paths, id: &str) {
    let _ = std::fs::remove_file(record_file(paths, id));
}

fn load_record(paths: &Paths, id: &str) -> Option<Record> {
    serde_json::from_str(&std::fs::read_to_string(record_file(paths, id)).ok()?).ok()
}

/// Sem registro (instalado pela v0.5.0 ou anterior): o instante em que a instalação terminou. O
/// `.shim` é gravado logo depois da extração; sem ele, vale a criação do exe e dos arquivos
/// criados em sequência a partir dele ([`end_of_burst`]). Sem comando nenhum não há pacote
/// instalado ali (sobrou de um `remove`): tudo é do usuário.
fn install_end(links: &[PathBuf], files: &[(PathBuf, std::fs::Metadata)]) -> u64 {
    let created: Vec<(u64, u64)> = files.iter().map(|(_, md)| (md.creation_time(), md.file_size())).collect();
    links
        .iter()
        .filter_map(|l| {
            let md = std::fs::metadata(l).ok()?;
            if l.extension().is_some_and(|e| e.eq_ignore_ascii_case(SHIM_EXT)) {
                Some(md.last_write_time() + 2 * SECOND)
            } else if l.with_extension(SHIM_EXT).exists() {
                None // o próprio ulpio.exe
            } else {
                Some(end_of_burst(md.creation_time(), &created))
            }
        })
        .max()
        .unwrap_or(0)
}

/// Fim da extração que criou um arquivo em `start`. `created`: criação e tamanho de cada arquivo.
/// O próximo conta como parte dela se veio até 5 s depois do anterior, mais o tempo de gravar o
/// anterior a 10 MB/s (nessa taxa, um byte leva uma unidade de 100 ns).
fn end_of_burst(start: u64, created: &[(u64, u64)]) -> u64 {
    let mut created: Vec<_> = created.iter().copied().filter(|(at, _)| *at >= start).collect();
    created.sort_unstable();
    let mut end = start + 5 * SECOND;
    for (at, size) in created {
        if at > end {
            break;
        }
        end = end.max(at + 5 * SECOND + size);
    }
    end
}

/// Arquivos do usuário em `dir` (= `apps\<id>`), relativos a ele: os que o pacote não trouxe e os
/// que mudaram depois da instalação (menos o código do programa). `links`: os comandos em `bin\`.
pub fn user_files(paths: &Paths, id: &str, dir: &Path, links: &[PathBuf]) -> Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let files = walk(dir).with_context(|| tr!("lendo {}", "reading {}", dir.display()))?;
    let record = load_record(paths, id);
    let end = if record.is_some() { 0 } else { install_end(links, &files) };
    Ok(files
        .into_iter()
        .filter(|(rel, md)| match &record {
            Some(r) => match r.get(&key(rel)) {
                None => true,
                Some(stamp) => *stamp != (md.file_size(), md.last_write_time()) && !is_program(rel),
            },
            None => md.creation_time() > end || (md.last_write_time() > end && !is_program(rel)),
        })
        .map(|(rel, _)| rel)
        .collect())
}

/// Põe os arquivos do usuário de `from` em `to` (a versão nova, ainda fora do lugar) sem tirá-los
/// de `from`. Se o pacote novo traz o mesmo arquivo, fica o do usuário e o do pacote vira
/// `<arquivo>.novo`; código do programa é sempre o do pacote.
pub fn carry(files: &[PathBuf], from: &Path, to: &Path) -> Result<()> {
    for rel in files {
        let (src, dst) = (from.join(rel), to.join(rel));
        if dst.exists() {
            if is_program(rel) || rel.extension().is_some_and(|e| e == NEW_SUFFIX) {
                continue;
            }
            let mut aside = dst.clone().into_os_string();
            aside.push(format!(".{NEW_SUFFIX}"));
            std::fs::rename(&dst, &aside).with_context(|| tr!("guardando {}", "setting {} aside", dst.display()))?;
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if std::fs::hard_link(&src, &dst).is_err() {
            std::fs::copy(&src, &dst).with_context(|| tr!("mantendo {}", "keeping {}", src.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_follows_a_slow_extraction_and_stops_at_a_pause() {
        let s = SECOND;
        // Exe, um arquivo de 100 MB que leva 9 s, outro logo depois, e um criado 1 min mais tarde.
        let files = [(100 * s, 1000), (101 * s, 100_000_000), (110 * s, 10), (170 * s, 10)];
        let end = end_of_burst(100 * s, &files);
        assert!(end > 110 * s && end < 170 * s, "{}", end / s);
        assert_eq!(end_of_burst(100 * s, &[]), 105 * s);
    }
}
