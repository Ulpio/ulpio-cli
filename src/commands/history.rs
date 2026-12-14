//! `ulpio history`: o que o Ulpio instalou, atualizou e removeu, do mais novo para o mais antigo.

use crate::{tr, ts};
use anyhow::Result;

use crate::history::{Action, Entry, load};
use crate::paths::Paths;
use crate::ui::Ui;

/// Quantas alterações aparecem sem `-n`.
pub const DEFAULT_LIMIT: usize = 30;

pub fn history(paths: &Paths, pkg: Option<&str>, limit: usize, json: bool, ui: &dyn Ui) -> Result<i32> {
    let filter = pkg.map(str::to_lowercase);
    let mut rows: Vec<Entry> = load(paths)?;
    rows.retain(|e| filter.as_ref().is_none_or(|f| e.id.to_lowercase().contains(f)));
    rows.reverse();
    let total = rows.len();
    rows.truncate(limit);
    let code = i32::from(total == 0 && pkg.is_some());
    if json {
        ui.line(&serde_json::to_string_pretty(&rows)?);
        return Ok(code);
    }
    if total == 0 {
        ui.line(&match pkg {
            Some(p) => tr!("Nada registrado para '{p}'", "Nothing recorded for '{p}'"),
            None => ts!("Nenhuma alteração registrada ainda.", "No changes recorded yet.").to_string(),
        });
        return Ok(code);
    }
    let id_w = rows.iter().map(|e| e.id.chars().count()).max().unwrap_or(0);
    for e in &rows {
        let verb = match e.action {
            Action::Install => ts!("instalado", "installed"),
            Action::Update => ts!("atualizado", "updated"),
            Action::Remove => ts!("removido", "removed"),
        };
        let versions: Vec<&str> = [&e.from, &e.to].into_iter().flatten().map(String::as_str).collect();
        // `2026-12-13T14:05:09` -> `2026-12-13 14:05`
        let when: String = e.time.replace('T', " ").chars().take(16).collect();
        ui.line(format!("{when}  {verb:<10}  {:<id_w$}  {}", e.id, versions.join(" → ")).trim_end());
    }
    if total > rows.len() {
        ui.line(&tr!(":: mostrando {} de {total}; use -n para ver mais", ":: showing {} of {total}; use -n to see more", rows.len()));
    }
    Ok(code)
}
