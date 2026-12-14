//! `ulpio remove`: desinstala em silêncio, um pacote por vez e com no máximo um UAC, e tira
//! da lista os pacotes cujas entradas sumiram do registro.

use crate::{tr, ts};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use futures_util::StreamExt;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::catalog::manifest::{InstallerType, Manifest, Scope, fetch_manifest, fetch_version_entry};
use crate::commands::install::{MANIFEST_FETCH_LIMIT, SystemOps, http_client};
use crate::commands::update::UNKNOWN_VERSION;
use crate::detect::{Detected, detect_ids, legacy_portable};
use crate::elevate::{ELEVATION_HINT, ElevationError, Executor, WAITING_UAC};
use crate::exec::InstallOutcome;
use crate::exec::portable::owned_links;
use crate::exec::uninstall::{UninstallAction, UninstallJob, needs_installer_type, plan_uninstall};
use crate::history::Action;
use crate::installed::{ArpEntry, ArpKey};
use crate::inuse::{app_processes, in_use_reason};
use crate::paths::{Paths, safe_segment};
use crate::resolve::{Chooser, Resolution, Via, resolve_all, settle};
use crate::select::{Tech, host_arch, select_installer_for};
use crate::selfupdate::is_ulpio;
use crate::state::{AliasDb, PackageDb};
use crate::ui::{Ui, count, plan_total};

/// Quanto o `remove` espera a entrada sumir do registro depois do desinstalador terminar
/// (desinstaladores NSIS se copiam para `%TEMP%` e o processo original sai antes).
pub const REMOVAL_WAIT: Duration = Duration::from_secs(60);
const POLL_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, clap::Args)]
pub struct RemoveArgs {
    /// Pacotes (ID, moniker, nome ou alias)
    #[arg(required = true, value_name = "PKGS")]
    pub pkgs: Vec<String>,
    /// Não pede confirmação nem escolha entre candidatos
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Mostra o plano e sai sem desinstalar nada
    #[arg(long)]
    pub dry_run: bool,
}

/// Um pacote citado no comando, já com o ID do catálogo.
struct Target {
    id: String,
    managed: bool,
}

/// Um passo do plano, na ordem do comando.
enum Work {
    /// `entry`: a entrada de Apps & Features que este desinstalador remove.
    Uninstall { job: UninstallJob, version: String, managed: bool, entry: ArpKey },
    /// Gerenciado, mas sem nada instalado: só sai da lista.
    Drop { id: String },
}

/// `(nome ou ID, motivo)`.
type Failures = Vec<(String, String)>;

pub async fn remove(
    paths: &Paths,
    src: &CatalogSource,
    args: RemoveArgs,
    chooser: &dyn Chooser,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
    wait: Duration,
) -> Result<i32> {
    let started = Instant::now();
    paths.ensure_dirs()?;
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let cat = Catalog::open(&index)?;
    let db_file = paths.packages_file();
    let mut db = PackageDb::load(&db_file)?;

    let mut failures: Failures = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    // Inventário (registro + MSIX) lido uma vez para resolver os nomes e planejar.
    let entries = sys.installed_apps();
    let (own, pkgs): (Vec<String>, Vec<String>) = args.pkgs.iter().cloned().partition(|p| is_ulpio(p));
    if !own.is_empty() {
        let how = if Paths::self_from_winget() {
            ts!("rode winget uninstall Ulpio.Ulpio", "run winget uninstall Ulpio.Ulpio")
        } else {
            ts!("veja como em https://github.com/Ulpio/ulpio-cli#desinstalar-o-ulpio", "see how at https://github.com/Ulpio/ulpio-cli/blob/main/README.en.md#uninstalling-ulpio")
        };
        failures.push(("ulpio".into(), tr!("o Ulpio não remove a si mesmo; {how}", "Ulpio does not remove itself; {how}")));
    }
    let targets = resolve_targets(&cat, &db, paths, &pkgs, chooser, &entries, &mut failures)?;
    let works = plan(&cat, &client, paths, src, sys, &entries, targets, &mut failures, &mut skipped).await?;

    let mut shown_failures = 0usize;
    let mut skipped_shown = false;
    if !works.is_empty() {
        let already_elevated = sys.is_elevated();
        let admin = works.iter().filter(|w| matches!(w, Work::Uninstall { job, .. } if job.elevated)).count();
        for w in &works {
            ui.line(&match w {
                Work::Uninstall { job, version, .. } => {
                    format!("  - {} {version} [{}]", job.package_id, if job.elevated { "admin" } else { "user" })
                }
                Work::Drop { id } => tr!("  - {id} (instalação não encontrada: só sai da lista)", "  - {id} (installation not found: it only leaves the list)"),
            });
        }
        report_problems(ui, &failures, &skipped);
        (shown_failures, skipped_shown) = (failures.len(), true);
        ui.line(&plan_total(works.len(), admin, already_elevated));
        if args.dry_run {
            return Ok(i32::from(!failures.is_empty()));
        }
        if !args.yes && !ui.confirm(ts!("Continuar? [S/n]", "Continue? [Y/n]")) {
            ui.line(ts!("Cancelado.", "Cancelled."));
            return Ok(1);
        }
    }

    let mut removed = 0usize;
    let mut changed = false;
    let mut drop_from_list = |id: &str, failures: &mut Failures| {
        let before = db.packages.len();
        db.packages.retain(|p| !p.id.eq_ignore_ascii_case(id));
        if db.packages.len() == before {
            return;
        }
        changed = true;
        if let Err(e) = db.save(&db_file) {
            failures.push(("packages.toml".into(), tr!("não foi possível gravar {}: {e:#}", "could not write {}: {e:#}", db_file.display())));
        }
    };

    let local = sys.local_executor(paths);
    let elevated: Option<Result<Arc<dyn Executor>, ElevationError>> =
        if !works.iter().any(|w| matches!(w, Work::Uninstall { job, .. } if job.elevated)) {
            None
        } else if sys.is_elevated() {
            Some(Ok(local.clone()))
        } else {
            ui.line(&WAITING_UAC);
            Some(sys.start_elevated(&paths.root).await)
        };

    for w in works {
        let (job, version, managed, entry) = match w {
            Work::Drop { id } => {
                drop_from_list(&id, &mut failures);
                ui.line(&tr!("  - {id} removido da lista; a instalação não foi encontrada no Windows", "  - {id} removed from the list; the installation was not found in Windows"));
                ui.line(ts!("    se o app ainda estiver no PC, desinstale em Configurações > Aplicativos", "    if the app is still on the PC, uninstall it in Settings > Apps"));
                removed += 1;
                continue;
            }
            Work::Uninstall { job, version, managed, entry } => (job, version, managed, entry),
        };
        let id = job.package_id.clone();
        let exec = match (&elevated, job.elevated) {
            (_, false) => local.clone(),
            (Some(Ok(e)), true) => e.clone(),
            (Some(Err(e)), true) => {
                failures.push((id, tr!("[elevação] {e}", "[elevation] {e}")));
                continue;
            }
            (None, true) => unreachable!("o executor elevado é aberto quando algum job exige admin"),
        };
        let portable = job.action == UninstallAction::Portable;
        let reboot = match exec.uninstall(job).await {
            InstallOutcome::Success => false,
            InstallOutcome::SuccessRebootRequired => true,
            InstallOutcome::Failed { reason, .. } => {
                failures.push((id, tr!("[desinstalação] {reason}", "[uninstall] {reason}")));
                continue;
            }
        };
        if portable && let Err(e) = sys.unregister_portable(&id) {
            failures.push((id, tr!("não foi possível apagar a entrada do Windows: {e:#}", "could not delete the Windows entry: {e:#}")));
            continue;
        }
        if !wait_until_gone(sys, &entry, wait).await {
            failures.push((id, ts!("o desinstalador terminou, mas o app continua instalado", "the uninstaller finished, but the app is still installed").into()));
            continue;
        }
        let kept = safe_segment(&id).ok().map(|s| paths.apps_dir().join(s)).filter(|d| portable && d.is_dir());
        let suffix = if reboot { ts!(" (reinicialização necessária)", " (restart required)") } else { "" };
        ui.line(&tr!("  - {id} removido{suffix}", "  - {id} removed{suffix}"));
        let from = Some(version.as_str()).filter(|v| *v != &*UNKNOWN_VERSION);
        crate::history::record(paths, ui, Action::Remove, &id, from, None);
        if let Some(dir) = kept {
            ui.line(&tr!("    arquivos que o app gravou continuam em {}; apague a pasta se não precisar deles", "    files written by the app are still in {}; delete the folder if you do not need them",
                dir.display()
            ));
        }
        removed += 1;
        // Outra instalação do mesmo pacote (x86 e x64, por usuário e por máquina) continua: o
        // pacote segue instalado e gerenciado; um novo `remove` tira a próxima.
        match detect_ids(&cat, &sys.installed_apps(), std::slice::from_ref(&id)).map(|mut d| d.remove(&id.to_lowercase())) {
            Ok(Some(other)) => {
                let ver = other.version.map(|v| format!(" {v}")).unwrap_or_default();
                ui.line(&tr!("    ainda há outra instalação: {}{ver}; rode ulpio remove {id} de novo para tirá-la", "    there is still another installation: {}{ver}; run ulpio remove {id} again to remove it",
                    other.entry.display_name
                ));
            }
            _ if managed => drop_from_list(&id, &mut failures),
            _ => {}
        }
    }
    if changed {
        crate::sync::write_sync(paths, ui);
    }

    report_problems(ui, &failures[shown_failures..], if skipped_shown { &[] } else { &skipped });
    if matches!(elevated, Some(Err(ElevationError::Denied))) {
        ui.line(&ELEVATION_HINT);
    }
    ui.line(&tr!(":: Pronto: {}, {}, {} ({:.1}s)", ":: Done: {}, {}, {} ({:.1}s)",
        count(removed, ts!("removidos", "removed")),
        count(failures.len(), ts!("falhas", "failures")),
        count(skipped.len(), ts!("pulados", "skipped")),
        started.elapsed().as_secs_f32()
    ));
    Ok(i32::from(!failures.is_empty()))
}

/// Cada nome vira um ID: primeiro o `packages.toml` (ID ou alias), senão o resolvedor do
/// catálogo. Mantém a ordem do comando e tira os repetidos.
fn resolve_targets(
    cat: &Catalog,
    db: &PackageDb,
    paths: &Paths,
    pkgs: &[String],
    chooser: &dyn Chooser,
    entries: &[ArpEntry],
    failures: &mut Failures,
) -> Result<Vec<Target>> {
    let managed_id = |input: &str| {
        db.packages
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(input) || p.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(input)))
            .map(|p| p.id.clone())
    };
    let to_resolve: Vec<String> = pkgs.iter().filter(|p| managed_id(p).is_none()).cloned().collect();
    let mut resolved: HashMap<String, String> = HashMap::new();
    if !to_resolve.is_empty() {
        let mut aliases = AliasDb::load(&paths.aliases_file())?;
        let before = aliases.clone();
        let res = resolve_all(cat, &aliases, &to_resolve)?;
        let (res, unknown) = keep_installed_candidates(cat, db, entries, res)?;
        let (ok, unresolved) = settle(res, chooser, &mut aliases);
        failures.extend(unknown);
        if aliases != before {
            aliases.save(&paths.aliases_file())?;
        }
        failures.extend(unresolved);
        resolved.extend(ok.into_iter().map(|(input, pkg)| (input, pkg.id)));
    }
    let mut out: Vec<Target> = Vec::new();
    for input in pkgs {
        let Some(id) = managed_id(input).or_else(|| resolved.get(input).cloned()) else { continue };
        if out.iter().any(|t| t.id.eq_ignore_ascii_case(&id)) {
            continue;
        }
        let managed = db.get(&id).is_some();
        out.push(Target { id, managed });
    }
    Ok(out)
}

/// Quantos resultados da busca são conferidos contra o que está instalado: bem mais que os do
/// menu do `install`, porque o instalado pode ser uma versão antiga ou uma tradução.
const REMOVE_CANDIDATES: usize = 500;

/// Só instalado ou gerenciado pode ser removido: o menu de um nome ambíguo fica limitado a
/// esses candidatos e, sem nenhum, o nome vira falha direta (`NotFound` também). Um nome que
/// aponta para um pacote ausente (`firefox`, com só o `Mozilla.Firefox.pt-BR` no PC) também
/// procura entre os instalados.
fn keep_installed_candidates(
    cat: &Catalog,
    db: &PackageDb,
    entries: &[ArpEntry],
    res: Vec<Resolution>,
) -> Result<(Vec<Resolution>, Failures)> {
    let mut kept = Vec::new();
    let mut unknown: Failures = Vec::new();
    let installed_among = |candidates: Vec<CatalogPackage>| -> Result<Vec<CatalogPackage>> {
        let ids: Vec<String> = candidates.iter().map(|c| c.id.clone()).collect();
        let installed = detect_ids(cat, entries, &ids)?;
        let present = |c: &CatalogPackage| db.get(&c.id).is_some() || installed.contains_key(&c.id.to_lowercase());
        Ok(candidates.into_iter().filter(present).collect())
    };
    for r in res {
        let unmanaged = |input: String| (input, ts!("não está instalado nem é gerenciado pelo Ulpio", "is neither installed nor managed by Ulpio").to_string());
        match r {
            Resolution::NotFound { input, .. } => unknown.push(unmanaged(input)),
            Resolution::Found { input, pkg, via: via @ (Via::Moniker | Via::ExactName) } => {
                let candidates = if installed_among(vec![pkg.clone()])?.is_empty() {
                    installed_among(cat.search(&input, REMOVE_CANDIDATES)?)?
                } else {
                    Vec::new()
                };
                kept.push(if candidates.is_empty() {
                    Resolution::Found { input, pkg, via }
                } else {
                    Resolution::Ambiguous { input, candidates }
                });
            }
            Resolution::Ambiguous { input, .. } => {
                let candidates = installed_among(cat.search(&input, REMOVE_CANDIDATES)?)?;
                if candidates.is_empty() {
                    unknown.push(unmanaged(input));
                } else {
                    kept.push(Resolution::Ambiguous { input, candidates });
                }
            }
            found => kept.push(found),
        }
    }
    Ok((kept, unknown))
}

/// Detecta a instalação, decide como desinstalar (buscando o manifest só quando o tipo do
/// instalador importa) e pula os apps em uso.
#[allow(clippy::too_many_arguments)]
async fn plan(
    cat: &Catalog,
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    sys: &dyn SystemOps,
    entries: &[ArpEntry],
    targets: Vec<Target>,
    failures: &mut Failures,
    skipped: &mut Vec<String>,
) -> Result<Vec<Work>> {
    let ids: Vec<String> = targets.iter().map(|t| t.id.clone()).collect();
    let mut detected = detect_ids(cat, entries, &ids)?;

    // `None`: só sai da lista (ou falha, se não for gerenciado).
    let mut found: Vec<(Target, Option<Detected>)> = Vec::new();
    for t in targets {
        let d = detected
            .remove(&t.id.to_lowercase())
            .or_else(|| if t.managed { legacy_portable(paths, &t.id) } else { None });
        found.push((t, d));
    }

    let manifests = futures_util::stream::iter(found.iter())
        .map(|(t, d)| async move {
            match d {
                Some(d) if needs_installer_type(&d.entry) => Some(latest_manifest(cat, client, paths, src, &t.id).await),
                _ => None,
            }
        })
        .buffered(MANIFEST_FETCH_LIMIT)
        .collect::<Vec<_>>()
        .await;

    let mut running: Option<Vec<PathBuf>> = None;
    let mut works = Vec::new();
    for ((t, d), m) in found.into_iter().zip(manifests) {
        let id = t.id;
        let Some(d) = d else {
            if t.managed {
                works.push(Work::Drop { id });
            } else {
                failures.push((id, ts!("não está instalado", "is not installed").into()));
            }
            continue;
        };
        let (installer_type, default_loc) = match installer_of(m, &d.entry) {
            Ok(x) => x,
            Err(e) => {
                failures.push((id, e));
                continue;
            }
        };
        let action = match plan_uninstall(&d.entry, installer_type.as_ref()) {
            Ok(a) => a,
            Err(e) => {
                failures.push((id, e));
                continue;
            }
        };
        let running = running.get_or_insert_with(|| sys.running_executables());
        if let Some(why) = in_use(paths, &id, &d.entry, &action, default_loc.as_deref(), running) {
            skipped.push(format!("{id}: {why}"));
            continue;
        }
        let elevated = d.entry.scope == Scope::Machine
            && !matches!(action, UninstallAction::Portable | UninstallAction::Msix { .. });
        let version = d.version.unwrap_or_else(|| UNKNOWN_VERSION.to_string());
        let entry = d.entry.key();
        works.push(Work::Uninstall { job: UninstallJob { package_id: id, action, elevated }, version, managed: t.managed, entry });
    }
    Ok(works)
}

/// Tipo e diretório padrão do instalador do latest, no escopo e tecnologia da instalação.
/// `m == None`: o manifest não foi necessário.
fn installer_of(m: Option<Result<Manifest>>, entry: &ArpEntry) -> Result<(Option<InstallerType>, Option<String>), String> {
    let Some(m) = m else { return Ok((None, None)) };
    let m = m.map_err(|e| format!("{e:#}"))?;
    let inst = select_installer_for(&m, host_arch(), Some(entry.scope), Some(Tech::of_entry(entry)))
        .map_err(|e| e.to_string())?;
    Ok((Some(inst.installer_type), inst.default_install_location))
}

async fn latest_manifest(
    cat: &Catalog,
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    id: &str,
) -> Result<Manifest> {
    let pkg = cat.find_by_id(id)?.ok_or_else(|| anyhow::anyhow!(tr!("não encontrado no catálogo", "not found in the catalog")))?;
    let entry = fetch_version_entry(client, paths, src, &pkg).await?;
    fetch_manifest(client, paths, src, &entry).await
}

/// Mesma detecção do `update`: diretório do app, diretório padrão do manifest e, para
/// portáteis, `apps\<id>` e os aliases em `bin\` (hard links dos arquivos do app).
fn in_use(
    paths: &Paths,
    id: &str,
    entry: &ArpEntry,
    action: &UninstallAction,
    default_loc: Option<&str>,
    running: &[PathBuf],
) -> Option<String> {
    let (dir, links) = if *action == UninstallAction::Portable {
        (safe_segment(id).ok().map(|s| paths.apps_dir().join(s)), owned_links(paths, id))
    } else {
        (None, Vec::new())
    };
    in_use_reason(&app_processes(entry, default_loc, dir.as_deref(), &links, running))
}

/// Consulta o registro a cada 500 ms até a entrada desinstalada sumir (ou `wait` passar). Só
/// ela: outra instalação do mesmo pacote não segura o remove.
async fn wait_until_gone(sys: &dyn SystemOps, entry: &ArpKey, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        if !sys.installed_apps().iter().any(|e| e.key() == *entry) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        tokio::time::sleep(POLL_INTERVAL.min(deadline - now)).await;
    }
}

fn report_problems(ui: &dyn Ui, failures: &[(String, String)], skipped: &[String]) {
    for s in skipped {
        ui.line(&format!("  = {s}"));
    }
    for (name, reason) in failures {
        ui.line(&format!("  ! {name}: {reason}"));
    }
}
