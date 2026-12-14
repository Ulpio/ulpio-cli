//! Estado gerenciado pelo Ulpio: pacotes (`packages.toml`) e aliases (`aliases.toml`).
//! Nunca grava versão instalada; a verdade sobre versões é o registro do Windows.

use crate::{tr, ts};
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
        Err(e) => Err(e).with_context(|| tr!("lendo {}", "reading {}", path.display())),
    }
}

/// Nome temporário único ao lado de `path` (`<arquivo>.<pid>.<n>.tmp`): dois processos (ou
/// threads) gravando o mesmo arquivo nunca dividem o temporário.
pub fn unique_tmp(path: &Path) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    std::path::PathBuf::from(tmp)
}

/// Grava de forma atômica: temporário único no mesmo diretório, flush para o disco e rename.
/// Sem o flush, uma queda de energia pode deixar o rename feito e o conteúdo vazio.
pub(crate) fn atomic_write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| tr!("criando {}", "creating {}", parent.display()))?;
    }
    let tmp = unique_tmp(path);
    let write = || -> std::io::Result<()> {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| tr!("gravando {}", "writing {}", tmp.display()));
    }
    // Outro processo pode estar lendo o destino neste instante: algumas tentativas curtas.
    let mut last = None;
    for _ in 0..10 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => {
                last = Some(e);
                break;
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(last.expect("ao menos uma tentativa")).with_context(|| tr!("substituindo {}", "replacing {}", path.display()))
}

impl PackageDb {
    pub fn load(path: &Path) -> Result<Self> {
        match read_optional(path)? {
            None => Ok(Self::default()),
            Some(s) => toml::from_str(&s)
                .with_context(|| tr!("arquivo de estado corrompido: {}", "corrupted state file: {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let s = toml::to_string_pretty(self).context(ts!("serializando pacotes", "serializing the packages"))?;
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
                .with_context(|| tr!("arquivo de aliases corrompido: {}", "corrupted aliases file: {}", path.display())),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let s = toml::to_string_pretty(self).context(ts!("serializando aliases", "serializing the aliases"))?;
        atomic_write(path, &s)
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.aliases.get(&name.to_lowercase()).map(String::as_str)
    }

    pub fn set(&mut self, name: &str, id: &str) {
        self.aliases.insert(name.to_lowercase(), id.to_string());
    }
}
