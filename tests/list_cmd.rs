//! Testes de `ulpio list` e `ulpio info`: versões reais lidas do registro (FakeSys).

mod common;
#[path = "common/fake.rs"]
mod fake;

use fake::{FakeSys, Kind, MemUi, Pkg, env, go, mount, portable_zip, sqlite};
use ulpio::catalog::manifest::Scope;
use ulpio::commands::info::info;
use ulpio::commands::list::list;
use ulpio::installed::ArpEntry;
use ulpio::resolve::NeverChooser;
use ulpio::state::{ManagedPackage, PackageDb};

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

fn manage(e: &fake::Env, ids: &[(&str, bool)]) {
    let mut db = PackageDb::default();
    for (id, pinned) in ids {
        db.upsert(ManagedPackage { id: id.to_string(), source: "winget".into(), alias: None, pinned: *pinned, auto_pinned: false });
    }
    db.save(&e.paths.packages_file()).unwrap();
}

#[tokio::test]
async fn list_shows_real_versions_and_pins() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let discord = Pkg { id: "Discord.Discord", version: "1.0.9", kind: Kind::Elevated, body: b"d".to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra: "" };
    mount(&e, &discord).await;
    manage(&e, &[("SQLite.SQLite", false), ("Discord.Discord", true)]);
    let mut sys = FakeSys::new(false);
    sys.installed = vec![ArpEntry { ulpio_id: Some("SQLite.SQLite".into()), ..entry("Ulpio.SQLite.SQLite", "SQLite", Some("3.40.0"), None, Scope::User) }];
    let ui = MemUi::default();
    let code = list(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("SQLite.SQLite    3.40.0  → 3.45.0"), "{t}");
    assert!(t.contains("Discord.Discord  não encontrado  fixado"), "{t}");
}

/// A seta de atualização segue as versões de Apps e Recursos do catálogo, não só a do pacote.
#[tokio::test]
async fn list_compares_with_catalog_arp_versions() {
    let e = env().await;
    let mut p = go();
    p.version = "2025.1";
    mount(&e, &p).await;
    rusqlite::Connection::open(e.paths.index_db())
        .unwrap()
        .execute("UPDATE packages SET arp_min_version='251.100', arp_max_version='251.100' WHERE id='GoLang.Go'", [])
        .unwrap();
    manage(&e, &[("GoLang.Go", false)]);
    let mut sys = FakeSys::new(false);
    sys.installed = vec![entry("{9FEBB373-7C3F-4693-A296-BEBB83EDF4A4}", "Go Programming Language", Some("251.200"), Some("https://go.dev"), Scope::Machine)];
    let ui = MemUi::default();
    list(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert!(t.contains("GoLang.Go  251.200"), "{t}");
    assert!(!t.contains("→"), "{t}");
}

#[tokio::test]
async fn list_empty() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let ui = MemUi::default();
    list(&e.paths, &e.src, false, &ui, &FakeSys::new(false)).await.unwrap();
    assert!(ui.text().contains("Nenhum pacote gerenciado pelo Ulpio."), "{}", ui.text());
}

#[tokio::test]
async fn info_unmanaged_installed() {
    let e = env().await;
    mount(&e, &go()).await;
    let mut sys = FakeSys::new(false);
    sys.installed = vec![entry("{9FEBB373-7C3F-4693-A296-BEBB83EDF4A4}", "Go Programming Language", Some("1.22.0"), Some("https://go.dev"), Scope::Machine)];
    let ui = MemUi::default();
    let code = info(&e.paths, &e.src, "GoLang.Go", false, false, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("Gerenciado: não"), "{t}");
    assert!(t.contains("Versão instalada: 1.22.0"), "{t}");
    assert!(t.contains("Fixado: não"), "{t}");

    // `ulpio pin` de um não gerenciado (hold) aparece no info.
    let cfg = ulpio::config::Config { hold: vec!["golang.go".into()], ..Default::default() };
    cfg.save(&e.paths.config_file()).unwrap();
    let ui = MemUi::default();
    info(&e.paths, &e.src, "GoLang.Go", false, false, &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains("Fixado: sim"), "{}", ui.text());
}

/// Portátil do P1 (sem entrada no registro): `apps\<id>` existe, versão desconhecida.
#[tokio::test]
async fn list_and_info_show_legacy_portable_as_installed() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let app = e.paths.apps_dir().join("SQLite.SQLite");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::create_dir_all(e.paths.bin_dir()).unwrap();
    std::fs::write(app.join("sqlite3.exe"), "v0").unwrap();
    std::fs::hard_link(app.join("sqlite3.exe"), e.paths.bin_dir().join("sqlite3.exe")).unwrap();
    let sys = FakeSys::new(false);
    let ui = MemUi::default();
    list(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert!(t.contains("SQLite.SQLite  versão desconhecida"), "{t}");
    assert!(!t.contains("não encontrado"), "{t}");
    let ui = MemUi::default();
    info(&e.paths, &e.src, "SQLite.SQLite", false, false, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert!(t.contains("Versão instalada: versão desconhecida"), "{t}");
}

#[tokio::test]
async fn list_unknown_version_wording() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    manage(&e, &[("SQLite.SQLite", false)]);
    let mut sys = FakeSys::new(false);
    sys.installed = vec![ArpEntry { ulpio_id: Some("SQLite.SQLite".into()), ..entry("Ulpio_SQLite.SQLite", "SQLite", None, None, Scope::User) }];
    let ui = MemUi::default();
    list(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert!(t.contains("SQLite.SQLite  versão desconhecida"), "{t}");
    assert!(!t.contains('?'), "{t}");
}

/// Detalhes do manifest no idioma do usuário, com o idioma padrão de reserva campo a campo.
#[test]
fn info_details_follow_the_user_language() {
    let yaml = "PackageIdentifier: A.B\nPackageVersion: '1.0'\nPackageLocale: en-US\nPublisher: ACME\nShortDescription: \"A tool\\e[31m\\n  for x\"\nPublisherUrl: https://acme\nLicense: MIT\nLocalization:\n- PackageLocale: zh-CN\n  ShortDescription: zh\n- PackageLocale: pt-PT\n  ShortDescription: Uma ferramenta\n";
    let m = ulpio::catalog::manifest::parse_manifest(yaml).unwrap();
    let show = |locale: &str| {
        let ui = MemUi::default();
        ulpio::commands::info::show_details(&m, locale, &ui);
        ui.text()
    };
    let pt = show("pt-BR");
    assert!(pt.contains("Descrição: Uma ferramenta"), "{pt}");
    assert!(pt.contains("Editor: ACME") && pt.contains("Site: https://acme") && pt.contains("Licença: MIT"), "{pt}");
    assert!(!pt.contains("Novidades"), "{pt}");
    let ja = show("ja-JP");
    assert!(ja.contains("Descrição: A tool[31m for x"), "{ja}");
}

#[tokio::test]
async fn info_versions_lists_newest_first() {
    let e = env().await;
    fake::mount_versions(&e, &go(), &["1.9.0", "1.21.0"]).await;
    let ui = MemUi::default();
    info(&e.paths, &e.src, "GoLang.Go", true, false, &NeverChooser, &ui, &FakeSys::new(false)).await.unwrap();
    assert_eq!(ui.text(), "1.22.0\n1.21.0\n1.9.0");
}

fn json_of(ui: &MemUi) -> serde_json::Value {
    serde_json::from_str(&ui.text()).unwrap_or_else(|e| panic!("{e}: {}", ui.text()))
}

fn go_installed(version: &str) -> ArpEntry {
    entry("{9FEBB373-7C3F-4693-A296-BEBB83EDF4A4}", "Go Programming Language", Some(version), Some("https://go.dev"), Scope::Machine)
}

/// `outdated` segue o escopo do update e não mostra o que está em dia nem o que não foi achado.
#[tokio::test]
async fn outdated_follows_the_update_scope() {
    use ulpio::commands::list::outdated;
    use ulpio::config::{Config, UpdateScope};
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    mount(&e, &go()).await;
    manage(&e, &[("SQLite.SQLite", true), ("Discord.Discord", false)]);
    let mut sys = FakeSys::new(false);
    let sqlite = ArpEntry { ulpio_id: Some("SQLite.SQLite".into()), ..entry("Ulpio_SQLite.SQLite", "SQLite", Some("3.40.0"), None, Scope::User) };
    sys.installed = vec![sqlite, go_installed("1.21.0")];

    let ui = MemUi::default();
    assert_eq!(outdated(&e.paths, &e.src, false, &ui, &sys).await.unwrap(), 0);
    assert_eq!(ui.text(), "SQLite.SQLite  3.40.0 → 3.45.0  fixado");

    Config { update_scope: UpdateScope::All, ..Default::default() }.save(&e.paths.config_file()).unwrap();
    let ui = MemUi::default();
    outdated(&e.paths, &e.src, true, &ui, &sys).await.unwrap();
    let j = json_of(&ui);
    assert_eq!(j.as_array().unwrap().len(), 2, "{j}");
    assert_eq!(j[1]["id"], "GoLang.Go");
    assert_eq!(j[1]["installed_version"], "1.21.0");
    assert_eq!(j[1]["latest_version"], "1.22.0");
    assert_eq!(j[1]["managed"], false);

    sys.installed = vec![go_installed("1.22.0")];
    let ui = MemUi::default();
    outdated(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    assert_eq!(ui.text(), ":: Tudo em dia");
}

#[tokio::test]
async fn list_and_info_as_json() {
    let e = env().await;
    mount(&e, &go()).await;
    let ui = MemUi::default();
    list(&e.paths, &e.src, true, &ui, &FakeSys::new(false)).await.unwrap();
    assert_eq!(json_of(&ui), serde_json::json!([]));

    manage(&e, &[("GoLang.Go", true)]);
    let mut sys = FakeSys::new(false);
    sys.installed = vec![go_installed("1.21.0")];
    let ui = MemUi::default();
    list(&e.paths, &e.src, true, &ui, &sys).await.unwrap();
    let j = json_of(&ui);
    assert_eq!((&j[0]["id"], &j[0]["found"], &j[0]["outdated"], &j[0]["pinned"]), (&"GoLang.Go".into(), &true.into(), &true.into(), &true.into()));

    let ui = MemUi::default();
    info(&e.paths, &e.src, "GoLang.Go", false, true, &NeverChooser, &ui, &sys).await.unwrap();
    let j = json_of(&ui);
    assert_eq!(j["installed_version"], "1.21.0");
    assert_eq!(j["managed"], true);
}

#[tokio::test]
async fn doctor_reports_problems_with_a_fix() {
    use ulpio::commands::doctor::doctor;
    let e = env().await;
    mount(&e, &go()).await;
    let ui = MemUi::default();
    let code = doctor(&e.paths, &e.src, &ui, &FakeSys::new(false)).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().ends_with(":: Tudo certo"), "{}", ui.text());

    // Pacote sumido do Windows e winget ausente: avisos. Atalho quebrado: erro.
    manage(&e, &[("GoLang.Go", false), ("Nao.Existe", false)]);
    ulpio::shim::write_shim(&e.paths.bin_dir(), "some", &e.paths.apps_dir().join("X").join("some.exe")).unwrap();
    let mut sys = FakeSys::new(false);
    sys.winget_version = None;
    let ui = MemUi::default();
    let code = doctor(&e.paths, &e.src, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("GoLang.Go está na lista, mas não foi encontrado"), "{t}");
    assert!(t.contains("Nao.Existe não está mais no catálogo"), "{t}");
    assert!(t.contains("ulpio repair winget"), "{t}");
    assert!(t.contains("o comando some aponta para"), "{t}");
    assert!(t.ends_with(":: 1 erros, 3 avisos"), "{t}");

    // Estado corrompido não derruba o doctor: é justamente o que ele mostra.
    std::fs::write(e.paths.packages_file(), "isto nao e toml [").unwrap();
    let ui = MemUi::default();
    assert_eq!(doctor(&e.paths, &e.src, &ui, &sys).await.unwrap(), 1);
    assert!(ui.text().contains("arquivo de estado corrompido"), "{}", ui.text());
}
