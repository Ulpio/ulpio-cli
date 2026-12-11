use std::io::Write;
use std::path::Path;

use ulpio::exec::env_path::path_with_dir;
use ulpio::exec::{inno_log_args, msiexec_args, portable, run_installer, run_job, InstallOutcome};
use ulpio::paths::Paths;
use ulpio::select::{InstallJob, JobAction, Lane, PortableFile};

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

fn run_job_for(action: JobAction, codes: Vec<i64>) -> InstallJob {
    InstallJob {
        package_id: "Pub.Tool".into(),
        version: "1".into(),
        url: "https://example.invalid/x".into(),
        sha256: [0; 32],
        file_ext: "exe".into(),
        action,
        elevated: false,
        lane: Lane::General,
        success_codes: codes,
        auto_pin: false,
        fallback_reason: None,
        after: Vec::new(),
    }
}

#[test]
fn failed_run_job_reason_mentions_log_path() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    let j = run_job_for(JobAction::Run { via_msiexec: false, raw_args: "/c exit 7".into() }, vec![0]);
    match run_job(&paths, &j, Path::new(CMD)) {
        InstallOutcome::Failed { code: Some(7), reason } => {
            assert!(reason.contains("(log: "), "{reason}");
            assert!(reason.contains(&paths.logs_dir().display().to_string()), "{reason}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn inno_log_is_a_separate_file_from_captured_output() {
    // O Inno abre o /LOG negando escrita compartilhada; se for o mesmo arquivo que o ulpio
    // mantém aberto para capturar stdout, o setup falha ao inicializar (código 1, log vazio).
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    let j = run_job_for(JobAction::Run { via_msiexec: false, raw_args: "/c exit 7 & rem /VERYSILENT".into() }, vec![0]);
    let reason = match run_job(&paths, &j, Path::new(CMD)) {
        InstallOutcome::Failed { code: Some(7), reason } => reason,
        other => panic!("{other:?}"),
    };
    let shown = reason.rsplit_once("(log: ").unwrap().1.trim_end_matches(')');
    assert!(shown.ends_with("-setup.log"), "{reason}");
    let captured: Vec<_> = std::fs::read_dir(paths.logs_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| !p.to_string_lossy().ends_with("-setup.log"))
        .collect();
    assert_eq!(captured.len(), 1, "{captured:?}");
    assert_ne!(captured[0].display().to_string(), shown);
}

#[test]
fn negative_manifest_success_code_matches() {
    // 0x80070005 como i32 negativo no manifest; o processo sai com o mesmo valor sem sinal.
    assert_eq!(run_installer(Path::new(CMD), "/c exit 2147942405", &[0, -2147024891]), InstallOutcome::Success);
}

#[test]
fn inno_installers_get_a_log_switch_only_when_inno() {
    let log = Path::new(r"C:\u s\a.log");
    assert_eq!(inno_log_args("/VERYSILENT /NORESTART", log), r#"/VERYSILENT /NORESTART /LOG="C:\u s\a.log""#);
    assert_eq!(inno_log_args("/S", log), "/S");
    assert_eq!(inno_log_args("/VERYSILENT /LOG=x", log), "/VERYSILENT /LOG=x");
}

#[test]
fn msiexec_args_quotes_paths_with_spaces() {
    let s = msiexec_args(Path::new(r"C:\a b\x.msi"), "/qn /norestart", Path::new(r"C:\l l\x.log"));
    assert_eq!(s, r#"/i "C:\a b\x.msi" /qn /norestart /l*v "C:\l l\x.log""#);
}

#[test]
fn portable_rejects_ulpio_alias_any_case() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let src = d.path().join("dl.exe");
    std::fs::write(&src, b"bin").unwrap();
    for a in ["ulpio", "ULPIO", "Ulpio"] {
        let files = [PortableFile { rel_path: None, alias: a.into() }];
        assert!(portable::install(&paths, "P.X", &files, &src, false).is_err(), "{a}");
    }
    assert!(!paths.bin_dir().join("ulpio.exe").exists());
}

#[test]
fn portable_alias_owned_by_other_package_is_rejected() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let src = d.path().join("dl.exe");
    std::fs::write(&src, b"bin").unwrap();
    let files = [PortableFile { rel_path: None, alias: "tool".into() }];
    portable::install(&paths, "P.A", &files, &src, false).unwrap();
    // reinstalar o mesmo pacote é permitido
    portable::install(&paths, "P.A", &files, &src, false).unwrap();
    // outro pacote com o mesmo alias não
    let err = portable::install(&paths, "P.B", &files, &src, false).unwrap_err();
    assert!(format!("{err:#}").contains("o comando 'tool' já pertence a outro programa"), "{err:#}");
    assert!(!paths.apps_dir().join("P.B").exists(), "nada deve ser tocado");
    // arquivo solto em bin/ (não é link de nenhum pacote) também é protegido
    std::fs::write(paths.bin_dir().join("stray.exe"), b"x").unwrap();
    let files = [PortableFile { rel_path: None, alias: "stray".into() }];
    assert!(portable::install(&paths, "P.A", &files, &src, false).is_err());
}

#[test]
fn portable_uninstall_removes_own_links_only() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().join("root"));
    paths.ensure_dirs().unwrap();
    let zip = d.path().join("a.zip");
    make_zip(&zip, "bin/jq.exe", b"v1");
    portable::install(&paths, "jqlang.jq", &[pf("bin/jq.exe", "jq")], &zip, true).unwrap();
    std::fs::write(paths.bin_dir().join("other.exe"), b"x").unwrap();
    portable::uninstall(&paths, "jqlang.jq").unwrap();
    assert!(!paths.apps_dir().join("jqlang.jq").exists());
    assert!(!paths.bin_dir().join("jq.exe").exists());
    assert!(paths.bin_dir().join("other.exe").exists());
    // já removido: não é erro
    portable::uninstall(&paths, "jqlang.jq").unwrap();
}

/// Instalador com manifest `requireAdministrator` rodado sem elevação (`CreateProcess` dá 740):
/// vai por `runas`, recebe os argumentos e devolve o código de saída. Precisa de UAC ligado e de
/// um terminal não elevado (mostra 2 UACs): `tools/check-elevation-required.ps1`.
#[test]
#[ignore]
fn installer_requiring_admin_runs_through_runas() {
    let (Some(exe), Some(marker)) = (std::env::var_os("ULPIO_ADMIN_EXE"), std::env::var_os("ULPIO_ADMIN_MARKER")) else {
        return;
    };
    assert!(!ulpio::elevate::process_is_elevated(), "o teste precisa rodar sem elevação");
    let marker = std::path::PathBuf::from(marker);
    let _ = std::fs::remove_file(&marker);
    let args = format!("7 \"{}\"", marker.display());
    let r = run_installer(Path::new(&exe), &args, &[0]);
    assert!(matches!(r, InstallOutcome::Failed { code: Some(7), .. }), "{r:?}");
    assert_eq!(run_installer(Path::new(&exe), &format!("0 \"{}\"", marker.display()), &[0]), InstallOutcome::Success);
    let text = std::fs::read_to_string(&marker).unwrap();
    assert!(text.contains("admin=True"), "{text}");
}
