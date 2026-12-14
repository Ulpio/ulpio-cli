//! Ctrl-C durante a instalação. O primeiro Ctrl-C não mata o ulpio no meio: nenhuma instalação
//! nova começa, os downloads param, as instalações em andamento terminam e o estado é gravado
//! (as que terminaram ficam na lista). O segundo sai na hora. Fora da fase de instalação
//! (resolução, perguntas, catálogo), o primeiro Ctrl-C já sai, como sempre.
//!
//! Os instaladores rodam com `CREATE_NO_WINDOW` (console próprio): o Ctrl-C não chega neles.

use crate::tr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::watch;

/// Código de saída quando o usuário interrompe (convenção de shells: 128 + SIGINT).
pub const EXIT_INTERRUPTED: i32 = 130;

static SENDER: OnceLock<watch::Sender<bool>> = OnceLock::new();
static ARMED: AtomicBool = AtomicBool::new(false);

fn sender() -> &'static watch::Sender<bool> {
    SENDER.get_or_init(|| watch::channel(false).0)
}

/// Recebe `true` no primeiro Ctrl-C durante a instalação.
pub fn subscribe() -> watch::Receiver<bool> {
    sender().subscribe()
}

/// O usuário pediu para cancelar nesta execução.
pub fn requested() -> bool {
    *sender().borrow()
}

/// Enquanto vivo, o primeiro Ctrl-C cancela em vez de sair.
pub struct Armed(());

pub fn arm() -> Armed {
    ARMED.store(true, Ordering::SeqCst);
    Armed(())
}

impl Drop for Armed {
    fn drop(&mut self) {
        ARMED.store(false, Ordering::SeqCst);
    }
}

/// Fica ouvindo o Ctrl-C (rode numa tarefa do runtime, nos comandos que instalam).
pub async fn handle_ctrl_c() {
    let mut requested = false;
    while tokio::signal::ctrl_c().await.is_ok() {
        if requested || !ARMED.load(Ordering::SeqCst) {
            eprintln!();
            std::process::exit(EXIT_INTERRUPTED);
        }
        requested = true;
        eprintln!("{}", tr!("\n:: cancelando: nenhuma instalação nova será iniciada; aguardando as que estão em andamento \
             (Ctrl-C de novo para sair já)", "\n:: cancelling: no new installation will start; waiting for the ones in progress \
             (Ctrl-C again to quit now)"
        ));
        sender().send_replace(true);
    }
}
