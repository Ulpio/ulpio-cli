//! Configuração do usuário em `config.toml`.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::state::{atomic_write, read_optional};

/// Quais programas o `update` considera.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateScope {
    /// Só pacotes instalados pelo Ulpio.
    #[default]
    Ulpio,
    /// Todos os programas instalados.
    All,
}

impl UpdateScope {
    pub fn as_str(self) -> &'static str {
        match self {
            UpdateScope::Ulpio => "ulpio",
            UpdateScope::All => "all",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub update_scope: UpdateScope,
    #[serde(default)]
    pub first_run_asked: bool,
}

impl Config {
    /// Arquivo ausente → padrão; corrompido → erro com o caminho.
    pub fn load(path: &Path) -> Result<Config> {
        match read_optional(path)? {
            None => Ok(Config::default()),
            Some(s) => toml::from_str(&s)
                .with_context(|| format!("arquivo de configuração corrompido: {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let s = toml::to_string_pretty(self).context("serializando configuração")?;
        atomic_write(path, &s)
    }
}
