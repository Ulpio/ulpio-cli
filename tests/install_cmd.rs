//! Testes do comando `install` de ponta a ponta: CDN e instaladores em wiremock,
//! `Ui` em memória e `SystemOps` falso (sem registro do Windows nem UAC).

mod common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use ulpio::catalog::CatalogSource;
use ulpio::commands::install::{InstallArgs, SystemOps, install};
use ulpio::download::DownloadEvent;
use ulpio::elevate::{ElevationError, Executor};
use ulpio::exec::InstallOutcome;
use ulpio::paths::Paths;
use ulpio::resolve::NeverChooser;
use ulpio::scheduler::{JobResult, ProgressSink};
use ulpio::select::InstallJob;
use ulpio::state::{ManagedPackage, PackageDb};
use ulpio::ui::Ui;

#[derive(Default)]
struct MemUi {
    lines: Mutex<Vec<String>>,
    answer: bool,
    prompts: AtomicUsize,
}

impl MemUi {
    fn yes() -> MemUi {
        MemUi { answer: true, ..Default::default() }
    }
    fn text(&self) -> String {
        self.lines.lock().unwrap().join("\n")
    }
}

impl ProgressSink for MemUi {
    fn download(&self, _: &DownloadEvent) {}
    fn install_started(&self, _: &str) {}
    fn install_finished(&self, _: &JobResult) {}
}

impl Ui for MemUi {
    fn line(&self, s: &str) {
        self.lines.lock().unwrap().push(s.to_string());
    }
    fn confirm(&self, _: &str) -> bool {
        self.prompts.fetch_add(1, Ordering::SeqCst);
        self.answer
    }
    fn begin_installs(&self, _: usize) {}
    fn finish(&self) {}
}

struct FakeExec {
    calls: Mutex<Vec<String>>,
}

#[async_trait]
impl Executor for FakeExec {
    async fn execute(&self, job: InstallJob, _: PathBuf, _: bool) -> InstallOutcome {
        self.calls.lock().unwrap().push(job.package_id);
        InstallOutcome::Success
    }
}

struct FakeSys {
    deny: bool,
    exec: Arc<FakeExec>,
    start_calls: AtomicUsize,
    path_calls: Mutex<Vec<PathBuf>>,
}

impl FakeSys {
    fn new(deny: bool) -> FakeSys {
        FakeSys {
            deny,
            exec: Arc::new(FakeExec { calls: Mutex::new(Vec::new()) }),
            start_calls: AtomicUsize::new(0),
            path_calls: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl SystemOps for FakeSys {
    fn ensure_on_path(&self, dir: &Path) -> anyhow::Result<bool> {
        self.path_calls.lock().unwrap().push(dir.to_path_buf());
        Ok(true)
    }
    async fn start_elevated(&self, _: &Path) -> Result<Arc<dyn Executor>, ElevationError> {
        self.start_calls.fetch_add(1, Ordering::SeqCst);
        if self.deny { Err(ElevationError::Denied) } else { Ok(self.exec.clone()) }
    }
}

/// MSZIP de um bloco só: cabeçalho de 24 bytes + `[u32 tamanho]"CK"deflate`.
fn mszip(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data).unwrap();
    let body = enc.finish().unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(&0xC0E5_510Au32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(data.len() as u64).to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&((body.len() + 2) as u32).to_le_bytes());
    out.extend_from_slice(b"CK");
    out.extend_from_slice(&body);
    out
}

fn portable_zip() -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zw.start_file("sqlite3.exe", zip::write::SimpleFileOptions::default()).unwrap();
    zw.write_all(b"MZ fake portable").unwrap();
    zw.finish().unwrap().into_inner()
}

#[derive(Clone, Copy)]
enum Kind {
    Portable,
    Elevated,
}

struct Pkg {
    id: &'static str,
    prefix: &'static str,
    version: &'static str,
    kind: Kind,
    /// Corpo servido para o instalador.
    body: Vec<u8>,
    /// SHA256 declarado no manifest (None = o do corpo).
    declared: Option<[u8; 32]>,
    /// Número esperado de requisições ao instalador.
    expect_downloads: Option<u64>,
}

fn sqlite(kind_body: Vec<u8>) -> Pkg {
    Pkg {
        id: "SQLite.SQLite",
        prefix: "05050505",
        version: "3.45.0",
        kind: Kind::Portable,
        body: kind_body,
        declared: None,
        expect_downloads: None,
    }
}

fn go() -> Pkg {
    Pkg { id: "GoLang.Go", prefix: "04040404", version: "1.22.0", kind: Kind::Elevated, body: b"go-installer".to_vec(), declared: None, expect_downloads: None }
}

fn lint() -> Pkg {
    Pkg { id: "Foo.GolangCILint", prefix: "07070707", version: "1.0.0", kind: Kind::Elevated, body: b"lint-installer".to_vec(), declared: None, expect_downloads: None }
}

async fn mount(e: &Env, p: &Pkg) {
    let srv = &e.srv;
    let base = srv.uri();
    let sha = p.declared.unwrap_or_else(|| Sha256::digest(&p.body).into());
    let url = format!("{base}/dl/{}.bin", p.id);
    let manifest = match p.kind {
        Kind::Portable => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nInstallerType: zip\nNestedInstallerType: portable\n\
             NestedInstallerFiles:\n- RelativeFilePath: sqlite3.exe\n  PortableCommandAlias: sqlite3\n\
             Installers:\n- Architecture: neutral\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
        Kind::Elevated => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nInstallerType: exe\nScope: machine\n\
             InstallerSwitches:\n  Silent: /S\n\
             Installers:\n- Architecture: neutral\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
    };
    let rel = format!("manifests/{}/{}.yaml", p.id, p.version);
    let version_data = format!(
        "vD:\n- v: \"{}\"\n  rP: {}\n  s256H: {}\n",
        p.version,
        rel,
        hex::encode(Sha256::digest(manifest.as_bytes()))
    );
    // O índice guarda o SHA256 do versionData bruto: grava o hash real no índice de teste.
    let vd_bytes = mszip(version_data.as_bytes());
    let vd_hash = Sha256::digest(&vd_bytes);
    rusqlite::Connection::open(e.paths.index_db())
        .unwrap()
        .execute("UPDATE packages SET hash=?1 WHERE id=?2", rusqlite::params![vd_hash.to_vec(), p.id])
        .unwrap();
    Mock::given(method("GET"))
        .and(path(format!("/packages/{}/{}/versionData.mszyml", p.id, hex::encode(&vd_hash[..4]))))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(vd_bytes))
        .mount(srv)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("/{rel}")))
        .respond_with(ResponseTemplate::new(200).set_body_string(manifest))
        .mount(srv)
        .await;
    let mut m = Mock::given(method("GET"))
        .and(path(format!("/dl/{}.bin", p.id)))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(p.body.clone()));
    if let Some(n) = p.expect_downloads {
        m = m.expect(n);
    }
    m.mount(srv).await;
}

struct Env {
    _dir: tempfile::TempDir,
    paths: Paths,
    src: CatalogSource,
    srv: MockServer,
}

async fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().join("ulpio"));
    paths.ensure_dirs().unwrap();
    common::build_index_db(&paths.catalog_dir()); // índice recente: nada de source2.msix
    let srv = MockServer::start().await;
    let src = CatalogSource { base_url: srv.uri() };
    Env { _dir: dir, paths, src, srv }
}

fn args(pkgs: &[&str]) -> InstallArgs {
    InstallArgs { pkgs: pkgs.iter().map(|s| s.to_string()).collect(), yes: true, ignore_hash: None, dry_run: false }
}

#[tokio::test]
async fn installs_portable_and_records_without_version() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite"), "{toml}");
    assert!(!toml.contains("version"), "{toml}");
    assert!(e.paths.bin_dir().join("sqlite3.exe").exists());
    assert_eq!(*sys.path_calls.lock().unwrap(), vec![e.paths.bin_dir()]);
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 0);
    assert!(ui.text().contains("Pronto: 1 instalados, 0 falhas, 0 pulados"), "{}", ui.text());
}

#[tokio::test]
async fn not_found_does_not_block_others() {
    let e = env().await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite", "naoexiste"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite"));
    let t = ui.text();
    assert!(t.contains("naoexiste") && t.contains("não encontrado"), "{t}");
}

#[tokio::test]
async fn already_managed_is_skipped() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let mut db = PackageDb::default();
    db.upsert(ManagedPackage { id: "SQLite.SQLite".into(), source: "winget".into(), alias: None, pinned: false, auto_pinned: false });
    db.save(&e.paths.packages_file()).unwrap();
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0);
    let t = ui.text();
    assert!(t.contains("já gerenciado pelo Ulpio — use `ulpio update`"), "{t}");
    assert!(t.contains("1 pulados"), "{t}");
}

#[tokio::test]
async fn hash_mismatch_suggests_flag_and_exit_1() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.declared = Some([9; 32]);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    let t = ui.text();
    assert!(t.contains("ulpio install SQLite.SQLite --ignore-hash"), "{t}");
    assert!(!e.paths.packages_file().exists() || !std::fs::read_to_string(e.paths.packages_file()).unwrap().contains("SQLite"));
}

#[tokio::test]
async fn ignore_hash_without_values_installs_and_notes_it() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.declared = Some([9; 32]);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["SQLite.SQLite"]);
    a.ignore_hash = Some(vec![]);
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert!(ui.text().contains("hash ignorado"));
    assert!(!std::fs::read_to_string(e.paths.packages_file()).unwrap().contains("ignore"));
}

#[tokio::test]
async fn dry_run_downloads_nothing() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let mut a = args(&["SQLite.SQLite"]);
    a.dry_run = true;
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0);
    assert!(ui.text().contains(":: 1 pacotes, 0 exigem admin"), "{}", ui.text());
    assert!(!e.paths.packages_file().exists());
}

#[tokio::test]
async fn declined_confirmation_installs_nothing() {
    let e = env().await;
    let mut p = sqlite(portable_zip());
    p.expect_downloads = Some(0);
    mount(&e, &p).await;
    let (ui, sys) = (MemUi::default(), FakeSys::new(false)); // responde "não"
    let mut a = args(&["SQLite.SQLite"]);
    a.yes = false;
    let code = install(&e.paths, &e.src, a, &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert_eq!(ui.prompts.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn elevated_jobs_share_one_elevation() {
    let e = env().await;
    mount(&e, &go()).await;
    mount(&e, &lint()).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(false));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go", "Foo.GolangCILint"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 0, "{}", ui.text());
    assert_eq!(sys.start_calls.load(Ordering::SeqCst), 1);
    let mut calls = sys.exec.calls.lock().unwrap().clone();
    calls.sort();
    assert_eq!(calls, vec!["Foo.GolangCILint".to_string(), "GoLang.Go".to_string()]);
    assert!(ui.text().contains("2 exigem admin (1 UAC)"), "{}", ui.text());
    assert!(sys.path_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn elevation_denied_fails_only_elevated_job() {
    let e = env().await;
    mount(&e, &go()).await;
    mount(&e, &sqlite(portable_zip())).await;
    let (ui, sys) = (MemUi::yes(), FakeSys::new(true));
    let code = install(&e.paths, &e.src, args(&["GoLang.Go", "SQLite.SQLite"]), &NeverChooser, &ui, &sys).await.unwrap();
    assert_eq!(code, 1);
    assert!(ui.text().contains("elevação negada"), "{}", ui.text());
    let toml = std::fs::read_to_string(e.paths.packages_file()).unwrap();
    assert!(toml.contains("SQLite.SQLite") && !toml.contains("GoLang.Go"), "{toml}");
    assert!(sys.exec.calls.lock().unwrap().is_empty());
}
