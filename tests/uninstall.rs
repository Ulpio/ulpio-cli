use ulpio::catalog::manifest::{InstallerType, Scope};
use ulpio::exec::uninstall::*;
use ulpio::installed::{ArpEntry, UninstallInfo};

fn entry(key_name: &str, msi: bool, quiet: Option<&str>, command: Option<&str>) -> ArpEntry {
    ArpEntry {
        key_name: key_name.into(),
        display_name: "App".into(),
        display_version: None,
        publisher: None,
        install_location: None,
        display_icon: None,
        scope: Scope::Machine,
        ulpio_id: None,
        msi,
        wow32: false,
        msix: None,
        uninstall: UninstallInfo { quiet: quiet.map(Into::into), command: command.map(Into::into) },
    }
}

#[test]
fn ulpio_portable_wins() {
    let mut e = entry("Ulpio_jqlang.jq", false, None, None);
    e.ulpio_id = Some("jqlang.jq".into());
    assert_eq!(plan_uninstall(&e, None), Ok(UninstallAction::Portable));
}

#[test]
fn winget_portable_is_refused_with_hint() {
    let e = entry("jq_Microsoft.Winget.Source_8wekyb3d8bbwe", false, None, None);
    assert!(plan_uninstall(&e, None).unwrap_err().contains("winget uninstall"));
}

#[test]
fn quiet_string_preferred_over_everything_else() {
    let e = entry("{23170F69-40C1-2702-2606-000001000000}", true, Some("\"C:\\a\\u.exe\" /q"), None);
    assert_eq!(plan_uninstall(&e, None), Ok(UninstallAction::Quiet { key: e.key() }));
}

#[test]
fn msi_uses_product_code_from_key() {
    let e = entry("{23170F69-40C1-2702-2606-000001000000}", true, None, Some("MsiExec.exe /I{x}"));
    assert_eq!(
        plan_uninstall(&e, None),
        Ok(UninstallAction::Msi { product_code: "{23170F69-40C1-2702-2606-000001000000}".into() })
    );
}

#[test]
fn inno_detected_by_key_suffix() {
    let e = entry("Git_is1", false, None, Some("\"C:\\Git\\unins000.exe\""));
    assert_eq!(
        plan_uninstall(&e, None),
        Ok(UninstallAction::Command { key: e.key(), switches: "/VERYSILENT /SUPPRESSMSGBOXES /NORESTART".into() })
    );
}

#[test]
fn nullsoft_from_manifest_type() {
    let e = entry("Steam", false, None, Some("\"C:\\Steam\\uninstall.exe\""));
    assert_eq!(
        plan_uninstall(&e, Some(&InstallerType::Nullsoft)),
        Ok(UninstallAction::Command { key: e.key(), switches: "/S".into() })
    );
}

#[test]
fn plain_exe_without_quiet_is_refused() {
    let e = entry("Steam", false, None, Some("\"C:\\Steam\\uninstall.exe\""));
    assert!(plan_uninstall(&e, Some(&InstallerType::Exe)).unwrap_err().contains("silenciosa"));
    let e = entry("Steam", false, None, None);
    assert!(plan_uninstall(&e, None).unwrap_err().contains("sem comando"));
}

#[test]
fn needs_type_only_when_undecided() {
    assert!(!needs_installer_type(&entry("Git_is1", false, None, Some("x"))));
    assert!(needs_installer_type(&entry("Steam", false, None, Some("x"))));
}

#[test]
fn split_quoted_and_unquoted() {
    assert_eq!(
        split_command(r#""C:\Program Files\Git\unins000.exe" /x"#),
        Some((r"C:\Program Files\Git\unins000.exe".into(), "/x".into()))
    );
    assert_eq!(
        split_command(r"C:\Program Files\Steam\uninstall.exe"),
        Some((r"C:\Program Files\Steam\uninstall.exe".into(), "".into()))
    );
    assert_eq!(split_command("rundll32 foo"), None);
}

#[test]
fn known_switches_cover_every_silent_output_and_unknown_is_refused() {
    for t in [InstallerType::Inno, InstallerType::Nullsoft, InstallerType::Burn] {
        assert!(KNOWN_UNINSTALL_SWITCHES.contains(&silent_uninstall_switches(&t).unwrap()), "{t:?}");
    }
    let e = entry("Steam", false, None, None);
    let info = UninstallInfo { quiet: None, command: Some("\"C:\\a\\un.exe\"".into()) };
    for sw in ["/i x.msi /qn", ""] {
        let job = UninstallJob {
            package_id: "Valve.Steam".into(),
            action: UninstallAction::Command { key: e.key(), switches: sw.into() },
            elevated: true,
        };
        let err = uninstall_command(&job, Some(&info), std::path::Path::new("C:\\l.log")).unwrap_err();
        assert_eq!(err, "switches de desinstalação não permitidos");
    }
}

#[test]
fn command_appends_switches_and_missing_key_fails() {
    let e = entry("Steam", false, None, None);
    let job = UninstallJob {
        package_id: "Valve.Steam".into(),
        action: UninstallAction::Command { key: e.key(), switches: "/S".into() },
        elevated: true,
    };
    let info = UninstallInfo { quiet: None, command: Some("\"C:\\a\\un.exe\" _?=C:\\a".into()) };
    let log = std::path::Path::new("C:\\l.log");
    let (prog, args) = uninstall_command(&job, Some(&info), log).unwrap();
    assert_eq!(prog, std::path::PathBuf::from("C:\\a\\un.exe"));
    assert_eq!(args, "_?=C:\\a /S");
    assert!(uninstall_command(&job, None, log).unwrap_err().contains("não está mais registrado"));
}

#[test]
fn msi_command_uses_msiexec() {
    let job = UninstallJob {
        package_id: "7zip.7zip".into(),
        action: UninstallAction::Msi { product_code: "{23170F69-40C1-2702-2606-000001000000}".into() },
        elevated: true,
    };
    let (prog, args) = uninstall_command(&job, None, std::path::Path::new("C:\\l.log")).unwrap();
    assert_eq!(prog, ulpio::exec::msiexec_path());
    assert!(prog.is_absolute() && prog.ends_with(r"System32\msiexec.exe"), "{prog:?}");
    assert_eq!(args, "/x {23170F69-40C1-2702-2606-000001000000} /qn /norestart /l*v \"C:\\l.log\"");
}

#[test]
fn non_guid_product_code_is_refused() {
    let job = UninstallJob {
        package_id: "X.Y".into(),
        action: UninstallAction::Msi { product_code: "x /i evil.msi".into() },
        elevated: true,
    };
    assert!(uninstall_command(&job, None, std::path::Path::new("C:\\l.log")).is_err());
}

#[test]
fn quiet_command_is_split_and_env_expanded() {
    let e = entry("Squirrel", false, Some("x"), None);
    let job = UninstallJob {
        package_id: "A.B".into(),
        action: UninstallAction::Quiet { key: e.key() },
        elevated: false,
    };
    let info = UninstallInfo { quiet: Some("\"%SystemRoot%\\x\\un.exe\" /S".into()), command: None };
    let (prog, args) = uninstall_command(&job, Some(&info), std::path::Path::new("l")).unwrap();
    let root = std::env::var("SystemRoot").unwrap();
    let p = prog.to_string_lossy().to_string();
    assert!(p.starts_with(&root) && !p.contains('%'), "{p}");
    assert_eq!(args, "/S");
    let bad = UninstallInfo { quiet: Some("\"%NOPE_ULPIO_X%\\un.exe\"".into()), command: None };
    assert!(uninstall_command(&job, Some(&bad), std::path::Path::new("l")).unwrap_err().contains("variável de ambiente desconhecida"));
}

#[test]
fn run_uninstall_failures() {
    use ulpio::exec::InstallOutcome;
    use ulpio::installed::ArpKey;
    let d = tempfile::tempdir().unwrap();
    let paths = ulpio::paths::Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let key = ArpKey { machine: false, wow32: false, key_name: "UlpioNoSuchKey_9f3a1c".into() };
    for action in [
        UninstallAction::Quiet { key: key.clone() },
        UninstallAction::Command { key: key.clone(), switches: "/S".into() },
    ] {
        let job = UninstallJob { package_id: "A.B".into(), action, elevated: false };
        match run_uninstall(&paths, &job) {
            InstallOutcome::Failed { reason, .. } => assert!(reason.contains("não está mais registrado"), "{reason}"),
            o => panic!("{o:?}"),
        }
    }
    for id in ["..", "a\\b"] {
        let job = UninstallJob { package_id: id.into(), action: UninstallAction::Portable, elevated: false };
        assert!(matches!(run_uninstall(&paths, &job), InstallOutcome::Failed { .. }), "{id}");
    }
}

#[test]
fn run_uninstall_portable_succeeds() {
    use ulpio::exec::InstallOutcome;
    use ulpio::select::PortableFile;
    let d = tempfile::tempdir().unwrap();
    let paths = ulpio::paths::Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let src = d.path().join("dl.exe");
    std::fs::write(&src, b"bin").unwrap();
    let files = [PortableFile { rel_path: None, alias: "tool".into() }];
    ulpio::exec::portable::install(&paths, "P.A", &files, &src, false).unwrap();
    let job = UninstallJob { package_id: "P.A".into(), action: UninstallAction::Portable, elevated: false };
    assert_eq!(run_uninstall(&paths, &job), InstallOutcome::Success);
    assert!(!paths.apps_dir().join("P.A").exists());
    assert!(!paths.bin_dir().join("tool.exe").exists());
}

#[test]
fn msix_entry_plans_msix_removal_first() {
    let mut e = entry("Microsoft.WindowsTerminal_1.25.3131.0_x64__8wekyb3d8bbwe", false, Some("x.exe /S"), None);
    e.msix = Some("Microsoft.WindowsTerminal_8wekyb3d8bbwe".into());
    e.ulpio_id = Some("A.B".into());
    assert_eq!(
        plan_uninstall(&e, None),
        Ok(UninstallAction::Msix { full_name: "Microsoft.WindowsTerminal_1.25.3131.0_x64__8wekyb3d8bbwe".into() })
    );
    assert!(!needs_installer_type(&e));
}
