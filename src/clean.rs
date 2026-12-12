//! Limpeza do cache de instaladores e dos logs: `ulpio clean` apaga tudo; os comandos que alteram
//! o estado apagam sozinhos o que passou de [`KEEP`]. Quem chama segura a trava ([`crate::lock`]),
//! então nenhum outro ulpio está usando os arquivos.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::paths::Paths;

/// Idade a partir da qual a limpeza automática apaga instaladores baixados e logs.
pub const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Freed {
    pub files: u64,
    pub bytes: u64,
    /// Não deu para apagar (aberto por outro programa, por exemplo um instalador).
    pub failed: u64,
}

/// Apaga os instaladores e logs; com `older_than`, só os modificados há mais tempo que isso.
/// `dry_run` só conta.
pub fn clean(paths: &Paths, older_than: Option<Duration>, dry_run: bool) -> Freed {
    let cutoff = older_than.and_then(|d| SystemTime::now().checked_sub(d));
    let mut freed = Freed::default();
    for dir in [paths.download_cache(), paths.logs_dir()] {
        clean_dir(&dir, cutoff, dry_run, &mut freed);
    }
    freed
}

/// Apaga os arquivos de `dir` e as subpastas que ficarem vazias; a própria `dir` fica.
fn clean_dir(dir: &Path, cutoff: Option<SystemTime>, dry_run: bool, freed: &mut Freed) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        // `file_type` e `metadata` da entrada não seguem links: nada fora de `dir` é apagado.
        let (Ok(kind), Ok(md)) = (entry.file_type(), entry.metadata()) else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            clean_dir(&path, cutoff, dry_run, freed);
            if !dry_run {
                let _ = std::fs::remove_dir(&path); // só se ficou vazia
            }
            continue;
        }
        if cutoff.is_some_and(|c| md.modified().is_ok_and(|m| m > c)) {
            continue;
        }
        if dry_run || std::fs::remove_file(&path).is_ok() {
            freed.files += 1;
            freed.bytes += md.len();
        } else {
            freed.failed += 1;
        }
    }
}
