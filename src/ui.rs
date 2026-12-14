//! Saída no terminal. Toda a saída do `install` passa pelo trait `Ui`; os testes usam uma
//! implementação em memória.

use crate::{tr, ts};
use std::collections::HashMap;
use std::io::{BufRead, IsTerminal, Write};
use std::sync::Mutex;

use indicatif::{MultiProgress, ProgressBar, ProgressStyle};

use crate::download::DownloadEvent;
use crate::scheduler::{JobResult, ProgressSink};

/// `n` com as palavras no plural ou, para 1, no singular: "2 pacotes gerenciados", "1 pacote
/// gerenciado". Só serve para palavras cujo plural é a letra `s`.
pub fn count(n: usize, plural: &str) -> String {
    if n != 1 {
        return format!("{n} {plural}");
    }
    let one: Vec<&str> = plural.split(' ').map(|w| w.strip_suffix('s').unwrap_or(w)).collect();
    format!("1 {}", one.join(" "))
}

/// Linha do plano: "2 pacotes, 1 exige admin (1 UAC)".
pub fn plan_total(packages: usize, admin: usize, already_elevated: bool) -> String {
    let uac = if admin > 0 && !already_elevated { " (1 UAC)" } else { "" };
    let verb = if admin == 1 { ts!("exige", "needs") } else { ts!("exigem", "need") };
    format!(":: {}, {admin} {verb} admin{uac}", count(packages, ts!("pacotes", "packages")))
}

pub trait Ui: ProgressSink {
    /// Imprime uma linha.
    fn line(&self, s: &str);
    /// Pergunta `[S/n]`; vazio ou "s"/"sim"/"y" confirma.
    fn confirm(&self, prompt: &str) -> bool;
    /// Pergunta `[s/N]`; só "s"/"sim"/"y" confirma; vazio ou fim de entrada é não.
    fn confirm_default_no(&self, prompt: &str) -> bool;
    /// `true` se a entrada e a saída são um terminal (dá para fazer perguntas).
    fn interactive(&self) -> bool;
    /// Anuncia quantos pacotes serão instalados (para "Instalando k/N").
    fn begin_installs(&self, total: usize);
    /// Encerra as barras de progresso.
    fn finish(&self);
}

#[derive(Default)]
struct Totals {
    per_pkg: HashMap<String, (u64, Option<u64>)>,
    started: usize,
    total: usize,
}

pub struct RealUi {
    mp: MultiProgress,
    out: Mutex<Box<dyn Write + Send>>,
    download: ProgressBar,
    install: ProgressBar,
    totals: Mutex<Totals>,
}

impl Default for RealUi {
    fn default() -> Self {
        Self::new()
    }
}

impl RealUi {
    pub fn new() -> RealUi {
        RealUi::with_parts(MultiProgress::new(), Box::new(std::io::stdout()))
    }

    /// Permite injetar o alvo de desenho e o destino das linhas (stdout), para os testes.
    pub fn with_parts(mp: MultiProgress, out: Box<dyn Write + Send>) -> RealUi {
        let download = mp.add(ProgressBar::hidden());
        download.set_style(
            ProgressStyle::with_template(":: Download [{bar:30}] {bytes}/{total_bytes} {bytes_per_sec}")
                .unwrap_or_else(|_| ProgressStyle::default_bar())
                .progress_chars("=> "),
        );
        let install = mp.add(ProgressBar::hidden());
        install.set_style(ProgressStyle::with_template(":: {msg}").unwrap_or_else(|_| ProgressStyle::default_bar()));
        RealUi { mp, out: Mutex::new(out), download, install, totals: Mutex::new(Totals::default()) }
    }
}

impl ProgressSink for RealUi {
    fn download(&self, ev: &DownloadEvent) {
        let mut t = self.totals.lock().unwrap();
        match ev {
            DownloadEvent::Progress { package_id, bytes, total } => {
                t.per_pkg.insert(package_id.clone(), (*bytes, *total));
            }
            DownloadEvent::Done { package_id, .. } | DownloadEvent::Failed { package_id, .. } => {
                if let Some(e) = t.per_pkg.get_mut(package_id)
                    && let Some(total) = e.1
                {
                    e.0 = total;
                }
                return;
            }
        }
        let pos: u64 = t.per_pkg.values().map(|(b, _)| *b).sum();
        let len: u64 = t.per_pkg.values().map(|(b, tot)| tot.unwrap_or(*b)).sum();
        drop(t);
        if self.download.is_hidden() {
            self.download.set_draw_target(indicatif::ProgressDrawTarget::stderr());
        }
        self.download.set_length(len.max(pos));
        self.download.set_position(pos);
    }

    fn install_started(&self, id: &str) {
        let mut t = self.totals.lock().unwrap();
        t.started += 1;
        let msg = tr!("Instalando {}/{}: {id}", "Installing {}/{}: {id}", t.started, t.total);
        drop(t);
        if self.install.is_hidden() {
            self.install.set_draw_target(indicatif::ProgressDrawTarget::stderr());
        }
        self.install.set_message(msg);
    }

    fn install_finished(&self, _: &JobResult) {}
}

impl Ui for RealUi {
    fn line(&self, s: &str) {
        // Sempre em stdout (plano, falhas e resumo sobrevivem a redirecionamento). O
        // `MultiProgress` desenha em stderr e fica oculto fora de um terminal; `suspend`
        // evita que a linha atropele as barras quando há terminal.
        self.mp.suspend(|| {
            let mut out = self.out.lock().unwrap();
            let _ = writeln!(out, "{s}");
            let _ = out.flush();
        });
    }

    fn confirm(&self, prompt: &str) -> bool {
        self.mp.suspend(|| {
            print!("{prompt} ");
            let _ = std::io::stdout().flush();
            let mut buf = String::new();
            let n = match std::io::stdin().lock().read_line(&mut buf) {
                Ok(n) => n,
                Err(_) => return false,
            };
            if n == 0 {
                println!();
                println!("{}", tr!("entrada encerrada; use -y para confirmar automaticamente", "end of input; use -y to confirm automatically"));
            }
            answer_is_yes(n, &buf)
        })
    }

    fn confirm_default_no(&self, prompt: &str) -> bool {
        self.mp.suspend(|| {
            print!("{prompt} ");
            let _ = std::io::stdout().flush();
            let mut buf = String::new();
            match std::io::stdin().lock().read_line(&mut buf) {
                Ok(n) if n > 0 => answer_is_explicit_yes(&buf),
                _ => {
                    println!();
                    false
                }
            }
        })
    }

    fn interactive(&self) -> bool {
        // Com a saída num arquivo ou pipe, ninguém vê a pergunta.
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
    }

    fn begin_installs(&self, total: usize) {
        self.totals.lock().unwrap().total = total;
    }

    fn finish(&self) {
        self.download.finish_and_clear();
        self.install.finish_and_clear();
    }
}

/// Interpreta a resposta de `[S/n]`: linha vazia confirma; fim de entrada (`bytes_read == 0`) não.
pub fn answer_is_yes(bytes_read: usize, line: &str) -> bool {
    bytes_read > 0 && matches!(line.trim().to_lowercase().as_str(), "" | "s" | "sim" | "y" | "yes")
}

/// Interpreta a resposta de `[s/N]`: só "s"/"sim"/"y"/"yes" confirma.
pub fn answer_is_explicit_yes(line: &str) -> bool {
    matches!(line.trim().to_lowercase().as_str(), "s" | "sim" | "y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use indicatif::ProgressDrawTarget;
    use std::sync::Arc;

    #[test]
    fn answers() {
        for (n, l, want) in [
            (1, "
", true),
            (2, "s
", true),
            (2, "S
", true),
            (4, "sim
", true),
            (2, "n
", false),
            (4, "não
", false),
            (0, "", false), // EOF
        ] {
            assert_eq!(answer_is_yes(n, l), want, "{l:?}");
        }
    }

    #[test]
    fn explicit_answers() {
        for (l, want) in [("
", false), ("", false), ("s
", true), ("SIM
", true), ("y
", true), ("n
", false)] {
            assert_eq!(answer_is_explicit_yes(l), want, "{l:?}");
        }
    }

    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl Write for Capture {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn lines_reach_stdout_even_when_progress_is_hidden() {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let mp = MultiProgress::with_draw_target(ProgressDrawTarget::hidden());
        assert!(mp.is_hidden());
        let ui = RealUi::with_parts(mp, Box::new(Capture(buf.clone())));
        ui.line(":: 1 pacotes");
        ui.line("  ! X: falhou");
        let text = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
        assert_eq!(text, ":: 1 pacotes
  ! X: falhou
");
    }
}
