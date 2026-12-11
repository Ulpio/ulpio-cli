use sha2::{Digest, Sha256};
use ulpio::selfupdate::{Release, cleanup_old, fetch_latest, self_update};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn sha_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn release_for(server: &MockServer, version: &str) -> Release {
    Release {
        version: version.to_string(),
        exe_url: format!("{}/dl/ulpio.exe", server.uri()),
        sha_url: format!("{}/dl/ulpio.exe.sha256", server.uri()),
    }
}

async fn serve(server: &MockServer, exe: &[u8], sha_body: String) {
    Mock::given(method("GET")).and(path("/dl/ulpio.exe")).respond_with(ResponseTemplate::new(200).set_body_bytes(exe.to_vec())).mount(server).await;
    Mock::given(method("GET")).and(path("/dl/ulpio.exe.sha256")).respond_with(ResponseTemplate::new(200).set_body_string(sha_body)).mount(server).await;
}

fn installed_exe() -> (tempfile::TempDir, std::path::PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let exe = bin.join("ulpio.exe");
    std::fs::write(&exe, "velho").unwrap();
    (tmp, exe)
}

#[tokio::test]
async fn fetch_latest_reads_tag_and_assets() {
    let server = MockServer::start().await;
    let body = serde_json::json!({
        "tag_name": "v0.4.1",
        "assets": [
            {"name": "install.ps1", "browser_download_url": "https://example.com/install.ps1"},
            {"name": "ulpio.exe", "browser_download_url": "https://example.com/ulpio.exe"},
            {"name": "ulpio.exe.sha256", "browser_download_url": "https://example.com/ulpio.exe.sha256"}
        ]
    });
    Mock::given(method("GET")).and(path("/latest")).respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&server).await;
    let r = fetch_latest(&reqwest::Client::new(), &format!("{}/latest", server.uri())).await.unwrap();
    assert_eq!(r.version, "0.4.1");
    assert_eq!(r.exe_url, "https://example.com/ulpio.exe");
    assert_eq!(r.sha_url, "https://example.com/ulpio.exe.sha256");
}

#[tokio::test]
async fn fetch_latest_errors_without_assets() {
    let server = MockServer::start().await;
    let body = serde_json::json!({
        "tag_name": "v0.4.1",
        "assets": [{"name": "ulpio.exe", "browser_download_url": "https://example.com/ulpio.exe"}]
    });
    Mock::given(method("GET")).and(path("/latest")).respond_with(ResponseTemplate::new(200).set_body_json(body)).mount(&server).await;
    let err = fetch_latest(&reqwest::Client::new(), &format!("{}/latest", server.uri())).await.unwrap_err();
    assert!(format!("{err:#}").contains("ulpio.exe.sha256"), "{err:#}");
}

#[tokio::test]
async fn newer_release_replaces_exe() {
    let server = MockServer::start().await;
    serve(&server, b"novo", format!("{}  ulpio.exe\n", sha_hex(b"novo"))).await;
    let (_tmp, exe) = installed_exe();
    let got = self_update(&reqwest::Client::new(), &release_for(&server, "0.4.1"), "0.4.0", &exe).await.unwrap();
    assert_eq!(got.as_deref(), Some("0.4.1"));
    assert_eq!(std::fs::read(&exe).unwrap(), b"novo");
    assert_eq!(std::fs::read(exe.with_file_name("ulpio.exe.old")).unwrap(), b"velho");
    assert!(!exe.with_file_name("ulpio.exe.new").exists());
}

#[tokio::test]
async fn same_version_does_nothing() {
    let server = MockServer::start().await;
    let (_tmp, exe) = installed_exe();
    let got = self_update(&reqwest::Client::new(), &release_for(&server, "0.4.0"), "0.4.0", &exe).await.unwrap();
    assert_eq!(got, None);
    assert!(server.received_requests().await.unwrap().is_empty());
    assert_eq!(std::fs::read(&exe).unwrap(), b"velho");
}

#[tokio::test]
async fn bad_hash_keeps_current_exe() {
    let server = MockServer::start().await;
    serve(&server, b"novo", "0".repeat(64)).await;
    let (_tmp, exe) = installed_exe();
    let err = self_update(&reqwest::Client::new(), &release_for(&server, "0.4.1"), "0.4.0", &exe).await.unwrap_err();
    assert!(format!("{err:#}").contains("SHA256"), "{err:#}");
    assert_eq!(std::fs::read(&exe).unwrap(), b"velho");
    assert!(!exe.with_file_name("ulpio.exe.new").exists());
    assert!(!exe.with_file_name("ulpio.exe.old").exists());
}

#[test]
fn cleanup_old_removes_leftover() {
    let (_tmp, exe) = installed_exe();
    let old = exe.with_file_name("ulpio.exe.old");
    std::fs::write(&old, "x").unwrap();
    cleanup_old(&exe);
    assert!(!old.exists());
    cleanup_old(&exe); // sem arquivo: sem erro
}

/// O install.ps1 usa `ulpio.exe.old.<guid>` quando o `.old` está travado.
#[test]
fn cleanup_old_removes_numbered_leftovers_only() {
    let (_tmp, exe) = installed_exe();
    let extra = exe.with_file_name("ulpio.exe.old.0123abcd");
    let other = exe.with_file_name("outro.exe.old.1");
    std::fs::write(&extra, "x").unwrap();
    std::fs::write(&other, "x").unwrap();
    cleanup_old(&exe);
    assert!(!extra.exists());
    assert!(other.exists(), "só os .old deste exe");
}
