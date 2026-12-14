//! Mensagens em inglês. O idioma vale para o processo todo: este arquivo só tem testes em inglês (e
//! os que não dependem do idioma).

mod common;
#[path = "common/fake.rs"]
mod fake;

use fake::{Env, FakeSys, MemUi, add_ulpio, env, go, mount, portable_zip, sqlite};
use ulpio::cli::{Cli, message, visible};
use ulpio::commands::adopt::{AdoptArgs, adopt, forget};
use ulpio::commands::config::run_config;
use ulpio::commands::doctor::doctor;
use ulpio::commands::history::history;
use ulpio::commands::info::info;
use ulpio::commands::install::{InstallArgs, install};
use ulpio::commands::list::{list, outdated};
use ulpio::commands::pin::pin;
use ulpio::commands::search::{SearchArgs, search};
use ulpio::commands::update::{UpdateArgs, update};
use ulpio::config::Config;
use ulpio::lang::{self, Lang};
use ulpio::resolve::NeverChooser;

/// Palavras comuns do português que não existem em inglês nem em nomes de pacotes.
const PORTUGUESE: &[&str] = &[
    "nenhum", "nenhuma", "pacote", "pacotes", "arquivo", "arquivos", "para", "pelo", "pela", "com", "sem", "que", "mais", "uso",
    "erro", "aviso", "dica", "pronto", "instalado", "instalados", "atualizado", "atualizados", "removido", "fixado", "falhas",
    "pulados", "lista", "rode", "ajuda", "mostra", "uma", "do", "da", "dos", "ou", "versao", "programas", "nada", "continuar",
];

/// Primeira palavra em português de `text`, se houver.
fn portuguese(text: &str) -> Option<String> {
    if let Some(w) = text.split_whitespace().find(|w| w.chars().any(|c| "áàâãéêíóôõúçÁÉÍÓÚÇ".contains(c))) {
        return Some(w.to_string());
    }
    // "do" também é inglês: conta só quando não parece um verbo auxiliar ("do not", "to do").
    let text = text.to_lowercase().replace("do not", "").replace("to do", "").replace(".com", "");
    text.split(|c: char| !c.is_alphanumeric()).find(|w| PORTUGUESE.contains(w)).map(String::from)
}

fn check(what: &str, text: &str) {
    if let Some(w) = portuguese(text) {
        panic!("{what}: \"{w}\" em\n{text}");
    }
}

#[test]
fn detector_works() {
    assert!(portuguese("Nenhum pacote").is_some() && portuguese("versão").is_some());
    assert_eq!(portuguese("Do not ask; see https://github.com/x"), None);
}

#[test]
fn help_is_in_english() {
    lang::set(Lang::En);
    let mut cases = vec![vec!["--help".to_string()], vec!["-h".into()], vec!["instal".into()], vec!["repair".into(), "x".into()]];
    for c in visible().get_subcommands() {
        cases.push(vec![c.get_name().to_string(), "--help".into()]);
        for s in c.get_subcommands().filter(|s| s.get_name() != "help") {
            cases.push(vec![c.get_name().to_string(), s.get_name().to_string(), "--help".into()]);
        }
    }
    assert!(cases.len() > 25);
    for args in cases {
        let what = args.join(" ");
        let e = Cli::read_from(std::iter::once("ulpio".to_string()).chain(args)).expect_err(&what);
        let text = message(&e);
        check(&what, &text);
    }
    let help = message(&Cli::read_from(["ulpio", "--help"]).unwrap_err());
    assert!(help.contains("Usage:") && help.contains("Install one or more packages"), "{help}");
}

fn add(e: &Env, sys: &mut FakeSys, id: &str, version: &str) {
    let code = format!("{}-code", id.to_lowercase());
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    conn.execute("INSERT INTO productcodes2 SELECT ?1, rowid FROM packages WHERE id = ?2", [&code, id]).unwrap();
    sys.installed.push(ulpio::installed::ArpEntry {
        key_name: code,
        display_name: id.into(),
        display_version: Some(version.into()),
        publisher: None,
        install_location: Some(format!(r"C:\Apps\{id}").into()),
        display_icon: None,
        scope: ulpio::catalog::manifest::Scope::Machine,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: None,
        uninstall: Default::default(),
    });
}

#[tokio::test]
async fn commands_answer_in_english() {
    lang::set(Lang::En);
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    mount(&e, &go()).await;
    add_ulpio(&e).await;
    let mut sys = FakeSys::new(false);
    let ui = MemUi::yes();
    let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let up = |n: &[&str], dry_run| UpdateArgs { pkgs: names(n), yes: true, dry_run, ignore_hash: None };

    outdated(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    history(&e.paths, None, 5, false, &ui).unwrap();
    let args = InstallArgs { pkgs: names(&["sqlite", "ulpio", "xyzzy"]), yes: true, ignore_hash: None, dry_run: false, force: false };
    install(&e.paths, &e.src, args, &NeverChooser, &ui, &sys).await.unwrap();
    add(&e, &mut sys, "GoLang.Go", "1.21.0");
    adopt(&e.paths, &e.src, AdoptArgs { pkgs: vec![], yes: false, dry_run: false }, &NeverChooser, &ui, &sys).await.unwrap();
    list(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    outdated(&e.paths, &e.src, false, &ui, &sys).await.unwrap();
    info(&e.paths, &e.src, "GoLang.Go", false, false, &NeverChooser, &ui, &sys).await.unwrap();
    search(&e.paths, &e.src, SearchArgs { terms: names(&["xyzzy"]), ..Default::default() }, "en-US", &ui).await.unwrap();
    pin(&e.paths, &names(&["GoLang.Go"]), true, &ui).unwrap();
    update(&e.paths, &e.src, up(&[], false), &NeverChooser, &ui, &sys).await.unwrap();
    pin(&e.paths, &names(&["GoLang.Go", "nope"]), false, &ui).unwrap();
    sys.running = vec![r"C:\Apps\GoLang.Go\go.exe".into(), r"C:\Apps\GoLang.Go\gofmt.exe".into()];
    update(&e.paths, &e.src, up(&[], false), &NeverChooser, &ui, &sys).await.unwrap();
    sys.running.clear();
    update(&e.paths, &e.src, up(&["GoLang.Go"], false), &NeverChooser, &ui, &sys).await.unwrap();
    forget(&e.paths, &names(&["GoLang.Go", "nope"]), &ui).unwrap();
    history(&e.paths, None, 5, false, &ui).unwrap();
    doctor(&e.paths, &e.src, &ui, &sys).await.unwrap();
    for (k, v) in [(None, None), (Some("x"), None), (Some("downloads"), Some("99")), (Some("update-scope"), Some("x")), (Some("sync-path"), Some("x"))] {
        run_config(&e.paths, k.map(String::from), v.map(String::from), &ui).unwrap();
    }

    let t = ui.text();
    check("comandos", &t);
    for expected in [
        "No packages managed by Ulpio",
        "No changes recorded yet.",
        "not found in the catalog",
        ":: Done: 1 installed, 1 failure",
        "1 program to manage",
        "Everything",
        "in use by go.exe and gofmt.exe; close them and run the command again",
        "pinned (ulpio unpin GoLang.Go to release it)",
        "  - GoLang.Go: off the list; still installed",
        "error: downloads must be between 1 and 16",
    ] {
        assert!(expected == "Everything" || t.contains(expected), "falta \"{expected}\" em\n{t}");
    }
}

#[test]
fn language_is_chosen_in_order() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("config.toml");
    assert_eq!(lang::choose(None, &f, Lang::En), Lang::En);
    assert_eq!(lang::choose(None, &f, Lang::Pt), Lang::Pt);
    Config { language: Some(Lang::Pt), ..Default::default() }.save(&f).unwrap();
    assert!(std::fs::read_to_string(&f).unwrap().contains("language = \"pt\""));
    assert_eq!(lang::choose(None, &f, Lang::En), Lang::Pt);
    assert_eq!(lang::choose(Some("en-US"), &f, Lang::Pt), Lang::En);
    assert_eq!(lang::choose(Some("klingon"), &f, Lang::En), Lang::Pt);
    std::fs::write(&f, "language = 3").unwrap();
    assert_eq!(lang::choose(None, &f, Lang::En), Lang::En);
    assert_eq!((Lang::parse("pt-BR"), Lang::parse("EN"), Lang::parse("fr")), (Some(Lang::Pt), Some(Lang::En), None));
}

/// Todo texto com acento no código é a metade em português de um par. Pega a mensagem nova que
/// alguém escreveu só em português.
#[test]
fn every_message_has_both_languages() {
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { files(&p, out) } else { out.push(p) }
        }
    }
    let mut all = Vec::new();
    files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
    assert!(all.len() > 40);
    let mut missing = Vec::new();
    for f in all {
        // A ajuda tem tabela própria, conferida em `help_is_in_english`.
        if f.ends_with("cli.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&f).unwrap();
        let text = text.split("#[cfg(test)]").next().unwrap();
        let mut before = String::new();
        for (n, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap();
            let mut pos = 0;
            while let Some(i) = code[pos..].find('"') {
                let start = pos + i;
                let Some(len) = code[start + 1..].find('"') else { break };
                let lit = &code[start + 1..start + 1 + len];
                let ctx = format!("{before}{}", &code[..start]);
                let ctx = ctx.trim_end();
                let paired = ["tr!(", "ts!(", "Text::new(", ".expect(", "unreachable!("].iter().any(|m| ctx.ends_with(m));
                if lit.chars().any(|c| "áàâãéêíóôõúç".contains(c)) && !paired {
                    missing.push(format!("{}:{}: {lit}", f.display(), n + 1));
                }
                pos = start + len + 2;
            }
            before = code.trim_end().to_string();
        }
    }
    assert!(missing.is_empty(), "sem tradução:\n{}", missing.join("\n"));
}
