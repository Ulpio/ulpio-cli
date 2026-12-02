//! `ulpio config`: mostra ou altera a configuração.

use anyhow::Result;

use crate::config::{Config, UpdateScope};
use crate::paths::Paths;
use crate::ui::Ui;

pub fn run_config(
    paths: &Paths,
    key: Option<String>,
    value: Option<String>,
    ui: &dyn Ui,
) -> Result<i32> {
    let file = paths.config_file();
    let mut cfg = Config::load(&file)?;
    let Some(key) = key else {
        ui.line(&format!("update-scope = {}", cfg.update_scope.as_str()));
        return Ok(0);
    };
    if key != "update-scope" {
        ui.line(&format!("erro: chave desconhecida: {key}"));
        return Ok(1);
    }
    let Some(value) = value else {
        ui.line(&format!("update-scope = {}", cfg.update_scope.as_str()));
        return Ok(0);
    };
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
    ui.line(&format!("update-scope = {}", cfg.update_scope.as_str()));
    Ok(0)
}
