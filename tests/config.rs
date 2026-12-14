use std::sync::Mutex;

use ulpio::commands::config::run_config;
use ulpio::config::{Config, UpdateScope};
use ulpio::download::DownloadEvent;
use ulpio::paths::Paths;
use ulpio::scheduler::{JobResult, ProgressSink};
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

fn s(x: &str) -> Option<String> {
    Some(x.to_string())
}

#[test]
fn missing_file_is_default() {
    let d = tempfile::tempdir().unwrap();
    let c = Config::load(&d.path().join("config.toml")).unwrap();
    assert_eq!(c.update_scope, UpdateScope::Ulpio);
    assert!(!c.first_run_asked);
}

#[test]
fn roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("config.toml");
    let c = Config { update_scope: UpdateScope::All, first_run_asked: true, ..Default::default() };
    c.save(&f).unwrap();
    assert!(std::fs::read_to_string(&f).unwrap().contains("update_scope = \"all\""));
    assert_eq!(Config::load(&f).unwrap(), c);
}

#[test]
fn corrupt_file_errors_with_path() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("config.toml");
    std::fs::write(&f, "update_scope = [").unwrap();
    let e = Config::load(&f).unwrap_err();
    assert!(format!("{e:#}").contains("config.toml"));
}

#[test]
fn set_scope_marks_asked() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let ui = MemUi::default();
    assert_eq!(run_config(&paths, s("update-scope"), s("all"), &ui).unwrap(), 0);
    let c = Config::load(&paths.config_file()).unwrap();
    assert_eq!(c.update_scope, UpdateScope::All);
    assert!(c.first_run_asked);
    run_config(&paths, None, None, &ui).unwrap();
    assert!(ui.lines.lock().unwrap().iter().any(|l| l == "update-scope = all"));
}

#[test]
fn invalid_value_fails() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let ui = MemUi::default();
    assert_eq!(run_config(&paths, s("update-scope"), s("tudo"), &ui).unwrap(), 1);
    assert!(!paths.config_file().exists());
    assert_eq!(
        ui.lines.lock().unwrap()[0],
        "erro: valor inválido para update-scope: tudo (use ulpio ou all)"
    );
    assert_eq!(run_config(&paths, s("foo"), None, &ui).unwrap(), 1);
    assert_eq!(ui.lines.lock().unwrap()[1], "erro: chave desconhecida: foo (existem: update-scope, sync-path, downloads, language)");
}

#[test]
fn sync_path_must_be_absolute_and_writes_immediately() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("ulpio"));
    let ui = MemUi::default();
    assert_eq!(run_config(&paths, s("sync-path"), s(r"rel\x.toml"), &ui).unwrap(), 1);
    assert!(ui.lines.lock().unwrap().last().unwrap().contains("sync-path precisa ser um caminho absoluto"));
    let target = d.path().join("sync").join("lista.toml");
    assert_eq!(run_config(&paths, s("sync-path"), s(target.to_str().unwrap()), &ui).unwrap(), 0);
    assert!(target.exists());
    assert_eq!(Config::load(&paths.config_file()).unwrap().sync_path.as_deref(), Some(target.as_path()));
    run_config(&paths, None, None, &ui).unwrap();
    assert!(ui.lines.lock().unwrap().iter().any(|l| l.starts_with("sync-path = ")));
    assert_eq!(run_config(&paths, s("sync-path"), s("none"), &ui).unwrap(), 0);
    assert_eq!(Config::load(&paths.config_file()).unwrap().sync_path, None);
}

#[test]
fn sync_path_keeps_an_existing_list() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("ulpio"));
    let ui = MemUi::default();
    let target = d.path().join("lista.toml");
    let body = "format = 1\n\n[[package]]\nid = \"Git.Git\"\nsource = \"winget\"\n";
    std::fs::write(&target, body).unwrap();
    assert_eq!(run_config(&paths, s("sync-path"), s(target.to_str().unwrap()), &ui).unwrap(), 0);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), body);
    assert_eq!(Config::load(&paths.config_file()).unwrap().sync_path.as_deref(), Some(target.as_path()));
    assert!(ui.lines.lock().unwrap().iter().any(|l| l.contains("já existe; rode ulpio restore")));
}

#[test]
fn sync_path_refuses_an_existing_non_list_file() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("ulpio"));
    let ui = MemUi::default();
    let target = d.path().join("notas.txt");
    std::fs::write(&target, "minhas notas").unwrap();
    assert_eq!(run_config(&paths, s("sync-path"), s(target.to_str().unwrap()), &ui).unwrap(), 1);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "minhas notas");
    assert_eq!(Config::load(&paths.config_file()).unwrap().sync_path, None);
    assert!(ui.lines.lock().unwrap().iter().any(|l| l.contains("existe e não é uma lista do Ulpio")));
}

#[test]
fn downloads_is_validated_and_shown() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let ui = MemUi::default();
    run_config(&paths, None, None, &ui).unwrap();
    assert!(ui.lines.lock().unwrap().iter().any(|l| l == "downloads = 6"));
    assert_eq!(run_config(&paths, s("downloads"), s("8"), &ui).unwrap(), 0);
    assert_eq!(Config::load(&paths.config_file()).unwrap().downloads, Some(8));
    assert!(ui.lines.lock().unwrap().iter().any(|l| l == "downloads = 8"));
    for bad in ["0", "17", "abc"] {
        assert_eq!(run_config(&paths, s("downloads"), s(bad), &ui).unwrap(), 1, "{bad}");
        assert_eq!(ui.lines.lock().unwrap().last().unwrap(), "erro: downloads precisa estar entre 1 e 16");
        assert_eq!(Config::load(&paths.config_file()).unwrap().downloads, Some(8));
    }
    assert_eq!(run_config(&paths, s("downloads"), s("default"), &ui).unwrap(), 0);
    assert_eq!(Config::load(&paths.config_file()).unwrap().downloads, None);
    assert_eq!(ui.lines.lock().unwrap().last().unwrap(), "downloads = 6");
}

#[test]
fn old_config_without_downloads_still_loads() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("config.toml");
    std::fs::write(&f, "update_scope = \"all\"\nfirst_run_asked = true\n").unwrap();
    assert_eq!(Config::load(&f).unwrap().downloads, None);
}
