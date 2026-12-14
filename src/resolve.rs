//! Resolução de nomes digitados pelo usuário para pacotes do catálogo.

use crate::tr;
use std::io::IsTerminal;

use anyhow::Result;

use crate::catalog::index::{Catalog, CatalogPackage};
use crate::state::AliasDb;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Alias,
    Id,
    Moniker,
    ExactName,
    UserChoice,
}

#[derive(Debug, Clone)]
pub enum Resolution {
    Found { input: String, pkg: CatalogPackage, via: Via },
    Ambiguous { input: String, candidates: Vec<CatalogPackage> },
    /// `similar`: nomes parecidos, para o caso de um erro de digitação.
    NotFound { input: String, similar: Vec<CatalogPackage> },
}

const MAX_CANDIDATES: usize = 10;
/// Quantos IDs cabem na mensagem de um nome que não deu em um pacote só.
pub const MAX_SUGGESTIONS: usize = 3;

fn join_ids(pkgs: &[CatalogPackage]) -> String {
    pkgs.iter().map(|p| p.id.as_str()).collect::<Vec<_>>().join(", ")
}

/// "; quis dizer A, B?", ou nada se não há sugestão.
pub fn did_you_mean(similar: &[CatalogPackage]) -> String {
    if similar.is_empty() { String::new() } else { tr!("; quis dizer {}?", "; did you mean {}?", join_ids(similar)) }
}

fn found(input: &str, pkg: CatalogPackage, via: Via) -> Resolution {
    Resolution::Found { input: input.to_string(), pkg, via }
}

/// Último segmento do ID (`GoLang.Go` -> `Go`).
fn last_segment(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

pub fn resolve_one(cat: &Catalog, aliases: &AliasDb, input: &str) -> Result<Resolution> {
    let input = input.trim();
    if let Some(id) = aliases.get(input)
        && let Some(pkg) = cat.find_by_id(id)?
    {
        return Ok(found(input, pkg, Via::Alias));
    }
    if let Some(pkg) = cat.find_by_id(input)? {
        return Ok(found(input, pkg, Via::Id));
    }
    // O winget inteiro antes das taps: uma receita com o moniker ou o nome de um pacote de lá não
    // muda o que `ulpio install spotify` instala.
    let lower = input.to_lowercase();
    let exact = |found: Vec<CatalogPackage>| -> Vec<CatalogPackage> {
        let same = |p: &CatalogPackage| p.name.to_lowercase() == lower || last_segment(&p.id).to_lowercase() == lower;
        found.into_iter().filter(same).collect()
    };
    let mut mon = cat.find_by_moniker(input)?;
    if mon.len() == 1 {
        return Ok(found(input, mon.remove(0), Via::Moniker));
    }
    let mut named = exact(cat.search_winget(input, MAX_CANDIDATES)?);
    if named.len() == 1 {
        return Ok(found(input, named.remove(0), Via::ExactName));
    }
    if mon.is_empty() && named.is_empty() {
        let mut mon = cat.find_tap_by_moniker(input);
        if mon.len() == 1 {
            return Ok(found(input, mon.remove(0), Via::Moniker));
        }
        let mut named = exact(cat.search_taps(input, MAX_CANDIDATES)?);
        if named.len() == 1 {
            return Ok(found(input, named.remove(0), Via::ExactName));
        }
    }
    let mut cands = cat.search(input, MAX_CANDIDATES)?;
    // Um único resultado aproximado ("terminal" -> Windows Terminal) também passa pelo menu:
    // instalar ou remover outro pacote por um erro de digitação não pode ser silencioso.
    Ok(match cands.len() {
        0 => Resolution::NotFound { input: input.to_string(), similar: cat.suggest(input, MAX_SUGGESTIONS)? },
        _ => {
            cands.truncate(MAX_CANDIDATES);
            Resolution::Ambiguous { input: input.to_string(), candidates: cands }
        }
    })
}

/// Remove `Found` repetidos (mesmo `pkg.id`, sem diferenciar maiúsculas), mantendo o primeiro.
fn dedup_found(res: Vec<Resolution>) -> Vec<Resolution> {
    let mut seen = std::collections::HashSet::new();
    res.into_iter()
        .filter(|r| match r {
            Resolution::Found { pkg, .. } => seen.insert(pkg.id.to_lowercase()),
            _ => true,
        })
        .collect()
}

pub fn resolve_all(cat: &Catalog, aliases: &AliasDb, inputs: &[String]) -> Result<Vec<Resolution>> {
    let res = inputs.iter().map(|i| resolve_one(cat, aliases, i)).collect::<Result<Vec<_>>>()?;
    Ok(dedup_found(res))
}

pub trait Chooser {
    /// Índice escolhido em `candidates`, ou `None` se não houver escolha.
    fn choose(&self, input: &str, candidates: &[CatalogPackage]) -> Option<usize>;
}

/// Nunca escolhe (usado com `-y`).
pub struct NeverChooser;

impl Chooser for NeverChooser {
    fn choose(&self, _: &str, _: &[CatalogPackage]) -> Option<usize> {
        None
    }
}

fn menu_line(p: &CatalogPackage) -> String {
    let tap = p.tap.as_ref().map(|t| format!(" [tap {t}]")).unwrap_or_default();
    format!("{} ({}) {}{tap}", p.name, p.id, p.latest_version)
}

/// Menu interativo no terminal.
pub struct TerminalChooser;

impl Chooser for TerminalChooser {
    fn choose(&self, input: &str, candidates: &[CatalogPackage]) -> Option<usize> {
        // O menu é desenhado no stderr: com ele redirecionado (`2> log`) ficaria invisível
        // esperando uma tecla. Sem os dois terminais, não há escolha (como com `-y`).
        if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            return None;
        }
        if let [p] = candidates {
            return dialoguer::Confirm::new()
                .with_prompt(tr!("Nenhum pacote se chama exatamente '{input}'. Usar {}?", "No package is called exactly '{input}'. Use {}?",
                    menu_line(p)
                ))
                .default(true)
                .interact_opt()
                .ok()
                .flatten()
                .and_then(|yes| yes.then_some(0));
        }
        let items: Vec<String> = candidates.iter().map(menu_line).collect();
        dialoguer::Select::new()
            .with_prompt(tr!("Vários pacotes correspondem a '{input}'. Qual instalar?", "Several packages match '{input}'. Which one?"))
            .items(&items)
            .default(0)
            .interact_opt()
            .ok()
            .flatten()
    }
}

/// Entrada que não virou pacote, com o motivo.
pub type Failure = (String, String);

pub fn settle(
    res: Vec<Resolution>,
    chooser: &dyn Chooser,
    aliases: &mut AliasDb,
) -> (Vec<(String, CatalogPackage)>, Vec<Failure>) {
    let mut settled = Vec::new();
    let mut failed = Vec::new();
    for r in res {
        match r {
            Resolution::Found { .. } => settled.push(r),
            Resolution::NotFound { input, similar } => {
                failed.push((input, tr!("não encontrado no catálogo{}", "not found in the catalog{}", did_you_mean(&similar))));
            }
            Resolution::Ambiguous { input, candidates } => {
                match chooser.choose(&input, &candidates).filter(|&i| i < candidates.len()) {
                    Some(i) => {
                        let pkg = candidates[i].clone();
                        aliases.set(&input, &pkg.id);
                        settled.push(Resolution::Found { input, pkg, via: Via::UserChoice });
                    }
                    None if candidates.len() == 1 => {
                        let why = tr!("nome não exato; quis dizer {}? use o ID", "not an exact name; did you mean {}? use the ID", candidates[0].id);
                        failed.push((input, why));
                    }
                    None => {
                        let shown = &candidates[..candidates.len().min(MAX_SUGGESTIONS)];
                        let mut why = tr!("nome ambíguo; use o ID exato: {}", "ambiguous name; use the exact ID: {}", join_ids(shown));
                        if candidates.len() > shown.len() {
                            why.push_str(&tr!(", ... (ulpio search {input} mostra mais)", ", ... (ulpio search {input} shows more)"));
                        }
                        failed.push((input, why));
                    }
                }
            }
        }
    }
    let ok = dedup_found(settled)
        .into_iter()
        .filter_map(|r| match r {
            Resolution::Found { input, pkg, .. } => Some((input, pkg)),
            _ => None,
        })
        .collect();
    (ok, failed)
}
