//! `ulpio restore`: instala os pacotes de uma lista exportada e aplica os pins do arquivo.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::commands::install::{MANIFEST_FETCH_LIMIT, SaveToDb, SystemOps, http_client, ignore_set, plan_one};
use crate::commands::pipeline::{self, Planned, Problems, RunOptions, via_winget};
use crate::config::Config;
use crate::detect::detect_ids;
use crate::paths::Paths;
use crate::state::{ManagedPackage, PackageDb};
use crate::sync::{ExportFile, parse};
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
    let resp = client.get(url).send().await.with_context(|| format!("erro ao baixar a lista: {url}"))?;
    if !resp.status().is_success() {
        bail!("erro ao baixar a lista: HTTP {}", resp.status().as_u16());
    }
    if resp.content_length().is_some_and(|n| n > MAX_LIST_BYTES as u64) {
        bail!("a lista é grande demais (limite de {} KiB)", MAX_LIST_BYTES / 1024);
    }
    let mut body: Vec<u8> = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.context("erro ao baixar a lista")?);
        if body.len() > MAX_LIST_BYTES {
            bail!("a lista é grande demais (limite de {} KiB)", MAX_LIST_BYTES / 1024);
        }
    }
    String::from_utf8(body).context("a lista não é um texto UTF-8 válido")
}

/// Cliente só para baixar a lista: recusa redirecionamentos que saiam de https.
fn list_client() -> Result<reqwest::Client> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.url().scheme() != "https" {
            attempt.error("redirecionamento para um endereço que não é https")
        } else if attempt.previous().len() >= 10 {
            attempt.error("redirecionamentos demais")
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
        Some(s) if has_scheme(s, "http://") => bail!("só aceito URLs https"),
        Some(s) if has_scheme(s, "https://") => fetch_list(&list_client()?, s).await?,
        Some(s) => std::fs::read_to_string(s).with_context(|| format!("não foi possível ler {s}"))?,
        None => {
            let Some(p) = Config::load(&paths.config_file())?.sync_path else {
                bail!("informe o arquivo ou configure ulpio config sync-path <caminho>");
            };
            std::fs::read_to_string(&p).with_context(|| format!("não foi possível ler {}", p.display()))?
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
            ui.line(&format!("erro: {e:#}"));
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
    {
        let cat = Catalog::open(&index)?;
        let mut seen: HashSet<String> = HashSet::new();
        let entries: Vec<_> = list.packages.iter().filter(|p| seen.insert(p.id.to_lowercase())).collect();
        let wanted: Vec<String> = entries.iter().map(|p| p.id.clone()).collect();
        let installed = detect_ids(&cat, &sys.installed_apps(), &wanted)?;
        for p in entries {
            pins.insert(p.id.to_lowercase(), (p.pinned, p.auto_pinned));
            let is_installed = installed.contains_key(&p.id.to_lowercase());
            if let (Some(m), true) = (db.get(&p.id), is_installed) {
                if (m.pinned, m.auto_pinned) != (p.pinned, p.auto_pinned) {
                    let mut m = m.clone();
                    (m.pinned, m.auto_pinned) = (p.pinned, p.auto_pinned);
                    db.upsert(m);
                    adopted = true;
                    skipped.push(format!("{}: já gerenciado; pins aplicados da lista", p.id));
                } else {
                    skipped.push(format!("{}: já gerenciado pelo Ulpio", p.id));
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
                skipped.push(format!("{}: já instalado; adicionado à lista", p.id));
            } else {
                match cat.find_by_id(&p.id)? {
                    Some(pkg) => to_plan.push(pkg),
                    None => failures.push((p.id.clone(), "não existe mais no catálogo".into(), None)),
                }
            }
        }
    }
    if adopted && !args.dry_run {
        db.save(&paths.packages_file())
            .with_context(|| format!("não foi possível gravar {}", paths.packages_file().display()))?;
    }

    let winget = sys.winget_available();
    let results = futures_util::stream::iter(to_plan.iter())
        .map(|pkg| plan_one(&client, paths, src, pkg, winget))
        .buffered(MANIFEST_FETCH_LIMIT)
        .collect::<Vec<_>>()
        .await;
    let mut planned: Vec<Planned> = Vec::new();
    for (pkg, r) in to_plan.into_iter().zip(results) {
        match r {
            Ok((job, has_deps)) => {
                if has_deps {
                    ui.line(&format!(
                        "aviso: {} declara dependências que o Ulpio ainda não instala automaticamente",
                        job.package_id
                    ));
                }
                let line = format!(
                    "  {} ({}){} [{}]",
                    job.package_id,
                    job.version,
                    via_winget(&job),
                    if job.elevated { "admin" } else { "user" }
                );
                planned.push(Planned { input: pkg.id.clone(), name: pkg.name.clone(), job, line });
            }
            Err(e) => failures.push((pkg.id, format!("{e:#}"), None)),
        }
    }

    let opts = RunOptions {
        yes: args.yes,
        dry_run: args.dry_run,
        ignore_hash: ignore_set(args.ignore_hash.as_deref(), &planned),
        done_verb: "instalados",
        hint_command: "restore",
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
    result
}
