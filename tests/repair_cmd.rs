//! Testes do `ulpio repair winget` de ponta a ponta com o `FakeSys`.

mod common;
#[path = "common/fake.rs"]
mod fake;

use fake::{FakeSys, MemUi, env, mount};
use ulpio::commands::repair::{RepairArgs, RepairTarget, repair};

fn args(force: bool, dry_run: bool) -> RepairArgs {
    RepairArgs { target: RepairTarget::Winget, force, yes: true, dry_run }
}

fn queue(sys: &FakeSys, v: &[Option<&str>]) {
    *sys.winget_versions.lock().unwrap() = v.iter().map(|x| x.map(String::from)).collect();
}

#[tokio::test]
async fn repair_is_noop_when_winget_works() {
    let e = env().await;
    fake::add_appinstaller(&e);
    let ui = MemUi::yes();
    let sys = FakeSys::new(false);
    let code = repair(&e.paths, &e.src, args(false, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains(":: winget v1.29.380 já funciona (use --force para reinstalar)"), "{t}");
    assert!(sys.local_runs.lock().unwrap().is_empty());
    assert!(sys.exec.actions.lock().unwrap().is_empty());
}

#[tokio::test]
async fn repair_installs_app_installer_when_winget_missing() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    queue(&sys, &[None, Some("v1.29.380")]);
    let code = repair(&e.paths, &e.src, args(false, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert_eq!(*sys.local_runs.lock().unwrap(), vec!["Microsoft.AppInstaller".to_string()]);
    assert!(sys.exec.actions.lock().unwrap().is_empty());
    assert!(t.contains(":: winget v1.29.380 pronto"), "{t}");
    let db = std::fs::read_to_string(e.paths.packages_file()).unwrap_or_default();
    assert!(!db.contains("Microsoft.AppInstaller"), "{db}");
}

#[tokio::test]
async fn repair_force_reinstalls_even_if_installed() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.installed = vec![fake::appinstaller_entry()];
    let code = repair(&e.paths, &e.src, args(true, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert_eq!(*sys.local_runs.lock().unwrap(), vec!["Microsoft.AppInstaller".to_string()]);
    assert!(t.contains(":: winget v1.29.380 pronto"), "{t}");
}

#[tokio::test]
async fn repair_reports_missing_alias() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    sys.winget_version = None;
    let code = repair(&e.paths, &e.src, args(false, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert_eq!(sys.local_runs.lock().unwrap().len(), 1);
    assert!(t.contains("! winget.exe ainda não encontrado; ative o alias em Configurações"), "{t}");
}

#[tokio::test]
async fn repair_dry_run_installs_nothing() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    sys.winget_version = None;
    let code = repair(&e.paths, &e.src, args(false, true), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("Microsoft.AppInstaller"), "{t}");
    assert!(sys.local_runs.lock().unwrap().is_empty());
    assert!(sys.exec.actions.lock().unwrap().is_empty());
    assert!(!t.contains("ainda não encontrado"), "{t}");
}

#[tokio::test]
async fn repair_without_catalog_entry_fails() {
    let e = env().await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget_version = None;
    let code = repair(&e.paths, &e.src, args(false, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! Microsoft.AppInstaller não está no catálogo"), "{t}");
}

const ALIAS: &str = "! winget.exe ainda não encontrado; ative o alias em Configurações > Aplicativos > Configurações avançadas de aplicativos > Aliases de execução de aplicativo";

#[tokio::test]
async fn repair_hash_mismatch_has_no_ignore_hash_hint() {
    let e = env().await;
    fake::add_appinstaller(&e);
    let mut p = fake::appinstaller();
    p.declared = Some([0u8; 32]);
    mount(&e, &p).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    sys.winget_version = None;
    let code = repair(&e.paths, &e.src, args(false, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(!t.contains("--ignore-hash"), "{t}");
}

#[tokio::test]
async fn repair_skips_reinstall_when_app_installer_current() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget_version = None;
    sys.installed = vec![fake::appinstaller_entry()];
    let code = repair(&e.paths, &e.src, args(false, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(sys.local_runs.lock().unwrap().is_empty());
    assert!(t.contains(ALIAS), "{t}");
}

#[tokio::test]
async fn repair_failure_still_points_to_alias() {
    let e = env().await;
    fake::add_appinstaller(&e);
    let mut p = fake::appinstaller();
    p.declared = Some([0u8; 32]);
    mount(&e, &p).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    sys.winget_version = None;
    let code = repair(&e.paths, &e.src, args(false, false), &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains(ALIAS), "{t}");
}

#[tokio::test]
async fn repair_cancel_installs_nothing() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    let ui = MemUi::default();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    sys.winget_version = None;
    let a = RepairArgs { target: RepairTarget::Winget, force: false, yes: false, dry_run: false };
    let code = repair(&e.paths, &e.src, a, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(sys.local_runs.lock().unwrap().is_empty());
    assert!(!t.contains("pronto") && !t.contains("ainda não encontrado"), "{t}");
}
