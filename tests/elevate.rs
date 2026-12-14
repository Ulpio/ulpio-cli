//! Protocolo do helper elevado sem UAC: o laço de requisições (`serve_requests`) roda no
//! mesmo processo contra um `ElevatedExecutor`, por um named pipe real e por um duplex.
//! A checagem de processo pai fica fora (só existe em `run_elevated_helper`); a linha de
//! comando do helper (`--root` com aspas) é conferida com `CommandLineToArgvW`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

use ulpio::elevate::{
    helper_params, quote_arg, run_elevated_helper, serve_requests, ElevatedExecutor, ElevationError, Executor,
    LocalExecutor,
};
use ulpio::exec::InstallOutcome;
use ulpio::exec::uninstall::{UninstallAction, UninstallJob};
use ulpio::installed::ArpKey;
use ulpio::paths::Paths;
use ulpio::catalog::manifest::Scope;
use ulpio::select::{InstallJob, JobAction, Lane, PortableFile, WingetMode};

fn job(id: &str) -> InstallJob {
    InstallJob {
        package_id: id.into(),
        version: "1.0.0".into(),
        url: "https://example.invalid/x".into(),
        sha256: [0; 32],
        file_ext: "exe".into(),
        action: JobAction::Portable { from_zip: false, files: vec![PortableFile { rel_path: None, alias: id.into() }] },
        elevated: true,
        lane: Lane::General,
        success_codes: vec![0],
        auto_pin: false,
        fallback_reason: None,
        after: Vec::new(),
    }
}

fn uninstall_job(action: UninstallAction) -> UninstallJob {
    UninstallJob { package_id: "Foo.Bar".into(), action, elevated: true }
}


/// Executor do "lado elevado": o atraso depende do id, então as respostas saem fora de ordem.
struct EchoExec;

#[async_trait]
impl Executor for EchoExec {
    async fn execute(&self, job: InstallJob, file: PathBuf, verify_hash: bool) -> InstallOutcome {
        let delay: i64 = match job.package_id.as_str() {
            "slow" => 300,
            "mid" => 150,
            _ => 10,
        };
        tokio::time::sleep(Duration::from_millis(delay as u64)).await;
        InstallOutcome::Failed {
            code: Some(delay),
            reason: format!("{}|{}|{}", job.package_id, file.display(), verify_hash),
        }
    }
    async fn uninstall(&self, job: UninstallJob) -> InstallOutcome {
        InstallOutcome::Failed { code: Some(7), reason: format!("uninstall|{}", job.package_id) }
    }
}

async fn three_concurrent(client: Arc<ElevatedExecutor>) {
    let mut handles = Vec::new();
    for (id, verify) in [("slow", true), ("mid", false), ("fast", true)] {
        let c = client.clone();
        handles.push(tokio::spawn(async move {
            c.execute(job(id), PathBuf::from(format!(r"C:\cache\{id}.exe")), verify).await
        }));
    }
    let mut got = Vec::new();
    for h in handles {
        got.push(tokio::time::timeout(Duration::from_secs(10), h).await.unwrap().unwrap());
    }
    assert_eq!(
        got,
        vec![
            InstallOutcome::Failed { code: Some(300), reason: r"slow|C:\cache\slow.exe|true".into() },
            InstallOutcome::Failed { code: Some(150), reason: r"mid|C:\cache\mid.exe|false".into() },
            InstallOutcome::Failed { code: Some(10), reason: r"fast|C:\cache\fast.exe|true".into() },
        ]
    );
}

#[tokio::test]
async fn named_pipe_roundtrip_matches_responses_by_job_id() {
    let name = format!(r"\\.\pipe\ulpio-test-{}", uuid::Uuid::new_v4());
    let server = ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
    let client = ClientOptions::new().open(&name).unwrap();
    server.connect().await.unwrap();

    let helper = tokio::spawn(serve_requests(client, Arc::new(EchoExec)));
    let exec = Arc::new(ElevatedExecutor::from_stream(server));
    three_concurrent(exec.clone()).await;

    // Fechar o lado do cliente encerra o helper.
    drop(exec);
    tokio::time::timeout(Duration::from_secs(5), helper).await.unwrap().unwrap().unwrap();
}

#[tokio::test]
async fn duplex_roundtrip_and_helper_exit_fails_pending() {
    let (a, b) = tokio::io::duplex(64);
    let helper = tokio::spawn(serve_requests(b, Arc::new(EchoExec)));
    let exec = Arc::new(ElevatedExecutor::from_stream(a));
    three_concurrent(exec.clone()).await;

    // Helper morto: novas requisições falham em vez de travar.
    helper.abort();
    let _ = helper.await;
    let out = tokio::time::timeout(Duration::from_secs(5), exec.execute(job("x"), PathBuf::from("C:\\x"), true))
        .await
        .expect("não pode travar");
    assert!(matches!(out, InstallOutcome::Failed { code: None, .. }), "{out:?}");
}

#[tokio::test]
async fn local_executor_rejects_file_changed_after_download() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().join("root"));
    let file = dir.path().join("tool.exe");
    std::fs::write(&file, b"conteudo original").unwrap();
    let mut j = job("tool");
    j.sha256 = Sha256::digest(b"outro conteudo").into();

    let exec = LocalExecutor::new(paths.clone());
    let out = exec.execute(j.clone(), file.clone(), true).await;
    assert_eq!(out, InstallOutcome::Failed { code: None, reason: "arquivo alterado após download".into() });
    assert!(!paths.apps_dir().join("tool").exists(), "nada pode ser instalado");

    // Com hash ignorado (verify_hash=false) instala mesmo divergindo.
    assert_eq!(exec.execute(j.clone(), file.clone(), false).await, InstallOutcome::Success);

    // Hash correto: verifica e instala (o bloqueio de escrita não impede a cópia).
    j.sha256 = Sha256::digest(b"conteudo original").into();
    assert_eq!(exec.execute(j, file, true).await, InstallOutcome::Success);
    assert!(paths.bin_dir().join("tool.exe").is_file());
}

/// Divide uma linha de comando como o processo filho fará (`CommandLineToArgvW`).
fn split_cmdline(line: &str) -> Vec<String> {
    use windows::Win32::UI::Shell::CommandLineToArgvW;
    use windows::core::PCWSTR;
    let wide: Vec<u16> = line.encode_utf16().chain(std::iter::once(0)).collect();
    let mut n = 0i32;
    let argv = unsafe { CommandLineToArgvW(PCWSTR(wide.as_ptr()), &mut n) };
    assert!(!argv.is_null());
    // O bloco devolvido vaza de propósito (teste).
    (0..n as usize).map(|i| unsafe { (*argv.add(i)).to_string().unwrap() }).collect()
}

#[test]
fn quote_arg_follows_argv_rules() {
    assert_eq!(quote_arg(r"C:\Program Files\ulpio"), r#""C:\Program Files\ulpio""#);
    assert_eq!(quote_arg(r"C:\a b\"), r#""C:\a b\\""#);
    assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
    assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
    for s in [r"C:\Program Files\ulpio", r"C:\a b\", r"C:\x\\", r#"a"b"#, r#"a\"b"#, "", "sem espaço"] {
        assert_eq!(split_cmdline(&format!("x.exe {}", quote_arg(s))), vec!["x.exe".to_string(), s.to_string()]);
    }
}

#[test]
fn helper_params_round_trip_root_with_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("dados do ulpio");
    std::fs::create_dir_all(&root).unwrap();
    let name = r"\\.\pipe\ulpio-1234";
    let params = helper_params(name, &root).unwrap();
    assert_eq!(
        split_cmdline(&format!("ulpio.exe {params}")),
        vec!["ulpio.exe", "__elevated", "--pipe", name, "--root", root.to_str().unwrap(), "--lang", "pt"]
    );
}

#[test]
fn helper_params_rejects_bad_root() {
    assert!(matches!(helper_params(r"\\.\pipe\ulpio-x", Path::new(r"relativo\raiz")), Err(ElevationError::Failed(_))));
    assert!(matches!(
        helper_params(r"\\.\pipe\ulpio-x", Path::new(r"C:\nao\existe\ulpio-raiz")),
        Err(ElevationError::Failed(_))
    ));
}

#[tokio::test]
async fn helper_refuses_invalid_root_before_touching_pipe() {
    // O pipe não existe: se a raiz fosse aceita, o erro seria de conexão, não de raiz.
    let pipe = format!(r"\\.\pipe\ulpio-{}", uuid::Uuid::new_v4());
    let err = run_elevated_helper(&pipe, PathBuf::from(r"relativo\raiz")).await.unwrap_err();
    assert!(err.to_string().contains("raiz de dados"), "{err:#}");
    let err = run_elevated_helper(&pipe, PathBuf::from(r"C:\nao\existe\ulpio-raiz")).await.unwrap_err();
    assert!(err.to_string().contains("raiz de dados"), "{err:#}");
}

#[tokio::test]
async fn local_executor_runs_real_exe_while_hash_lock_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().join("root"));
    let file = dir.path().join("inst.exe");
    std::fs::copy(r"C:\Windows\System32\cmd.exe", &file).unwrap();
    let mut j = job("inst");
    j.sha256 = Sha256::digest(std::fs::read(&file).unwrap()).into();
    j.action = JobAction::Run { via_msiexec: false, raw_args: "/c exit 0".into() };
    let out = LocalExecutor::new(paths).execute(j, file, true).await;
    assert_eq!(out, InstallOutcome::Success);
}

/// Servidor com `LocalExecutor` real sobre um duplex; devolve o cliente e a raiz de dados.
fn local_helper() -> (ElevatedExecutor, Paths, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().join("root"));
    let (a, b) = tokio::io::duplex(4096);
    tokio::spawn(serve_requests(b, Arc::new(LocalExecutor::new(paths.clone()))));
    (ElevatedExecutor::from_stream(a), paths, dir)
}

#[tokio::test]
async fn uninstall_request_round_trips() {
    struct RecExec(std::sync::Mutex<Vec<UninstallJob>>);
    #[async_trait]
    impl Executor for RecExec {
        async fn execute(&self, _: InstallJob, _: PathBuf, _: bool) -> InstallOutcome {
            InstallOutcome::Success
        }
        async fn uninstall(&self, job: UninstallJob) -> InstallOutcome {
            self.0.lock().unwrap().push(job);
            InstallOutcome::Success
        }
    }
    let rec = Arc::new(RecExec(Default::default()));
    let (a, b) = tokio::io::duplex(4096);
    tokio::spawn(serve_requests(b, rec.clone()));
    let exec = ElevatedExecutor::from_stream(a);
    let sent = uninstall_job(UninstallAction::Command {
        key: ArpKey { machine: true, wow32: true, key_name: "App_is1".into() },
        switches: "/S".into(),
    });
    assert_eq!(exec.uninstall(sent.clone()).await, InstallOutcome::Success);
    assert_eq!(*rec.0.lock().unwrap(), vec![sent]);
}

#[tokio::test]
async fn helper_refuses_user_scope_or_portable_uninstall() {
    let (exec, paths, _dir) = local_helper();
    let key = |machine: bool, name: &str| ArpKey { machine, wow32: false, key_name: name.into() };
    let bad = [
        UninstallAction::Quiet { key: key(false, "App") },
        UninstallAction::Command { key: key(false, "App"), switches: "/S".into() },
        UninstallAction::Quiet { key: key(true, "") },
        UninstallAction::Command { key: key(true, "  "), switches: "/S".into() },
        UninstallAction::Command { key: key(true, "App"), switches: "/i x.msi".into() },
        UninstallAction::Command { key: key(true, "App"), switches: "".into() },
        UninstallAction::Portable,
        UninstallAction::Msix { full_name: "Microsoft.WindowsTerminal_1.0.0.0_x64__8wekyb3d8bbwe".into() },
        UninstallAction::Msi { product_code: "notepad.exe & calc".into() },
        UninstallAction::Msi { product_code: "".into() },
    ];
    for action in bad {
        let out = tokio::time::timeout(Duration::from_secs(10), exec.uninstall(uninstall_job(action.clone())))
            .await
            .unwrap();
        assert_eq!(
            out,
            InstallOutcome::Failed { code: None, reason: "requisição de desinstalação inválida para o helper elevado".into() },
            "{action:?}"
        );
    }
    assert!(!paths.logs_dir().exists(), "nada pode ter sido executado");
}

fn winget_job(id: &str, version: &str) -> InstallJob {
    let mut j = job(id);
    j.version = version.into();
    (j.url, j.file_ext, j.lane) = (String::new(), String::new(), Lane::Msi);
    j.action = JobAction::Winget { mode: WingetMode::Install, scope: Some(Scope::Machine) };
    j.fallback_reason = Some("tipo de instalador não suportado: Pwa".into());
    j
}

const INVALID_INSTALL: &str = "requisição de instalação inválida para o helper elevado";

#[tokio::test]
async fn helper_refuses_winget_job_with_bad_id() {
    let (exec, paths, _dir) = local_helper();
    for (id, version) in [("Foo.Bar --override x", "1.0"), ("Foo.Bar", "1.0 --scope user"), ("Foo.Bar", "1.0\"")] {
        let out = tokio::time::timeout(Duration::from_secs(10), exec.execute(winget_job(id, version), PathBuf::new(), true))
            .await
            .unwrap();
        assert_eq!(out, InstallOutcome::Failed { code: None, reason: INVALID_INSTALL.into() }, "{id} {version}");
    }
    assert!(!paths.logs_dir().exists(), "nada pode ter sido executado");
}

#[tokio::test]
async fn helper_refuses_msix_install() {
    for nested in [None, Some("x64/Foo_1.0_x64.appx".to_string())] {
        let (exec, paths, _dir) = local_helper();
        let mut j = job("Microsoft.WindowsTerminal");
        j.action = JobAction::Msix { nested };
        let out = tokio::time::timeout(Duration::from_secs(10), exec.execute(j, PathBuf::from(r"C:\x.msix"), false))
            .await
            .unwrap();
        assert_eq!(out, InstallOutcome::Failed { code: None, reason: INVALID_INSTALL.into() });
        assert!(!paths.logs_dir().exists(), "nada pode ter sido executado");
    }
}

#[tokio::test]
async fn helper_passes_valid_winget_job_through() {
    struct RecExec(std::sync::Mutex<Vec<(InstallJob, PathBuf, bool)>>);
    #[async_trait]
    impl Executor for RecExec {
        async fn execute(&self, job: InstallJob, file: PathBuf, verify_hash: bool) -> InstallOutcome {
            self.0.lock().unwrap().push((job, file, verify_hash));
            InstallOutcome::Success
        }
        async fn uninstall(&self, _: UninstallJob) -> InstallOutcome {
            InstallOutcome::Success
        }
    }
    let rec = Arc::new(RecExec(Default::default()));
    let (a, b) = tokio::io::duplex(4096);
    tokio::spawn(serve_requests(b, rec.clone()));
    let exec = ElevatedExecutor::from_stream(a);
    let sent = winget_job("Foo.Bar", "1.2.3");
    assert_eq!(exec.execute(sent.clone(), PathBuf::new(), true).await, InstallOutcome::Success);
    assert_eq!(*rec.0.lock().unwrap(), vec![(sent, PathBuf::new(), true)]);
}

/// Job do winget não tem arquivo baixado: nada de abrir/travar o arquivo nem conferir hash.
#[tokio::test]
async fn local_executor_does_not_hash_winget_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().join("root"));
    // ID inválido: o executor recusa antes de procurar o winget, sem rodar nada.
    let out = LocalExecutor::new(paths).execute(winget_job("Foo Bar", "1.0"), PathBuf::new(), true).await;
    match out {
        InstallOutcome::Failed { reason, .. } => {
            assert!(!reason.contains("arquivo baixado") && reason.contains("winget"), "{reason}")
        }
        other => panic!("inesperado: {other:?}"),
    }
}
