use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tempfile::tempdir;
use ulpio::download::{DownloadEvent, DownloadFailure, DownloadOptions, spawn_downloads};
use ulpio::paths::Paths;
use ulpio::select::{InstallJob, JobAction, Lane, WingetMode};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

fn sha(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

fn job(id: &str, url: String, body: &[u8]) -> InstallJob {
    InstallJob {
        package_id: id.to_string(),
        version: "1.0".to_string(),
        url,
        sha256: sha(body),
        file_ext: "exe".to_string(),
        action: JobAction::Run { via_msiexec: false, raw_args: String::new() },
        elevated: false,
        lane: Lane::General,
        success_codes: vec![0],
        auto_pin: false,
        fallback_reason: None,
        after: Vec::new(),
    }
}

fn opts(concurrency: usize, ignore: &[&str]) -> DownloadOptions {
    DownloadOptions {
        concurrency,
        ignore_hash: ignore.iter().map(|s| s.to_string()).collect::<HashSet<_>>(),
    }
}

async fn collect(mut rx: tokio::sync::mpsc::Receiver<DownloadEvent>) -> Vec<DownloadEvent> {
    let mut v = vec![];
    while let Some(e) = rx.recv().await {
        v.push(e);
    }
    v
}

fn terminal(events: &[DownloadEvent]) -> Vec<&DownloadEvent> {
    events.iter().filter(|e| !matches!(e, DownloadEvent::Progress { .. })).collect()
}

fn final_path(paths: &Paths, id: &str) -> std::path::PathBuf {
    paths.download_cache().join(id).join("1.0").join("installer.exe")
}

#[tokio::test]
async fn hash_mismatch_never_leaves_file() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/a.exe"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"evil".to_vec()))
        .mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let j = job("Acme.App", format!("{}/a.exe", server.uri()), b"good");
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &[])).events).await;
    let t = terminal(&events);
    assert_eq!(t.len(), 1);
    match t[0] {
        DownloadEvent::Failed { reason: DownloadFailure::HashMismatch { expected, actual }, .. } => {
            assert_eq!(expected, &hex::encode(sha(b"good")));
            assert_eq!(actual, &hex::encode(sha(b"evil")));
        }
        other => panic!("inesperado: {other:?}"),
    }
    let fp = final_path(&paths, "Acme.App");
    assert!(!fp.exists());
    assert!(!fp.with_extension("exe.part").exists());
}

#[tokio::test]
async fn ignore_hash_keeps_file_and_flags_it() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/a.exe"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"other".to_vec()))
        .mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let j = job("Acme.App", format!("{}/a.exe", server.uri()), b"good");
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &["acme.app"])).events).await;
    let t = terminal(&events);
    assert_eq!(t.len(), 1);
    match t[0] {
        DownloadEvent::Done { path, hash_ignored, .. } => {
            assert!(*hash_ignored);
            assert_eq!(std::fs::read(path).unwrap(), b"other");
            assert_eq!(path, &final_path(&paths, "Acme.App"));
        }
        other => panic!("inesperado: {other:?}"),
    }
    assert!(!final_path(&paths, "Acme.App").with_extension("exe.part").exists());
}

#[tokio::test]
async fn cached_valid_file_skips_network() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200)).expect(0).mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let fp = final_path(&paths, "Acme.App");
    std::fs::create_dir_all(fp.parent().unwrap()).unwrap();
    std::fs::write(&fp, b"good").unwrap();
    let j = job("Acme.App", format!("{}/a.exe", server.uri()), b"good");
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &[])).events).await;
    let t = terminal(&events);
    assert_eq!(t.len(), 1);
    assert!(matches!(t[0], DownloadEvent::Done { hash_ignored: false, .. }));
    server.verify().await;
}

#[tokio::test]
async fn corrupted_cache_is_redownloaded() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/a.exe"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"good".to_vec()))
        .expect(1).mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let fp = final_path(&paths, "Acme.App");
    std::fs::create_dir_all(fp.parent().unwrap()).unwrap();
    std::fs::write(&fp, b"corrupt").unwrap();
    std::fs::write(fp.with_extension("exe.part"), b"stale").unwrap();
    let j = job("Acme.App", format!("{}/a.exe", server.uri()), b"good");
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &[])).events).await;
    assert!(matches!(terminal(&events)[0], DownloadEvent::Done { hash_ignored: false, .. }));
    assert_eq!(std::fs::read(&fp).unwrap(), b"good");
    server.verify().await;
}

#[tokio::test]
async fn corrupted_cache_with_ignore_is_redownloaded_then_accepted() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/a.exe"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(b"fresh".to_vec()))
        .expect(1).mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let fp = final_path(&paths, "Acme.App");
    std::fs::create_dir_all(fp.parent().unwrap()).unwrap();
    std::fs::write(&fp, b"corrupt").unwrap();
    let j = job("Acme.App", format!("{}/a.exe", server.uri()), b"good");
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &["acme.app"])).events).await;
    assert!(matches!(terminal(&events)[0], DownloadEvent::Done { hash_ignored: true, .. }));
    assert_eq!(std::fs::read(&fp).unwrap(), b"fresh");
    server.verify().await;
}

struct Tracking {
    cur: Arc<AtomicUsize>,
    max: Arc<AtomicUsize>,
    body: Vec<u8>,
}

impl Respond for Tracking {
    fn respond(&self, _r: &Request) -> ResponseTemplate {
        let n = self.cur.fetch_add(1, Ordering::SeqCst) + 1;
        self.max.fetch_max(n, Ordering::SeqCst);
        // O decremento ocorre em outra tarefa após o atraso, antes da resposta final.
        let cur = self.cur.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            cur.fetch_sub(1, Ordering::SeqCst);
        });
        ResponseTemplate::new(200).set_body_bytes(self.body.clone()).set_delay(Duration::from_millis(400))
    }
}

#[tokio::test]
async fn concurrency_is_capped() {
    let server = MockServer::start().await;
    let (cur, max) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    Mock::given(method("GET"))
        .respond_with(Tracking { cur: cur.clone(), max: max.clone(), body: b"data".to_vec() })
        .mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let jobs: Vec<_> = (0..5)
        .map(|i| job(&format!("Acme.P{i}"), format!("{}/f{i}.exe", server.uri()), b"data"))
        .collect();
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, jobs, opts(2, &[])).events).await;
    let t = terminal(&events);
    assert_eq!(t.len(), 5);
    assert!(t.iter().all(|e| matches!(e, DownloadEvent::Done { .. })));
    assert_eq!(max.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn retries_then_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/a.exe"))
        .respond_with(ResponseTemplate::new(500))
        .expect(3).mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let j = job("Acme.App", format!("{}/a.exe", server.uri()), b"good");
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &[])).events).await;
    let t = terminal(&events);
    assert_eq!(t.len(), 1);
    match t[0] {
        DownloadEvent::Failed { reason: DownloadFailure::Network(m), .. } => assert!(m.contains("500"), "{m}"),
        other => panic!("inesperado: {other:?}"),
    }
    server.verify().await;
    assert!(!final_path(&paths, "Acme.App").exists());
}

#[tokio::test]
async fn invalid_path_segments_are_rejected() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("root");
    let paths = Paths::with_root(root.clone());
    let mut j = job("../evil", "http://127.0.0.1:1/a.exe".into(), b"x");
    let mut j2 = job("Acme.App", "http://127.0.0.1:1/a.exe".into(), b"x");
    j2.file_ext = "exe/../../x".into();
    j.version = "1.0".into();
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j, j2], opts(2, &[])).events).await;
    let t = terminal(&events);
    assert_eq!(t.len(), 2);
    assert!(t.iter().all(|e| matches!(e, DownloadEvent::Failed { reason: DownloadFailure::InvalidPath(_), .. })));
    // Nada criado fora do cache (nem o diretório "evil" ao lado da raiz).
    assert!(!root.join("evil").exists());
    assert!(!dir.path().join("evil").exists());
    let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
    assert!(entries.len() <= 1);
}

#[tokio::test]
async fn winget_jobs_are_done_without_network() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(200)).expect(0).mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let mut j = job("Acme.App", format!("{}/a.exe", server.uri()), b"x");
    j.action = JobAction::Winget { mode: WingetMode::Install, scope: None };
    (j.url, j.sha256, j.file_ext) = (String::new(), [0; 32], String::new());
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &["acme.app"])).events).await;
    assert_eq!(
        events,
        vec![DownloadEvent::Done { package_id: "Acme.App".into(), path: std::path::PathBuf::new(), hash_ignored: false }]
    );
    assert!(!paths.download_cache().join("Acme.App").exists());
}

/// Ctrl-C: quem ouvia os eventos sai com o download parado no meio. O `.part` não pode sobrar.
#[tokio::test]
async fn cancelled_download_removes_its_part_file() {
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/a.exe", listener.local_addr().unwrap());
    // Manda o começo do arquivo e não manda mais nada.
    let server = tokio::spawn(async move {
        let (mut s, _) = listener.accept().await.unwrap();
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\nabc").await.unwrap();
        std::future::pending::<()>().await;
    });
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let part = final_path(&paths, "Acme.App").with_extension("exe.part");
    let (events, mut finished) =
        spawn_downloads(reqwest::Client::new(), &paths, vec![job("Acme.App", url, b"x")], opts(2, &[])).split();
    for _ in 0..100 {
        if part.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(part.exists());

    drop(events);
    tokio::time::timeout(Duration::from_secs(5), finished.recv()).await.expect("as tarefas não terminaram");
    assert!(!part.exists());
    server.abort();
}

/// 404 não é passageiro: falha na primeira tentativa, sem esperar.
#[tokio::test]
async fn missing_file_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("GET")).respond_with(ResponseTemplate::new(404)).expect(1).mount(&server).await;
    let dir = tempdir().unwrap();
    let paths = Paths::with_root(dir.path().to_path_buf());
    let j = job("Acme.App", format!("{}/a.exe", server.uri()), b"good");
    let events = collect(spawn_downloads(reqwest::Client::new(), &paths, vec![j], opts(2, &[])).events).await;
    assert!(matches!(terminal(&events)[0], DownloadEvent::Failed { .. }));
}
