use ulpio::catalog::manifest::{Arch, InstallerType, Scope, parse_manifest};
use ulpio::select::*;

fn load(n: &str) -> ulpio::catalog::manifest::Manifest {
    let p = format!("{}/tests/fixtures/manifests/{n}.yaml", env!("CARGO_MANIFEST_DIR"));
    parse_manifest(&std::fs::read_to_string(p).unwrap()).unwrap()
}
fn job(n: &str) -> InstallJob {
    let m = load(n);
    let i = select_installer(&m, Arch::X64, None).unwrap();
    build_job(&m, &i).unwrap()
}
fn args(j: &InstallJob) -> &str {
    match &j.action { JobAction::Run { raw_args, .. } => raw_args, _ => panic!("not run") }
}

#[test] fn discord_user_exe_unelevated() { let j = job("discord"); assert!(!j.elevated); assert_eq!(j.lane, Lane::Exe); assert!(j.auto_pin); assert_eq!(args(&j), ""); }
#[test] fn git_prefers_user_scope_but_elevates_because_elevates_self() {
    let j = job("git");
    assert!(matches!(&j.action, JobAction::Run{ raw_args, .. } if raw_args == "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER"));
    assert!(j.elevated);
}
#[test] fn go_is_msi_lane_elevated_machine() { let j = job("go"); assert!(j.lane == Lane::Msi && j.elevated); assert_eq!(j.file_ext, "msi"); }
#[test] fn zen_nullsoft_uses_manifest_silent_plus_custom() {
    let j = job("zen");
    assert_eq!(args(&j), "/S /PreventRebootRequired=true /DesktopShortcut=false");
    assert!(j.elevated);
}
#[test] fn claude_prefers_exe_over_msix() {
    let m = load("claude");
    let i = select_installer(&m, Arch::X64, None).unwrap();
    assert_eq!(i.installer_type, InstallerType::Exe);
    let j = build_job(&m, &i).unwrap();
    assert_eq!(args(&j), "--silent");
    assert!(!j.elevated);
    assert_eq!(j.lane, Lane::Exe, "Squirrel: dois ao mesmo tempo se corrompem");
}
#[test] fn generic_exe_goes_to_exe_lane_typed_installers_do_not() {
    assert_eq!(job("discord").lane, Lane::Exe);
    assert_eq!(job("git").lane, Lane::General, "inno");
    assert_eq!(job("zen").lane, Lane::General, "nullsoft");
    assert_eq!(job("go").lane, Lane::Msi);
}
#[test] fn sqlite_zip_portable_files() {
    let j = job("sqlite");
    match &j.action {
        JobAction::Portable { from_zip: true, files } => assert!(files.iter().any(|f| f.alias == "sqlite3")),
        a => panic!("{a:?}"),
    }
    assert!(!j.elevated);
}
#[test] fn steam_x86_on_x64_host_elevated() {
    let m = load("steam");
    let i = select_installer(&m, Arch::X64, None).unwrap();
    assert_eq!(i.arch, Arch::X86);
    assert!(build_job(&m, &i).unwrap().elevated);
}
#[test] fn no_installer_lists_skip_reasons() {
    let m = parse_manifest("PackageIdentifier: A.B\nPackageVersion: '1'\nInstallers:\n- Architecture: riscv64\n  InstallerType: exe\n  InstallerUrl: https://x/a.exe\n  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000\n").unwrap();
    let e = select_installer(&m, Arch::X64, None).unwrap_err().to_string();
    assert!(e.contains("x64") && e.contains("riscv64"), "{e}");
}
#[test] fn exe_without_silent_or_install_modes_errors() {
    let m = parse_manifest("PackageIdentifier: A.B\nPackageVersion: '1'\nInstallers:\n- Architecture: x64\n  InstallerType: exe\n  InstallerUrl: https://x/a.exe\n  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000\n").unwrap();
    let i = select_installer(&m, Arch::X64, None).unwrap();
    assert!(matches!(build_job(&m, &i), Err(SelectError::NoSilentSwitch)));
}

fn synth(items: &[(&str, &str, &str, &str)]) -> ulpio::catalog::manifest::Manifest {
    let mut y = String::from("PackageIdentifier: A.B\nPackageVersion: '1'\nInstallers:\n");
    for (arch, ty, scope, extra) in items {
        y += &format!("- Architecture: {arch}\n  InstallerType: {ty}\n  Scope: {scope}\n  InstallerUrl: https://x/a.{ty}\n  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000\n{extra}");
    }
    parse_manifest(&y).unwrap()
}
#[test] fn supported_machine_exe_beats_user_msix() {
    let m = synth(&[("x64", "msix", "user", ""), ("x64", "exe", "machine", "  InstallerSwitches:\n    Silent: /s\n")]);
    assert_eq!(select_installer(&m, Arch::X64, None).unwrap().installer_type, InstallerType::Exe);
}
#[test] fn falls_through_to_x86_nullsoft_when_x64_only_msix() {
    let m = synth(&[("x64", "msix", "user", ""), ("x86", "nullsoft", "user", "")]);
    let i = select_installer(&m, Arch::X64, None).unwrap();
    assert_eq!((i.arch, i.installer_type), (Arch::X86, InstallerType::Nullsoft));
}
#[test] fn msix_installer_builds_unelevated_job() {
    let m = synth(&[("x64", "msix", "machine", "")]);
    let j = build_job(&m, &select_installer(&m, Arch::X64, None).unwrap()).unwrap();
    assert_eq!(j.action, JobAction::Msix { nested: None });
    assert!(!j.elevated && j.lane == Lane::General);
    assert_eq!(j.file_ext, "msix");
    assert_eq!(j.success_codes, vec![0]);
}
#[test] fn appx_installer_builds_msix_job() {
    let m = synth(&[("x64", "appx", "", "")]);
    let j = build_job(&m, &select_installer(&m, Arch::X64, None).unwrap()).unwrap();
    // `synth` serve o instalador em `https://x/a.appx`: a extensão vem da URL.
    assert_eq!((j.action, j.file_ext.as_str()), (JobAction::Msix { nested: None }, "appx"));
}
#[test] fn msix_install_only_accepts_msix_on_update() {
    let m = synth(&[("x64", "msix", "machine", ""), ("x64", "exe", "machine", "  InstallerSwitches:\n    Silent: /s\n")]);
    let i = select_installer_for(&m, Arch::X64, Some(Scope::User), Some(Tech::Msix)).unwrap();
    assert_eq!(i.installer_type, InstallerType::Msix);
    let i = select_installer_for(&m, Arch::X64, Some(Scope::Machine), Some(Tech::NonMsi)).unwrap();
    assert_eq!(i.installer_type, InstallerType::Exe);
}
#[test] fn msix_manifest_cannot_update_exe_install() {
    let m = synth(&[("x64", "msix", "machine", "")]);
    let e = select_installer_for(&m, Arch::X64, Some(Scope::Machine), Some(Tech::NonMsi)).unwrap_err();
    assert!(matches!(&e, SelectError::NoInstallerForTech(t) if t == "exe"), "{e:?}");
}
#[test] fn exe_only_manifest_cannot_update_msix_install() {
    let m = synth(&[("x64", "exe", "user", "  InstallerSwitches:\n    Silent: /s\n")]);
    let e = select_installer_for(&m, Arch::X64, Some(Scope::User), Some(Tech::Msix)).unwrap_err();
    assert!(matches!(&e, SelectError::NoInstallerForTech(t) if t == "msix"), "{e:?}");
}
#[test] fn exe_is_preferred_to_msix_across_arch() {
    let m = synth(&[("x64", "msix", "user", ""), ("x86", "nullsoft", "user", "")]);
    assert_eq!(select_installer(&m, Arch::X64, None).unwrap().installer_type, InstallerType::Nullsoft);
}

#[test] fn elevation_prohibited_never_elevates() {
    let extra = "  ElevationRequirement: elevationProhibited\n  InstallerSwitches:\n    Silent: /s\n";
    for scope in ["", "machine"] {
        let m = synth(&[("x64", "exe", scope, extra)]);
        assert!(!build_job(&m, &select_installer(&m, Arch::X64, None).unwrap()).unwrap().elevated, "scope={scope:?}");
    }
}

fn scoped(root_scope: &str, scopes: &[&str]) -> ulpio::catalog::manifest::Manifest {
    let mut y = format!("PackageIdentifier: A.B\nPackageVersion: 1.0\nInstallerType: exe\n{root_scope}InstallerSwitches:\n  Silent: /S\nInstallers:\n");
    for s in scopes {
        let sc = if s.is_empty() { String::new() } else { format!("  Scope: {s}\n") };
        y += &format!("- Architecture: x64\n{sc}  InstallerUrl: https://x/{s}.exe\n  InstallerSha256: {}\n", "00".repeat(32));
    }
    parse_manifest(&y).unwrap()
}
#[test] fn machine_scope_keeps_machine_installer() {
    let m = scoped("", &["user", "machine"]);
    assert_eq!(select_installer(&m, Arch::X64, Some(Scope::Machine)).unwrap().scope, Some(Scope::Machine));
    assert_eq!(select_installer(&m, Arch::X64, None).unwrap().scope, Some(Scope::User));
}
#[test] fn user_only_manifest_cannot_update_machine_install() {
    let m = scoped("", &["user"]);
    let e = select_installer(&m, Arch::X64, Some(Scope::Machine)).unwrap_err();
    assert!(matches!(&e, SelectError::NoInstallerForScope(s) if s == "machine"));
    assert_eq!(e.to_string(), "nenhum instalador para o escopo machine");
}
#[test] fn unscoped_installer_fits_any_scope() {
    let m = scoped("", &[""]);
    assert!(select_installer(&m, Arch::X64, Some(Scope::User)).is_ok());
    assert!(select_installer(&m, Arch::X64, Some(Scope::Machine)).is_ok());
}
#[test] fn wanted_scope_beats_unscoped() {
    let m = scoped("", &["", "machine"]);
    assert_eq!(select_installer(&m, Arch::X64, Some(Scope::Machine)).unwrap().scope, Some(Scope::Machine));
}

fn unscoped(ty: &str, extra: &str) -> ulpio::catalog::manifest::Manifest {
    parse_manifest(&format!(
        "PackageIdentifier: A.B\nPackageVersion: 1.0\nInstallerType: {ty}\n{extra}Installers:\n- Architecture: x64\n  InstallerUrl: https://x/a.{ty}\n  InstallerSha256: {}\n",
        "00".repeat(32)
    ))
    .unwrap()
}
fn scoped_job(m: &ulpio::catalog::manifest::Manifest, s: Scope) -> InstallJob {
    let i = select_installer(m, Arch::X64, Some(s)).unwrap();
    build_job_for_scope(m, &i, Some(s)).unwrap()
}
#[test] fn user_scope_inno_unscoped_adds_currentuser_unelevated() {
    let m = unscoped("inno", "");
    let j = scoped_job(&m, Scope::User);
    assert_eq!(args(&j), "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER");
    assert!(!j.elevated);
    // Sem escopo forçado (install), nada muda.
    let plain = build_job(&m, &select_installer(&m, Arch::X64, None).unwrap()).unwrap();
    assert_eq!(args(&plain), "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART");
    assert!(plain.elevated);
}
#[test] fn machine_scope_inno_unscoped_adds_allusers_elevated() {
    let j = scoped_job(&unscoped("inno", ""), Scope::Machine);
    assert_eq!(args(&j), "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /ALLUSERS");
    assert!(j.elevated);
}
#[test] fn user_scope_msi_adds_per_user_properties() {
    let j = scoped_job(&unscoped("msi", ""), Scope::User);
    assert_eq!(args(&j), "/quiet /norestart ALLUSERS=2 MSIINSTALLPERUSER=1");
    assert!(!j.elevated);
    let w = scoped_job(&unscoped("wix", ""), Scope::User);
    assert_eq!(args(&w), "/quiet /norestart ALLUSERS=2 MSIINSTALLPERUSER=1");
}
#[test] fn user_scope_does_not_duplicate_flags() {
    let m = unscoped("inno", "InstallerSwitches:\n  Custom: /currentuser /NOICONS\n");
    assert_eq!(args(&scoped_job(&m, Scope::User)), "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /currentuser /NOICONS");
    let m = unscoped("msi", "InstallerSwitches:\n  Custom: ALLUSERS=2\n");
    assert_eq!(args(&scoped_job(&m, Scope::User)), "/quiet /norestart MSIINSTALLPERUSER=1 ALLUSERS=2");
}
#[test] fn user_scope_still_elevates_when_required() {
    let j = scoped_job(&unscoped("inno", "ElevationRequirement: elevationRequired\n"), Scope::User);
    assert!(j.elevated);
}

fn msi_and_nullsoft() -> ulpio::catalog::manifest::Manifest {
    synth(&[("x64", "msi", "machine", ""), ("x64", "nullsoft", "machine", "")])
}
#[test] fn msi_installation_keeps_msi_installer() {
    let m = msi_and_nullsoft();
    let i = select_installer_for(&m, Arch::X64, Some(Scope::Machine), Some(Tech::Msi)).unwrap();
    assert_eq!(i.installer_type, InstallerType::Msi);
}
#[test] fn non_msi_installation_keeps_non_msi_installer() {
    let m = msi_and_nullsoft();
    let i = select_installer_for(&m, Arch::X64, Some(Scope::Machine), Some(Tech::NonMsi)).unwrap();
    assert_eq!(i.installer_type, InstallerType::Nullsoft);
}
#[test] fn msi_installation_rejects_burn_bundle() {
    let m = synth(&[("x64", "burn", "machine", "")]);
    let e = select_installer_for(&m, Arch::X64, Some(Scope::Machine), Some(Tech::Msi)).unwrap_err();
    assert!(matches!(&e, SelectError::NoInstallerForTech(t) if t == "msi"), "{e:?}");
}
#[test] fn tech_constraint_falls_back_across_arch() {
    let m = synth(&[("x64", "nullsoft", "machine", ""), ("x86", "msi", "machine", "")]);
    let i = select_installer_for(&m, Arch::X64, Some(Scope::Machine), Some(Tech::Msi)).unwrap();
    assert_eq!((i.arch, i.installer_type), (Arch::X86, InstallerType::Msi));
}
#[test] fn msi_only_manifest_cannot_update_exe_install() {
    let m = synth(&[("x64", "msi", "machine", ""), ("x64", "wix", "machine", "")]);
    let e = select_installer_for(&m, Arch::X64, Some(Scope::Machine), Some(Tech::NonMsi)).unwrap_err();
    assert!(matches!(&e, SelectError::NoInstallerForTech(t) if t == "exe"), "{e:?}");
    assert_eq!(e.to_string(), "sem instalador compatível com a instalação atual (exe)");
}
#[test] fn no_tech_constraint_keeps_install_behavior() {
    let m = msi_and_nullsoft();
    let a = select_installer_for(&m, Arch::X64, None, None).unwrap();
    let b = select_installer(&m, Arch::X64, None).unwrap();
    assert_eq!(a.installer_type, b.installer_type);
}

// --- fallback pelo winget ---

#[test] fn still_unsupported_types_are_unsupported() {
    // `Unsupported` é o gatilho do fallback: PWA, fonte e zip sem portátil aninhado.
    for (ty, extra, name) in [("pwa", "", "Pwa"), ("font", "", "Font"), ("zip", "NestedInstallerType: exe\n", "Zip")] {
        let m = unscoped(ty, extra);
        match select_installer(&m, Arch::X64, None) {
            Err(SelectError::Unsupported(t)) => assert_eq!(t, name),
            other => panic!("{ty}: {other:?}"),
        }
    }
}
#[test] fn fallback_job_only_for_eligible_errors() {
    let m = unscoped("pwa", "");
    let err = select_installer(&m, Arch::X64, None).unwrap_err();
    let j = fallback_job(&m, &err, WingetMode::Install, None).unwrap();
    assert_eq!(j.action, JobAction::Winget { mode: WingetMode::Install, scope: None });
    assert_eq!((j.package_id.as_str(), j.version.as_str()), ("A.B", "1.0"));
    assert_eq!((j.url.as_str(), j.sha256, j.file_ext.as_str()), ("", [0; 32], ""));
    assert!(j.lane == Lane::Msi && j.elevated && !j.auto_pin);
    assert_eq!(j.success_codes, vec![0]);
    assert_eq!(j.fallback_reason.as_deref(), Some("tipo de instalador não suportado: Pwa"));

    let user = fallback_job(&m, &SelectError::NoSilentSwitch, WingetMode::Upgrade, Some(Scope::User)).unwrap();
    assert!(!user.elevated);
    assert_eq!(user.action, JobAction::Winget { mode: WingetMode::Upgrade, scope: Some(Scope::User) });
    let machine = fallback_job(&m, &SelectError::NoInstaller { arch: "x64".into(), reasons: vec![] }, WingetMode::Install, Some(Scope::Machine));
    assert!(machine.unwrap().elevated);

    // Escopo ou tecnologia incompatível nunca vira fallback (o app duplicaria).
    assert!(fallback_job(&m, &SelectError::NoInstallerForScope("user".into()), WingetMode::Upgrade, None).is_none());
    assert!(fallback_job(&m, &SelectError::NoInstallerForTech("msi".into()), WingetMode::Upgrade, None).is_none());
}
#[test] fn fallback_job_auto_pins_known_self_updating_ids() {
    let mut m = unscoped("pwa", "");
    m.package_identifier = "Discord.Discord".into();
    let j = fallback_job(&m, &SelectError::Unsupported("Pwa".into()), WingetMode::Install, None).unwrap();
    assert!(j.auto_pin);
}
#[test] fn usable_msix_beats_exe_without_silent_switch() {
    // Exe sem `Silent` nem `InstallModes` não monta job (NoSilentSwitch): o MSIX ganha.
    let m = synth(&[("x64", "exe", "machine", ""), ("x64", "msix", "user", "")]);
    let i = select_installer(&m, Arch::X64, None).unwrap();
    assert_eq!(i.installer_type, InstallerType::Msix);
    assert_eq!(build_job(&m, &i).unwrap().action, JobAction::Msix { nested: None });
    // Exe com `InstallModes: [silent]` monta job: continua preferido.
    let m = synth(&[("x64", "msix", "user", ""), ("x64", "exe", "machine", "  InstallModes:\n  - silent\n")]);
    assert_eq!(select_installer(&m, Arch::X64, None).unwrap().installer_type, InstallerType::Exe);
    // Só o exe sem switch: ele é escolhido e o build falha (fallback do winget, como antes).
    let m = synth(&[("x64", "exe", "machine", "")]);
    let i = select_installer(&m, Arch::X64, None).unwrap();
    assert!(matches!(build_job(&m, &i), Err(SelectError::NoSilentSwitch)));
}
#[test] fn msix_file_ext_follows_the_url() {
    let with_url = |ty: &str, url: &str| {
        let y = format!("PackageIdentifier: A.B\nPackageVersion: '1'\nInstallers:\n- Architecture: x64\n  InstallerType: {ty}\n  InstallerUrl: {url}\n  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000\n");
        let m = parse_manifest(&y).unwrap();
        build_job(&m, &select_installer(&m, Arch::X64, None).unwrap()).unwrap().file_ext
    };
    assert_eq!(with_url("msix", "https://x/Terminal.msixbundle"), "msixbundle");
    assert_eq!(with_url("msix", "https://x/App.MsixBundle?v=1#frag"), "msixbundle");
    assert_eq!(with_url("appx", "https://x/App.AppxBundle"), "appxbundle");
    assert_eq!(with_url("appx", "https://x/App.appx"), "appx");
    assert_eq!(with_url("msix", "https://x/App.MSIX"), "msix");
    assert_eq!(with_url("msix", "https://x/download?id=42"), "msix");
    assert_eq!(with_url("msix", "https://x/app.zip"), "msix");
}

fn zip_nested(files: &[&str], ty: &str) -> ulpio::catalog::manifest::Manifest {
    let mut y = String::from("PackageIdentifier: Microsoft.VCLibs.Desktop.14\nPackageVersion: '14.0'\nInstallers:\n- Architecture: x64\n  InstallerType: zip\n  NestedInstallerType: ");
    y += ty;
    y += "\n  NestedInstallerFiles:\n";
    for f in files {
        y += &format!("  - RelativeFilePath: {f}\n");
    }
    y += "  InstallerUrl: https://x/VCLibs.zip\n  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000\n";
    parse_manifest(&y).unwrap()
}
#[test] fn zip_with_nested_appx_is_msix_job() {
    let m = zip_nested(&["x64/Foo_1.0_x64.appx"], "appx");
    let i = select_installer(&m, Arch::X64, None).unwrap();
    let j = build_job(&m, &i).unwrap();
    assert_eq!(j.action, JobAction::Msix { nested: Some("x64/Foo_1.0_x64.appx".into()) });
    assert_eq!(j.file_ext, "zip");
    assert!(!j.elevated && j.lane == Lane::General);
    assert_eq!(j.success_codes, vec![0]);
    // No update conta como MSIX.
    assert!(select_installer_for(&m, Arch::X64, Some(Scope::User), Some(Tech::Msix)).is_ok());
    assert!(select_installer_for(&m, Arch::X64, Some(Scope::User), Some(Tech::NonMsi)).is_err());
}
#[test] fn zip_with_nested_msix_is_msix_job() {
    let m = zip_nested(&["a.msix"], "msix");
    let j = build_job(&m, &select_installer(&m, Arch::X64, None).unwrap()).unwrap();
    assert_eq!((j.action, j.file_ext.as_str()), (JobAction::Msix { nested: Some("a.msix".into()) }, "zip"));
}
#[test] fn zip_with_two_nested_appx_stays_unsupported() {
    let m = zip_nested(&["x64/A.appx", "x64/B.appx"], "appx");
    assert!(matches!(select_installer(&m, Arch::X64, None), Err(SelectError::Unsupported(_))));
}

fn synth_job(ty: &str, silent: &str) -> InstallJob {
    let m = synth(&[("x64", ty, "machine", &format!("  InstallerSwitches:\n    Silent: {silent}\n"))]);
    build_job(&m, &select_installer(&m, Arch::X64, None).unwrap()).unwrap()
}
/// Um `Silent` do manifest sem `/NORESTART` não pode reiniciar o PC no meio do lote.
#[test] fn manifest_silent_without_norestart_gets_it_added() {
    assert_eq!(args(&synth_job("inno", "/VERYSILENT")), "/VERYSILENT /NORESTART /ALLUSERS");
    assert_eq!(args(&synth_job("msi", "/qn")), "/qn /norestart");
    assert_eq!(args(&synth_job("wix", "/quiet")), "/quiet /norestart");
    assert_eq!(args(&synth_job("burn", "/quiet")), "/quiet /norestart");
}
#[test] fn norestart_already_present_is_not_duplicated() {
    assert_eq!(args(&synth_job("inno", "/verysilent /norestart")), "/verysilent /norestart /ALLUSERS");
    assert_eq!(args(&synth_job("msi", "/qn REBOOT=ReallySuppress")), "/qn REBOOT=ReallySuppress");
    assert_eq!(args(&synth_job("msi", "/quiet /promptrestart")), "/quiet /promptrestart");
    assert_eq!(args(&synth_job("msi", "/quiet /forcerestart")), "/quiet /forcerestart");
}
#[test] fn nullsoft_and_exe_switches_are_left_alone() {
    assert_eq!(args(&synth_job("nullsoft", "/S")), "/S");
    assert_eq!(args(&synth_job("exe", "/s")), "/s");
}

/// Firefox/Thunderbird: um instalador por idioma, mesma arquitetura e escopo.
fn localized(locales: &[Option<&str>], x86_ptbr: bool) -> ulpio::catalog::manifest::Manifest {
    let mut y = "PackageIdentifier: A.B\nPackageVersion: 1.0\nInstallerType: nullsoft\nInstallers:\n".to_string();
    for (n, l) in locales.iter().enumerate() {
        y += &format!("- Architecture: x64\n  InstallerUrl: https://x/{n}.exe\n  InstallerSha256: {}\n", "00".repeat(32));
        if let Some(l) = l {
            y += &format!("  InstallerLocale: {l}\n");
        }
    }
    if x86_ptbr {
        y += &format!("- Architecture: x86\n  InstallerLocale: pt-BR\n  InstallerUrl: https://x/x86.exe\n  InstallerSha256: {}\n", "00".repeat(32));
    }
    parse_manifest(&y).unwrap()
}

fn picked(m: &ulpio::catalog::manifest::Manifest, user: &str) -> Option<String> {
    select_installer_in(m, Arch::X64, None, None, user).unwrap().locale
}

#[test]
fn installer_locale_follows_the_user_language() {
    let m = localized(&[Some("de"), Some("en-US"), Some("pt-PT"), Some("pt-BR")], false);
    assert_eq!(picked(&m, "pt-BR").as_deref(), Some("pt-BR"));
    // Mesmo idioma de outro país vem antes do inglês.
    assert_eq!(picked(&localized(&[Some("en-US"), Some("pt-PT")], false), "pt-BR").as_deref(), Some("pt-PT"));
    // Idioma sem instalador próprio: inglês, não o primeiro da lista.
    assert_eq!(picked(&m, "ja-JP").as_deref(), Some("en-US"));
    // Sem idioma declarado (multilíngue) vence um inglês quando o do usuário não existe.
    assert_eq!(picked(&localized(&[Some("en-US"), None], false), "ja-JP"), None);
    // A arquitetura continua mandando: x64 em inglês antes de x86 no idioma do usuário.
    assert_eq!(picked(&localized(&[Some("en-US")], true), "pt-BR").as_deref(), Some("en-US"));
}

#[test]
fn locale_rank_orders_like_winget() {
    assert_eq!(locale_rank(Some("PT-br"), "pt-BR"), 0);
    assert_eq!(locale_rank(Some("pt"), "pt-BR"), 1);
    assert_eq!(locale_rank(None, "pt-BR"), 2);
    assert_eq!(locale_rank(Some("en-GB"), "pt-BR"), 3);
    assert_eq!(locale_rank(Some("fr-FR"), "pt-BR"), 4);
    // Sem idioma do usuário: sem declarado, depois inglês.
    assert_eq!(locale_rank(Some("pt-BR"), ""), 4);
    assert_eq!(locale_rank(Some("en-US"), ""), 3);
}

/// Alguns manifests trazem o `.exe` no nome do comando: o link seria `yq.exe.exe`.
#[test]
fn command_alias_drops_the_exe_suffix() {
    let alias_of = |body: &str| {
        let y = format!(
            "PackageIdentifier: A.B\nPackageVersion: '1'\nInstallers:\n- Architecture: x64\n{body}  InstallerUrl: https://x/a\n  InstallerSha256: {}\n",
            "0".repeat(64)
        );
        let m = parse_manifest(&y).unwrap();
        let i = select_installer(&m, Arch::X64, None).unwrap();
        match build_job(&m, &i).unwrap().action {
            JobAction::Portable { files, .. } => files[0].alias.clone(),
            a => panic!("{a:?}"),
        }
    };
    assert_eq!(alias_of("  InstallerType: portable\n  Commands:\n  - yq.EXE\n"), "yq");
    assert_eq!(
        alias_of("  InstallerType: zip\n  NestedInstallerType: portable\n  NestedInstallerFiles:\n  - RelativeFilePath: yq_win.exe\n    PortableCommandAlias: yq.exe\n"),
        "yq"
    );
}
