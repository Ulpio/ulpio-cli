//! Testes do comando `install` de ponta a ponta: CDN e instaladores em wiremock,
//! `Ui` em memória e `SystemOps` falso (sem registro do Windows nem UAC).

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::sync::Mutex;
use std::sync::atomic::Ordering;

use fake::{
    FakeExec, FakeSys, Kind, MemUi, Pkg, VCREDIST, VCREDIST_CODE, add_vcredist, env, go, lint, mount, portable_zip, sqlite,
    vcredist,
};
use ulpio::catalog::manifest::Scope;
use ulpio::installed::ArpEntry;
use ulpio::commands::install::{InstallArgs, install};
use ulpio::resolve::NeverChooser;
use ulpio::select::{JobAction, WingetMode};
use ulpio::state::{ManagedPackage, PackageDb};

fn args(pkgs: &[&str]) -> InstallArgs {
    InstallArgs { pkgs: pkgs.iter().map(|s| s.to_string()).collect(), yes: true, ignore_hash: None, dry_run: false }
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
    assert!(ui.text().contains("Pronto: 1 instalados, 0 falhas, 0 pulados"), "{}", ui.text());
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
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0);
    let t = ui.text();
    assert!(t.contains("já gerenciado pelo Ulpio") && !t.contains("ulpio update"), "{t}");
    assert!(t.contains("1 pulados"), "{t}");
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
    assert!(ui.text().contains(":: 1 pacotes, 0 exigem admin"), "{}", ui.text());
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
    mount(&e, &go()).await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(true));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go", "SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("elevação negada"), "{}", ui.text());
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite") && !toml.contains("GoLang.Go"), "{toml}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn save_failure_still_prints_summary_and_exits_1() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    // `packages.toml.tmp` como diretório faz a gravação atômica falhar.
    std::fs::create_dir_all(e.paths.root.join("packages.toml.tmp")).unwrap();
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    let t = ui.text();
    assert!(t.contains("Pronto: 1 instalados, 1 falhas"), "{t}");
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
    assert!(t.contains(":: 1 pacotes"), "{t}");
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
    assert!(toml.contains(VCREDIST), "{toml}");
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
    assert!(t.contains("Pronto: 1 instalados, 1 falhas"), "{t}");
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
    assert!(t.contains(":: 1 pacotes, 1 exigem admin") && !t.contains("UAC"), "{t}");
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
    assert!(t.contains("Pronto: 1 instalados, 1 falhas"), "{t}");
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
