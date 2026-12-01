//! `ulpio install`: resolve nomes, busca manifests, mostra o plano, baixa e instala.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use async_trait::async_trait;
use futures_util::StreamExt;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::catalog::manifest::{fetch_manifest, fetch_version_entry};
use crate::download::{DownloadEvent, DownloadFailure, DownloadOptions, spawn_downloads};
use crate::elevate::{ElevationError, Executor, LocalExecutor};
use crate::paths::Paths;
use crate::resolve::{Chooser, resolve_all, settle};
use crate::scheduler::{self, JobResult, ProgressSink, SchedulerConfig, Stage};
use crate::select::{InstallJob, JobAction, build_job, host_arch, select_installer};
use crate::state::{AliasDb, ManagedPackage, PackageDb};
use crate::ui::Ui;

const MANIFEST_FETCH_LIMIT: usize = 8;

#[derive(Debug, Clone, clap::Args)]
pub struct InstallArgs {
    /// Pacotes (ID, moniker, nome ou alias)
    #[arg(required = true, value_name = "PKGS")]
    pub pkgs: Vec<String>,
    /// Não pede confirmação nem escolha entre candidatos
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Tolera hash divergente: sem valores, vale para todos os pacotes do comando
    #[arg(long, num_args = 0.., value_name = "IDS")]
    pub ignore_hash: Option<Vec<String>>,
    /// Mostra o plano e sai sem baixar nada
    #[arg(long)]
    pub dry_run: bool,
}

/// Operações com efeito no sistema, abstraídas para os testes não tocarem no registro nem no UAC.
#[async_trait]
pub trait SystemOps: Send + Sync {
    fn ensure_on_path(&self, dir: &Path) -> Result<bool>;
    async fn start_elevated(&self, root: &Path) -> Result<Arc<dyn Executor>, ElevationError>;
}

pub struct RealSystem;

#[async_trait]
impl SystemOps for RealSystem {
    fn ensure_on_path(&self, dir: &Path) -> Result<bool> {
        crate::exec::env_path::ensure_user_path_contains(dir)
    }

    async fn start_elevated(&self, root: &Path) -> Result<Arc<dyn Executor>, ElevationError> {
        Ok(Arc::new(crate::elevate::start_elevated(root).await?))
    }
}

pub fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("ulpio/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()?)
}

/// Repassa os eventos à `Ui` e lembra quais downloads falharam por hash divergente.
struct Tee<'a> {
    ui: &'a dyn Ui,
    mismatches: Mutex<HashSet<String>>,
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
        self.ui.install_finished(r);
    }
}

struct Planned {
    input: String,
    job: InstallJob,
}

async fn plan_one(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    pkg: &CatalogPackage,
) -> Result<(InstallJob, bool)> {
    let entry = fetch_version_entry(client, paths, src, pkg).await?;
    let manifest = fetch_manifest(client, paths, src, &entry).await?;
    let inst = select_installer(&manifest, host_arch())?;
    Ok((build_job(&manifest, &inst)?, manifest.declares_package_dependencies()))
}

fn stage_name(s: Stage) -> &'static str {
    match s {
        Stage::Download => "download",
        Stage::Elevation => "elevação",
        Stage::Install => "instalação",
    }
}

pub async fn install(
    paths: &Paths,
    src: &CatalogSource,
    args: InstallArgs,
    chooser: &dyn Chooser,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
) -> Result<i32> {
    let started = Instant::now();
    paths.ensure_dirs()?;
    let client = http_client()?;

    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let mut aliases = AliasDb::load(&paths.aliases_file())?;
    let aliases_before = aliases.clone();
    let (resolved, unresolved) = {
        let cat = Catalog::open(&index)?;
        let res = resolve_all(&cat, &aliases, &args.pkgs)?;
        settle(res, chooser, &mut aliases)
    };
    if aliases != aliases_before {
        aliases.save(&paths.aliases_file())?;
    }

    // (nome digitado ou ID, motivo)
    let mut failures: Vec<(String, String, Option<String>)> = Vec::new(); // (nome, motivo, dica)
    for (input, reason) in unresolved {
        failures.push((input, reason, None));
    }
    let mut db = PackageDb::load(&paths.packages_file())?;
    let mut skipped: Vec<String> = Vec::new();
    let mut to_plan = Vec::new();
    for (input, pkg) in resolved {
        if db.get(&pkg.id).is_some() {
            skipped.push(format!("{}: já gerenciado pelo Ulpio", pkg.id));
        } else {
            to_plan.push((input, pkg));
        }
    }

    let results = futures_util::stream::iter(to_plan.iter())
        .map(|(_, pkg)| plan_one(&client, paths, src, pkg))
        .buffered(MANIFEST_FETCH_LIMIT)
        .collect::<Vec<_>>()
        .await;
    let mut planned: Vec<Planned> = Vec::new();
    for ((input, pkg), r) in to_plan.into_iter().zip(results) {
        match r {
            Ok((job, has_deps)) => {
                if has_deps {
                    ui.line(&format!(
                        "aviso: {} declara dependências que o Ulpio ainda não instala automaticamente",
                        job.package_id
                    ));
                }
                planned.push(Planned { input, job })
            }
            Err(e) => failures.push((pkg.id, format!("{e:#}"), None)),
        }
    }

    // Problemas anteriores à instalação (nome ambíguo/não encontrado, já gerenciado, manifest)
    // saem junto do plano, antes da confirmação; o resumo final mostra só os posteriores.
    let mut shown_failures = 0usize;
    let mut skipped_shown = false;
    if !planned.is_empty() {
        let admin = planned.iter().filter(|p| p.job.elevated).count();
        for p in &planned {
            ui.line(&format!(
                "  {} → {} ({}) [{}]",
                p.input,
                p.job.package_id,
                p.job.version,
                if p.job.elevated { "admin" } else { "user" }
            ));
        }
        let uac = if admin > 0 { " (1 UAC)" } else { "" };
        report_problems(ui, &failures, &skipped);
        (shown_failures, skipped_shown) = (failures.len(), true);
        ui.line(&format!(":: {} pacotes, {admin} exigem admin{uac}", planned.len()));
        if args.dry_run {
            return Ok(i32::from(!failures.is_empty()));
        }
        if !args.yes && !ui.confirm("Continuar? [S/n]") {
            ui.line("Cancelado.");
            return Ok(1);
        }
    }

    let mut installed_lines: Vec<String> = Vec::new();
    let mut installed_count = 0usize;
    if !planned.is_empty() {
        let jobs: Vec<InstallJob> = planned.iter().map(|p| p.job.clone()).collect();
        let elevated: Result<Arc<dyn Executor>, ElevationError> = if jobs.iter().any(|j| j.elevated) {
            sys.start_elevated(&paths.root).await
        } else {
            Err(ElevationError::Failed("nenhum job exige elevação".into()))
        };
        let local: Arc<dyn Executor> = Arc::new(LocalExecutor::new(paths.clone()));
        let ignore = ignore_set(&args, &planned);
        let rx = spawn_downloads(
            client.clone(),
            paths,
            jobs.clone(),
            DownloadOptions { ignore_hash: ignore, ..DownloadOptions::default() },
        );
        ui.begin_installs(jobs.len());
        let tee = Tee { ui, mismatches: Mutex::new(HashSet::new()) };
        let results = scheduler::run(jobs, rx, local, elevated, SchedulerConfig::default(), &tee).await;
        ui.finish();

        let mut portable_installed = false;
        for (p, r) in planned.iter().zip(results) {
            match r {
                JobResult::Installed { id, reboot, hash_ignored } => {
                    installed_count += 1;
                    portable_installed |= matches!(p.job.action, JobAction::Portable { .. });
                    db.upsert(ManagedPackage {
                        id: id.clone(),
                        source: "winget".into(),
                        alias: (!p.input.eq_ignore_ascii_case(&id)).then(|| p.input.clone()),
                        pinned: p.job.auto_pin,
                        auto_pinned: p.job.auto_pin,
                    });
                    let mut line = format!("  + {id} {}", p.job.version);
                    if p.job.auto_pin {
                        line.push_str(" (auto-pin)");
                    }
                    if reboot {
                        line.push_str(" (reinicialização necessária)");
                    }
                    if hash_ignored {
                        line.push_str(" (hash ignorado)");
                    }
                    installed_lines.push(line);
                }
                JobResult::Failed { id, stage, reason } => {
                    let hint = tee
                        .mismatches
                        .lock()
                        .unwrap()
                        .contains(&id)
                        .then(|| format!("ulpio install {id} --ignore-hash"));
                    failures.push((id, format!("[{}] {reason}", stage_name(stage)), hint));
                }
            }
        }
        // Falha ao gravar o estado não impede o resumo: vira uma linha de falha (exit 1).
        if installed_count > 0 {
            if let Err(e) = db.save(&paths.packages_file()) {
                failures.push((
                    "packages.toml".into(),
                    format!("não foi possível gravar {}: {e:#}", paths.packages_file().display()),
                    None,
                ));
            }
        }
        if portable_installed {
            match sys.ensure_on_path(&paths.bin_dir()) {
                Ok(true) => ui.line("PATH atualizado: abra um novo terminal para usar os comandos instalados."),
                Ok(false) => {}
                Err(e) => ui.line(&format!(
                    "aviso: não foi possível adicionar {} ao PATH: {e:#}",
                    paths.bin_dir().display()
                )),
            }
        }
    }

    for l in &installed_lines {
        ui.line(l);
    }
    report_problems(ui, &failures[shown_failures..], if skipped_shown { &[] } else { &skipped });
    ui.line(&format!(
        ":: Pronto: {installed_count} instalados, {} falhas, {} pulados ({:.1}s)",
        failures.len(),
        skipped.len(),
        started.elapsed().as_secs_f32()
    ));
    Ok(i32::from(!failures.is_empty()))
}

fn report_problems(ui: &dyn Ui, failures: &[(String, String, Option<String>)], skipped: &[String]) {
    for s in skipped {
        ui.line(&format!("  = {s}"));
    }
    for (name, reason, hint) in failures {
        ui.line(&format!("  ! {name}: {reason}"));
        if let Some(h) = hint {
            ui.line(&format!("      dica: {h}"));
        }
    }
}

/// IDs (minúsculos) cujo hash divergente é tolerado neste comando; nunca é persistido.
fn ignore_set(args: &InstallArgs, planned: &[Planned]) -> HashSet<String> {
    match &args.ignore_hash {
        None => HashSet::new(),
        Some(v) if v.is_empty() => planned.iter().map(|p| p.job.package_id.to_lowercase()).collect(),
        Some(v) => {
            let wanted: HashSet<String> = v.iter().map(|s| s.to_lowercase()).collect();
            planned
                .iter()
                .filter(|p| {
                    wanted.contains(&p.job.package_id.to_lowercase()) || wanted.contains(&p.input.to_lowercase())
                })
                .map(|p| p.job.package_id.to_lowercase())
                .collect()
        }
    }
}
