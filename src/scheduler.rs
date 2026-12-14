//! Scheduler de instalação: consome os eventos de download e dispara cada instalação assim
//! que o arquivo fica pronto, em filas (MSI com 1 vaga, geral com 3 e `exe` genérico com 1
//! vaga que também ocupa uma geral), usando o
//! executor local ou o elevado conforme o job. Um job com `after` só começa a instalar depois
//! que as dependências dele (as presentes nesta execução) foram instaladas com sucesso.

use crate::{tr, ts};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::{Semaphore, mpsc, watch};

use crate::download::{DownloadEvent, DownloadFailure};
use crate::elevate::{ElevationError, Executor};
use crate::exec::InstallOutcome;
use crate::select::{InstallJob, Lane};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchedulerConfig {
    pub general_slots: usize,
    pub msi_slots: usize,
    pub exe_slots: usize,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        SchedulerConfig { general_slots: 3, msi_slots: 1, exe_slots: 1 }
    }
}

/// Motivo dos jobs que não chegaram a instalar porque o usuário apertou Ctrl-C.
pub const CANCELLED: crate::lang::Text = crate::lang::Text::new(
    "cancelado (Ctrl-C)",
    "cancelled (Ctrl-C)",
);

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
        DownloadFailure::Network(s) => tr!("falha no download: {s}", "download failed: {s}"),
        DownloadFailure::HashMismatch { expected, actual } => {
            tr!("hash SHA256 divergente (esperado {expected}, obtido {actual})", "SHA256 hash mismatch (expected {expected}, got {actual})")
        }
        DownloadFailure::InvalidPath(s) => tr!("caminho inválido para o download: {s}", "invalid download path: {s}"),
    }
}

/// Por job: `true` se ele não instala sem elevação, por exigir admin ou por depender (mesmo
/// indiretamente) de um job que exige.
pub fn blocked_by_elevation(jobs: &[InstallJob]) -> Vec<bool> {
    let mut blocked: Vec<bool> = jobs.iter().map(|j| j.elevated).collect();
    loop {
        let more: Vec<usize> = (0..jobs.len()).filter(|&i| !blocked[i] && blocked_dep(jobs, &blocked, i).is_some()).collect();
        if more.is_empty() {
            return blocked;
        }
        for i in more {
            blocked[i] = true;
        }
    }
}

/// Primeira dependência bloqueada do job `idx`.
fn blocked_dep<'a>(jobs: &'a [InstallJob], blocked: &[bool], idx: usize) -> Option<&'a String> {
    jobs[idx]
        .after
        .iter()
        .find(|dep| jobs.iter().enumerate().any(|(i, j)| i != idx && blocked[i] && j.package_id.eq_ignore_ascii_case(dep)))
}

fn outcome_result(id: String, outcome: InstallOutcome, hash_ignored: bool) -> JobResult {
    match outcome {
        InstallOutcome::Success => JobResult::Installed { id, reboot: false, hash_ignored },
        InstallOutcome::SuccessRebootRequired => JobResult::Installed { id, reboot: true, hash_ignored },
        InstallOutcome::Failed { reason, .. } => JobResult::Failed { id, stage: Stage::Install, reason },
    }
}

/// Situação das dependências de um job.
enum Deps {
    Ready,
    Waiting,
    /// ID (como está no `after`) da dependência que falhou.
    Failed(String),
}

struct State<'a> {
    jobs: Vec<InstallJob>,
    results: Vec<Option<JobResult>>,
    /// package_id → índices de jobs ainda sem evento terminal de download.
    awaiting: HashMap<String, VecDeque<usize>>,
    /// package_id minúsculo → índices dos jobs com esse ID.
    by_id: HashMap<String, Vec<usize>>,
    /// Jobs com o download pronto esperando dependências: (índice, arquivo, hash ignorado).
    parked: Vec<(usize, PathBuf, bool)>,
    local: Arc<dyn Executor>,
    elevated: Result<Arc<dyn Executor>, ElevationError>,
    msi: Arc<Semaphore>,
    general: Arc<Semaphore>,
    exe: Arc<Semaphore>,
    tx: mpsc::UnboundedSender<Msg>,
    in_flight: usize,
    ui: &'a dyn ProgressSink,
    /// Ctrl-C: nenhuma instalação nova começa (também vista pelas tarefas na fila das vagas).
    cancelled: Arc<AtomicBool>,
}

impl State<'_> {
    fn finish(&mut self, idx: usize, r: JobResult) {
        self.ui.install_finished(&r);
        self.results[idx] = Some(r);
        self.release_parked();
    }

    /// IDs do `after` que não são jobs desta execução (já instalados, por exemplo) não contam.
    fn deps(&self, idx: usize) -> Deps {
        let mut waiting = false;
        for dep in &self.jobs[idx].after {
            for &i in self.by_id.get(&dep.to_lowercase()).into_iter().flatten().filter(|&&i| i != idx) {
                match &self.results[i] {
                    None => waiting = true,
                    Some(JobResult::Installed { .. }) => {}
                    Some(JobResult::Failed { .. }) => return Deps::Failed(dep.clone()),
                }
            }
        }
        if waiting { Deps::Waiting } else { Deps::Ready }
    }

    /// Primeira dependência do job ainda sem resultado.
    fn unfinished_dep(&self, idx: usize) -> String {
        let pending = |dep: &&String| {
            self.by_id.get(&dep.to_lowercase()).into_iter().flatten().any(|&i| i != idx && self.results[i].is_none())
        };
        self.jobs[idx].after.iter().find(pending).cloned().unwrap_or_default()
    }

    /// Download pronto: instala, falha pela dependência ou espera por ela.
    fn ready(&mut self, idx: usize, path: PathBuf, hash_ignored: bool) {
        match self.deps(idx) {
            Deps::Ready => self.start_install(idx, path, hash_ignored),
            Deps::Waiting => self.parked.push((idx, path, hash_ignored)),
            Deps::Failed(dep) => {
                let id = self.jobs[idx].package_id.clone();
                let r = JobResult::Failed { id, stage: Stage::Install, reason: tr!("dependência {dep} falhou", "dependency {dep} failed") };
                self.finish(idx, r);
            }
        }
    }

    /// Libera os jobs estacionados cujas dependências terminaram.
    fn release_parked(&mut self) {
        while let Some(pos) = self.parked.iter().position(|(idx, ..)| !matches!(self.deps(*idx), Deps::Waiting)) {
            let (idx, path, hash_ignored) = self.parked.remove(pos);
            self.ready(idx, path, hash_ignored);
        }
    }

    /// Ctrl-C: quem ainda baixa ou espera dependência falha como cancelado; quem espera vaga
    /// desiste ao pegar a vaga; quem já está instalando termina.
    fn cancel(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
        for (idx, ..) in std::mem::take(&mut self.parked) {
            let id = self.jobs[idx].package_id.clone();
            self.finish(idx, JobResult::Failed { id, stage: Stage::Install, reason: CANCELLED.into() });
        }
        let mut waiting: Vec<usize> = std::mem::take(&mut self.awaiting).into_values().flatten().collect();
        waiting.sort_unstable();
        for idx in waiting {
            let id = self.jobs[idx].package_id.clone();
            self.finish(idx, JobResult::Failed { id, stage: Stage::Download, reason: CANCELLED.into() });
        }
    }

    /// Sem elevação, falha já os jobs que dependem dela, sem esperar o download.
    fn fail_blocked(&mut self) {
        let Err(err) = &self.elevated else { return };
        let reason = err.to_string();
        let blocked = blocked_by_elevation(&self.jobs);
        for idx in (0..self.jobs.len()).filter(|&i| blocked[i]) {
            let id = self.jobs[idx].package_id.clone();
            if let Some(q) = self.awaiting.get_mut(&id) {
                q.retain(|&i| i != idx);
            }
            let r = if self.jobs[idx].elevated {
                JobResult::Failed { id, stage: Stage::Elevation, reason: reason.clone() }
            } else {
                let dep = blocked_dep(&self.jobs, &blocked, idx).cloned().unwrap_or_default();
                JobResult::Failed { id, stage: Stage::Install, reason: tr!("dependência {dep} falhou", "dependency {dep} failed") }
            };
            self.finish(idx, r);
        }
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
                    self.ready(idx, path, hash_ignored);
                }
            }
        }
    }

    fn start_install(&mut self, idx: usize, path: PathBuf, hash_ignored: bool) {
        let job = self.jobs[idx].clone();
        if self.cancelled.load(Ordering::SeqCst) {
            self.finish(idx, JobResult::Failed { id: job.package_id, stage: Stage::Install, reason: CANCELLED.into() });
            return;
        }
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
        // Fila Exe: primeiro a vaga exclusiva, depois a geral (não segura vaga geral parado).
        let (exclusive, lane) = match job.lane {
            Lane::Msi => (None, self.msi.clone()),
            Lane::Exe => (Some(self.exe.clone()), self.general.clone()),
            Lane::General => (None, self.general.clone()),
        };
        let tx = self.tx.clone();
        let cancelled = self.cancelled.clone();
        self.in_flight += 1;
        tokio::spawn(async move {
            let exclusive_permit = match exclusive {
                Some(s) => s.acquire_owned().await.ok(),
                None => None,
            };
            let permit = lane.acquire_owned().await.ok();
            let id = job.package_id.clone();
            if cancelled.load(Ordering::SeqCst) {
                let r = JobResult::Failed { id, stage: Stage::Install, reason: CANCELLED.into() };
                let _ = tx.send(Msg::Finished(idx, r));
                return;
            }
            let _ = tx.send(Msg::Started(idx));
            // Supervisão: um pânico no executor ainda gera o resultado do job.
            let inner = tokio::spawn(async move { exec.execute(job, path, !hash_ignored).await });
            let outcome = inner.await.unwrap_or_else(|e| InstallOutcome::Failed {
                code: None,
                reason: tr!("falha interna na instalação: {e}", "internal failure during the installation: {e}"),
            });
            drop(permit);
            drop(exclusive_permit);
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
/// original. O canal de downloads é drenado continuamente (nunca espera instalações). Com
/// `elevated` em erro, os jobs de [`blocked_by_elevation`] falham sem precisar de download.
pub async fn run(
    jobs: Vec<InstallJob>,
    downloads: mpsc::Receiver<DownloadEvent>,
    local: Arc<dyn Executor>,
    elevated: Result<Arc<dyn Executor>, ElevationError>,
    cfg: SchedulerConfig,
    ui: &dyn ProgressSink,
) -> Vec<JobResult> {
    let (_keep, cancel) = watch::channel(false);
    run_cancellable(jobs, downloads, local, elevated, cfg, ui, cancel).await
}

/// [`run`] que para de iniciar instalações quando `cancel` vira `true` (Ctrl-C). O canal de
/// downloads é fechado nesse momento, para os downloads em andamento pararem.
pub async fn run_cancellable(
    jobs: Vec<InstallJob>,
    mut downloads: mpsc::Receiver<DownloadEvent>,
    local: Arc<dyn Executor>,
    elevated: Result<Arc<dyn Executor>, ElevationError>,
    cfg: SchedulerConfig,
    ui: &dyn ProgressSink,
    mut cancel: watch::Receiver<bool>,
) -> Vec<JobResult> {
    let mut awaiting: HashMap<String, VecDeque<usize>> = HashMap::new();
    let mut by_id: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, j) in jobs.iter().enumerate() {
        awaiting.entry(j.package_id.clone()).or_default().push_back(i);
        by_id.entry(j.package_id.to_lowercase()).or_default().push(i);
    }
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut st = State {
        results: vec![None; jobs.len()],
        jobs,
        awaiting,
        by_id,
        parked: Vec::new(),
        local,
        elevated,
        msi: Arc::new(Semaphore::new(cfg.msi_slots.max(1))),
        general: Arc::new(Semaphore::new(cfg.general_slots.max(1))),
        exe: Arc::new(Semaphore::new(cfg.exe_slots.max(1))),
        tx,
        in_flight: 0,
        ui,
        cancelled: Arc::new(AtomicBool::new(false)),
    };

    st.fail_blocked();
    let mut downloads_open = true;
    // Sem remetente (ou já cancelado) o ramo do cancelamento sai do select.
    let mut cancel_open = true;
    while downloads_open || st.in_flight > 0 {
        tokio::select! {
            ev = downloads.recv(), if downloads_open => match ev {
                Some(ev) => st.on_download(ev),
                None => downloads_open = false,
            },
            Some(msg) = rx.recv() => st.on_msg(msg),
            changed = cancel.changed(), if cancel_open => {
                if changed.is_err() {
                    cancel_open = false;
                } else if *cancel.borrow_and_update() {
                    cancel_open = false;
                    downloads.close();
                    downloads_open = false;
                    st.cancel();
                }
            }
        }
    }

    // Jobs sem evento terminal (não deveria acontecer) falham em vez de sumir. Um job ainda
    // estacionado espera uma dependência que nunca termina (ciclo ou download perdido).
    let stuck: HashMap<usize, String> = st.parked.iter().map(|(idx, ..)| (*idx, st.unfinished_dep(*idx))).collect();
    let State { jobs, results, .. } = st;
    results
        .into_iter()
        .zip(jobs)
        .enumerate()
        .map(|(i, (r, j))| {
            r.unwrap_or_else(|| {
                if let Some(dep) = stuck.get(&i) {
                    JobResult::Failed {
                        id: j.package_id,
                        stage: Stage::Install,
                        reason: tr!("dependência {dep} não foi concluída", "dependency {dep} was not completed"),
                    }
                } else {
                    JobResult::Failed {
                        id: j.package_id,
                        stage: Stage::Download,
                        reason: ts!("o download não foi concluído", "the download was not completed").into(),
                    }
                }
            })
        })
        .collect()
}
