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
        "downloads" => ui.line(&format!("downloads = {}", cfg.concurrency())),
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
        show(&cfg, "downloads", ui);
        return Ok(0);
    };
    if !matches!(key.as_str(), "update-scope" | "sync-path" | "downloads") {
        ui.line(&format!("erro: chave desconhecida: {key} (existem: update-scope, sync-path, downloads)"));
        return Ok(1);
    }
    let Some(value) = value else {
        show(&cfg, &key, ui);
        return Ok(0);
    };
    if key == "downloads" {
        cfg.downloads = if value == "default" {
            None
        } else {
            match value.parse::<usize>() {
                Ok(n) if (1..=16).contains(&n) => Some(n),
                _ => {
                    ui.line("erro: downloads precisa estar entre 1 e 16");
                    return Ok(1);
                }
            }
        };
        cfg.save(&file)?;
        show(&cfg, "downloads", ui);
        return Ok(0);
    }
    if key == "sync-path" {
        let mut existing: Option<PathBuf> = None;
        if value == "none" {
            cfg.sync_path = None;
        } else {
            let p = PathBuf::from(&value);
            if !p.is_absolute() {
                ui.line("erro: sync-path precisa ser um caminho absoluto");
                return Ok(1);
            }
            if p.exists() {
                let ok = crate::sync::read_list_file(&p).ok().is_some_and(|t| crate::sync::parse(&t).is_ok());
                if !ok {
                    ui.line(&format!("erro: {} existe e não é uma lista do Ulpio", p.display()));
                    return Ok(1);
                }
                existing = Some(p.clone());
            }
            cfg.sync_path = Some(p);
        }
        cfg.save(&file)?;
        show(&cfg, "sync-path", ui);
        match existing {
            // Nunca sobrescreve uma lista existente com a desta máquina (pode estar vazia).
            Some(p) => ui.line(&format!(
                "a lista em {} já existe; rode ulpio restore para instalar os pacotes dela",
                p.display()
            )),
            None => {
                crate::sync::write_sync(paths, ui);
            }
        }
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
