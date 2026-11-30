//! Protocolo do helper elevado sem UAC: o laço de requisições (`serve_requests`) roda no
//! mesmo processo contra um `ElevatedExecutor`, por um named pipe real e por um duplex.
//! A checagem de processo pai fica fora (só existe em `run_elevated_helper`).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

use ulpio::elevate::{serve_requests, ElevatedExecutor, Executor, LocalExecutor};
use ulpio::exec::InstallOutcome;
use ulpio::paths::Paths;
use ulpio::select::{InstallJob, JobAction, PortableFile};

fn job(id: &str) -> InstallJob {
    InstallJob {
        package_id: id.into(),
        version: "1.0.0".into(),
        url: "https://example.invalid/x".into(),
        sha256: [0; 32],
        file_ext: "exe".into(),
        action: JobAction::Portable { from_zip: false, files: vec![PortableFile { rel_path: None, alias: id.into() }] },
        elevated: true,
        msi_lane: false,
        success_codes: vec![0],
        auto_pin: false,
    }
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
