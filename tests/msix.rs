use ulpio::catalog::manifest::Scope;
use ulpio::msix::{MsixPackage, framework_entries, read_packages, to_entries};

fn pkg(name: &str) -> MsixPackage {
    MsixPackage {
        family_name: format!("{name}_8wekyb3d8bbwe"),
        full_name: format!("{name}_1.2.3.0_x64__8wekyb3d8bbwe"),
        display_name: name.into(),
        publisher: "Pub".into(),
        version: "1.2.3.0".into(),
        install_location: None,
        is_framework: false,
        is_resource: false,
        system: false,
    }
}

#[test]
fn to_entries_drops_frameworks_resources_and_system() {
    let pkgs = vec![
        pkg("A"),
        MsixPackage { is_framework: true, ..pkg("B") },
        MsixPackage { is_resource: true, ..pkg("C") },
        MsixPackage { system: true, ..pkg("D") },
    ];
    let e = to_entries(pkgs);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].display_name, "A");
}

#[test]
fn framework_entries_keep_only_frameworks() {
    let pkgs = vec![
        pkg("A"),
        MsixPackage { is_framework: true, ..pkg("Microsoft.UI.Xaml.2.8") },
        MsixPackage { is_framework: true, system: true, ..pkg("Microsoft.VCLibs.140.00") },
        MsixPackage { is_framework: true, is_resource: true, ..pkg("C") },
    ];
    let e = framework_entries(pkgs);
    let pfns: Vec<_> = e.iter().map(|e| e.msix.as_deref().unwrap()).collect();
    assert_eq!(pfns, ["Microsoft.UI.Xaml.2.8_8wekyb3d8bbwe", "Microsoft.VCLibs.140.00_8wekyb3d8bbwe"]);
    assert_eq!(e[0].display_version.as_deref(), Some("1.2.3.0"));
}

#[test]
fn to_entries_maps_fields() {
    let e = to_entries(vec![pkg("A")]).remove(0);
    assert_eq!(e.msix.as_deref(), Some("A_8wekyb3d8bbwe"));
    assert_eq!(e.key_name, "A_1.2.3.0_x64__8wekyb3d8bbwe");
    assert_eq!(e.display_version.as_deref(), Some("1.2.3.0"));
    assert_eq!(e.publisher.as_deref(), Some("Pub"));
    assert_eq!(e.scope, Scope::User);
    assert!(!e.msi);
    assert!(e.ulpio_id.is_none());
    assert!(e.uninstall.quiet.is_none() && e.uninstall.command.is_none());
}

#[test]
#[ignore = "lê os pacotes reais do usuário"]
fn read_packages_finds_app_installer() {
    let pkgs = read_packages();
    assert!(pkgs.iter().any(|p| p.family_name.starts_with("Microsoft.DesktopAppInstaller_")));
}

#[test]
fn file_uri_uses_forward_slashes_and_encodes_specials() {
    use ulpio::msix::file_uri;
    assert_eq!(file_uri(std::path::Path::new(r"C:\Users\Ana Maria\a#b%.msix")), "file:///C:/Users/Ana%20Maria/a%23b%25.msix");
}

#[test]
fn removing_unknown_package_fails_with_hresult() {
    let e = ulpio::msix::remove_package("Ulpio.NoSuchPackage_1.0.0.0_x64__0000000000000").unwrap_err();
    assert!(e.contains("(0x"), "{e}");
}

fn make_zip(dir: &std::path::Path, entries: &[(&str, &[u8])]) -> std::path::PathBuf {
    use std::io::Write;
    let path = dir.join("pkg.zip");
    let mut w = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (n, d) in entries {
        w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(d).unwrap();
    }
    w.finish().unwrap();
    path
}

#[test]
fn extract_nested_matches_backslash_and_case() {
    let d = tempfile::tempdir().unwrap();
    let z = make_zip(d.path(), &[("x64/Foo.appx", b"abc"), ("arm64/Foo.appx", b"zzz")]);
    let dest = d.path().join("out");
    let p = ulpio::msix::extract_nested(&z, r"X64\foo.APPX", &dest).unwrap();
    assert_eq!(p, dest.join("Foo.appx"));
    assert_eq!(std::fs::read(&p).unwrap(), b"abc");
}

#[test]
fn extract_nested_missing_entry_fails() {
    let d = tempfile::tempdir().unwrap();
    let z = make_zip(d.path(), &[("x64/Foo.appx", b"abc")]);
    let dest = d.path().join("out");
    let e = ulpio::msix::extract_nested(&z, "arm64/Foo.appx", &dest).unwrap_err();
    assert!(e.contains("não encontrado no zip"), "{e}");
    assert!(!dest.exists() || std::fs::read_dir(&dest).unwrap().next().is_none());
}

#[test]
fn extract_nested_refuses_parent_dir() {
    let d = tempfile::tempdir().unwrap();
    let z = make_zip(d.path(), &[("../evil.appx", b"x")]);
    let dest = d.path().join("out");
    let e = ulpio::msix::extract_nested(&z, "../evil.appx", &dest).unwrap_err();
    assert!(e.contains("caminho inválido no zip"), "{e}");
    assert!(!d.path().join("evil.appx").exists());
}
