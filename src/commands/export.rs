//! `ulpio export`: grava a lista de pacotes gerenciados em TOML.

use std::path::PathBuf;

use anyhow::Result;

use crate::config::Config;
use crate::paths::Paths;
use crate::state::{PackageDb, atomic_write};
use crate::sync::{export_of, render};
use crate::ui::Ui;

pub fn export(paths: &Paths, target: Option<PathBuf>, ui: &dyn Ui) -> Result<i32> {
    let db = PackageDb::load(&paths.packages_file())?;
    let file = export_of(&db);
    let text = render(&file)?;
    let target = match target {
        Some(t) if t.as_os_str() == "-" => None,
        Some(t) => Some(t),
        None => Config::load(&paths.config_file())?.sync_path,
    };
    match target {
        None => ui.line(text.trim_end()),
        Some(path) => {
            atomic_write(&path, &text)?;
            ui.line(&format!("Exportados {} pacotes para {}", file.packages.len(), path.display()));
        }
    }
    Ok(0)
}
