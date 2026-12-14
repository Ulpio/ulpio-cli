//! `ulpio export`: grava a lista de pacotes gerenciados em TOML.

use crate::{tr, ts};
use std::path::PathBuf;

use anyhow::Result;

use crate::config::Config;
use crate::paths::Paths;
use crate::state::{PackageDb, atomic_write};
use crate::sync::{export_of, render};
use crate::ui::{Ui, count};

pub fn export(paths: &Paths, target: Option<PathBuf>, ui: &dyn Ui) -> Result<i32> {
    let db = PackageDb::load(&paths.packages_file())?;
    let file = export_of(&db);
    let text = render(&file)?;
    let target = match target {
        Some(t) if t.as_os_str() == "-" => None,
        Some(t) => Some(t),
        // A lista sincronizada passa pelo merge: pacotes de outros PCs não somem dela.
        None => match Config::load(&paths.config_file())?.sync_path {
            Some(path) => {
                return Ok(match crate::sync::write_sync(paths, ui) {
                    Some(n) => {
                        ui.line(&tr!("Lista exportada ({}) para {}", "List exported ({}) to {}", count(n, ts!("pacotes", "packages")), path.display()));
                        0
                    }
                    None => 1,
                });
            }
            None => None,
        },
    };
    match target {
        None => ui.line(text.trim_end()),
        Some(path) => {
            atomic_write(&path, &text)?;
            ui.line(&tr!("Lista exportada ({}) para {}", "List exported ({}) to {}", count(file.packages.len(), ts!("pacotes", "packages")), path.display()));
        }
    }
    Ok(0)
}
