mod common;

use std::sync::Mutex;
use ulpio::state::{ManagedPackage, PackageDb};

use ulpio::commands::pin::pin;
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

fn mp(id: &str, alias: Option<&str>, pinned: bool, auto: bool) -> ManagedPackage {
    ManagedPackage {
        id: id.into(),
        source: "winget".into(),
        alias: alias.map(String::from),
        pinned,
        auto_pinned: auto,
    }
}

fn setup(pkgs: Vec<ManagedPackage>) -> (tempfile::TempDir, Paths) {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    PackageDb { packages: pkgs }.save(&paths.packages_file()).unwrap();
    (d, paths)
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

#[test]
fn pin_by_alias() {
    let (_d, paths) = setup(vec![mp("SQLite.SQLite", Some("sqlite"), false, false)]);
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["sqlite"]), true, &ui).unwrap(), 0);
    let db = PackageDb::load(&paths.packages_file()).unwrap();
    assert!(db.get("SQLite.SQLite").unwrap().pinned);
    assert_eq!(ui.lines.lock().unwrap()[0], "  * SQLite.SQLite: fixado");
}

#[test]
fn unpin_clears_auto_pin() {
    let (_d, paths) = setup(vec![mp("Discord.Discord", None, true, true)]);
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["discord.discord"]), false, &ui).unwrap(), 0);
    let p = PackageDb::load(&paths.packages_file()).unwrap().get("Discord.Discord").unwrap().clone();
    assert!(!p.pinned && !p.auto_pinned);
    assert_eq!(ui.lines.lock().unwrap()[0], "  * Discord.Discord: liberado para atualizar");
}

#[test]
fn unknown_name_fails_but_others_apply() {
    let (_d, paths) = setup(vec![mp("SQLite.SQLite", Some("sqlite"), false, false)]);
    common::build_index_db(&paths.catalog_dir());
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["naoexiste", "sqlite"]), true, &ui).unwrap(), 1);
    assert!(PackageDb::load(&paths.packages_file()).unwrap().get("SQLite.SQLite").unwrap().pinned);
    assert_eq!(ui.lines.lock().unwrap()[0], "  ! naoexiste: não é gerenciado pelo Ulpio nem um ID do catálogo");
}

#[test]
fn already_pinned_message() {
    let (_d, paths) = setup(vec![mp("A.B", None, true, false)]);
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["A.B"]), true, &ui).unwrap(), 0);
    assert_eq!(ui.lines.lock().unwrap()[0], "  * A.B: já estava fixado");
}

#[test]
fn pin_rewrites_sync_file() {
    let (d, paths) = setup(vec![mp("jqlang.jq", Some("jq"), false, false)]);
    let target = d.path().join("lista.toml");
    ulpio::config::Config { sync_path: Some(target.clone()), ..Default::default() }
        .save(&paths.config_file())
        .unwrap();
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["jq"]), true, &ui).unwrap(), 0);
    let text = std::fs::read_to_string(&target).unwrap();
    assert!(text.contains("pinned = true"), "{text}");
}


/// Escopo "all": um pacote instalado que o Ulpio não gerencia pode ser fixado pelo ID do
/// catálogo. Vai para `hold` no config.toml, não para a lista (não entra em export/restore).
#[test]
fn pin_unmanaged_catalog_id_goes_to_hold() {
    let (_d, paths) = setup(vec![]);
    common::build_index_db(&paths.catalog_dir());
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["golang.go"]), true, &ui).unwrap(), 0);
    let cfg = ulpio::config::Config::load(&paths.config_file()).unwrap();
    assert_eq!(cfg.hold, ["GoLang.Go"]);
    assert!(PackageDb::load(&paths.packages_file()).unwrap().packages.is_empty());
    let lines = ui.lines.lock().unwrap().join("\n");
    assert!(lines.contains("GoLang.Go: fixado (não gerenciado"), "{lines}");

    // De novo: já estava. Unpin: sai do hold.
    pin(&paths, &names(&["GoLang.Go"]), true, &ui).unwrap();
    assert_eq!(ulpio::config::Config::load(&paths.config_file()).unwrap().hold.len(), 1);
    assert_eq!(pin(&paths, &names(&["GoLang.Go"]), false, &ui).unwrap(), 0);
    assert!(ulpio::config::Config::load(&paths.config_file()).unwrap().hold.is_empty());

    // Nem gerenciado nem no catálogo: erro.
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["Nao.Existe"]), true, &ui).unwrap(), 1);
    assert!(ui.lines.lock().unwrap()[0].contains("nem um ID do catálogo"));
}

/// Sem catálogo não dá para dizer que o ID não existe: explica como baixar.
#[test]
fn pin_without_catalog_explains() {
    let (_d, paths) = setup(vec![]);
    let ui = MemUi::default();
    assert_eq!(pin(&paths, &names(&["GoLang.Go"]), true, &ui).unwrap(), 1);
    let line = ui.lines.lock().unwrap()[0].clone();
    assert!(line.contains("ulpio repair catalog"), "{line}");
}
