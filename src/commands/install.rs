//! `ulpio install`: resolve nomes, busca manifests, mostra o plano, baixa e instala.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use futures_util::StreamExt;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::catalog::manifest::{fetch_manifest, fetch_version_entry};
use crate::commands::pipeline::{self, OnInstalled, Planned, Problems, RunOptions, via_winget};
use crate::elevate::{ElevationError, Executor, LocalExecutor};
use crate::exec::arp::{PortableArp, UNINSTALL_KEY, delete_portable_entry, write_portable_entry};
use crate::installed::ArpEntry;
use crate::paths::Paths;
use crate::resolve::{Chooser, resolve_all, settle};
use crate::select::{InstallJob, JobAction, WingetMode, build_job, fallback_job, host_arch, select_installer};
use crate::state::{AliasDb, ManagedPackage, PackageDb};
use crate::ui::Ui;

pub(crate) const MANIFEST_FETCH_LIMIT: usize = 8;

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
    /// Grava a entrada de um app portátil em Apps & Features (HKCU).
    fn register_portable(&self, rec: &PortableArp) -> Result<()>;
    /// Apaga a entrada `Ulpio_<id>` de Apps & Features (HKCU); ausente não é erro.
    fn unregister_portable(&self, id: &str) -> Result<()>;
    /// `true` se o processo já roda elevado (aí nenhum helper/UAC é necessário).
    fn is_elevated(&self) -> bool;
    /// `true` se o `winget.exe` existe para o fallback de instaladores não suportados.
    fn winget_available(&self) -> bool;
    /// Caminhos dos executáveis dos processos em execução (os que não puderem ser abertos ficam de fora).
    fn running_executables(&self) -> Vec<PathBuf>;
    /// Entradas de Apps & Features (chaves Uninstall de HKLM e HKCU).
    fn installed_apps(&self) -> Vec<ArpEntry>;
    /// Executor que instala no próprio processo.
    fn local_executor(&self, paths: &Paths) -> Arc<dyn Executor>;
    async fn start_elevated(&self, root: &Path) -> Result<Arc<dyn Executor>, ElevationError>;
}

pub struct RealSystem;

#[async_trait]
impl SystemOps for RealSystem {
    fn ensure_on_path(&self, dir: &Path) -> Result<bool> {
        crate::exec::env_path::ensure_user_path_contains(dir)
    }

    fn register_portable(&self, rec: &PortableArp) -> Result<()> {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let (base, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(UNINSTALL_KEY)?;
        write_portable_entry(&base, rec)
    }

    fn unregister_portable(&self, id: &str) -> Result<()> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};
        let base = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(UNINSTALL_KEY, KEY_ALL_ACCESS) {
            Ok(k) => k,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.into()),
        };
        delete_portable_entry(&base, id)
    }

    fn is_elevated(&self) -> bool {
        crate::elevate::process_is_elevated()
    }

    fn winget_available(&self) -> bool {
        crate::exec::winget::winget_path().is_some()
    }

    fn running_executables(&self) -> Vec<PathBuf> {
        crate::inuse::running_executables()
    }

    fn installed_apps(&self) -> Vec<ArpEntry> {
        let mut apps = crate::installed::read_all();
        apps.extend(crate::msix::to_entries(crate::msix::read_packages()));
        apps
    }

    fn local_executor(&self, paths: &Paths) -> Arc<dyn Executor> {
        Arc::new(LocalExecutor::new(paths.clone()))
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

/// Job de instalação do pacote e se o manifest declara dependências. Instalador que o Ulpio
/// não sabe rodar cai no fallback pelo winget (escopo do manifest); sem `winget`, é erro.
pub(crate) async fn plan_one(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    pkg: &CatalogPackage,
    winget: bool,
) -> Result<(InstallJob, bool)> {
    let entry = fetch_version_entry(client, paths, src, pkg).await?;
    let manifest = fetch_manifest(client, paths, src, &entry).await?;
    let job = match select_installer(&manifest, host_arch(), None).and_then(|inst| build_job(&manifest, &inst)) {
        Ok(job) => job,
        Err(e) => match fallback_job(&manifest, &e, WingetMode::Install, manifest.scope) {
            Some(job) if winget => job,
            Some(_) => return Err(anyhow!(crate::exec::winget::not_found_reason(&e.to_string()))),
            None => return Err(e.into()),
        },
    };
    Ok((job, manifest.declares_package_dependencies()))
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
    let db = PackageDb::load(&paths.packages_file())?;
    let mut skipped: Vec<String> = Vec::new();
    let mut to_plan = Vec::new();
    for (input, pkg) in resolved {
        if db.get(&pkg.id).is_some() {
            skipped.push(format!("{}: já gerenciado pelo Ulpio", pkg.id));
        } else {
            to_plan.push((input, pkg));
        }
    }

    let winget = sys.winget_available();
    let results = futures_util::stream::iter(to_plan.iter())
        .map(|(_, pkg)| plan_one(&client, paths, src, pkg, winget))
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
                let line = format!(
                    "  {input} → {} ({}){} [{}]",
                    job.package_id,
                    job.version,
                    via_winget(&job),
                    if job.elevated { "admin" } else { "user" }
                );
                planned.push(Planned { input, name: pkg.name.clone(), job, line })
            }
            Err(e) => failures.push((pkg.id, format!("{e:#}"), None)),
        }
    }

    let opts = RunOptions {
        yes: args.yes,
        dry_run: args.dry_run,
        ignore_hash: ignore_set(args.ignore_hash.as_deref(), &planned),
        done_verb: "instalados",
        hint_command: "install",
    };
    let problems = Problems { failures, skipped };
    let hook = SaveToDb {
        db: Mutex::new(db),
        file: paths.packages_file(),
        changed: AtomicBool::new(false),
        pins: HashMap::new(),
    };
    let result = pipeline::execute(paths, &client, planned, problems, opts, ui, sys, &hook, started).await;
    if hook.changed.load(Ordering::SeqCst) {
        crate::sync::write_sync(paths, ui);
    }
    result
}

/// Registra cada pacote instalado em `packages.toml` assim que ele termina.
pub(crate) struct SaveToDb {
    pub db: Mutex<PackageDb>,
    pub file: PathBuf,
    /// Marcado a cada pacote registrado: o comando reescreve a lista sincronizada no fim.
    pub changed: AtomicBool,
    /// ID minúsculo → `(pinned, auto_pinned)`: valores do arquivo do `restore`, que
    /// substituem os do `job.auto_pin`. Vazio no `install`.
    pub pins: HashMap<String, (bool, bool)>,
}

impl OnInstalled for SaveToDb {
    fn installed(&self, p: &Planned, _reboot: bool) -> Result<()> {
        let id = &p.job.package_id;
        let mut db = self.db.lock().unwrap();
        let (pinned, auto_pinned) = self.pins.get(&id.to_lowercase()).copied().unwrap_or((p.job.auto_pin, p.job.auto_pin));
        db.upsert(ManagedPackage {
            id: id.clone(),
            source: "winget".into(),
            alias: (!p.input.eq_ignore_ascii_case(id)).then(|| p.input.clone()),
            pinned,
            auto_pinned,
        });
        self.changed.store(true, Ordering::SeqCst);
        db.save(&self.file).with_context(|| format!("não foi possível gravar {}", self.file.display()))
    }
}

/// IDs (minúsculos) cujo hash divergente é tolerado neste comando; nunca é persistido.
/// `Some([])` (flag sem valores) vale para todos os pacotes do plano, menos os do winget, que
/// confere o hash por conta própria. Um pacote do winget citado pelo nome fica no conjunto: o
/// pipeline avisa que a flag não vale para ele.
pub(crate) fn ignore_set(ignore_hash: Option<&[String]>, planned: &[Planned]) -> HashSet<String> {
    match ignore_hash {
        None => HashSet::new(),
        Some([]) => planned
            .iter()
            .filter(|p| !matches!(p.job.action, JobAction::Winget { .. }))
            .map(|p| p.job.package_id.to_lowercase())
            .collect(),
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
