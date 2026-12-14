//! Atalhos de apps portáteis com arquivos ao lado do .exe: `bin\<alias>.exe` + `bin\<alias>.shim`.

use std::io::Write;
use std::path::Path;

use ulpio::exec::portable;
use ulpio::paths::Paths;
use ulpio::select::PortableFile;
use ulpio::shim::{args_tail, read_shim, run_shim};

fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
    let f = std::fs::File::create(path).unwrap();
    let mut z = zip::ZipWriter::new(f);
    for (name, data) in files {
        z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}

fn pf(rel: &str, alias: &str) -> PortableFile {
    PortableFile { rel_path: Some(rel.into()), alias: alias.into() }
}

fn setup() -> (tempfile::TempDir, Paths) {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("ulpio"));
    paths.ensure_dirs().unwrap();
    (d, paths)
}

#[test]
fn exe_with_dlls_beside_it_gets_a_shim() {
    let (d, paths) = setup();
    let zip = d.path().join("a.zip");
    make_zip(&zip, &[("bin/tool.exe", b"exe"), ("bin/tool.dll", b"dll")]);
    portable::install(&paths, "Pub.Tool", &[pf("bin/tool.exe", "tool")], &zip, true).unwrap();
    let target = paths.apps_dir().join("Pub.Tool").join("bin").join("tool.exe");
    assert_eq!(read_shim(&paths.bin_dir().join("tool.shim")).unwrap(), target);
    assert!(paths.bin_dir().join("tool.exe").is_file());
    // O atalho é o próprio ulpio (aqui, o binário de teste), não o tool.exe.
    assert_ne!(std::fs::read(paths.bin_dir().join("tool.exe")).unwrap(), b"exe");
}

#[test]
fn lone_exe_keeps_the_hardlink_and_drops_an_old_shim() {
    let (d, paths) = setup();
    let multi = d.path().join("m.zip");
    make_zip(&multi, &[("tool.exe", b"v1"), ("tool.dll", b"dll")]);
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &multi, true).unwrap();
    assert!(paths.bin_dir().join("tool.shim").exists());
    let single = d.path().join("s.zip");
    make_zip(&single, &[("tool.exe", b"v2")]);
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &single, true).unwrap();
    assert!(!paths.bin_dir().join("tool.shim").exists());
    assert_eq!(std::fs::read(paths.bin_dir().join("tool.exe")).unwrap(), b"v2");
}

#[test]
fn uninstall_removes_shim_and_its_exe() {
    let (d, paths) = setup();
    let zip = d.path().join("a.zip");
    make_zip(&zip, &[("tool.exe", b"exe"), ("data.txt", b"x")]);
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &zip, true).unwrap();
    let links = portable::owned_links(&paths, "Pub.Tool");
    assert!(links.iter().any(|p| p.ends_with("tool.exe")), "{links:?}");
    portable::uninstall(&paths, "Pub.Tool").unwrap();
    assert!(!paths.bin_dir().join("tool.exe").exists());
    assert!(!paths.bin_dir().join("tool.shim").exists());
}

#[test]
fn shim_of_another_package_is_not_taken_over() {
    let (d, paths) = setup();
    let zip = d.path().join("a.zip");
    make_zip(&zip, &[("tool.exe", b"exe"), ("tool.dll", b"dll")]);
    portable::install(&paths, "Pub.One", &[pf("tool.exe", "tool")], &zip, true).unwrap();
    let err = portable::install(&paths, "Pub.Two", &[pf("tool.exe", "tool")], &zip, true).unwrap_err().to_string();
    assert!(err.contains("já pertence a outro programa"), "{err}");
    assert!(portable::owned_links(&paths, "Pub.Two").is_empty());
}

#[test]
fn args_tail_keeps_the_raw_arguments() {
    assert_eq!(args_tail(r#""C:\a b\tool.exe" -x "y z""#), r#"-x "y z""#);
    assert_eq!(args_tail(r#"tool.exe   a\"b c"#), r#"a\"b c"#);
    assert_eq!(args_tail("tool.exe"), "");
    assert_eq!(args_tail(r#""C:\a b\tool.exe""#), "");
    assert_eq!(args_tail("  tool.exe\t--v"), "--v");
}

#[test]
fn run_shim_passes_arguments_and_exit_code() {
    let cmd = Path::new(r"C:\Windows\System32\cmd.exe");
    assert_eq!(run_shim(cmd, "/c exit 7").unwrap(), 7);
    assert_eq!(run_shim(cmd, "/c exit 0").unwrap(), 0);
    assert!(run_shim(Path::new(r"C:\nao\existe.exe"), "").is_err());
}

/// Reinstalar com um zip ruim (download corrompido, exe faltando) não pode apagar a versão boa.
#[test]
fn failed_reinstall_keeps_the_previous_version() {
    let (d, paths) = setup();
    let good = d.path().join("good.zip");
    make_zip(&good, &[("tool.exe", b"v1")]);
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &good, true).unwrap();

    let garbage = d.path().join("bad.zip");
    std::fs::write(&garbage, b"isto nao e um zip").unwrap();
    assert!(portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &garbage, true).is_err());
    let missing = d.path().join("missing.zip");
    make_zip(&missing, &[("outro.exe", b"v2")]);
    assert!(portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &missing, true).is_err());

    assert_eq!(std::fs::read(paths.apps_dir().join("Pub.Tool").join("tool.exe")).unwrap(), b"v1");
    assert_eq!(std::fs::read(paths.bin_dir().join("tool.exe")).unwrap(), b"v1");
    let names: Vec<String> =
        std::fs::read_dir(paths.apps_dir()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["Pub.Tool"], "sobras de staging");
}

#[test]
fn reinstall_swaps_in_the_new_version_without_leftovers() {
    let (d, paths) = setup();
    let v1 = d.path().join("v1.zip");
    make_zip(&v1, &[("tool.exe", b"v1"), ("old-only.txt", b"x")]);
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &v1, true).unwrap();
    let v2 = d.path().join("v2.zip");
    make_zip(&v2, &[("tool.exe", b"v2"), ("tool.dll", b"d")]);
    portable::install(&paths, "Pub.Tool", &[pf("tool.exe", "tool")], &v2, true).unwrap();
    let app = paths.apps_dir().join("Pub.Tool");
    assert_eq!(std::fs::read(app.join("tool.exe")).unwrap(), b"v2");
    assert!(!app.join("old-only.txt").exists());
    assert!(paths.bin_dir().join("tool.shim").exists());
    let names: Vec<String> =
        std::fs::read_dir(paths.apps_dir()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["Pub.Tool"]);
}
