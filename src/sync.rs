//! Lista exportada de pacotes: formato TOML estável, sem versões nem aliases, e a
//! cópia sincronizada em `sync_path` (ex.: OneDrive).

use crate::{tr, ts};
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
    let body = toml::to_string_pretty(f).context(ts!("serializando a lista", "serializing the list"))?;
    Ok(tr!("# Lista de pacotes do Ulpio. Restaure com: ulpio restore <arquivo>\n{body}", "# Ulpio package list. Restore it with: ulpio restore <file>\n{body}"))
}

pub fn parse(text: &str) -> Result<ExportFile> {
    let f: ExportFile = toml::from_str(text).context(ts!("arquivo de lista inválido", "invalid list file"))?;
    if f.format != EXPORT_FORMAT {
        bail!(tr!("formato de lista {} não suportado; atualize o ulpio", "unsupported list format {}; update ulpio", f.format));
    }
    if f.packages.iter().any(|p| p.id.trim().is_empty()) {
        bail!(tr!("arquivo de lista inválido: pacote sem id", "invalid list file: package without an id"));
    }
    Ok(f)
}

/// Texto de uma lista: UTF-8 (com ou sem BOM) ou UTF-16 com BOM. O `>` do Windows PowerShell
/// 5.1 e o "Unicode" do Bloco de Notas gravam UTF-16 LE com BOM.
pub fn decode_text(bytes: Vec<u8>) -> Result<String> {
    let utf16 = |rest: &[u8], le: bool| -> Result<String> {
        let (pairs, tail) = rest.as_chunks::<2>();
        if !tail.is_empty() {
            bail!(tr!("a lista não é um texto UTF-16 válido", "the list is not valid UTF-16 text"));
        }
        let units: Vec<u16> =
            pairs.iter().map(|&c| if le { u16::from_le_bytes(c) } else { u16::from_be_bytes(c) }).collect();
        String::from_utf16(&units).context(ts!("a lista não é um texto UTF-16 válido", "the list is not valid UTF-16 text"))
    };
    match bytes.as_slice() {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8(rest.to_vec()).context(ts!("a lista não é um texto UTF-8 válido", "the list is not valid UTF-8 text")),
        _ => String::from_utf8(bytes).context(ts!("a lista não é um texto UTF-8 válido", "the list is not valid UTF-8 text")),
    }
}

/// Lê uma lista do disco com [`decode_text`].
pub fn read_list_file(path: &std::path::Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| tr!("não foi possível ler {}", "could not read {}", path.display()))?;
    decode_text(bytes)
}

/// Os pacotes desta máquina quando ela gravou a lista sincronizada pela última vez. Até a v0.5.0
/// o campo era `ids` e tinha a lista inteira, com os pacotes dos outros PCs: é ignorado.
#[derive(Debug, Default, Serialize, Deserialize)]
struct SyncBase {
    target: std::path::PathBuf,
    #[serde(default)]
    local: Vec<String>,
}

/// IDs da base, se ela for deste `target` (trocar o sync-path zera a base).
fn load_base(paths: &Paths, target: &std::path::Path) -> std::collections::HashSet<String> {
    std::fs::read_to_string(paths.sync_base_file())
        .ok()
        .and_then(|t| toml::from_str::<SyncBase>(&t).ok())
        .filter(|b| b.target.as_os_str().eq_ignore_ascii_case(target.as_os_str()))
        .map(|b| b.local.iter().map(|i| i.to_lowercase()).collect())
        .unwrap_or_default()
}

/// Converte a base gravada até a v0.5.0 (campo `ids`: a lista inteira) para a atual. Roda antes
/// do comando, com a lista local ainda intacta: um `remove` logo em seguida sabe o que era daqui.
pub fn migrate_base(paths: &Paths) -> Result<()> {
    #[derive(Deserialize)]
    struct Old {
        target: std::path::PathBuf,
        ids: Vec<String>,
    }
    let file = paths.sync_base_file();
    let Some(old) = std::fs::read_to_string(&file).ok().and_then(|t| toml::from_str::<Old>(&t).ok()) else {
        return Ok(());
    };
    let db = PackageDb::load(&paths.packages_file())?;
    let local = old.ids.into_iter().filter(|id| db.packages.iter().any(|p| p.id.eq_ignore_ascii_case(id))).collect();
    atomic_write(&file, &toml::to_string(&SyncBase { target: old.target, local })?)
}

/// Lista a gravar: a desta máquina mais os pacotes da lista atual que esta máquina nunca viu
/// (adicionados em outro PC, ou ainda não restaurados aqui). Um pacote só sai da lista se esta
/// máquina já o tinha gravado lá e depois o removeu.
fn merge(local: ExportFile, remote: Option<ExportFile>, base: &std::collections::HashSet<String>) -> ExportFile {
    let mut out = local;
    let have: std::collections::HashSet<String> = out.packages.iter().map(|p| p.id.to_lowercase()).collect();
    if let Some(remote) = remote {
        out.packages.extend(remote.packages.into_iter().filter(|p| {
            let id = p.id.to_lowercase();
            !have.contains(&id) && !base.contains(&id)
        }));
    }
    out.packages.sort_by_key(|p| p.id.to_lowercase());
    out.packages.dedup_by(|a, b| a.id.eq_ignore_ascii_case(&b.id));
    out
}

/// Atualiza a lista em `sync_path`, se configurado, com merge (ver [`merge`]). Falhas viram aviso.
/// Devolve quantos pacotes a lista gravada tem (`None`: nada gravado).
pub fn write_sync(paths: &Paths, ui: &dyn Ui) -> Option<usize> {
    let cfg = Config::load(&paths.config_file()).ok()?;
    let target = cfg.sync_path?;
    let remote = if target.exists() {
        match read_list_file(&target).and_then(|t| parse(&t)) {
            Ok(f) => Some(f),
            Err(_) => {
                ui.line(&tr!("aviso: {} existe e não é uma lista do Ulpio; a lista sincronizada não foi atualizada", "warning: {} exists and is not an Ulpio list; the synced list was not updated",
                    target.display()
                ));
                return None;
            }
        }
    } else {
        None
    };
    let base = load_base(paths, &target);
    let result = PackageDb::load(&paths.packages_file()).and_then(|db| {
        let local: Vec<String> = db.packages.iter().map(|p| p.id.clone()).collect();
        let list = merge(export_of(&db), remote, &base);
        atomic_write(&target, &render(&list)?)?;
        let n = list.packages.len();
        // Só o que é desta máquina: um pacote de outro PC nunca foi "removido aqui".
        let base = toml::to_string(&SyncBase { target: target.clone(), local })?;
        atomic_write(&paths.sync_base_file(), &base)?;
        Ok(n)
    });
    match result {
        Ok(n) => Some(n),
        Err(e) => {
            ui.line(&tr!("aviso: não foi possível atualizar a lista sincronizada {}: {e:#}", "warning: could not update the synced list {}: {e:#}",
                target.display()
            ));
            None
        }
    }
}
