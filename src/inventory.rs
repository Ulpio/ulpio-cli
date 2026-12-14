//! O que está instalado e em que versão, cruzado com o catálogo: base do `list` e do `outdated`.

use anyhow::Result;
use serde::Serialize;

use crate::catalog::index::Catalog;
use crate::commands::install::SystemOps;
use crate::detect::{Detected, detect_all, detect_ids, legacy_portable, portable_gone};
use crate::paths::Paths;
use crate::state::PackageDb;
use crate::version::is_outdated;

/// Um pacote, na forma em que sai no `--json`. Os nomes dos campos são parte da interface.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub id: String,
    /// Nome no catálogo; `null` se o pacote saiu dele.
    pub name: Option<String>,
    /// Encontrado no Windows.
    pub found: bool,
    /// `null`: não encontrado, ou encontrado sem versão registrada.
    pub installed_version: Option<String>,
    pub latest_version: Option<String>,
    /// `winget` ou a tap (`usuário/repositório`); `null` se o pacote saiu do catálogo.
    pub source: Option<String>,
    pub outdated: bool,
    pub managed: bool,
    pub pinned: bool,
}

/// `from`: a fonte registrada de um pacote gerenciado.
fn row(cat: &Catalog, id: &str, d: Option<&Detected>, from: Option<&str>, pinned: bool) -> Result<Row> {
    let pkg = cat.find_by_id(id)?;
    let installed = d.and_then(|d| d.version.clone());
    let outdated = match (d, installed.as_deref(), &pkg) {
        // De outra fonte: o `update` não atualiza sem o usuário aceitar a troca.
        (_, _, Some(p)) if from.is_some_and(|s| !s.eq_ignore_ascii_case(p.source())) => false,
        (Some(d), Some(v), Some(p)) => is_outdated(v, &p.latest_version, &d.arp_for(&p.arp_versions)) == Some(true),
        _ => false,
    };
    Ok(Row {
        id: id.to_string(),
        name: pkg.as_ref().map(|p| p.name.clone()),
        found: d.is_some(),
        installed_version: installed,
        source: pkg.as_ref().map(|p| p.source().to_string()),
        latest_version: pkg.map(|p| p.latest_version),
        outdated,
        managed: from.is_some(),
        pinned,
    })
}

/// Os pacotes gerenciados, por ordem de ID.
pub fn managed(cat: &Catalog, db: &PackageDb, paths: &Paths, sys: &dyn SystemOps) -> Result<Vec<Row>> {
    let ids: Vec<String> = db.packages.iter().map(|p| p.id.clone()).collect();
    let mut detected = detect_ids(cat, &sys.installed_apps(), &ids)?;
    let mut rows = Vec::new();
    for p in &db.packages {
        let d = detected
            .remove(&p.id.to_lowercase())
            .filter(|d| !portable_gone(paths, d))
            .or_else(|| legacy_portable(paths, &p.id));
        rows.push(row(cat, &p.id, d.as_ref(), Some(&p.source), p.pinned)?);
    }
    rows.sort_by_key(|r| r.id.to_lowercase());
    Ok(rows)
}

/// Os apps do PC que o catálogo conhece e o Ulpio não gerencia, por ordem de ID.
pub fn unmanaged(cat: &Catalog, db: &PackageDb, held: impl Fn(&str) -> bool, sys: &dyn SystemOps) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for d in detect_all(cat, &sys.installed_apps())?.into_values() {
        // Um app que o Ulpio não gerencia nunca é atualizado por uma tap.
        let from_tap = cat.find_by_id(&d.id)?.is_some_and(|p| p.tap.is_some());
        if db.get(&d.id).is_none() && !from_tap && !crate::selfupdate::is_ulpio(&d.id) {
            rows.push(row(cat, &d.id, Some(&d), None, held(&d.id))?);
        }
    }
    rows.sort_by_key(|r| r.id.to_lowercase());
    Ok(rows)
}
