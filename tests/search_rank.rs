//! Ordem da busca com nomes do catálogo real: é a mesma do menu do `install`, que mostra só 10.

mod common;

use common::build_index_db;
use tempfile::{TempDir, tempdir};
use ulpio::catalog::index::Catalog;
use ulpio::resolve::{NeverChooser, Resolution, resolve_one, settle};
use ulpio::state::AliasDb;

/// `(id, nome, moniker)`
fn catalog(pkgs: &[(&str, &str, Option<&str>)]) -> (TempDir, Catalog) {
    let d = tempdir().unwrap();
    let db = build_index_db(d.path());
    let conn = rusqlite::Connection::open(&db).unwrap();
    for (i, (id, name, moniker)) in pkgs.iter().enumerate() {
        conn.execute(
            "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES (?1,?2,?3,?4,'1.0',zeroblob(32))",
            rusqlite::params![500 + i as i64, id, name, moniker],
        )
        .unwrap();
    }
    drop(conn);
    let cat = Catalog::open(&db).unwrap();
    (d, cat)
}

fn ids(cat: &Catalog, term: &str, limit: usize) -> Vec<String> {
    cat.search(term, limit).unwrap().into_iter().map(|p| p.id).collect()
}

#[test]
fn newest_version_of_a_family_comes_first() {
    let versions = ["2", "3.0", "3.1", "3.2", "3.3", "3.4", "3.5", "3.9", "3.10", "3.11", "3.12", "3.13", "3.14"];
    let rows: Vec<(String, String)> =
        versions.iter().map(|v| (format!("Python.Python.{v}"), format!("Python {v}"))).collect();
    let rows: Vec<_> = rows.iter().map(|(i, n)| (i.as_str(), n.as_str(), None)).collect();
    let (_d, cat) = catalog(&rows);
    assert_eq!(ids(&cat, "python", 3), ["Python.Python.3.14", "Python.Python.3.13", "Python.Python.3.12"]);
}

#[test]
fn unversioned_package_comes_before_its_versions() {
    let (_d, cat) = catalog(&[
        ("OpenJS.NodeJS.4", "Node.js 4", None),
        ("OpenJS.NodeJS.24", "Node.js 24", None),
        ("OpenJS.NodeJS", "Node.js", None),
    ]);
    assert_eq!(ids(&cat, "node", 3), ["OpenJS.NodeJS", "OpenJS.NodeJS.24", "OpenJS.NodeJS.4"]);
}

#[test]
fn main_package_comes_before_translations_and_editions() {
    let mut rows = vec![
        ("Mozilla.Firefox", "Mozilla Firefox (en-US)", None),
        ("Mozilla.Firefox.DeveloperEdition", "Firefox Developer Edition", None),
    ];
    let langs = ["af", "an", "ar", "az", "be", "bg", "bn", "br", "bs", "ca", "ach", "pt-BR"];
    let translated: Vec<(String, String)> =
        langs.iter().map(|l| (format!("Mozilla.Firefox.{l}"), format!("Firefox ({l})"))).collect();
    rows.extend(translated.iter().map(|(i, n)| (i.as_str(), n.as_str(), None)));
    let (_d, cat) = catalog(&rows);
    assert_eq!(ids(&cat, "firefox", 2), ["Mozilla.Firefox", "Mozilla.Firefox.DeveloperEdition"]);
    // O nome aponta para um pacote só: nem precisa do menu.
    let r = resolve_one(&cat, &AliasDb::default(), "firefox").unwrap();
    assert!(matches!(r, Resolution::Found { ref pkg, .. } if pkg.id == "Mozilla.Firefox"), "{r:?}");
}

#[test]
fn versioned_package_is_not_below_an_unrelated_one() {
    let (_d, cat) = catalog(&[
        ("EclipseFoundation.Eclipse.PHP", "Eclipse IDE for PHP Developers", None),
        ("PHP.PHP.8.5", "PHP 8.5", None),
    ]);
    assert_eq!(ids(&cat, "php", 1), ["PHP.PHP.8.5"]);
}

#[test]
fn whole_phrase_beats_a_single_word() {
    let (_d, cat) = catalog(&[
        ("BrickLink.Studio", "Studio", None),
        ("Elgato.Studio", "Elgato Studio", None),
        ("Text.LiveChat", "LiveChat", None),
        ("SublimeHQ.SublimeText.4", "Sublime Text 4", None),
        ("OBSProject.OBSStudio", "OBS Studio", None),
        ("Consumer.Windows", "Consumer", None),
    ]);
    assert_eq!(ids(&cat, "visual studio code", 1), ["Microsoft.VisualStudioCode"]);
    assert_eq!(ids(&cat, "sublime text", 1), ["SublimeHQ.SublimeText.4"]);
    assert_eq!(ids(&cat, "obs studio", 1), ["OBSProject.OBSStudio"]);
    assert_eq!(ids(&cat, "windows terminal", 1), ["Microsoft.WindowsTerminal"]);
}

#[test]
fn typo_gets_a_suggestion() {
    let (_d, cat) = catalog(&[("Spotify.Spotify", "Spotify", Some("spotify"))]);
    let suggest = |t: &str| cat.suggest(t, 3).unwrap().into_iter().map(|p| p.id).collect::<Vec<_>>();
    assert_eq!(suggest("spotfy"), ["Spotify.Spotify"]);
    assert_eq!(suggest("sptoify"), ["Spotify.Spotify"], "letras trocadas");
    assert_eq!(suggest("visualstudiocod"), ["Microsoft.VisualStudioCode"]);
    let (_d2, fox) = catalog(&[
        ("Mozilla.Firefox.af", "Mozilla Firefox (af)", Some("firefox")),
        ("Mozilla.Firefox", "Mozilla Firefox (en-US)", Some("firefox")),
    ]);
    assert_eq!(fox.suggest("firefxo", 1).unwrap()[0].id, "Mozilla.Firefox");
    assert!(suggest("naoexiste").is_empty());
    assert!(suggest("xq").is_empty(), "curto demais para adivinhar");

    let mut al = AliasDb::default();
    let r = resolve_one(&cat, &al, "spotfy").unwrap();
    let (ok, failed) = settle(vec![r], &NeverChooser, &mut al);
    assert!(ok.is_empty(), "um erro de digitação nunca instala sozinho");
    assert_eq!(failed[0].1, "não encontrado no catálogo; quis dizer Spotify.Spotify?");
}

#[test]
fn ambiguous_name_lists_the_ids() {
    let (_d, cat) = catalog(&[
        ("Python.Python.3.12", "Python 3.12", None),
        ("Python.Python.3.13", "Python 3.13", None),
        ("Python.Python.3.14", "Python 3.14", None),
        ("Python.Python.3.15", "Python 3.15", None),
    ]);
    let mut al = AliasDb::default();
    let r = resolve_one(&cat, &al, "python").unwrap();
    let (_, failed) = settle(vec![r], &NeverChooser, &mut al);
    assert_eq!(
        failed[0].1,
        "nome ambíguo; use o ID exato: Python.Python.3.15, Python.Python.3.14, Python.Python.3.13, ... \
         (ulpio search python mostra mais)"
    );
}
