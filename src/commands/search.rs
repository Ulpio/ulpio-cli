//! `ulpio search`: procura pacotes no catálogo e marca os que já são gerenciados.

use crate::{tr, ts};
use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index, translation};
use crate::commands::install::http_client;
use crate::paths::Paths;
use crate::resolve::{MAX_SUGGESTIONS, did_you_mean};
use crate::select::locale_rank;
use crate::state::PackageDb;
use crate::ui::{Ui, count};

#[derive(Debug, Clone, Default, clap::Args)]
pub struct SearchArgs {
    #[arg(required = true)]
    pub terms: Vec<String>,
    /// Saída em JSON, para scripts
    #[arg(long)]
    pub json: bool,
    /// Mostra todos os resultados, inclusive as traduções para outros idiomas
    #[arg(long)]
    pub all: bool,
}

/// Máximo de resultados impressos por busca.
pub const SEARCH_LIMIT: usize = 30;

/// Tira da lista as traduções de um pacote que também está nela e devolve quantas saíram. As do
/// idioma do usuário ficam, logo depois do principal; as que a busca cita (`firefox de`) também.
pub fn fold_translations(found: &mut Vec<CatalogPackage>, terms: &[String], locale: &str, keep: impl Fn(&str) -> bool) -> usize {
    if locale.is_empty() {
        return 0;
    }
    let before = found.len();
    let asked = |lang: &str| terms.iter().flat_map(|t| t.split([' ', '.'])).any(|t| t.eq_ignore_ascii_case(lang));
    let bases: Vec<String> = found.iter().filter(|p| translation(p).is_none()).map(|p| p.id.clone()).collect();
    let mut mine: Vec<(String, CatalogPackage)> = Vec::new();
    found.retain(|p| {
        let Some((base, lang)) = translation(p) else { return true };
        if !bases.iter().any(|b| b.eq_ignore_ascii_case(base)) || asked(lang) || keep(&p.id) {
            return true;
        }
        if locale_rank(Some(lang), locale) <= 1 {
            mine.push((base.to_string(), p.clone()));
        }
        false
    });
    // O idioma exato (`pt-BR`) antes do mesmo idioma de outro país (`pt-PT`).
    mine.sort_by_key(|(_, p)| translation(p).map(|(_, l)| locale_rank(Some(l), locale)));
    for (base, p) in mine.into_iter().rev() {
        let at = found.iter().position(|f| f.id.eq_ignore_ascii_case(&base)).map_or(found.len(), |i| i + 1);
        found.insert(at, p);
    }
    before - found.len()
}

pub async fn search(paths: &Paths, src: &CatalogSource, args: SearchArgs, locale: &str, ui: &dyn Ui) -> Result<i32> {
    let SearchArgs { terms, json, all } = args;
    paths.ensure_dirs()?;
    let term = terms.join(" ");
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let cat = Catalog::open(&index)?;
    let db = PackageDb::load(&paths.packages_file())?;
    let mut found = cat.search(&term, usize::MAX)?;
    // A saída para scripts não depende do idioma do Windows.
    let folded = if json || all { 0 } else { fold_translations(&mut found, &terms, locale, |id| db.get(id).is_some()) };
    let cut = !all && found.len() > SEARCH_LIMIT;
    if cut {
        found.truncate(SEARCH_LIMIT);
    }
    if json {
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
        ui.line(&tr!("Nada encontrado para '{term}'{}", "Nothing found for '{term}'{}", did_you_mean(&similar)));
        return Ok(1);
    }
    let id_w = found.iter().map(|p| p.id.chars().count()).max().unwrap_or(0);
    let ver_w = found.iter().map(|p| p.latest_version.chars().count()).max().unwrap_or(0);
    for p in &found {
        let mut line = format!("{:<id_w$}  {:<ver_w$}  {}", p.id, p.latest_version, p.name);
        if let Some(tap) = &p.tap {
            line.push_str(&format!(" [{tap}]"));
        }
        if db.get(&p.id).is_some() {
            line.push_str(ts!(" [gerenciado]", " [managed]"));
        }
        ui.line(&line);
    }
    if cut {
        ui.line(&tr!(":: mais de {SEARCH_LIMIT} resultados; refine a busca ou use --all", ":: more than {SEARCH_LIMIT} results; refine the search or use --all"));
    }
    if folded > 0 {
        ui.line(&tr!(":: mais {} para outros idiomas; --all mostra", ":: {} for other languages not shown; --all shows them", count(folded, ts!("pacotes", "packages"))));
    }
    Ok(0)
}
