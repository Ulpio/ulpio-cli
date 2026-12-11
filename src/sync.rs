//! Lista exportada de pacotes: formato TOML estável, sem versões nem aliases, e a
//! cópia sincronizada em `sync_path` (ex.: OneDrive).

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::paths::Paths;
use crate::state::{PackageDb, atomic_write};
use crate::ui::Ui;

pub const EXPORT_FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedPackage {
    pub id: String,
    pub source: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub auto_pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportFile {
    pub format: u32,
    #[serde(default, rename = "package")]
    pub packages: Vec<ExportedPackage>,
}

/// Pacotes ordenados por ID (sem diferenciar maiúsculas): diff limpo em git/OneDrive.
pub fn export_of(db: &PackageDb) -> ExportFile {
    let mut packages: Vec<ExportedPackage> = db
        .packages
        .iter()
        .map(|p| ExportedPackage {
            id: p.id.clone(),
            source: p.source.clone(),
            pinned: p.pinned,
            auto_pinned: p.auto_pinned,
        })
        .collect();
    packages.sort_by_key(|p| p.id.to_lowercase());
    ExportFile { format: EXPORT_FORMAT, packages }
}

pub fn render(f: &ExportFile) -> Result<String> {
    let body = toml::to_string_pretty(f).context("serializando a lista")?;
    Ok(format!("# Lista de pacotes do Ulpio. Restaure com: ulpio restore <arquivo>\n{body}"))
}

pub fn parse(text: &str) -> Result<ExportFile> {
    let f: ExportFile = toml::from_str(text).context("arquivo de lista inválido")?;
    if f.format != EXPORT_FORMAT {
        bail!("formato de lista {} não suportado; atualize o ulpio", f.format);
    }
    if f.packages.iter().any(|p| p.id.trim().is_empty()) {
        bail!("arquivo de lista inválido: pacote sem id");
    }
    Ok(f)
}

/// Texto de uma lista: UTF-8 (com ou sem BOM) ou UTF-16 com BOM. O `>` do Windows PowerShell
/// 5.1 e o "Unicode" do Bloco de Notas gravam UTF-16 LE com BOM.
pub fn decode_text(bytes: Vec<u8>) -> Result<String> {
    let utf16 = |rest: &[u8], le: bool| -> Result<String> {
        let (pairs, tail) = rest.as_chunks::<2>();
        if !tail.is_empty() {
            bail!("a lista não é um texto UTF-16 válido");
        }
        let units: Vec<u16> =
            pairs.iter().map(|&c| if le { u16::from_le_bytes(c) } else { u16::from_be_bytes(c) }).collect();
        String::from_utf16(&units).context("a lista não é um texto UTF-16 válido")
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).context("a lista não é um texto UTF-8 válido"),
        _ => String::from_utf8(bytes).context("a lista não é um texto UTF-8 válido"),
    }
}

/// Lê uma lista do disco com [`decode_text`].
pub fn read_list_file(path: &std::path::Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("não foi possível ler {}", path.display()))?;
    decode_text(bytes)
}

/// Reescreve a lista em `sync_path`, se configurado. Falhas viram aviso.
pub fn write_sync(paths: &Paths, ui: &dyn Ui) {
    let Ok(cfg) = Config::load(&paths.config_file()) else { return };
    let Some(target) = cfg.sync_path else { return };
    if target.exists() && !read_list_file(&target).ok().is_some_and(|t| parse(&t).is_ok()) {
        ui.line(&format!(
            "aviso: {} existe e não é uma lista do Ulpio; a lista sincronizada não foi atualizada",
            target.display()
        ));
        return;
    }
    let result = PackageDb::load(&paths.packages_file())
        .and_then(|db| render(&export_of(&db)))
        .and_then(|text| atomic_write(&target, &text));
    if let Err(e) = result {
        ui.line(&format!(
            "aviso: não foi possível atualizar a lista sincronizada {}: {e:#}",
            target.display()
        ));
    }
}
