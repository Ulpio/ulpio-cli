//! Trava entre processos: só um comando que altera o estado (install, remove, update, restore,
//! pin, config, repair) roda por vez. Sem ela, dois ulpio regravam o `packages.toml` a partir de
//! cópias antigas e um pacote removido volta para a lista (ou um instalado some dela).

use crate::tr;
use std::fs::{File, OpenOptions, TryLockError};

use anyhow::{Context, Result};

use crate::paths::Paths;

/// Mantém a trava até ser solta (drop fecha o arquivo e o Windows libera a trava).
#[derive(Debug)]
pub struct StateLock {
    _file: File,
}

/// Pega a trava de `<root>\ulpio.lock`. Se outro ulpio a tiver, chama `waiting` uma vez e espera.
pub fn acquire(paths: &Paths, waiting: impl FnOnce()) -> Result<StateLock> {
    let path = paths.lock_file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| tr!("criando {}", "creating {}", dir.display()))?;
    }
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| tr!("abrindo {}", "opening {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            waiting();
            file.lock().with_context(|| tr!("esperando a trava {}", "waiting for the lock {}", path.display()))?;
        }
        Err(TryLockError::Error(e)) => return Err(e).with_context(|| tr!("travando {}", "locking {}", path.display())),
    }
    Ok(StateLock { _file: file })
}
