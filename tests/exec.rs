use std::io::Write;
use std::path::Path;

use ulpio::exec::env_path::path_with_dir;
use ulpio::exec::{portable, run_installer, InstallOutcome};
use ulpio::paths::Paths;
use ulpio::select::PortableFile;

const CMD: &str = r"C:\Windows\System32\cmd.exe";

#[test]
fn exit_3010_is_reboot_required() {
    assert!(matches!(run_installer(Path::new(CMD), "/c exit 3010", &[0, 3010, 1641]), InstallOutcome::SuccessRebootRequired));
}

#[test]
fn custom_success_code_is_success() {
    assert_eq!(run_installer(Path::new(CMD), "/c exit 5", &[0, 5]), InstallOutcome::Success);
}

#[test]
fn unknown_code_fails_with_code() {
    assert!(matches!(run_installer(Path::new(CMD), "/c exit 7", &[0]), InstallOutcome::Failed { code: Some(7), .. }));
}

#[test]
fn negative_i32_code_matches_unsigned_manifest_value() {
    assert_eq!(run_installer(Path::new(CMD), "/c exit -2147024891", &[0, 2147942405]), InstallOutcome::Success);
}

#[test]
fn missing_program_fails_without_code() {
    assert!(matches!(run_installer(Path::new(r"C:\nao\existe.exe"), "", &[0]), InstallOutcome::Failed { code: None, .. }));
}

fn make_zip(path: &Path, name: &str, data: &[u8]) {
    let f = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    z.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(data).unwrap();
    z.finish().unwrap();
}

fn pf(rel: &str, alias: &str) -> PortableFile {
    PortableFile { rel_path: Some(rel.into()), alias: alias.into() }
}

#[test]
fn zip_portable_creates_hardlinked_alias() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let zip = d.path().join("a.zip");
    make_zip(&zip, "bin/tool.exe", b"v1");
    portable::install(&paths, "Pub.Tool", &[pf("bin/tool.exe", "mytool")], &zip, true).unwrap();
    assert_eq!(std::fs::read(paths.bin_dir().join("mytool.exe")).unwrap(), b"v1");
    assert_eq!(std::fs::read(paths.apps_dir().join("Pub.Tool").join("bin").join("tool.exe")).unwrap(), b"v1");
}

#[test]
fn reinstall_replaces_existing_link() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let zip = d.path().join("a.zip");
    make_zip(&zip, "tool.exe", b"v1");
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "mytool")], &zip, true).unwrap();
    make_zip(&zip, "tool.exe", b"v2-new");
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "mytool")], &zip, true).unwrap();
    assert_eq!(std::fs::read(paths.bin_dir().join("mytool.exe")).unwrap(), b"v2-new");
}

#[test]
fn non_zip_portable_copies_as_alias_exe() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let src = d.path().join("dl.exe");
    std::fs::write(&src, b"bin").unwrap();
    let files = [PortableFile { rel_path: None, alias: "x".into() }];
    portable::install(&paths, "P.X", &files, &src, false).unwrap();
    assert_eq!(std::fs::read(paths.bin_dir().join("x.exe")).unwrap(), b"bin");
}

#[test]
fn rejects_escaping_paths() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let zip = d.path().join("a.zip");
    make_zip(&zip, "tool.exe", b"v1");
    assert!(portable::install(&paths, "..", &[pf("tool.exe", "a")], &zip, true).is_err());
    assert!(portable::install(&paths, "P.X", &[pf("tool.exe", "a/b")], &zip, true).is_err());
    assert!(portable::install(&paths, "P.X", &[pf("../tool.exe", "a")], &zip, true).is_err());
    assert!(portable::install(&paths, "P.X", &[PortableFile { rel_path: None, alias: "a".into() }], &zip, true).is_err());
}

#[test]
fn path_with_dir_logic() {
    assert_eq!(path_with_dir(r"C:\a;C:\b", r"C:\ulpio\bin").as_deref(), Some(r"C:\a;C:\b;C:\ulpio\bin"));
    assert_eq!(path_with_dir(r"C:\a;C:\b;", r"C:\ulpio\bin").as_deref(), Some(r"C:\a;C:\b;C:\ulpio\bin"));
    assert_eq!(path_with_dir("", r"C:\x").as_deref(), Some(r"C:\x"));
    assert_eq!(path_with_dir(r"C:\a;C:\ULPIO\Bin\", r"c:\ulpio\bin"), None);
}

#[test]
fn reboot_codes_succeed_even_if_not_listed() {
    assert_eq!(run_installer(Path::new(CMD), "/c exit 3010", &[0]), InstallOutcome::SuccessRebootRequired);
    assert_eq!(run_installer(Path::new(CMD), "/c exit 1641", &[0]), InstallOutcome::SuccessRebootRequired);
}
