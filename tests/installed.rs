//! Inventário do registro (Uninstall) e normalização de nomes.

use std::path::PathBuf;

use ulpio::catalog::manifest::Scope;
use ulpio::exec::arp::{PortableArp, write_portable_entry};
use ulpio::installed::{
    ArpKey, UninstallInfo, normalize_name, normalize_publisher, open_uninstall_key, read_entries, read_uninstall_info,
};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// Chave base descartável; apagada no `Drop`, inclusive se o teste falhar.
struct TestBase {
    path: String,
    key: RegKey,
}

impl TestBase {
    fn new() -> TestBase {
        let path = format!(r"Software\ulpio-tests\{}", uuid::Uuid::new_v4());
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&path).unwrap();
        TestBase { path, key }
    }
}

impl Drop for TestBase {
    fn drop(&mut self) {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.path);
    }
}

#[test]
fn names() {
    assert_eq!(normalize_name("Zen Browser (x64 en-US)"), "zenbrowser");
    assert_eq!(normalize_name("Go Programming Language amd64 go1.27.4"), "goprogramminglanguage");
    assert_eq!(normalize_name("Git"), "git");
    // Versão com número de build: o índice do winget guarda só `curseforge`.
    assert_eq!(normalize_name("CurseForge 1.330.1-44697"), "curseforge");
    assert_eq!(normalize_name("Foo 1.2-beta"), "foo12beta");
}

#[test]
fn scope_groups_are_noise() {
    assert_eq!(normalize_name("Microsoft Visual Studio Code (User)"), "microsoftvisualstudiocode");
    assert_eq!(normalize_name("Foo (Machine)"), "foo");
    assert_eq!(normalize_name("Foo (all users)"), "foo");
    assert_eq!(normalize_name("Foo (Per-User)"), "foo");
    assert_eq!(normalize_name("Foo (per user)"), "foo");
    assert_eq!(normalize_name("Foo (User Edition)"), "foouseredition");
}

#[test]
fn publishers() {
    assert_eq!(normalize_publisher("Valve Corporation"), "valve");
    assert_eq!(normalize_publisher("Discord Inc."), "discord");
    assert_eq!(
        normalize_publisher("The Git Development Community"),
        "thegitdevelopmentcommunity"
    );
}

#[test]
fn reads_and_filters_entries() {
    let b = TestBase::new();
    let (git, _) = b.key.create_subkey("Git_is1").unwrap();
    git.set_value("DisplayName", &"Git").unwrap();
    git.set_value("DisplayVersion", &"2.56.1").unwrap();
    git.set_value("Publisher", &"").unwrap();
    git.set_value("DisplayIcon", &r#""C:\Program Files\Git\git-bash.exe",0"#).unwrap();
    git.set_value("InstallLocation", &r#""C:\Program Files\Git""#).unwrap();
    let (hidden, _) = b.key.create_subkey("Hidden").unwrap();
    hidden.set_value("DisplayName", &"Hidden").unwrap();
    hidden.set_value("SystemComponent", &1u32).unwrap();
    let (patch, _) = b.key.create_subkey("Patch").unwrap();
    patch.set_value("DisplayName", &"Patch").unwrap();
    patch.set_value("ParentKeyName", &"x").unwrap();
    let (noname, _) = b.key.create_subkey("NoName").unwrap();
    noname.set_value("DisplayVersion", &"1.0").unwrap();

    let entries = read_entries(&b.key, Scope::User, false);
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.key_name, "Git_is1");
    assert_eq!(e.display_name, "Git");
    assert_eq!(e.display_version.as_deref(), Some("2.56.1"));
    assert_eq!(e.publisher, None);
    assert_eq!(e.display_icon, Some(PathBuf::from(r"C:\Program Files\Git\git-bash.exe")));
    // Com aspas, a checagem de "em uso" não reconheceria os exes do app.
    assert_eq!(e.install_location, Some(PathBuf::from(r"C:\Program Files\Git")));
    assert_eq!(e.scope, Scope::User);
    assert_eq!(e.ulpio_id, None);
}

#[test]
fn reads_ulpio_marker() {
    let b = TestBase::new();
    let rec = PortableArp {
        id: "jqlang.jq".into(),
        name: "jq".into(),
        version: "1.8.2".into(),
        install_dir: PathBuf::from(r"C:\ulpio\apps\jqlang.jq"),
        ulpio_exe: PathBuf::from(r"C:\ulpio\ulpio.exe"),
    };
    write_portable_entry(&b.key, &rec).unwrap();
    let entries = read_entries(&b.key, Scope::User, false);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].ulpio_id.as_deref(), Some("jqlang.jq"));
    assert_eq!(entries[0].install_location, Some(PathBuf::from(r"C:\ulpio\apps\jqlang.jq")));
}

#[test]
fn reads_windows_installer_flag() {
    let b = TestBase::new();
    let (msi, _) = b.key.create_subkey("{23170F69-40C1-2702-2604-000001000000}").unwrap();
    msi.set_value("DisplayName", &"7-Zip 26.04 (x64 edition)").unwrap();
    msi.set_value("WindowsInstaller", &1u32).unwrap();
    let (exe, _) = b.key.create_subkey("7-Zip").unwrap();
    exe.set_value("DisplayName", &"7-Zip 26.06 (x64)").unwrap();
    let (zero, _) = b.key.create_subkey("Zero").unwrap();
    zero.set_value("DisplayName", &"Zero").unwrap();
    zero.set_value("WindowsInstaller", &0u32).unwrap();

    let entries = read_entries(&b.key, Scope::Machine, false);
    let msi_of = |k: &str| entries.iter().find(|e| e.key_name == k).unwrap().msi;
    assert!(msi_of("{23170F69-40C1-2702-2604-000001000000}"));
    assert!(!msi_of("7-Zip"));
    assert!(!msi_of("Zero"));
}

#[test]
fn reads_uninstall_strings_and_trims_empty() {
    let b = TestBase::new();
    let (k, _) = b.key.create_subkey("App").unwrap();
    k.set_value("DisplayName", &"App").unwrap();
    k.set_value("QuietUninstallString", &"  ").unwrap();
    k.set_value("UninstallString", &r#""C:\x\unins000.exe""#).unwrap();
    let entries = read_entries(&b.key, Scope::User, false);
    assert_eq!(
        entries[0].uninstall,
        UninstallInfo { quiet: None, command: Some(r#""C:\x\unins000.exe""#.into()) }
    );
}

#[test]
fn key_reports_hive_and_view() {
    let b = TestBase::new();
    let (k, _) = b.key.create_subkey("App").unwrap();
    k.set_value("DisplayName", &"App").unwrap();
    let e = &read_entries(&b.key, Scope::Machine, true)[0];
    assert!(e.wow32);
    assert_eq!(e.key(), ArpKey { machine: true, wow32: true, key_name: "App".into() });
    let e = &read_entries(&b.key, Scope::User, false)[0];
    assert_eq!(e.key(), ArpKey { machine: false, wow32: false, key_name: "App".into() });
}

#[test]
fn open_uninstall_key_rejects_empty_and_separators() {
    for name in ["", "  ", "a\\b", "a/b"] {
        let k = ArpKey { machine: false, wow32: false, key_name: name.into() };
        let err = open_uninstall_key(&k).err().unwrap_or_else(|| panic!("{name:?} aceito"));
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput, "{name:?}");
    }
}

#[test]
fn read_uninstall_info_none_for_missing_key() {
    let k = ArpKey { machine: false, wow32: false, key_name: format!("ulpio-inexistente-{}", uuid::Uuid::new_v4()) };
    assert_eq!(read_uninstall_info(&k), None);
}
