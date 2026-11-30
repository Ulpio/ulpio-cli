//! Caminhos de dados do Ulpio. Só calcula caminhos; criar diretórios é explícito via `ensure_dirs`.

use std::path::PathBuf;

use anyhow::{Context, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// Usa `ULPIO_HOME` se definida; senão `%LOCALAPPDATA%\ulpio`.
    pub fn from_env() -> Result<Paths> {
        if let Some(home) = std::env::var_os("ULPIO_HOME") {
            return Ok(Paths::with_root(PathBuf::from(home)));
        }
        let local = std::env::var_os("LOCALAPPDATA")
            .context("LOCALAPPDATA não definida e ULPIO_HOME ausente")?;
        Ok(Paths::with_root(PathBuf::from(local).join("ulpio")))
    }

    pub fn with_root(root: PathBuf) -> Paths {
        Paths { root }
    }

    pub fn catalog_dir(&self) -> PathBuf {
        self.root.join("catalog")
    }

    pub fn index_db(&self) -> PathBuf {
        self.catalog_dir().join("index.db")
    }

    pub fn manifest_cache(&self) -> PathBuf {
        self.catalog_dir().join("manifests")
    }

    pub fn download_cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn apps_dir(&self) -> PathBuf {
        self.root.join("apps")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn packages_file(&self) -> PathBuf {
        self.root.join("packages.toml")
    }

    pub fn aliases_file(&self) -> PathBuf {
        self.root.join("aliases.toml")
    }

    /// Cria os diretórios de dados (não os arquivos).
    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            self.catalog_dir(),
            self.manifest_cache(),
            self.download_cache(),
            self.apps_dir(),
            self.bin_dir(),
            self.logs_dir(),
        ] {
            std::fs::create_dir_all(&dir)
                .with_context(|| format!("criando {}", dir.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ulpio_home_overrides_root() {
        let d = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("ULPIO_HOME", d.path()) }; // único teste que mexe em env
        let p = Paths::from_env().unwrap();
        assert_eq!(p.index_db(), d.path().join("catalog").join("index.db"));
        assert_eq!(p.bin_dir(), d.path().join("bin"));
    }
}
