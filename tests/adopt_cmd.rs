//! Testes de `adopt` e `forget`, e de como os outros comandos tratam os portáteis do winget.

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::path::PathBuf;

use fake::{Env, FakeSys, MemUi, Pkg, add_ulpio, env, go, mount, portable_zip, sqlite};
use ulpio::catalog::manifest::Scope;
use ulpio::commands::adopt::{AdoptArgs, adopt, forget, is_component};
use ulpio::commands::install::{InstallArgs, install};
use ulpio::commands::list::{NOTHING_MANAGED, outdated};
use ulpio::commands::restore::{RestoreArgs, restore};
use ulpio::commands::update::{UpdateArgs, update};
use ulpio::config::Config;
use ulpio::installed::ArpEntry;
use ulpio::resolve::NeverChooser;
use ulpio::state::{ManagedPackage, PackageDb};

/// Entrada ligada ao pacote pelo ProductCode que `setup` põe no índice.
fn entry(key: &str, ver: &str, scope: Scope) -> ArpEntry {
    ArpEntry {
        key_name: key.into(),
        display_name: key.into(),
        display_version: Some(ver.into()),
        publisher: None,
        install_location: None,
        display_icon: None,
        scope,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: None,
        uninstall: Default::default(),
    }
}

const SQLITE_WINGET: &str = "SQLite.SQLite_Microsoft.Winget.Source_8wekyb3d8bbwe";

async fn setup() -> Env {
    let e = env().await;
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    for (code, id) in [("sqlite-code", "SQLite.SQLite"), ("go-code", "GoLang.Go"), (&SQLITE_WINGET.to_lowercase(), "SQLite.SQLite")] {
        conn.execute("INSERT INTO productcodes2 SELECT ?1, rowid FROM packages WHERE id = ?2", [code, id]).unwrap();
    }
    e
}

fn no_download(mut p: Pkg) -> Pkg {
    p.expect_downloads = Some(0);
    p
}

fn sys_with(installed: Vec<ArpEntry>) -> FakeSys {
    let mut s = FakeSys::new(false);
    s.installed = installed;
    s
}

fn args(pkgs: &[&str]) -> AdoptArgs {
    AdoptArgs { pkgs: pkgs.iter().map(|s| s.to_string()).collect(), yes: true, dry_run: false }
}

fn db(e: &Env) -> PackageDb {
    PackageDb::load(&e.paths.packages_file()).unwrap()
}

fn ids(e: &Env) -> Vec<String> {
    db(e).packages.into_iter().map(|p| p.id).collect()
}

fn manage(e: &Env, id: &str) {
    let mut d = db(e);
    d.upsert(ManagedPackage { id: id.into(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    d.save(&e.paths.packages_file()).unwrap();
}

#[tokio::test]
async fn adopts_everything_the_catalog_knows_and_installs_nothing() {
    let e = setup().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    let mut go = no_download(go());
    go.extra = "RequireExplicitUpgrade: true\n";
    mount(&e, &go).await;
    let sys = sys_with(vec![
        entry("sqlite-code", "3.40.0", Scope::User),
        entry("go-code", "1.21.0", Scope::Machine),
        entry("desconhecido", "1.0", Scope::User),
        add_ulpio(&e).await,
    ]);
    Config { hold: vec!["sqlite.sqlite".into()], ..Default::default() }.save(&e.paths.config_file()).unwrap();

    let mut dry = args(&[]);
    dry.dry_run = true;
    let ui = MemUi::yes();
    assert_eq!(adopt(&e.paths, &e.src, dry, &NeverChooser, &ui, &sys).await.unwrap(), 0);
    assert!(ui.text().contains(":: 2 programas a gerenciar; nada foi gravado"), "{}", ui.text());
    assert!(ids(&e).is_empty());

    let ui = MemUi::yes();
    let code = adopt(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    let d = db(&e);
    assert_eq!(d.packages.len(), 2, "{t}");
    // Fixado à mão antes: continua fixado, agora na lista.
    let s = d.get("SQLite.SQLite").unwrap();
    assert!(s.pinned && !s.auto_pinned, "{s:?}");
    assert!(Config::load(&e.paths.config_file()).unwrap().hold.is_empty());
    let g = d.get("GoLang.Go").unwrap();
    assert!(g.pinned && g.auto_pinned, "{g:?}");
    assert!(sys.local_runs.lock().unwrap().is_empty() && sys.exec.calls.lock().unwrap().is_empty());

    let ui = MemUi::yes();
    assert_eq!(adopt(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap(), 0);
    assert!(ui.text().contains("Nenhum programa novo para gerenciar"), "{}", ui.text());
}

#[tokio::test]
async fn refusing_changes_nothing() {
    let e = setup().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    let (ui, sys) = (MemUi::default(), sys_with(vec![entry("sqlite-code", "3.40.0", Scope::User)]));
    let mut a = args(&[]);
    a.yes = false;
    assert_eq!(adopt(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap(), 1);
    assert!(ui.text().contains("Cancelado."), "{}", ui.text());
    assert!(ids(&e).is_empty());
}

#[tokio::test]
async fn named_adopts_only_those_and_reports_the_missing() {
    let e = setup().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    mount(&e, &no_download(go())).await;
    let sys = sys_with(vec![entry("sqlite-code", "3.40.0", Scope::User)]);
    let ui = MemUi::yes();
    let code = adopt(&e.paths, &e.src, args(&["SQLite.SQLite", "GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! GoLang.Go: não foi reconhecido"), "{t}");
    assert_eq!(ids(&e), ["SQLite.SQLite"]);
}

#[tokio::test]
async fn forget_keeps_the_app_installed() {
    let e = setup().await;
    let target = e._dir.path().join("sync").join("lista.toml");
    Config { sync_path: Some(target.clone()), ..Default::default() }.save(&e.paths.config_file()).unwrap();
    manage(&e, "SQLite.SQLite");
    manage(&e, "GoLang.Go");
    ulpio::sync::write_sync(&e.paths, &MemUi::yes());
    assert!(std::fs::read_to_string(&target).unwrap().contains("SQLite"));
    let ui = MemUi::yes();
    assert_eq!(forget(&e.paths, &["sqlite.sqlite".into(), "nao.existe".into()], &ui).unwrap(), 1);
    assert!(ui.text().contains("SQLite.SQLite: fora da lista; continua instalado"), "{}", ui.text());
    assert!(ui.text().contains("! nao.existe: não é gerenciado"), "{}", ui.text());
    assert_eq!(ids(&e), ["GoLang.Go"]);
    let list = std::fs::read_to_string(&target).unwrap();
    assert!(!list.contains("SQLite") && list.contains("GoLang.Go"), "{list}");
}

/// Adotado, o `update` instalaria uma segunda cópia ao lado da do winget.
#[tokio::test]
async fn portable_installed_by_winget_is_left_to_winget() {
    let e = setup().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    let sys = sys_with(vec![entry(SQLITE_WINGET, "3.40.0", Scope::User)]);

    let ui = MemUi::yes();
    let a = InstallArgs { pkgs: vec!["SQLite.SQLite".into()], yes: true, ignore_hash: None, dry_run: false, force: false };
    assert_eq!(install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap(), 0, "{}", ui.text());
    assert!(ui.text().contains("winget upgrade --id SQLite.SQLite"), "{}", ui.text());

    let list = e._dir.path().join("lista.toml");
    std::fs::write(&list, "format = 1\n[[package]]\nid = \"SQLite.SQLite\"\nsource = \"winget\"\n").unwrap();
    let ui = MemUi::yes();
    let r = RestoreArgs { source: Some(list.to_string_lossy().into_owned()), yes: true, dry_run: false, ignore_hash: None };
    assert_eq!(restore(&e.paths, &e.src, r, &ui, &sys).await.unwrap(), 0, "{}", ui.text());
    assert!(ui.text().contains("instalado pelo winget"), "{}", ui.text());

    let ui = MemUi::yes();
    assert_eq!(adopt(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap(), 0, "{}", ui.text());
    assert!(ids(&e).is_empty());

    // Adotado por uma versão anterior do Ulpio.
    manage(&e, "SQLite.SQLite");
    let upd = |pkgs: &[&str]| UpdateArgs { pkgs: pkgs.iter().map(|s| s.to_string()).collect(), yes: true, dry_run: false, ignore_hash: None };
    let ui = MemUi::yes();
    assert_eq!(update(&e.paths, &e.src, upd(&[]), &NeverChooser, &ui, &sys).await.unwrap(), 0, "{}", ui.text());
    assert!(ui.text().contains(":: Nada para atualizar") && ui.text().contains("winget upgrade --id"), "{}", ui.text());
    let ui = MemUi::yes();
    assert_eq!(update(&e.paths, &e.src, upd(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap(), 1, "{}", ui.text());
}

/// Com as duas cópias, o Ulpio atualiza a dele, mesmo que a do winget seja mais nova.
#[tokio::test]
async fn own_copy_wins_over_the_one_from_winget() {
    for swap in [false, true] {
        let e = setup().await;
        mount(&e, &sqlite(portable_zip())).await;
        manage(&e, "SQLite.SQLite");
        let mine = ArpEntry { ulpio_id: Some("SQLite.SQLite".into()), ..entry("Ulpio_SQLite.SQLite", "3.40.0", Scope::User) };
        let mut installed = vec![mine, entry(SQLITE_WINGET, "3.45.0", Scope::User)];
        if swap {
            installed.reverse();
        }
        let (ui, sys) = (MemUi::yes(), sys_with(installed));
        let a = UpdateArgs { pkgs: vec![], yes: true, dry_run: false, ignore_hash: None };
        assert_eq!(update(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap(), 0, "{}", ui.text());
        assert!(ui.text().contains("+ SQLite.SQLite 3.45.0"), "{}", ui.text());
    }
}

/// Uma pasta de app apagada por fora não volta para a lista.
#[tokio::test]
async fn portable_without_files_is_not_adopted() {
    let e = setup().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    let gone = ArpEntry {
        ulpio_id: Some("SQLite.SQLite".into()),
        install_location: Some(PathBuf::from(r"C:\nao\existe")),
        ..entry("Ulpio_SQLite.SQLite", "3.40.0", Scope::User)
    };
    let (ui, sys) = (MemUi::yes(), sys_with(vec![gone]));
    adopt(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ids(&e).is_empty(), "{}", ui.text());
}

#[tokio::test]
async fn empty_list_is_not_reported_as_up_to_date() {
    let e = setup().await;
    let sys = sys_with(vec![entry("sqlite-code", "3.40.0", Scope::User)]);
    let ui = MemUi::yes();
    outdated(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    assert_eq!(ui.text(), &*NOTHING_MANAGED);
    let ui = MemUi::yes();
    outdated(&e.paths, &e.src, true, &ui, &sys).await.unwrap();
    assert_eq!(ui.text(), "[]");
}

#[tokio::test]
async fn components_only_enter_by_name() {
    for id in ["Microsoft.VCRedist.2015+.x64", "Microsoft.Edge", "microsoft.dotnet.desktopruntime.6", "Microsoft.VCLibs.14"] {
        assert!(is_component(id), "{id}");
    }
    for id in ["Microsoft.Edge.Beta", "Microsoft.DotNet.SDK.10", "Microsoft.WindowsTerminal", "Microsoft.VisualStudioCode"] {
        assert!(!is_component(id), "{id}");
    }
    let e = setup().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    mount(&e, &no_download(go())).await;
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    conn.execute("UPDATE packages SET id = 'Microsoft.VCRedist.2015+.x64' WHERE id = 'GoLang.Go'", []).unwrap();
    drop(conn);
    let sys = sys_with(vec![entry("sqlite-code", "3.40.0", Scope::User), entry("go-code", "14.52", Scope::Machine)]);
    let ui = MemUi::default();
    assert_eq!(adopt(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap(), 0, "{}", ui.text());
    assert_eq!(ids(&e), ["SQLite.SQLite"], "{}", ui.text());
    assert!(ui.text().contains("1 componente do Windows e de outros programas ficou de fora"), "{}", ui.text());
    let ui = MemUi::default();
    adopt(&e.paths, &e.src, args(&["Microsoft.VCRedist.2015+.x64"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(ids(&e).len(), 2, "{}", ui.text());
}
