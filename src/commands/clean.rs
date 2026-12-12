//! `ulpio clean`: apaga os instaladores baixados e os logs.

use anyhow::Result;

use crate::clean::clean as clean_files;
use crate::paths::Paths;
use crate::ui::Ui;

pub fn clean(paths: &Paths, dry_run: bool, ui: &dyn Ui) -> Result<i32> {
    let f = clean_files(paths, None, dry_run);
    let size = indicatif::HumanBytes(f.bytes);
    if f.files == 0 && f.failed == 0 {
        ui.line(":: Nada para limpar");
    } else if dry_run {
        ui.line(&format!(":: apagaria {} arquivos de cache e logs ({size})", f.files));
    } else {
        ui.line(&format!(":: {} arquivos de cache e logs apagados ({size})", f.files));
    }
    if f.failed > 0 {
        ui.line(&format!("aviso: {} arquivos em uso não foram apagados", f.failed));
    }
    Ok(0)
}
