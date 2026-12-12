//! `ulpio tap`: repositórios de terceiros com receitas (ver [`crate::taps`]).

use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::catalog::index::Catalog;
use crate::commands::install::http_client;
use crate::paths::Paths;
use crate::state::PackageDb;
use crate::taps::{self, Tap};
use crate::ui::Ui;

#[derive(Debug, Clone, clap::Subcommand)]
pub enum TapCommand {
    /// Adiciona uma tap: ulpio tap add usuário/repositório
    Add {
        /// Repositório do GitHub (usuário/repositório)
        name: String,
        /// Endereço de um .zip, se a tap não está no GitHub
        url: Option<String>,
        /// Não pede confirmação
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Esquece uma tap; os pacotes instalados dela continuam no PC
    Remove {
        /// usuário/repositório
        name: String,
    },
    /// Valida as receitas de uma pasta local (para quem publica uma tap)
    Check {
        /// Pasta que contém packages\
        dir: PathBuf,
    },
}

/// Quantos IDs mostrar antes da confirmação.
const PREVIEW: usize = 15;

pub async fn tap(paths: &Paths, cmd: Option<TapCommand>, ui: &dyn Ui) -> Result<i32> {
    match cmd {
        None => list(paths, ui),
        Some(TapCommand::Add { name, url, yes }) => add(paths, &name, url, yes, ui).await,
        Some(TapCommand::Remove { name }) => remove(paths, &name, ui),
        Some(TapCommand::Check { dir }) => check(&dir, ui),
    }
}

fn list(paths: &Paths, ui: &dyn Ui) -> Result<i32> {
    let taps = taps::load_dir(&paths.taps_dir());
    if taps.is_empty() {
        ui.line("Nenhuma tap. Adicione com ulpio tap add usuário/repositório");
    }
    for t in taps {
        ui.line(&format!("{}  {} pacotes  {}", t.name, t.ids().len(), t.url));
    }
    Ok(0)
}

async fn add(paths: &Paths, name: &str, url: Option<String>, yes: bool, ui: &dyn Ui) -> Result<i32> {
    if !taps::valid_name(name) {
        ui.line(&format!("erro: {name} não é um nome de tap; use usuário/repositório"));
        return Ok(1);
    }
    paths.ensure_dirs()?;
    let url = url.unwrap_or_else(|| taps::default_url(name));
    let existing = taps::load_dir(&paths.taps_dir());
    let replaced = existing.iter().find(|t| t.name.eq_ignore_ascii_case(name));
    if replaced.is_some_and(|t| t.url == url) {
        ui.line(&format!(":: {name} já está adicionada"));
        return Ok(0);
    }
    let (recipes, bad) = match taps::download(&http_client()?, &url).await {
        Ok(r) => r,
        Err(e) => {
            ui.line(&format!("erro: não foi possível adicionar {name}: {e:#}"));
            return Ok(1);
        }
    };
    let order = replaced.map(|t| t.order).unwrap_or_else(|| existing.iter().map(|t| t.order + 1).max().unwrap_or(0));
    let tap = Tap { name: name.to_string(), url, order, recipes };

    let ids = tap.ids();
    ui.line(&format!(":: {name}: {} pacotes ({})", ids.len(), tap.url));
    for id in ids.iter().take(PREVIEW) {
        ui.line(&format!("  {id}"));
    }
    if ids.len() > PREVIEW {
        ui.line(&format!("  ... e mais {}", ids.len() - PREVIEW));
    }
    for (file, why) in &bad {
        ui.line(&format!("aviso: {file} ignorado: {why}"));
    }
    // Sem o índice baixado ainda, a prioridade do winget vale do mesmo jeito na hora de usar.
    if let Ok(cat) = Catalog::open(&paths.index_db()) {
        for id in &ids {
            if let Some(p) = cat.find_by_id(id)?
                && !p.source().eq_ignore_ascii_case(name)
            {
                ui.line(&format!("aviso: {id} já existe em {}, que tem prioridade", p.source()));
            }
        }
    }
    ui.line("As receitas de uma tap escolhem quais instaladores rodam no seu PC. Ninguém do winget nem do Ulpio as revisa.");
    if !yes && !ui.confirm_default_no("Confia nesta tap e quer adicioná-la? [s/N]") {
        ui.line("Cancelado.");
        return Ok(1);
    }
    taps::save(paths, &tap)?;
    ui.line(&format!(":: {name} adicionada; instale com ulpio install <ID>"));
    Ok(0)
}

fn remove(paths: &Paths, name: &str, ui: &dyn Ui) -> Result<i32> {
    if !taps::valid_name(name) || !taps::delete(paths, name)? {
        ui.line(&format!("{name} não está adicionada"));
        return Ok(1);
    }
    ui.line(&format!(":: {name} removida"));
    let db = PackageDb::load(&paths.packages_file())?;
    let orphans: Vec<&str> = db.packages.iter().filter(|p| p.source.eq_ignore_ascii_case(name)).map(|p| p.id.as_str()).collect();
    if !orphans.is_empty() {
        ui.line(&format!("aviso: continuam instalados, sem receber atualizações: {}", orphans.join(", ")));
    }
    Ok(0)
}

fn check(dir: &Path, ui: &dyn Ui) -> Result<i32> {
    let (ok, bad) = taps::compile_dir(dir)?;
    for r in &ok {
        ui.line(&format!("  ok    {} {}", r.id, r.version));
    }
    for (file, why) in &bad {
        ui.line(&format!("  erro  {file}: {why}"));
    }
    if ok.is_empty() && bad.is_empty() {
        ui.line("nenhuma receita em packages\\");
        return Ok(1);
    }
    ui.line(&format!(":: {} receitas válidas, {} com erro", ok.len(), bad.len()));
    Ok(i32::from(!bad.is_empty()))
}
