//! Testes de `ulpio search`: catálogo de fixture, marcação de gerenciados e busca sem resultado.

mod common;
#[path = "common/fake.rs"]
mod fake;

use fake::{MemUi, env, mount, portable_zip, sqlite};
use ulpio::commands::search::search;
use ulpio::state::{ManagedPackage, PackageDb};

fn manage(e: &fake::Env, ids: &[&str]) {
    let mut db = PackageDb::default();
    for id in ids {
        db.upsert(ManagedPackage { id: id.to_string(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    }
    db.save(&e.paths.packages_file()).unwrap();
}

#[tokio::test]
async fn lists_matches_aligned_and_marks_managed() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    manage(&e, &["SQLite.SQLite"]);
    let ui = MemUi::default();
    let code = search(&e.paths, &e.src, &["sqlite".to_string()], &ui).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    let line = t.lines().find(|l| l.starts_with("SQLite.SQLite")).unwrap_or_else(|| panic!("{t}"));
    assert!(line.ends_with("[gerenciado]"), "{t}");
    assert!(line.contains("3.45.0"), "{t}");
}

#[tokio::test]
async fn unmanaged_match_has_no_marker() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let ui = MemUi::default();
    let code = search(&e.paths, &e.src, &["sqlite".to_string()], &ui).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(!t.contains("[gerenciado]"), "{t}");
}

#[tokio::test]
async fn nothing_found_exits_1() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let ui = MemUi::default();
    let code = search(&e.paths, &e.src, &["zzzz".to_string()], &ui).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("Nada encontrado para 'zzzz'"), "{}", ui.text());
}
