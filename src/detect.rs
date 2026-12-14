//! Casa as entradas de Apps & Features com os pacotes do catálogo do winget.

use crate::tr;
use std::cmp::Ordering;
use std::collections::HashMap;

use anyhow::Result;

use crate::catalog::index::Catalog;
use crate::catalog::manifest::Scope;
use crate::installed::{ArpEntry, UninstallInfo, normalize_name, normalize_publisher};
use crate::paths::{Paths, safe_segment};
use crate::version;

/// Sufixo das chaves Uninstall que o próprio winget grava para os portáteis que ele instalou.
const WINGET_PORTABLE_SUFFIX: &str = "_microsoft.winget.source_8wekyb3d8bbwe";

/// Portátil gerenciado pelo winget (chave `<id>_Microsoft.Winget.Source_8wekyb3d8bbwe`).
pub fn is_winget_portable(e: &ArpEntry) -> bool {
    e.key_name.to_lowercase().ends_with(WINGET_PORTABLE_SUFFIX)
}

/// O Ulpio instalaria a cópia dele ao lado, e a do winget continuaria no PATH.
pub fn winget_portable_reason(id: &str) -> String {
    tr!("é um portátil instalado pelo winget, que cuida dele (winget upgrade --id {id}); \
         para passar ao Ulpio: winget uninstall --id {id} e ulpio install {id}", "is a portable app installed by winget, which takes care of it (winget upgrade --id {id}); \
         to move it to Ulpio: winget uninstall --id {id} and ulpio install {id}"
    )
}

/// Um pacote do catálogo encontrado instalado, com a entrada de maior versão.
#[derive(Debug, Clone)]
pub struct Detected {
    pub id: String,
    pub version: Option<String>,
    pub entry: ArpEntry,
}

impl Detected {
    /// Versões de Apps e Recursos com que comparar a instalada. Um portátil do Ulpio registra a
    /// versão do pacote: as que o manifest declara (do MSI ou do exe do mesmo app) não valem para ele.
    pub fn arp_for<'a>(&self, declared: &'a [String]) -> Vec<&'a str> {
        arp_for(&self.entry, declared)
    }
}

/// Ver [`Detected::arp_for`].
pub fn arp_for<'a>(entry: &ArpEntry, declared: &'a [String]) -> Vec<&'a str> {
    if entry.ulpio_id.is_some() { Vec::new() } else { declared.iter().map(String::as_str).collect() }
}

/// Ids candidatos para a entrada: marcador do Ulpio, PFN (pacotes MSIX, só por ele), depois
/// ProductCode, depois nome + publisher (desempatado pela versão, ver [`closest_by_version`]).
/// Para no primeiro passo que devolver algo. As taps só são consultadas se o catálogo do winget não
/// reconhece a entrada por nenhum deles: uma receita não toma para si um app do winget.
pub fn candidates(cat: &Catalog, e: &ArpEntry) -> Result<Vec<String>> {
    if let Some(id) = e.ulpio_id.as_deref().filter(|s| !s.is_empty()) {
        return Ok(vec![id.to_string()]);
    }
    if let Some(pfn) = e.msix.as_deref() {
        let ids = cat.ids_by_pfn(pfn)?;
        let pfn = pfn.to_lowercase();
        return Ok(if ids.is_empty() { cat.tap_ids(|r| r.pfns.contains(&pfn)) } else { ids });
    }
    let by_code = cat.ids_by_product_code(&e.key_name)?;
    if !by_code.is_empty() {
        return Ok(by_code);
    }
    let name = normalize_name(&e.display_name);
    let publisher = e.publisher.as_deref().map(normalize_publisher).unwrap_or_default();
    let named = !name.is_empty() && !publisher.is_empty();
    if named {
        let ids = cat.ids_by_name_publisher(&name, &publisher)?;
        match ids.len() {
            0 => {}
            1 => return Ok(ids),
            _ => return closest_by_version(cat, ids, e.display_version.as_deref()),
        }
    }
    let code = e.key_name.to_lowercase();
    let by_code = cat.tap_ids(|r| r.product_codes.contains(&code));
    if !by_code.is_empty() || !named {
        return Ok(by_code);
    }
    Ok(cat.tap_ids(|r| r.apps.iter().any(|(n, p)| *n == name && *p == publisher)))
}

/// Nome+publisher pode casar com um pacote por versão do produto (Windows SDK 17134, 22621,
/// 26100...). Sem isso, `remove` de um desinstalaria outro e `install` diria "já instalado".
/// Fica o pacote cuja versão (as do Apps & Features no catálogo, ou a última) tem mais
/// componentes iniciais iguais aos da versão instalada; empate ou sem versão: nenhum.
fn closest_by_version(cat: &Catalog, ids: Vec<String>, installed: Option<&str>) -> Result<Vec<String>> {
    let Some(installed) = installed else { return Ok(vec![]) };
    let mut scored = Vec::with_capacity(ids.len());
    for id in ids {
        let score = match cat.find_by_id(&id)? {
            Some(p) => p
                .arp_versions
                .iter()
                .chain(std::iter::once(&p.latest_version))
                .map(|v| common_prefix(installed, v))
                .max()
                .unwrap_or(0),
            None => 0,
        };
        scored.push((score, id));
    }
    scored.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    Ok(match scored.as_slice() {
        [(best, id), rest @ ..] if *best > 0 && rest.iter().all(|(s, _)| s < best) => vec![id.clone()],
        _ => vec![],
    })
}

/// Quantos componentes iniciais (separados por `.`) as duas versões têm iguais (`10.1.26100.9457`
/// e `10.1.26100.7705`: 3). Componentes numéricos comparam pelo valor (`01` = `1`).
fn common_prefix(a: &str, b: &str) -> usize {
    let same = |x: &str, y: &str| match (x.parse::<u64>(), y.parse::<u64>()) {
        (Ok(i), Ok(j)) => i == j,
        _ => x.eq_ignore_ascii_case(y),
    };
    a.trim().split('.').zip(b.trim().split('.')).take_while(|(x, y)| same(x, y)).count()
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
        // Com uma cópia do winget e outra do Ulpio, vale a que o Ulpio pode mexer.
        Some(cur) if is_winget_portable(&cur.entry) != is_winget_portable(e) => is_winget_portable(&cur.entry),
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

/// Como [`detect_ids`], só com as entradas que não podem ser de nenhum outro pacote. O Brave e o
/// Brave Beta têm o mesmo ProductCode no catálogo: com um instalado, não se sabe se é o pedido.
pub fn detect_ids_certain(cat: &Catalog, entries: &[ArpEntry], ids: &[String]) -> Result<HashMap<String, Detected>> {
    let mut out = HashMap::new();
    for e in entries {
        if let [c] = candidates(cat, e)?.as_slice()
            && let Some(id) = ids.iter().find(|i| i.eq_ignore_ascii_case(c))
        {
            offer(&mut out, id, e);
        }
    }
    Ok(out)
}

/// Dos pacotes `ids`, recém-instalados com sucesso segundo o instalador, os que não deixaram
/// rastro em Apps & Features entre `before` e `after`: instaladores que saem com 0 sem instalar
/// (o Squirrel faz isso). Só acusa com certeza: se surgiu ou mudou alguma entrada que não é de
/// nenhum dos `ids`, ela pode ser de um deles com nome que o catálogo não conhece, e a lista sai
/// vazia.
pub fn left_no_trace(cat: &Catalog, before: &[ArpEntry], after: &[ArpEntry], ids: &[String]) -> Result<Vec<String>> {
    let detected = detect_ids(cat, after, ids)?;
    let missing: Vec<String> = ids.iter().filter(|id| !detected.contains_key(&id.to_lowercase())).cloned().collect();
    if missing.is_empty() {
        return Ok(missing);
    }
    for e in after {
        let known = before.iter().any(|b| b.key() == e.key() && b.display_version == e.display_version);
        if !known && !candidates(cat, e)?.iter().any(|c| ids.iter().any(|id| id.eq_ignore_ascii_case(c))) {
            return Ok(vec![]);
        }
    }
    Ok(missing)
}

/// Todas as entradas com exatamente um candidato (menos os portáteis do winget, que são dele).
pub fn detect_all(cat: &Catalog, entries: &[ArpEntry]) -> Result<HashMap<String, Detected>> {
    let mut out = HashMap::new();
    for e in entries.iter().filter(|e| !is_winget_portable(e)) {
        let c = candidates(cat, e)?;
        if let [id] = c.as_slice() {
            offer(&mut out, id, e);
        }
    }
    Ok(out)
}

/// Portátil do Ulpio que o Windows ainda lista, mas sem nenhum comando no disco (a pasta ou o
/// comando foram apagados por fora): não funciona, então não conta como instalado.
pub fn portable_gone(paths: &Paths, d: &Detected) -> bool {
    d.entry.ulpio_id.is_some()
        && d.entry.install_location.is_some()
        && crate::exec::portable::owned_links(paths, &d.id).is_empty()
}

/// Portátil gerenciado instalado sem entrada em Apps & Features (versões antigas do Ulpio):
/// existe `apps\<id>`. Devolve uma entrada sintética de escopo `User`, com versão desconhecida.
pub fn legacy_portable(paths: &Paths, id: &str) -> Option<Detected> {
    let dir = paths.apps_dir().join(safe_segment(id).ok()?);
    // Sem comando em `bin\`, a pasta só tem dados que um `remove` manteve.
    if !dir.is_dir() || crate::exec::portable::owned_links(paths, id).is_empty() {
        return None;
    }
    let entry = ArpEntry {
        key_name: format!("Ulpio_{id}"),
        display_name: id.to_string(),
        display_version: None,
        publisher: None,
        install_location: Some(dir),
        display_icon: None,
        scope: Scope::User,
        ulpio_id: Some(id.to_string()),
        msi: false,
        wow32: false,
        msix: None,
        uninstall: UninstallInfo::default(),
    };
    Some(Detected { id: id.to_string(), version: None, entry })
}
