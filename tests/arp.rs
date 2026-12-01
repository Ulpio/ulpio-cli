//! Entrada de apps portáteis em Apps & Features, sob uma chave de teste em HKCU.

use std::path::PathBuf;

use ulpio::exec::arp::{PortableArp, write_portable_entry};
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
    // `ulpio remove` só chega no P3: o Desinstalar de Configurações ficaria quebrado.
    assert_eq!(k.get_value::<u32, _>("NoRemove").unwrap(), 1);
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
