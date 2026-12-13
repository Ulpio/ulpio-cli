//! `ulpio history`: ordem, filtro, limite e linhas estragadas.

#[allow(dead_code)]
#[path = "common/mod.rs"]
mod common;
#[allow(dead_code)]
#[path = "common/fake.rs"]
mod fake;

use fake::MemUi;
use ulpio::commands::history::history;
use ulpio::history::{Action, load, record};
use ulpio::paths::Paths;

fn show(p: &Paths, pkg: Option<&str>, limit: usize, json: bool) -> (i32, String) {
    let ui = MemUi::default();
    let code = history(p, pkg, limit, json, &ui).unwrap();
    (code, ui.text())
}

fn seeded() -> (tempfile::TempDir, Paths) {
    let d = tempfile::tempdir().unwrap();
    let p = Paths::with_root(d.path().to_path_buf());
    std::fs::write(
        p.history_file(),
        concat!(
            r#"{"time":"2026-12-10T09:00:01","action":"install","id":"jqlang.jq","from":null,"to":"1.7.1"}"#, "\n",
            r#"{"time":"2026-12-11T22:30:59","action":"update","id":"jqlang.jq","from":"1.7.1","to":"1.8.1"}"#, "\n",
            r#"{"time":"2026-12-11T22:3"#, "\n",
            r#"{"time":"2026-12-12T08:00:00","action":"remove","id":"Git.Git","from":"2.56.0","to":null}"#, "\n",
        ),
    )
    .unwrap();
    (d, p)
}

#[test]
fn newest_first_and_broken_line_ignored() {
    let (_d, p) = seeded();
    let (code, t) = show(&p, None, 30, false);
    assert_eq!(code, 0);
    assert_eq!(
        t.lines().collect::<Vec<_>>(),
        [
            "2026-12-12 08:00  removido    Git.Git    2.56.0",
            "2026-12-11 22:30  atualizado  jqlang.jq  1.7.1 → 1.8.1",
            "2026-12-10 09:00  instalado   jqlang.jq  1.7.1",
        ]
    );
}

#[test]
fn filter_limit_and_json() {
    let (_d, p) = seeded();
    let (_, t) = show(&p, Some("JQ"), 1, false);
    assert!(t.contains("1.8.1") && !t.contains("Git.Git"), "{t}");
    assert!(t.contains(":: mostrando 1 de 2; use -n para ver mais"), "{t}");
    assert_eq!(show(&p, Some("vlc"), 30, false), (1, "Nada registrado para 'vlc'".to_string()));
    let j: serde_json::Value = serde_json::from_str(&show(&p, None, 30, true).1).unwrap();
    assert_eq!((j.as_array().unwrap().len(), &j[0]["action"]), (3, &"remove".into()));
}

#[test]
fn empty_then_recorded() {
    let d = tempfile::tempdir().unwrap();
    let p = Paths::with_root(d.path().to_path_buf());
    assert_eq!(show(&p, None, 30, false), (0, "Nenhuma alteração registrada ainda.".to_string()));
    record(&p, &MemUi::default(), Action::Install, "Git.Git", None, Some("2.56.1"));
    let h = load(&p).unwrap();
    assert_eq!(h[0].to.as_deref(), Some("2.56.1"));
    let t = &h[0].time;
    assert!(t.len() == 19 && t.starts_with("20") && t.as_bytes()[10] == b'T', "{t}");
}
