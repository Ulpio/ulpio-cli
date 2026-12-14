//! `ulpio install`: resolve nomes, busca manifests, mostra o plano, baixa e instala.

use crate::{tr, ts};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use futures_util::StreamExt;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index, WINGET_SOURCE};
use crate::catalog::manifest::{PackageDependency, fetch_manifest, fetch_version_entry};
use crate::commands::pipeline::{self, OnInstalled, Planned, Problems, RunOptions, via_winget};
use crate::config::Config;
use crate::detect::{detect_ids, detect_ids_certain, is_winget_portable, legacy_portable, portable_gone, winget_portable_reason};
use crate::elevate::{ElevationError, Executor, LocalExecutor};
use crate::exec::winget::WINGET_PACKAGE_ID;
use crate::exec::arp::{PortableArp, UNINSTALL_KEY, delete_portable_entry, write_portable_entry};
use crate::installed::ArpEntry;
use crate::paths::Paths;
use crate::resolve::{Chooser, resolve_all, settle};
use crate::select::{InstallJob, JobAction, WingetMode, build_job, fallback_job, host_arch, select_installer};
use crate::selfupdate::{is_ulpio, skipped_line};
use crate::state::{AliasDb, ManagedPackage, PackageDb};
use crate::ui::Ui;

pub(crate) const MANIFEST_FETCH_LIMIT: usize = 8;
/// Profundidade máxima da expansão de `PackageDependencies` (o pacote pedido é a 0).
pub(crate) const MAX_DEP_DEPTH: usize = 4;

#[derive(Debug, Clone, clap::Args)]
pub struct InstallArgs {
    /// Pacotes (ID, moniker, nome ou alias); `pacote@versão` instala uma versão específica e a fixa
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
    /// Instala de novo mesmo o que já está instalado
    #[arg(long)]
    pub force: bool,
}

/// `pacote@versão` → nome e versão. Nenhum ID do catálogo tem `@`.
fn split_version(arg: &str) -> (String, Option<String>) {
    match arg.trim().rsplit_once('@') {
        Some((name, v)) if !name.trim().is_empty() && !v.trim().is_empty() => (name.trim().into(), Some(v.trim().into())),
        _ => (arg.trim().into(), None),
    }
}

/// Operações com efeito no sistema, abstraídas para os testes não tocarem no registro nem no UAC.
#[async_trait]
pub trait SystemOps: Send + Sync {
    fn ensure_on_path(&self, dir: &Path) -> Result<bool>;
    /// `dir` já está no PATH.
    fn is_on_path(&self, dir: &Path) -> Result<bool>;
    /// Grava a entrada de um app portátil em Apps & Features (HKCU).
    fn register_portable(&self, rec: &PortableArp) -> Result<()>;
    /// Apaga a entrada `Ulpio_<id>` de Apps & Features (HKCU); ausente não é erro.
    fn unregister_portable(&self, id: &str) -> Result<()>;
    /// Apaga o `NoRemove` das entradas `Ulpio_*` do P2 em Apps & Features (HKCU).
    fn clear_legacy_no_remove(&self) -> usize;
    /// `true` se o processo já roda elevado (aí nenhum helper/UAC é necessário).
    fn is_elevated(&self) -> bool;
    /// `true` se o `winget.exe` existe para o fallback de instaladores não suportados.
    fn winget_available(&self) -> bool;
    /// Versão que `winget --version` informa (`None` se o winget não existe ou não roda).
    fn winget_version(&self) -> Option<String>;
    /// Caminhos dos executáveis dos processos em execução (os que não puderem ser abertos ficam de fora).
    fn running_executables(&self) -> Vec<PathBuf>;
    /// Entradas de Apps & Features (chaves Uninstall de HKLM e HKCU).
    fn installed_apps(&self) -> Vec<ArpEntry>;
    /// Quanto esperar um instalador que já terminou registrar o app (alguns deixam isso para um
    /// processo filho).
    fn registration_wait(&self) -> Duration {
        Duration::from_secs(5)
    }
    /// Frameworks MSIX instalados (fora de `installed_apps`): só para conferir dependências.
    fn msix_frameworks(&self) -> Vec<ArpEntry>;
    /// Executor que instala no próprio processo.
    fn local_executor(&self, paths: &Paths) -> Arc<dyn Executor>;
    async fn start_elevated(&self, root: &Path) -> Result<Arc<dyn Executor>, ElevationError>;
}

pub struct RealSystem;

#[async_trait]
impl SystemOps for RealSystem {
    fn is_on_path(&self, dir: &Path) -> Result<bool> {
        crate::exec::env_path::is_on_path(dir)
    }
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

    fn clear_legacy_no_remove(&self) -> usize {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
        match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(UNINSTALL_KEY, KEY_READ) {
            Ok(base) => crate::exec::arp::clear_legacy_no_remove(&base),
            Err(_) => 0,
        }
    }

    fn is_elevated(&self) -> bool {
        crate::elevate::process_is_elevated()
    }

    fn winget_available(&self) -> bool {
        crate::exec::winget::winget_path().is_some()
    }

    fn winget_version(&self) -> Option<String> {
        crate::exec::winget::version()
    }

    fn running_executables(&self) -> Vec<PathBuf> {
        crate::inuse::running_executables()
    }

    fn installed_apps(&self) -> Vec<ArpEntry> {
        let mut apps = crate::installed::read_all();
        apps.extend(crate::msix::to_entries(crate::msix::read_packages()));
        apps
    }

    fn msix_frameworks(&self) -> Vec<ArpEntry> {
        crate::msix::framework_entries(crate::msix::read_frameworks())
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

/// Situação do `winget.exe` para os jobs de fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WingetAccess {
    /// O `winget.exe` existe.
    Available,
    /// Não existe, mas o App Installer está no catálogo: entra no plano como dependência.
    Bootstrap,
    /// Não existe e não há como instalá-lo.
    Missing,
}

/// Job de instalação do pacote e as `PackageDependencies` do instalador escolhido. Instalador
/// que o Ulpio não sabe rodar cai no fallback pelo winget (escopo do manifest); sem `winget`, ou
/// com ID ou versão que o winget não aceitaria, é erro. O job do winget não traz dependências:
/// o próprio winget as instala. Com `Bootstrap`, o job do winget depende do App Installer.
pub(crate) async fn plan_one(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    pkg: &CatalogPackage,
    winget: WingetAccess,
) -> Result<(InstallJob, Vec<PackageDependency>)> {
    let entry = fetch_version_entry(client, paths, src, pkg).await?;
    let manifest = fetch_manifest(client, paths, src, &entry).await?;
    let chosen = select_installer(&manifest, host_arch(), None)
        .and_then(|inst| Ok((build_job(&manifest, &inst)?, inst.package_dependencies)));
    match chosen {
        Ok(planned) => Ok(planned),
        Err(e) if pkg.tap.is_some() => Err(e.into()),
        Err(e) => match fallback_job(&manifest, &e, WingetMode::Install, manifest.scope) {
            Some(job) if winget != WingetAccess::Missing => match crate::exec::winget::args(&job) {
                Some(_) if winget == WingetAccess::Bootstrap => {
                    let dep = PackageDependency { id: WINGET_PACKAGE_ID.into(), minimum_version: None };
                    Ok((job, vec![dep]))
                }
                Some(_) => Ok((job, Vec::new())),
                None => Err(anyhow!(crate::exec::winget::INVALID_ARGS)),
            },
            Some(_) => Err(anyhow!(crate::exec::winget::not_found_reason(&e.to_string()))),
            None => Err(e.into()),
        },
    }
}

/// Por que um pacote entrou no plano.
enum Requester {
    /// Pedido pelo usuário.
    Root,
    /// Dependência declarada do pacote dado.
    Dependency(String),
    /// O winget (App Installer) para o fallback do pacote dado.
    WingetFor(String),
}

/// Um pacote do plano com as dependências ainda por expandir.
struct Node {
    planned: Planned,
    deps: Vec<PackageDependency>,
    /// Motivo da falha no planejamento (dependência ausente ou que falhou).
    failed: Option<String>,
}

/// `true` se a dependência já está instalada (na versão mínima, quando há uma).
fn dependency_satisfied(installed: &HashMap<String, crate::detect::Detected>, d: &PackageDependency) -> bool {
    let Some(found) = installed.get(&d.id.to_lowercase()) else { return false };
    match (&d.minimum_version, &found.version) {
        (None, _) => true,
        (Some(min), Some(v)) => crate::version::compare(v, min).is_ge(),
        (Some(_), None) => false,
    }
}

/// Planeja os pacotes pedidos (`(nome digitado, pacote)`) e, até [`MAX_DEP_DEPTH`], as
/// dependências deles. Uma dependência já planejada só entra no `after` do dependente; uma já
/// instalada (inclusive como framework MSIX) é ignorada; as demais são planejadas antes do
/// dependente. O pacote cuja dependência não está no catálogo (ou falhou ao planejar) vai para
/// `failures`. `entries` é o inventário já lido pelo comando (`None`: lido aqui, se preciso).
/// `root_line` formata a linha do plano dos pacotes pedidos. Devolve o plano com as
/// dependências primeiro.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn plan_with_dependencies(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    index: &Path,
    sys: &dyn SystemOps,
    ui: &dyn Ui,
    entries: Option<&[ArpEntry]>,
    roots: Vec<(String, CatalogPackage)>,
    root_line: impl Fn(&str, &InstallJob) -> String,
    failures: &mut Vec<(String, String, Option<String>)>,
) -> Result<Vec<Planned>> {
    let winget = if sys.winget_available() {
        WingetAccess::Available
    } else if Catalog::open(index)?.find_winget_by_id(WINGET_PACKAGE_ID)?.is_some() {
        WingetAccess::Bootstrap
    } else {
        WingetAccess::Missing
    };
    let mut nodes: Vec<Node> = Vec::new();
    // IDs (minúsculos) que falharam ao planejar.
    let mut failed: HashSet<String> = HashSet::new();
    let mut own_apps: Option<Vec<ArpEntry>> = None;
    let mut frameworks: Option<Vec<ArpEntry>> = None;
    // (nome digitado, pacote, por que entrou no plano)
    let mut level: Vec<(String, CatalogPackage, Requester)> =
        roots.into_iter().map(|(input, pkg)| (input, pkg, Requester::Root)).collect();
    for depth in 0..=MAX_DEP_DEPTH {
        if level.is_empty() {
            break;
        }
        let results = futures_util::stream::iter(level.iter())
            .map(|(_, pkg, _)| plan_one(client, paths, src, pkg, winget))
            .buffered(MANIFEST_FETCH_LIMIT)
            .collect::<Vec<_>>()
            .await;
        let start = nodes.len();
        for ((input, pkg, parent), r) in level.into_iter().zip(results) {
            match r {
                Ok((job, deps)) => {
                    let mut line = match &parent {
                        Requester::Root => root_line(&input, &job),
                        Requester::WingetFor(p) => tr!("  {} ({}){} [{}] (winget, para o fallback de {p})", "  {} ({}){} [{}] (winget, for the fallback of {p})",
                            job.package_id,
                            job.version,
                            via_winget(&job),
                            if job.elevated { "admin" } else { "user" }
                        ),
                        Requester::Dependency(p) => tr!("  {} ({}){} [{}] (dependência de {p})", "  {} ({}){} [{}] (dependency of {p})",
                            job.package_id,
                            job.version,
                            via_winget(&job),
                            if job.elevated { "admin" } else { "user" }
                        ),
                    };
                    if let Some(tap) = &pkg.tap {
                        line.push_str(&format!(" (tap {tap})"));
                    }
                    let source = pkg.source().to_string();
                    let planned = Planned { input, name: pkg.name.clone(), source, job, line, is_dep: !matches!(parent, Requester::Root) };
                    nodes.push(Node { planned, deps, failed: None });
                }
                Err(e) => {
                    failed.insert(pkg.id.to_lowercase());
                    failures.push((pkg.id, format!("{e:#}"), None));
                }
            }
        }
        level = Vec::new();
        if depth == MAX_DEP_DEPTH {
            // A expansão para aqui: avisa de quem ficou com dependências fora do plano.
            for n in &nodes[start..] {
                let planned = |id: &str| nodes.iter().any(|o| o.planned.job.package_id.eq_ignore_ascii_case(id));
                if n.deps.iter().any(|d| !planned(&d.id)) {
                    ui.line(&tr!("aviso: dependências de {} além de {MAX_DEP_DEPTH} níveis não foram verificadas", "warning: dependencies of {} deeper than {MAX_DEP_DEPTH} levels were not checked",
                        n.planned.job.package_id
                    ));
                }
            }
            break;
        }

        let wanted: Vec<String> = nodes[start..].iter().flat_map(|n| n.deps.iter().map(|d| d.id.clone())).collect();
        if wanted.is_empty() {
            continue;
        }
        let cat = Catalog::open(index)?;
        let apps: &[ArpEntry] = match entries {
            Some(e) => e,
            None => own_apps.get_or_insert_with(|| sys.installed_apps()),
        };
        let mut installed = detect_ids(&cat, apps, &wanted)?;
        // Frameworks MSIX (`Microsoft.UI.Xaml.*`, `Microsoft.VCLibs.*`) só contam aqui, pelo PFN.
        let fw = frameworks.get_or_insert_with(|| sys.msix_frameworks());
        for (k, d) in detect_ids(&cat, fw, &wanted)? {
            installed.entry(k).or_insert(d);
        }
        for i in start..nodes.len() {
            let parent = nodes[i].planned.job.package_id.clone();
            let parent_is_winget = matches!(nodes[i].planned.job.action, JobAction::Winget { .. });
            for d in std::mem::take(&mut nodes[i].deps) {
                let key = d.id.to_lowercase();
                let known = nodes
                    .iter()
                    .map(|n| &n.planned.job.package_id)
                    .chain(level.iter().map(|(_, p, _)| &p.id))
                    .find(|id| id.to_lowercase() == key)
                    .cloned();
                if let Some(id) = known {
                    nodes[i].planned.job.after.push(id);
                } else if failed.contains(&key) {
                    nodes[i].failed.get_or_insert(tr!("dependência {} falhou", "dependency {} failed", d.id));
                } else if !dependency_satisfied(&installed, &d) {
                    // Um pacote do winget só puxa dependências do winget.
                    let dep = if nodes[i].planned.source == WINGET_SOURCE {
                        cat.find_winget_by_id(&d.id)?
                    } else {
                        cat.find_by_id(&d.id)?
                    };
                    match dep {
                        Some(pkg) => {
                            let for_winget = parent_is_winget && pkg.id.eq_ignore_ascii_case(WINGET_PACKAGE_ID);
                            nodes[i].planned.job.after.push(pkg.id.clone());
                            let why = if for_winget {
                                Requester::WingetFor(parent.clone())
                            } else {
                                Requester::Dependency(parent.clone())
                            };
                            level.push((pkg.id.clone(), pkg, why));
                        }
                        None => {
                            nodes[i].failed.get_or_insert(tr!("dependência {} não encontrada no catálogo", "dependency {} not found in the catalog", d.id));
                        }
                    }
                }
            }
        }
    }

    // Quem depende de um pacote que falhou também falha.
    loop {
        let mut changed = false;
        for i in 0..nodes.len() {
            if nodes[i].failed.is_some() {
                continue;
            }
            let bad = nodes[i].planned.job.after.iter().find(|a| {
                let key = a.to_lowercase();
                failed.contains(&key)
                    || nodes.iter().any(|n| n.failed.is_some() && n.planned.job.package_id.to_lowercase() == key)
            });
            if let Some(a) = bad {
                nodes[i].failed = Some(tr!("dependência {a} falhou", "dependency {a} failed"));
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut ok: Vec<Node> = Vec::new();
    for n in nodes {
        match n.failed {
            Some(reason) => failures.push((n.planned.job.package_id, reason, None)),
            None => ok.push(n),
        }
    }
    // Dependência de quem falhou no planejamento não fica órfã no plano.
    while let Some(pos) = ok.iter().position(|n| {
        n.planned.is_dep
            && !ok.iter().any(|o| o.planned.job.after.iter().any(|a| a.eq_ignore_ascii_case(&n.planned.job.package_id)))
    }) {
        ok.remove(pos);
    }
    Ok(dependencies_first(ok.into_iter().map(|n| n.planned).collect()))
}

/// Ordena o plano para cada dependência aparecer antes dos dependentes (ciclos ficam como estão).
fn dependencies_first(planned: Vec<Planned>) -> Vec<Planned> {
    fn visit(i: usize, planned: &[Planned], seen: &mut [bool], order: &mut Vec<usize>) {
        if seen[i] {
            return;
        }
        seen[i] = true;
        for a in &planned[i].job.after {
            if let Some(j) = planned.iter().position(|p| p.job.package_id.eq_ignore_ascii_case(a)) {
                visit(j, planned, seen, order);
            }
        }
        order.push(i);
    }
    let mut seen = vec![false; planned.len()];
    let mut order = Vec::with_capacity(planned.len());
    for i in 0..planned.len() {
        visit(i, &planned, &mut seen, &mut order);
    }
    let mut slots: Vec<Option<Planned>> = planned.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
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
    let names: Vec<String> = args.pkgs.iter().map(|a| split_version(a).0).collect();
    let (own, names): (Vec<_>, Vec<_>) = names.into_iter().partition(|n| is_ulpio(n));
    let mut asked_ulpio = !own.is_empty();
    let (resolved, unresolved) = {
        let cat = Catalog::open(&index)?;
        let res = resolve_all(&cat, &aliases, &names)?;
        settle(res, chooser, &mut aliases)
    };
    let (own, resolved): (Vec<_>, Vec<_>) = resolved.into_iter().partition(|(_, p)| is_ulpio(&p.id));
    asked_ulpio |= !own.is_empty();
    if aliases != aliases_before {
        aliases.save(&paths.aliases_file())?;
    }

    // (nome digitado ou ID, motivo)
    let mut failures: Vec<(String, String, Option<String>)> = Vec::new(); // (nome, motivo, dica)
    for (input, reason) in unresolved {
        failures.push((input, reason, None));
    }
    let versions: HashMap<String, String> =
        args.pkgs.iter().map(|a| split_version(a)).filter_map(|(n, v)| Some((n, v?))).collect();
    let mut db = PackageDb::load(&paths.packages_file())?;
    let mut skipped: Vec<String> = Vec::new();
    if asked_ulpio {
        skipped.push(skipped_line());
    }
    let mut to_plan = Vec::new();
    let mut pins: HashMap<String, (bool, bool)> = HashMap::new();
    let mut adopted = false;
    // O que já está no PC não é instalado de novo: passa a ser gerenciado. E o que está na lista mas
    // foi desinstalado por fora volta.
    let apps = sys.installed_apps();
    {
        let cat = Catalog::open(&index)?;
        let ids: Vec<String> = resolved.iter().map(|(_, p)| p.id.clone()).collect();
        let present = detect_ids(&cat, &apps, &ids)?;
        let certain = detect_ids_certain(&cat, &apps, &ids)?;
        for (input, mut pkg) in resolved {
            let managed = db.get(&pkg.id).is_some();
            if let Some(m) = db.get(&pkg.id).filter(|m| !args.force && !m.source.eq_ignore_ascii_case(pkg.source())) {
                failures.push((
                    pkg.id.clone(),
                    tr!("instalado de {}, mas agora vem de {}", "installed from {}, but it now comes from {}", m.source, pkg.source()),
                    Some(tr!("ulpio install --force {} aceita a troca", "ulpio install --force {} accepts the change", pkg.id)),
                ));
                continue;
            }
            let wanted = versions.get(&input);
            // Adotar o app errado faria o `update` e o `remove` mexerem nele: só com certeza.
            let found = if managed { &present } else { &certain }
                .get(&pkg.id.to_lowercase())
                .filter(|d| !portable_gone(paths, d))
                .cloned()
                .or_else(|| managed.then(|| legacy_portable(paths, &pkg.id)).flatten());
            let Some(found) = found.filter(|_| !args.force) else {
                if let Some(v) = wanted {
                    if *v != pkg.latest_version {
                        // Sem o pin, o próximo `ulpio update` desfaria a escolha.
                        pins.insert(pkg.id.to_lowercase(), (true, false));
                    }
                    pkg.latest_version = v.clone();
                }
                to_plan.push((input, pkg));
                continue;
            };
            if is_winget_portable(&found.entry) {
                skipped.push(format!("{}: {}", pkg.id, winget_portable_reason(&pkg.id)));
                continue;
            }
            let installed = found.version.as_deref();
            if let Some(v) = wanted
                && !installed.is_some_and(|i| crate::version::compare(i, v).is_eq())
            {
                failures.push((
                    pkg.id.clone(),
                    tr!("já instalado na versão {}; remova antes (ulpio remove {}) ou use --force para instalar por cima", "version {} is already installed; remove it first (ulpio remove {}) or use --force to install over it",
                        installed.unwrap_or(ts!("desconhecida", "unknown")),
                        pkg.id
                    ),
                    None,
                ));
            } else if let Some(m) = db.get(&pkg.id).filter(|m| !m.pinned && wanted.is_some_and(|v| *v != pkg.latest_version)) {
                let m = ManagedPackage { pinned: true, auto_pinned: false, ..m.clone() };
                db.upsert(m);
                adopted = true;
                skipped.push(tr!("{}: já instalado; {} nesta versão (ulpio unpin {} solta)", "{}: already installed; {} to this version (ulpio unpin {} releases it)",
                    pkg.id,
                    if args.dry_run { ts!("seria fixado", "would be pinned") } else { ts!("fixado", "pinned") },
                    pkg.id
                ));
            } else if managed {
                skipped.push(tr!("{}: já gerenciado pelo Ulpio", "{}: already managed by Ulpio", pkg.id));
            } else {
                let arp: Vec<&str> = pkg.arp_versions.iter().map(String::as_str).collect();
                let old = wanted.is_none()
                    && installed.is_some_and(|i| crate::version::is_outdated(i, &pkg.latest_version, &arp) == Some(true));
                let auto = crate::autopin::is_known_self_updating(&pkg.id);
                let hold = wanted.is_some_and(|v| *v != pkg.latest_version);
                db.upsert(ManagedPackage {
                    id: pkg.id.clone(),
                    source: pkg.source().into(),
                    alias: (!input.eq_ignore_ascii_case(&pkg.id)).then(|| input.clone()),
                    pinned: auto || hold,
                    auto_pinned: auto && !hold,
                });
                adopted = true;
                skipped.push(tr!("{}: já estava instalado{}; {} gerenciado pelo Ulpio{}", "{}: was already installed{}; {} managed by Ulpio{}",
                    pkg.id,
                    installed.map(|v| format!(" ({v})")).unwrap_or_default(),
                    if args.dry_run { ts!("passaria a ser", "would be") } else { ts!("agora é", "now") },
                    if old { tr!(" (há versão nova: ulpio update {})", " (new version available: ulpio update {})", pkg.id) } else { String::new() },
                ));
            }
        }
    }
    if adopted && !args.dry_run {
        db.save(&paths.packages_file())
            .with_context(|| tr!("não foi possível gravar {}", "could not write {}", paths.packages_file().display()))?;
    }

    let root_line = |input: &str, job: &InstallJob| {
        format!(
            "  {input} → {} ({}){} [{}]{}",
            job.package_id,
            job.version,
            via_winget(job),
            if job.elevated { "admin" } else { "user" },
            if pins.contains_key(&job.package_id.to_lowercase()) { ts!(" (fixado nesta versão)", " (pinned to this version)") } else { "" }
        )
    };
    let planned =
        plan_with_dependencies(&client, paths, src, &index, sys, ui, Some(&apps), to_plan, root_line, &mut failures)
            .await?;

    let opts = RunOptions {
        yes: args.yes,
        dry_run: args.dry_run,
        concurrency: Config::load(&paths.config_file())?.concurrency(),
        ignore_hash: ignore_set(args.ignore_hash.as_deref(), &planned),
        done_verb: ts!("instalados", "installed"),
        hint_command: Some("install"),
        previous: Default::default(),
    };
    let problems = Problems { failures, skipped };
    let hook = SaveToDb {
        db: Mutex::new(db),
        file: paths.packages_file(),
        changed: AtomicBool::new(adopted && !args.dry_run),
        pins,
    };
    let result = pipeline::execute(paths, &client, planned, problems, opts, ui, sys, &hook, started).await;
    if hook.changed.load(Ordering::SeqCst) {
        crate::sync::write_sync(paths, ui);
    }
    result.map(|r| r.code)
}

/// Registra cada pacote instalado em `packages.toml` assim que ele termina.
pub(crate) struct SaveToDb {
    pub db: Mutex<PackageDb>,
    pub file: PathBuf,
    /// Marcado a cada pacote registrado: o comando reescreve a lista sincronizada no fim.
    pub changed: AtomicBool,
    /// ID minúsculo → `(pinned, auto_pinned)`: valores do arquivo do `restore`, que
    /// substituem os do `job.auto_pin` e os já gravados. No `install`, os de `pacote@versão`.
    pub pins: HashMap<String, (bool, bool)>,
}

impl OnInstalled for SaveToDb {
    /// Pacote já gerenciado (uma dependência replanejada) mantém o registro: alias e pins
    /// continuam, salvo os pins da lista do `restore`. Uma dependência que ainda não era
    /// gerenciada não é registrada: frameworks e runtimes não têm entrada em Apps & Features e
    /// apareceriam como "não encontrado" no `list` e no `update`.
    fn installed(&self, p: &Planned, _reboot: bool) -> Result<()> {
        let id = &p.job.package_id;
        let mut db = self.db.lock().unwrap();
        let pins = self.pins.get(&id.to_lowercase()).copied();
        let rec = match db.get(id) {
            Some(m) => {
                let mut m = m.clone();
                if let Some((pinned, auto_pinned)) = pins {
                    (m.pinned, m.auto_pinned) = (pinned, auto_pinned);
                }
                if !p.is_dep {
                    m.source = p.source.clone();
                }
                m
            }
            None if p.is_dep => return Ok(()),
            None => {
                let (pinned, auto_pinned) = pins.unwrap_or((p.job.auto_pin, p.job.auto_pin));
                ManagedPackage {
                    id: id.clone(),
                    source: p.source.clone(),
                    alias: (!p.input.eq_ignore_ascii_case(id)).then(|| p.input.clone()),
                    pinned,
                    auto_pinned,
                }
            }
        };
        db.upsert(rec);
        self.changed.store(true, Ordering::SeqCst);
        db.save(&self.file).with_context(|| tr!("não foi possível gravar {}", "could not write {}", self.file.display()))
    }
}

/// IDs (minúsculos) cujo hash divergente é tolerado neste comando; nunca é persistido.
/// `Some([])` (flag sem valores) vale para os pacotes citados no comando, não para as
/// dependências que entraram sozinhas, nem para os do winget, que confere o hash por conta
/// própria. Um pacote do winget citado pelo nome fica no conjunto: o pipeline avisa que a flag
/// não vale para ele.
pub(crate) fn ignore_set(ignore_hash: Option<&[String]>, planned: &[Planned]) -> HashSet<String> {
    match ignore_hash {
        None => HashSet::new(),
        Some([]) => planned
            .iter()
            .filter(|p| !p.is_dep && !matches!(p.job.action, JobAction::Winget { .. }))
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
