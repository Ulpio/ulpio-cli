//! Configuração do usuário em `config.toml`.

use crate::{tr, ts};
use std::path::{Path, PathBuf};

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
    /// Onde o export da lista é mantido em dia (ex.: pasta do OneDrive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_path: Option<PathBuf>,
    /// Downloads simultâneos (1 a 16); ausente = padrão.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<usize>,
    /// Idioma das mensagens; ausente = o do Windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<crate::lang::Lang>,
    /// Pacotes NÃO gerenciados fixados com `ulpio pin <ID>`: o update (escopo `all`) não mexe.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hold: Vec<String>,
}

/// Downloads simultâneos quando `downloads` não está configurado.
pub const DEFAULT_DOWNLOADS: usize = 6;

impl Config {
    /// `id` está em `hold` (sem diferenciar maiúsculas).
    pub fn is_held(&self, id: &str) -> bool {
        self.hold.iter().any(|h| h.eq_ignore_ascii_case(id))
    }

    pub fn concurrency(&self) -> usize {
        self.downloads.unwrap_or(DEFAULT_DOWNLOADS)
    }

    /// Arquivo ausente → padrão; corrompido → erro com o caminho.
    pub fn load(path: &Path) -> Result<Config> {
        match read_optional(path)? {
            None => Ok(Config::default()),
            Some(s) => toml::from_str(&s)
                .with_context(|| tr!("arquivo de configuração corrompido: {}", "corrupted configuration file: {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let s = toml::to_string_pretty(self).context(ts!("serializando configuração", "serializing the configuration"))?;
        atomic_write(path, &s)
    }
}
