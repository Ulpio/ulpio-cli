//! Caminhos de dados do Ulpio. Só calcula caminhos; criar diretórios é explícito via `ensure_dirs`.

use crate::{tr, ts};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// Usa `ULPIO_HOME` se definida; senão `%LOCALAPPDATA%\ulpio`.
    pub fn from_env() -> Result<Paths> {
        if let Some(home) = std::env::var_os("ULPIO_HOME") {
            // Absoluta: o helper elevado roda com outro diretório de trabalho.
            let home = PathBuf::from(home);
            let home = std::path::absolute(&home).unwrap_or(home);
            return Ok(Paths::with_root(home));
        }
        let local = std::env::var_os("LOCALAPPDATA")
            .context(ts!("LOCALAPPDATA não definida e ULPIO_HOME ausente", "LOCALAPPDATA is not set and neither is ULPIO_HOME"))?;
        Ok(Paths::with_root(PathBuf::from(local).join("ulpio")))
    }

    pub fn with_root(root: PathBuf) -> Paths {
        Paths { root }
    }

    pub fn catalog_dir(&self) -> PathBuf {
        self.root.join("catalog")
    }

    /// As taps compiladas ([`crate::taps`]), ao lado do índice.
    pub fn taps_dir(&self) -> PathBuf {
        self.catalog_dir().join("taps")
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

    /// O que o Ulpio extraiu de cada portátil ([`crate::exec::portable_files`]).
    pub fn portable_files_dir(&self) -> PathBuf {
        self.root.join("portable")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.root.join("bin")
    }

    /// O `ulpio.exe` em execução, se for a cópia instalada em `bin_dir()` (builds em outro lugar
    /// nunca se auto-atualizam).
    pub fn self_exe_in_bin(&self) -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
        let bin = self.bin_dir().canonicalize().ok()?;
        exe.starts_with(bin).then_some(exe)
    }

    /// O `ulpio.exe` em execução foi instalado pelo winget (`...\WinGet\Packages\Ulpio.Ulpio_<fonte>\`).
    pub fn self_from_winget() -> bool {
        // Canônico: o winget abre o ulpio por um link simbólico em outra pasta.
        std::env::current_exe().and_then(|e| e.canonicalize()).is_ok_and(|e| is_winget_copy(&e))
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }

    pub fn packages_file(&self) -> PathBuf {
        self.root.join("packages.toml")
    }

    pub fn config_file(&self) -> PathBuf {
        self.root.join("config.toml")
    }

    pub fn aliases_file(&self) -> PathBuf {
        self.root.join("aliases.toml")
    }

    /// IDs da última lista que esta máquina gravou em `sync_path` (base do merge em [`crate::sync`]).
    pub fn sync_base_file(&self) -> PathBuf {
        self.root.join("sync-base.toml")
    }

    /// O que já foi instalado, atualizado e removido ([`crate::history`]).
    pub fn history_file(&self) -> PathBuf {
        self.root.join("history.jsonl")
    }

    /// Trava entre processos dos comandos que alteram o estado ([`crate::lock`]).
    pub fn lock_file(&self) -> PathBuf {
        self.root.join("ulpio.lock")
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
                .with_context(|| tr!("criando {}", "creating {}", dir.display()))?;
        }
        Ok(())
    }
}

fn is_winget_copy(exe: &Path) -> bool {
    let mut dirs = exe.ancestors().skip(1).filter_map(|d| Some(d.file_name()?.to_string_lossy().to_lowercase()));
    dirs.next().is_some_and(|d| d.starts_with("ulpio.ulpio_"))
        && dirs.next().is_some_and(|d| d == "packages")
        && dirs.next().is_some_and(|d| d == "winget")
}

/// Valida um segmento de caminho vindo do catálogo (id, versão, extensão) antes de usá-lo em `join`.
pub fn safe_segment(s: &str) -> Result<&str> {
    let bad = s.is_empty()
        || s == "."
        || s == ".."
        || s.ends_with('.')
        || s.ends_with(' ')
        || s.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control());
    if bad {
        anyhow::bail!(tr!("Valor inválido para uso em caminho: {s:?}", "Invalid value for use in a path: {s:?}"));
    }
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_segment_accepts_and_rejects() {
        for ok in ["Discord.Discord", "1.0.9270", "exe"] {
            assert_eq!(safe_segment(ok).unwrap(), ok);
        }
        for bad in ["..", ".", "a/b", "a\\b", "C:", "", "x.", "x ", "a\nb"] {
            assert!(safe_segment(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn recognizes_the_copy_installed_by_winget() {
        for yes in [
            r"C:\Users\u\AppData\Local\Microsoft\WinGet\Packages\Ulpio.Ulpio_Microsoft.Winget.Source_8wekyb3d8bbwe\ulpio.exe",
            r"\\?\C:\Program Files\WinGet\Packages\Ulpio.Ulpio__DefaultSource\ulpio.exe",
        ] {
            assert!(is_winget_copy(Path::new(yes)), "{yes}");
        }
        for no in [r"C:\Users\u\AppData\Local\ulpio\bin\ulpio.exe", r"C:\WinGet\Packages\Outro.App_x\ulpio.exe", r"C:\ulpio.exe"] {
            assert!(!is_winget_copy(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn ulpio_home_overrides_root() {
        let d = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("ULPIO_HOME", d.path()) }; // único teste que mexe em env
        let p = Paths::from_env().unwrap();
        assert_eq!(p.index_db(), d.path().join("catalog").join("index.db"));
        assert_eq!(p.bin_dir(), d.path().join("bin"));

        // Raiz relativa vira absoluta (o helper elevado roda em outro diretório).
        unsafe { std::env::set_var("ULPIO_HOME", "rel_home") };
        let p = Paths::from_env().unwrap();
        assert!(p.root.is_absolute(), "{:?}", p.root);
        assert!(p.root.ends_with("rel_home"));
    }
}
