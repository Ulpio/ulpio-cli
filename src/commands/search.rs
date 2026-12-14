//! `ulpio search`: procura pacotes no catálogo e marca os que já são gerenciados.

use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::commands::install::http_client;
use crate::paths::Paths;
use crate::resolve::{MAX_SUGGESTIONS, did_you_mean};
use crate::state::PackageDb;
use crate::ui::Ui;

/// Máximo de resultados impressos por busca.
pub const SEARCH_LIMIT: usize = 30;

pub async fn search(paths: &Paths, src: &CatalogSource, terms: &[String], json: bool, ui: &dyn Ui) -> Result<i32> {
    paths.ensure_dirs()?;
    let term = terms.join(" ");
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let cat = Catalog::open(&index)?;
    let mut found = cat.search(&term, SEARCH_LIMIT + 1)?;
    let cut = found.len() > SEARCH_LIMIT;
    found.truncate(SEARCH_LIMIT);
    if json {
        let db = PackageDb::load(&paths.packages_file())?;
        let rows: Vec<_> = found
            .iter()
            .map(|p| {
                serde_json::json!({
                    "id": p.id,
                    "name": p.name,
                    "latest_version": p.latest_version,
                    "source": p.source(),
                    "managed": db.get(&p.id).is_some(),
                })
            })
            .collect();
        ui.line(&serde_json::to_string_pretty(&rows)?);
        return Ok(i32::from(rows.is_empty()));
    }
    if found.is_empty() {
        let similar = cat.suggest(&term, MAX_SUGGESTIONS)?;
        ui.line(&format!("Nada encontrado para '{term}'{}", did_you_mean(&similar)));
        return Ok(1);
    }
    let db = PackageDb::load(&paths.packages_file())?;
    let id_w = found.iter().map(|p| p.id.chars().count()).max().unwrap_or(0);
    let ver_w = found.iter().map(|p| p.latest_version.chars().count()).max().unwrap_or(0);
    for p in &found {
        let mut line = format!("{:<id_w$}  {:<ver_w$}  {}", p.id, p.latest_version, p.name);
        if let Some(tap) = &p.tap {
            line.push_str(&format!(" [{tap}]"));
        }
        if db.get(&p.id).is_some() {
            line.push_str(" [gerenciado]");
        }
        ui.line(&line);
    }
    if cut {
        ui.line(&format!(":: mais de {SEARCH_LIMIT} resultados; refine a busca"));
    }
    Ok(0)
}
