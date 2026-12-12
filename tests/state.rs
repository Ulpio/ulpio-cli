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
        upgrade: None,
        denies_upgrade: false,
        registers: vec![],
        elevation: None,
        success_codes: vec![],
        commands: vec![],
        install_modes: vec![],
        require_explicit_upgrade,
        default_install_location: None,
        package_dependencies: vec![],
        locale: None,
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

/// Dois processos gravando ao mesmo tempo não podem dividir o mesmo arquivo temporário.
#[test]
fn concurrent_saves_never_fail_or_mix() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("packages.toml");
    let handles: Vec<_> = (0..8)
        .map(|t| {
            let file = file.clone();
            std::thread::spawn(move || {
                for i in 0..40 {
                    let mut db = PackageDb::default();
                    for k in 0..=t {
                        db.upsert(pkg(&format!("T{t}.P{k}.N{i}"), None));
                    }
                    db.save(&file).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let db = PackageDb::load(&file).unwrap();
    assert!(!db.packages.is_empty());
    let leftovers: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.file_name() != "packages.toml").collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn state_lock_waits_for_the_other_holder() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let first = ulpio::lock::acquire(&paths, || panic!("o primeiro não espera")).unwrap();
    let waited = Arc::new(AtomicBool::new(false));
    let (p2, w2) = (paths.clone(), waited.clone());
    let t = std::thread::spawn(move || {
        let _second = ulpio::lock::acquire(&p2, || w2.store(true, Ordering::SeqCst)).unwrap();
        std::time::Instant::now()
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    let released = std::time::Instant::now();
    drop(first);
    let got = t.join().unwrap();
    assert!(waited.load(Ordering::SeqCst), "avisa que está esperando");
    assert!(got >= released, "só pega a trava depois que a primeira foi solta");
    // Solta de novo: um terceiro pega sem esperar.
    let _third = ulpio::lock::acquire(&paths, || panic!("já foi solta")).unwrap();
}
