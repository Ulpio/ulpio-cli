//! Casa as entradas de Apps & Features com os pacotes do catálogo do winget.

use std::cmp::Ordering;
use std::collections::HashMap;

use anyhow::Result;

use crate::catalog::index::Catalog;
use crate::installed::{ArpEntry, normalize_name, normalize_publisher};
use crate::version;

/// Um pacote do catálogo encontrado instalado, com a entrada de maior versão.
#[derive(Debug, Clone)]
pub struct Detected {
    pub id: String,
    pub version: Option<String>,
    pub entry: ArpEntry,
}

/// Ids candidatos para a entrada: marcador do Ulpio, depois ProductCode, depois nome + publisher.
/// Para no primeiro passo que devolver algo.
pub fn candidates(cat: &Catalog, e: &ArpEntry) -> Result<Vec<String>> {
    if let Some(id) = e.ulpio_id.as_deref().filter(|s| !s.is_empty()) {
        return Ok(vec![id.to_string()]);
    }
    let by_code = cat.ids_by_product_code(&e.key_name)?;
    if !by_code.is_empty() {
        return Ok(by_code);
    }
    let name = normalize_name(&e.display_name);
    let publisher = e.publisher.as_deref().map(normalize_publisher).unwrap_or_default();
    if name.is_empty() || publisher.is_empty() {
        return Ok(vec![]);
    }
    cat.ids_by_name_publisher(&name, &publisher)
}

fn newer(new: &Option<String>, old: &Option<String>) -> bool {
    match (new, old) {
        (Some(a), Some(b)) => version::compare(a, b) == Ordering::Greater,
        (Some(_), None) => true,
        _ => false,
    }
}

fn offer(map: &mut HashMap<String, Detected>, id: &str, e: &ArpEntry) {
    let key = id.to_lowercase();
    let better = match map.get(&key) {
        Some(cur) => newer(&e.display_version, &cur.version),
        None => true,
    };
    if better {
        map.insert(key, Detected { id: id.to_string(), version: e.display_version.clone(), entry: e.clone() });
    }
}

/// Entradas que casam com os `ids` pedidos (mesmo sendo ambíguas para outros pacotes).
pub fn detect_ids(cat: &Catalog, entries: &[ArpEntry], ids: &[String]) -> Result<HashMap<String, Detected>> {
    let mut out = HashMap::new();
    for e in entries {
        for c in candidates(cat, e)? {
            if let Some(id) = ids.iter().find(|i| i.eq_ignore_ascii_case(&c)) {
                offer(&mut out, id, e);
            }
        }
    }
    Ok(out)
}

/// Todas as entradas com exatamente um candidato.
pub fn detect_all(cat: &Catalog, entries: &[ArpEntry]) -> Result<HashMap<String, Detected>> {
    let mut out = HashMap::new();
    for e in entries {
        let c = candidates(cat, e)?;
        if let [id] = c.as_slice() {
            offer(&mut out, id, e);
        }
    }
    Ok(out)
}
