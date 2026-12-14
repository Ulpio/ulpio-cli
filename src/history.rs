//! Histórico do que o Ulpio instalou, atualizou e removeu: uma linha JSON por alteração em
//! `history.jsonl`. É só um registro: nada é decidido por ele (a verdade sobre as versões continua
//! sendo o Windows).

use crate::tr;
use std::io::Write;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::paths::Paths;
use crate::state::read_optional;
use crate::ui::Ui;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Install,
    Update,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Hora local, `2026-12-13T14:05:09`.
    pub time: String,
    pub action: Action,
    pub id: String,
    /// Versão de antes (`update` e `remove`), se o Windows a informava.
    pub from: Option<String>,
    /// Versão nova (`install` e `update`).
    pub to: Option<String>,
}

fn now() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

fn append(paths: &Paths, e: &Entry) -> Result<()> {
    let path = paths.history_file();
    let mut line = serde_json::to_string(e)?;
    line.push('\n');
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()))
        .with_context(|| tr!("gravando {}", "writing {}", path.display()))
}

/// Registra uma alteração que já aconteceu: se não der para gravar, é só um aviso.
pub fn record(paths: &Paths, ui: &dyn Ui, action: Action, id: &str, from: Option<&str>, to: Option<&str>) {
    let e = Entry { time: now(), action, id: id.into(), from: from.map(Into::into), to: to.map(Into::into) };
    if let Err(e) = append(paths, &e) {
        ui.line(&tr!("aviso: {id} não entrou no histórico: {e:#}", "warning: {id} was not added to the history: {e:#}"));
    }
}

/// Todas as alterações, da mais antiga para a mais nova. Uma linha que não dá para ler (gravação
/// interrompida no meio) é ignorada.
pub fn load(paths: &Paths) -> Result<Vec<Entry>> {
    let text = read_optional(&paths.history_file())?.unwrap_or_default();
    Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}
