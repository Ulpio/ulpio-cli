//! Pipeline comum a `install` e `update`: mostra o plano, confirma, baixa, instala e resume.

use crate::{tr, ts};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::catalog::index::Catalog;
use crate::commands::install::SystemOps;
use crate::detect::{detect_ids, left_no_trace};
use crate::download::{DownloadEvent, DownloadFailure, DownloadOptions, spawn_downloads};
use crate::elevate::{ELEVATION_HINT, ElevationError, Executor, WAITING_UAC};
use crate::exec::arp::PortableArp;
use crate::history::Action;
use crate::paths::{Paths, safe_segment};
use crate::installed::ArpEntry;
use crate::scheduler::{self, JobResult, ProgressSink, SchedulerConfig, Stage};
use crate::select::{InstallJob, JobAction};
use crate::ui::{Ui, count, plan_total};

/// Um pacote do plano. `line` é a linha do plano, já formatada pelo comando.
pub struct Planned {
    /// `winget` ou a tap de onde veio.
    pub source: String,
    pub input: String,
    /// `CatalogPackage::name`.
    pub name: String,
    pub job: InstallJob,
    pub line: String,
    /// Entrou no plano como dependência de outro pacote (não foi citado no comando).
    pub is_dep: bool,
}

/// Resultado de [`execute`]: código de saída e se o usuário recusou o "Continuar?".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOutcome {
    pub code: i32,
    pub cancelled: bool,
}

/// Problemas anteriores à instalação: `(nome, motivo, dica)` e `"<id>: <motivo>"`.
#[derive(Default)]
pub struct Problems {
    pub failures: Vec<(String, String, Option<String>)>,
    pub skipped: Vec<String>,
}

pub struct RunOptions {
    /// Versão instalada de cada pacote (ID em minúsculas) que está sendo atualizado.
    pub previous: HashMap<String, String>,
    pub yes: bool,
    pub dry_run: bool,
    /// Downloads simultâneos (`downloads` da configuração).
    pub concurrency: usize,
    /// IDs (minúsculos) cujo hash divergente é tolerado; nunca é persistido.
    pub ignore_hash: HashSet<String>,
    /// `"instalados"` ou `"atualizados"`.
    pub done_verb: &'static str,
    /// Comando sugerido na dica de hash divergente (`"install"`, `"restore"` ou `"update"`);
    /// `None` não mostra a dica.
    pub hint_command: Option<&'static str>,
}

/// Chamado assim que cada job termina com sucesso (não no fim da execução).
pub trait OnInstalled: Send + Sync {
    fn installed(&self, p: &Planned, reboot: bool) -> Result<()>;
}

/// Repassa os eventos à `Ui`, lembra quais downloads falharam por hash divergente e avisa
/// o `OnInstalled` a cada job instalado.
struct Tee<'a> {
    ui: &'a dyn Ui,
    paths: &'a Paths,
    sys: &'a dyn SystemOps,
    planned: &'a [Planned],
    hook: &'a dyn OnInstalled,
    /// package_id → índices do plano ainda sem resultado.
    pending: Mutex<HashMap<String, VecDeque<usize>>>,
    mismatches: Mutex<HashSet<String>>,
    hook_errors: Mutex<Vec<String>>,
    arp_warnings: Mutex<Vec<String>>,
}

impl Tee<'_> {
    fn register(&self, p: &Planned) -> Result<()> {
        let id = safe_segment(&p.job.package_id)?;
        self.sys.register_portable(&PortableArp {
            id: p.job.package_id.clone(),
            name: p.name.clone(),
            version: p.job.version.clone(),
            install_dir: self.paths.apps_dir().join(id),
            ulpio_exe: std::env::current_exe().unwrap_or_else(|_| "ulpio.exe".into()),
        })
    }
}

impl ProgressSink for Tee<'_> {
    fn download(&self, ev: &DownloadEvent) {
        if let DownloadEvent::Failed { package_id, reason: DownloadFailure::HashMismatch { .. } } = ev {
            self.mismatches.lock().unwrap().insert(package_id.clone());
        }
        self.ui.download(ev);
    }
    fn install_started(&self, id: &str) {
        self.ui.install_started(id);
    }
    fn install_finished(&self, r: &JobResult) {
        let (JobResult::Installed { id, .. } | JobResult::Failed { id, .. }) = r;
        let idx = self.pending.lock().unwrap().get_mut(id).and_then(|q| q.pop_front());
        if let (JobResult::Installed { .. }, Some(idx)) = (r, idx)
            && matches!(self.planned[idx].job.action, JobAction::Portable { .. })
            && let Err(e) = self.register(&self.planned[idx])
        {
            self.arp_warnings.lock().unwrap().push(tr!("aviso: não foi possível registrar {id} no Windows: {e:#}", "warning: could not register {id} in Windows: {e:#}"));
        }
        if let (JobResult::Installed { reboot, .. }, Some(idx)) = (r, idx)
            && let Err(e) = self.hook.installed(&self.planned[idx], *reboot)
        {
            let msg = format!("{e:#}");
            let mut errs = self.hook_errors.lock().unwrap();
            if !errs.contains(&msg) {
                errs.push(msg);
            }
        }
        self.ui.install_finished(r);
    }
}

/// Marca dos jobs do fallback, depois da versão no plano e no resultado.
pub fn via_winget(job: &InstallJob) -> &'static str {
    if matches!(job.action, JobAction::Winget { .. }) { " (via winget)" } else { "" }
}

fn stage_name(s: Stage) -> &'static str {
    match s {
        Stage::Download => "download",
        Stage::Elevation => ts!("elevação", "elevation"),
        Stage::Install => ts!("instalação", "install"),
    }
}

/// Dos `ids` instalados por instaladores comuns, os que não registraram nada no Windows (ver
/// [`left_no_trace`]), dando um tempo aos que registram depois de sair. Sem catálogo, nenhum.
async fn unregistered(paths: &Paths, sys: &dyn SystemOps, before: &[ArpEntry], ids: &[String]) -> Vec<String> {
    if ids.is_empty() {
        return Vec::new();
    }
    let deadline = Instant::now() + sys.registration_wait();
    loop {
        // O catálogo é reaberto a cada volta: a conexão SQLite não pode atravessar o `await`.
        let missing = Catalog::open(&paths.index_db())
            .and_then(|cat| left_no_trace(&cat, before, &sys.installed_apps(), ids))
            .unwrap_or_default();
        if missing.is_empty() || Instant::now() >= deadline {
            return missing;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Dos `ids` (atualizados por instaladores comuns), os que continuam na versão de antes, dando um
/// tempo aos que registram a nova depois de sair.
async fn unchanged(paths: &Paths, sys: &dyn SystemOps, previous: &HashMap<String, String>, ids: &[String]) -> Vec<String> {
    let ids: Vec<String> = ids.iter().filter(|id| previous.contains_key(&id.to_lowercase())).cloned().collect();
    if ids.is_empty() {
        return Vec::new();
    }
    let deadline = Instant::now() + sys.registration_wait();
    loop {
        let same: Vec<String> = Catalog::open(&paths.index_db())
            .and_then(|cat| detect_ids(&cat, &sys.installed_apps(), &ids))
            .map(|now| {
                ids.iter()
                    .filter(|id| {
                        let k = id.to_lowercase();
                        now.get(&k).is_some_and(|d| d.version.as_ref() == previous.get(&k))
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if same.is_empty() || Instant::now() >= deadline {
            return same;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    paths: &Paths,
    client: &reqwest::Client,
    planned: Vec<Planned>,
    problems: Problems,
    mut opts: RunOptions,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
    hook: &dyn OnInstalled,
    started: Instant,
) -> Result<RunOutcome> {
    let Problems { mut failures, skipped } = problems;
    let already_elevated = sys.is_elevated();
    // O winget confere o hash por conta própria: `--ignore-hash` citando o pacote não vale.
    for p in &planned {
        if matches!(p.job.action, JobAction::Winget { .. }) && opts.ignore_hash.remove(&p.job.package_id.to_lowercase()) {
            ui.line(&tr!("aviso: --ignore-hash não vale para {} (instalado pelo winget)", "warning: --ignore-hash does not apply to {} (installed by winget)", p.job.package_id));
        }
    }

    // Problemas anteriores à instalação (nome ambíguo/não encontrado, já gerenciado, manifest)
    // saem junto do plano, antes da confirmação; o resumo final mostra só os posteriores.
    let mut shown_failures = 0usize;
    let mut skipped_shown = false;
    if !planned.is_empty() {
        let admin = planned.iter().filter(|p| p.job.elevated).count();
        for p in &planned {
            ui.line(&p.line);
        }
        report_problems(ui, &failures, &skipped);
        (shown_failures, skipped_shown) = (failures.len(), true);
        ui.line(&plan_total(planned.len(), admin, already_elevated));
        if opts.dry_run {
            return Ok(RunOutcome { code: i32::from(!failures.is_empty()), cancelled: false });
        }
        if !opts.yes && !ui.confirm(ts!("Continuar? [S/n]", "Continue? [Y/n]")) {
            ui.line(ts!("Cancelado.", "Cancelled."));
            return Ok(RunOutcome { code: 1, cancelled: true });
        }
    }

    let mut installed_lines: Vec<String> = Vec::new();
    let mut installed_count = 0usize;
    let mut denied = false;
    let mut no_trace: Vec<String> = Vec::new();
    let mut not_updated: Vec<String> = Vec::new();
    let mut rebooting: Vec<String> = Vec::new();
    if !planned.is_empty() {
        let runs_installer = |p: &Planned| matches!(p.job.action, JobAction::Run { .. });
        let before = if planned.iter().any(runs_installer) { sys.installed_apps() } else { Vec::new() };
        let mut ran: Vec<String> = Vec::new();
        let jobs: Vec<InstallJob> = planned.iter().map(|p| p.job.clone()).collect();
        let local: Arc<dyn Executor> = sys.local_executor(paths);
        let elevated: Result<Arc<dyn Executor>, ElevationError> = if !jobs.iter().any(|j| j.elevated) {
            Err(ElevationError::Failed(ts!("nenhum job exige elevação", "no job needs elevation").into()))
        } else if already_elevated {
            Ok(local.clone())
        } else {
            ui.line(&WAITING_UAC);
            sys.start_elevated(&paths.root).await
        };
        // Sem a permissão, o que precisa dela nem é baixado.
        let to_download: Vec<InstallJob> = match &elevated {
            Ok(_) => jobs.clone(),
            Err(e) => {
                denied = *e == ElevationError::Denied;
                let blocked = scheduler::blocked_by_elevation(&jobs);
                jobs.iter().zip(blocked).filter(|(_, b)| !b).map(|(j, _)| j.clone()).collect()
            }
        };
        let installs = to_download.len();
        let (rx, mut downloads_finished) = spawn_downloads(
            client.clone(),
            paths,
            to_download,
            DownloadOptions { concurrency: opts.concurrency, ignore_hash: opts.ignore_hash },
        )
        .split();
        let mut pending: HashMap<String, VecDeque<usize>> = HashMap::new();
        for (i, j) in jobs.iter().enumerate() {
            pending.entry(j.package_id.clone()).or_default().push_back(i);
        }
        ui.begin_installs(installs);
        let tee = Tee {
            ui,
            paths,
            sys,
            planned: &planned,
            hook,
            pending: Mutex::new(pending),
            mismatches: Mutex::new(HashSet::new()),
            hook_errors: Mutex::new(Vec::new()),
            arp_warnings: Mutex::new(Vec::new()),
        };
        let results = {
            let _armed = crate::cancel::arm();
            let cancel = crate::cancel::subscribe();
            scheduler::run_cancellable(jobs, rx, local, elevated, SchedulerConfig::default(), &tee, cancel).await
        };
        // Depois de um Ctrl-C, os downloads ainda estão apagando o `.part`: sair já o deixaria no cache.
        let _ = tokio::time::timeout(Duration::from_secs(5), downloads_finished.recv()).await;
        ui.finish();
        for w in tee.arp_warnings.lock().unwrap().iter() {
            ui.line(w);
        }

        let mut portable_installed = false;
        let mut done: HashSet<String> = HashSet::new();
        for (p, r) in planned.iter().zip(results) {
            match r {
                JobResult::Installed { id, reboot, hash_ignored } => {
                    installed_count += 1;
                    done.insert(id.clone());
                    if runs_installer(p) {
                        ran.push(id.clone());
                    }
                    portable_installed |= matches!(p.job.action, JobAction::Portable { .. });
                    let mut line = format!("  + {id} {}{}", p.job.version, via_winget(&p.job));
                    if p.job.auto_pin {
                        line.push_str(" (auto-pin)");
                    }
                    if reboot {
                        rebooting.push(id.clone());
                        line.push_str(ts!(" (reinicialização necessária)", " (restart required)"));
                    }
                    if hash_ignored {
                        line.push_str(ts!(" (hash ignorado)", " (hash ignored)"));
                    }
                    installed_lines.push(line);
                }
                JobResult::Failed { id, stage, reason } => {
                    let hint = opts.hint_command.filter(|_| tee.mismatches.lock().unwrap().contains(&id)).map(|c| format!("ulpio {c} {id} --ignore-hash"));
                    failures.push((id, format!("[{}] {reason}", stage_name(stage)), hint));
                }
            }
        }
        no_trace = unregistered(paths, sys, &before, &ran).await;
        ran.retain(|id| !rebooting.contains(id));
        not_updated = unchanged(paths, sys, &opts.previous, &ran).await;
        for (p, id) in planned.iter().filter_map(|p| Some((p, done.get(&p.job.package_id)?))) {
            // Não mudou de versão: o aviso do resumo conta o que houve.
            if not_updated.contains(id) {
                continue;
            }
            let from = opts.previous.get(&id.to_lowercase()).map(String::as_str);
            let action = if from.is_some() { Action::Update } else { Action::Install };
            crate::history::record(paths, ui, action, id, from, Some(&p.job.version));
        }
        // Falha ao gravar o estado não impede o resumo: vira uma linha de falha (exit 1).
        for e in tee.hook_errors.into_inner().unwrap() {
            failures.push(("packages.toml".into(), e, None));
        }
        if portable_installed {
            match sys.ensure_on_path(&paths.bin_dir()) {
                Ok(true) => ui.line(ts!("PATH atualizado: abra um novo terminal para usar os comandos instalados.", "PATH updated: open a new terminal to use the installed commands.")),
                Ok(false) => {}
                Err(e) => ui.line(&tr!("aviso: não foi possível adicionar {} ao PATH: {e:#}", "warning: could not add {} to the PATH: {e:#}",
                    paths.bin_dir().display()
                )),
            }
        }
    }

    for l in &installed_lines {
        ui.line(l);
    }
    for id in &no_trace {
        ui.line(&tr!("aviso: o instalador de {id} terminou sem erro, mas o app não apareceu em Apps & Features; confira se ele foi instalado", "warning: the installer of {id} finished without errors, but the app did not show up in Apps & Features; check whether it was installed"
        ));
    }
    for id in &not_updated {
        ui.line(&tr!("aviso: o instalador de {id} terminou sem erro, mas o Windows ainda mostra a versão {}; feche o app e tente de novo, ou use ulpio pin {id}", "warning: the installer of {id} finished without errors, but Windows still shows version {}; close the app and try again, or use ulpio pin {id}",
            opts.previous[&id.to_lowercase()]
        ));
    }
    report_problems(ui, &failures[shown_failures..], if skipped_shown { &[] } else { &skipped });
    if denied {
        ui.line(&ELEVATION_HINT);
    }
    ui.line(&tr!(":: Pronto: {}, {}, {} ({:.1}s)", ":: Done: {}, {}, {} ({:.1}s)",
        count(installed_count, opts.done_verb),
        count(failures.len(), ts!("falhas", "failures")),
        count(skipped.len(), ts!("pulados", "skipped")),
        started.elapsed().as_secs_f32()
    ));
    Ok(RunOutcome { code: i32::from(!failures.is_empty()), cancelled: false })
}

fn report_problems(ui: &dyn Ui, failures: &[(String, String, Option<String>)], skipped: &[String]) {
    for s in skipped {
        ui.line(&format!("  = {s}"));
    }
    for (name, reason, hint) in failures {
        ui.line(&format!("  ! {name}: {reason}"));
        if let Some(h) = hint {
            ui.line(&tr!("      dica: {h}", "      tip: {h}"));
        }
    }
}
