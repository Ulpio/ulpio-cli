//! Execução de jobs: local (`LocalExecutor`) ou por um helper elevado (`ElevatedExecutor`).
//!
//! O helper é o próprio `ulpio.exe` aberto com `runas` (um único UAC por operação) e fala
//! com o processo pai por um named pipe com nome aleatório, em linhas JSON:
//! `Request { job_id, work }` (instalação ou desinstalação) → `Response { job_id, outcome }`.
//! As respostas podem chegar fora de ordem; o cliente as casa pelo `job_id`.

use crate::{tr, ts};
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Com::{COINIT, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessId, INFINITE, OpenProcessToken, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{PCWSTR, w};

use crate::exec::uninstall::{KNOWN_UNINSTALL_SWITCHES, UninstallAction, UninstallJob, is_guid, run_uninstall};
use crate::exec::{InstallOutcome, run_job};
use crate::paths::Paths;
use crate::select::{InstallJob, JobAction};

const PIPE_PREFIX: &str = r"\\.\pipe\ulpio-";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(120);
const EXIT_POLL: Duration = Duration::from_millis(250);
/// `SECURITY_SQOS_PRESENT` é somado pelo tokio; o servidor só pode identificar o cliente,
/// nunca personificá-lo (o cliente aqui é o processo elevado).
const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
const FILE_SHARE_READ: u32 = 0x0000_0001;
pub const CHANGED_AFTER_DOWNLOAD: crate::lang::Text = crate::lang::Text::new(
    "arquivo alterado após download",
    "file changed after the download",
);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Request {
    pub job_id: u64,
    pub work: Work,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Work {
    Install { job: InstallJob, file: PathBuf, verify_hash: bool },
    Uninstall(UninstallJob),
}

pub const INVALID_UNINSTALL: crate::lang::Text = crate::lang::Text::new(
    "requisição de desinstalação inválida para o helper elevado",
    "invalid uninstall request for the elevated helper",
);
pub const INVALID_INSTALL: crate::lang::Text = crate::lang::Text::new(
    "requisição de instalação inválida para o helper elevado",
    "invalid install request for the elevated helper",
);

/// MSIX é por usuário: nunca no helper. Um job do winget só passa com ID e versão válidos
/// (a linha de comando é montada pelo `exec::winget`, nunca vem do pipe).
fn install_allowed(job: &InstallJob) -> bool {
    match &job.action {
        JobAction::Msix { .. } => false,
        JobAction::Winget { .. } => crate::exec::winget::args(job).is_some(),
        JobAction::Run { .. } | JobAction::Portable { .. } => true,
    }
}

/// O helper nunca executa uma linha de comando vinda do pipe: só desinstala por chave
/// de `HKLM` (a localização é relida no registro) ou por MSI com ProductCode em formato GUID.
fn uninstall_allowed(job: &UninstallJob) -> bool {
    match &job.action {
        // MSIX é por usuário: roda no processo normal, nunca no helper.
        UninstallAction::Portable | UninstallAction::Msix { .. } => false,
        UninstallAction::Msi { product_code } => is_guid(product_code),
        UninstallAction::Quiet { key } => key.machine && !key.key_name.trim().is_empty(),
        UninstallAction::Command { key, switches } => {
            key.machine && !key.key_name.trim().is_empty() && KNOWN_UNINSTALL_SWITCHES.contains(&switches.as_str())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Response {
    pub job_id: u64,
    pub outcome: InstallOutcome,
}

/// Mostrado antes de abrir o UAC, que pode aparecer só piscando na barra de tarefas.
pub const WAITING_UAC: crate::lang::Text = crate::lang::Text::new(
    ":: aguardando a permissão de administrador na janela do Windows...",
    ":: waiting for administrator permission in the Windows prompt...",
);
/// Mostrado uma vez no resumo quando o UAC foi recusado.
pub const ELEVATION_HINT: crate::lang::Text = crate::lang::Text::new(
    "dica: rode o mesmo comando de novo e aceite a janela do Windows para fazer o que faltou",
    "tip: run the same command again and accept the Windows prompt to do what is left",
);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ElevationError {
    /// O usuário recusou o UAC ou a janela expirou sem resposta.
    #[error("{}", crate::ts!("permissão de administrador negada", "administrator permission denied"))]
    Denied,
    #[error("{msg}: {0}", msg = crate::ts!("falha ao iniciar o helper elevado", "could not start the elevated helper"))]
    Failed(String),
    #[error("{}", crate::ts!("o helper elevado não conectou em 120 s", "the elevated helper did not connect within 120 s"))]
    Timeout,
}

#[async_trait]
pub trait Executor: Send + Sync {
    async fn execute(&self, job: InstallJob, file: PathBuf, verify_hash: bool) -> InstallOutcome;
    async fn uninstall(&self, job: UninstallJob) -> InstallOutcome;
}

/// Executa no próprio processo via `run_job` (em `spawn_blocking`). É também o executor
/// usado dentro do helper elevado.
pub struct LocalExecutor {
    paths: Paths,
}

impl LocalExecutor {
    pub fn new(paths: Paths) -> LocalExecutor {
        LocalExecutor { paths }
    }
}

#[async_trait]
impl Executor for LocalExecutor {
    async fn execute(&self, job: InstallJob, file: PathBuf, verify_hash: bool) -> InstallOutcome {
        let paths = self.paths.clone();
        tokio::task::spawn_blocking(move || execute_blocking(&paths, &job, &file, verify_hash))
            .await
            .unwrap_or_else(|e| InstallOutcome::Failed { code: None, reason: tr!("falha interna na instalação: {e}", "internal failure during the installation: {e}") })
    }

    async fn uninstall(&self, job: UninstallJob) -> InstallOutcome {
        let paths = self.paths.clone();
        tokio::task::spawn_blocking(move || run_uninstall(&paths, &job))
            .await
            .unwrap_or_else(|e| InstallOutcome::Failed { code: None, reason: tr!("falha interna na desinstalação: {e}", "internal failure during the uninstallation: {e}") })
    }
}

/// Se `verify_hash`, abre o arquivo negando escrita/remoção a outros processos, recalcula
/// o SHA256 e mantém o handle aberto até o fim da instalação (fecha a janela entre
/// verificar e executar). Jobs do winget não têm arquivo: o winget confere o próprio download.
fn execute_blocking(paths: &Paths, job: &InstallJob, file: &Path, verify_hash: bool) -> InstallOutcome {
    let verify_hash = verify_hash && !matches!(job.action, JobAction::Winget { .. });
    let _lock = if verify_hash {
        let mut f = match std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(file) {
            Ok(f) => f,
            Err(e) => {
                return InstallOutcome::Failed {
                    code: None,
                    reason: tr!("não foi possível abrir o arquivo baixado: {e}", "could not open the downloaded file: {e}"),
                };
            }
        };
        match sha256_reader(&mut f) {
            Ok(h) if h == job.sha256 => Some(f),
            Ok(_) => return InstallOutcome::Failed { code: None, reason: CHANGED_AFTER_DOWNLOAD.into() },
            Err(e) => {
                return InstallOutcome::Failed {
                    code: None,
                    reason: tr!("não foi possível verificar o arquivo baixado: {e}", "could not verify the downloaded file: {e}"),
                };
            }
        }
    } else {
        None
    };
    run_job(paths, job, file)
}

fn sha256_reader(r: &mut impl Read) -> std::io::Result<[u8; 32]> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

#[derive(Default)]
struct Pending {
    closed: bool,
    waiting: HashMap<u64, oneshot::Sender<InstallOutcome>>,
}

/// Fecha o canal: cada job pendente recebe erro (sender descartado) e novos jobs falham.
fn close_all(p: &Mutex<Pending>) {
    let mut g = p.lock().unwrap_or_else(|e| e.into_inner());
    g.closed = true;
    g.waiting.clear();
}

/// Cliente do helper elevado. Uma tarefa escreve as requisições; outra lê as respostas e
/// acorda quem espera aquele `job_id`. Ao ser descartado, fecha a conexão (o helper sai).
pub struct ElevatedExecutor {
    next_id: AtomicU64,
    pending: Arc<Mutex<Pending>>,
    out: mpsc::UnboundedSender<String>,
    tasks: [JoinHandle<()>; 2],
}

impl ElevatedExecutor {
    /// Monta o cliente sobre um stream já conectado. Exige runtime tokio ativo.
    pub fn from_stream<S>(stream: S) -> ElevatedExecutor
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (rd, mut wr) = tokio::io::split(stream);
        let pending = Arc::new(Mutex::new(Pending::default()));
        let (out, mut out_rx) = mpsc::unbounded_channel::<String>();

        let p = pending.clone();
        let writer = tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                if wr.write_all(line.as_bytes()).await.is_err() || wr.flush().await.is_err() {
                    break;
                }
            }
            close_all(&p);
        });

        let p = pending.clone();
        let reader = tokio::spawn(async move {
            let mut lines = BufReader::new(rd).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(resp) = serde_json::from_str::<Response>(&line) else { continue };
                let tx = p.lock().unwrap_or_else(|e| e.into_inner()).waiting.remove(&resp.job_id);
                if let Some(tx) = tx {
                    let _ = tx.send(resp.outcome);
                }
            }
            close_all(&p);
        });

        ElevatedExecutor { next_id: AtomicU64::new(1), pending, out, tasks: [writer, reader] }
    }
}

impl Drop for ElevatedExecutor {
    fn drop(&mut self) {
        for t in &self.tasks {
            t.abort();
        }
    }
}

fn lost(reason: &str) -> InstallOutcome {
    InstallOutcome::Failed { code: None, reason: reason.into() }
}

#[async_trait]
impl Executor for ElevatedExecutor {
    async fn execute(&self, job: InstallJob, file: PathBuf, verify_hash: bool) -> InstallOutcome {
        let job_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.send(job_id, Work::Install { job, file, verify_hash }).await
    }

    async fn uninstall(&self, job: UninstallJob) -> InstallOutcome {
        let job_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.send(job_id, Work::Uninstall(job)).await
    }
}

impl ElevatedExecutor {
    async fn send(&self, job_id: u64, work: Work) -> InstallOutcome {
        let mut line = match serde_json::to_string(&Request { job_id, work }) {
            Ok(l) => l,
            Err(e) => return lost(&tr!("falha ao serializar o job: {e}", "could not serialize the job: {e}")),
        };
        line.push('\n');
        let (tx, rx) = oneshot::channel();
        {
            let mut g = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if g.closed {
                return lost(ts!("o helper elevado não está mais disponível", "the elevated helper is no longer available"));
            }
            g.waiting.insert(job_id, tx);
        }
        if self.out.send(line).is_err() {
            self.pending.lock().unwrap_or_else(|e| e.into_inner()).waiting.remove(&job_id);
            return lost(ts!("o helper elevado não está mais disponível", "the elevated helper is no longer available"));
        }
        rx.await.unwrap_or_else(|_| lost(ts!("conexão com o helper elevado perdida", "lost the connection to the elevated helper")))
    }
}

/// Laço do helper: lê requisições, executa cada uma concorrentemente e responde pelo
/// `job_id`. Termina quando o stream fecha, depois de esperar os jobs em andamento.
pub async fn serve_requests<S>(stream: S, executor: Arc<dyn Executor>) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Send + 'static,
{
    let (rd, mut wr) = tokio::io::split(stream);
    let (tx, mut rx) = mpsc::unbounded_channel::<Response>();
    let writer = tokio::spawn(async move {
        while let Some(resp) = rx.recv().await {
            let Ok(mut line) = serde_json::to_string(&resp) else { continue };
            line.push('\n');
            if wr.write_all(line.as_bytes()).await.is_err() || wr.flush().await.is_err() {
                break;
            }
        }
    });

    let mut running = JoinSet::new();
    let mut lines = BufReader::new(rd).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(req) = serde_json::from_str::<Request>(&line) else { continue };
        let (exec, tx) = (executor.clone(), tx.clone());
        running.spawn(async move {
            let Request { job_id, work } = req;
            // Supervisão: um pânico no executor ainda gera resposta.
            let inner = tokio::spawn(async move {
                match work {
                    Work::Install { job, file, verify_hash } if install_allowed(&job) => {
                        exec.execute(job, file, verify_hash).await
                    }
                    Work::Install { .. } => InstallOutcome::Failed { code: None, reason: INVALID_INSTALL.into() },
                    Work::Uninstall(job) if uninstall_allowed(&job) => exec.uninstall(job).await,
                    Work::Uninstall(_) => InstallOutcome::Failed { code: None, reason: INVALID_UNINSTALL.into() },
                }
            });
            let outcome = inner.await.unwrap_or_else(|e| InstallOutcome::Failed {
                code: None,
                reason: tr!("falha interna no helper elevado: {e}", "internal failure in the elevated helper: {e}"),
            });
            let _ = tx.send(Response { job_id, outcome });
        });
        while running.try_join_next().is_some() {}
    }
    while running.join_next().await.is_some() {}
    drop(tx);
    let _ = writer.await;
    Ok(())
}

/// Raiz de dados repassada ao helper: precisa ser absoluta e existir como diretório.
pub fn validate_root(root: &Path) -> anyhow::Result<()> {
    if !root.is_absolute() {
        bail!(tr!("raiz de dados não é um caminho absoluto: {}", "the data root is not an absolute path: {}", root.display()));
    }
    if !root.is_dir() {
        bail!(tr!("raiz de dados não existe: {}", "the data root does not exist: {}", root.display()));
    }
    Ok(())
}

/// Ponto de entrada do subcomando oculto `__elevated --pipe <nome> --root <dir>`.
/// `root` vem do processo pai porque o processo elevado não herda o ambiente dele
/// (`ULPIO_HOME`) e, com elevação por outra conta, nem o mesmo `%LOCALAPPDATA%`.
pub async fn run_elevated_helper(pipe_name: &str, root: PathBuf) -> anyhow::Result<()> {
    if !pipe_name.starts_with(PIPE_PREFIX) {
        bail!(tr!("nome de pipe inválido", "invalid pipe name"));
    }
    validate_root(&root)?;
    let client = ClientOptions::new()
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(pipe_name)
        .context(ts!("não foi possível conectar ao pipe do ulpio", "could not connect to the ulpio pipe"))?;
    let mut server_pid = 0u32;
    unsafe { GetNamedPipeServerProcessId(HANDLE(client.as_raw_handle()), &mut server_pid) }
        .context(ts!("não foi possível identificar o servidor do pipe", "could not identify the pipe server"))?;
    let parent = parent_pid()?;
    if server_pid != parent {
        bail!(tr!("o servidor do pipe não é o processo pai; encerrando sem executar nada", "the pipe server is not the parent process; exiting without running anything"));
    }
    serve_requests(client, Arc::new(LocalExecutor::new(Paths::with_root(root)))).await
}

struct OwnedHandle(HANDLE);

// SAFETY: o handle é de processo/snapshot do kernel, válido em qualquer thread; só é
// fechado uma vez, no Drop.
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn parent_pid() -> anyhow::Result<u32> {
    let me = std::process::id();
    let snap = OwnedHandle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?);
    let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    unsafe { Process32FirstW(snap.0, &mut e) }?;
    loop {
        if e.th32ProcessID == me {
            return Ok(e.th32ParentProcessID);
        }
        if unsafe { Process32NextW(snap.0, &mut e) }.is_err() {
            bail!(tr!("processo pai não encontrado", "parent process not found"));
        }
    }
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Abre `exe params` com o verbo `runas` (bloqueia enquanto o UAC está na tela).
fn launch_runas(exe: &Path, params: &str) -> Result<OwnedHandle, ElevationError> {
    let file = wide(exe.as_os_str());
    let params = wide(std::ffi::OsStr::new(params));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    let com = unsafe { CoInitializeEx(None, COINIT(COINIT_APARTMENTTHREADED.0 | COINIT_DISABLE_OLE1DDE.0)) };
    let r = unsafe { ShellExecuteExW(&mut info) };
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
    match r {
        Ok(()) if !info.hProcess.is_invalid() => Ok(OwnedHandle(info.hProcess)),
        Ok(()) => Err(ElevationError::Failed(ts!("o processo elevado não foi criado", "the elevated process was not created").into())),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Err(ElevationError::Denied),
        Err(e) => Err(ElevationError::Failed(e.message())),
    }
}

/// Roda `exe params` elevado (um UAC só para ele) e espera: devolve o código de saída.
/// Para instaladores que exigem administrador mas vieram como `user` no catálogo (erro 740).
pub(crate) fn run_runas_and_wait(exe: &Path, params: &str) -> Result<u32, ElevationError> {
    let proc = launch_runas(exe, params)?;
    unsafe { WaitForSingleObject(proc.0, INFINITE) };
    let mut code = 0u32;
    unsafe { GetExitCodeProcess(proc.0, &mut code) }.map_err(|e| ElevationError::Failed(e.message()))?;
    Ok(code)
}

/// Cita um argumento segundo as regras de `CommandLineToArgvW` (as mesmas do parser de
/// argumentos do Rust): barras invertidas antes de `"` e no fim são dobradas.
pub fn quote_arg(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// Parâmetros da linha de comando do helper elevado.
pub fn helper_params(pipe_name: &str, root: &Path) -> Result<String, ElevationError> {
    validate_root(root).map_err(|e| ElevationError::Failed(e.to_string()))?;
    let root = root
        .to_str()
        .ok_or_else(|| ElevationError::Failed(ts!("raiz de dados com caracteres não Unicode", "the data root has non-Unicode characters").into()))?;
    Ok(format!("__elevated --pipe {} --root {} --lang {}", quote_arg(pipe_name), quote_arg(root), crate::lang::current().as_str()))
}

/// `true` se o token do processo atual está elevado; qualquer erro conta como não elevado.
pub fn process_is_elevated() -> bool {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let token = OwnedHandle(token);
    let mut elevation = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    };
    ok.is_ok() && elevation.TokenIsElevated != 0
}

/// Cria o pipe, abre o helper elevado (um UAC) e espera ele conectar. `root` é a raiz de
/// dados do Ulpio (`Paths::root`), repassada ao helper.
pub async fn start_elevated(root: &Path) -> Result<ElevatedExecutor, ElevationError> {
    let fail = |m: String| ElevationError::Failed(m);
    let name = format!("{PIPE_PREFIX}{}", uuid::Uuid::new_v4());
    let params = helper_params(&name, root)?; // valida a raiz antes de criar o pipe
    // Primeira e única instância: ninguém mais consegue criar um servidor com esse nome.
    let server = ServerOptions::new()
        .first_pipe_instance(true)
        .max_instances(1)
        .reject_remote_clients(true)
        .create(&name)
        .map_err(|e| fail(tr!("não foi possível criar o pipe: {e}", "could not create the pipe: {e}")))?;
    let exe = std::env::current_exe().map_err(|e| fail(tr!("executável atual desconhecido: {e}", "unknown current executable: {e}")))?;
    let proc = tokio::task::spawn_blocking(move || launch_runas(&exe, &params))
        .await
        .map_err(|e| fail(tr!("falha interna: {e}", "internal failure: {e}")))??;
    let child_pid = unsafe { GetProcessId(proc.0) };

    {
        let connect = server.connect();
        tokio::pin!(connect);
        let deadline = tokio::time::sleep(CONNECT_TIMEOUT);
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                biased;
                r = &mut connect => {
                    r.map_err(|e| fail(tr!("falha na conexão do pipe: {e}", "pipe connection failed: {e}")))?;
                    break;
                }
                _ = &mut deadline => return Err(ElevationError::Timeout),
                _ = tokio::time::sleep(EXIT_POLL) => {
                    if unsafe { WaitForSingleObject(proc.0, 0) } == WAIT_OBJECT_0 {
                        return Err(fail(ts!("o helper elevado encerrou antes de conectar", "the elevated helper exited before connecting").into()));
                    }
                }
            }
        }
    }

    // Quem conectou tem de ser o processo que acabamos de abrir.
    let mut client_pid = 0u32;
    unsafe { GetNamedPipeClientProcessId(HANDLE(server.as_raw_handle()), &mut client_pid) }
        .map_err(|e| fail(tr!("não foi possível identificar o cliente do pipe: {e}", "could not identify the pipe client: {e}")))?;
    if child_pid == 0 || client_pid != child_pid {
        return Err(fail(ts!("um processo inesperado conectou ao pipe", "an unexpected process connected to the pipe").into()));
    }
    Ok(ElevatedExecutor::from_stream(server))
}
