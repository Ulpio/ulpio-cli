//! `ulpio config`: mostra ou altera a configuração.

use std::path::PathBuf;

use anyhow::Result;

use crate::config::{Config, UpdateScope};
use crate::paths::Paths;
use crate::ui::Ui;

fn show(cfg: &Config, key: &str, ui: &dyn Ui) {
    match key {
        "sync-path" => match &cfg.sync_path {
            Some(p) => ui.line(&format!("sync-path = {}", p.display())),
            None => ui.line("sync-path = (não configurado)"),
        },
        _ => ui.line(&format!("update-scope = {}", cfg.update_scope.as_str())),
    }
}

pub fn run_config(
    paths: &Paths,
    key: Option<String>,
    value: Option<String>,
    ui: &dyn Ui,
) -> Result<i32> {
    let file = paths.config_file();
    let mut cfg = Config::load(&file)?;
    let Some(key) = key else {
        show(&cfg, "update-scope", ui);
        show(&cfg, "sync-path", ui);
        return Ok(0);
    };
    if key != "update-scope" && key != "sync-path" {
        ui.line(&format!("erro: chave desconhecida: {key}"));
        return Ok(1);
    }
    let Some(value) = value else {
        show(&cfg, &key, ui);
        return Ok(0);
    };
    if key == "sync-path" {
        if value == "none" {
            cfg.sync_path = None;
        } else {
            let p = PathBuf::from(&value);
            if !p.is_absolute() {
                ui.line("erro: sync-path precisa ser um caminho absoluto");
                return Ok(1);
            }
            cfg.sync_path = Some(p);
        }
        cfg.save(&file)?;
        show(&cfg, "sync-path", ui);
        crate::sync::write_sync(paths, ui);
        return Ok(0);
    }
    cfg.update_scope = match value.as_str() {
        "ulpio" => UpdateScope::Ulpio,
        "all" => UpdateScope::All,
        _ => {
            ui.line(&format!("erro: valor inválido para update-scope: {value} (use ulpio ou all)"));
            return Ok(1);
        }
    };
    cfg.first_run_asked = true;
    cfg.save(&file)?;
    show(&cfg, "update-scope", ui);
    Ok(0)
}
