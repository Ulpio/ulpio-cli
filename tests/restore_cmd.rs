//! Testes do comando `restore` de ponta a ponta (mesmos fixtures do `install`).

mod common;
#[path = "common/fake.rs"]
mod fake;

use fake::{Env, FakeSys, Kind, MemUi, Pkg, env, mount, portable_zip, sqlite};
use ulpio::catalog::manifest::Scope;
use ulpio::commands::restore::{RestoreArgs, restore};
use ulpio::config::Config;
use ulpio::installed::ArpEntry;
use ulpio::state::PackageDb;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

fn discord() -> Pkg {
    Pkg { id: "Discord.Discord", version: "1.0.9", kind: Kind::Elevated, body: b"discord-installer".to_vec(), declared: None, expect_downloads: None, deps: false, extra: "" }
}

fn args(source: Option<String>) -> RestoreArgs {
    RestoreArgs { source, yes: true, dry_run: false, ignore_hash: None }
}

fn list_file(e: &Env, body: &str) -> String {
    let p = e._dir.path().join("lista.toml");
    std::fs::write(&p, body).unwrap();
    p.to_string_lossy().into_owned()
}

fn pkg_toml(id: &str, pinned: bool, auto: bool) -> String {
    format!("[[package]]\nid = \"{id}\"\nsource = \"winget\"\npinned = {pinned}\nauto_pinned = {auto}\n")
}

fn git_entry() -> ArpEntry {
    ArpEntry {
        key_name: "Git_is1".into(),
        display_name: "Git".into(),
        display_version: Some("2.45.0".into()),
        publisher: None,
        install_location: None,
        display_icon: None,
        scope: Scope::User,
        ulpio_id: Some("Git.Git".into()),
        msi: false,
        wow32: false,
        uninstall: Default::default(),
    }
}

#[tokio::test]
async fn installs_missing_and_keeps_manual_unpin() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    mount(&e, &discord()).await;
    let f = list_file(&e, &format!("format = 1\n{}{}", pkg_toml("SQLite.SQLite", false, false), pkg_toml("Discord.Discord", false, false)));
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    let db = PackageDb::load(&e.paths.packages_file()).unwrap();
    assert!(db.get("SQLite.SQLite").is_some());
    let d = db.get("Discord.Discord").unwrap();
    assert!(!d.pinned && !d.auto_pinned, "{d:?}");
}

#[tokio::test]
async fn already_installed_is_adopted_not_reinstalled() {
    let e = env().await;
    let f = list_file(&e, &format!("format = 1\n{}", pkg_toml("Git.Git", true, false)));
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![git_entry()];
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    let db = PackageDb::load(&e.paths.packages_file()).unwrap();
    assert!(db.get("Git.Git").unwrap().pinned);
    assert!(ui.text().contains("já instalado; adicionado à lista"), "{}", ui.text());
}

#[tokio::test]
async fn dry_run_does_not_adopt() {
    let e = env().await;
    let f = list_file(&e, &format!("format = 1\n{}", pkg_toml("Git.Git", true, false)));
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![git_entry()];
    let mut a = args(Some(f));
    a.dry_run = true;
    restore(&e.paths, &e.src, a, &ui, &sys).await.unwrap();
    assert!(!e.paths.packages_file().exists());
}

#[tokio::test]
async fn already_managed_is_skipped() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let f = list_file(&e, &format!("format = 1\n{}", pkg_toml("SQLite.SQLite", false, false)));
    let mut db = PackageDb::default();
    db.upsert(ulpio::state::ManagedPackage { id: "SQLite.SQLite".into(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    db.save(&e.paths.packages_file()).unwrap();
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![ArpEntry { ulpio_id: Some("SQLite.SQLite".into()), ..git_entry() }];
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("já gerenciado"), "{}", ui.text());
}

#[tokio::test]
async fn unknown_id_fails_alone() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let f = list_file(&e, &format!("format = 1\n{}{}", pkg_toml("Nao.Existe", false, false), pkg_toml("SQLite.SQLite", false, false)));
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").is_some());
    assert!(ui.text().contains("Nao.Existe: não existe mais no catálogo"), "{}", ui.text());
}

#[tokio::test]
async fn invalid_file_changes_nothing() {
    let e = env().await;
    let f = list_file(&e, "format = 9\n");
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("formato de lista 9"), "{}", ui.text());
    assert!(!e.paths.packages_file().exists());
}

#[tokio::test]
async fn url_404_is_a_clear_error() {
    let e = env().await;
    Mock::given(method("GET")).and(path("/lista.toml")).respond_with(ResponseTemplate::new(404)).mount(&e.srv).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let url = format!("{}/lista.toml", e.srv.uri());
    let code = restore(&e.paths, &e.src, args(Some(url)), &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("HTTP 404"), "{}", ui.text());
    assert!(!e.paths.packages_file().exists());
}

#[tokio::test]
async fn url_is_fetched_and_restored() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let body = format!("format = 1\n{}", pkg_toml("SQLite.SQLite", false, false));
    Mock::given(method("GET")).and(path("/lista.toml")).respond_with(ResponseTemplate::new(200).set_body_string(body)).mount(&e.srv).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let url = format!("{}/lista.toml", e.srv.uri());
    let code = restore(&e.paths, &e.src, args(Some(url)), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").is_some());
}

#[tokio::test]
async fn no_source_and_no_sync_path_explains() {
    let e = env().await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(None), &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("configure ulpio config sync-path"), "{}", ui.text());
}

#[tokio::test]
async fn defaults_to_sync_path() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let f = list_file(&e, &format!("format = 1\n{}", pkg_toml("SQLite.SQLite", false, false)));
    Config { sync_path: Some(f.into()), first_run_asked: true, ..Default::default() }.save(&e.paths.config_file()).unwrap();
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(None), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").is_some());
}

fn managed(e: &Env, pinned: bool) {
    let mut db = PackageDb::default();
    db.upsert(ulpio::state::ManagedPackage { id: "SQLite.SQLite".into(), source: "winget".into(), alias: None, pinned, auto_pinned: false });
    db.save(&e.paths.packages_file()).unwrap();
}

#[tokio::test]
async fn managed_but_missing_is_reinstalled() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(1);
    mount(&e, &p).await;
    managed(&e, false);
    let f = list_file(&e, &format!("format = 1
{}", pkg_toml("SQLite.SQLite", true, false)));
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(e.paths.bin_dir().join("sqlite3.exe").exists());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").unwrap().pinned);
}

#[tokio::test]
async fn managed_and_installed_gets_file_pins() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    managed(&e, false);
    let f = list_file(&e, &format!("format = 1
{}", pkg_toml("SQLite.SQLite", true, false)));
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![ArpEntry { ulpio_id: Some("SQLite.SQLite".into()), ..git_entry() }];
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("já gerenciado"), "{}", ui.text());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").unwrap().pinned);
}
