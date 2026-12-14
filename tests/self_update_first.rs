//! `ulpio update` troca o próprio ulpio.exe antes de mexer nos pacotes, e quem mexe neles é a
//! versão nova. Roda o binário de verdade a partir de `<ULPIO_HOME>\bin`, com servidor local.

mod common;
#[path = "common/fake.rs"]
mod fake;

use std::path::PathBuf;
use std::process::Output;

use fake::{Env, env};
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn exe(e: &Env) -> PathBuf {
    e.paths.bin_dir().join("ulpio.exe")
}

/// Instala o ulpio de teste em `bin\` e publica `new` como release 99.0.0, consultada `checks` vezes.
async fn setup(new: &[u8], checks: u64) -> Env {
    let e = env().await;
    std::fs::create_dir_all(e.paths.bin_dir()).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_ulpio"), exe(&e)).unwrap();
    let base = e.srv.uri();
    let body = serde_json::json!({
        "tag_name": "v99.0.0",
        "assets": [
            {"name": "ulpio.exe", "browser_download_url": format!("{base}/rel/ulpio.exe")},
            {"name": "ulpio.exe.sha256", "browser_download_url": format!("{base}/rel/ulpio.exe.sha256")}
        ]
    });
    Mock::given(method("GET")).and(path("/latest")).respond_with(ResponseTemplate::new(200).set_body_json(body)).expect(checks).mount(&e.srv).await;
    let sha = hex::encode(Sha256::digest(new));
    Mock::given(method("GET")).and(path("/rel/ulpio.exe")).respond_with(ResponseTemplate::new(200).set_body_bytes(new.to_vec())).mount(&e.srv).await;
    Mock::given(method("GET")).and(path("/rel/ulpio.exe.sha256")).respond_with(ResponseTemplate::new(200).set_body_string(sha)).mount(&e.srv).await;
    e
}

async fn run(e: &Env, args: &[&str]) -> (Output, String) {
    run_exe(e, exe(e), args).await
}

async fn run_exe(e: &Env, exe: PathBuf, args: &[&str]) -> (Output, String) {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args)
        .env("ULPIO_HOME", e.paths.bin_dir().parent().unwrap())
        .env("ULPIO_CDN", e.srv.uri())
        .env("ULPIO_LANG", "pt")
        .env("ULPIO_RELEASES_URL", format!("{}/latest", e.srv.uri()))
        .stdin(std::process::Stdio::null());
    let out = tokio::task::spawn_blocking(move || cmd.output().unwrap()).await.unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out, text)
}

#[tokio::test]
async fn new_version_takes_over_before_packages() {
    // A "versão nova" é outro programa: se o ulpio antigo cuidasse dos pacotes, a saída diria.
    let other = std::fs::read(r"C:\Windows\System32\whoami.exe").unwrap();
    let e = setup(&other, 1).await;
    let (out, text) = run(&e, &["update", "-y"]).await;
    assert!(text.contains(&format!(":: ulpio atualizado: {CURRENT} → 99.0.0")), "{text}");
    assert!(!text.contains("Nada para atualizar"), "{text}");
    assert_eq!(out.status.code(), Some(1), "código de saída do programa novo: {text}");
    assert_eq!(std::fs::read(exe(&e)).unwrap(), other);
}

#[tokio::test]
async fn updated_ulpio_finishes_the_update_without_looping() {
    // O release diz 99.0.0, mas o exe publicado continua se dizendo a versão atual.
    let mut new = std::fs::read(env!("CARGO_BIN_EXE_ulpio")).unwrap();
    new.extend_from_slice(b"nova");
    let e = setup(&new, 1).await;
    let (out, text) = run(&e, &["-y"]).await;
    let updated = text.find(":: ulpio atualizado").unwrap_or_else(|| panic!("{text}"));
    let history = ulpio::history::load(&e.paths).unwrap();
    assert_eq!((history.len(), history[0].id.as_str(), history[0].to.as_deref()), (1, "ulpio", Some("99.0.0")));
    let packages = text.find(":: Nada para atualizar").unwrap_or_else(|| panic!("{text}"));
    assert!(updated < packages, "{text}");
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(std::fs::read(exe(&e)).unwrap(), new);
}

#[tokio::test]
async fn failed_self_update_still_updates_packages() {
    let e = setup(b"", 0).await;
    e.srv.reset().await; // sem release nenhum: 404
    let (out, text) = run(&e, &["update", "-y"]).await;
    assert!(text.contains("aviso: não foi possível verificar/atualizar o ulpio"), "{text}");
    assert!(text.contains(":: Nada para atualizar"), "{text}");
    assert_eq!(out.status.code(), Some(0), "{text}");
}

#[tokio::test]
async fn dry_run_only_tells() {
    let e = setup(b"novo", 1).await;
    let (out, text) = run(&e, &["update", "--dry-run"]).await;
    assert!(text.contains(&format!(":: ulpio {CURRENT} → 99.0.0 disponível")), "{text}");
    assert!(text.contains(":: Nada para atualizar"), "{text}");
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_ne!(std::fs::read(exe(&e)).unwrap(), b"novo");
}

#[tokio::test]
async fn named_packages_do_not_touch_ulpio() {
    let e = setup(b"novo", 0).await;
    let (_, text) = run(&e, &["update", "nao-existe-mesmo", "-y"]).await;
    assert!(!text.contains("99.0.0"), "{text}");
    assert_ne!(std::fs::read(exe(&e)).unwrap(), b"novo");
}

#[tokio::test]
async fn copy_installed_by_winget_only_points_to_winget() {
    let e = setup(b"novo", 1).await;
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join(r"WinGet\Packages\Ulpio.Ulpio__DefaultSource");
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("ulpio.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_ulpio"), &copy).unwrap();
    let (out, text) = run_exe(&e, copy.clone(), &["update", "-y"]).await;
    assert!(text.contains(&format!(":: ulpio {CURRENT} → 99.0.0 disponível; quando chegar ao winget: winget upgrade Ulpio.Ulpio")), "{text}");
    assert!(text.contains(":: Nada para atualizar"), "{text}");
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_ne!(std::fs::read(&copy).unwrap(), b"novo");
}

#[tokio::test]
async fn naming_ulpio_updates_it() {
    let mut new = std::fs::read(env!("CARGO_BIN_EXE_ulpio")).unwrap();
    new.extend_from_slice(b"nova");
    let e = setup(&new, 1).await;
    let (out, text) = run(&e, &["update", "ulpio", "-y"]).await;
    assert!(text.contains(&format!(":: ulpio atualizado: {CURRENT} → 99.0.0")), "{text}");
    assert!(text.contains(":: Nada para atualizar"), "{text}");
    assert_eq!(out.status.code(), Some(0), "{text}");
    assert_eq!(std::fs::read(exe(&e)).unwrap(), new);
}
