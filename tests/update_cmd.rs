//! Testes do comando `update` de ponta a ponta: registro (Apps & Features) fixo no `FakeSys`,
//! versões do catálogo no índice de teste e manifests/instaladores em wiremock.

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::atomic::Ordering;

use fake::{Env, FakeSys, Kind, MemUi, Pkg, env, go, mount, portable_zip, sqlite};
use ulpio::catalog::manifest::Scope;
use ulpio::commands::update::{UpdateArgs, update};
use ulpio::config::{Config, UpdateScope};
use ulpio::installed::ArpEntry;
use ulpio::select::{JobAction, WingetMode};
use ulpio::resolve::NeverChooser;
use ulpio::state::{ManagedPackage, PackageDb};

const GO_KEY: &str = "{9FEBB373-7C3F-4693-A296-BEBB83EDF4A4}";

fn entry(key: &str, name: &str, ver: Option<&str>, publisher: Option<&str>, scope: Scope) -> ArpEntry {
    ArpEntry {
        key_name: key.into(),
        display_name: name.into(),
        display_version: ver.map(Into::into),
        publisher: publisher.map(Into::into),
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

/// SQLite portátil registrado pelo Ulpio (marcador `UlpioPackageId`).
fn sqlite_entry(ver: Option<&str>) -> ArpEntry {
    ArpEntry { ulpio_id: Some("SQLite.SQLite".into()), ..entry("Ulpio.SQLite.SQLite", "SQLite", ver, None, Scope::User) }
}

fn go_entry(ver: &str, scope: Scope) -> ArpEntry {
    entry(GO_KEY, "Go Programming Language", Some(ver), Some("https://go.dev"), scope)
}

fn manage(e: &Env, ids: &[(&str, bool)]) {
    let mut db = PackageDb::default();
    for (id, pinned) in ids {
        db.upsert(ManagedPackage { id: id.to_string(), source: "winget".into(), alias: None, pinned: *pinned, auto_pinned: false });
    }
    db.save(&e.paths.packages_file()).unwrap();
}

fn set_scope(e: &Env, scope: UpdateScope) {
    Config { update_scope: scope, first_run_asked: true, ..Default::default() }.save(&e.paths.config_file()).unwrap();
}

fn args(pkgs: &[&str]) -> UpdateArgs {
    UpdateArgs { pkgs: pkgs.iter().map(|s| s.to_string()).collect(), yes: true, dry_run: false, ignore_hash: None }
}

fn sys_with(installed: Vec<ArpEntry>) -> FakeSys {
    let mut s = FakeSys::new(false);
    s.installed = installed;
    s
}

fn no_download(mut p: Pkg) -> Pkg {
    p.expect_downloads = Some(0);
    p
}

#[tokio::test]
async fn outdated_managed_package_is_updated() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![sqlite_entry(Some("3.40.0"))]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  SQLite.SQLite  3.40.0 → 3.45.0 [user]"), "{t}");
    assert!(t.contains("+ SQLite.SQLite 3.45.0"), "{t}");
    assert!(t.contains("Pronto: 1 atualizado, 0 falhas"), "{t}");
    assert!(e.paths.bin_dir().join("sqlite3.exe").exists());
    let h = ulpio::history::load(&e.paths).unwrap();
    assert_eq!(h.len(), 1);
    assert_eq!((h[0].action, h[0].id.as_str()), (ulpio::history::Action::Update, "SQLite.SQLite"));
    assert_eq!((h[0].from.as_deref(), h[0].to.as_deref()), (Some("3.40.0"), Some("3.45.0")));
}

#[tokio::test]
async fn up_to_date_says_nothing_to_update_without_prompt() {
    let e = env().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let ui = MemUi::default();
    let sys = sys_with(vec![sqlite_entry(Some("3.45.0"))]);
    let mut a = args(&[]);
    a.yes = false;
    set_scope(&e, UpdateScope::Ulpio);
    let code = update(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains(":: Nada para atualizar"), "{}", ui.text());
    assert_eq!(ui.prompts.load(Ordering::SeqCst), 0);
    // Limpeza do NoRemove do P2: uma vez por execução, em silêncio.
    assert_eq!(sys.clear_calls.load(Ordering::SeqCst), 1);
    assert!(!ui.text().contains("NoRemove"), "{}", ui.text());
}

#[tokio::test]
async fn dry_run_does_not_clear_legacy_no_remove() {
    let e = env().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let ui = MemUi::yes();
    let sys = sys_with(vec![sqlite_entry(Some("3.40.0"))]);
    let mut a = args(&[]);
    a.dry_run = true;
    set_scope(&e, UpdateScope::Ulpio);
    let code = update(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("SQLite.SQLite  3.40.0 → 3.45.0"), "{}", ui.text());
    assert_eq!(sys.clear_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn pinned_is_skipped_even_when_named() {
    let e = env().await;
    let discord = Pkg { id: "Discord.Discord", version: "1.0.9", kind: Kind::Elevated, body: b"d".to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra: "" };
    mount(&e, &discord).await;
    manage(&e, &[("Discord.Discord", true)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![entry("Discord", "Discord", Some("1.0.1"), Some("Discord Inc."), Scope::User)]));
    let code = update(&e.paths, &e.src, args(&["discord"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= Discord.Discord: fixado (ulpio unpin Discord.Discord para liberar)"), "{t}");
}

#[tokio::test]
async fn running_app_is_skipped() {
    let e = env().await;
    mount(&e, &no_download(go())).await;
    manage(&e, &[("GoLang.Go", false)]);
    let mut g = go_entry("1.21.0", Scope::Machine);
    g.install_location = Some(PathBuf::from(r"C:\Apps\Go"));
    let mut sys = sys_with(vec![g]);
    sys.running = vec![PathBuf::from(r"C:\Apps\Go\bin\go.exe")];
    let ui = MemUi::yes();
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= GoLang.Go: em uso"), "{t}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn manifest_arp_version_counts_as_current() {
    let e = env().await;
    let mut p = no_download(go());
    p.version = "2025.1";
    p.extra = "AppsAndFeaturesEntries:\n- DisplayVersion: \"25.1.0\"\n";
    mount(&e, &p).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("25.1.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains(":: Nada para atualizar"), "{}", ui.text());
}

fn set_index_arp(e: &Env, id: &str, min: &str, max: &str) {
    rusqlite::Connection::open(e.paths.index_db())
        .unwrap()
        .execute("UPDATE packages SET arp_min_version=?1, arp_max_version=?2 WHERE id=?3", rusqlite::params![min, max, id])
        .unwrap();
}

/// Python: pacote 3.12.10 registra 3.12.10150.0. Um 3.12.7150.0 instalado é "maior" que
/// 3.12.10 na comparação crua, mas é mais antigo que a versão de Apps e Recursos do catálogo.
#[tokio::test]
async fn older_arp_version_is_updated_even_if_raw_number_is_higher() {
    let e = env().await;
    let mut p = go();
    p.version = "3.45.10";
    p.extra = "AppsAndFeaturesEntries:\n- DisplayVersion: \"3.45.10150.0\"\n";
    mount(&e, &p).await;
    set_index_arp(&e, "GoLang.Go", "3.45.10150.0", "3.45.10150.0");
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("3.45.7150.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("GoLang.Go  3.45.7150.0 → 3.45.10"), "{t}");
    assert!(t.contains("Pronto: 1 atualizado"), "{t}");
}

/// JetBrains: pacote 2025.1 registra 251.100.0. Um app que se atualizou sozinho para 251.200.0
/// parece "menor" que 2025.1, mas é mais novo: não pode ser rebaixado.
#[tokio::test]
async fn newer_arp_version_is_not_downgraded() {
    let e = env().await;
    let mut p = no_download(go());
    p.version = "2025.1";
    p.extra = "AppsAndFeaturesEntries:\n- DisplayVersion: \"251.100.0\"\n";
    mount(&e, &p).await;
    set_index_arp(&e, "GoLang.Go", "251.100.0", "251.100.0");
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("251.200.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains(":: Nada para atualizar"), "{}", ui.text());
}

/// Mesmo sem as colunas ARP no índice, a versão de Apps e Recursos do manifest evita o rebaixamento.
#[tokio::test]
async fn manifest_arp_version_newer_than_catalog_is_not_downgraded() {
    let e = env().await;
    let mut p = no_download(go());
    p.version = "2025.1";
    p.extra = "AppsAndFeaturesEntries:\n- DisplayVersion: \"251.100.0\"\n";
    mount(&e, &p).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("251.200.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains(":: Nada para atualizar"), "{}", ui.text());
}

/// Um portátil registra a versão do pacote: a versão que o manifest declara para Apps e Recursos
/// (a do MSI do mesmo app) não o deixa "em dia" nem o reinstala a cada `update`.
#[tokio::test]
async fn portable_is_compared_only_with_the_package_version() {
    for (installed, updates) in [("2025.1", false), ("2024.3", true)] {
        let e = env().await;
        let mut p = sqlite(portable_zip());
        p.version = "2025.1";
        p.extra = "AppsAndFeaturesEntries:\n- DisplayVersion: \"251.100.0\"\n";
        mount(&e, &p).await;
        set_index_arp(&e, "SQLite.SQLite", "251.100.0", "251.100.0");
        manage(&e, &[("SQLite.SQLite", false)]);
        let (ui, sys) = (MemUi::yes(), sys_with(vec![sqlite_entry(Some(installed))]));
        let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
        let t = ui.text();
        assert_eq!(code, 0, "{t}");
        assert_eq!(t.contains("Pronto: 1 atualizado"), updates, "{t}");
        assert_eq!(t.contains(":: Nada para atualizar"), !updates, "{t}");
    }
}

#[tokio::test]
async fn non_comparable_version_is_skipped() {
    let e = env().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![sqlite_entry(None)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= SQLite.SQLite: versão desconhecida"), "{t}");
}

#[tokio::test]
async fn unmanaged_ignored_by_default_scope() {
    let e = env().await;
    mount(&e, &no_download(go())).await;
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains(":: Nada para atualizar") && !t.contains("GoLang.Go"), "{t}");
}

#[tokio::test]
async fn all_scope_updates_unmanaged_but_not_self_updating() {
    let e = env().await;
    mount(&e, &go()).await;
    set_scope(&e, UpdateScope::All);
    let claude = entry("{claude}", "Claude", Some("1.0.0"), Some("Anthropic"), Scope::User);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine), claude]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  GoLang.Go  1.21.0 → 1.22.0 [admin]"), "{t}");
    assert!(!t.contains("Anthropic.Claude  "), "{t}");
    assert!(t.contains("= Anthropic.Claude: se atualiza sozinho"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec!["GoLang.Go".to_string()]);
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap_or_default();
    assert!(!toml.contains("GoLang.Go"), "{toml}");
}

#[tokio::test]
async fn all_scope_skips_unmanaged_require_explicit_upgrade() {
    let e = env().await;
    let mut p = no_download(go());
    p.extra = "RequireExplicitUpgrade: true\n";
    mount(&e, &p).await;
    set_scope(&e, UpdateScope::All);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= GoLang.Go: se atualiza sozinho"), "{t}");
}

#[tokio::test]
async fn machine_install_uses_machine_scope() {
    let e = env().await;
    mount(&e, &go()).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("[admin]") && t.contains("1 exige admin (1 UAC)"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 1);
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec!["GoLang.Go".to_string()]);
}

#[tokio::test]
async fn never_installs_in_the_opposite_scope() {
    let e = env().await;
    mount(&e, &no_download(go())).await; // manifest só tem instalador machine
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::User)]));
    let code = update(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! GoLang.Go: nenhum instalador para o escopo user"), "{t}");
}

#[tokio::test]
async fn mass_update_skips_package_without_installer_for_scope() {
    let e = env().await;
    mount(&e, &no_download(go())).await; // manifest só tem instalador machine
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::User)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= GoLang.Go: sem instalador para o escopo user"), "{t}");
    assert!(!t.contains("! GoLang.Go"), "{t}");
}

#[tokio::test]
async fn named_but_not_installed_fails() {
    let e = env().await;
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    let code = update(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! SQLite.SQLite: não está instalado (use ulpio install)"), "{t}");
}

#[tokio::test]
async fn managed_but_missing_is_skipped() {
    let e = env().await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= SQLite.SQLite: não encontrado no sistema"), "{t}");
}

#[tokio::test]
async fn hash_mismatch_hint_uses_update() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.declared = Some([9; 32]);
    mount(&e, &p).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![sqlite_entry(Some("3.40.0"))]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("ulpio update SQLite.SQLite --ignore-hash"), "{t}");
}

#[tokio::test]
async fn first_run_question_not_asked_with_yes() {
    let e = env().await;
    let ui = MemUi { interactive: true, answer: true, ..Default::default() };
    let sys = sys_with(vec![]);
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert_eq!(ui.prompts.load(Ordering::SeqCst), 0);
    assert!(!Config::load(&e.paths.config_file()).unwrap().first_run_asked);
}

#[tokio::test]
async fn first_run_question_saves_answer() {
    let e = env().await;
    let ui = MemUi { interactive: true, answer: true, ..Default::default() };
    let sys = sys_with(vec![]);
    let mut a = args(&[]);
    a.yes = false;
    update(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains("Incluir todos os programas do PC nas atualizações em massa? [s/N]"), "{}", ui.text());
    let cfg = Config::load(&e.paths.config_file()).unwrap();
    assert!(cfg.first_run_asked);
    assert_eq!(cfg.update_scope, UpdateScope::All);
}

#[tokio::test]
async fn first_run_question_not_asked_without_terminal() {
    let e = env().await;
    let ui = MemUi { interactive: false, answer: true, ..Default::default() };
    let sys = sys_with(vec![]);
    let mut a = args(&[]);
    a.yes = false;
    update(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(ui.prompts.load(Ordering::SeqCst), 0);
    assert!(!Config::load(&e.paths.config_file()).unwrap().first_run_asked);
}

#[tokio::test]
async fn named_unmanaged_self_updating_is_updated() {
    let e = env().await;
    let claude = Pkg { id: "Anthropic.Claude", version: "1.5.0", kind: Kind::Elevated, body: b"claude".to_vec(), declared: None, expect_downloads: None, deps: false, extra: "" };
    mount(&e, &claude).await;
    let entry = entry("{claude}", "Claude", Some("1.0.0"), Some("Anthropic"), Scope::Machine);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![entry]));
    let code = update(&e.paths, &e.src, args(&["Anthropic.Claude"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  Anthropic.Claude  1.0.0 → 1.5.0 [admin]") && !t.contains("se atualiza sozinho"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec!["Anthropic.Claude".to_string()]);
}

#[tokio::test]
async fn named_unmanaged_require_explicit_upgrade_is_updated() {
    let e = env().await;
    let mut p = go();
    p.extra = "RequireExplicitUpgrade: true\n";
    mount(&e, &p).await;
    set_scope(&e, UpdateScope::All);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  GoLang.Go  1.21.0 → 1.22.0 [admin]") && !t.contains("se atualiza sozinho"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec!["GoLang.Go".to_string()]);
}

/// Portátil instalado pelo P1 (sem entrada em Apps & Features): só existe `apps\<id>`.
#[tokio::test]
async fn legacy_portable_without_arp_entry_is_reinstalled() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let app = e.paths.apps_dir().join("SQLite.SQLite");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(e.paths.bin_dir()).unwrap();
    std::fs::write(app.join("sqlite3.exe"), "v0").unwrap();
    std::fs::hard_link(app.join("sqlite3.exe"), e.paths.bin_dir().join("sqlite3.exe")).unwrap();
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  SQLite.SQLite  versão desconhecida → 3.45.0 [user]"), "{t}");
    assert!(t.contains("+ SQLite.SQLite 3.45.0"), "{t}");
    assert!(!t.contains("não encontrado"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    let arp = sys.arp_calls.lock().unwrap();
    assert_eq!(arp.len(), 1);
    assert_eq!(arp[0].id, "SQLite.SQLite");
    assert!(e.paths.bin_dir().join("sqlite3.exe").exists());
}

#[tokio::test]
async fn legacy_portable_respects_pin() {
    let e = env().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    manage(&e, &[("SQLite.SQLite", true)]);
    let app = e.paths.apps_dir().join("SQLite.SQLite");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(e.paths.bin_dir()).unwrap();
    std::fs::write(app.join("sqlite3.exe"), "v0").unwrap();
    std::fs::hard_link(app.join("sqlite3.exe"), e.paths.bin_dir().join("sqlite3.exe")).unwrap();
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("= SQLite.SQLite: fixado"), "{}", ui.text());
}

/// Instalação em HKCU + instalador sem `Scope`: atualiza por usuário, sem UAC.
#[tokio::test]
async fn user_install_with_unscoped_inno_is_not_elevated() {
    let e = env().await;
    let p = Pkg { id: "GoLang.Go", version: "1.22.0", kind: Kind::Inno, body: b"go-inno".to_vec(), declared: None, expect_downloads: None, deps: false, extra: "" };
    mount(&e, &p).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::User)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  GoLang.Go  1.21.0 → 1.22.0 [user]"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert!(sys.exec.calls.lock().unwrap().is_empty());
    let a = sys.local_args.lock().unwrap();
    assert_eq!(a.len(), 1);
    assert!(a[0].contains("/CURRENTUSER"), "{a:?}");
}

/// O alias no PATH é um hard link em `bin\`: o processo roda de lá, não de `apps\<id>`.
#[tokio::test]
async fn portable_running_through_alias_is_skipped() {
    let e = env().await;
    mount(&e, &no_download(sqlite(portable_zip()))).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let mut sys = sys_with(vec![sqlite_entry(Some("3.40.0"))]);
    let exe = e.paths.bin_dir().join("SQLITE3.EXE");
    sys.running = vec![PathBuf::from(exe.to_string_lossy().to_uppercase())];
    let ui = MemUi::yes();
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= SQLite.SQLite: em uso por SQLITE3.EXE; feche e repita o comando"), "{t}");
}

/// Instalação MSI (`WindowsInstaller`=1) + manifest com nullsoft e MSI: o update usa o MSI
/// (senão o nullsoft criaria uma segunda entrada em Apps & Features, como no 7-Zip).
#[tokio::test]
async fn msi_install_is_updated_with_msi_installer() {
    let e = env().await;
    let p = Pkg { kind: Kind::ExeAndMsi, ..go() };
    mount(&e, &p).await;
    manage(&e, &[("GoLang.Go", false)]);
    let g = ArpEntry { msi: true, ..go_entry("1.21.0", Scope::Machine) };
    let (ui, sys) = (MemUi::yes(), sys_with(vec![g]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  GoLang.Go  1.21.0 → 1.22.0 [admin]"), "{t}");
    let actions = sys.exec.actions.lock().unwrap();
    assert!(matches!(actions.as_slice(), [JobAction::Run { via_msiexec: true, .. }]), "{actions:?}");
}

#[tokio::test]
async fn mass_update_skips_exe_install_with_msi_only_manifest() {
    let e = env().await;
    mount(&e, &no_download(Pkg { kind: Kind::Msi, ..go() })).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= GoLang.Go: sem instalador compatível com a instalação atual (exe)"), "{t}");
    assert!(!t.contains("! GoLang.Go"), "{t}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn named_exe_install_with_msi_only_manifest_fails() {
    let e = env().await;
    mount(&e, &no_download(Pkg { kind: Kind::Msi, ..go() })).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! GoLang.Go: sem instalador compatível com a instalação atual (exe)"), "{t}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}

/// MSI sem InstallLocation/DisplayIcon (7-Zip): o diretório vem do `DefaultInstallLocation` do manifest.
#[tokio::test]
async fn msi_in_use_detected_via_manifest_default_install_location() {
    let e = env().await;
    let mut p = Pkg { kind: Kind::Msi, ..go() };
    p.extra = "  InstallationMetadata:
    DefaultInstallLocation: '%ProgramFiles%\\FooApp'
";
    mount(&e, &no_download(p)).await;
    manage(&e, &[("GoLang.Go", false)]);
    let mut g = ArpEntry { msi: true, ..go_entry("1.21.0", Scope::Machine) };
    g.install_location = None;
    g.display_icon = None;
    let mut sys = sys_with(vec![g]);
    let pf = std::env::var("ProgramFiles").unwrap();
    sys.running = vec![PathBuf::from(format!(r"{pf}\FooApp\foo.exe"))];
    let ui = MemUi::yes();
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= GoLang.Go: em uso"), "{t}");
}

/// Instalação MSIX (entrada por PFN) + manifest com nullsoft e MSIX: o update usa o MSIX, por usuário e
/// sem UAC, mesmo com `Scope: machine` no manifest.
#[tokio::test]
async fn update_of_msix_app_keeps_msix() {
    let e = env().await;
    let p = Pkg { id: "Microsoft.WindowsTerminal", version: "2.0.0.0", kind: Kind::ExeAndMsix, ..go() };
    mount(&e, &p).await;
    manage(&e, &[("Microsoft.WindowsTerminal", false)]);
    let t = ArpEntry {
        msix: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe".into()),
        ..entry("Microsoft.WindowsTerminal_1.0.0.0_x64__8wekyb3d8bbwe", "Windows Terminal", Some("1.0.0.0"), Some("Microsoft Corporation"), Scope::User)
    };
    let (ui, sys) = (MemUi::yes(), sys_with(vec![t]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let out = ui.text();
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  Microsoft.WindowsTerminal  1.0.0.0 → 2.0.0.0 [user]"), "{out}");
    assert_eq!(*sys.local_args.lock().unwrap(), vec!["<msix>".to_string()], "{out}");
    assert!(sys.exec.calls.lock().unwrap().is_empty(), "MSIX nunca vai ao helper elevado");
}

#[tokio::test]
async fn scope_mismatch_is_never_fallback() {
    let e = env().await;
    mount(&e, &no_download(go())).await; // manifest só tem instalador machine
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::User)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("= GoLang.Go: sem instalador para o escopo user"), "{t}");
    assert!(!t.contains("via winget"), "{t}");
    assert!(!sys.exec.actions.lock().unwrap().iter().any(|a| matches!(a, JobAction::Winget { .. })));
    assert!(sys.local_args.lock().unwrap().is_empty());
}

fn go_pwa() -> Pkg {
    Pkg { id: "GoLang.Go", version: "1.22.0", kind: Kind::Pwa, body: b"pwa".to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra: "" }
}

#[tokio::test]
async fn unsupported_update_falls_back_to_winget_upgrade_in_entry_scope() {
    let e = env().await;
    mount(&e, &go_pwa()).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("GoLang.Go  1.21.0 → 1.22.0 (via winget) [admin]"), "{t}");
    assert!(t.contains("+ GoLang.Go 1.22.0 (via winget)"), "{t}");
    assert_eq!(
        *sys.exec.actions.lock().unwrap(),
        vec![JobAction::Winget { mode: WingetMode::Upgrade, scope: Some(Scope::Machine) }]
    );
}

#[tokio::test]
async fn unsupported_update_without_winget_fails() {
    let e = env().await;
    mount(&e, &go_pwa()).await;
    manage(&e, &[("GoLang.Go", false)]);
    let ui = MemUi::yes();
    let mut sys = sys_with(vec![go_entry("1.21.0", Scope::User)]);
    sys.winget = false;
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! GoLang.Go: instalador não suportado (tipo de instalador não suportado: Pwa) e o winget não foi encontrado para o fallback"), "{t}");
    assert!(sys.exec.actions.lock().unwrap().is_empty() && sys.local_args.lock().unwrap().is_empty());
}

#[tokio::test]
async fn update_without_winget_never_bootstraps() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    mount(&e, &go_pwa()).await;
    manage(&e, &[("GoLang.Go", false)]);
    let ui = MemUi::yes();
    let mut sys = sys_with(vec![go_entry("1.21.0", Scope::User)]);
    sys.winget = false;
    let code = update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("e o winget não foi encontrado para o fallback; rode ulpio repair winget"), "{t}");
    assert!(!t.contains("Microsoft.AppInstaller"), "{t}");
    assert!(sys.exec.actions.lock().unwrap().is_empty());
}


/// `ulpio pin` de um não gerenciado (hold): o update com escopo all não mexe nele, nem nomeado.
#[tokio::test]
async fn held_unmanaged_package_is_not_updated() {
    let e = env().await;
    mount(&e, &go()).await;
    let mut cfg = ulpio::config::Config::load(&e.paths.config_file()).unwrap();
    cfg.update_scope = UpdateScope::All;
    cfg.first_run_asked = true;
    cfg.hold = vec!["GoLang.Go".into()];
    cfg.save(&e.paths.config_file()).unwrap();
    for pkgs in [&[][..], &["GoLang.Go"][..]] {
        let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
        let code = update(&e.paths, &e.src, args(pkgs), &NeverChooser, &ui, &sys).await.unwrap();
        let t = ui.text();
        assert_eq!(code, 0, "{t}");
        assert!(t.contains("= GoLang.Go: fixado (ulpio unpin GoLang.Go para liberar)"), "{t}");
        assert!(sys.exec.calls.lock().unwrap().is_empty(), "{t}");
    }
}

/// VC++ 2010: o instalador é um exe, mas a entrada no Windows é a do MSI que ele embrulha.
#[tokio::test]
async fn exe_that_registers_an_msi_is_updated() {
    let e = env().await;
    let mut p = go();
    p.extra = "AppsAndFeaturesEntries:\n- DisplayName: Go\n  InstallerType: msi\n";
    mount(&e, &p).await;
    manage(&e, &[("GoLang.Go", false)]);
    let installed = ArpEntry { msi: true, ..go_entry("1.21.0", Scope::Machine) };
    let (ui, sys) = (MemUi::yes(), sys_with(vec![installed]));
    update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains("Pronto: 1 atualizado"), "{}", ui.text());
}

/// O instalador saiu com 0, mas a versão não mudou: o resumo avisa em vez de só dizer "atualizado".
#[tokio::test]
async fn unchanged_version_is_reported() {
    let e = env().await;
    mount(&e, &go()).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
    update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert!(t.contains("aviso: o instalador de GoLang.Go terminou sem erro, mas o Windows ainda mostra a versão 1.21.0"), "{t}");
    assert!(ulpio::history::load(&e.paths).unwrap().is_empty(), "nada mudou de versão");
}

#[tokio::test]
async fn package_that_denies_upgrades_is_not_installed_over() {
    let e = env().await;
    let mut p = no_download(go());
    p.extra = "UpgradeBehavior: deny\n";
    mount(&e, &p).await;
    manage(&e, &[("GoLang.Go", false)]);
    for (pkgs, code) in [(&[][..], 0), (&["GoLang.Go"][..], 1)] {
        let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::Machine)]));
        assert_eq!(update(&e.paths, &e.src, args(pkgs), &NeverChooser, &ui, &sys).await.unwrap(), code, "{}", ui.text());
        assert!(ui.text().contains("não atualiza por cima; rode ulpio remove GoLang.Go"), "{}", ui.text());
    }
}

#[tokio::test]
async fn upgrade_switches_are_added() {
    let e = env().await;
    let mut p = go();
    p.kind = Kind::Inno;
    p.extra = "InstallerSwitches:\n  Upgrade: /UPGRADE=1\n";
    mount(&e, &p).await;
    manage(&e, &[("GoLang.Go", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![go_entry("1.21.0", Scope::User)]));
    update(&e.paths, &e.src, args(&[]), &NeverChooser, &ui, &sys).await.unwrap();
    let a = sys.local_args.lock().unwrap().clone();
    assert!(a.len() == 1 && a[0].ends_with(" /UPGRADE=1"), "{a:?} {}", ui.text());
}

/// O `main` já cuidou do próprio Ulpio; aqui ele nunca é tratado como pacote, nem se estiver na lista.
#[tokio::test]
async fn ulpio_itself_is_not_updated_as_a_package() {
    for pkgs in [&[][..], &["ulpio"], &["Ulpio.Ulpio"]] {
        let e = env().await;
        let sys = sys_with(vec![fake::add_ulpio(&e).await]);
        manage(&e, &[("Ulpio.Ulpio", false)]);
        set_scope(&e, UpdateScope::All);
        let ui = MemUi::yes();
        let code = update(&e.paths, &e.src, args(pkgs), &NeverChooser, &ui, &sys).await.unwrap();
        let t = ui.text();
        assert_eq!(code, 0, "{pkgs:?}: {t}");
        assert!(t.contains(":: Nada para atualizar"), "{pkgs:?}: {t}");
    }
}

/// `ulpio update ulpio sqlite` não vira uma atualização de tudo nem ignora o outro pacote.
#[tokio::test]
async fn ulpio_named_with_a_package_updates_the_package() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![sqlite_entry(Some("3.40.0"))]));
    let code = update(&e.paths, &e.src, args(&["ulpio", "SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("+ SQLite.SQLite 3.45.0"), "{}", ui.text());
}
