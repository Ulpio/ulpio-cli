//! Downloader paralelo com verificação SHA256. Um arquivo com hash divergente
//! nunca fica no caminho final: o stream vai para `.part` e só é renomeado se o hash bater
//! (ou se o ID estiver em `ignore_hash`).

use crate::{tr, ts};
use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{Semaphore, mpsc};

use crate::paths::{Paths, safe_segment};
use crate::select::{InstallJob, JobAction};

const CHANNEL_CAPACITY: usize = 256;
const PROGRESS_BYTES: u64 = 64 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub concurrency: usize,
    /// IDs de pacote em minúsculas cujo hash divergente é tolerado.
    pub ignore_hash: HashSet<String>,
}

impl Default for DownloadOptions {
    fn default() -> Self {
        DownloadOptions { concurrency: crate::config::DEFAULT_DOWNLOADS, ignore_hash: HashSet::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadFailure {
    Network(String),
    HashMismatch { expected: String, actual: String },
    /// Id, versão ou extensão do catálogo não pode virar segmento de caminho.
    InvalidPath(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    Progress { package_id: String, bytes: u64, total: Option<u64> },
    Done { package_id: String, path: PathBuf, hash_ignored: bool },
    Failed { package_id: String, reason: DownloadFailure },
}

/// Downloads em andamento.
pub struct Downloads {
    pub events: mpsc::Receiver<DownloadEvent>,
    finished: mpsc::Receiver<()>,
}

impl Downloads {
    /// Separa os eventos da espera: o segundo só recebe `None` quando todas as tarefas terminaram,
    /// inclusive de apagar o `.part` dos downloads cancelados.
    pub fn split(self) -> (mpsc::Receiver<DownloadEvent>, mpsc::Receiver<()>) {
        (self.events, self.finished)
    }
}

/// Inicia os downloads; exige um runtime tokio ativo. Cada job termina com exatamente
/// um evento `Done` ou `Failed`; o canal fecha quando todos terminam. Jobs do winget não
/// baixam nada (o winget baixa por conta própria): saem com `Done` e caminho vazio.
pub fn spawn_downloads(
    client: reqwest::Client,
    paths: &Paths,
    jobs: Vec<InstallJob>,
    opts: DownloadOptions,
) -> Downloads {
    let (tx, events) = mpsc::channel(CHANNEL_CAPACITY);
    // Ninguém envia nada: o canal fecha quando a última tarefa solta o `alive`.
    let (alive, finished) = mpsc::channel(1);
    let sem = Arc::new(Semaphore::new(opts.concurrency.max(1)));
    let ignore = Arc::new(opts.ignore_hash);
    let cache = paths.download_cache();
    for job in jobs {
        let (tx, sem, client, ignore, cache) =
            (tx.clone(), sem.clone(), client.clone(), ignore.clone(), cache.clone());
        let alive = alive.clone();
        tokio::spawn(async move {
            let _alive = alive;
            let id = job.package_id.clone();
            if matches!(job.action, JobAction::Winget { .. }) {
                let _ = tx.send(DownloadEvent::Done { package_id: id, path: PathBuf::new(), hash_ignored: false }).await;
                return;
            }
            let ignored = ignore.contains(&id.to_lowercase());
            let tx2 = tx.clone();
            // Supervisão: um pânico na tarefa interna ainda gera o evento terminal.
            let inner = tokio::spawn(async move {
                match sem.acquire_owned().await {
                    // Ninguém mais escuta (Ctrl-C): não começa o download.
                    Ok(_) if tx2.is_closed() => Err(DownloadFailure::Network(ts!("cancelado", "cancelled").into())),
                    Ok(_permit) => run_job(&client, &cache, &job, ignored, &tx2).await,
                    Err(e) => Err(DownloadFailure::Network(tr!("Falha interna: {e}", "Internal failure: {e}"))),
                }
            });
            let result = match inner.await {
                Ok(r) => r,
                Err(e) => Err(DownloadFailure::Network(tr!("Falha interna na tarefa de download: {e}", "Internal failure in the download task: {e}"))),
            };
            let ev = match result {
                Ok((path, hash_ignored)) => DownloadEvent::Done { package_id: id, path, hash_ignored },
                Err(reason) => DownloadEvent::Failed { package_id: id, reason },
            };
            let _ = tx.send(ev).await;
        });
    }
    Downloads { events, finished }
}

async fn run_job(
    client: &reqwest::Client,
    cache: &Path,
    job: &InstallJob,
    ignored: bool,
    tx: &mpsc::Sender<DownloadEvent>,
) -> Result<(PathBuf, bool), DownloadFailure> {
    let inv = |e: anyhow::Error| DownloadFailure::InvalidPath(e.to_string());
    let id = safe_segment(&job.package_id).map_err(inv)?;
    let version = safe_segment(&job.version).map_err(inv)?;
    let ext = safe_segment(&job.file_ext).map_err(inv)?;
    let dir = cache.join(id).join(version);
    let final_path = dir.join(format!("installer.{ext}"));
    let mut part_name: OsString = final_path.clone().into_os_string();
    part_name.push(".part");
    let part_path = PathBuf::from(part_name);

    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| DownloadFailure::Network(tr!("Falha ao criar diretório de cache: {e}", "Could not create the cache folder: {e}")))?;

    // Cache: só confia se o hash bate; caso contrário apaga e baixa de novo.
    if final_path.exists() {
        match hash_file(&final_path).await {
            Ok(h) if h == job.sha256 => return Ok((final_path, false)),
            _ => {
                let _ = tokio::fs::remove_file(&final_path).await;
            }
        }
    }

    let mut last_err = DownloadFailure::Network(ts!("Falha desconhecida", "Unknown failure").into());
    for delay in [None].into_iter().chain(crate::net::RETRY_DELAYS.map(Some)) {
        if let Some(d) = delay {
            tokio::select! {
                _ = tokio::time::sleep(d) => {}
                _ = tx.closed() => {}
            }
        }
        let _ = tokio::fs::remove_file(&part_path).await;
        if tx.is_closed() {
            return Err(DownloadFailure::Network(ts!("cancelado", "cancelled").into()));
        }
        // Ctrl-C: larga o download na hora, mesmo com o servidor parado.
        let fetched = tokio::select! {
            r = fetch_to_part(client, job, &part_path, tx) => r,
            _ = tx.closed() => Err(Fetch::fatal(ts!("cancelado", "cancelled"))),
        };
        match fetched {
            Ok(actual) => {
                let mismatch = actual != job.sha256;
                if mismatch && !ignored {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err(DownloadFailure::HashMismatch {
                        expected: hex::encode(job.sha256),
                        actual: hex::encode(actual),
                    });
                }
                if let Err(e) = tokio::fs::rename(&part_path, &final_path).await {
                    let _ = tokio::fs::remove_file(&part_path).await;
                    return Err(DownloadFailure::Network(tr!("Falha ao finalizar o arquivo: {e}", "Could not finish the file: {e}")));
                }
                return Ok((final_path, mismatch));
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&part_path).await;
                last_err = DownloadFailure::Network(e.reason);
                if !e.retry {
                    break;
                }
            }
        }
    }
    Err(last_err)
}

/// Falha de uma tentativa de download; `retry`: pode ser passageira.
struct Fetch {
    reason: String,
    retry: bool,
}

impl Fetch {
    fn fatal(reason: impl Into<String>) -> Fetch {
        Fetch { reason: reason.into(), retry: false }
    }
}

async fn fetch_to_part(
    client: &reqwest::Client,
    job: &InstallJob,
    part: &Path,
    tx: &mpsc::Sender<DownloadEvent>,
) -> Result<[u8; 32], Fetch> {
    let net = |e: reqwest::Error| Fetch {
        retry: crate::net::transient(&e),
        reason: crate::net::explain(&e, &job.url).to_string(),
    };
    let resp = client.get(&job.url).send().await.map_err(net)?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Fetch {
            reason: tr!("O servidor respondeu com HTTP {}", "The server answered with HTTP {}", status.as_u16()),
            retry: crate::net::transient_status(status),
        });
    }
    let total = resp.content_length();
    let mut file = tokio::fs::File::create(part)
        .await
        .map_err(|e| Fetch::fatal(tr!("Falha ao criar arquivo temporário: {e}", "Could not create a temporary file: {e}")))?;
    let mut hasher = Sha256::new();
    let mut stream = resp.bytes_stream();
    let (mut bytes, mut reported, mut last) = (0u64, 0u64, Instant::now());
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(net)?;
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| Fetch::fatal(tr!("Falha ao gravar o arquivo: {e}", "Could not write the file: {e}")))?;
        bytes += chunk.len() as u64;
        if bytes - reported >= PROGRESS_BYTES || last.elapsed() >= PROGRESS_INTERVAL {
            reported = bytes;
            last = Instant::now();
            let _ = tx
                .send(DownloadEvent::Progress { package_id: job.package_id.clone(), bytes, total })
                .await;
        }
    }
    file.flush().await.map_err(|e| Fetch::fatal(tr!("Falha ao gravar o arquivo: {e}", "Could not write the file: {e}")))?;
    drop(file);
    if bytes != reported {
        let _ = tx.send(DownloadEvent::Progress { package_id: job.package_id.clone(), bytes, total }).await;
    }
    Ok(hasher.finalize().into())
}

async fn hash_file(path: &Path) -> std::io::Result<[u8; 32]> {
    let mut f = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}
