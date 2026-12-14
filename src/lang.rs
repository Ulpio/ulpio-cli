//! Idioma das mensagens: português ou inglês.
//!
//! Cada texto fica no código com o par lado a lado: [`tr!`](crate::tr) formata, [`ts!`](crate::ts) é um texto fixo
//! e [`Text`] serve para constantes. O compilador confere os argumentos das duas versões.

use std::ops::Deref;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Pt,
    En,
}

impl Lang {
    pub fn as_str(self) -> &'static str {
        match self {
            Lang::Pt => "pt",
            Lang::En => "en",
        }
    }

    /// `pt`, `en` e as formas com país (`pt-BR`, `en_US`).
    pub fn parse(s: &str) -> Option<Lang> {
        match s.trim().split(['-', '_']).next()?.to_ascii_lowercase().as_str() {
            "pt" => Some(Lang::Pt),
            "en" => Some(Lang::En),
            _ => None,
        }
    }
}

/// Variável que vale mais que a configuração e o idioma do Windows.
pub const LANG_VAR: &str = "ULPIO_LANG";

/// Português até o `main` escolher: é o idioma em que os testes foram escritos.
static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn current() -> Lang {
    if ENGLISH.load(Ordering::Relaxed) { Lang::En } else { Lang::Pt }
}

pub fn set(lang: Lang) {
    ENGLISH.store(lang == Lang::En, Ordering::Relaxed);
}

/// Idioma em que o Windows mostra a interface ao usuário: português em qualquer variante, ou inglês.
pub fn windows() -> Lang {
    const PORTUGUESE: u16 = 0x16;
    // Os 10 bits baixos do LANGID são o idioma; os outros, o país.
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    if id & 0x3ff == PORTUGUESE { Lang::Pt } else { Lang::En }
}

/// A variável, depois a configuração, depois o Windows. `config` ilegível conta como ausente: quem
/// precisa dela mostra o erro, já num idioma.
pub fn choose(var: Option<&str>, config: &Path, windows: Lang) -> Lang {
    var.and_then(Lang::parse)
        .or_else(|| crate::config::Config::load(config).ok()?.language)
        .unwrap_or(windows)
}

/// Escolhe o idioma deste processo.
pub fn init() {
    let var = std::env::var(LANG_VAR).ok();
    let config = crate::paths::Paths::from_env().map(|p| p.config_file()).unwrap_or_default();
    set(choose(var.as_deref(), &config, windows()));
}

/// Texto constante nos dois idiomas; vira `&str` no idioma atual.
#[derive(Debug, Clone, Copy)]
pub struct Text {
    pt: &'static str,
    en: &'static str,
}

impl Text {
    pub const fn new(pt: &'static str, en: &'static str) -> Text {
        Text { pt, en }
    }

    pub fn get(self) -> &'static str {
        match current() {
            Lang::Pt => self.pt,
            Lang::En => self.en,
        }
    }
}

impl Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        self.get()
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.get())
    }
}

impl From<Text> for String {
    fn from(t: Text) -> String {
        t.get().to_string()
    }
}

/// `format!` com o texto em português e em inglês: `tr!("{n} pacotes", "{n} packages")`.
#[macro_export]
macro_rules! tr {
    ($pt:literal, $en:literal $(, $($arg:tt)*)?) => {
        match $crate::lang::current() {
            $crate::lang::Lang::Pt => format!($pt $(, $($arg)*)?),
            $crate::lang::Lang::En => format!($en $(, $($arg)*)?),
        }
    };
}

/// Texto fixo (`&'static str`) em português e em inglês.
#[macro_export]
macro_rules! ts {
    ($pt:literal, $en:literal $(,)?) => {
        $crate::lang::Text::new($pt, $en).get()
    };
}
