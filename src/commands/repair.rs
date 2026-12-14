//! `ulpio repair winget`: instala ou reinstala o winget (o MSIX `Microsoft.AppInstaller`) pelo
//! motor do próprio Ulpio. Não grava no `packages.toml`.
//! `ulpio repair catalog`: baixa o índice do catálogo agora (ignora a idade e a espera depois de
//! uma falha de rede).

use crate::{tr, ts};
use std::cmp::Ordering;
use std::time::Instant;

use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, ensure_index, refresh_index};
use crate::commands::install::{SystemOps, http_client, ignore_set, plan_with_dependencies};
use crate::commands::pipeline::{self, Problems, RunOptions, via_winget};
use crate::commands::update::NoStateChange;
use crate::config::Config;
use crate::exec::winget::WINGET_PACKAGE_ID;
use crate::paths::Paths;
use crate::ui::Ui;
use crate::version;

#[derive(Debug, Clone, Copy)]
pub enum RepairTarget {
    /// O winget (App Installer), usado como fallback
    Winget,
    /// O índice do catálogo: baixa de novo agora
    Catalog,
}

/// À mão, e não com `derive`, para a ajuda dos valores sair no idioma atual.
impl clap::ValueEnum for RepairTarget {
    fn value_variants<'a>() -> &'a [Self] {
        &[RepairTarget::Winget, RepairTarget::Catalog]
    }

    fn to_possible_value(&self) -> Option<clap::builder::PossibleValue> {
        Some(match self {
            RepairTarget::Winget => clap::builder::PossibleValue::new("winget")
                .help(ts!("O winget (App Installer), usado como fallback", "winget (App Installer), used as a fallback")),
            RepairTarget::Catalog => clap::builder::PossibleValue::new("catalog")
                .help(ts!("O índice do catálogo: baixa de novo agora", "The catalog index: download it again now")),
        })
    }
}

#[derive(Debug, Clone, clap::Args)]
pub struct RepairArgs {
    /// O que reparar
    #[arg(value_enum)]
    pub target: RepairTarget,
    /// Reinstala mesmo que o winget já funcione
    #[arg(long)]
    pub force: bool,
    /// Não pede confirmação
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Mostra o plano e sai sem baixar nada
    #[arg(long)]
    pub dry_run: bool,
}

pub async fn repair(
    paths: &Paths,
    src: &CatalogSource,
    args: RepairArgs,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
) -> Result<i32> {
    if let RepairTarget::Catalog = args.target {
        return repair_catalog(paths, src, args.dry_run, ui).await;
    }
    if !args.force
        && let Some(v) = sys.winget_version()
    {
        ui.line(&tr!(":: winget {v} já funciona (use --force para reinstalar)", ":: winget {v} already works (use --force to reinstall it)"));
        return Ok(0);
    }

    let started = Instant::now();
    paths.ensure_dirs()?;
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let pkg = Catalog::open(&index)?.find_winget_by_id(WINGET_PACKAGE_ID)?;
    let Some(pkg) = pkg else {
        ui.line(&tr!("! {WINGET_PACKAGE_ID} não está no catálogo", "! {WINGET_PACKAGE_ID} is not in the catalog"));
        return Ok(1);
    };

    // Sem --force: se o App Installer já está na versão do catálogo, reinstalar não resolve
    // (o problema é o alias de execução), então só orienta.
    if !args.force && app_installer_current(&pkg.latest_version, sys) {
        ui.line(&ALIAS_HINT);
        return Ok(1);
    }

    let mut failures: Vec<(String, String, Option<String>)> = Vec::new();
    let root_line = |_: &str, job: &crate::select::InstallJob| {
        format!(
            "  {} ({}){} [{}]",
            job.package_id,
            job.version,
            via_winget(job),
            if job.elevated { "admin" } else { "user" }
        )
    };
    let roots = vec![(WINGET_PACKAGE_ID.to_string(), pkg)];
    let planned =
        plan_with_dependencies(&client, paths, src, &index, sys, ui, None, roots, root_line, &mut failures).await?;

    let opts = RunOptions {
        yes: args.yes,
        dry_run: args.dry_run,
        concurrency: Config::load(&paths.config_file())?.concurrency(),
        ignore_hash: ignore_set(None, &planned),
        done_verb: ts!("instalados", "installed"),
        hint_command: None,
        previous: Default::default(),
    };
    let run = pipeline::execute(
        paths,
        &client,
        planned,
        Problems { failures, skipped: Vec::new() },
        opts,
        ui,
        sys,
        &NoStateChange,
        started,
    )
    .await?;
    if args.dry_run || run.cancelled {
        return Ok(run.code);
    }
    let version = sys.winget_version();
    if run.code != 0 {
        if version.is_none() {
            ui.line(&ALIAS_HINT);
        }
        return Ok(run.code);
    }
    match version {
        Some(v) => {
            ui.line(&tr!(":: winget {v} pronto", ":: winget {v} ready"));
            Ok(0)
        }
        None => {
            ui.line(&ALIAS_HINT);
            Ok(1)
        }
    }
}

async fn repair_catalog(paths: &Paths, src: &CatalogSource, dry_run: bool, ui: &dyn Ui) -> Result<i32> {
    if dry_run {
        ui.line(&tr!(":: baixaria o índice do catálogo de {}", ":: would download the catalog index from {}", src.base_url));
        return Ok(0);
    }
    let started = Instant::now();
    paths.ensure_dirs()?;
    match refresh_index(&http_client()?, paths, src).await {
        Ok(index) => {
            let n = Catalog::open(&index)?.package_count()?;
            ui.line(&tr!(":: catálogo atualizado: {n} pacotes ({:.1}s)", ":: catalog updated: {n} packages ({:.1}s)", started.elapsed().as_secs_f32()));
            Ok(0)
        }
        Err(e) => {
            ui.line(&tr!("erro: não foi possível baixar o catálogo: {e:#}", "error: could not download the catalog: {e:#}"));
            Ok(1)
        }
    }
}

const ALIAS_HINT: crate::lang::Text = crate::lang::Text::new(
    "! winget.exe ainda não encontrado; ative o alias em Configurações > Aplicativos > Configurações avançadas de aplicativos > Aliases de execução de aplicativo",
    "! winget.exe still not found; turn on its alias in Settings > Apps > Advanced app settings > App execution aliases",
);

/// O App Installer (pelo PFN) já está instalado em versão >= a do catálogo.
fn app_installer_current(latest: &str, sys: &dyn SystemOps) -> bool {
    sys.installed_apps().iter().any(|e| {
        e.msix.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(APP_INSTALLER_PFN))
            && e.display_version.as_deref().is_some_and(|v| version::compare(v, latest) != Ordering::Less)
    })
}

/// Package family name do App Installer (o pacote MSIX que provê o winget).
const APP_INSTALLER_PFN: &str = "Microsoft.DesktopAppInstaller_8wekyb3d8bbwe";
