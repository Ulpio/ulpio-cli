//! Testes de `ulpio search`: catálogo de fixture, marcação de gerenciados e busca sem resultado.

mod common;
#[path = "common/fake.rs"]
mod fake;

use fake::{MemUi, env, mount, portable_zip, sqlite};
use ulpio::commands::search::{SearchArgs, search};
use ulpio::state::{ManagedPackage, PackageDb};

fn args(term: &str, json: bool) -> SearchArgs {
    SearchArgs { terms: vec![term.to_string()], json, all: false }
}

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
    let code = search(&e.paths, &e.src, args("sqlite", false), "pt-BR", &ui).await.unwrap();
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
    let code = search(&e.paths, &e.src, args("sqlite", false), "pt-BR", &ui).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(!t.contains("[gerenciado]"), "{t}");
}

#[tokio::test]
async fn nothing_found_exits_1() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let ui = MemUi::default();
    let code = search(&e.paths, &e.src, args("zzzz", false), "pt-BR", &ui).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("Nada encontrado para 'zzzz'"), "{}", ui.text());
}

#[tokio::test]
async fn search_says_when_results_are_cut() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    for i in 0..31 {
        conn.execute(
            "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES (?1,?2,?3,NULL,'1.0',zeroblob(32))",
            rusqlite::params![200 + i, format!("Bulk.P{i:02}"), format!("bulkpkg {i}")],
        )
        .unwrap();
    }
    drop(conn);
    let ui = MemUi::default();
    let code = search(&e.paths, &e.src, args("bulkpkg", false), "pt-BR", &ui).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert_eq!(t.lines().filter(|l| l.starts_with("Bulk.P")).count(), 30, "{t}");
    assert!(t.trim_end().ends_with(":: mais de 30 resultados; refine a busca ou use --all"), "{t}");

    // Exatamente 30 resultados: sem aviso.
    let ui = MemUi::default();
    rusqlite::Connection::open(e.paths.index_db()).unwrap().execute("DELETE FROM packages WHERE id = 'Bulk.P30'", []).unwrap();
    search(&e.paths, &e.src, args("bulkpkg", false), "pt-BR", &ui).await.unwrap();
    assert!(!ui.text().contains("mais de 30"), "{}", ui.text());
}

#[tokio::test]
async fn search_as_json() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let ui = MemUi::default();
    let code = search(&e.paths, &e.src, args("sqlite", true), "pt-BR", &ui).await.unwrap();
    let j: serde_json::Value = serde_json::from_str(&ui.text()).unwrap();
    assert_eq!(code, 0);
    assert!(j.as_array().unwrap().iter().any(|p| p["id"] == "SQLite.SQLite" && p["latest_version"] == "3.45.0"), "{j}");
    let ui = MemUi::default();
    assert_eq!(search(&e.paths, &e.src, args("zzzz", true), "pt-BR", &ui).await.unwrap(), 1);
    assert_eq!(ui.text(), "[]");
}

/// Uma busca por "firefox" trazia 30 traduções em ordem alfabética e deixava de fora a do usuário.
#[tokio::test]
async fn translations_are_folded_except_the_users() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    let langs = ["af", "ar", "de", "pt-PT", "pt-BR", "zh-TW"];
    let mut rows = vec![("Mozilla.Firefox".to_string(), "Mozilla Firefox (en-US)".to_string())];
    rows.extend(langs.iter().map(|l| (format!("Mozilla.Firefox.{l}"), format!("Mozilla Firefox ({l})"))));
    rows.push(("Outro.Firefoxer.de".into(), "Firefoxer (de)".into())); // sem o principal no catálogo
    for (i, (id, name)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES (?1,?2,?3,NULL,'162.0',zeroblob(32))",
            rusqlite::params![700 + i as i64, id, name],
        )
        .unwrap();
    }
    drop(conn);
    manage(&e, &["Mozilla.Firefox.zh-TW"]);
    let run = async |a: SearchArgs, locale: &str| {
        let ui = MemUi::default();
        search(&e.paths, &e.src, a, locale, &ui).await.unwrap();
        ui.text()
    };
    let ids = |t: &str| t.lines().filter(|l| !l.starts_with("::")).map(|l| l.split(' ').next().unwrap().to_string()).collect::<Vec<_>>();

    let t = run(args("firefox", false), "pt-BR").await;
    assert_eq!(ids(&t)[..3], ["Mozilla.Firefox", "Mozilla.Firefox.pt-BR", "Mozilla.Firefox.pt-PT"], "{t}");
    assert!(t.contains("Mozilla.Firefox.zh-TW") && t.contains("Outro.Firefoxer.de"), "{t}");
    assert!(!t.contains("Firefox.af") && t.ends_with(":: mais 3 pacotes para outros idiomas; --all mostra"), "{t}");

    assert!(run(args("firefox de", false), "pt-BR").await.contains("Mozilla.Firefox.de"));
    let all = run(SearchArgs { all: true, ..args("firefox", false) }, "pt-BR").await;
    assert_eq!(ids(&all).len(), rows.len(), "{all}");
    assert_eq!(ids(&run(args("firefox", false), "").await).len(), rows.len());
    let json: serde_json::Value = serde_json::from_str(&run(args("firefox", true), "pt-BR").await).unwrap();
    assert_eq!(json.as_array().unwrap().len(), rows.len());
}
