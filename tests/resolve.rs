mod common;

use tempfile::tempdir;
use ulpio::catalog::index::CatalogPackage;
use ulpio::resolve::*;
use ulpio::state::AliasDb;

struct Pick(Option<usize>);
impl Chooser for Pick {
    fn choose(&self, _: &str, _: &[CatalogPackage]) -> Option<usize> {
        self.0
    }
}

#[test]
fn sqlite_resolves_by_exact_name() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let r = resolve_one(&cat, &AliasDb::default(), "sqlite").unwrap();
    assert!(matches!(r, Resolution::Found { via: Via::ExactName, ref pkg, .. } if pkg.id == "SQLite.SQLite"));
}

#[test]
fn claude_code_resolves_by_moniker() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let r = resolve_one(&cat, &AliasDb::default(), "claude-code").unwrap();
    assert!(matches!(r, Resolution::Found { via: Via::Moniker, ref pkg, .. } if pkg.id == "Anthropic.ClaudeCode"));
}

#[test]
fn saved_alias_wins() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let mut al = AliasDb::default();
    al.set("golang", "GoLang.Go");
    let r = resolve_one(&cat, &al, "golang").unwrap();
    assert!(matches!(r, Resolution::Found { via: Via::Alias, ref pkg, .. } if pkg.id == "GoLang.Go"));
}

#[test]
fn unknown_is_not_found() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    assert!(matches!(resolve_one(&cat, &AliasDb::default(), "naoexiste").unwrap(), Resolution::NotFound { .. }));
}

#[test]
fn duplicates_collapse() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let inputs = vec!["vscode".to_string(), "Microsoft.VisualStudioCode".to_string()];
    let r = resolve_all(&cat, &AliasDb::default(), &inputs).unwrap();
    assert_eq!(r.len(), 1);
    assert!(matches!(r[0], Resolution::Found { via: Via::Moniker, .. }));
}

#[test]
fn ambiguous_with_never_chooser_fails() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let mut al = AliasDb::default();
    let r = resolve_one(&cat, &al, "golang").unwrap();
    assert!(matches!(r, Resolution::Ambiguous { ref candidates, .. } if candidates.len() >= 2));
    let (ok, failed) = settle(vec![r], &NeverChooser, &mut al);
    assert!(ok.is_empty());
    assert_eq!(failed[0].0, "golang");
    assert!(failed[0].1.contains("ambíguo"));
    assert!(al.get("golang").is_none());
}

#[test]
fn choice_is_remembered() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let mut al = AliasDb::default();
    let r = resolve_one(&cat, &al, "golang").unwrap();
    let Resolution::Ambiguous { ref candidates, .. } = r else { panic!() };
    let first = candidates[0].id.clone();
    let (ok, failed) = settle(vec![r], &Pick(Some(0)), &mut al);
    assert!(failed.is_empty());
    assert_eq!(ok[0].1.id, first);
    assert_eq!(al.get("golang"), Some(first.as_str()));
}

#[test]
fn settle_reports_not_found_and_dedups_after_choice() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let mut al = AliasDb::default();
    let inputs: Vec<String> = ["GoLang.Go", "golang", "naoexiste"].iter().map(|s| s.to_string()).collect();
    let r = resolve_all(&cat, &al, &inputs).unwrap();
    let (ok, failed) = settle(r, &Pick(Some(0)), &mut al);
    assert_eq!(ok.len(), 1);
    assert_eq!(failed, vec![("naoexiste".to_string(), "não encontrado no catálogo".to_string())]);
}

/// Um único resultado aproximado não é instalado/removido sem confirmação.
#[test]
fn single_fuzzy_match_needs_confirmation() {
    let d = tempdir().unwrap();
    let cat = common::fixture_catalog(d.path());
    let r = resolve_one(&cat, &AliasDb::default(), "terminal").unwrap();
    assert!(
        matches!(r, Resolution::Ambiguous { ref candidates, .. } if candidates.len() == 1 && candidates[0].id == "Microsoft.WindowsTerminal"),
        "{r:?}"
    );

    // -y / sem terminal: falha sugerindo o ID, sem gravar alias.
    let mut al = AliasDb::default();
    let (ok, failed) = settle(vec![r.clone()], &Pick(None), &mut al);
    assert!(ok.is_empty());
    assert_eq!(failed[0].0, "terminal");
    assert!(failed[0].1.contains("Microsoft.WindowsTerminal"), "{}", failed[0].1);
    assert!(al.get("terminal").is_none());

    // Confirmado: vira alias para a próxima vez.
    let (ok, failed) = settle(vec![r], &Pick(Some(0)), &mut al);
    assert!(failed.is_empty());
    assert_eq!(ok[0].1.id, "Microsoft.WindowsTerminal");
    assert_eq!(al.get("terminal"), Some("Microsoft.WindowsTerminal"));
}
