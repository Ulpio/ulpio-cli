//! Taps: adicionar, instalar, atualizar e as regras de confiança (o winget tem prioridade, nada
//! muda de fonte sozinho, nada entra sem confirmação).

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::io::Write;

use fake::{Env, FakeSys, MemUi, env, portable_zip};
use sha2::{Digest, Sha256};
use ulpio::catalog::index::Catalog;
use ulpio::catalog::manifest::Scope;
use ulpio::commands::info::info;
use ulpio::commands::install::{InstallArgs, install};
use ulpio::commands::restore::{RestoreArgs, restore};
use ulpio::commands::search::search;
use ulpio::commands::tap::{TapCommand, tap};
use ulpio::commands::update::{UpdateArgs, update};
use ulpio::config::{Config, UpdateScope};
use ulpio::installed::ArpEntry;
use ulpio::resolve::NeverChooser;
use ulpio::state::PackageDb;
use ulpio::taps::{self, parse_recipe};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const TAP: &str = "fulano/apps";
const ID: &str = "Fulano.Ferramenta";

fn recipe(e: &Env, id: &str, version: &str, extra: &str) -> String {
    format!(
        "PackageIdentifier: {id}\nPackageVersion: {version}\nPackageName: Ferramenta\nPublisher: Fulano\nMoniker: ferr\n\
         Tags:\n- martelo\nManifestType: singleton\nInstallerType: zip\nNestedInstallerType: portable\n\
         NestedInstallerFiles:\n- RelativeFilePath: sqlite3.exe\n  PortableCommandAlias: ferr\n{extra}\
         Installers:\n- Architecture: neutral\n  InstallerUrl: {}/dl/ferr.zip\n  InstallerSha256: {}\n",
        e.srv.uri(),
        hex::encode(Sha256::digest(portable_zip()))
    )
}

/// Publica a tap com estes arquivos, no formato do zip do GitHub. Devolve o endereço.
async fn publish(e: &Env, file: &str, recipes: &[(&str, String)]) -> String {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file("apps-main/README.md", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"# tap").unwrap();
    for (name, yaml) in recipes {
        z.start_file(format!("apps-main/packages/{name}.yaml"), zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(yaml.as_bytes()).unwrap();
    }
    let body = z.finish().unwrap().into_inner();
    Mock::given(method("GET")).and(path(format!("/{file}"))).respond_with(ResponseTemplate::new(200).set_body_bytes(body)).mount(&e.srv).await;
    Mock::given(method("GET"))
        .and(path("/dl/ferr.zip"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(portable_zip()))
        .mount(&e.srv)
        .await;
    format!("{}/{file}", e.srv.uri())
}

async fn add(e: &Env, name: &str, url: &str) {
    let ui = MemUi::default();
    let cmd = TapCommand::Add { name: name.into(), url: Some(url.into()), yes: true };
    assert_eq!(tap(&e.paths, Some(cmd), &ui).await.unwrap(), 0, "{}", ui.text());
}

fn install_args(pkg: &str) -> InstallArgs {
    InstallArgs { pkgs: vec![pkg.into()], yes: true, dry_run: false, ignore_hash: None, force: false }
}

fn update_args() -> UpdateArgs {
    UpdateArgs { pkgs: Vec::new(), yes: true, dry_run: false, ignore_hash: None }
}

fn installed(id: &str, version: &str) -> ArpEntry {
    ArpEntry {
        key_name: format!("Ulpio_{id}"),
        display_name: "Ferramenta".into(),
        display_version: Some(version.into()),
        publisher: Some("Fulano".into()),
        install_location: None,
        display_icon: None,
        scope: Scope::User,
        ulpio_id: Some(id.into()),
        msi: false,
        wow32: false,
        msix: None,
        uninstall: Default::default(),
    }
}

#[tokio::test]
async fn install_search_and_info_from_a_tap() {
    let e = env().await;
    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "1.0", "")), ("b", recipe(&e, ID, "1.10", ""))]).await;
    add(&e, TAP, &url).await;

    let ui = MemUi::default();
    search(&e.paths, &e.src, &["martelo".into()], false, &ui).await.unwrap();
    assert_eq!(ui.text(), format!("{ID}  1.10  Ferramenta [{TAP}]"));

    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, install_args("ferr"), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains(&format!("ferr → {ID} (1.10) [user] (tap {TAP})")), "{t}");
    assert_eq!(std::fs::read(e.paths.bin_dir().join("ferr.exe")).unwrap(), b"MZ fake portable");
    assert_eq!(PackageDb::load(&e.paths.packages_file()).unwrap().get(ID).unwrap().source, TAP);

    let ui = MemUi::default();
    info(&e.paths, &e.src, ID, false, false, &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains(&format!("Fonte: {TAP}")), "{}", ui.text());
    let ui = MemUi::default();
    info(&e.paths, &e.src, ID, true, false, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(ui.text(), "1.10\n1.0");
}

#[tokio::test]
async fn update_follows_the_tap() {
    let e = env().await;
    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "2.0", ""))]).await;
    add(&e, TAP, &url).await;
    install(&e.paths, &e.src, install_args(ID), &NeverChooser, &MemUi::yes(), &FakeSys::new(false)).await.unwrap();
    let mut sys = FakeSys::new(false);
    sys.installed = vec![installed(ID, "1.0")];
    let ui = MemUi::yes();
    let code = update(&e.paths, &e.src, update_args(), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains(&format!("{ID}  1.0 → 2.0 [user] (tap {TAP})")), "{}", ui.text());
}

#[tokio::test]
async fn nothing_is_added_without_a_yes() {
    let e = env().await;
    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "1.0", ""))]).await;
    let cmd = || TapCommand::Add { name: TAP.into(), url: Some(url.clone()), yes: false };
    let ui = MemUi::default(); // responde "não"
    assert_eq!(tap(&e.paths, Some(cmd()), &ui).await.unwrap(), 1);
    assert!(ui.text().contains(ID) && ui.text().contains("Cancelado."), "{}", ui.text());
    assert!(taps::load_dir(&e.paths.taps_dir()).is_empty());
    for bad in ["fulano", "../x", "a/b/c", "a/..", "fulano/ap ps"] {
        let cmd = TapCommand::Add { name: bad.into(), url: Some(url.clone()), yes: true };
        assert_eq!(tap(&e.paths, Some(cmd), &MemUi::yes()).await.unwrap(), 1, "{bad}");
    }
    let http = TapCommand::Add { name: TAP.into(), url: Some("http://exemplo.com/t.zip".into()), yes: true };
    let ui = MemUi::yes();
    assert_eq!(tap(&e.paths, Some(http), &ui).await.unwrap(), 1);
    assert!(ui.text().contains("precisa ser https"), "{}", ui.text());
}

/// Uma tap não pode se passar por um pacote do winget, nem pelo ID, nem pelo moniker.
#[tokio::test]
async fn winget_has_priority() {
    let e = env().await;
    fake::mount(&e, &fake::sqlite(portable_zip())).await;
    let fake_sqlite = recipe(&e, "SQLite.SQLite", "99.0", "");
    let moniker = recipe(&e, "Fulano.Go", "99.0", "").replace("Moniker: ferr", "Moniker: go");
    let url = publish(&e, "t.zip", &[("a", fake_sqlite), ("b", moniker)]).await;
    add(&e, TAP, &url).await;
    let cat = Catalog::open(&e.paths.index_db()).unwrap();
    let p = cat.find_by_id("SQLite.SQLite").unwrap().unwrap();
    assert_eq!((p.latest_version.as_str(), p.tap), ("3.45.0", None));
    let winget_go = cat.find_by_moniker("go").unwrap();
    assert!(!winget_go.is_empty() && winget_go.iter().all(|p| p.tap.is_none()), "{winget_go:?}");
}

/// Entre taps com o mesmo ID, vale a adicionada primeiro, mesmo que a outra venha antes no alfabeto.
#[tokio::test]
async fn first_tap_wins() {
    let e = env().await;
    let a = publish(&e, "t1.zip", &[("a", recipe(&e, ID, "1.0", ""))]).await;
    let b = publish(&e, "t2.zip", &[("a", recipe(&e, ID, "9.0", ""))]).await;
    add(&e, "zeta/apps", &a).await;
    add(&e, "alfa/apps", &b).await;
    let p = Catalog::open(&e.paths.index_db()).unwrap().find_by_id(ID).unwrap().unwrap();
    assert_eq!((p.latest_version.as_str(), p.source()), ("1.0", "zeta/apps"));
}

/// O pacote foi instalado do winget e saiu de lá; uma tap com o mesmo ID não o assume sozinha.
#[tokio::test]
async fn managed_package_does_not_change_source_by_itself() {
    let e = env().await;
    let mut db = PackageDb::default();
    db.upsert(ulpio::state::ManagedPackage { id: ID.into(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    db.save(&e.paths.packages_file()).unwrap();
    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "2.0", ""))]).await;
    add(&e, TAP, &url).await;
    let mut sys = FakeSys::new(false);
    sys.installed = vec![installed(ID, "1.0")];
    let ui = MemUi::yes();
    update(&e.paths, &e.src, update_args(), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains("instalado de winget, mas agora vem de fulano/apps"), "{}", ui.text());
    assert!(!ui.text().contains("atualizados"), "{}", ui.text());

    // A troca explícita é aceita.
    let args = InstallArgs { force: true, ..install_args(ID) };
    install(&e.paths, &e.src, args, &NeverChooser, &MemUi::yes(), &sys).await.unwrap();
    assert_eq!(PackageDb::load(&e.paths.packages_file()).unwrap().get(ID).unwrap().source, TAP);
}

/// Com `update-scope all`, um app que o Ulpio não gerencia não é atualizado por uma tap.
#[tokio::test]
async fn unmanaged_apps_are_never_updated_from_a_tap() {
    let e = env().await;
    Config { update_scope: UpdateScope::All, first_run_asked: true, ..Default::default() }.save(&e.paths.config_file()).unwrap();
    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "2.0", ""))]).await;
    add(&e, TAP, &url).await;
    let mut sys = FakeSys::new(false);
    sys.installed = vec![ArpEntry { ulpio_id: None, key_name: "Ferramenta_x".into(), ..installed(ID, "1.0") }];
    let ui = MemUi::yes();
    update(&e.paths, &e.src, update_args(), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains(":: Nada para atualizar"), "{}", ui.text());
}

#[tokio::test]
async fn restore_never_adds_a_tap() {
    let e = env().await;
    let list = e.paths.root.join("lista.toml");
    std::fs::write(&list, format!("format = 1\n[[package]]\nid = \"{ID}\"\nsource = \"{TAP}\"\n")).unwrap();
    let args = RestoreArgs { source: Some(list.display().to_string()), yes: true, dry_run: false, ignore_hash: None };
    let ui = MemUi::yes();
    let code = restore(&e.paths, &e.src, args.clone(), &ui, &FakeSys::new(false)).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("ulpio tap add fulano/apps"), "{}", ui.text());

    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "2.0", ""))]).await;
    add(&e, TAP, &url).await;
    let ui = MemUi::yes();
    assert_eq!(restore(&e.paths, &e.src, args, &ui, &FakeSys::new(false)).await.unwrap(), 0, "{}", ui.text());
    assert_eq!(PackageDb::load(&e.paths.packages_file()).unwrap().get(ID).unwrap().source, TAP);
}

#[tokio::test]
async fn removing_a_tap_keeps_the_apps_and_warns() {
    let e = env().await;
    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "2.0", ""))]).await;
    add(&e, TAP, &url).await;
    install(&e.paths, &e.src, install_args(ID), &NeverChooser, &MemUi::yes(), &FakeSys::new(false)).await.unwrap();
    let ui = MemUi::default();
    assert_eq!(tap(&e.paths, Some(TapCommand::Remove { name: TAP.into() }), &ui).await.unwrap(), 0);
    assert!(ui.text().contains(&format!("sem receber atualizações: {ID}")), "{}", ui.text());
    assert!(e.paths.bin_dir().join("ferr.exe").exists());
    assert_eq!(tap(&e.paths, Some(TapCommand::Remove { name: TAP.into() }), &MemUi::default()).await.unwrap(), 1);
}

/// Sem rede, a cópia local da tap continua valendo.
#[tokio::test]
async fn refresh_failure_keeps_the_local_copy() {
    let e = env().await;
    let url = publish(&e, "t.zip", &[("a", recipe(&e, ID, "2.0", ""))]).await;
    add(&e, TAP, &url).await;
    let mut t = taps::load(&e.paths, TAP).unwrap();
    t.url = format!("{}/sumiu.zip", e.srv.uri());
    taps::save(&e.paths, &t).unwrap();
    taps::refresh(&reqwest::Client::new(), &e.paths, std::time::Duration::ZERO).await;
    assert_eq!(taps::load(&e.paths, TAP).unwrap().recipes.len(), 1);

    t.url = publish(&e, "novo.zip", &[("a", recipe(&e, ID, "3.0", ""))]).await;
    taps::save(&e.paths, &t).unwrap();
    taps::refresh(&reqwest::Client::new(), &e.paths, std::time::Duration::ZERO).await;
    assert_eq!(taps::load(&e.paths, TAP).unwrap().recipes[0].version, "3.0");
}

#[tokio::test]
async fn bad_recipes_are_explained() {
    let e = env().await;
    let good = recipe(&e, ID, "1.0", "");
    let cases = [
        (good.replace("http://127.0.0.1", "http://exemplo.com"), "precisa ser https"),
        (good.replace(ID, "../evil"), "PackageIdentifier inválido"),
        (good.replace(ID, "SemPonto"), "PackageIdentifier inválido"),
        (good.replace("PackageVersion: 1.0", "PackageVersion: ../1"), "PackageVersion inválido"),
        (good.replace("PackageName: Ferramenta\n", ""), "falta PackageName"),
        (good.replace("singleton", "installer"), "singleton"),
        (good.replace("InstallerSha256: ", "InstallerSha256: zz"), "nenhum instalador utilizável"),
        (good.replace("InstallerType: zip\nNestedInstallerType: portable", "InstallerType: pwa"), "nenhum instalador suportado"),
    ];
    for (yaml, why) in cases {
        let err = format!("{:#}", parse_recipe(&yaml).expect_err(&yaml));
        assert!(err.contains(why), "{err} / {why}");
    }
    // Uma receita ruim não derruba a tap; o check aponta o arquivo e sai com 1.
    let url = publish(&e, "t.zip", &[("boa", good.clone()), ("ruim", "isto: [não".into())]).await;
    add(&e, TAP, &url).await;
    assert_eq!(taps::load(&e.paths, TAP).unwrap().ids(), [ID]);
    let dir = e.paths.root.join("minha-tap");
    std::fs::create_dir_all(dir.join("packages/f")).unwrap();
    std::fs::write(dir.join("packages/f/boa.yaml"), &good).unwrap();
    let check = || Some(TapCommand::Check { dir: dir.clone() });
    assert_eq!(tap(&e.paths, check(), &MemUi::default()).await.unwrap(), 0);
    std::fs::write(dir.join("packages/f/repetida.yaml"), &good).unwrap();
    let ui = MemUi::default();
    assert_eq!(tap(&e.paths, check(), &ui).await.unwrap(), 1);
    assert!(ui.text().contains("packages/f/repetida.yaml: Fulano.Ferramenta 1.0 já está em outro arquivo"), "{}", ui.text());
}
