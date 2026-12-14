use std::sync::Mutex;

use ulpio::config::Config;
use ulpio::download::DownloadEvent;
use ulpio::paths::Paths;
use ulpio::scheduler::{JobResult, ProgressSink};
use ulpio::state::{ManagedPackage, PackageDb};
use ulpio::sync::{ExportFile, ExportedPackage, export_of, parse, render, write_sync};
use ulpio::ui::Ui;

#[derive(Default)]
struct MemUi {
    lines: Mutex<Vec<String>>,
}

impl ProgressSink for MemUi {
    fn download(&self, _: &DownloadEvent) {}
    fn install_started(&self, _: &str) {}
    fn install_finished(&self, _: &JobResult) {}
}

impl Ui for MemUi {
    fn line(&self, s: &str) {
        self.lines.lock().unwrap().push(s.to_string());
    }
    fn confirm(&self, _: &str) -> bool {
        true
    }
    fn confirm_default_no(&self, _: &str) -> bool {
        false
    }
    fn interactive(&self) -> bool {
        false
    }
    fn begin_installs(&self, _: usize) {}
    fn finish(&self) {}
}

fn pkg(id: &str, alias: Option<&str>, pinned: bool) -> ManagedPackage {
    ManagedPackage {
        id: id.into(),
        source: "winget".into(),
        alias: alias.map(String::from),
        pinned,
        auto_pinned: false,
    }
}

fn sample_db() -> PackageDb {
    PackageDb { packages: vec![pkg("Zen-Team.Zen-Browser", Some("zen-browser"), true), pkg("Git.Git", None, false)] }
}

#[test]
fn export_is_sorted_and_has_no_alias() {
    let text = render(&export_of(&sample_db())).unwrap();
    assert!(text.starts_with("# Lista de pacotes do Ulpio"), "{text}");
    assert!(text.find("Git.Git").unwrap() < text.find("Zen-Team.Zen-Browser").unwrap(), "{text}");
    assert!(!text.contains("alias"), "{text}");
}

#[test]
fn parse_round_trips() {
    let f = export_of(&sample_db());
    assert_eq!(parse(&render(&f).unwrap()).unwrap(), f);
    let empty = ExportFile { format: 1, packages: vec![] };
    assert_eq!(parse(&render(&empty).unwrap()).unwrap(), empty);
}

#[test]
fn parse_rejects_unknown_format() {
    let e = parse("format = 2\n").unwrap_err();
    assert!(format!("{e:#}").contains("formato de lista 2 não suportado"), "{e:#}");
}

#[test]
fn parse_rejects_html() {
    let e = parse("<!doctype html><html></html>").unwrap_err();
    assert!(format!("{e:#}").contains("arquivo de lista inválido"), "{e:#}");
}

#[test]
fn parse_rejects_empty_id() {
    let f = ExportFile {
        format: 1,
        packages: vec![ExportedPackage { id: " ".into(), source: "winget".into(), pinned: false, auto_pinned: false }],
    };
    assert!(parse(&render(&f).unwrap()).is_err());
}

#[test]
fn write_sync_to_missing_drive_is_only_a_warning() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    Config { sync_path: Some(r"Q:\nao\existe\lista.toml".into()), ..Default::default() }
        .save(&paths.config_file())
        .unwrap();
    let ui = MemUi::default();
    write_sync(&paths, &ui);
    let lines = ui.lines.lock().unwrap().join("\n");
    assert!(lines.contains("aviso: não foi possível atualizar a lista sincronizada"), "{lines}");
}

#[test]
fn write_sync_without_path_does_nothing() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let ui = MemUi::default();
    write_sync(&paths, &ui);
    assert!(ui.lines.lock().unwrap().is_empty());
}

#[test]
fn write_sync_does_not_clobber_a_non_list_file() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("ulpio"));
    let target = d.path().join("notas.txt");
    std::fs::write(&target, "minhas notas").unwrap();
    Config { sync_path: Some(target.clone()), ..Default::default() }.save(&paths.config_file()).unwrap();
    let ui = MemUi::default();
    write_sync(&paths, &ui);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "minhas notas");
    let lines = ui.lines.lock().unwrap().join("\n");
    assert!(lines.contains("aviso:") && lines.contains("não é uma lista do Ulpio"), "{lines}");
}

#[test]
fn decode_text_handles_bom_and_utf16() {
    use ulpio::sync::decode_text;
    let s = "format = 1\nção";
    assert_eq!(decode_text(s.as_bytes().to_vec()).unwrap(), s);
    let mut bom8 = vec![0xEF, 0xBB, 0xBF];
    bom8.extend_from_slice(s.as_bytes());
    assert_eq!(decode_text(bom8).unwrap(), s);
    let mut le = vec![0xFF, 0xFE];
    le.extend(s.encode_utf16().flat_map(|u| u.to_le_bytes()));
    assert_eq!(decode_text(le).unwrap(), s);
    let mut be = vec![0xFE, 0xFF];
    be.extend(s.encode_utf16().flat_map(|u| u.to_be_bytes()));
    assert_eq!(decode_text(be).unwrap(), s);
    assert!(decode_text(vec![0xFF, 0xFE, 0x41]).is_err(), "UTF-16 com número ímpar de bytes");
    assert!(decode_text(vec![0xC3, 0x28]).is_err(), "UTF-8 inválido");
}

fn managed(id: &str) -> ManagedPackage {
    ManagedPackage {
        id: id.into(),
        source: "winget".into(),
        alias: None,
        pinned: false,
        auto_pinned: false,
    }
}

fn ids_in(target: &std::path::Path) -> Vec<String> {
    let f = parse(&std::fs::read_to_string(target).unwrap()).unwrap();
    f.packages.into_iter().map(|p| p.id).collect()
}

fn sync_env() -> (tempfile::TempDir, Paths, std::path::PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("ulpio"));
    let target = d.path().join("OneDrive").join("ulpio.toml");
    Config { sync_path: Some(target.clone()), ..Default::default() }.save(&paths.config_file()).unwrap();
    (d, paths, target)
}

fn set_local(paths: &Paths, ids: &[&str]) {
    let mut db = PackageDb::default();
    for id in ids {
        db.upsert(managed(id));
    }
    db.save(&paths.packages_file()).unwrap();
}

/// PC novo: instalar algo antes do restore não apaga a lista que veio do outro PC.
#[test]
fn new_machine_keeps_packages_it_never_saw() {
    let (_d, paths, target) = sync_env();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, "format = 1\n[[package]]\nid = \"Git.Git\"\nsource = \"winget\"\n[[package]]\nid = \"GoLang.Go\"\nsource = \"winget\"\n").unwrap();
    set_local(&paths, &["SQLite.SQLite"]);
    write_sync(&paths, &MemUi::default());
    assert_eq!(ids_in(&target), ["Git.Git", "GoLang.Go", "SQLite.SQLite"]);
}

/// Removido nesta máquina depois de sincronizado: sai da lista. Adicionado em outro PC: fica.
#[test]
fn removals_here_propagate_and_additions_elsewhere_survive() {
    let (_d, paths, target) = sync_env();
    set_local(&paths, &["Git.Git", "GoLang.Go"]);
    write_sync(&paths, &MemUi::default());
    assert_eq!(ids_in(&target), ["Git.Git", "GoLang.Go"]);

    // Outro PC adicionou o 7zip.
    let mut text = std::fs::read_to_string(&target).unwrap();
    text.push_str("\n[[package]]\nid = \"7zip.7zip\"\nsource = \"winget\"\n");
    std::fs::write(&target, text).unwrap();

    // Aqui: remove o Go.
    set_local(&paths, &["Git.Git"]);
    write_sync(&paths, &MemUi::default());
    assert_eq!(ids_in(&target), ["7zip.7zip", "Git.Git"]);
}

/// Trocar o sync-path não usa a base do arquivo antigo.
#[test]
fn base_is_tied_to_the_sync_file() {
    let (d, paths, _target) = sync_env();
    set_local(&paths, &["Git.Git"]);
    write_sync(&paths, &MemUi::default());
    let other = d.path().join("outro.toml");
    std::fs::write(&other, "format = 1\n[[package]]\nid = \"Git.Git\"\nsource = \"winget\"\n[[package]]\nid = \"GoLang.Go\"\nsource = \"winget\"\n").unwrap();
    Config { sync_path: Some(other.clone()), ..Default::default() }.save(&paths.config_file()).unwrap();
    set_local(&paths, &[]);
    write_sync(&paths, &MemUi::default());
    // A base era de outro arquivo: nada aqui foi "removido nesta máquina".
    assert_eq!(ids_in(&other), ["Git.Git", "GoLang.Go"]);
}

/// `ulpio export` sem arquivo grava no sync-path pelo mesmo merge; com arquivo, grava só a local.
#[test]
fn export_to_sync_path_merges_but_explicit_file_does_not() {
    let (d, paths, target) = sync_env();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, "format = 1\n[[package]]\nid = \"Git.Git\"\nsource = \"winget\"\n").unwrap();
    set_local(&paths, &["SQLite.SQLite"]);
    let ui = MemUi::default();
    assert_eq!(ulpio::commands::export::export(&paths, None, &ui).unwrap(), 0);
    assert_eq!(ids_in(&target), ["Git.Git", "SQLite.SQLite"]);
    assert!(ui.lines.lock().unwrap().join("\n").contains("Lista exportada (2 pacotes)"));

    let file = d.path().join("so-esta.toml");
    ulpio::commands::export::export(&paths, Some(file.clone()), &ui).unwrap();
    assert_eq!(ids_in(&file), ["SQLite.SQLite"]);
}

/// A segunda gravação não trata os pacotes dos outros PCs como "removidos aqui".
#[test]
fn packages_of_other_machines_survive_every_write() {
    let (_d, paths, target) = sync_env();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, "format = 1\n[[package]]\nid = \"Git.Git\"\nsource = \"winget\"\n").unwrap();
    set_local(&paths, &["SQLite.SQLite"]);
    write_sync(&paths, &MemUi::default());
    set_local(&paths, &["SQLite.SQLite", "jqlang.jq"]);
    write_sync(&paths, &MemUi::default());
    assert_eq!(ids_in(&target), ["Git.Git", "jqlang.jq", "SQLite.SQLite"]);
    set_local(&paths, &["SQLite.SQLite"]);
    write_sync(&paths, &MemUi::default());
    assert_eq!(ids_in(&target), ["Git.Git", "SQLite.SQLite"]);
}

/// A base gravada até a v0.5.0 mistura os pacotes dos outros PCs: não apaga nada.
#[test]
fn base_from_v0_5_0_is_ignored() {
    let (_d, paths, target) = sync_env();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, "format = 1\n[[package]]\nid = \"Git.Git\"\nsource = \"winget\"\n").unwrap();
    std::fs::write(paths.sync_base_file(), format!("target = '{}'\nids = [\"Git.Git\"]\n", target.display())).unwrap();
    set_local(&paths, &["SQLite.SQLite"]);
    write_sync(&paths, &MemUi::default());
    assert_eq!(ids_in(&target), ["Git.Git", "SQLite.SQLite"]);
}

/// Primeiro comando depois de atualizar da v0.5.0: um `remove` tira da lista o pacote daqui, e só ele.
#[test]
fn base_from_v0_5_0_is_migrated_before_a_remove() {
    let (_d, paths, target) = sync_env();
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    let list = "format = 1\n[[package]]\nid = \"Git.Git\"\nsource = \"winget\"\n[[package]]\nid = \"jqlang.jq\"\nsource = \"winget\"\n";
    std::fs::write(&target, list).unwrap();
    set_local(&paths, &["jqlang.jq"]);
    std::fs::write(paths.sync_base_file(), format!("target = '{}'\nids = [\"Git.Git\", \"jqlang.jq\"]\n", target.display())).unwrap();
    ulpio::sync::migrate_base(&paths).unwrap();
    ulpio::sync::migrate_base(&paths).unwrap(); // já convertida: não muda nada
    set_local(&paths, &[]);
    write_sync(&paths, &MemUi::default());
    assert_eq!(ids_in(&target), ["Git.Git"]);
}
