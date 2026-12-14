//! Fakes compartilhados pelos testes de comando (`install_cmd`, `update_cmd`): `Ui` em memória,
//! `SystemOps` falso (sem registro do Windows nem UAC) e CDN do catálogo em wiremock.
//! Incluído com `#[path = "common/fake.rs"] mod fake;` só por quem usa.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use sha2::{Digest, Sha256};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use ulpio::catalog::CatalogSource;
use ulpio::catalog::manifest::Scope;
use ulpio::commands::install::SystemOps;
use ulpio::download::DownloadEvent;
use ulpio::elevate::{ElevationError, Executor, LocalExecutor};
use ulpio::exec::InstallOutcome;
use ulpio::exec::arp::PortableArp;
use ulpio::exec::uninstall::{UninstallAction, UninstallJob};
use ulpio::installed::ArpEntry;
use ulpio::paths::Paths;
use ulpio::scheduler::{JobResult, ProgressSink};
use ulpio::select::{InstallJob, JobAction};
use ulpio::ui::Ui;

#[derive(Default)]
pub struct MemUi {
    pub lines: Mutex<Vec<String>>,
    /// Resposta de `confirm` e `confirm_default_no`.
    pub answer: bool,
    /// Finge que o stdin é um terminal.
    pub interactive: bool,
    pub prompts: AtomicUsize,
}

impl MemUi {
    pub fn yes() -> MemUi {
        MemUi { answer: true, ..Default::default() }
    }
    pub fn text(&self) -> String {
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
        self.lines.lock().unwrap().push("<confirm>".into());
        self.prompts.fetch_add(1, Ordering::SeqCst);
        self.answer
    }
    fn confirm_default_no(&self, prompt: &str) -> bool {
        self.lines.lock().unwrap().push(format!("<confirm_default_no> {prompt}"));
        self.prompts.fetch_add(1, Ordering::SeqCst);
        self.answer
    }
    fn interactive(&self) -> bool {
        self.interactive
    }
    fn begin_installs(&self, _: usize) {}
    fn finish(&self) {}
}

#[derive(Default)]
pub struct FakeExec {
    pub calls: Mutex<Vec<String>>,
    /// Ação de cada job recebido (ex.: `via_msiexec`).
    pub actions: Mutex<Vec<JobAction>>,
    /// Cada job recebido, na ordem de chegada.
    pub jobs: Mutex<Vec<InstallJob>>,
    /// Antes de instalar, espera até 2 s que este arquivo contenha o texto; senão falha.
    pub wait_for: Option<(PathBuf, String)>,
    /// `UninstallJob`s recebidos.
    pub uninstalls: Mutex<Vec<UninstallJob>>,
    /// Resultado das desinstalações (`None` = `Success`).
    pub uninstall_outcome: Mutex<Option<InstallOutcome>>,
    /// Chaves do registro desinstaladas com sucesso (compartilhado com o `FakeSys`).
    pub uninstalled_keys: Arc<Mutex<Vec<String>>>,
}

/// Chave do registro que a desinstalação apaga (portátil: `Ulpio_<id>`).
pub fn job_key(job: &UninstallJob) -> String {
    match &job.action {
        UninstallAction::Portable => format!("Ulpio_{}", job.package_id),
        UninstallAction::Msi { product_code } => product_code.clone(),
        UninstallAction::Quiet { key } | UninstallAction::Command { key, .. } => key.key_name.clone(),
        UninstallAction::Msix { full_name } => full_name.clone(),
    }
}

/// Registra a desinstalação e, se ela teve sucesso, a chave que sumiu do registro.
fn record_uninstall(
    job: UninstallJob,
    log: &Mutex<Vec<UninstallJob>>,
    outcome: &Mutex<Option<InstallOutcome>>,
    keys: &Mutex<Vec<String>>,
) -> InstallOutcome {
    let out = outcome.lock().unwrap().clone().unwrap_or(InstallOutcome::Success);
    if !matches!(out, InstallOutcome::Failed { .. }) {
        keys.lock().unwrap().push(job_key(&job));
    }
    log.lock().unwrap().push(job);
    out
}

#[async_trait]
impl Executor for FakeExec {
    async fn execute(&self, job: InstallJob, _: PathBuf, _: bool) -> InstallOutcome {
        self.actions.lock().unwrap().push(job.action.clone());
        self.jobs.lock().unwrap().push(job.clone());
        self.calls.lock().unwrap().push(job.package_id);
        if let Some((file, text)) = &self.wait_for {
            let deadline = Instant::now() + Duration::from_secs(30); // só esgota se algo quebrou
            while !std::fs::read_to_string(file).is_ok_and(|s| s.contains(text.as_str())) {
                if Instant::now() > deadline {
                    return InstallOutcome::Failed { code: None, reason: format!("{} sem {text}", file.display()) };
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        InstallOutcome::Success
    }
    async fn uninstall(&self, job: UninstallJob) -> InstallOutcome {
        record_uninstall(job, &self.uninstalls, &self.uninstall_outcome, &self.uninstalled_keys)
    }
}

/// Executor local dos testes: portáteis de verdade (`LocalExecutor`), instaladores fingidos.
pub struct FakeLocal {
    real: LocalExecutor,
    runs: Arc<Mutex<Vec<String>>>,
    args: Arc<Mutex<Vec<String>>>,
    uninstalls: Arc<Mutex<Vec<UninstallJob>>>,
    uninstall_outcome: Arc<Mutex<Option<InstallOutcome>>>,
    uninstalled_keys: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl Executor for FakeLocal {
    async fn execute(&self, job: InstallJob, file: PathBuf, verify: bool) -> InstallOutcome {
        match job.action {
            JobAction::Portable { .. } => self.real.execute(job, file, verify).await,
            JobAction::Run { raw_args, .. } => {
                self.args.lock().unwrap().push(raw_args);
                self.runs.lock().unwrap().push(job.package_id);
                InstallOutcome::Success
            }
            // Sem instalar de verdade: o marcador `<msix>` ocupa o lugar dos argumentos.
            JobAction::Msix { .. } => {
                self.args.lock().unwrap().push("<msix>".into());
                self.runs.lock().unwrap().push(job.package_id);
                InstallOutcome::Success
            }
            JobAction::Winget { .. } => {
                self.args.lock().unwrap().push("<winget>".into());
                self.runs.lock().unwrap().push(job.package_id);
                InstallOutcome::Success
            }
        }
    }
    async fn uninstall(&self, job: UninstallJob) -> InstallOutcome {
        record_uninstall(job, &self.uninstalls, &self.uninstall_outcome, &self.uninstalled_keys)
    }
}

pub struct FakeSys {
    pub deny: bool,
    pub elevated: bool,
    /// Resposta de `winget_available` (padrão: `true`).
    pub winget: bool,
    /// Resposta de `winget_version` quando `winget_versions` está vazia (padrão: `Some("v1.29.380")`).
    pub winget_version: Option<String>,
    /// Respostas de `winget_version`, uma por chamada (simula "antes/depois da instalação").
    pub winget_versions: Mutex<std::collections::VecDeque<Option<String>>>,
    pub exec: Arc<FakeExec>,
    pub local_runs: Arc<Mutex<Vec<String>>>,
    /// `raw_args` de cada instalador rodado pelo executor local.
    pub local_args: Arc<Mutex<Vec<String>>>,
    /// `UninstallJob`s recebidos pelo executor local.
    pub local_uninstalls: Arc<Mutex<Vec<UninstallJob>>>,
    /// Resultado das desinstalações do executor local (`None` = `Success`).
    pub local_uninstall_outcome: Arc<Mutex<Option<InstallOutcome>>>,
    pub start_calls: AtomicUsize,
    /// Chamadas a `clear_legacy_no_remove`.
    pub clear_calls: AtomicUsize,
    pub path_calls: Mutex<Vec<PathBuf>>,
    pub arp_calls: Mutex<Vec<PortableArp>>,
    pub running: Vec<PathBuf>,
    /// Entradas de Apps & Features devolvidas por `installed_apps`.
    pub installed: Vec<ArpEntry>,
    /// Frameworks MSIX devolvidos por `msix_frameworks` (fora de `installed_apps`).
    pub frameworks: Vec<ArpEntry>,
    /// Chamadas a `installed_apps`.
    pub apps_calls: AtomicUsize,
    /// IDs passados a `unregister_portable`.
    pub unregistered: Mutex<Vec<String>>,
    /// Chaves já desinstaladas: somem de `installed_apps` (simula o desinstalador).
    pub uninstalled_keys: Arc<Mutex<Vec<String>>>,
    /// Leituras de `installed_apps` em que uma chave desinstalada ainda aparece (simula o NSIS).
    pub linger: usize,
    lingered: Mutex<HashMap<String, usize>>,
}

impl FakeSys {
    pub fn new(deny: bool) -> FakeSys {
        FakeSys::with_exec(deny, FakeExec::default())
    }
    pub fn with_exec(deny: bool, exec: FakeExec) -> FakeSys {
        let uninstalled_keys = exec.uninstalled_keys.clone();
        FakeSys {
            deny,
            elevated: false,
            winget: true,
            winget_version: Some("v1.29.380".into()),
            winget_versions: Mutex::new(std::collections::VecDeque::new()),
            exec: Arc::new(exec),
            local_runs: Arc::new(Mutex::new(Vec::new())),
            local_args: Arc::new(Mutex::new(Vec::new())),
            local_uninstalls: Arc::new(Mutex::new(Vec::new())),
            local_uninstall_outcome: Arc::new(Mutex::new(None)),
            start_calls: AtomicUsize::new(0),
            clear_calls: AtomicUsize::new(0),
            path_calls: Mutex::new(Vec::new()),
            arp_calls: Mutex::new(Vec::new()),
            running: Vec::new(),
            installed: Vec::new(),
            frameworks: Vec::new(),
            apps_calls: AtomicUsize::new(0),
            unregistered: Mutex::new(Vec::new()),
            uninstalled_keys,
            linger: 0,
            lingered: Mutex::new(HashMap::new()),
        }
    }
}

#[async_trait]
impl SystemOps for FakeSys {
    fn is_on_path(&self, _: &Path) -> anyhow::Result<bool> {
        Ok(true)
    }
    fn ensure_on_path(&self, dir: &Path) -> anyhow::Result<bool> {
        self.path_calls.lock().unwrap().push(dir.to_path_buf());
        Ok(true)
    }
    fn register_portable(&self, rec: &PortableArp) -> anyhow::Result<()> {
        self.arp_calls.lock().unwrap().push(rec.clone());
        Ok(())
    }
    fn clear_legacy_no_remove(&self) -> usize {
        self.clear_calls.fetch_add(1, Ordering::SeqCst);
        0
    }
    fn is_elevated(&self) -> bool {
        self.elevated
    }
    fn winget_available(&self) -> bool {
        self.winget
    }
    fn winget_version(&self) -> Option<String> {
        self.winget_versions.lock().unwrap().pop_front().unwrap_or_else(|| self.winget_version.clone())
    }
    fn running_executables(&self) -> Vec<PathBuf> {
        self.running.clone()
    }
    fn installed_apps(&self) -> Vec<ArpEntry> {
        self.apps_calls.fetch_add(1, Ordering::SeqCst);
        let gone = self.uninstalled_keys.lock().unwrap().clone();
        let mut lingered = self.lingered.lock().unwrap();
        self.installed
            .iter()
            .filter(|e| {
                if !gone.iter().any(|k| k.eq_ignore_ascii_case(&e.key_name)) {
                    return true;
                }
                let n = lingered.entry(e.key_name.to_lowercase()).or_insert(0);
                *n += 1;
                *n <= self.linger
            })
            .cloned()
            .collect()
    }
    fn registration_wait(&self) -> Duration {
        Duration::ZERO
    }
    fn msix_frameworks(&self) -> Vec<ArpEntry> {
        self.frameworks.clone()
    }
    fn unregister_portable(&self, id: &str) -> anyhow::Result<()> {
        self.unregistered.lock().unwrap().push(id.to_string());
        self.uninstalled_keys.lock().unwrap().push(format!("Ulpio_{id}"));
        Ok(())
    }
    fn local_executor(&self, paths: &Paths) -> Arc<dyn Executor> {
        Arc::new(FakeLocal {
            real: LocalExecutor::new(paths.clone()),
            runs: self.local_runs.clone(),
            args: self.local_args.clone(),
            uninstalls: self.local_uninstalls.clone(),
            uninstall_outcome: self.local_uninstall_outcome.clone(),
            uninstalled_keys: self.uninstalled_keys.clone(),
        })
    }
    async fn start_elevated(&self, _: &Path) -> Result<Arc<dyn Executor>, ElevationError> {
        self.start_calls.fetch_add(1, Ordering::SeqCst);
        if self.deny { Err(ElevationError::Denied) } else { Ok(self.exec.clone()) }
    }
}

/// MSZIP de um bloco só: cabeçalho de 24 bytes + `[u32 tamanho]"CK"deflate`.
pub fn mszip(data: &[u8]) -> Vec<u8> {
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

/// Sempre os mesmos bytes: com a hora atual dentro, o hash mudaria entre uma chamada e outra.
pub fn portable_zip() -> Vec<u8> {
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    zw.start_file("sqlite3.exe", opts).unwrap();
    zw.write_all(b"MZ fake portable").unwrap();
    zw.finish().unwrap().into_inner()
}

#[derive(Clone, Copy)]
pub enum Kind {
    Portable,
    Elevated,
    /// Inno sem `Scope` nem `ElevationRequirement`.
    Inno,
    /// Só MSI, `Scope: machine`.
    Msi,
    /// Nullsoft e MSI, ambos `Scope: machine` (como o 7-Zip).
    ExeAndMsi,
    /// Nullsoft e MSIX, ambos `Scope: machine` (como o Windows Terminal).
    ExeAndMsix,
    /// Só PWA, tipo que o Ulpio não instala (cai no fallback do winget).
    Pwa,
    /// Só MSIX direto, sem escopo (como o App Installer).
    Msix,
}

pub struct Pkg {
    pub id: &'static str,
    /// Versão do manifest; `mount` também a grava como `latest_version` no índice.
    pub version: &'static str,
    pub kind: Kind,
    /// Corpo servido para o instalador.
    pub body: Vec<u8>,
    /// SHA256 declarado no manifest (None = o do corpo).
    pub declared: Option<[u8; 32]>,
    /// Número esperado de requisições ao instalador.
    pub expect_downloads: Option<u64>,
    /// Manifest declara `Dependencies.PackageDependencies`: [`VCREDIST`] com `MinimumVersion: 14.0`.
    pub deps: bool,
    /// YAML extra acrescentado à raiz do manifest (ex.: `AppsAndFeaturesEntries`).
    pub extra: &'static str,
}

pub fn sqlite(kind_body: Vec<u8>) -> Pkg {
    Pkg {
        id: "SQLite.SQLite",
        version: "3.45.0",
        kind: Kind::Portable,
        body: kind_body,
        declared: None,
        expect_downloads: None,
        deps: false,
        extra: "",
    }
}

pub fn go() -> Pkg {
    Pkg { id: "GoLang.Go", version: "1.22.0", kind: Kind::Elevated, body: b"go-installer".to_vec(), declared: None, expect_downloads: None, deps: false, extra: "" }
}

pub fn lint() -> Pkg {
    Pkg { id: "Foo.GolangCILint", version: "1.0.0", kind: Kind::Elevated, body: b"lint-installer".to_vec(), declared: None, expect_downloads: None, deps: false, extra: "" }
}

pub const VCREDIST: &str = "Microsoft.VCRedist.2015+.x64";
/// ProductCode da entrada de Apps & Features do [`VCREDIST`] no índice de teste.
pub const VCREDIST_CODE: &str = "{vcredist-x64}";

/// O VC++ Redistributable, que não está no índice de teste: [`add_vcredist`] o acrescenta.
pub fn vcredist() -> Pkg {
    Pkg { id: VCREDIST, version: "14.40.0", kind: Kind::Elevated, body: b"vcredist".to_vec(), declared: None, expect_downloads: None, deps: false, extra: "" }
}

/// Acrescenta o [`VCREDIST`] ao índice (com o ProductCode [`VCREDIST_CODE`]); `mount` grava o hash.
pub fn add_vcredist(e: &Env) {
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    conn.execute(
        "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES(100,?1,'Microsoft Visual C++ Redistributable',NULL,'14.40.0',?2)",
        rusqlite::params![VCREDIST, vec![0u8; 32]],
    )
    .unwrap();
    conn.execute("INSERT INTO productcodes2 VALUES(?1,100)", rusqlite::params![VCREDIST_CODE]).unwrap();
}

pub const APP_INSTALLER: &str = "Microsoft.AppInstaller";

/// O App Installer (que provê o winget), MSIX direto.
pub fn appinstaller() -> Pkg {
    Pkg { id: APP_INSTALLER, version: "1.29.380", kind: Kind::Msix, body: b"msix".to_vec(), declared: None, expect_downloads: None, deps: false, extra: "" }
}

/// Acrescenta o [`APP_INSTALLER`] ao índice, com o PFN (minúsculo, como no índice do winget).
pub fn add_appinstaller(e: &Env) {
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    conn.execute(
        "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES(102,?1,'App Installer',NULL,'1.29.380',?2)",
        rusqlite::params![APP_INSTALLER, vec![0u8; 32]],
    )
    .unwrap();
    conn.execute("INSERT INTO pfns2 VALUES('microsoft.desktopappinstaller_8wekyb3d8bbwe',102)", []).unwrap();
}

/// Entrada MSIX do App Installer instalado.
pub fn appinstaller_entry() -> ArpEntry {
    ArpEntry {
        key_name: "Microsoft.DesktopAppInstaller_1.29.380.0_x64__8wekyb3d8bbwe".into(),
        display_name: "App Installer".into(),
        display_version: Some("1.29.380.0".into()),
        publisher: Some("Microsoft Corporation".into()),
        install_location: None,
        display_icon: None,
        scope: Scope::User,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: Some("Microsoft.DesktopAppInstaller_8wekyb3d8bbwe".into()),
        uninstall: Default::default(),
    }
}

pub async fn mount(e: &Env, p: &Pkg) {
    mount_versions(e, p, &[]).await
}

/// Como [`mount`], com versões anteriores no catálogo (mesmo instalador).
pub async fn mount_versions(e: &Env, p: &Pkg, older: &[&str]) {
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
        Kind::Inno => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nInstallerType: inno\n\
             Installers:\n- Architecture: neutral\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
        Kind::Msi => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nScope: machine\n\
             Installers:\n- Architecture: x64\n  InstallerType: msi\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
        Kind::ExeAndMsi => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nScope: machine\n\
             Installers:\n- Architecture: x64\n  InstallerType: nullsoft\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n\
             - Architecture: x64\n  InstallerType: msi\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
        Kind::ExeAndMsix => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nScope: machine\nInstallers:\n- Architecture: x64\n  InstallerType: nullsoft\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n- Architecture: x64\n  InstallerType: msix\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
        Kind::Msix => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nInstallerType: msix\n\
             Installers:\n- Architecture: neutral\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
        Kind::Pwa => format!(
            "PackageIdentifier: {id}\nPackageVersion: {v}\nInstallerType: pwa\n\
             Installers:\n- Architecture: neutral\n  InstallerUrl: {url}\n  InstallerSha256: {sha}\n",
            id = p.id, v = p.version, sha = hex::encode(sha)
        ),
    };
    let manifest = if p.deps {
        manifest + "Dependencies:
  PackageDependencies:
  - PackageIdentifier: Microsoft.VCRedist.2015+.x64
    MinimumVersion: 14.0
"
    } else {
        manifest
    };
    let manifest = manifest + p.extra;
    let rel = format!("manifests/{}/{}.yaml", p.id, p.version);
    let mut version_data = format!(
        "vD:\n- v: \"{}\"\n  rP: {}\n  s256H: {}\n",
        p.version,
        rel,
        hex::encode(Sha256::digest(manifest.as_bytes()))
    );
    for v in older {
        let rel = format!("manifests/{}/{v}.yaml", p.id);
        let old = manifest.replace(&format!("PackageVersion: {}", p.version), &format!("PackageVersion: {v}"));
        version_data += &format!("- v: \"{v}\"\n  rP: {rel}\n  s256H: {}\n", hex::encode(Sha256::digest(old.as_bytes())));
        Mock::given(method("GET"))
            .and(path(format!("/{rel}")))
            .respond_with(ResponseTemplate::new(200).set_body_string(old))
            .mount(srv)
            .await;
    }
    // O índice guarda o SHA256 do versionData bruto: grava o hash real (e a versão) no índice de teste.
    let vd_bytes = mszip(version_data.as_bytes());
    let vd_hash = Sha256::digest(&vd_bytes);
    rusqlite::Connection::open(e.paths.index_db())
        .unwrap()
        .execute(
            "UPDATE packages SET hash=?1, latest_version=?2 WHERE id=?3",
            rusqlite::params![vd_hash.to_vec(), p.version, p.id],
        )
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

pub struct Env {
    pub _dir: tempfile::TempDir,
    pub paths: Paths,
    pub src: CatalogSource,
    pub srv: MockServer,
}

pub async fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(dir.path().join("ulpio"));
    paths.ensure_dirs().unwrap();
    crate::common::build_index_db(&paths.catalog_dir()); // índice recente: nada de source2.msix
    let srv = MockServer::start().await;
    let src = CatalogSource { base_url: srv.uri() };
    Env { _dir: dir, paths, src, srv }
}

pub fn ulpio_pkg() -> Pkg {
    Pkg { id: "Ulpio.Ulpio", version: "99.0.0", kind: Kind::Portable, body: portable_zip(), declared: None, expect_downloads: Some(0), deps: false, extra: "" }
}

/// Põe o próprio Ulpio no catálogo de teste e devolve a entrada que o winget grava ao instalá-lo.
pub async fn add_ulpio(e: &Env) -> ArpEntry {
    const KEY: &str = "Ulpio.Ulpio_Microsoft.Winget.Source_8wekyb3d8bbwe";
    let conn = rusqlite::Connection::open(e.paths.index_db()).unwrap();
    conn.execute(
        "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES(110,'Ulpio.Ulpio','Ulpio','ulpio','99.0.0',?1)",
        rusqlite::params![vec![0u8; 32]],
    )
    .unwrap();
    conn.execute("INSERT INTO productcodes2 VALUES(?1,110)", rusqlite::params![KEY.to_lowercase()]).unwrap();
    drop(conn);
    mount(e, &ulpio_pkg()).await;
    ArpEntry {
        key_name: KEY.into(),
        display_name: "Ulpio".into(),
        display_version: Some("0.8.2".into()),
        publisher: Some("Ulpio Netto".into()),
        install_location: None,
        display_icon: None,
        scope: Scope::User,
        ulpio_id: None,
        msi: false,
        wow32: false,
        msix: None,
        uninstall: Default::default(),
    }
}
