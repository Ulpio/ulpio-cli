//! Testes do comando `install` de ponta a ponta: CDN e instaladores em wiremock,
//! `Ui` em memória e `SystemOps` falso (sem registro do Windows nem UAC).

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::sync::Mutex;
use std::sync::atomic::Ordering;

use fake::{
    Env, FakeExec, FakeSys, Kind, MemUi, Pkg, VCREDIST, VCREDIST_CODE, add_vcredist, env, go, lint, mount, portable_zip,
    mount_versions, sqlite, vcredist,
};
use ulpio::catalog::manifest::Scope;
use ulpio::installed::ArpEntry;
use ulpio::commands::install::{InstallArgs, http_client, install};
use ulpio::elevate::{ELEVATION_HINT, WAITING_UAC};
use ulpio::commands::pipeline::{self, OnInstalled, Planned, Problems, RunOptions};
use ulpio::resolve::NeverChooser;
use ulpio::select::{InstallJob, JobAction, Lane, WingetMode};
use ulpio::state::{ManagedPackage, PackageDb};

fn args(pkgs: &[&str]) -> InstallArgs {
    InstallArgs { pkgs: pkgs.iter().map(|s| s.to_string()).collect(), yes: true, ignore_hash: None, dry_run: false, force: false }
}

#[tokio::test]
async fn installs_portable_and_records_without_version() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite"), "{toml}");
    assert!(!toml.contains("version"), "{toml}");
    assert!(e.paths.bin_dir().join("sqlite3.exe").exists());
    assert_eq!(*sys.path_calls.lock().unwrap(), vec![e.paths.bin_dir()]);
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert!(ui.text().contains("Pronto: 1 instalado, 0 falhas, 0 pulados"), "{}", ui.text());
}

#[tokio::test]
async fn portable_install_registers_in_windows() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    let calls = sys.arp_calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "{}", ui.text());
    assert_eq!(calls[0].id, "SQLite.SQLite");
    assert_eq!(calls[0].version, "3.45.0");
    assert_eq!(calls[0].install_dir, e.paths.apps_dir().join("SQLite.SQLite"));
}

#[tokio::test]
async fn not_found_does_not_block_others() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite", "naoexiste"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite"));
    let t = ui.text();
    assert!(t.contains("naoexiste") && t.contains("não encontrado"), "{t}");
}

#[tokio::test]
async fn already_managed_is_skipped() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let mut db = PackageDb::default();
    db.upsert(ManagedPackage { id: "SQLite.SQLite".into(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    db.save(&e.paths.packages_file()).unwrap();
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![sqlite_entry("3.45.0")];
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0);
    let t = ui.text();
    assert!(t.contains("já gerenciado pelo Ulpio") && !t.contains("ulpio update"), "{t}");
    assert!(t.contains("1 pulado"), "{t}");
}

#[tokio::test]
async fn hash_mismatch_suggests_flag_and_exit_1() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.declared = Some([9; 32]);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    let t = ui.text();
    assert!(t.contains("ulpio install SQLite.SQLite --ignore-hash"), "{t}");
    assert!(!e.paths.packages_file().exists() || !std::fs::read_to_string(e.paths.packages_file()).unwrap().contains("SQLite"));
}

#[tokio::test]
async fn ignore_hash_without_values_installs_and_notes_it() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.declared = Some([9; 32]);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["SQLite.SQLite"]);
    a.ignore_hash = Some(vec![]);
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("hash ignorado"));
    assert!(!std::fs::read_to_string(e.paths.packages_file()).unwrap().contains("ignore"));
}

#[tokio::test]
async fn dry_run_downloads_nothing() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["SQLite.SQLite"]);
    a.dry_run = true;
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0);
    assert!(ui.text().contains(":: 1 pacote, 0 exigem admin"), "{}", ui.text());
    assert!(!e.paths.packages_file().exists());
}

#[tokio::test]
async fn declined_confirmation_installs_nothing() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::default(), FakeSys::new(false)); // responde "não"
    let mut a = args(&["SQLite.SQLite"]);
    a.yes = false;
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert_eq!(ui.prompts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn unresolved_names_are_shown_before_confirmation() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::default(), FakeSys::new(false)); // responde "não"
    let mut a = args(&["SQLite.SQLite", "naoexiste"]);
    a.yes = false;
    install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let lines = ui.lines.lock().unwrap().clone();
    let problem = lines.iter().position(|l| l.contains("naoexiste")).expect("problema não mostrado");
    let confirm = lines.iter().position(|l| l == "<confirm>").unwrap();
    assert!(problem < confirm, "{lines:#?}");
}

#[tokio::test]
async fn elevated_jobs_share_one_elevation() {
    let e = env().await;
    mount(&e, &go()).await;
    mount(&e, &lint()).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go", "Foo.GolangCILint"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 1);
    let mut calls = sys.exec.calls.lock().unwrap().clone();
    calls.sort();
    assert_eq!(calls, vec!["Foo.GolangCILint".to_string(), "GoLang.Go".to_string()]);
    assert!(ui.text().contains("2 exigem admin (1 UAC)"), "{}", ui.text());
    assert!(sys.path_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn elevation_denied_fails_only_elevated_job() {
    let e = env().await;
    // Sem a permissão, nem vale baixar.
    let mut p = go();
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(true));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go", "SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    let t = ui.text();
    assert!(t.contains("  ! GoLang.Go: [elevação] permissão de administrador negada"), "{t}");
    assert_eq!(t.matches(&*ELEVATION_HINT).count(), 1, "{t}");
    let (waiting, done) = (t.find(&*WAITING_UAC).expect("sem aviso do UAC"), t.find(":: Pronto: 1 instalado, 1 falha").unwrap());
    assert!(waiting < done, "{t}");
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite") && !toml.contains("GoLang.Go"), "{toml}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn elevation_denied_skips_the_download_of_dependents() {
    let e = env().await;
    add_vcredist(&e);
    let mut dep = vcredist();
    dep.expect_downloads = Some(0);
    mount(&e, &dep).await;
    let mut p = sqlite(portable_zip());
    p.deps = true;
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(true));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains(&format!("{VCREDIST}: [elevação] permissão de administrador negada")), "{t}");
    assert!(t.contains(&format!("SQLite.SQLite: [instalação] dependência {VCREDIST} falhou")), "{t}");
    assert!(t.contains(":: Pronto: 0 instalados, 2 falhas"), "{t}");
}

#[tokio::test]
async fn no_elevation_means_no_uac_lines() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(true));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(!t.contains(&*WAITING_UAC) && !t.contains(&*ELEVATION_HINT), "{t}");
}

#[tokio::test]
async fn save_failure_still_prints_summary_and_exits_1() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    // `packages.toml` somente leitura: o rename da gravação atômica não consegue substituí-lo.
    let f = e.paths.packages_file();
    std::fs::write(&f, "").unwrap();
    let mut perm = std::fs::metadata(&f).unwrap().permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&f, perm).unwrap();
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    let t = ui.text();
    assert!(t.contains("Pronto: 1 instalado, 1 falha"), "{t}");
    assert!(t.contains("packages.toml"), "{t}");
}

#[tokio::test]
async fn path_update_is_announced() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains("PATH atualizado: abra um novo terminal para usar os comandos instalados."), "{}", ui.text());
}

fn vcredist_entry(ver: &str) -> ArpEntry {
    ArpEntry {
        key_name: VCREDIST_CODE.into(),
        display_name: "Microsoft Visual C++ 2015-2022 Redistributable (x64)".into(),
        display_version: Some(ver.into()),
        publisher: Some("Microsoft Corporation".into()),
        install_location: None,
        display_icon: None,
        scope: Scope::Machine,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: None,
        uninstall: Default::default(),
    }
}

fn with_deps(mut p: Pkg) -> Pkg {
    p.deps = true;
    p
}

#[tokio::test]
async fn installed_dependency_is_not_reinstalled() {
    let e = env().await;
    add_vcredist(&e);
    let mut vc = vcredist();
    vc.expect_downloads = Some(0);
    mount(&e, &vc).await;
    mount(&e, &with_deps(go())).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.installed = vec![vcredist_entry("14.1.0")];
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(!t.contains("dependência de") && !t.contains("declara dependências"), "{t}");
    assert!(t.contains(":: 1 pacote"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec!["GoLang.Go".to_string()]);
}

#[tokio::test]
async fn outdated_dependency_is_installed_first() {
    let e = env().await;
    add_vcredist(&e);
    mount(&e, &vcredist()).await;
    mount(&e, &with_deps(go())).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.installed = vec![vcredist_entry("12.0")];
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("  Microsoft.VCRedist.2015+.x64 (14.40.0) [admin] (dependência de GoLang.Go)"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec![VCREDIST.to_string(), "GoLang.Go".to_string()]);
}

#[tokio::test]
async fn new_dependency_is_not_recorded_as_managed() {
    // Frameworks/runtimes entram só como dependência: não viram pacote gerenciado (sem entrada
    // em Apps & Features, o `list`/`update` os mostrariam como "não encontrado").
    let e = env().await;
    add_vcredist(&e);
    mount(&e, &vcredist()).await;
    mount(&e, &with_deps(go())).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.installed = vec![vcredist_entry("12.0")];
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec![VCREDIST.to_string(), "GoLang.Go".to_string()]);
    let db = PackageDb::load(&e.paths.packages_file()).unwrap();
    assert!(db.get(VCREDIST).is_none());
    assert!(db.get("GoLang.Go").is_some());
}

#[tokio::test]
async fn shared_dependency_is_planned_once() {
    let e = env().await;
    add_vcredist(&e);
    mount(&e, &vcredist()).await;
    mount(&e, &with_deps(go())).await;
    mount(&e, &with_deps(lint())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go", "Foo.GolangCILint"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert_eq!(t.matches("(dependência de").count(), 1, "{t}");
    assert!(t.contains(":: 3 pacotes"), "{t}");
    let lines = ui.lines.lock().unwrap().clone();
    let pos = |s: &str| lines.iter().position(|l| l.contains(s)).unwrap_or_else(|| panic!("faltou {s}: {lines:#?}"));
    assert!(pos("(dependência de") < pos("→ GoLang.Go") && pos("(dependência de") < pos("→ Foo.GolangCILint"), "{t}");
    let jobs = sys.exec.jobs.lock().unwrap().clone();
    assert_eq!(jobs[0].package_id, VCREDIST);
    assert!(jobs[0].after.is_empty());
    for id in ["GoLang.Go", "Foo.GolangCILint"] {
        let j = jobs.iter().find(|j| j.package_id == id).unwrap();
        assert_eq!(j.after, vec![VCREDIST.to_string()]);
    }
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(!toml.contains(VCREDIST) && toml.contains("GoLang.Go"), "{toml}");
}

#[tokio::test]
async fn dependency_missing_from_catalog_fails_parent() {
    let e = env().await;
    let mut p = with_deps(go());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go", "SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! GoLang.Go: dependência Microsoft.VCRedist.2015+.x64 não encontrada no catálogo"), "{t}");
    assert!(t.contains("Pronto: 1 instalado, 1 falha"), "{t}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn failed_parent_leaves_no_orphan_dependency() {
    let e = env().await;
    add_vcredist(&e);
    let mut vc = vcredist();
    vc.expect_downloads = Some(0);
    mount(&e, &vc).await;
    let mut p = with_deps(go());
    p.expect_downloads = Some(0);
    p.extra = "  - PackageIdentifier: Nao.Existe
";
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! GoLang.Go: dependência Nao.Existe não encontrada no catálogo"), "{t}");
    assert!(!t.contains("dependência de"), "{t}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn already_elevated_runs_elevated_jobs_locally_without_uac_note() {
    let e = env().await;
    mount(&e, &go()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.elevated = true;
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert_eq!(*sys.local_runs.lock().unwrap(), vec!["GoLang.Go".to_string()]);
    let t = ui.text();
    assert!(t.contains(":: 1 pacote, 1 exige admin") && !t.contains("UAC"), "{t}");
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("GoLang.Go"), "{toml}");
}

#[tokio::test]
async fn each_installed_package_is_saved_before_the_run_ends() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    mount(&e, &go()).await;
    let ui = MemUi::yes();
    let exec = FakeExec {
        calls: Mutex::new(Vec::new()),
        actions: Mutex::new(Vec::new()),
        wait_for: Some((e.paths.packages_file(), "SQLite.SQLite".into())),
        ..Default::default()
    };
    let sys = FakeSys::with_exec(false, exec);
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite", "GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("+ GoLang.Go"), "{}", ui.text());
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite") && toml.contains("GoLang.Go"), "{toml}");
}

#[tokio::test]
async fn install_rewrites_sync_file() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let target = e.paths.root.join("sync").join("lista.toml");
    ulpio::config::Config { sync_path: Some(target.clone()), ..Default::default() }
        .save(&e.paths.config_file())
        .unwrap();
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    let text = std::fs::read_to_string(&target).unwrap();
    assert!(text.contains("SQLite.SQLite"), "{text}");
}

/// VS Code só com instalador PWA: o Ulpio não o instala e cai no fallback do winget.
fn vscode_pwa() -> Pkg {
    Pkg {
        id: "Microsoft.VisualStudioCode",
        version: "1.90.0",
        kind: Kind::Pwa,
        body: b"pwa".to_vec(),
        declared: None,
        expect_downloads: Some(0),
        deps: false,
        extra: "",
    }
}

#[tokio::test]
async fn unsupported_installer_falls_back_to_winget() {
    let e = env().await;
    mount(&e, &vscode_pwa()).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["Microsoft.VisualStudioCode"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("Microsoft.VisualStudioCode (1.90.0) (via winget) [admin]"), "{t}");
    assert!(t.contains("+ Microsoft.VisualStudioCode 1.90.0 (via winget)"), "{t}");
    assert_eq!(
        *sys.exec.actions.lock().unwrap(),
        vec![JobAction::Winget { mode: WingetMode::Install, scope: None }]
    );
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("Microsoft.VisualStudioCode"), "{toml}");
}

#[tokio::test]
async fn fallback_without_winget_fails_only_that_package() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    mount(&e, &vscode_pwa()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    let pkgs = ["SQLite.SQLite", "Microsoft.VisualStudioCode"];
    let code = install(&e.paths, &e.src, args(&pkgs), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(
        t.contains(
            "! Microsoft.VisualStudioCode: instalador não suportado (tipo de instalador não suportado: Pwa) \
             e o winget não foi encontrado para o fallback"
        ),
        "{t}"
    );
    assert!(t.contains("Pronto: 1 instalado, 1 falha"), "{t}");
    assert!(sys.exec.actions.lock().unwrap().is_empty());
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn ignore_hash_naming_a_winget_package_warns() {
    let e = env().await;
    mount(&e, &vscode_pwa()).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["vscode"]);
    a.ignore_hash = Some(vec!["vscode".into()]);
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("aviso: --ignore-hash não vale para Microsoft.VisualStudioCode (instalado pelo winget)"), "{t}");
    assert!(!t.contains("hash ignorado"), "{t}");

    // Sem valores, a flag não cita nenhum pacote: sem aviso.
    let e = env().await;
    mount(&e, &vscode_pwa()).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["vscode"]);
    a.ignore_hash = Some(vec![]);
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(!t.contains("--ignore-hash não vale"), "{t}");
}

const XAML: &str = "Microsoft.UI.Xaml.2.8";

/// Acrescenta o framework [`XAML`] ao índice, com o PFN (minúsculo, como no índice do winget).
fn add_xaml(e: &Env) {
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    conn.execute(
        "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES(101,?1,'Microsoft.UI.Xaml',NULL,'8.2310.30001.0',?2)",
        rusqlite::params![XAML, vec![0u8; 32]],
    )
    .unwrap();
    conn.execute("INSERT INTO pfns2 VALUES('microsoft.ui.xaml.2.8_8wekyb3d8bbwe',101)", []).unwrap();
}

/// Framework MSIX instalado (só aparece em `msix_frameworks`).
fn xaml_entry() -> ArpEntry {
    ArpEntry {
        key_name: "Microsoft.UI.Xaml.2.8_8.2310.30001.0_x64__8wekyb3d8bbwe".into(),
        display_name: "Microsoft.UI.Xaml.2.8".into(),
        display_version: Some("8.2310.30001.0".into()),
        publisher: Some("Microsoft Platform Extensions".into()),
        install_location: None,
        display_icon: None,
        scope: Scope::User,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: Some("Microsoft.UI.Xaml.2.8_8wekyb3d8bbwe".into()),
        uninstall: Default::default(),
    }
}

/// Go dependendo do framework [`XAML`].
fn go_needing_xaml() -> Pkg {
    let mut p = go();
    p.extra = "Dependencies:\n  PackageDependencies:\n  - PackageIdentifier: Microsoft.UI.Xaml.2.8\n    MinimumVersion: 8.2306.22001.0\n";
    p
}

fn xaml() -> Pkg {
    Pkg { id: XAML, version: "8.2310.30001.0", kind: Kind::Elevated, body: b"xaml".to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra: "" }
}

#[tokio::test]
async fn installed_msix_framework_satisfies_dependency() {
    let e = env().await;
    add_xaml(&e);
    mount(&e, &xaml()).await;
    mount(&e, &go_needing_xaml()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.frameworks = vec![xaml_entry()];
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(!t.contains("dependência de"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec!["GoLang.Go".to_string()]);
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(!toml.contains(XAML), "{toml}");

    // Sem o framework instalado, ele entra no plano como dependência.
    let e = env().await;
    add_xaml(&e);
    mount(&e, &xaml()).await;
    mount(&e, &go_needing_xaml()).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["GoLang.Go"]);
    a.dry_run = true;
    install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert!(ui.text().contains("  Microsoft.UI.Xaml.2.8 (8.2310.30001.0) [admin] (dependência de GoLang.Go)"), "{}", ui.text());
}

#[tokio::test]
async fn managed_dependency_keeps_pin_and_alias() {
    let e = env().await;
    add_vcredist(&e);
    mount(&e, &vcredist()).await;
    mount(&e, &with_deps(go())).await;
    let mut db = PackageDb::default();
    let vc = ManagedPackage { id: VCREDIST.into(), source: "winget".into(), alias: Some("vcredist".into()), pinned: true, auto_pinned: false };
    db.upsert(vc.clone());
    db.save(&e.paths.packages_file()).unwrap();
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.installed = vec![vcredist_entry("12.0")]; // abaixo da MinimumVersion: replanejado
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("(dependência de GoLang.Go)"), "{t}");
    assert_eq!(*sys.exec.calls.lock().unwrap(), vec![VCREDIST.to_string(), "GoLang.Go".to_string()]);
    let db = PackageDb::load(&e.paths.packages_file()).unwrap();
    assert_eq!(db.get(VCREDIST), Some(&vc));
    assert!(db.get("GoLang.Go").is_some());
}

#[tokio::test]
async fn bare_ignore_hash_does_not_cover_unnamed_dependencies() {
    let e = env().await;
    add_vcredist(&e);
    let mut vc = vcredist();
    vc.declared = Some([9; 32]);
    mount(&e, &vc).await;
    mount(&e, &with_deps(go())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["GoLang.Go"]);
    a.ignore_hash = Some(vec![]);
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(!t.contains("hash ignorado"), "{t}");
    assert!(t.contains(&format!("dica: ulpio install {VCREDIST} --ignore-hash")), "{t}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());

    // Citada pelo nome, a dependência entra.
    let e = env().await;
    add_vcredist(&e);
    let mut vc = vcredist();
    vc.declared = Some([9; 32]);
    mount(&e, &vc).await;
    mount(&e, &with_deps(go())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["GoLang.Go"]);
    a.ignore_hash = Some(vec![VCREDIST.into()]);
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains(&format!("+ {VCREDIST} 14.40.0 (hash ignorado)")), "{t}");
}

/// Cadeia Chain.A → B → C → D → E → F: E está no nível 4.
fn chain(e: &Env) -> Vec<Pkg> {
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    let ids = ["Chain.A", "Chain.B", "Chain.C", "Chain.D", "Chain.E", "Chain.F"];
    for (i, id) in ids.iter().enumerate() {
        conn.execute(
            "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES(?1,?2,?2,NULL,'1.0.0',?3)",
            rusqlite::params![110 + i as i64, id, vec![0u8; 32]],
        )
        .unwrap();
    }
    let extras = [
        "Dependencies:\n  PackageDependencies:\n  - PackageIdentifier: Chain.B\n",
        "Dependencies:\n  PackageDependencies:\n  - PackageIdentifier: Chain.C\n",
        "Dependencies:\n  PackageDependencies:\n  - PackageIdentifier: Chain.D\n",
        "Dependencies:\n  PackageDependencies:\n  - PackageIdentifier: Chain.E\n",
        "Dependencies:\n  PackageDependencies:\n  - PackageIdentifier: Chain.F\n",
        "",
    ];
    ids.into_iter()
        .zip(extras)
        .map(|(id, extra)| Pkg { id, version: "1.0.0", kind: Kind::Elevated, body: id.as_bytes().to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra })
        .collect()
}

#[tokio::test]
async fn dependency_depth_limit_is_announced() {
    let e = env().await;
    for p in chain(&e) {
        mount(&e, &p).await;
    }
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["Chain.A"]);
    a.dry_run = true;
    install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(t.matches("aviso: dependências de").count(), 1, "{t}");
    assert!(t.contains("aviso: dependências de Chain.E além de 4 níveis não foram verificadas"), "{t}");
    assert!(t.contains("Chain.E (1.0.0)") && !t.contains("Chain.F (1.0.0)"), "{t}");
    assert!(t.contains(":: 5 pacotes"), "{t}");
}

#[tokio::test]
async fn invalid_winget_version_fails_in_the_plan() {
    let e = env().await;
    let mut p = vscode_pwa();
    p.version = "1.90.0~beta";
    mount(&e, &p).await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["Microsoft.VisualStudioCode", "SQLite.SQLite"]), &NeverChooser, &ui, &sys)
        .await
        .unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! Microsoft.VisualStudioCode: ID ou versão inválidos para o winget"), "{t}");
    assert!(!t.contains("(via winget)"), "{t}");
    assert!(t.contains(":: 1 pacote"), "{t}");
    assert!(sys.exec.actions.lock().unwrap().is_empty());
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
}

struct NoHook;

impl OnInstalled for NoHook {
    fn installed(&self, _: &Planned, _: bool) -> anyhow::Result<()> {
        Ok(())
    }
}

fn planned_go() -> Vec<Planned> {
    let job = InstallJob {
        package_id: "GoLang.Go".into(),
        version: "1.22.0".into(),
        url: "http://127.0.0.1:9/go.exe".into(),
        sha256: [0; 32],
        file_ext: "exe".into(),
        action: JobAction::Run { via_msiexec: false, raw_args: "/S".into() },
        elevated: false,
        lane: Lane::General,
        success_codes: vec![0],
        auto_pin: false,
        fallback_reason: None,
        after: Vec::new(),
    };
    vec![Planned { input: "go".into(), name: "Go".into(), source: "winget".into(), job, line: "  go → GoLang.Go (1.22.0) [user]".into(), is_dep: false }]
}

fn run_opts(yes: bool, dry_run: bool) -> RunOptions {
    RunOptions {
        previous: Default::default(),
        yes,
        dry_run,
        concurrency: 1,
        ignore_hash: Default::default(),
        done_verb: "instalados",
        hint_command: Some("install"),
    }
}

#[tokio::test]
async fn execute_reports_cancel_distinctly() {
    let e = env().await;
    let client = http_client().unwrap();
    let sys = FakeSys::new(false);
    let started = std::time::Instant::now();

    let ui = MemUi::default(); // responde "não"
    let run = pipeline::execute(&e.paths, &client, planned_go(), Problems::default(), run_opts(false, false), &ui, &sys, &NoHook, started)
        .await
        .unwrap();
    assert!(run.cancelled, "{}", ui.text());
    assert_eq!(run.code, 1);
    assert!(ui.text().contains("Cancelado."), "{}", ui.text());

    // `--dry-run` sai antes da confirmação, sem ser cancelamento.
    let ui = MemUi::default();
    let run = pipeline::execute(&e.paths, &client, planned_go(), Problems::default(), run_opts(false, true), &ui, &sys, &NoHook, started)
        .await
        .unwrap();
    assert!(!run.cancelled);
    assert_eq!(run.code, 0);
    assert_eq!(ui.prompts.load(Ordering::SeqCst), 0);
    assert!(sys.local_runs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn missing_winget_is_installed_before_fallback() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    mount(&e, &vscode_pwa()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    let code = install(&e.paths, &e.src, args(&["Microsoft.VisualStudioCode"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(
        t.contains("  Microsoft.AppInstaller (1.29.380) [user] (winget, para o fallback de Microsoft.VisualStudioCode)"),
        "{t}"
    );
    assert!(t.contains("Microsoft.VisualStudioCode (1.90.0) (via winget) [admin]"), "{t}");
    // O MSIX roda no processo normal (nunca no helper elevado); o winget, no executor elevado.
    assert_eq!(*sys.local_runs.lock().unwrap(), vec![fake::APP_INSTALLER.to_string()]);
    assert_eq!(*sys.local_args.lock().unwrap(), vec!["<msix>".to_string()]);
    assert_eq!(*sys.exec.actions.lock().unwrap(), vec![JobAction::Winget { mode: WingetMode::Install, scope: None }]);
    // O job do winget espera o App Installer terminar.
    let jobs = sys.exec.jobs.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    assert!(jobs[0].after.iter().any(|a| a == "Microsoft.AppInstaller"), "{:?}", jobs[0].after);
}

#[tokio::test]
async fn two_fallbacks_share_one_winget_bootstrap() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    mount(&e, &vscode_pwa()).await;
    mount(&e, &go_pwa()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    let mut a = args(&["Microsoft.VisualStudioCode", "GoLang.Go"]);
    a.dry_run = true;
    install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(t.matches("  Microsoft.AppInstaller (").count(), 1, "{t}");

    let ui = MemUi::yes();
    let mut sys2 = FakeSys::new(false);
    sys2.winget = false;
    let code = install(&e.paths, &e.src, args(&["Microsoft.VisualStudioCode", "GoLang.Go"]), &NeverChooser, &ui, &sys2)
        .await
        .unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    // Um MSIX local e dois winget elevados.
    assert_eq!(sys2.local_runs.lock().unwrap().len(), 1);
    assert_eq!(sys2.exec.actions.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn failed_winget_bootstrap_fails_only_fallback_packages() {
    let e = env().await;
    fake::add_appinstaller(&e);
    let mut ai = fake::appinstaller();
    ai.declared = Some([7u8; 32]);
    mount(&e, &ai).await;
    mount(&e, &vscode_pwa()).await;
    mount(&e, &sqlite(portable_zip())).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    let pkgs = ["Microsoft.VisualStudioCode", "SQLite.SQLite"];
    let code = install(&e.paths, &e.src, args(&pkgs), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 1, "{t}");
    assert!(t.contains("! Microsoft.VisualStudioCode: [instalação] dependência Microsoft.AppInstaller falhou"), "{t}");
    assert!(std::fs::read_to_string(e.paths.packages_file()).unwrap().contains("SQLite.SQLite"));
    assert!(!sys.exec.actions.lock().unwrap().iter().any(|a| matches!(a, JobAction::Winget { .. })));
}

#[tokio::test]
async fn installed_app_installer_without_winget_is_not_reinstalled() {
    let e = env().await;
    fake::add_appinstaller(&e);
    mount(&e, &fake::appinstaller()).await;
    mount(&e, &vscode_pwa()).await;
    let ui = MemUi::yes();
    let mut sys = FakeSys::new(false);
    sys.winget = false;
    sys.installed = vec![fake::appinstaller_entry()];
    let mut a = args(&["Microsoft.VisualStudioCode"]);
    a.dry_run = true;
    install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert!(!t.contains("Microsoft.AppInstaller"), "{t}");
    assert!(t.contains("Microsoft.VisualStudioCode (1.90.0) (via winget) [admin]"), "{t}");
}

fn go_pwa() -> Pkg {
    Pkg { id: "GoLang.Go", version: "1.22.0", kind: Kind::Pwa, body: b"pwa".to_vec(), declared: None, expect_downloads: Some(0), deps: false, extra: "" }
}

/// O instalador saiu com 0, mas nada apareceu em Apps & Features: avisa, sem virar falha.
#[tokio::test]
async fn warns_when_the_installer_registered_nothing() {
    let e = env().await;
    mount(&e, &go()).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("aviso: o instalador de GoLang.Go terminou sem erro, mas o app não apareceu"), "{}", ui.text());
}

/// Portáteis são registrados pelo próprio Ulpio: sem aviso.
#[tokio::test]
async fn portable_install_has_no_registration_warning() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(!ui.text().contains("aviso: o instalador"), "{}", ui.text());
}

/// Entrada que o Ulpio grava para um portátil.
fn sqlite_entry(ver: &str) -> ArpEntry {
    ArpEntry {
        key_name: "Ulpio_SQLite.SQLite".into(),
        display_name: "SQLite".into(),
        scope: Scope::User,
        ulpio_id: Some("SQLite.SQLite".into()),
        ..vcredist_entry(ver)
    }
}

fn managed(id: &str, pinned: bool) -> ManagedPackage {
    ManagedPackage { id: id.into(), source: "winget".into(), alias: Some("x".into()), pinned, auto_pinned: false }
}

/// Na lista, mas desinstalado por fora: o `install` o traz de volta, com alias e pin.
#[tokio::test]
async fn managed_but_missing_is_installed_again() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    PackageDb { packages: vec![managed("SQLite.SQLite", true)] }.save(&e.paths.packages_file()).unwrap();
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(e.paths.bin_dir().join("sqlite3.exe").exists());
    let db = PackageDb::load(&e.paths.packages_file()).unwrap();
    assert_eq!(db.packages, vec![managed("SQLite.SQLite", true)]);
}

/// O Windows ainda lista o portátil, mas a pasta ou o comando foram apagados: o `doctor` acusa e o
/// `install` conserta, sem `--force`.
#[tokio::test]
async fn portable_deleted_by_hand_is_reported_and_restored() {
    use ulpio::commands::doctor::doctor;
    for folder_too in [true, false] {
        let e = env().await;
        mount(&e, &sqlite(portable_zip())).await;
        let mut sys = FakeSys::new(false);
        let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &MemUi::yes(), &sys).await.unwrap();
        assert_eq!(code, 0);
        let app = e.paths.apps_dir().join("SQLite.SQLite");
        sys.installed = vec![ArpEntry { install_location: Some(app.clone()), ..sqlite_entry("3.45.0") }];
        let ui = MemUi::default();
        doctor(&e.paths, &e.src, &ui, &sys).await.unwrap();
        assert!(ui.text().ends_with(":: Tudo certo"), "{}", ui.text());

        if folder_too {
            std::fs::remove_dir_all(&app).unwrap();
        }
        let cmd = e.paths.bin_dir().join("sqlite3.exe");
        std::fs::remove_file(&cmd).unwrap();
        let ui = MemUi::default();
        doctor(&e.paths, &e.src, &ui, &sys).await.unwrap();
        assert!(ui.text().contains("SQLite.SQLite está na lista, mas não foi encontrado"), "{}", ui.text());

        let ui = MemUi::yes();
        let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
        assert_eq!(code, 0, "{}", ui.text());
        assert!(cmd.exists(), "{}", ui.text());
        let ui = MemUi::default();
        doctor(&e.paths, &e.src, &ui, &sys).await.unwrap();
        assert!(ui.text().ends_with(":: Tudo certo"), "{}", ui.text());
    }
}

/// Já instalado por fora: passa a ser gerenciado, sem baixar nada.
#[tokio::test]
async fn already_installed_is_adopted() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![sqlite_entry("3.40.0")];
    let mut a = args(&["SQLite.SQLite"]);
    a.dry_run = true;
    install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert!(!e.paths.packages_file().exists(), "--dry-run não grava");

    let ui = MemUi::yes();
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("já estava instalado (3.40.0); agora é gerenciado") && t.contains("ulpio update SQLite.SQLite"), "{t}");
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").is_some());
}

#[tokio::test]
async fn force_reinstalls_what_is_present() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(1);
    mount(&e, &p).await;
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![sqlite_entry("3.45.0")];
    let mut a = args(&["SQLite.SQLite"]);
    a.force = true;
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("1 instalado"), "{}", ui.text());
}

/// `pacote@versão`: instala aquela versão e a fixa, para o `update` não desfazer a escolha.
#[tokio::test]
async fn specific_version_is_installed_and_pinned() {
    let e = env().await;
    mount_versions(&e, &sqlite(portable_zip()), &["3.44.0", "3.43.1"]).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["sqlite@3.44.0"]), &NeverChooser, &ui, &sys).await.unwrap();
    let t = ui.text();
    assert_eq!(code, 0, "{t}");
    assert!(t.contains("(3.44.0)") && t.contains("fixado nesta versão"), "{t}");
    assert_eq!(sys.arp_calls.lock().unwrap()[0].version, "3.44.0");
    let db = PackageDb::load(&e.paths.packages_file()).unwrap();
    let p = db.get("SQLite.SQLite").unwrap();
    assert!(p.pinned && !p.auto_pinned);
    assert_eq!(p.alias.as_deref(), Some("sqlite"));
}

/// A última versão, mesmo pedida pelo número, não é fixada.
#[tokio::test]
async fn naming_the_latest_version_does_not_pin() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    install(&e.paths, &e.src, args(&["sqlite@3.45.0"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(!PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").unwrap().pinned, "{}", ui.text());
}

#[tokio::test]
async fn unknown_version_lists_the_newest_ones() {
    let e = env().await;
    mount_versions(&e, &sqlite(portable_zip()), &["3.9.0", "3.44.0"]).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["sqlite@9.9"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("a versão 9.9 não existe no catálogo; as mais novas: 3.45.0, 3.44.0, 3.9.0"), "{}", ui.text());
}

/// Trocar a versão instalada exige decisão: instalar por cima pode falhar ou duplicar o app.
#[tokio::test]
async fn other_version_installed_is_refused_without_force() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount_versions(&e, &p, &["3.44.0"]).await;
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![sqlite_entry("3.45.0")];
    let code = install(&e.paths, &e.src, args(&["sqlite@3.44.0"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("já instalado na versão 3.45.0") && ui.text().contains("--force"), "{}", ui.text());
}

/// Dois pacotes do catálogo têm o ProductCode do Discord: não dá para saber qual está instalado, e
/// adotar o errado faria o `remove` desinstalar um app que o usuário não citou.
#[tokio::test]
async fn ambiguous_app_is_not_adopted() {
    let e = env().await;
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![ArpEntry { key_name: "Discord".into(), display_name: "Discord".into(), ulpio_id: None, ..sqlite_entry("1.0") }];
    install(&e.paths, &e.src, args(&["Discord.Discord"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(!ui.text().contains("já estava instalado"), "{}", ui.text());
    assert!(PackageDb::load(&e.paths.packages_file()).unwrap().get("Discord.Discord").is_none());
}

/// `pacote@versão` já instalado e gerenciado nessa versão: fica fixado, como a ajuda promete.
#[tokio::test]
async fn managed_package_at_the_wanted_version_is_pinned() {
    let e = env().await;
    let mut db = PackageDb::default();
    db.upsert(ManagedPackage { id: "SQLite.SQLite".into(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    db.save(&e.paths.packages_file()).unwrap();
    let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
    sys.installed = vec![sqlite_entry("3.40.0")];
    let pinned = || PackageDb::load(&e.paths.packages_file()).unwrap().get("SQLite.SQLite").unwrap().pinned;
    let mut a = args(&["SQLite.SQLite@3.40.0"]);
    a.dry_run = true;
    install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert!(!pinned());
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite@3.40.0"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert!(code == 0 && pinned(), "{}", ui.text());
}

/// O Ulpio não entra na própria lista: o `update` tentaria instalá-lo como um pacote e falharia.
#[tokio::test]
async fn ulpio_itself_is_not_a_package() {
    for name in ["ulpio", "Ulpio.Ulpio", "ulpio@0.8.0"] {
        for force in [false, true] {
            let e = env().await;
            let (ui, mut sys) = (MemUi::yes(), FakeSys::new(false));
            sys.installed = vec![fake::add_ulpio(&e).await];
            mount(&e, &sqlite(portable_zip())).await;
            let mut a = args(&[name, "SQLite.SQLite"]);
            a.force = force;
            let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
            let t = ui.text();
            assert_eq!(code, 0, "{t}");
            assert!(t.contains("é o próprio Ulpio") && t.contains("rode ulpio update"), "{t}");
            let db = PackageDb::load(&e.paths.packages_file()).unwrap();
            assert!(db.get("Ulpio.Ulpio").is_none() && db.get("SQLite.SQLite").is_some(), "{t}");
        }
    }
}
