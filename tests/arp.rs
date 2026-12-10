//! Entrada de apps portáteis em Apps & Features, sob uma chave de teste em HKCU.

use std::path::PathBuf;

use ulpio::exec::arp::{PortableArp, clear_legacy_no_remove, delete_portable_entry, write_portable_entry};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};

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

fn rec(version: &str) -> PortableArp {
    PortableArp {
        id: "jqlang.jq".into(),
        name: "jq".into(),
        version: version.into(),
        install_dir: PathBuf::from(r"C:\ulpio\apps\jqlang.jq"),
        ulpio_exe: PathBuf::from(r"C:\ulpio\ulpio.exe"),
    }
}

#[test]
fn writes_entry_with_package_marker() {
    let b = TestBase::new();
    write_portable_entry(&b.key, &rec("1.8.2")).unwrap();
    let k = b.key.open_subkey_with_flags("Ulpio_jqlang.jq", KEY_READ).unwrap();
    assert_eq!(k.get_value::<String, _>("DisplayVersion").unwrap(), "1.8.2");
    assert_eq!(k.get_value::<String, _>("DisplayName").unwrap(), "jq");
    assert_eq!(k.get_value::<String, _>("Publisher").unwrap(), "Ulpio");
    assert_eq!(k.get_value::<String, _>("UlpioPackageId").unwrap(), "jqlang.jq");
    assert_eq!(
        k.get_value::<String, _>("InstallLocation").unwrap(),
        r"C:\ulpio\apps\jqlang.jq"
    );
    assert_eq!(k.get_value::<u32, _>("NoModify").unwrap(), 1);
    assert_eq!(k.get_value::<u32, _>("NoRepair").unwrap(), 1);
    // A entrada é removível: o Desinstalar de Configurações chama `ulpio remove`.
    assert!(k.get_value::<u32, _>("NoRemove").is_err());
    let un: String = k.get_value("UninstallString").unwrap();
    assert_eq!(un, r#""C:\ulpio\ulpio.exe" remove jqlang.jq"#);
}

#[test]
fn rewrite_updates_version() {
    let b = TestBase::new();
    write_portable_entry(&b.key, &rec("1.7.1")).unwrap();
    write_portable_entry(&b.key, &rec("1.8.2")).unwrap();
    let k = b.key.open_subkey_with_flags("Ulpio_jqlang.jq", KEY_READ).unwrap();
    assert_eq!(k.get_value::<String, _>("DisplayVersion").unwrap(), "1.8.2");
}

#[test]
fn rewrite_drops_no_remove_left_by_p2() {
    let b = TestBase::new();
    let (k, _) = b.key.create_subkey("Ulpio_jqlang.jq").unwrap();
    k.set_value("NoRemove", &1u32).unwrap();
    write_portable_entry(&b.key, &rec("1.8.2")).unwrap();
    let k = b.key.open_subkey_with_flags("Ulpio_jqlang.jq", KEY_READ).unwrap();
    assert!(k.get_value::<u32, _>("NoRemove").is_err());
}

#[test]
fn delete_portable_entry_removes_key_and_ignores_missing() {
    let b = TestBase::new();
    write_portable_entry(&b.key, &rec("1.8.2")).unwrap();
    delete_portable_entry(&b.key, "jqlang.jq").unwrap();
    assert!(b.key.open_subkey_with_flags("Ulpio_jqlang.jq", KEY_READ).is_err());
    delete_portable_entry(&b.key, "jqlang.jq").unwrap();
}

#[test]
fn clear_legacy_no_remove_only_touches_ulpio_keys() {
    let b = TestBase::new();
    let (a, _) = b.key.create_subkey("Ulpio_a").unwrap();
    a.set_value("NoRemove", &1u32).unwrap();
    let (c, _) = b.key.create_subkey("Ulpio_c").unwrap(); // já sem NoRemove
    c.set_value("DisplayName", &"c").unwrap();
    let (o, _) = b.key.create_subkey("Outro").unwrap();
    o.set_value("NoRemove", &1u32).unwrap();
    assert_eq!(clear_legacy_no_remove(&b.key), 1);
    let a = b.key.open_subkey_with_flags("Ulpio_a", KEY_READ).unwrap();
    assert!(a.get_value::<u32, _>("NoRemove").is_err());
    let o = b.key.open_subkey_with_flags("Outro", KEY_READ).unwrap();
    assert_eq!(o.get_value::<u32, _>("NoRemove").unwrap(), 1);
    assert_eq!(clear_legacy_no_remove(&b.key), 0);
}
