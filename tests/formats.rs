//! Os formatos que scripts e arquivos de quem já usa dependem (docs/scripts.md). Um teste que falha
//! aqui quer dizer que a mudança quebra alguém: acrescentar um campo pode; renomear ou tirar, não.

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::collections::{BTreeMap, BTreeSet};

use fake::{FakeSys, MemUi, env, go, mount, portable_zip, sqlite};
use serde_json::Value;
use ulpio::commands::info::info;
use ulpio::commands::list::{list, outdated};
use ulpio::commands::search::{SearchArgs, search};
use ulpio::config::{Config, UpdateScope};
use ulpio::lang::Lang;
use ulpio::resolve::NeverChooser;
use ulpio::state::{AliasDb, PackageDb};

const DOCS: [&str; 2] = [include_str!("../docs/scripts.md"), include_str!("../docs/scripts.en.md")];

const ROW: &[(&str, &str)] = &[
    ("found", "bool"),
    ("id", "string"),
    ("installed_version", "string?"),
    ("latest_version", "string?"),
    ("managed", "bool"),
    ("name", "string?"),
    ("outdated", "bool"),
    ("pinned", "bool"),
    ("source", "string?"),
];
const INFO: &[(&str, &str)] = &[
    ("description", "string?"),
    ("found", "bool"),
    ("homepage", "string?"),
    ("id", "string"),
    ("installed_version", "string?"),
    ("latest_version", "string"),
    ("license", "string?"),
    ("managed", "bool"),
    ("name", "string"),
    ("pinned", "bool"),
    ("publisher", "string?"),
    ("release_notes_url", "string?"),
    ("source", "string"),
];
const SEARCH: &[(&str, &str)] =
    &[("id", "string"), ("latest_version", "string"), ("managed", "bool"), ("name", "string"), ("source", "string")];
const HISTORY: &[(&str, &str)] =
    &[("action", "string"), ("from", "string?"), ("id", "string"), ("time", "string"), ("to", "string?")];

/// `v` tem exatamente estes campos, com estes tipos (`?` = pode ser null), e os dois guias citam todos.
fn check(v: &Value, fields: &[(&str, &str)]) {
    let o = v.as_object().unwrap_or_else(|| panic!("não é um objeto: {v}"));
    let (have, want): (BTreeSet<_>, BTreeSet<_>) = (o.keys().map(String::as_str).collect(), fields.iter().map(|f| f.0).collect());
    assert_eq!(have, want);
    for (name, kind) in fields {
        let v = &o[*name];
        let ok = match kind.trim_end_matches('?') {
            "bool" => v.is_boolean(),
            _ => v.is_string(),
        };
        assert!(ok || (kind.ends_with('?') && v.is_null()), "{name}: {v} não é {kind}");
        for doc in DOCS {
            assert!(doc.contains(&format!("`{name}`")), "`{name}` falta no guia");
        }
    }
}

fn json(ui: &MemUi) -> Value {
    serde_json::from_str(&ui.text()).unwrap_or_else(|e| panic!("{e}: {}", ui.text()))
}

const PACKAGES: &str = r#"[[package]]
id = "GoLang.Go"
source = "winget"
alias = "go"
pinned = true
auto_pinned = false

[[package]]
id = "SQLite.SQLite"
source = "winget"
pinned = false
auto_pinned = false
"#;

#[tokio::test]
async fn json_fields_and_types() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    mount(&e, &go()).await;
    std::fs::write(e.paths.packages_file(), PACKAGES).unwrap();
    let mut sys = FakeSys::new(false);
    sys.installed = vec![ulpio::installed::ArpEntry {
        key_name: "Ulpio_SQLite.SQLite".into(),
        display_name: "SQLite".into(),
        display_version: Some("3.40.0".into()),
        publisher: None,
        install_location: None,
        display_icon: None,
        scope: ulpio::catalog::manifest::Scope::User,
        ulpio_id: Some("SQLite.SQLite".into()),
        msi: false,
        wow32: false,
        msix: None,
        uninstall: Default::default(),
    }];

    let ui = MemUi::default();
    assert_eq!(list(&e.paths, &e.src, true, &ui, &sys).await.unwrap(), 0);
    let j = json(&ui);
    assert_eq!(j.as_array().unwrap().len(), 2);
    j.as_array().unwrap().iter().for_each(|r| check(r, ROW));

    let ui = MemUi::default();
    assert_eq!(outdated(&e.paths, &e.src, true, &ui, &sys).await.unwrap(), 0, "ter atualização não é falha");
    let j = json(&ui);
    assert_eq!(j.as_array().unwrap().len(), 1);
    check(&j[0], ROW);

    let args = |t: &str| SearchArgs { terms: vec![t.into()], json: true, ..Default::default() };
    let ui = MemUi::default();
    assert_eq!(search(&e.paths, &e.src, args("sqlite"), "pt-BR", &ui).await.unwrap(), 0);
    check(&json(&ui)[0], SEARCH);

    for id in ["SQLite.SQLite", "GoLang.Go"] {
        let ui = MemUi::default();
        assert_eq!(info(&e.paths, &e.src, id, false, true, &NeverChooser, &ui, &sys).await.unwrap(), 0);
        check(&json(&ui), INFO);
    }
    let ui = MemUi::default();
    info(&e.paths, &e.src, "SQLite.SQLite", true, true, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(json(&ui), serde_json::json!(["3.45.0"]));
}

/// O motivo de uma falha vai para o stderr: quem lê o stdout nunca recebe texto no lugar do JSON.
#[tokio::test]
async fn info_json_never_prints_the_reason_on_stdout() {
    let e = env().await;
    mount(&e, &go()).await;
    for versions in [false, true] {
        let ui = MemUi::default();
        let err = info(&e.paths, &e.src, "Nao.Existe", versions, true, &NeverChooser, &ui, &FakeSys::new(false)).await.unwrap_err();
        assert!(err.to_string().contains("Nao.Existe: não encontrado"), "{err}");
        assert_eq!(ui.text(), "");
    }
}

#[test]
fn history_fields_and_types() {
    let d = tempfile::tempdir().unwrap();
    let p = ulpio::paths::Paths::with_root(d.path().to_path_buf());
    use ulpio::history::{Action, record};
    record(&p, &MemUi::default(), Action::Install, "A.B", None, Some("1.0"));
    record(&p, &MemUi::default(), Action::Update, "A.B", Some("1.0"), Some("2.0"));
    record(&p, &MemUi::default(), Action::Remove, "A.B", Some("2.0"), None);
    let ui = MemUi::default();
    ulpio::commands::history::history(&p, None, 30, true, &ui).unwrap();
    let j = json(&ui);
    j.as_array().unwrap().iter().for_each(|r| check(r, HISTORY));
    let actions: Vec<_> = j.as_array().unwrap().iter().map(|r| r["action"].as_str().unwrap()).collect();
    assert_eq!(actions, ["remove", "update", "install"]);
}

/// Arquivos como a v0.4.1 os gravava, e o que uma versão futura pode acrescentar.
#[test]
fn files_of_older_and_newer_versions_are_read() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("f.toml");
    let cfg = |text: &str| {
        std::fs::write(&f, text).unwrap();
        Config::load(&f).unwrap()
    };
    assert_eq!(cfg(""), Config::default());
    let old = cfg("update_scope = \"all\"\nfirst_run_asked = true\n");
    assert_eq!((old.update_scope, old.first_run_asked, old.language), (UpdateScope::All, true, None));
    let full = cfg("update_scope = \"ulpio\"\nfirst_run_asked = true\nsync_path = 'C:\\x\\l.toml'\ndownloads = 4\nlanguage = \"en\"\nhold = [\"A.B\"]\ncampo_novo = 1\n");
    assert_eq!((full.downloads, full.language, full.hold.len()), (Some(4), Some(Lang::En), 1));
    assert_eq!(full.sync_path.unwrap().to_str(), Some(r"C:\x\l.toml"));

    std::fs::write(&f, format!("{PACKAGES}campo_novo = \"x\"\n")).unwrap();
    let db = PackageDb::load(&f).unwrap();
    assert!(db.get("golang.go").unwrap().pinned);
    assert_eq!(db.packages.len(), 2);

    std::fs::write(&f, "[aliases]\ngo = \"GoLang.Go\"\n").unwrap();
    assert_eq!(AliasDb::load(&f).unwrap().get("GO"), Some("GoLang.Go"));

    let exported = ulpio::sync::parse(&format!("# comentário\nformat = 1\ncampo_novo = 1\n\n{}", PACKAGES.replace("alias = \"go\"\n", ""))).unwrap();
    assert_eq!(exported.packages.len(), 2);
    let minimal = ulpio::sync::parse("format = 1\n[[package]]\nid = \"A.B\"\nsource = \"winget\"\n").unwrap();
    assert!(!minimal.packages[0].pinned);
}

/// Nomes de comandos e opções: acrescentar pode; o que está aqui não some nem muda de nome.
#[test]
fn commands_and_options_keep_their_names() {
    const KEPT: &[(&str, &[&str])] = &[
        ("", &["dry-run", "ignore-hash", "yes"]),
        ("adopt", &["dry-run", "yes"]),
        ("clean", &["dry-run"]),
        ("completions", &[]),
        ("config", &[]),
        ("doctor", &[]),
        ("export", &[]),
        ("forget", &[]),
        ("history", &["json", "limit"]),
        ("info", &["json", "versions"]),
        ("install", &["dry-run", "force", "ignore-hash", "yes"]),
        ("list", &["json"]),
        ("outdated", &["json"]),
        ("pin", &[]),
        ("remove", &["dry-run", "yes"]),
        ("repair", &["dry-run", "force", "yes"]),
        ("restore", &["dry-run", "ignore-hash", "yes"]),
        ("search", &["all", "json"]),
        ("tap", &[]),
        ("tap add", &["yes"]),
        ("tap check", &[]),
        ("tap remove", &[]),
        ("unpin", &[]),
        ("update", &["dry-run", "ignore-hash", "yes"]),
    ];
    fn walk(c: &clap::Command, name: &str, out: &mut BTreeMap<String, BTreeSet<String>>) {
        out.insert(name.into(), c.get_arguments().filter_map(|a| a.get_long()).map(String::from).collect());
        for s in c.get_subcommands() {
            walk(s, format!("{name} {}", s.get_name()).trim(), out);
        }
    }
    let mut have = BTreeMap::new();
    walk(&ulpio::cli::visible(), "", &mut have);
    for (name, options) in KEPT {
        let o = have.get(*name).unwrap_or_else(|| panic!("o comando '{name}' sumiu"));
        for opt in *options {
            assert!(o.contains(*opt), "'{name}' perdeu --{opt}");
        }
    }
    let known: BTreeSet<_> = KEPT.iter().map(|k| k.0.to_string()).collect();
    let new: Vec<_> = have.keys().filter(|k| !known.contains(*k)).collect();
    assert!(new.is_empty(), "comando novo: acrescente aqui e no README: {new:?}");
}
