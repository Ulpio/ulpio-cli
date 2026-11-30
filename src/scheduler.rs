//! Scheduler de instalação: consome os eventos de download e dispara cada instalação assim
//! que o arquivo fica pronto, em duas filas (MSI com 1 vaga, geral com 3), usando o
//! executor local ou o elevado conforme o job.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{Semaphore, mpsc};

use crate::download::{DownloadEvent, DownloadFailure};
use crate::elevate::{ElevationError, Executor};
use crate::exec::InstallOutcome;
use crate::select::InstallJob;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchedulerConfig {
    pub general_slots: usize,
    pub msi_slots: usize,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        SchedulerConfig { general_slots: 3, msi_slots: 1 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Download,
    Elevation,
    Install,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobResult {
    Installed { id: String, reboot: bool, hash_ignored: bool },
    Failed { id: String, stage: Stage, reason: String },
}

/// Recebe o progresso. As chamadas vêm sempre da tarefa do scheduler.
pub trait ProgressSink: Send + Sync {
    fn download(&self, ev: &DownloadEvent);
    fn install_started(&self, id: &str);
    fn install_finished(&self, r: &JobResult);
}

enum Msg {
    Started(usize),
    Finished(usize, JobResult),
}

fn download_reason(f: &DownloadFailure) -> String {
    match f {
        DownloadFailure::Network(s) => format!("falha no download: {s}"),
        DownloadFailure::HashMismatch { expected, actual } => {
            format!("hash SHA256 divergente (esperado {expected}, obtido {actual})")
        }
        DownloadFailure::InvalidPath(s) => format!("caminho inválido para o download: {s}"),
    }
}

fn outcome_result(id: String, outcome: InstallOutcome, hash_ignored: bool) -> JobResult {
    match outcome {
        InstallOutcome::Success => JobResult::Installed { id, reboot: false, hash_ignored },
        InstallOutcome::SuccessRebootRequired => JobResult::Installed { id, reboot: true, hash_ignored },
        InstallOutcome::Failed { reason, .. } => JobResult::Failed { id, stage: Stage::Install, reason },
    }
}

struct State<'a> {
    jobs: Vec<InstallJob>,
    results: Vec<Option<JobResult>>,
    /// package_id → índices de jobs ainda sem evento terminal de download.
    awaiting: HashMap<String, VecDeque<usize>>,
    local: Arc<dyn Executor>,
    elevated: Result<Arc<dyn Executor>, ElevationError>,
    msi: Arc<Semaphore>,
    general: Arc<Semaphore>,
    tx: mpsc::UnboundedSender<Msg>,
    in_flight: usize,
    ui: &'a dyn ProgressSink,
}

impl State<'_> {
    fn finish(&mut self, idx: usize, r: JobResult) {
        self.ui.install_finished(&r);
        self.results[idx] = Some(r);
    }

    fn take(&mut self, id: &str) -> Option<usize> {
        self.awaiting.get_mut(id).and_then(|q| q.pop_front())
    }

    fn on_download(&mut self, ev: DownloadEvent) {
        self.ui.download(&ev);
        match ev {
            DownloadEvent::Progress { .. } => {}
            DownloadEvent::Failed { package_id, reason } => {
                if let Some(idx) = self.take(&package_id) {
                    let r = JobResult::Failed { id: package_id, stage: Stage::Download, reason: download_reason(&reason) };
                    self.finish(idx, r);
                }
            }
            DownloadEvent::Done { package_id, path, hash_ignored } => {
                if let Some(idx) = self.take(&package_id) {
                    self.start_install(idx, path, hash_ignored);
                }
            }
        }
    }

    fn start_install(&mut self, idx: usize, path: PathBuf, hash_ignored: bool) {
        let job = self.jobs[idx].clone();
        let exec = if job.elevated {
            match &self.elevated {
                Ok(e) => e.clone(),
                Err(err) => {
                    let r = JobResult::Failed { id: job.package_id, stage: Stage::Elevation, reason: err.to_string() };
                    self.finish(idx, r);
                    return;
                }
            }
        } else {
            self.local.clone()
        };
        let lane = if job.msi_lane { self.msi.clone() } else { self.general.clone() };
        let tx = self.tx.clone();
        self.in_flight += 1;
        tokio::spawn(async move {
            let permit = lane.acquire_owned().await.ok();
            let _ = tx.send(Msg::Started(idx));
            let id = job.package_id.clone();
            // Supervisão: um pânico no executor ainda gera o resultado do job.
            let inner = tokio::spawn(async move { exec.execute(job, path, !hash_ignored).await });
            let outcome = inner.await.unwrap_or_else(|e| InstallOutcome::Failed {
                code: None,
                reason: format!("falha interna na instalação: {e}"),
            });
            drop(permit);
            let _ = tx.send(Msg::Finished(idx, outcome_result(id, outcome, hash_ignored)));
        });
    }

    fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Started(idx) => self.ui.install_started(&self.jobs[idx].package_id),
            Msg::Finished(idx, r) => {
                self.in_flight -= 1;
                self.finish(idx, r);
            }
        }
    }
}

/// Instala os jobs conforme os downloads terminam. Devolve um resultado por job, na ordem
/// original. O canal de downloads é drenado continuamente (nunca espera instalações).
pub async fn run(
    jobs: Vec<InstallJob>,
    mut downloads: mpsc::Receiver<DownloadEvent>,
    local: Arc<dyn Executor>,
    elevated: Result<Arc<dyn Executor>, ElevationError>,
    cfg: SchedulerConfig,
    ui: &dyn ProgressSink,
) -> Vec<JobResult> {
    let mut awaiting: HashMap<String, VecDeque<usize>> = HashMap::new();
    for (i, j) in jobs.iter().enumerate() {
        awaiting.entry(j.package_id.clone()).or_default().push_back(i);
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut st = State {
        results: vec![None; jobs.len()],
        jobs,
        awaiting,
        local,
        elevated,
        msi: Arc::new(Semaphore::new(cfg.msi_slots.max(1))),
        general: Arc::new(Semaphore::new(cfg.general_slots.max(1))),
        tx,
        in_flight: 0,
        ui,
    };

    let mut downloads_open = true;
    while downloads_open || st.in_flight > 0 {
        tokio::select! {
            ev = downloads.recv(), if downloads_open => match ev {
                Some(ev) => st.on_download(ev),
                None => downloads_open = false,
            },
            Some(msg) = rx.recv() => st.on_msg(msg),
        }
    }

    // Jobs sem evento terminal (não deveria acontecer) falham em vez de sumir.
    let State { jobs, results, .. } = st;
    results
        .into_iter()
        .zip(jobs)
        .map(|(r, j)| {
            r.unwrap_or_else(|| JobResult::Failed {
                id: j.package_id,
                stage: Stage::Download,
                reason: "o download não foi concluído".into(),
            })
        })
        .collect()
}
