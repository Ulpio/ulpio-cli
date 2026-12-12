//! `ulpio update`: compara a versão instalada (registro do Windows) com a do catálogo e
//! reinstala por cima os pacotes desatualizados, no mesmo escopo da instalação existente.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Result;
use futures_util::StreamExt;

use crate::autopin::KNOWN_SELF_UPDATING;
use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::catalog::manifest::{Manifest, fetch_manifest, fetch_version_entry};
use crate::commands::install::{MANIFEST_FETCH_LIMIT, SystemOps, WingetAccess, http_client, ignore_set};
use crate::commands::restore::list_client;
use crate::commands::pipeline::{self, OnInstalled, Planned, Problems, RunOptions, via_winget};
use crate::config::{Config, UpdateScope};
use crate::detect::{arp_for, detect_all, detect_ids, legacy_portable};
use crate::exec::winget::{INVALID_ARGS, not_found_reason};
use crate::installed::ArpEntry;
use crate::inuse::app_in_use;
use crate::paths::{Paths, safe_segment};
use crate::resolve::{Chooser, resolve_all, settle};
use crate::selfupdate;
use crate::select::{
    InstallJob, JobAction, SelectError, Tech, WingetMode, build_job_for_scope, fallback_job, host_arch,
    select_installer_for,
};
use crate::state::{AliasDb, PackageDb};
use crate::ui::Ui;
use crate::version::{compare, is_outdated};

/// Texto para versão instalada desconhecida (mesmo em `list` e `info`).
pub const UNKNOWN_VERSION: &str = "versão desconhecida";

const FIRST_RUN_PROMPT: &str = "Incluir todos os programas do PC nas atualizações em massa? [s/N]";

#[derive(Debug, Clone, clap::Args)]
pub struct UpdateArgs {
    /// Pacotes (ID, moniker, nome ou alias); sem nenhum, atualiza todos
    #[arg(value_name = "PKGS")]
    pub pkgs: Vec<String>,
    /// Não pede confirmação nem escolha entre candidatos
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Mostra o plano e sai sem baixar nada
    #[arg(long)]
    pub dry_run: bool,
    /// Tolera hash divergente: sem valores, vale para todos os pacotes do comando
    #[arg(long, num_args = 0.., value_name = "IDS")]
    pub ignore_hash: Option<Vec<String>>,
}

/// Um pacote a examinar: nome digitado (ou o ID), ID do catálogo, se foi citado e se é gerenciado.
struct Target {
    input: String,
    id: String,
    named: bool,
    managed: bool,
    pinned: bool,
}

/// Passou nas checagens baratas e parece desatualizado: falta olhar o manifest do latest.
struct Outdated {
    input: String,
    pkg: CatalogPackage,
    entry: ArpEntry,
    /// `None`: portátil antigo sem entrada no registro (reinstala o latest para se registrar).
    installed: Option<String>,
    managed: bool,
    /// Citado no comando: as checagens "se atualiza sozinho" valem só para a atualização em massa.
    named: bool,
}

/// O update não mexe no `packages.toml`: não adota pacotes nem altera pins.
pub(crate) struct NoStateChange;

impl OnInstalled for NoStateChange {
    fn installed(&self, _: &Planned, _: bool) -> Result<()> {
        Ok(())
    }
}

pub async fn update(
    paths: &Paths,
    src: &CatalogSource,
    args: UpdateArgs,
    chooser: &dyn Chooser,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
) -> Result<i32> {
    let started = Instant::now();
    paths.ensure_dirs()?;
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;

    let cfg_file = paths.config_file();
    let mut cfg = Config::load(&cfg_file)?;
    if !cfg.first_run_asked && !args.yes && args.pkgs.is_empty() && ui.interactive() {
        cfg.update_scope = if ui.confirm_default_no(FIRST_RUN_PROMPT) { UpdateScope::All } else { UpdateScope::Ulpio };
        cfg.first_run_asked = true;
        cfg.save(&cfg_file)?;
    }
    let db = PackageDb::load(&paths.packages_file())?;
    // `--dry-run` não grava nada, nem no registro.
    if !args.dry_run {
        sys.clear_legacy_no_remove();
    }
    let entries = sys.installed_apps();

    let mut failures: Vec<(String, String, Option<String>)> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let outdated = {
        let cat = Catalog::open(&index)?;
        let mut targets = collect_targets(&cat, &db, paths, &args.pkgs, chooser, &mut failures)?;
        for t in targets.iter_mut().filter(|t| !t.managed && cfg.is_held(&t.id)) {
            t.pinned = true;
        }
        let mass = args.pkgs.is_empty();
        cheap_checks(&cat, &db, paths, &entries, targets, &cfg, mass, &mut failures, &mut skipped)?
    };

    let manifests = futures_util::stream::iter(outdated.iter())
        .map(|o| latest_manifest(&client, paths, src, &o.pkg))
        .buffered(MANIFEST_FETCH_LIMIT)
        .collect::<Vec<_>>()
        .await;
    let winget = if sys.winget_available() { WingetAccess::Available } else { WingetAccess::Missing };
    let mut running: Option<Vec<PathBuf>> = None;
    let mut planned: Vec<Planned> = Vec::new();
    let mut previous = HashMap::new();
    for (o, m) in outdated.into_iter().zip(manifests) {
        let id = o.pkg.id.clone();
        let m = match m {
            Ok(m) => m,
            Err(e) => {
                failures.push((id, format!("{e:#}"), None));
                continue;
            }
        };
        // A última versão declara as versões de Apps e Recursos: o instalado é comparado com elas
        // (o índice pode não trazer as colunas ARP).
        let declared = m.arp_display_versions();
        let arp = arp_for(&o.entry, &declared);
        if let Some(installed) = &o.installed
            && !arp.is_empty()
            && is_outdated(installed, &o.pkg.latest_version, &arp) == Some(false)
        {
            continue;
        }
        let scope = o.entry.scope;
        // Mesmo escopo e mesma tecnologia (MSI, MSIX ou outra) da instalação: senão o app duplica.
        let tech = Tech::of_entry(&o.entry);
        // Instalador que o Ulpio não sabe rodar: `winget upgrade` no escopo da instalação.
        let from_tap = o.pkg.tap.is_some();
        let fallback = |e: SelectError| match fallback_job(&m, &e, WingetMode::Upgrade, Some(scope)) {
            _ if from_tap => Err(e.to_string()),
            Some(job) if winget == WingetAccess::Available && crate::exec::winget::args(&job).is_none() => Err(INVALID_ARGS.to_string()),
            Some(job) if winget == WingetAccess::Available => Ok(job),
            Some(_) => Err(not_found_reason(&e.to_string())),
            None => Err(e.to_string()),
        };
        let (job, default_loc) = match select_installer_for(&m, host_arch(), Some(scope), Some(tech)) {
            Ok(inst) => {
                if !o.managed && !o.named && inst.require_explicit_upgrade {
                    skipped.push(format!("{id}: se atualiza sozinho"));
                    continue;
                }
                if inst.denies_upgrade {
                    let reason = format!("o instalador não atualiza por cima; rode ulpio remove {id} e ulpio install {id}");
                    if o.named {
                        failures.push((id, reason, None));
                    } else {
                        skipped.push(format!("{id}: {reason}"));
                    }
                    continue;
                }
                let mut job = build_job_for_scope(&m, &inst, Some(scope)).or_else(&fallback);
                if let (Ok(InstallJob { action: JobAction::Run { raw_args, .. }, .. }), Some(extra)) = (&mut job, &inst.upgrade) {
                    raw_args.push(' ');
                    raw_args.push_str(extra.trim());
                }
                (job, inst.default_install_location)
            }
            // Na atualização em massa, falta de instalador compatível com a instalação é pulo, não falha.
            Err(SelectError::NoInstallerForScope(s)) if !o.named => {
                skipped.push(format!("{id}: sem instalador para o escopo {s}"));
                continue;
            }
            Err(e @ SelectError::NoInstallerForTech(_)) if !o.named => {
                skipped.push(format!("{id}: {e}"));
                continue;
            }
            Err(e) => (fallback(e), None),
        };
        let mut job = match job {
            Ok(j) => j,
            Err(reason) => {
                failures.push((id, reason, None));
                continue;
            }
        };
        // Portátil antigo: só se o latest ainda for portátil (instalado por usuário, sem UAC).
        if o.installed.is_none() && (job.elevated || !matches!(job.action, JobAction::Portable { .. })) {
            skipped.push(format!("{id}: não encontrado no sistema"));
            continue;
        }
        let running = running.get_or_insert_with(|| sys.running_executables());
        if in_use(paths, &o.entry, &job, default_loc.as_deref(), running) {
            skipped.push(format!("{id}: em uso"));
            continue;
        }
        // O update não grava pins: a marca "(auto-pin)" do resumo não se aplica.
        job.auto_pin = false;
        let mut line = format!(
            "  {id}  {} → {}{} [{}]",
            o.installed.as_deref().unwrap_or(UNKNOWN_VERSION),
            job.version,
            via_winget(&job),
            if job.elevated { "admin" } else { "user" }
        );
        if let Some(v) = o.installed {
            previous.insert(id.to_lowercase(), v);
        }
        if let Some(tap) = &o.pkg.tap {
            line.push_str(&format!(" (tap {tap})"));
        }
        let source = o.pkg.source().to_string();
        planned.push(Planned { input: o.input, name: o.pkg.name, source, job, line, is_dep: false });
    }

    if planned.is_empty() && failures.is_empty() {
        ui.line(":: Nada para atualizar");
        for s in &skipped {
            ui.line(&format!("  = {s}"));
        }
        if args.pkgs.is_empty() {
            update_self(paths, args.dry_run, ui).await;
        }
        return Ok(0);
    }
    let opts = RunOptions {
        yes: args.yes,
        dry_run: args.dry_run,
        concurrency: cfg.concurrency(),
        ignore_hash: ignore_set(args.ignore_hash.as_deref(), &planned),
        done_verb: "atualizados",
        hint_command: Some("update"),
        previous,
    };
    let problems = Problems { failures, skipped };
    let mass = args.pkgs.is_empty();
    let dry_run = args.dry_run;
    let run = pipeline::execute(paths, &client, planned, problems, opts, ui, sys, &NoStateChange, started).await?;
    // Depois dos pacotes: o helper elevado sai do exe atual e o protocolo do pipe pode mudar entre versões.
    // Quem recusou o "Continuar?" não quer mudança nenhuma, nem no próprio ulpio.
    if mass && !run.cancelled && !crate::cancel::requested() {
        update_self(paths, dry_run, ui).await;
    }
    Ok(run.code)
}

const SELF_CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Atualiza o próprio ulpio.exe (só a cópia instalada em `bin\`). Falha vira aviso, nunca muda o exit code.
async fn update_self(paths: &Paths, dry_run: bool, ui: &dyn Ui) {
    let Some(exe) = paths.self_exe_in_bin() else { return };
    if let Err(e) = try_update_self(&exe, dry_run, ui).await {
        ui.line(&format!("aviso: não foi possível verificar/atualizar o ulpio: {e:#}"));
    }
}

async fn try_update_self(exe: &std::path::Path, dry_run: bool, ui: &dyn Ui) -> Result<()> {
    let client = list_client()?;
    let api = selfupdate::releases_url();
    let release = tokio::time::timeout(SELF_CHECK_TIMEOUT, selfupdate::fetch_latest(&client, &api))
        .await
        .map_err(|_| anyhow::anyhow!("tempo esgotado consultando os releases"))??;
    let current = env!("CARGO_PKG_VERSION");
    if dry_run {
        if compare(&release.version, current) == Ordering::Greater {
            ui.line(&format!(":: ulpio {current} → {} disponível", release.version));
        }
    } else if let Some(new) = selfupdate::self_update(&client, &release, current, exe).await? {
        ui.line(&format!(":: ulpio atualizado: {current} → {new}"));
    }
    Ok(())
}

/// Com `pkgs`: cada nome vira um ID (ID/alias do `packages.toml`, senão o resolvedor do catálogo).
/// Sem `pkgs`: os pacotes do `packages.toml` (os não gerenciados entram em `cheap_checks`).
fn collect_targets(
    cat: &Catalog,
    db: &PackageDb,
    paths: &Paths,
    pkgs: &[String],
    chooser: &dyn Chooser,
    failures: &mut Vec<(String, String, Option<String>)>,
) -> Result<Vec<Target>> {
    let target = |input: String, id: String, named: bool| {
        let m = db.get(&id);
        Target { input, id, named, managed: m.is_some(), pinned: m.is_some_and(|m| m.pinned) }
    };
    if pkgs.is_empty() {
        return Ok(db.packages.iter().map(|p| target(p.id.clone(), p.id.clone(), false)).collect());
    }
    let mut out = Vec::new();
    let mut to_resolve = Vec::new();
    for input in pkgs {
        let managed = db.packages.iter().find(|p| {
            p.id.eq_ignore_ascii_case(input) || p.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(input))
        });
        match managed {
            Some(p) => out.push(target(input.clone(), p.id.clone(), true)),
            None => to_resolve.push(input.clone()),
        }
    }
    if !to_resolve.is_empty() {
        let mut aliases = AliasDb::load(&paths.aliases_file())?;
        let before = aliases.clone();
        let res = resolve_all(cat, &aliases, &to_resolve)?;
        let (resolved, unresolved) = settle(res, chooser, &mut aliases);
        if aliases != before {
            aliases.save(&paths.aliases_file())?;
        }
        failures.extend(unresolved.into_iter().map(|(input, reason)| (input, reason, None)));
        out.extend(resolved.into_iter().map(|(input, pkg)| target(input, pkg.id, true)));
    }
    let mut seen = HashSet::new();
    out.retain(|t| seen.insert(t.id.to_lowercase()));
    Ok(out)
}

/// Checagens que não exigem rede, na ordem do plano: pin, "se atualiza sozinho", detecção,
/// versões comparáveis e `instalada < catálogo`. Devolve só os que parecem desatualizados.
#[allow(clippy::too_many_arguments)]
fn cheap_checks(
    cat: &Catalog,
    db: &PackageDb,
    paths: &Paths,
    entries: &[ArpEntry],
    mut targets: Vec<Target>,
    cfg: &Config,
    mass: bool,
    failures: &mut Vec<(String, String, Option<String>)>,
    skipped: &mut Vec<String>,
) -> Result<Vec<Outdated>> {
    let ids: Vec<String> = targets.iter().map(|t| t.id.clone()).collect();
    let mut detected = detect_ids(cat, entries, &ids)?;
    if mass && cfg.update_scope == UpdateScope::All {
        let mut extra: Vec<_> = detect_all(cat, entries)?
            .into_iter()
            .filter(|(k, d)| !detected.contains_key(k) && db.get(&d.id).is_none())
            .collect();
        extra.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, d) in extra {
            // Um app que o Ulpio não gerencia nunca é atualizado por uma tap.
            if cat.find_by_id(&d.id)?.is_some_and(|p| p.tap.is_some()) {
                continue;
            }
            let pinned = cfg.is_held(&d.id);
            targets.push(Target { input: d.id.clone(), id: d.id.clone(), named: false, managed: false, pinned });
            detected.insert(k, d);
        }
    }

    let mut out = Vec::new();
    for t in targets {
        let id = &t.id;
        if t.pinned {
            skipped.push(format!("{id}: fixado (ulpio unpin {id} para liberar)"));
            continue;
        }
        if !t.managed && !t.named && KNOWN_SELF_UPDATING.iter().any(|k| k.eq_ignore_ascii_case(id)) {
            skipped.push(format!("{id}: se atualiza sozinho"));
            continue;
        }
        let Some(pkg) = cat.find_by_id(id)? else {
            // `detect_all` pode trazer um ID de marcador `UlpioPackageId` fora do catálogo.
            if t.managed || t.named {
                skipped.push(format!("{id}: não encontrado no catálogo"));
            }
            continue;
        };
        if let Some(m) = db.get(id)
            && !m.source.eq_ignore_ascii_case(pkg.source())
        {
            skipped.push(format!(
                "{id}: instalado de {}, mas agora vem de {}; ulpio install --force {id} aceita a troca",
                m.source,
                pkg.source()
            ));
            continue;
        }
        if !t.managed && let Some(tap) = &pkg.tap {
            failures.push((
                pkg.id.clone(),
                format!("vem da tap {tap} e não é gerenciado pelo Ulpio"),
                Some(format!("ulpio install {id} passa a gerenciá-lo")),
            ));
            continue;
        }
        let Some(d) = detected.remove(&id.to_lowercase()) else {
            if t.managed
                && let Some(d) = legacy_portable(paths, &pkg.id)
            {
                let input = t.input;
                out.push(Outdated { input, pkg, entry: d.entry, installed: None, managed: true, named: t.named });
                continue;
            }
            if t.named {
                failures.push((pkg.id.clone(), "não está instalado (use ulpio install)".into(), None));
            } else {
                skipped.push(format!("{id}: não encontrado no sistema"));
            }
            continue;
        };
        let latest = &pkg.latest_version;
        let arp = d.arp_for(&pkg.arp_versions);
        let installed = match d.version.as_deref() {
            Some(v) => match is_outdated(v, latest, &arp) {
                Some(true) => v.to_string(),
                Some(false) => continue,
                None => {
                    skipped.push(format!("{id}: versão não comparável ({v} / {latest})"));
                    continue;
                }
            },
            None => {
                skipped.push(format!("{id}: {UNKNOWN_VERSION}"));
                continue;
            }
        };
        out.push(Outdated { input: t.input, pkg, entry: d.entry, installed: Some(installed), managed: t.managed, named: t.named });
    }
    Ok(out)
}

/// Algum processo roda do diretório do app ou, para portáteis, de `apps\<id>` ou de um
/// alias em `bin\` (hard link: o processo aparece com o caminho do link).
fn in_use(paths: &Paths, entry: &ArpEntry, job: &InstallJob, default_loc: Option<&str>, running: &[PathBuf]) -> bool {
    let (dir, links) = match &job.action {
        JobAction::Portable { files, .. } => (
            safe_segment(&job.package_id).ok().map(|id| paths.apps_dir().join(id)),
            files.iter().map(|f| paths.bin_dir().join(format!("{}.exe", f.alias))).collect(),
        ),
        _ => (None, Vec::new()),
    };
    app_in_use(entry, default_loc, dir.as_deref(), &links, running)
}

async fn latest_manifest(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    pkg: &CatalogPackage,
) -> Result<Manifest> {
    let entry = fetch_version_entry(client, paths, src, pkg).await?;
    fetch_manifest(client, paths, src, &entry).await
}
