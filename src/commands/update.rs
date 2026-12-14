//! `ulpio update`: compara a versão instalada (registro do Windows) com a do catálogo e
//! reinstala por cima os pacotes desatualizados, no mesmo escopo da instalação existente.
//! O próprio ulpio é atualizado antes, pelo `main` ([`crate::selfupdate::before_update`]).

use crate::{tr, ts};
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
use crate::commands::pipeline::{self, OnInstalled, Planned, Problems, RunOptions, via_winget};
use crate::config::{Config, UpdateScope};
use crate::detect::{arp_for, detect_all, detect_ids, is_winget_portable, legacy_portable, winget_portable_reason};
use crate::exec::winget::{INVALID_ARGS, not_found_reason};
use crate::installed::ArpEntry;
use crate::inuse::{app_processes, in_use_reason};
use crate::paths::{Paths, safe_segment};
use crate::resolve::{Chooser, resolve_all, settle};
use crate::select::{
    InstallJob, JobAction, SelectError, Tech, WingetMode, build_job_for_scope, fallback_job, host_arch,
    select_installer_for,
};
use crate::selfupdate::is_ulpio;
use crate::state::{AliasDb, PackageDb};
use crate::ui::Ui;
use crate::version::is_outdated;

/// Texto para versão instalada desconhecida (mesmo em `list` e `info`).
pub const UNKNOWN_VERSION: crate::lang::Text = crate::lang::Text::new(
    "versão desconhecida",
    "unknown version",
);

const FIRST_RUN_PROMPT: crate::lang::Text = crate::lang::Text::new(
    "Incluir todos os programas do PC nas atualizações em massa? [s/N]",
    "Include every program on this PC when updating everything? [y/N]",
);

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

impl UpdateArgs {
    /// O comando inclui o próprio Ulpio: sem pacotes, ou com ele citado.
    pub fn includes_ulpio(&self) -> bool {
        self.pkgs.is_empty() || self.pkgs.iter().any(|p| is_ulpio(p))
    }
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
    mut args: UpdateArgs,
    chooser: &dyn Chooser,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
) -> Result<i32> {
    let started = Instant::now();
    if !args.pkgs.is_empty() {
        // O `main` já cuidou do próprio Ulpio. Só ele citado não é pedido para atualizar tudo.
        args.pkgs.retain(|p| !is_ulpio(p));
        if args.pkgs.is_empty() {
            ui.line(ts!(":: Nada para atualizar", ":: Nothing to update"));
            return Ok(0);
        }
    }
    paths.ensure_dirs()?;
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;

    let cfg_file = paths.config_file();
    let mut cfg = Config::load(&cfg_file)?;
    if !cfg.first_run_asked && !args.yes && args.pkgs.is_empty() && ui.interactive() {
        cfg.update_scope = if ui.confirm_default_no(&FIRST_RUN_PROMPT) { UpdateScope::All } else { UpdateScope::Ulpio };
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
        targets.retain(|t| !is_ulpio(&t.id));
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
                    skipped.push(tr!("{id}: se atualiza sozinho", "{id}: updates itself"));
                    continue;
                }
                if inst.denies_upgrade {
                    let reason = tr!("o instalador não atualiza por cima; rode ulpio remove {id} e ulpio install {id}", "the installer cannot update over the old version; run ulpio remove {id} and ulpio install {id}");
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
                skipped.push(tr!("{id}: sem instalador para o escopo {s}", "{id}: no installer for the {s} scope"));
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
            skipped.push(tr!("{id}: não encontrado no sistema", "{id}: not found on the system"));
            continue;
        }
        let running = running.get_or_insert_with(|| sys.running_executables());
        if let Some(why) = in_use(paths, &o.entry, &job, default_loc.as_deref(), running) {
            skipped.push(format!("{id}: {why}"));
            continue;
        }
        // O update não grava pins: a marca "(auto-pin)" do resumo não se aplica.
        job.auto_pin = false;
        let mut line = format!(
            "  {id}  {} → {}{} [{}]",
            o.installed.as_deref().unwrap_or(&UNKNOWN_VERSION),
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
        let nothing = args.pkgs.is_empty() && db.packages.is_empty() && cfg.update_scope == UpdateScope::Ulpio;
        ui.line(ts!(":: Nada para atualizar", ":: Nothing to update"));
        if nothing {
            ui.line(&crate::commands::list::NOTHING_MANAGED);
        }
        for s in &skipped {
            ui.line(&format!("  = {s}"));
        }
        return Ok(0);
    }
    let opts = RunOptions {
        yes: args.yes,
        dry_run: args.dry_run,
        concurrency: cfg.concurrency(),
        ignore_hash: ignore_set(args.ignore_hash.as_deref(), &planned),
        done_verb: ts!("atualizados", "updated"),
        hint_command: Some("update"),
        previous,
    };
    let problems = Problems { failures, skipped };
    let run = pipeline::execute(paths, &client, planned, problems, opts, ui, sys, &NoStateChange, started).await?;
    Ok(run.code)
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
            if is_ulpio(&d.id) || cat.find_by_id(&d.id)?.is_some_and(|p| p.tap.is_some()) {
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
            skipped.push(tr!("{id}: fixado (ulpio unpin {id} para liberar)", "{id}: pinned (ulpio unpin {id} to release it)"));
            continue;
        }
        if !t.managed && !t.named && KNOWN_SELF_UPDATING.iter().any(|k| k.eq_ignore_ascii_case(id)) {
            skipped.push(tr!("{id}: se atualiza sozinho", "{id}: updates itself"));
            continue;
        }
        let Some(pkg) = cat.find_by_id(id)? else {
            // `detect_all` pode trazer um ID de marcador `UlpioPackageId` fora do catálogo.
            if t.managed || t.named {
                skipped.push(tr!("{id}: não encontrado no catálogo", "{id}: not found in the catalog"));
            }
            continue;
        };
        if let Some(m) = db.get(id)
            && !m.source.eq_ignore_ascii_case(pkg.source())
        {
            skipped.push(tr!("{id}: instalado de {}, mas agora vem de {}; ulpio install --force {id} aceita a troca", "{id}: installed from {}, but it now comes from {}; ulpio install --force {id} accepts the change",
                m.source,
                pkg.source()
            ));
            continue;
        }
        if !t.managed && let Some(tap) = &pkg.tap {
            failures.push((
                pkg.id.clone(),
                tr!("vem da tap {tap} e não é gerenciado pelo Ulpio", "comes from the tap {tap} and is not managed by Ulpio"),
                Some(tr!("ulpio install {id} passa a gerenciá-lo", "ulpio install {id} starts managing it")),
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
                failures.push((pkg.id.clone(), ts!("não está instalado (use ulpio install)", "is not installed (use ulpio install)").into(), None));
            } else {
                skipped.push(tr!("{id}: não encontrado no sistema", "{id}: not found on the system"));
            }
            continue;
        };
        if is_winget_portable(&d.entry) {
            let why = winget_portable_reason(&pkg.id);
            if t.named {
                failures.push((pkg.id.clone(), why, None));
            } else {
                skipped.push(format!("{id}: {why}"));
            }
            continue;
        }
        let latest = &pkg.latest_version;
        let arp = d.arp_for(&pkg.arp_versions);
        let installed = match d.version.as_deref() {
            Some(v) => match is_outdated(v, latest, &arp) {
                Some(true) => v.to_string(),
                Some(false) => continue,
                None => {
                    skipped.push(tr!("{id}: versão não comparável ({v} / {latest})", "{id}: versions cannot be compared ({v} / {latest})"));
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
fn in_use(paths: &Paths, entry: &ArpEntry, job: &InstallJob, default_loc: Option<&str>, running: &[PathBuf]) -> Option<String> {
    let (dir, links) = match &job.action {
        JobAction::Portable { files, .. } => (
            safe_segment(&job.package_id).ok().map(|id| paths.apps_dir().join(id)),
            files.iter().map(|f| paths.bin_dir().join(format!("{}.exe", f.alias))).collect(),
        ),
        _ => (None, Vec::new()),
    };
    in_use_reason(&app_processes(entry, default_loc, dir.as_deref(), &links, running))
}

pub(crate) async fn latest_manifest(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    pkg: &CatalogPackage,
) -> Result<Manifest> {
    let entry = fetch_version_entry(client, paths, src, pkg).await?;
    fetch_manifest(client, paths, src, &entry).await
}
