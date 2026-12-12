mod common;
#[path = "common/fake.rs"]
mod fake;

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fake::MemUi;
use ulpio::clean::{Freed, KEEP, clean};
use ulpio::paths::Paths;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn file(p: PathBuf, age: Duration) -> PathBuf {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, b"12345").unwrap();
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::now() - age).unwrap();
    p
}

struct Home {
    _dir: tempfile::TempDir,
    paths: Paths,
    old: PathBuf,
    new: PathBuf,
    log: PathBuf,
    app: PathBuf,
}

fn home() -> Home {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    paths.ensure_dirs().unwrap();
    let old = file(paths.download_cache().join(r"A.B\1.0\installer.exe"), 40 * DAY);
    let new = file(paths.download_cache().join(r"A.B\2.0\installer.exe"), DAY);
    let log = file(paths.logs_dir().join("A.B-1-setup.log"), 40 * DAY);
    let app = file(paths.apps_dir().join(r"C.D\c.exe"), 400 * DAY);
    Home { _dir: dir, paths, old, new, log, app }
}

#[test]
fn automatic_cleanup_only_removes_old_files() {
    let h = home();
    assert_eq!(clean(&h.paths, Some(KEEP), false), Freed { files: 2, bytes: 10, failed: 0 });
    assert!(!h.old.parent().unwrap().exists(), "a pasta da versão vazia também sai");
    assert!(!h.log.exists());
    assert!(h.new.exists() && h.app.exists());
}

#[test]
fn clean_command_removes_everything_but_apps() {
    let h = home();
    let ui = MemUi::yes();
    assert_eq!(ulpio::commands::clean::clean(&h.paths, true, &ui).unwrap(), 0);
    assert!(h.old.exists() && h.new.exists() && h.log.exists(), "--dry-run não apaga");
    assert!(ui.text().contains(":: apagaria 3 arquivos"), "{}", ui.text());

    ulpio::commands::clean::clean(&h.paths, false, &ui).unwrap();
    assert!(!h.old.exists() && !h.new.exists() && !h.log.exists());
    assert!(h.app.exists() && h.paths.download_cache().exists());
    assert!(ui.text().contains(":: 3 arquivos de cache e logs apagados (15 B)"), "{}", ui.text());

    ulpio::commands::clean::clean(&h.paths, false, &ui).unwrap();
    assert!(ui.text().contains(":: Nada para limpar"), "{}", ui.text());
}

/// Um instalador aberto por outro programa não derruba a limpeza.
#[test]
fn files_in_use_are_counted_and_kept() {
    use std::os::windows::fs::OpenOptionsExt;
    let h = home();
    let _open = std::fs::File::options().read(true).share_mode(1).open(&h.new).unwrap();
    assert_eq!(clean(&h.paths, None, false), Freed { files: 2, bytes: 10, failed: 1 });
    assert!(h.new.exists());
}

/// Uma junção dentro do cache não leva a limpeza para fora dele.
#[test]
fn does_not_follow_junctions() {
    let h = home();
    let outside = tempfile::tempdir().unwrap();
    let target = file(outside.path().join("importante.txt"), 400 * DAY);
    let link: &Path = &h.paths.download_cache().join("link");
    let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(outside.path()).output().unwrap();
    assert!(ok.status.success(), "{ok:?}");
    clean(&h.paths, None, false);
    assert!(target.exists());
}
