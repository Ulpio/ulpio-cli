use std::path::{Path, PathBuf};

use ulpio::catalog::manifest::Scope;
use ulpio::inuse::{app_dir, in_use_reason, is_in_use};
use ulpio::installed::ArpEntry;

fn entry(location: Option<&str>, icon: Option<&str>) -> ArpEntry {
    ArpEntry {
        key_name: "K".into(),
        display_name: "App".into(),
        display_version: None,
        publisher: None,
        install_location: location.map(PathBuf::from),
        display_icon: icon.map(PathBuf::from),
        scope: Scope::User,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: None,
        uninstall: Default::default(),
    }
}

#[test]
fn component_boundary() {
    assert!(is_in_use(Path::new(r"C:\Apps\Foo"), &[r"C:\apps\foo\bin\foo.exe".into()]));
    assert!(!is_in_use(Path::new(r"C:\Apps\Foo"), &[r"C:\Apps\Foo2\x.exe".into()]));
    assert!(is_in_use(Path::new(r"C:\Apps\Foo\"), &[r"C:\Apps\Foo\x.exe".into()]));
    assert!(!is_in_use(Path::new(r"C:\Apps\Foo"), &[]));
}

#[test]
fn install_location_is_used_first() {
    let e = entry(Some(r"D:\Tools\Foo"), Some(r"D:\Other\foo.exe"));
    assert_eq!(app_dir(&e), Some(PathBuf::from(r"D:\Tools\Foo")));
}

#[test]
fn icon_parent_used_when_no_location() {
    let e = entry(None, Some(r"C:\Program Files (x86)\Steam\steam.exe"));
    assert_eq!(app_dir(&e), Some(PathBuf::from(r"C:\Program Files (x86)\Steam")));
    assert_eq!(app_dir(&entry(None, None)), None);
}

#[test]
fn generic_dirs_are_ignored() {
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    assert_eq!(app_dir(&entry(Some(&format!("{pf}\\")), None)), None);
    assert_eq!(app_dir(&entry(Some(&pf.to_lowercase()), None)), None);
    assert_eq!(app_dir(&entry(None, Some(r"C:\Windows\System32\msiexec.exe"))), None);
    assert_eq!(app_dir(&entry(Some(r"D:\"), None)), None);
    assert_eq!(app_dir(&entry(Some(r"D:"), None)), None);
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        assert_eq!(app_dir(&entry(Some(&format!(r"{local}\Programs")), None)), None);
        assert_eq!(app_dir(&entry(Some(&local), None)), None);
        assert!(app_dir(&entry(Some(&format!(r"{local}\Programs\Foo")), None)).is_some());
    }
}

#[test]
fn real_running_executables_include_current_process() {
    let me = std::env::current_exe().unwrap();
    let running = ulpio::inuse::running_executables();
    assert!(is_in_use(me.parent().unwrap(), &running));
}

#[test]
fn expand_install_location_expands_env_vars() {
    let pf = std::env::var("ProgramFiles").unwrap();
    assert_eq!(
        ulpio::inuse::expand_install_location(r"%ProgramFiles%\Foo"),
        Some(PathBuf::from(format!(r"{pf}\Foo")))
    );
}

#[test]
fn expand_install_location_rejects_generic_and_unknown() {
    assert_eq!(ulpio::inuse::expand_install_location("%ProgramFiles%"), None);
    assert_eq!(ulpio::inuse::expand_install_location(r"%NOPE_X%"), None);
}

#[test]
fn reason_names_what_to_close() {
    let why = |names: &[&str]| in_use_reason(&names.iter().map(|n| format!(r"C:\Apps\X\{n}").into()).collect::<Vec<_>>());
    assert_eq!(why(&[]), None);
    // O mesmo programa com vários processos aparece uma vez.
    assert_eq!(why(&["App.exe", "app.exe", "App.exe"]).unwrap(), "em uso por App.exe; feche e repita o comando");
    assert_eq!(why(&["a.exe", "b.exe"]).unwrap(), "em uso por a.exe e b.exe; feche e repita o comando");
    assert_eq!(
        why(&["a.exe", "b.exe", "c.exe", "d.exe", "e.exe"]).unwrap(),
        "em uso por a.exe, b.exe, c.exe e mais 2; feche e repita o comando"
    );
}
