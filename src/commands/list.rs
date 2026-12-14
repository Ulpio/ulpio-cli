//! `ulpio list`: pacotes gerenciados com a versão realmente instalada (lida do registro).
//! `ulpio outdated`: só os que têm versão nova, no escopo do `update`.

use crate::{tr, ts};
use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::commands::install::{SystemOps, http_client};
use crate::commands::update::UNKNOWN_VERSION;
use crate::config::{Config, UpdateScope};
use crate::inventory::{self, Row};
use crate::paths::Paths;
use crate::state::PackageDb;
use crate::ui::Ui;

/// Com a lista vazia, "tudo em dia" enganaria: nada foi conferido.
pub const NOTHING_MANAGED: crate::lang::Text = crate::lang::Text::new(
    "Nenhum pacote gerenciado pelo Ulpio; ulpio adopt inclui os programas que já estão no PC",
    "No packages managed by Ulpio; ulpio adopt adds the programs already on this PC",
);

pub async fn list(paths: &Paths, src: &CatalogSource, json: bool, ui: &dyn Ui, sys: &dyn SystemOps) -> Result<i32> {
    paths.ensure_dirs()?;
    let db = PackageDb::load(&paths.packages_file())?;
    if db.packages.is_empty() {
        ui.line(if json { "[]" } else { &NOTHING_MANAGED });
        return Ok(0);
    }
    let cat = open_catalog(paths, src).await?;
    let rows = inventory::managed(&cat, &db, paths, sys)?;
    if json {
        ui.line(&serde_json::to_string_pretty(&rows)?);
        return Ok(0);
    }
    let id_w = rows.iter().map(|r| r.id.chars().count()).max().unwrap_or(0);
    for r in &rows {
        let mut line = format!("{:<id_w$}", r.id);
        if r.found {
            line.push_str(&format!("  {}", r.installed_version.as_deref().unwrap_or(&UNKNOWN_VERSION)));
            if let (true, Some(v)) = (r.outdated, &r.latest_version) {
                line.push_str(&format!("  → {v}"));
            }
        } else {
            line.push_str(ts!("  não encontrado", "  not found"));
        }
        if r.pinned {
            line.push_str(ts!("  fixado", "  pinned"));
        }
        ui.line(&line);
    }
    Ok(0)
}

/// Só lê o índice e o registro: não baixa manifests nem abre a confirmação do `update`.
pub async fn outdated(paths: &Paths, src: &CatalogSource, json: bool, ui: &dyn Ui, sys: &dyn SystemOps) -> Result<i32> {
    paths.ensure_dirs()?;
    let db = PackageDb::load(&paths.packages_file())?;
    let cfg = Config::load(&paths.config_file())?;
    let cat = open_catalog(paths, src).await?;
    let mut rows = inventory::managed(&cat, &db, paths, sys)?;
    if cfg.update_scope == UpdateScope::All {
        rows.extend(inventory::unmanaged(&cat, &db, |id| cfg.is_held(id), sys)?);
    }
    rows.retain(|r| r.outdated);
    if json {
        ui.line(&serde_json::to_string_pretty(&rows)?);
        return Ok(0);
    }
    if rows.is_empty() {
        let nothing = db.packages.is_empty() && cfg.update_scope == UpdateScope::Ulpio;
        ui.line(if nothing { &NOTHING_MANAGED } else { ts!(":: Tudo em dia", ":: Everything is up to date") });
        return Ok(0);
    }
    let versions = |r: &Row| (r.installed_version.clone().unwrap_or_default(), r.latest_version.clone().unwrap_or_default());
    let id_w = rows.iter().map(|r| r.id.chars().count()).max().unwrap_or(0);
    let ver_w = rows.iter().map(|r| versions(r).0.chars().count()).max().unwrap_or(0);
    for r in &rows {
        let (old, new) = versions(r);
        let pin = if r.pinned { ts!("  fixado", "  pinned") } else { "" };
        ui.line(&format!("{:<id_w$}  {old:<ver_w$} → {new}{pin}", r.id));
    }
    let free = rows.iter().filter(|r| !r.pinned).count();
    if free > 0 {
        ui.line(&tr!(":: {free} com versão nova; ulpio update atualiza", ":: {free} with a new version; ulpio update installs them"));
    }
    Ok(0)
}

async fn open_catalog(paths: &Paths, src: &CatalogSource) -> Result<Catalog> {
    let index = ensure_index(&http_client()?, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    Catalog::open(&index)
}
