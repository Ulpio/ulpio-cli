//! `ulpio clean`: apaga os instaladores baixados e os logs.

use anyhow::Result;

use crate::clean::clean as clean_files;
use crate::paths::Paths;
use crate::ui::{Ui, count};

pub fn clean(paths: &Paths, dry_run: bool, ui: &dyn Ui) -> Result<i32> {
    let f = clean_files(paths, None, dry_run);
    let size = indicatif::HumanBytes(f.bytes);
    if f.files == 0 && f.failed == 0 {
        ui.line(":: Nada para limpar");
    } else if dry_run {
        ui.line(&format!(":: apagaria {} de cache e logs ({size})", count(f.files as usize, "arquivos")));
    } else {
        ui.line(&format!(":: cache e logs: {} ({size})", count(f.files as usize, "arquivos apagados")));
    }
    if f.failed > 0 {
        ui.line(&format!("aviso: continuam em uso: {}", count(f.failed as usize, "arquivos")));
    }
    Ok(0)
}
