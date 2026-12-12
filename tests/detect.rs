mod common;

use ulpio::catalog::manifest::Scope;
use ulpio::detect::{candidates, detect_all, detect_ids, left_no_trace};
use ulpio::installed::ArpEntry;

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

#[test]
fn msix_entry_matches_only_by_pfn() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let hit = ArpEntry { msix: Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe".into()), ..entry("Microsoft.WindowsTerminal_1.25.0.0_x64__8wekyb3d8bbwe", "Terminal", None, None, Scope::User) };
    assert_eq!(candidates(&cat, &hit).unwrap(), vec!["Microsoft.WindowsTerminal"]);
    // nome + publisher casariam com o VS Code, mas a entrada MSIX só vale por PFN
    let miss = ArpEntry { msix: Some("Other.App_8wekyb3d8bbwe".into()), ..entry("Other.App_1.0.0.0_x64__8wekyb3d8bbwe", "Visual Studio Code", Some("1.90.0"), Some("Microsoft Corporation"), Scope::User) };
    assert!(candidates(&cat, &miss).unwrap().is_empty());
}

const GO_KEY: &str = "{9FEBB373-7C3F-4693-A296-BEBB83EDF4A4}";

#[test]
fn product_code_guid_case_insensitive() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let e = entry(GO_KEY, "Go Programming Language", Some("1.22.0"), None, Scope::Machine);
    assert_eq!(candidates(&cat, &e).unwrap(), vec!["GoLang.Go"]);
}

#[test]
fn name_and_publisher() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let e = entry("{abc}", "Visual Studio Code", Some("1.90.0"), Some("Microsoft Corporation"), Scope::User);
    assert_eq!(candidates(&cat, &e).unwrap(), vec!["Microsoft.VisualStudioCode"]);
    let no_pub = entry("{abc}", "Visual Studio Code", Some("1.90.0"), None, Scope::User);
    assert!(candidates(&cat, &no_pub).unwrap().is_empty());
}

#[test]
fn vscode_user_install_matches_by_norm_name() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let e = entry("{771FD6B0-FA20-440A-A002-3B3BAC16DC50}_is1", "Microsoft Visual Studio Code (User)", Some("1.89.0"), Some("Microsoft Corporation"), Scope::User);
    assert_eq!(candidates(&cat, &e).unwrap(), vec!["Microsoft.VisualStudioCode"]);
}

#[test]
fn winget_portables_ignored_in_all_scope() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let e = entry("GoLang.Go_Microsoft.Winget.Source_8wekyb3d8bbwe", "Go Programming Language", Some("1.21.0"), Some("https://go.dev"), Scope::User);
    let mut by_code = e.clone();
    by_code.key_name = GO_KEY.into();
    assert!(detect_all(&cat, &[by_code]).unwrap().contains_key("golang.go"));
    let mut by_name = entry("GoLang.Go_microsoft.winget.source_8wekyb3d8bbwe", "Visual Studio Code", Some("1.0"), Some("Microsoft"), Scope::User);
    assert!(detect_all(&cat, &[e, by_name.clone()]).unwrap().is_empty());
    by_name.key_name = "{vscode}".into();
    assert!(detect_all(&cat, &[by_name]).unwrap().contains_key("microsoft.visualstudiocode"));
}

#[test]
fn ulpio_marker_wins() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let mut e = entry(GO_KEY, "SQLite", Some("3.45.0"), None, Scope::User);
    e.ulpio_id = Some("SQLite.SQLite".into());
    assert_eq!(candidates(&cat, &e).unwrap(), vec!["SQLite.SQLite"]);
}

#[test]
fn ambiguous_entry_counts_for_managed_id() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let e = entry("Discord", "Discord", Some("1.0.9"), None, Scope::User);
    let m = detect_ids(&cat, &[e], &["Discord.Discord".to_string()]).unwrap();
    assert!(m.contains_key("discord.discord"));
    assert!(!m.contains_key("discord.discord.arm64"));
}

#[test]
fn ambiguous_entry_ignored_in_all_scope() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let e = entry("Discord", "Discord", Some("1.0.9"), None, Scope::User);
    let m = detect_all(&cat, &[e]).unwrap();
    assert!(!m.keys().any(|k| k.starts_with("discord")));
}

#[test]
fn highest_version_wins() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let a = entry(GO_KEY, "Go", Some("1.22.0"), None, Scope::Machine);
    let b = entry(GO_KEY, "Go", Some("1.27.4"), None, Scope::User);
    for entries in [vec![a.clone(), b.clone()], vec![b, a]] {
        let m = detect_all(&cat, &entries).unwrap();
        let g = &m["golang.go"];
        assert_eq!(g.version.as_deref(), Some("1.27.4"));
        assert_eq!(g.entry.scope, Scope::User);
        assert_eq!(g.id, "GoLang.Go");
    }
}

/// O Windows SDK instalado (10.1.26100.9457) casa por nome+publisher com um pacote por versão do
/// SDK. Só o da versão mais próxima conta; os outros não ficam "instalados" por engano.
fn sdk_catalog(dir: &std::path::Path) -> ulpio::catalog::index::Catalog {
    let db = common::build_index_db(dir);
    let conn = rusqlite::Connection::open(&db).unwrap();
    let name = ulpio::installed::normalize_name("Windows Software Development Kit - Windows 10.0.26100.9457");
    let publisher = ulpio::installed::normalize_publisher("Microsoft Corporation");
    for (row, id, latest, arp) in [
        (201, "Microsoft.WindowsSDK.10.0.17134", "10.1.17134.12", None),
        (202, "Microsoft.WindowsSDK.10.0.22621", "10.0.22621.2428", Some("10.1.22621.2428")),
        (203, "Microsoft.WindowsSDK.10.0.26100", "10.0.26100.7705", Some("10.1.26100.7705")),
    ] {
        conn.execute(
            "INSERT INTO packages(rowid,id,name,latest_version,arp_min_version,arp_max_version,hash) VALUES(?1,?2,'Windows SDK',?3,?4,?4,zeroblob(32))",
            rusqlite::params![row, id, latest, arp],
        )
        .unwrap();
        conn.execute("INSERT INTO norm_names2 VALUES(?1,?2)", rusqlite::params![name, row]).unwrap();
        conn.execute("INSERT INTO norm_publishers2 VALUES(?1,?2)", rusqlite::params![publisher, row]).unwrap();
    }
    drop(conn);
    ulpio::catalog::index::Catalog::open(&db).unwrap()
}

fn sdk_entry(ver: Option<&str>) -> ArpEntry {
    entry(
        "{9e9a1cd4-0dd8-4b4c-a2a6-4c3b5e0b7d61}",
        "Windows Software Development Kit - Windows 10.0.26100.9457",
        ver,
        Some("Microsoft Corporation"),
        Scope::Machine,
    )
}

#[test]
fn ambiguous_name_match_picks_the_closest_version() {
    let d = tempfile::tempdir().unwrap();
    let cat = sdk_catalog(d.path());
    let ids: Vec<String> =
        ["Microsoft.WindowsSDK.10.0.17134", "Microsoft.WindowsSDK.10.0.22621", "Microsoft.WindowsSDK.10.0.26100"].map(String::from).into();
    let m = detect_ids(&cat, &[sdk_entry(Some("10.1.26100.9457"))], &ids).unwrap();
    assert_eq!(m.keys().cloned().collect::<Vec<_>>(), ["microsoft.windowssdk.10.0.26100"]);
    // Escopo "all" também passa a enxergar o SDK.
    let all = detect_all(&cat, &[sdk_entry(Some("10.1.26100.9457"))]).unwrap();
    assert!(all.contains_key("microsoft.windowssdk.10.0.26100"));
}

#[test]
fn ambiguous_name_match_without_a_clear_winner_is_not_detected() {
    let d = tempfile::tempdir().unwrap();
    let cat = sdk_catalog(d.path());
    let ids: Vec<String> = ["Microsoft.WindowsSDK.10.0.17134", "Microsoft.WindowsSDK.10.0.22621"].map(String::from).into();
    // Sem versão, ou empatado (10.1.x casa 2 componentes com os dois): não detecta.
    assert!(detect_ids(&cat, &[sdk_entry(None)], &ids).unwrap().is_empty());
    assert!(detect_ids(&cat, &[sdk_entry(Some("10.1.99999.1"))], &ids).unwrap().is_empty());
}

/// Discord e Claude juntos: um instalador sai com 0 sem instalar nada.
#[test]
fn installer_that_left_no_trace_is_reported() {
    let d = tempfile::tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let ids: Vec<String> = vec!["GoLang.Go".into(), "Microsoft.VisualStudioCode".into()];
    let old = entry("{velho}", "Outro App", Some("1.0"), Some("Alguém"), Scope::User);
    let go = entry(GO_KEY, "Go Programming Language", Some("1.22.0"), None, Scope::Machine);
    let before = [old.clone()];

    let missing = |after: &[ArpEntry]| left_no_trace(&cat, &before, after, &ids).unwrap();
    assert_eq!(missing(&[old.clone(), go.clone()]), ["Microsoft.VisualStudioCode"]);
    assert_eq!(missing(&before).len(), 2);

    let code = entry("{abc}", "Visual Studio Code", Some("1.90.0"), Some("Microsoft Corporation"), Scope::User);
    assert!(missing(&[old.clone(), go.clone(), code]).is_empty());

    // Entrada nova, ou com versão nova, que o catálogo não reconhece: pode ser o VS Code. Não acusa.
    let unknown = entry("{novo}", "Code 2027", Some("1.90.0"), None, Scope::User);
    assert!(missing(&[old.clone(), go.clone(), unknown]).is_empty());
    let changed = ArpEntry { display_version: Some("2.0".into()), ..old };
    assert!(missing(&[changed, go]).is_empty());
}
