//! `ulpio clean`: apaga os instaladores baixados e os logs.

use crate::{tr, ts};
use anyhow::Result;

use crate::clean::clean as clean_files;
use crate::paths::Paths;
use crate::ui::{Ui, count};

pub fn clean(paths: &Paths, dry_run: bool, ui: &dyn Ui) -> Result<i32> {
    let f = clean_files(paths, None, dry_run);
    let size = indicatif::HumanBytes(f.bytes);
    if f.files == 0 && f.failed == 0 {
        ui.line(ts!(":: Nada para limpar", ":: Nothing to clean"));
    } else if dry_run {
        ui.line(&tr!(":: apagaria {} de cache e logs ({size})", ":: would delete {} of cache and logs ({size})", count(f.files as usize, ts!("arquivos", "files"))));
    } else {
        ui.line(&tr!(":: cache e logs: {} ({size})", ":: cache and logs: {} ({size})", count(f.files as usize, ts!("arquivos apagados", "files deleted"))));
    }
    if f.failed > 0 {
        ui.line(&tr!("aviso: continuam em uso: {}", "warning: still in use: {}", count(f.failed as usize, ts!("arquivos", "files"))));
    }
    Ok(0)
}
