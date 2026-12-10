//! Fallback pelo `winget.exe`: argumentos montados pelo Ulpio (ID e versão validados) e
//! tradução do código de saída.

use ulpio::catalog::manifest::Scope;
use ulpio::exec::InstallOutcome;
use ulpio::exec::winget::{args, not_found_reason, outcome, valid_token};
use ulpio::select::{InstallJob, JobAction, Lane, WingetMode};

fn job(id: &str, version: &str, mode: WingetMode, scope: Option<Scope>) -> InstallJob {
    InstallJob {
        package_id: id.into(),
        version: version.into(),
        url: String::new(),
        sha256: [0; 32],
        file_ext: String::new(),
        action: JobAction::Winget { mode, scope },
        elevated: scope != Some(Scope::User),
        lane: Lane::Msi,
        success_codes: vec![0],
        auto_pin: false,
        fallback_reason: Some("tipo de instalador não suportado: Pwa".into()),
        after: Vec::new(),
    }
}

#[test]
fn args_are_fixed_and_validated() {
    let a = args(&job("Foo.Bar", "1.2", WingetMode::Install, Some(Scope::User))).unwrap();
    assert_eq!(
        a,
        [
            "install", "--id", "Foo.Bar", "--exact", "--version", "1.2", "--source", "winget", "--silent",
            "--disable-interactivity", "--accept-package-agreements", "--accept-source-agreements", "--scope", "user",
        ]
    );
    let a = args(&job("Foo.Bar", "1.2", WingetMode::Upgrade, Some(Scope::Machine))).unwrap();
    assert_eq!(a[0], "upgrade");
    assert_eq!(a[a.len() - 2..], ["--scope", "machine"]);
    let a = args(&job("Foo.Bar", "1.2", WingetMode::Install, None)).unwrap();
    assert!(!a.iter().any(|s| s == "--scope"), "{a:?}");

    assert_eq!(args(&job("Foo.Bar --override x", "1.2", WingetMode::Install, None)), None);
    assert_eq!(args(&job("Foo.Bar", "1.2\"", WingetMode::Install, None)), None);
    // Só jobs do winget têm argumentos do winget.
    let mut j = job("Foo.Bar", "1.2", WingetMode::Install, None);
    j.action = JobAction::Msix { nested: None };
    assert_eq!(args(&j), None);
}

#[test]
fn tokens_follow_the_id_pattern() {
    for ok in ["Foo.Bar", "7zip.7zip", "Foo-Bar_baz+1", "1.2.3-beta+4"] {
        assert!(valid_token(ok), "{ok}");
    }
    for bad in ["", ".Foo", "-Foo", "Foo Bar", "Foo\"", "Foo;calc", "Foo&Bar", "Foo/Bar", "Foo\\Bar", "Fóo"] {
        assert!(!valid_token(bad), "{bad}");
    }
}

#[test]
fn outcome_maps_codes() {
    assert_eq!(outcome(0), InstallOutcome::Success);
    assert_eq!(outcome(0x8A15_0109), InstallOutcome::SuccessRebootRequired);
    // O mesmo código visto como i32 negativo.
    assert_eq!(outcome(0x8A15_0109u32 as i32 as i64), InstallOutcome::SuccessRebootRequired);
    match outcome(1) {
        InstallOutcome::Failed { code: Some(1), reason } => assert!(reason.contains("0x00000001"), "{reason}"),
        other => panic!("inesperado: {other:?}"),
    }
    // "Reinicie e tente de novo": a instalação não aconteceu.
    match outcome(0x8A15_010A) {
        InstallOutcome::Failed { reason, .. } => assert!(reason.contains("0x8A15010A") && reason.contains("reinicie"), "{reason}"),
        other => panic!("inesperado: {other:?}"),
    }
    match outcome(0x8A15_0101u32 as i32 as i64) {
        InstallOutcome::Failed { code: Some(c), reason } => {
            assert_eq!(c, 0x8A15_0101);
            assert!(reason.starts_with("winget falhou (0x8A150101): "), "{reason}");
        }
        other => panic!("inesperado: {other:?}"),
    }
}

#[test]
fn reboot_initiated_counts_as_success_with_reboot() {
    // INSTALL_REBOOT_INITIATED: o instalador já pediu a reinicialização.
    assert_eq!(outcome(0x8A15_010B), InstallOutcome::SuccessRebootRequired);
    assert_eq!(outcome(0x8A15_010Bu32 as i32 as i64), InstallOutcome::SuccessRebootRequired);
}

#[test]
fn not_found_reason_suggests_repair() {
    assert_eq!(
        not_found_reason("x"),
        "instalador não suportado (x) e o winget não foi encontrado para o fallback; rode ulpio repair winget"
    );
}

#[test]
fn output_with_timeout_kills_slow_process() {
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "ping -n 30 127.0.0.1 >NUL"]);
    let t = std::time::Instant::now();
    assert!(ulpio::exec::winget::output_with_timeout(&mut cmd, std::time::Duration::from_millis(500)).is_none());
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
}

#[test]
fn output_with_timeout_returns_fast_output() {
    let mut cmd = std::process::Command::new("cmd");
    cmd.args(["/C", "echo v1.2.3"]);
    let out = ulpio::exec::winget::output_with_timeout(&mut cmd, std::time::Duration::from_secs(5)).unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "v1.2.3");
}
