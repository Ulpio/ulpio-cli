//! Testes do comando `restore` de ponta a ponta (mesmos fixtures do `install`).

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::sync::atomic::Ordering;

use fake::{Env, FakeSys, Kind, MemUi, Pkg, add_vcredist, env, go, mount, portable_zip, sqlite, vcredist};
use ulpio::catalog::manifest::Scope;
use ulpio::commands::restore::{RestoreArgs, fetch_list, restore};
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
        msix: None,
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
async fn inventory_is_read_once_with_dependencies() {
    let e = env().await;
    add_vcredist(&e);
    mount(&e, &vcredist()).await;
    let mut go = go();
    go.deps = true;
    mount(&e, &go).await;
    let f = list_file(&e, &format!("format = 1
{}{}", pkg_toml("GoLang.Go", false, false), pkg_toml("Git.Git", false, false)));
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![git_entry()];
    let mut a = args(Some(f));
    a.dry_run = true;
    let code = restore(&e.paths, &e.src, a, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("(dependência de GoLang.Go)"), "{t}");
    assert_eq!(sys.apps_calls.load(Ordering::SeqCst), 1);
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
async fn fetch_list_404_is_a_clear_error() {
    let e = env().await;
    Mock::given(method("GET")).and(path("/lista.toml")).respond_with(ResponseTemplate::new(404)).mount(&e.srv).await;
    let url = format!("{}/lista.toml", e.srv.uri());
    let err = fetch_list(&reqwest::Client::new(), &url).await.unwrap_err();
    assert!(format!("{err:#}").contains("HTTP 404"), "{err:#}");
}

#[tokio::test]
async fn fetch_list_returns_the_body() {
    let e = env().await;
    let body = format!("format = 1
{}", pkg_toml("SQLite.SQLite", false, false));
    Mock::given(method("GET")).and(path("/lista.toml")).respond_with(ResponseTemplate::new(200).set_body_string(body.clone())).mount(&e.srv).await;
    let url = format!("{}/lista.toml", e.srv.uri());
    assert_eq!(fetch_list(&reqwest::Client::new(), &url).await.unwrap(), body);
}

#[tokio::test]
async fn http_urls_are_refused_in_any_case() {
    let e = env().await;
    for url in [format!("{}/lista.toml", e.srv.uri()), "HTTP://exemplo.invalid/lista.toml".to_string()] {
        let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
        let code = restore(&e.paths, &e.src, args(Some(url)), &ui, &sys).await.unwrap();
        assert_eq!(code, 1);
        assert!(ui.text().contains("erro: só aceito URLs https"), "{}", ui.text());
    }
    assert!(!e.paths.packages_file().exists());
}

#[tokio::test]
async fn https_scheme_is_case_insensitive() {
    let e = env().await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(Some("HTTPS://exemplo.invalid/lista.toml".into())), &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("erro ao baixar a lista"), "{}", ui.text());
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
    assert!(ui.text().contains("já gerenciado; pins aplicados da lista"), "{}", ui.text());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").unwrap().pinned);
}

#[tokio::test]
async fn restore_installs_declared_dependencies_first() {
    let e = env().await;
    fake::add_vcredist(&e);
    mount(&e, &fake::vcredist()).await;
    let mut d = discord();
    d.deps = true;
    mount(&e, &d).await;
    let f = list_file(&e, &format!("format = 1\n{}", pkg_toml("Discord.Discord", false, false)));
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  Microsoft.VCRedist.2015+.x64 (14.40.0) [admin] (dependência de Discord.Discord)"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec![fake::VCREDIST.to_string(), "Discord.Discord".to_string()]);
    let db = PackageDb::load(&e.paths.packages_file()).unwrap();
    assert!(db.get(fake::VCREDIST).is_none());
    assert!(db.get("Discord.Discord").is_some());
}

#[tokio::test]
async fn restore_bootstraps_winget_for_fallback() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    let pwa = Pkg { id: "Discord.Discord", version: "1.0.0", kind: Kind::Pwa, body: b"pwa".to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra: "" };
    mount(&e, &pwa).await;
    let f = list_file(&e, &format!("format = 1
{}", pkg_toml("Discord.Discord", false, false)));
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  Microsoft.AppInstaller (1.29.380) [user] (winget, para o fallback de Discord.Discord)"), "{t}");
    // O MSIX roda no processo normal; o winget, no executor elevado.
    assert_eq!(*sys.local_runs.lock().unwrap(), vec![fake::APP_INSTALLER.to_string()]);
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec!["Discord.Discord".to_string()]);
}

fn utf16le_with_bom(s: &str) -> Vec<u8> {
    let mut b = vec![0xFF, 0xFE];
    b.extend(s.encode_utf16().flat_map(|u| u.to_le_bytes()));
    b
}

/// `ulpio export - > lista.toml` no Windows PowerShell 5.1 grava UTF-16 LE com BOM.
#[tokio::test]
async fn restore_reads_utf16_list() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let p = e._dir.path().join("lista-utf16.toml");
    std::fs::write(&p, utf16le_with_bom(&format!("format = 1\r\n{}", pkg_toml("SQLite.SQLite", false, false)))).unwrap();
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = restore(&e.paths, &e.src, args(Some(p.to_string_lossy().into_owned())), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").is_some());
}

#[tokio::test]
async fn ulpio_itself_is_left_out() {
    let e = env().await;
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![fake::add_ulpio(&e).await];
    let f = list_file(&e, &format!("format = 1\n{}", pkg_toml("Ulpio.Ulpio", false, false)));
    let code = restore(&e.paths, &e.src, args(Some(f)), &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("Ulpio.Ulpio").is_none(), "{}", ui.text());
}
