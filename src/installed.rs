//! Inventário dos apps instalados (chaves Uninstall do registro) e normalização de nomes
//! para casar com as tabelas `norm_names2`/`norm_publishers2` do índice do winget.

use crate::ts;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use winreg::RegKey;
use winreg::enums::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
};

use crate::catalog::manifest::Scope;
use crate::exec::arp::UNINSTALL_KEY;

/// Comandos de desinstalação gravados na chave (`QuietUninstallString` e `UninstallString`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallInfo {
    pub quiet: Option<String>,
    pub command: Option<String>,
}

/// Onde a entrada mora: `HKLM` (vista 64 ou 32 bits) ou `HKCU`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArpKey {
    pub machine: bool,
    pub wow32: bool,
    pub key_name: String,
}

/// Uma entrada de Apps & Features.
#[derive(Debug, Clone)]
pub struct ArpEntry {
    pub key_name: String,
    pub display_name: String,
    pub display_version: Option<String>,
    pub publisher: Option<String>,
    pub install_location: Option<PathBuf>,
    pub display_icon: Option<PathBuf>,
    pub scope: Scope,
    /// Id do pacote, quando a entrada foi gravada pelo Ulpio (apps portáteis).
    pub ulpio_id: Option<String>,
    /// Instalação do Windows Installer (valor `WindowsInstaller` = 1): o update só usa MSI/WiX.
    pub msi: bool,
    /// Entrada lida da vista de 32 bits do HKLM (`WOW6432Node`).
    pub wow32: bool,
    /// PackageFamilyName (com a caixa do Windows) quando a entrada é um pacote MSIX.
    pub msix: Option<String>,
    pub uninstall: UninstallInfo,
}

impl ArpEntry {
    pub fn key(&self) -> ArpKey {
        ArpKey {
            machine: self.scope == Scope::Machine,
            wow32: self.wow32,
            key_name: self.key_name.clone(),
        }
    }
}

fn str_value(k: &RegKey, name: &str) -> Option<String> {
    let v: String = k.get_value(name).ok()?;
    let v = v.trim();
    if v.is_empty() { None } else { Some(v.to_string()) }
}

/// `"C:\x\app.exe",0` -> `C:\x\app.exe` (sem aspas e sem o sufixo `,<n>`).
fn parse_icon(raw: &str) -> PathBuf {
    let mut s = raw.trim();
    if let Some((head, tail)) = s.rsplit_once(',')
        && tail.trim().parse::<i32>().is_ok()
    {
        s = head.trim();
    }
    PathBuf::from(s.trim_matches('"'))
}

fn uninstall_info(k: &RegKey) -> UninstallInfo {
    UninstallInfo {
        quiet: str_value(k, "QuietUninstallString"),
        command: str_value(k, "UninstallString"),
    }
}

/// Abre `Uninstall\<key_name>` para leitura, na hive e vista indicadas por `k`.
pub fn open_uninstall_key(k: &ArpKey) -> std::io::Result<RegKey> {
    if k.key_name.trim().is_empty() || k.key_name.contains(['\\', '/']) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            ts!("nome de chave inválido", "invalid key name"),
        ));
    }
    let (hive, view) = match (k.machine, k.wow32) {
        (true, true) => (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (true, false) => (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (false, _) => (HKEY_CURRENT_USER, 0),
    };
    RegKey::predef(hive)
        .open_subkey_with_flags(format!(r"{UNINSTALL_KEY}\{}", k.key_name), KEY_READ | view)
}

/// Comandos de desinstalação atuais da chave; `None` se ela não existe mais.
pub fn read_uninstall_info(k: &ArpKey) -> Option<UninstallInfo> {
    open_uninstall_key(k).ok().map(|r| uninstall_info(&r))
}

/// Lê as subchaves de `base`, ignorando componentes de sistema, patches e entradas sem nome.
pub fn read_entries(base: &RegKey, scope: Scope, wow32: bool) -> Vec<ArpEntry> {
    let mut out = Vec::new();
    for name in base.enum_keys().flatten() {
        let Ok(k) = base.open_subkey_with_flags(&name, KEY_READ) else {
            continue;
        };
        let Some(display_name) = str_value(&k, "DisplayName") else {
            continue;
        };
        if k.get_value::<u32, _>("SystemComponent").ok() == Some(1) {
            continue;
        }
        if k.get_value::<String, _>("ParentKeyName").is_ok() {
            continue;
        }
        out.push(ArpEntry {
            key_name: name,
            display_name,
            display_version: str_value(&k, "DisplayVersion"),
            publisher: str_value(&k, "Publisher"),
            install_location: str_value(&k, "InstallLocation").map(|s| PathBuf::from(s.trim_matches('"'))),
            display_icon: str_value(&k, "DisplayIcon").map(|s| parse_icon(&s)),
            scope,
            ulpio_id: str_value(&k, "UlpioPackageId"),
            msi: k.get_value::<u32, _>("WindowsInstaller").ok() == Some(1),
            wow32,
            msix: None,
            uninstall: uninstall_info(&k),
        });
    }
    out
}

/// Todas as entradas visíveis: HKLM (vistas 64 e 32 bits, `Machine`) e HKCU (`User`).
pub fn read_all() -> Vec<ArpEntry> {
    let mut out = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        if let Ok(k) = hklm.open_subkey_with_flags(UNINSTALL_KEY, KEY_READ | view) {
            out.extend(read_entries(&k, Scope::Machine, view == KEY_WOW64_32KEY));
        }
    }
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(k) = hkcu.open_subkey_with_flags(UNINSTALL_KEY, KEY_READ) {
        out.extend(read_entries(&k, Scope::User, false));
    }
    out
}

const ARCH_TOKENS: &[&str] = &[
    "x64", "x86", "amd64", "arm64", "64-bit", "32-bit", "x86_64", "win64", "win32",
];
const LEGAL_SUFFIXES: &[&str] = &[
    "inc", "corporation", "corp", "llc", "ltd", "limited", "gmbh", "co", "company", "sa", "srl",
];

/// Grupos de escopo: `Visual Studio Code (User)` deve casar com `visualstudiocode`.
const SCOPE_GROUPS: &[&str] = &["user", "machine", "all users", "per-user", "per user"];

fn is_arch(tok: &str) -> bool {
    ARCH_TOKENS.contains(&tok)
}

/// `en-US`, `pt-BR`: 2-3 letras, hífen, 2-4 letras/dígitos.
fn is_locale(tok: &str) -> bool {
    let Some((a, b)) = tok.split_once('-') else {
        return false;
    };
    (2..=3).contains(&a.len())
        && a.chars().all(|c| c.is_ascii_alphabetic())
        && (2..=4).contains(&b.len())
        && b.chars().all(|c| c.is_ascii_alphanumeric())
}

/// `1.2.3`, `v2.1`, `go1.27.4`, `1.330.1-44697`: prefixo opcional de letras, depois dígitos e
/// pontos (com ao menos um ponto) e, opcional, `-` ou `+` com o número do build.
fn is_version(tok: &str) -> bool {
    let tok = match tok.split_once(['-', '+']) {
        Some((v, build)) if !build.is_empty() && build.bytes().all(|b| b.is_ascii_digit()) => v,
        _ => tok,
    };
    let rest = tok.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    rest.starts_with(|c: char| c.is_ascii_digit())
        && rest.contains('.')
        && rest.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Remove os grupos `( ... )` que contêm só arquitetura/locale ou só o escopo (`(User)`).
fn strip_noise_groups(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(open) = rest.find('(') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find(')') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let inner = &after[..close];
        let toks: Vec<&str> = inner.split_whitespace().collect();
        let noise = (!toks.is_empty() && toks.iter().all(|t| is_arch(t) || is_locale(t)))
            || SCOPE_GROUPS.contains(&toks.join(" ").as_str());
        if !noise {
            out.push_str(&rest[open..open + 1 + close + 1]);
        }
        out.push(' ');
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

fn tokens(s: &str) -> Vec<String> {
    let lower = s.to_lowercase();
    strip_noise_groups(&lower)
        .split_whitespace()
        .filter(|t| !is_arch(t) && !is_version(t))
        .map(str::to_string)
        .collect()
}

fn alnum(toks: &[String]) -> String {
    toks.iter().flat_map(|t| t.chars()).filter(|c| c.is_alphanumeric()).collect()
}

pub fn normalize_name(s: &str) -> String {
    alnum(&tokens(s))
}

pub fn normalize_publisher(s: &str) -> String {
    let mut toks = tokens(s);
    // Tira os sufixos jurídicos do fim ("Foo Co., Ltd."), sem esvaziar o nome.
    while toks.len() > 1 {
        let last: String = toks[toks.len() - 1].chars().filter(|c| c.is_alphanumeric()).collect();
        if LEGAL_SUFFIXES.contains(&last.as_str()) {
            toks.pop();
        } else {
            break;
        }
    }
    alnum(&toks)
}
