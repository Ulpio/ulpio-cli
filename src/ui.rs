//! Saída no terminal. Toda a saída do `install` passa pelo trait `Ui`; os testes usam uma
//! implementação em memória.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::Mutex;

use indicatif::{MultiProgress, ProgressBar, ProgressStyle};

use crate::download::DownloadEvent;
use crate::scheduler::{JobResult, ProgressSink};

pub trait Ui: ProgressSink {
    /// Imprime uma linha.
    fn line(&self, s: &str);
    /// Pergunta `[S/n]`; vazio ou "s"/"sim"/"y" confirma.
    fn confirm(&self, prompt: &str) -> bool;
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
        let mp = MultiProgress::new();
        let download = mp.add(ProgressBar::hidden());
        download.set_style(
            ProgressStyle::with_template(":: Download [{bar:30}] {bytes}/{total_bytes} {bytes_per_sec}")
                .unwrap_or_else(|_| ProgressStyle::default_bar())
                .progress_chars("=> "),
        );
        let install = mp.add(ProgressBar::hidden());
        install.set_style(ProgressStyle::with_template(":: {msg}").unwrap_or_else(|_| ProgressStyle::default_bar()));
        RealUi { mp, download, install, totals: Mutex::new(Totals::default()) }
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
                if let Some(e) = t.per_pkg.get_mut(package_id) {
                    if let Some(total) = e.1 {
                        e.0 = total;
                    }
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
        let msg = format!("Instalando {}/{}: {id}", t.started, t.total);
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
        let _ = self.mp.println(s);
    }

    fn confirm(&self, prompt: &str) -> bool {
        self.mp.suspend(|| {
            print!("{prompt} ");
            let _ = std::io::stdout().flush();
            let mut buf = String::new();
            if std::io::stdin().lock().read_line(&mut buf).is_err() {
                return false;
            }
            matches!(buf.trim().to_lowercase().as_str(), "" | "s" | "sim" | "y" | "yes")
        })
    }

    fn begin_installs(&self, total: usize) {
        self.totals.lock().unwrap().total = total;
    }

    fn finish(&self) {
        self.download.finish_and_clear();
        self.install.finish_and_clear();
    }
}
