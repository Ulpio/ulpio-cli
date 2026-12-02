//! `ulpio list`: pacotes gerenciados com a versão realmente instalada (lida do registro).

use std::cmp::Ordering;

use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::commands::install::{SystemOps, http_client};
use crate::commands::update::UNKNOWN_VERSION;
use crate::detect::{detect_ids, legacy_portable};
use crate::paths::Paths;
use crate::state::PackageDb;
use crate::ui::Ui;
use crate::version::{compare, is_comparable};

pub async fn list(paths: &Paths, src: &CatalogSource, ui: &dyn Ui, sys: &dyn SystemOps) -> Result<i32> {
    paths.ensure_dirs()?;
    let db = PackageDb::load(&paths.packages_file())?;
    if db.packages.is_empty() {
        ui.line("Nenhum pacote gerenciado pelo Ulpio.");
        return Ok(0);
    }
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let cat = Catalog::open(&index)?;
    let entries = sys.installed_apps();
    let mut pkgs: Vec<_> = db.packages.iter().collect();
    pkgs.sort_by_key(|p| p.id.to_lowercase());
    let ids: Vec<String> = pkgs.iter().map(|p| p.id.clone()).collect();
    let detected = detect_ids(&cat, &entries, &ids)?;
    for p in pkgs {
        let mut line = p.id.clone();
        let d = detected.get(&p.id.to_lowercase()).cloned().or_else(|| legacy_portable(paths, &p.id));
        match d {
            Some(d) => {
                let v = d.version.as_deref().unwrap_or(UNKNOWN_VERSION);
                line.push_str(&format!("  {v}"));
                if let (Some(iv), Some(pkg)) = (d.version.as_deref(), cat.find_by_id(&p.id)?)
                    && is_comparable(iv)
                    && is_comparable(&pkg.latest_version)
                    && compare(iv, &pkg.latest_version) == Ordering::Less
                {
                    line.push_str(&format!("  → {}", pkg.latest_version));
                }
            }
            None => line.push_str("  não encontrado"),
        }
        if p.pinned {
            line.push_str("  fixado");
        }
        ui.line(&line);
    }
    Ok(0)
}
