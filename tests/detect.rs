mod common;

use ulpio::catalog::manifest::Scope;
use ulpio::detect::{candidates, detect_all, detect_ids};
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
