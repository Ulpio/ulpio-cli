use ulpio::autopin::should_auto_pin;
use ulpio::catalog::manifest::{Arch, EffectiveInstaller, InstallerType};
use ulpio::paths::Paths;
use ulpio::state::{AliasDb, ManagedPackage, PackageDb};

fn pkg(id: &str, alias: Option<&str>) -> ManagedPackage {
    ManagedPackage {
        id: id.into(),
        source: "winget".into(),
        alias: alias.map(String::from),
        pinned: false,
        auto_pinned: false,
    }
}

fn inst(require_explicit_upgrade: bool) -> EffectiveInstaller {
    EffectiveInstaller {
        arch: Arch::X64,
        installer_type: InstallerType::Zip,
        nested_type: None,
        nested_files: vec![],
        scope: None,
        url: "https://example.com/a.zip".into(),
        sha256: [0; 32],
        silent: None,
        custom: None,
        elevation: None,
        success_codes: vec![],
        commands: vec![],
        install_modes: vec![],
        require_explicit_upgrade,
        default_install_location: None,
        package_dependencies: vec![],
    }
}

#[test]
fn package_db_roundtrip_without_version() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("nested"));
    let mut db = PackageDb::default();
    db.upsert(pkg("GoLang.Go", Some("go")));
    let mut p = pkg("Valve.Steam", None);
    p.pinned = true;
    p.auto_pinned = true;
    db.upsert(p);
    db.save(&paths.packages_file()).unwrap(); // cria o diretório pai
    let raw = std::fs::read_to_string(paths.packages_file()).unwrap();
    assert!(!raw.contains("version"));
    assert!(!paths.root.join("packages.toml.tmp").exists());
    let back = PackageDb::load(&paths.packages_file()).unwrap();
    assert_eq!(back, db);
}

#[test]
fn missing_file_is_empty_and_corrupt_is_error() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("packages.toml");
    assert!(PackageDb::load(&f).unwrap().packages.is_empty());
    assert!(AliasDb::load(&d.path().join("aliases.toml")).unwrap().aliases.is_empty());
    std::fs::write(&f, "[[package\nlixo").unwrap();
    let err = format!("{:#}", PackageDb::load(&f).unwrap_err());
    assert!(err.contains("packages.toml"), "{err}");
}

#[test]
fn upsert_replaces_by_id_case_insensitive() {
    let mut db = PackageDb::default();
    db.upsert(pkg("GoLang.Go", None));
    let mut p = pkg("golang.go", Some("go"));
    p.pinned = true;
    db.upsert(p);
    assert_eq!(db.packages.len(), 1);
    assert!(db.get("GOLANG.GO").unwrap().pinned);
}

#[test]
fn alias_lookup_is_case_insensitive() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("aliases.toml");
    let mut a = AliasDb::default();
    a.set("golang", "GoLang.Go");
    a.save(&f).unwrap();
    let back = AliasDb::load(&f).unwrap();
    assert_eq!(back.get("GOLANG"), Some("GoLang.Go"));
    let mut b = AliasDb::default();
    b.set("GoLang", "GoLang.Go");
    assert!(b.aliases.contains_key("golang"));
}

#[test]
fn auto_pin_known_and_flagged() {
    assert!(should_auto_pin("valve.steam", &inst(false)));
    assert!(should_auto_pin("Some.Unknown", &inst(true)));
    assert!(!should_auto_pin("Some.Unknown", &inst(false)));
}
