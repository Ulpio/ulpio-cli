//! Estado gerenciado pelo Ulpio: pacotes (`packages.toml`) e aliases (`aliases.toml`).
//! Nunca grava versão instalada; a verdade sobre versões é o registro do Windows.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedPackage {
    pub id: String,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub auto_pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageDb {
    #[serde(default, rename = "package")]
    pub packages: Vec<ManagedPackage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AliasDb {
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
}

/// Lê o arquivo; `None` se ausente.
pub(crate) fn read_optional(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("lendo {}", path.display())),
    }
}

/// Grava de forma atômica: `<arquivo>.tmp` no mesmo diretório e rename.
pub(crate) fn atomic_write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("criando {}", parent.display()))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, content).with_context(|| format!("gravando {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("substituindo {}", path.display()))?;
    Ok(())
}

impl PackageDb {
    pub fn load(path: &Path) -> Result<Self> {
        match read_optional(path)? {
            None => Ok(Self::default()),
            Some(s) => toml::from_str(&s)
                .with_context(|| format!("arquivo de estado corrompido: {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let s = toml::to_string_pretty(self).context("serializando pacotes")?;
        atomic_write(path, &s)
    }

    pub fn get(&self, id: &str) -> Option<&ManagedPackage> {
        self.packages.iter().find(|p| p.id.eq_ignore_ascii_case(id))
    }

    pub fn upsert(&mut self, p: ManagedPackage) {
        match self.packages.iter_mut().find(|q| q.id.eq_ignore_ascii_case(&p.id)) {
            Some(slot) => *slot = p,
            None => self.packages.push(p),
        }
    }
}

impl AliasDb {
    pub fn load(path: &Path) -> Result<Self> {
        match read_optional(path)? {
            None => Ok(Self::default()),
            Some(s) => toml::from_str(&s)
                .with_context(|| format!("arquivo de aliases corrompido: {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let s = toml::to_string_pretty(self).context("serializando aliases")?;
        atomic_write(path, &s)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.aliases.get(&name.to_lowercase()).map(String::as_str)
    }

    pub fn set(&mut self, name: &str, id: &str) {
        self.aliases.insert(name.to_lowercase(), id.to_string());
    }
}
