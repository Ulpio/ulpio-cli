//! Testes do scheduler com executores falsos e um canal de downloads alimentado à mão.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;

use ulpio::download::{DownloadEvent, DownloadFailure};
use ulpio::elevate::{ElevationError, Executor};
use ulpio::exec::InstallOutcome;
use ulpio::scheduler::{self, JobResult, ProgressSink, SchedulerConfig, Stage};
use ulpio::select::{InstallJob, JobAction, Lane};

fn job(id: &str, elevated: bool, msi_lane: bool) -> InstallJob {
    InstallJob {
        package_id: id.into(),
        version: "1.0.0".into(),
        url: format!("https://example.invalid/{id}"),
        sha256: [7; 32],
        file_ext: if msi_lane { "msi".into() } else { "exe".into() },
        action: JobAction::Run { via_msiexec: msi_lane, raw_args: String::new() },
        elevated,
        lane: if msi_lane { Lane::Msi } else { Lane::General },
        success_codes: vec![0],
        auto_pin: false,
        fallback_reason: None,
        after: Vec::new(),
    }
}

fn done(id: &str) -> DownloadEvent {
    DownloadEvent::Done { package_id: id.into(), path: PathBuf::from(format!(r"C:\cache\{id}")), hash_ignored: false }
}

fn cfg() -> SchedulerConfig {
    SchedulerConfig { general_slots: 3, msi_slots: 1, exe_slots: 1 }
}

/// Executor falso: dorme `delay`, registra concorrência máxima, chamadas e avisa início.
struct FakeExec {
    delay: Duration,
    current: AtomicUsize,
    max: AtomicUsize,
    calls: Mutex<Vec<(String, bool)>>,
    outcomes: HashMap<String, InstallOutcome>,
    started: Option<mpsc::UnboundedSender<String>>,
}

impl FakeExec {
    fn new(delay_ms: u64) -> FakeExec {
        FakeExec {
            delay: Duration::from_millis(delay_ms),
            current: AtomicUsize::new(0),
            max: AtomicUsize::new(0),
            calls: Mutex::new(Vec::new()),
            outcomes: HashMap::new(),
            started: None,
        }
    }
    fn max(&self) -> usize {
        self.max.load(Ordering::SeqCst)
    }
    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().iter().map(|(id, _)| id.clone()).collect()
    }
}

#[async_trait]
impl Executor for FakeExec {
    async fn execute(&self, job: InstallJob, _file: PathBuf, verify_hash: bool) -> InstallOutcome {
        let now = self.current.fetch_add(1, Ordering::SeqCst) + 1;
        self.max.fetch_max(now, Ordering::SeqCst);
        self.calls.lock().unwrap().push((job.package_id.clone(), verify_hash));
        if let Some(tx) = &self.started {
            let _ = tx.send(job.package_id.clone());
        }
        tokio::time::sleep(self.delay).await;
        self.current.fetch_sub(1, Ordering::SeqCst);
        self.outcomes.get(&job.package_id).cloned().unwrap_or(InstallOutcome::Success)
    }
    async fn uninstall(&self, _job: ulpio::exec::uninstall::UninstallJob) -> InstallOutcome {
        InstallOutcome::Success
    }
}

#[derive(Default)]
struct RecSink {
    events: Mutex<Vec<String>>,
}

impl ProgressSink for RecSink {
    fn download(&self, ev: &DownloadEvent) {
        let s = match ev {
            DownloadEvent::Progress { package_id, .. } => format!("progress:{package_id}"),
            DownloadEvent::Done { package_id, .. } => format!("done:{package_id}"),
            DownloadEvent::Failed { package_id, .. } => format!("failed:{package_id}"),
        };
        self.events.lock().unwrap().push(s);
    }
    fn install_started(&self, id: &str) {
        self.events.lock().unwrap().push(format!("start:{id}"));
    }
    fn install_finished(&self, r: &JobResult) {
        let id = match r {
            JobResult::Installed { id, .. } | JobResult::Failed { id, .. } => id,
        };
        self.events.lock().unwrap().push(format!("finish:{id}"));
    }
}

fn installed(id: &str) -> JobResult {
    JobResult::Installed { id: id.into(), reboot: false, hash_ignored: false }
}

async fn feed(events: Vec<DownloadEvent>) -> mpsc::Receiver<DownloadEvent> {
    let (tx, rx) = mpsc::channel(64);
    for e in events {
        tx.send(e).await.unwrap();
    }
    rx
}

#[tokio::test]
async fn msi_jobs_never_overlap() {
    let jobs: Vec<_> = ["m1", "m2", "m3"].iter().map(|id| job(id, true, true)).collect();
    let rx = feed(jobs.iter().map(|j| done(&j.package_id)).collect()).await;
    let elevated = Arc::new(FakeExec::new(80));
    let local = Arc::new(FakeExec::new(10));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Ok(elevated.clone()), cfg(), &sink).await;
    assert_eq!(res, vec![installed("m1"), installed("m2"), installed("m3")]);
    assert_eq!(elevated.max(), 1);
    assert_eq!(elevated.calls().len(), 3);
    assert!(local.calls().is_empty());
}

/// `exe` genérico (Squirrel e afins): fila própria de 1 vaga.
fn exe_job(id: &str) -> InstallJob {
    InstallJob { lane: Lane::Exe, ..job(id, false, false) }
}

#[tokio::test]
async fn exe_lane_jobs_never_overlap() {
    // Dois instaladores Squirrel juntos dividem %LOCALAPPDATA%\SquirrelTemp e se corrompem.
    let jobs: Vec<_> = ["discord", "claude", "x"].iter().map(|id| exe_job(id)).collect();
    let rx = feed(jobs.iter().map(|j| done(&j.package_id)).collect()).await;
    let local = Arc::new(FakeExec::new(80));
    let elevated = Arc::new(FakeExec::new(10));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Ok(elevated), cfg(), &sink).await;
    assert_eq!(res, vec![installed("discord"), installed("claude"), installed("x")]);
    assert_eq!(local.max(), 1);
}

#[tokio::test]
async fn exe_lane_shares_general_slots() {
    // 1 exe + 3 gerais: o exe ocupa uma das 3 vagas gerais, então nunca passam de 3 juntos.
    let jobs = vec![exe_job("e"), job("g1", false, false), job("g2", false, false), job("g3", false, false)];
    let rx = feed(jobs.iter().map(|j| done(&j.package_id)).collect()).await;
    let local = Arc::new(FakeExec::new(100));
    let elevated = Arc::new(FakeExec::new(10));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Ok(elevated), cfg(), &sink).await;
    assert!(res.iter().all(|r| matches!(r, JobResult::Installed { .. })));
    assert_eq!(local.max(), 3);
}

#[tokio::test]
async fn general_jobs_capped_at_three() {
    let ids = ["g1", "g2", "g3", "g4", "g5", "g6"];
    let jobs: Vec<_> = ids.iter().map(|id| job(id, false, false)).collect();
    let rx = feed(jobs.iter().map(|j| done(&j.package_id)).collect()).await;
    let local = Arc::new(FakeExec::new(150));
    let elevated = Arc::new(FakeExec::new(10));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Ok(elevated), cfg(), &sink).await;
    assert_eq!(res, ids.iter().map(|id| installed(id)).collect::<Vec<_>>());
    assert_eq!(local.max(), 3, "deve usar exatamente 3 slots em paralelo");
    assert_eq!(local.calls().len(), 6);
}

#[tokio::test]
async fn msi_lane_and_general_lane_are_independent() {
    // 2 msi (elevados) + 3 gerais (locais, um elevado): msi nunca sobrepõe, gerais até 3.
    let jobs = vec![
        job("m1", true, true),
        job("m2", true, true),
        job("g1", false, false),
        job("g2", true, false),
        job("g3", false, false),
    ];
    let rx = feed(jobs.iter().map(|j| done(&j.package_id)).collect()).await;
    let local = Arc::new(FakeExec::new(100));
    let elevated = Arc::new(FakeExec::new(100));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Ok(elevated.clone()), cfg(), &sink).await;
    assert!(res.iter().all(|r| matches!(r, JobResult::Installed { .. })));
    let mut el = elevated.calls();
    el.sort();
    assert_eq!(el, vec!["g2", "m1", "m2"]);
    // m1 e g2 rodam juntos no elevado (filas diferentes), m2 espera m1.
    assert_eq!(elevated.max(), 2);
}

#[tokio::test]
async fn install_starts_before_all_downloads_finish() {
    let jobs = vec![job("a", false, false), job("b", false, false)];
    let (tx, rx) = mpsc::channel(8);
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let mut fake = FakeExec::new(20);
    fake.started = Some(started_tx);
    let local = Arc::new(fake);
    let elevated = Arc::new(FakeExec::new(10));
    let sink = Arc::new(RecSink::default());

    let (l, e, s) = (local.clone(), elevated.clone(), sink.clone());
    let handle = tokio::spawn(async move { scheduler::run(jobs, rx, l, Ok(e), cfg(), &*s).await });

    tx.send(DownloadEvent::Progress { package_id: "b".into(), bytes: 10, total: Some(100) }).await.unwrap();
    tx.send(done("a")).await.unwrap();
    let first = tokio::time::timeout(Duration::from_secs(5), started_rx.recv()).await.expect("a deve começar").unwrap();
    assert_eq!(first, "a");
    assert_eq!(local.calls(), vec!["a"], "b ainda não terminou o download");

    tx.send(DownloadEvent::Progress { package_id: "b".into(), bytes: 100, total: Some(100) }).await.unwrap();
    tx.send(done("b")).await.unwrap();
    drop(tx);
    let res = tokio::time::timeout(Duration::from_secs(5), handle).await.unwrap().unwrap();
    assert_eq!(res, vec![installed("a"), installed("b")]);

    let ev = sink.events.lock().unwrap().clone();
    let pos = |s: &str| ev.iter().position(|e| e == s).unwrap_or_else(|| panic!("faltou {s} em {ev:?}"));
    assert!(pos("start:a") < pos("done:b"));
    assert!(pos("progress:b") < pos("done:a"));
    assert!(pos("start:b") < pos("finish:b"));
}

#[tokio::test]
async fn denied_elevation_fails_only_elevated_jobs() {
    let jobs = vec![job("adm", true, true), job("usr", false, false)];
    let rx = feed(vec![done("adm"), done("usr")]).await;
    let local = Arc::new(FakeExec::new(10));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink).await;
    match &res[0] {
        JobResult::Failed { id, stage: Stage::Elevation, reason } => {
            assert_eq!(id, "adm");
            assert!(reason.contains("permissão de administrador negada"), "{reason}");
        }
        other => panic!("esperava falha de elevação, veio {other:?}"),
    }
    assert_eq!(res[1], installed("usr"));
    assert_eq!(local.calls(), vec!["usr"]);
    let ev = sink.events.lock().unwrap().clone();
    assert!(ev.contains(&"finish:adm".to_string()));
    assert!(!ev.contains(&"start:adm".to_string()));
}

#[tokio::test]
async fn download_failure_skips_install() {
    let jobs = vec![job("bad", false, false), job("net", true, true), job("ok", false, false)];
    let rx = feed(vec![
        DownloadEvent::Failed {
            package_id: "bad".into(),
            reason: DownloadFailure::HashMismatch { expected: "aa11".into(), actual: "bb22".into() },
        },
        DownloadEvent::Failed { package_id: "net".into(), reason: DownloadFailure::Network("HTTP 404".into()) },
        done("ok"),
    ])
    .await;
    let local = Arc::new(FakeExec::new(10));
    let elevated = Arc::new(FakeExec::new(10));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Ok(elevated.clone()), cfg(), &sink).await;
    match &res[0] {
        JobResult::Failed { id, stage: Stage::Download, reason } => {
            assert_eq!(id, "bad");
            assert!(reason.contains("aa11") && reason.contains("bb22"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    match &res[1] {
        JobResult::Failed { id, stage: Stage::Download, reason } => {
            assert_eq!(id, "net");
            assert!(reason.contains("HTTP 404"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(res[2], installed("ok"));
    assert_eq!(local.calls(), vec!["ok"]);
    assert!(elevated.calls().is_empty());
}

#[tokio::test]
async fn outcomes_map_to_results_and_hash_flag_carries() {
    let jobs = vec![job("rb", false, false), job("ko", false, false), job("ig", false, false)];
    let rx = feed(vec![
        done("rb"),
        done("ko"),
        DownloadEvent::Done { package_id: "ig".into(), path: PathBuf::from(r"C:\x"), hash_ignored: true },
    ])
    .await;
    let mut fake = FakeExec::new(5);
    fake.outcomes.insert("rb".into(), InstallOutcome::SuccessRebootRequired);
    fake.outcomes.insert("ko".into(), InstallOutcome::Failed { code: Some(1603), reason: "instalador retornou código 1603".into() });
    let local = Arc::new(fake);
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Timeout), cfg(), &sink).await;
    assert_eq!(res[0], JobResult::Installed { id: "rb".into(), reboot: true, hash_ignored: false });
    assert_eq!(
        res[1],
        JobResult::Failed { id: "ko".into(), stage: Stage::Install, reason: "instalador retornou código 1603".into() }
    );
    assert_eq!(res[2], JobResult::Installed { id: "ig".into(), reboot: false, hash_ignored: true });
    // verify_hash = !hash_ignored
    let calls = local.calls.lock().unwrap().clone();
    assert!(calls.contains(&("rb".to_string(), true)));
    assert!(calls.contains(&("ig".to_string(), false)));
}

#[tokio::test]
async fn missing_terminal_event_fails_job_instead_of_hanging() {
    let jobs = vec![job("a", false, false), job("ghost", false, false)];
    let rx = feed(vec![done("a"), DownloadEvent::Done { package_id: "unknown".into(), path: PathBuf::new(), hash_ignored: false }]).await;
    let local = Arc::new(FakeExec::new(5));
    let sink = RecSink::default();
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink),
    )
    .await
    .unwrap();
    assert_eq!(res[0], installed("a"));
    assert!(matches!(&res[1], JobResult::Failed { stage: Stage::Download, .. }));
    assert_eq!(local.calls(), vec!["a"]);
}

#[tokio::test]
async fn denied_elevation_needs_no_download_event() {
    // "neto" depende de "pai", que depende de "adm": nenhum dos três é baixado.
    let mut adm = job("adm", true, true);
    adm.after = vec![];
    let jobs = vec![after("neto", &["PAI"]), after("pai", &["adm"]), adm, job("usr", false, false)];
    assert_eq!(scheduler::blocked_by_elevation(&jobs), vec![true, true, true, false]);
    let rx = feed(vec![done("usr")]).await;
    let local = Arc::new(FakeExec::new(5));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink).await;
    assert_eq!(res[0], JobResult::Failed { id: "neto".into(), stage: Stage::Install, reason: "dependência PAI falhou".into() });
    assert_eq!(res[1], JobResult::Failed { id: "pai".into(), stage: Stage::Install, reason: "dependência adm falhou".into() });
    assert!(matches!(&res[2], JobResult::Failed { stage: Stage::Elevation, .. }), "{res:?}");
    assert_eq!(res[3], installed("usr"));
    let ev = sink.events.lock().unwrap().clone();
    for id in ["neto", "pai", "adm", "usr"] {
        assert_eq!(ev.iter().filter(|e| **e == format!("finish:{id}")).count(), 1, "{ev:?}");
    }
}

fn after(id: &str, deps: &[&str]) -> InstallJob {
    InstallJob { after: deps.iter().map(|d| d.to_string()).collect(), ..job(id, false, false) }
}

fn starts(sink: &RecSink) -> Vec<String> {
    let ev = sink.events.lock().unwrap().clone();
    ev.into_iter().filter_map(|e| e.strip_prefix("start:").map(String::from)).collect()
}

#[tokio::test]
async fn dependent_waits_for_dependency() {
    // O download do pai termina primeiro; a instalação dele espera a da dependência (200 ms).
    let jobs = vec![after("pai", &["DEP"]), job("dep", false, false)];
    let rx = feed(vec![done("pai"), done("dep")]).await;
    let local = Arc::new(FakeExec::new(200));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink).await;
    assert_eq!(res, vec![installed("pai"), installed("dep")]);
    assert_eq!(starts(&sink), vec!["dep", "pai"]);
    assert_eq!(local.max(), 1, "o pai não pode rodar junto com a dependência");
}

#[tokio::test]
async fn dependent_fails_when_dependency_fails() {
    let jobs = vec![after("pai", &["dep"]), job("dep", false, false), after("neto", &["pai"])];
    let rx = feed(vec![done("pai"), done("neto"), done("dep")]).await;
    let mut fake = FakeExec::new(20);
    fake.outcomes.insert("dep".into(), InstallOutcome::Failed { code: Some(1), reason: "instalador retornou código 1".into() });
    let local = Arc::new(fake);
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink).await;
    assert_eq!(res[0], JobResult::Failed { id: "pai".into(), stage: Stage::Install, reason: "dependência dep falhou".into() });
    assert_eq!(res[2], JobResult::Failed { id: "neto".into(), stage: Stage::Install, reason: "dependência pai falhou".into() });
    assert_eq!(local.calls(), vec!["dep"]);
}

#[tokio::test]
async fn dependency_download_failure_fails_dependent() {
    let jobs = vec![job("dep", false, false), after("pai", &["dep"])];
    let rx = feed(vec![
        DownloadEvent::Failed { package_id: "dep".into(), reason: DownloadFailure::Network("HTTP 404".into()) },
        done("pai"),
    ])
    .await;
    let local = Arc::new(FakeExec::new(5));
    let sink = RecSink::default();
    let res = scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink).await;
    assert_eq!(res[1], JobResult::Failed { id: "pai".into(), stage: Stage::Install, reason: "dependência dep falhou".into() });
    assert!(local.calls().is_empty());
}

#[tokio::test]
async fn dependency_outside_the_run_is_not_awaited() {
    let jobs = vec![after("pai", &["ja.instalado"])];
    let rx = feed(vec![done("pai")]).await;
    let local = Arc::new(FakeExec::new(5));
    let sink = RecSink::default();
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink),
    )
    .await
    .unwrap();
    assert_eq!(res, vec![installed("pai")]);
}

#[tokio::test]
async fn dependency_cycle_fails_instead_of_hanging() {
    let jobs = vec![after("a", &["b"]), after("b", &["a"])];
    let rx = feed(vec![done("a"), done("b")]).await;
    let local = Arc::new(FakeExec::new(5));
    let sink = RecSink::default();
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        scheduler::run(jobs, rx, local.clone(), Err(ElevationError::Denied), cfg(), &sink),
    )
    .await
    .unwrap();
    assert!(res.iter().all(|r| matches!(r, JobResult::Failed { stage: Stage::Install, .. })), "{res:?}");
    assert!(local.calls().is_empty());
}

fn cancelled(id: &str, stage: Stage) -> JobResult {
    JobResult::Failed { id: id.into(), stage, reason: scheduler::CANCELLED.into() }
}

/// Ctrl-C: o que já está instalando termina; o resto (na fila, esperando dependência ou ainda
/// baixando) vira "cancelado", e o canal de downloads é fechado para os downloads pararem.
#[tokio::test]
async fn cancel_lets_running_installs_finish_and_drops_the_rest() {
    // m1 e m2 na fila MSI (1 vaga): m2 espera m1. d depende de m1. c nunca termina o download.
    let mut d = job("d", false, false);
    d.after = vec!["m1".into()];
    let jobs = vec![job("m1", false, true), job("m2", false, true), d, job("c", false, false)];
    let (tx, rx) = mpsc::channel(8);
    let (started_tx, mut started_rx) = mpsc::unbounded_channel();
    let mut fake = FakeExec::new(300);
    fake.started = Some(started_tx);
    let local = Arc::new(fake);
    let sink = Arc::new(RecSink::default());
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);

    let (l, s) = (local.clone(), sink.clone());
    let handle = tokio::spawn(async move {
        scheduler::run_cancellable(jobs, rx, l, Err(ElevationError::Denied), cfg(), &*s, cancel_rx).await
    });
    for id in ["m1", "m2", "d"] {
        tx.send(done(id)).await.unwrap();
    }
    let first = tokio::time::timeout(Duration::from_secs(5), started_rx.recv()).await.unwrap().unwrap();
    assert_eq!(first, "m1");
    cancel_tx.send(true).unwrap();

    let res = tokio::time::timeout(Duration::from_secs(5), handle).await.expect("não pode travar").unwrap();
    assert_eq!(res, vec![installed("m1"), cancelled("m2", Stage::Install), cancelled("d", Stage::Install), cancelled("c", Stage::Download)]);
    assert_eq!(local.calls(), vec!["m1"]);
    assert!(tx.is_closed(), "downloads precisam ver o canal fechado");
    assert!(!sink.events.lock().unwrap().iter().any(|e| e == "start:m2"));
}

/// Sem o remetente do cancelamento (`run` normal), nada é cancelado.
#[tokio::test]
async fn dropped_cancel_sender_never_cancels() {
    let jobs = vec![job("a", false, false)];
    let rx = feed(vec![done("a")]).await;
    let local = Arc::new(FakeExec::new(50));
    let (cancel_tx, cancel_rx) = tokio::sync::watch::channel(false);
    drop(cancel_tx);
    let sink = RecSink::default();
    let res = scheduler::run_cancellable(jobs, rx, local, Err(ElevationError::Denied), cfg(), &sink, cancel_rx).await;
    assert_eq!(res, vec![installed("a")]);
}
