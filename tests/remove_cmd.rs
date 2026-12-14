//! Testes do comando `remove` de ponta a ponta: registro (Apps & Features) no `FakeSys`, que
//! tira as chaves desinstaladas das leituras seguintes, e catálogo de teste com jq, 7-Zip e Git.

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use fake::{Env, FakeSys, Kind, MemUi, Pkg, env, mount};
use ulpio::catalog::manifest::Scope;
use ulpio::commands::remove::{RemoveArgs, remove};
use ulpio::exec::uninstall::UninstallAction;
use ulpio::installed::{ArpEntry, UninstallInfo};
use ulpio::resolve::NeverChooser;
use ulpio::state::{ManagedPackage, PackageDb};

const SEVEN_ZIP_KEY: &str = "{23170F69-40C1-2702-2606-000001000000}";
const GO_KEY: &str = "{9FEBB373-7C3F-4693-A296-BEBB83EDF4A4}";
const WAIT: Duration = Duration::from_secs(2);

/// Acrescenta jq, 7-Zip e Git ao índice de teste (com ProductCode do 7-Zip e a chave Inno do Git).
fn add_packages(e: &Env) {
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    conn.execute_batch(
        "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES
            (101,'jqlang.jq','jq','jq','1.7.1',zeroblob(32)),
            (102,'7zip.7zip','7-Zip','7zip','26.06',zeroblob(32)),
            (103,'Git.Git','Git','git','2.47.0',zeroblob(32));
         INSERT INTO productcodes2 VALUES('{23170f69-40c1-2702-2606-000001000000}',102),('git_is1',103);",
    )
    .unwrap();
}

fn entry(key: &str, name: &str, ver: &str, scope: Scope) -> ArpEntry {
    ArpEntry {
        key_name: key.into(),
        display_name: name.into(),
        display_version: Some(ver.into()),
        publisher: None,
        install_location: None,
        display_icon: None,
        scope,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: None,
        uninstall: UninstallInfo::default(),
    }
}

fn jq_entry() -> ArpEntry {
    ArpEntry { ulpio_id: Some("jqlang.jq".into()), ..entry("Ulpio_jqlang.jq", "jq", "1.7.1", Scope::User) }
}

fn seven_zip_entry() -> ArpEntry {
    ArpEntry {
        msi: true,
        uninstall: UninstallInfo { quiet: None, command: Some(format!("MsiExec.exe /I{SEVEN_ZIP_KEY}")) },
        ..entry(SEVEN_ZIP_KEY, "7-Zip 26.06 (x64 edition)", "26.06", Scope::Machine)
    }
}

fn git_entry() -> ArpEntry {
    ArpEntry {
        uninstall: UninstallInfo { quiet: None, command: Some(r#""C:\Apps\Git\unins000.exe""#.into()) },
        install_location: Some(PathBuf::from(r"C:\Apps\Git")),
        ..entry("Git_is1", "Git", "2.47.0", Scope::Machine)
    }
}

fn manage(e: &Env, ids: &[&str]) {
    let mut db = PackageDb::default();
    for id in ids {
        db.upsert(ManagedPackage { id: id.to_string(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    }
    db.save(&e.paths.packages_file()).unwrap();
}

fn managed_ids(e: &Env) -> Vec<String> {
    PackageDb::load(&e.paths.packages_file()).unwrap().packages.into_iter().map(|p| p.id).collect()
}

fn args(pkgs: &[&str]) -> RemoveArgs {
    RemoveArgs { pkgs: pkgs.iter().map(|s| s.to_string()).collect(), yes: true, dry_run: false }
}

fn sys_with(installed: Vec<ArpEntry>) -> FakeSys {
    let mut s = FakeSys::new(false);
    s.installed = installed;
    s
}

async fn setup() -> Env {
    let e = env().await;
    add_packages(&e);
    e
}

#[tokio::test]
async fn removes_managed_portable_without_uac() {
    let e = setup().await;
    manage(&e, &["jqlang.jq"]);
    let target = e._dir.path().join("sync").join("ulpio-packages.toml");
    ulpio::config::Config { sync_path: Some(target.clone()), ..Default::default() }.save(&e.paths.config_file()).unwrap();
    let (ui, sys) = (MemUi::yes(), sys_with(vec![jq_entry()]));
    let code = remove(&e.paths, &e.src, args(&["jq"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert_eq!(*sys.unregistered.lock().unwrap(), vec!["jqlang.jq".to_string()]);
    assert_eq!(sys.local_uninstalls.lock().unwrap()[0].action, UninstallAction::Portable);
    assert!(managed_ids(&e).is_empty());
    assert!(t.contains("  - jqlang.jq 1.7.1 [user]"), "{t}");
    assert!(t.contains(":: 1 pacote, 0 exigem admin\n"), "{t}");
    assert!(t.contains("  - jqlang.jq removido"), "{t}");
    assert!(t.contains(":: Pronto: 1 removido, 0 falhas, 0 pulados"), "{t}");
    assert!(!std::fs::read_to_string(&target).unwrap().contains("jqlang.jq"));
    let h = ulpio::history::load(&e.paths).unwrap();
    assert_eq!((h[0].action, h[0].id.as_str(), h[0].from.as_deref()), (ulpio::history::Action::Remove, "jqlang.jq", Some("1.7.1")));
}

#[tokio::test]
async fn machine_msi_goes_to_elevated_executor_once() {
    let e = setup().await;
    let (ui, sys) = (MemUi::yes(), sys_with(vec![seven_zip_entry(), git_entry()]));
    let code = remove(&e.paths, &e.src, args(&["7zip.7zip", "Git.Git"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 1);
    let jobs = sys.exec.uninstalls.lock().unwrap();
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].action, UninstallAction::Msi { product_code: SEVEN_ZIP_KEY.into() });
    assert!(jobs[0].elevated);
    assert!(matches!(&jobs[1].action, UninstallAction::Command { switches, .. } if switches == "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART"));
    assert!(sys.local_uninstalls.lock().unwrap().is_empty());
    assert!(t.contains("  - 7zip.7zip 26.06 [admin]"), "{t}");
    assert!(t.contains(":: 2 pacotes, 2 exigem admin (1 UAC)"), "{t}");
    assert!(t.contains("  - 7zip.7zip removido") && t.contains("  - Git.Git removido"), "{t}");
}

#[tokio::test]
async fn not_installed_but_managed_is_only_dropped_from_list() {
    let e = setup().await;
    manage(&e, &["jqlang.jq"]);
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    let code = remove(&e.paths, &e.src, args(&["jqlang.jq"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  - jqlang.jq removido da lista; a instalação não foi encontrada no Windows"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert!(sys.local_uninstalls.lock().unwrap().is_empty());
    assert!(sys.exec.uninstalls.lock().unwrap().is_empty());
    assert!(managed_ids(&e).is_empty());
}

#[tokio::test]
async fn not_installed_and_not_managed_fails() {
    let e = setup().await;
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    let code = remove(&e.paths, &e.src, args(&["Git.Git"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("  ! Git.Git: não está instalado"), "{t}");
    assert!(t.contains(":: Pronto: 0 removidos, 1 falha, 0 pulados"), "{t}");
}

#[tokio::test]
async fn lingering_entry_is_a_failure_and_stays_listed() {
    let e = setup().await;
    manage(&e, &["jqlang.jq"]);
    let mut sys = sys_with(vec![jq_entry()]);
    sys.linger = usize::MAX;
    let ui = MemUi::yes();
    let code = remove(&e.paths, &e.src, args(&["jq"]), &NeverChooser, &ui, &sys, Duration::from_secs(1)).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("continua instalado"), "{t}");
    assert_eq!(managed_ids(&e), vec!["jqlang.jq".to_string()]);
}

#[tokio::test]
async fn entry_that_disappears_late_still_counts() {
    let e = setup().await;
    manage(&e, &["jqlang.jq"]);
    let mut sys = sys_with(vec![jq_entry()]);
    sys.linger = 2;
    let ui = MemUi::yes();
    let code = remove(&e.paths, &e.src, args(&["jq"]), &NeverChooser, &ui, &sys, Duration::from_secs(5)).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  - jqlang.jq removido"), "{t}");
    assert!(managed_ids(&e).is_empty());
}

#[tokio::test]
async fn in_use_is_skipped() {
    let e = setup().await;
    let mut sys = sys_with(vec![git_entry()]);
    sys.running = vec![PathBuf::from(r"C:\Apps\Git\cmd\git.exe")];
    let ui = MemUi::yes();
    let code = remove(&e.paths, &e.src, args(&["Git.Git"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  = Git.Git: em uso por git.exe; feche e repita o comando"), "{t}");
    assert!(t.contains(":: Pronto: 0 removidos, 0 falhas, 1 pulado"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert!(sys.exec.uninstalls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn portable_running_through_bin_alias_is_skipped() {
    let e = setup().await;
    manage(&e, &["jqlang.jq"]);
    let app = e.paths.apps_dir().join("jqlang.jq");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("jq.exe"), b"MZ jq").unwrap();
    let link = e.paths.bin_dir().join("jq.exe");
    std::fs::hard_link(app.join("jq.exe"), &link).unwrap();
    let mut sys = sys_with(vec![jq_entry()]);
    sys.running = vec![link.clone()];
    let ui = MemUi::yes();
    let code = remove(&e.paths, &e.src, args(&["jq"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  = jqlang.jq: em uso"), "{t}");
    assert!(sys.local_uninstalls.lock().unwrap().is_empty());
    assert!(sys.unregistered.lock().unwrap().is_empty());
    assert!(link.exists() && app.join("jq.exe").exists());
    assert_eq!(managed_ids(&e), vec!["jqlang.jq".to_string()]);
}

#[tokio::test]
async fn denied_elevation_fails_only_machine_jobs() {
    let e = setup().await;
    manage(&e, &["jqlang.jq"]);
    let mut sys = FakeSys::new(true);
    sys.installed = vec![jq_entry(), seven_zip_entry()];
    let ui = MemUi::yes();
    let code = remove(&e.paths, &e.src, args(&["jq", "7zip.7zip"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("  - jqlang.jq removido"), "{t}");
    assert!(t.contains("  ! 7zip.7zip: [elevação] permissão de administrador negada"), "{t}");
    assert_eq!(t.matches(&*ulpio::elevate::ELEVATION_HINT).count(), 1, "{t}");
    assert!(t.contains(&*ulpio::elevate::WAITING_UAC), "{t}");
    assert!(t.contains(":: Pronto: 1 removido, 1 falha, 0 pulados"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 1);
    assert!(managed_ids(&e).is_empty());
}

#[tokio::test]
async fn dry_run_changes_nothing() {
    let e = setup().await;
    manage(&e, &["jqlang.jq", "Git.Git"]);
    let before = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    let (ui, sys) = (MemUi::yes(), sys_with(vec![jq_entry(), seven_zip_entry()]));
    let mut a = args(&["jq", "7zip.7zip", "Git.Git"]);
    a.dry_run = true;
    let code = remove(&e.paths, &e.src, a, &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  - jqlang.jq 1.7.1 [user]"), "{t}");
    assert!(t.contains("  - 7zip.7zip 26.06 [admin]"), "{t}");
    assert!(t.contains("  - Git.Git (instalação não encontrada: só sai da lista)"), "{t}");
    assert!(t.contains(":: 3 pacotes, 1 exige admin (1 UAC)"), "{t}");
    assert!(!t.contains("removido"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert!(sys.local_uninstalls.lock().unwrap().is_empty());
    assert!(sys.unregistered.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_to_string(e.paths.packages_file()).unwrap(), before);
    // O inventário (registro + MSIX) é lido uma vez só no planejamento.
    assert_eq!(sys.apps_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cancel_changes_nothing() {
    let e = setup().await;
    manage(&e, &["jqlang.jq"]);
    let (ui, sys) = (MemUi::default(), sys_with(vec![jq_entry()]));
    let mut a = args(&["jq"]);
    a.yes = false;
    let code = remove(&e.paths, &e.src, a, &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    assert_eq!(code, 1, "{}", ui.text());
    assert!(ui.text().contains("Cancelado."), "{}", ui.text());
    assert!(sys.local_uninstalls.lock().unwrap().is_empty());
    assert_eq!(managed_ids(&e), vec!["jqlang.jq".to_string()]);
}

#[tokio::test]
async fn already_elevated_runs_machine_jobs_locally_without_uac() {
    let e = setup().await;
    let mut sys = sys_with(vec![seven_zip_entry()]);
    sys.elevated = true;
    let ui = MemUi::yes();
    let code = remove(&e.paths, &e.src, args(&["7zip.7zip"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains(":: 1 pacote, 1 exige admin\n"), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert_eq!(sys.local_uninstalls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn installer_type_comes_from_the_manifest_when_needed() {
    let e = setup().await;
    let go = Pkg { id: "GoLang.Go", version: "1.22.0", kind: Kind::ExeAndMsi, body: b"go".to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra: "" };
    mount(&e, &go).await;
    let mut g = entry(GO_KEY, "Go Programming Language", "1.22.0", Scope::Machine);
    g.uninstall.command = Some(r#""C:\Apps\Go\uninst.exe""#.into());
    let (ui, sys) = (MemUi::yes(), sys_with(vec![g]));
    let code = remove(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    let jobs = sys.exec.uninstalls.lock().unwrap();
    assert!(matches!(&jobs[0].action, UninstallAction::Command { switches, .. } if switches == "/S"), "{jobs:?}");
}

#[tokio::test]
async fn manifest_failure_when_installer_type_is_needed_fails_the_package() {
    let e = setup().await;
    let mut g = entry(GO_KEY, "Go Programming Language", "1.22.0", Scope::Machine);
    g.uninstall.command = Some(r#""C:\Apps\Go\uninst.exe""#.into());
    let (ui, sys) = (MemUi::yes(), sys_with(vec![g]));
    let code = remove(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("  ! GoLang.Go: "), "{t}");
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert!(sys.exec.uninstalls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unknown_name_says_not_installed() {
    let e = setup().await;
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    let code = remove(&e.paths, &e.src, args(&["pacote-que-nao-existe"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("  ! pacote-que-nao-existe: não está instalado nem é gerenciado pelo Ulpio"), "{t}");
    assert!(sys.local_uninstalls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn ambiguous_name_with_no_installed_candidate_says_not_installed() {
    let e = setup().await;
    rusqlite::Connection::open(e.paths.index_db())
        .unwrap()
        .execute_batch(
            "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES
                (110,'Acme.Widget','Widget',NULL,'1.0',zeroblob(32)),
                (111,'Zed.Widget','Widget',NULL,'1.0',zeroblob(32));",
        )
        .unwrap();
    let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
    // Dois pacotes do catálogo casam com "widget", mas nenhum está instalado nem gerenciado.
    let code = remove(&e.paths, &e.src, args(&["widget"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("não está instalado nem é gerenciado pelo Ulpio"), "{t}");
    assert!(!t.contains("ambíguo"), "{t}");
}

/// Duas instalações do mesmo pacote (7-Zip x64 e x86): o remove espera só a entrada que
/// desinstalou sumir, avisa que a outra continua e mantém o pacote na lista.
#[tokio::test]
async fn second_installation_does_not_stall_remove() {
    const X86_KEY: &str = "{23170F69-40C1-2702-2606-000000000000}";
    let e = setup().await;
    rusqlite::Connection::open(e.paths.index_db())
        .unwrap()
        .execute("INSERT INTO productcodes2 VALUES('{23170f69-40c1-2702-2606-000000000000}',102)", [])
        .unwrap();
    manage(&e, &["7zip.7zip"]);
    let x86 = ArpEntry {
        wow32: true,
        uninstall: UninstallInfo { quiet: None, command: Some(format!("MsiExec.exe /I{X86_KEY}")) },
        ..entry(X86_KEY, "7-Zip 26.06", "26.06", Scope::Machine)
    };
    let (ui, sys) = (MemUi::yes(), sys_with(vec![seven_zip_entry(), ArpEntry { msi: true, ..x86 }]));
    let started = std::time::Instant::now();
    let code = remove(&e.paths, &e.src, args(&["7zip.7zip"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert!(started.elapsed() < WAIT, "esperou a outra entrada sumir: {:?}", started.elapsed());
    assert_eq!(code, 0, "{t}");
    assert_eq!(sys.exec.uninstalls.lock().unwrap().len(), 1);
    assert!(t.contains("7zip.7zip removido"), "{t}");
    assert!(t.contains("outra instalação") && t.contains("7-Zip"), "{t}");
    assert_eq!(managed_ids(&e), ["7zip.7zip"]);
}

/// O menu do `install` mostra 10 candidatos; o `remove` procura o instalado além deles, e um nome
/// que aponta para um pacote ausente não esconde a variante que está no PC.
#[tokio::test]
async fn name_finds_the_installed_variant() {
    let e = setup().await;
    {
        let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
        let add = |i: i64, id: &str, name: &str| {
            conn.execute(
                "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES (?1,?2,?3,NULL,'1.0',zeroblob(32))",
                rusqlite::params![i, id, name],
            )
            .unwrap();
        };
        for v in 1..=20 {
            add(600 + v, &format!("Acme.Snake.3.{v}"), &format!("Snake 3.{v}"));
        }
        add(700, "Acme.Fox", "Acme Fox (en-US)");
        add(701, "Acme.Fox.pt-BR", "Acme Fox (pt-BR)");
    }
    manage(&e, &["Acme.Snake.3.2", "Acme.Fox.pt-BR"]);
    for (name, id) in [("snake", "Acme.Snake.3.2"), ("fox", "Acme.Fox.pt-BR")] {
        let (ui, sys) = (MemUi::yes(), sys_with(vec![]));
        // Sem escolha possível (`-y`): a mensagem aponta o pacote instalado.
        let code = remove(&e.paths, &e.src, args(&[name]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
        let t = ui.text();
        assert_eq!(code, 1, "{t}");
        assert!(t.contains(&format!("quis dizer {id}?")), "{name}: {t}");
    }
}

#[tokio::test]
async fn ulpio_itself_is_not_removed_by_ulpio() {
    let e = setup().await;
    let (ui, sys) = (MemUi::yes(), sys_with(vec![fake::add_ulpio(&e).await, jq_entry()]));
    manage(&e, &["jqlang.jq"]);
    let code = remove(&e.paths, &e.src, args(&["ulpio", "jq"]), &NeverChooser, &ui, &sys, WAIT).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("o Ulpio não remove a si mesmo"), "{t}");
    assert!(t.contains("jqlang.jq removido"), "{t}");
}
