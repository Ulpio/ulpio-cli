//! `ulpio restore`: instala os pacotes de uma lista exportada e aplica os pins do arquivo.

use crate::{tr, ts};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, WINGET_SOURCE, ensure_index};
use crate::commands::install::{SaveToDb, SystemOps, http_client, ignore_set, plan_with_dependencies};
use crate::commands::pipeline::{self, Problems, RunOptions, via_winget};
use crate::config::Config;
use crate::detect::{detect_ids, is_winget_portable, winget_portable_reason};
use crate::paths::Paths;
use crate::state::{ManagedPackage, PackageDb};
use crate::sync::{ExportFile, parse};
use crate::selfupdate::{is_ulpio, skipped_line};
use crate::ui::Ui;

/// Tamanho máximo aceito para a lista baixada.
pub const MAX_LIST_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, clap::Args)]
pub struct RestoreArgs {
    /// Arquivo ou URL (https) da lista; sem valor, usa o sync-path
    pub source: Option<String>,
    /// Não pede confirmação
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Mostra o plano e sai sem baixar nada nem gravar a lista
    #[arg(long)]
    pub dry_run: bool,
    /// Tolera hash divergente: sem valores, vale para todos os pacotes do comando
    #[arg(long, num_args = 0.., value_name = "IDS")]
    pub ignore_hash: Option<Vec<String>>,
}

pub async fn fetch_list(client: &reqwest::Client, url: &str) -> Result<String> {
    let resp = crate::net::retry(|| client.get(url).send())
        .await
        .with_context(|| tr!("erro ao baixar a lista: {url}", "error downloading the list: {url}"))?;
    if !resp.status().is_success() {
        bail!(tr!("erro ao baixar a lista: HTTP {}", "error downloading the list: HTTP {}", resp.status().as_u16()));
    }
    if resp.content_length().is_some_and(|n| n > MAX_LIST_BYTES as u64) {
        bail!(tr!("a lista é grande demais (limite de {} KiB)", "the list is too large (limit: {} KiB)", MAX_LIST_BYTES / 1024));
    }
    let mut body: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.context(ts!("erro ao baixar a lista", "error downloading the list"))?);
        if body.len() > MAX_LIST_BYTES {
            bail!(tr!("a lista é grande demais (limite de {} KiB)", "the list is too large (limit: {} KiB)", MAX_LIST_BYTES / 1024));
        }
    }
    crate::sync::decode_text(body)
}

/// Cliente só para baixar a lista: recusa redirecionamentos que saiam de https.
pub(crate) fn list_client() -> Result<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.url().scheme() != "https" {
            attempt.error(ts!("redirecionamento para um endereço que não é https", "redirect to an address that is not https"))
        } else if attempt.previous().len() >= 10 {
            attempt.error(ts!("redirecionamentos demais", "too many redirects"))
        } else {
            attempt.follow()
        }
    });
    Ok(reqwest::Client::builder()
        .user_agent(concat!("ulpio/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(60))
        .redirect(policy)
        .build()?)
}

fn has_scheme(s: &str, scheme: &str) -> bool {
    s.get(..scheme.len()).is_some_and(|p| p.eq_ignore_ascii_case(scheme))
}

async fn load_list(paths: &Paths, source: Option<&str>) -> Result<ExportFile> {
    let text = match source {
        Some(s) if has_scheme(s, "http://") => bail!(tr!("só aceito URLs https", "only https URLs are accepted")),
        Some(s) if has_scheme(s, "https://") => fetch_list(&list_client()?, s).await?,
        Some(s) => crate::sync::read_list_file(std::path::Path::new(s))?,
        None => {
            let Some(p) = Config::load(&paths.config_file())?.sync_path else {
                bail!(tr!("informe o arquivo ou configure ulpio config sync-path <caminho>", "give a file or set ulpio config sync-path <path>"));
            };
            crate::sync::read_list_file(&p)?
        }
    };
    parse(&text)
}

pub async fn restore(
    paths: &Paths,
    src: &CatalogSource,
    args: RestoreArgs,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
) -> Result<i32> {
    let started = Instant::now();
    paths.ensure_dirs()?;
    let client = http_client()?;

    // Tudo que pode falhar na origem acontece antes de instalar qualquer coisa.
    let list = match load_list(paths, args.source.as_deref()).await {
        Ok(l) => l,
        Err(e) => {
            ui.line(&tr!("erro: {e:#}", "error: {e:#}"));
            return Ok(1);
        }
    };

    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let mut db = PackageDb::load(&paths.packages_file())?;
    let mut skipped: Vec<String> = Vec::new();
    let mut failures: Vec<(String, String, Option<String>)> = Vec::new();
    let mut pins: HashMap<String, (bool, bool)> = HashMap::new();
    let mut adopted = false;
    let mut to_plan = Vec::new();
    // Inventário lido uma vez: serve à adoção e às dependências.
    let apps = sys.installed_apps();
    {
        let cat = Catalog::open(&index)?;
        let mut seen: HashSet<String> = HashSet::new();
        let entries: Vec<_> = list.packages.iter().filter(|p| seen.insert(p.id.to_lowercase())).collect();
        let wanted: Vec<String> = entries.iter().map(|p| p.id.clone()).collect();
        let installed = detect_ids(&cat, &apps, &wanted)?;
        for p in entries {
            if is_ulpio(&p.id) {
                skipped.push(skipped_line());
                continue;
            }
            pins.insert(p.id.to_lowercase(), (p.pinned, p.auto_pinned));
            if let Some(d) = installed.get(&p.id.to_lowercase()).filter(|d| is_winget_portable(&d.entry)) {
                skipped.push(format!("{}: {}", p.id, winget_portable_reason(&d.id)));
                continue;
            }
            let is_installed = installed.contains_key(&p.id.to_lowercase());
            if let (Some(m), true) = (db.get(&p.id), is_installed) {
                if (m.pinned, m.auto_pinned) != (p.pinned, p.auto_pinned) {
                    let mut m = m.clone();
                    (m.pinned, m.auto_pinned) = (p.pinned, p.auto_pinned);
                    db.upsert(m);
                    adopted = true;
                    skipped.push(tr!("{}: já gerenciado; pins aplicados da lista", "{}: already managed; pins applied from the list", p.id));
                } else {
                    skipped.push(tr!("{}: já gerenciado pelo Ulpio", "{}: already managed by Ulpio", p.id));
                }
            } else if is_installed {
                db.upsert(ManagedPackage {
                    id: p.id.clone(),
                    source: p.source.clone(),
                    alias: None,
                    pinned: p.pinned,
                    auto_pinned: p.auto_pinned,
                });
                adopted = true;
                skipped.push(tr!("{}: já instalado; adicionado à lista", "{}: already installed; added to the list", p.id));
            } else {
                match cat.find_by_id(&p.id)? {
                    Some(pkg) if !pkg.source().eq_ignore_ascii_case(&p.source) => failures.push((
                        p.id.clone(),
                        tr!("a lista pede o de {}, mas aqui ele vem de {}", "the list wants the one from {}, but here it comes from {}", p.source, pkg.source()),
                        Some(tr!("ulpio install --force {} aceita a troca", "ulpio install --force {} accepts the change", p.id)),
                    )),
                    Some(pkg) => to_plan.push(pkg),
                    None if p.source != WINGET_SOURCE => failures.push((
                        p.id.clone(),
                        tr!("vem da tap {}, que não está adicionada", "comes from the tap {}, which is not added", p.source),
                        Some(format!("ulpio tap add {}", p.source)),
                    )),
                    None => failures.push((p.id.clone(), ts!("não existe mais no catálogo", "is no longer in the catalog").into(), None)),
                }
            }
        }
    }
    if adopted && !args.dry_run {
        db.save(&paths.packages_file())
            .with_context(|| tr!("não foi possível gravar {}", "could not write {}", paths.packages_file().display()))?;
    }

    let roots = to_plan.into_iter().map(|pkg| (pkg.id.clone(), pkg)).collect();
    let root_line = |_: &str, job: &crate::select::InstallJob| {
        format!(
            "  {} ({}){} [{}]",
            job.package_id,
            job.version,
            via_winget(job),
            if job.elevated { "admin" } else { "user" }
        )
    };
    let planned = plan_with_dependencies(&client, paths, src, &index, sys, ui, Some(&apps), roots, root_line, &mut failures)
        .await?;

    let opts = RunOptions {
        yes: args.yes,
        dry_run: args.dry_run,
        concurrency: Config::load(&paths.config_file())?.concurrency(),
        ignore_hash: ignore_set(args.ignore_hash.as_deref(), &planned),
        done_verb: ts!("instalados", "installed"),
        hint_command: Some("restore"),
        previous: Default::default(),
    };
    let hook = SaveToDb {
        db: Mutex::new(db),
        file: paths.packages_file(),
        changed: AtomicBool::new(false),
        pins,
    };
    let result =
        pipeline::execute(paths, &client, planned, Problems { failures, skipped }, opts, ui, sys, &hook, started)
            .await;
    if !args.dry_run && (adopted || hook.changed.load(Ordering::SeqCst)) {
        crate::sync::write_sync(paths, ui);
    }
    result.map(|r| r.code)
}
