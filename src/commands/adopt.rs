//! `ulpio adopt`: passa a gerenciar programas que já estão no PC, sem instalar nada.
//! `ulpio forget`: o inverso; tira da lista sem desinstalar.

use std::collections::HashSet;

use anyhow::{Context, Result};
use futures_util::StreamExt;

use crate::autopin::{is_known_self_updating, should_auto_pin};
use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::catalog::manifest::Scope;
use crate::commands::install::{MANIFEST_FETCH_LIMIT, SystemOps, http_client};
use crate::commands::update::{UNKNOWN_VERSION, latest_manifest};
use crate::config::Config;
use crate::detect::{Detected, detect_all, portable_gone};
use crate::paths::Paths;
use crate::resolve::{Chooser, resolve_all, settle};
use crate::select::{Tech, host_arch, select_installer_for};
use crate::selfupdate::{is_ulpio, skipped_line};
use crate::state::{AliasDb, ManagedPackage, PackageDb};
use crate::ui::{Ui, count};

#[derive(Debug, Clone, clap::Args)]
pub struct AdoptArgs {
    /// Pacotes (ID, moniker, nome ou alias); sem nenhum, todos os programas do PC que o catálogo conhece
    #[arg(value_name = "PKGS")]
    pub pkgs: Vec<String>,
    /// Não pede confirmação
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Mostra o que passaria a ser gerenciado, sem gravar nada
    #[arg(long)]
    pub dry_run: bool,
}

/// Partes do Windows e bibliotecas que outros programas instalam (VC++, runtimes do .NET, WebView2):
/// ninguém as escolheu, e em outro PC elas vêm como dependência. Só entram se forem citadas.
pub fn is_component(id: &str) -> bool {
    const EXACT: [&str; 10] = [
        "microsoft.appinstaller",
        "microsoft.edge",
        "microsoft.edgewebview2runtime",
        "microsoft.gameinput",
        "microsoft.onedrive",
        "microsoft.vstor",
        "microsoft.windowsinstallationassistant",
        "microsoft.xnaredist",
        "creativetechnology.openal",
        "nvidia.physx",
    ];
    const FAMILIES: [&str; 8] = [
        "microsoft.dotnet.aspnetcore.",
        "microsoft.dotnet.desktopruntime.",
        "microsoft.dotnet.hostingbundle.",
        "microsoft.dotnet.runtime.",
        "microsoft.ui.xaml.",
        "microsoft.vclibs.",
        "microsoft.vcredist.",
        "microsoft.windowsappruntime.",
    ];
    let id = id.to_lowercase();
    EXACT.contains(&id.as_str()) || FAMILIES.iter().any(|f| id.starts_with(f))
}

struct Candidate {
    pkg: CatalogPackage,
    found: Detected,
    alias: Option<String>,
}

pub async fn adopt(
    paths: &Paths,
    src: &CatalogSource,
    args: AdoptArgs,
    chooser: &dyn Chooser,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
) -> Result<i32> {
    paths.ensure_dirs()?;
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let file = paths.packages_file();
    let mut db = PackageDb::load(&file)?;
    let cfg_file = paths.config_file();
    let mut cfg = Config::load(&cfg_file)?;

    let mut failures: Vec<(String, String)> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut components = 0;
    {
        let cat = Catalog::open(&index)?;
        // Só o que tem um dono certo no catálogo; os portáteis do winget e os apps de taps ficam de fora.
        let mut present = detect_all(&cat, &sys.installed_apps())?;
        present.retain(|_, d| !portable_gone(paths, d));
        if args.pkgs.is_empty() {
            let mut all: Vec<Detected> = present.into_values().collect();
            all.sort_by_key(|d| d.id.to_lowercase());
            for found in all {
                match cat.find_by_id(&found.id)? {
                    Some(pkg) if pkg.tap.is_none() && db.get(&pkg.id).is_none() && !is_ulpio(&pkg.id) => {
                        if is_component(&pkg.id) {
                            components += 1;
                            continue;
                        }
                        candidates.push(Candidate { pkg, found, alias: None });
                    }
                    _ => {}
                }
            }
        } else {
            let (own, names): (Vec<String>, Vec<String>) = args.pkgs.iter().cloned().partition(|n| is_ulpio(n));
            if !own.is_empty() {
                skipped.push(skipped_line());
            }
            let mut aliases = AliasDb::load(&paths.aliases_file())?;
            let before = aliases.clone();
            let (resolved, unresolved) = settle(resolve_all(&cat, &aliases, &names)?, chooser, &mut aliases);
            if aliases != before && !args.dry_run {
                aliases.save(&paths.aliases_file())?;
            }
            failures.extend(unresolved);
            for (input, pkg) in resolved {
                if db.get(&pkg.id).is_some() {
                    skipped.push(format!("{}: já gerenciado pelo Ulpio", pkg.id));
                } else if let Some(found) = present.remove(&pkg.id.to_lowercase()).filter(|_| pkg.tap.is_none()) {
                    let alias = (!input.eq_ignore_ascii_case(&pkg.id)).then_some(input);
                    candidates.push(Candidate { pkg, found, alias });
                } else {
                    let why = "não foi reconhecido entre os programas que o Ulpio pode gerenciar neste PC";
                    failures.push((pkg.id, why.into()));
                }
            }
        }
    }

    // Quem se atualiza sozinho entra fixado, como no `install`. Sem o manifest, vale a lista conhecida.
    let auto: Vec<bool> = futures_util::stream::iter(candidates.iter())
        .map(|c| async {
            if is_known_self_updating(&c.pkg.id) {
                return true;
            }
            let Ok(m) = latest_manifest(&client, paths, src, &c.pkg).await else { return false };
            let scope: Scope = c.found.entry.scope;
            select_installer_for(&m, host_arch(), Some(scope), Some(Tech::of_entry(&c.found.entry)))
                .is_ok_and(|i| should_auto_pin(&c.pkg.id, &i))
        })
        .buffered(MANIFEST_FETCH_LIMIT)
        .collect()
        .await;

    let id_w = candidates.iter().map(|c| c.pkg.id.chars().count()).max().unwrap_or(0);
    for (c, auto) in candidates.iter().zip(&auto) {
        let pin = match (cfg.is_held(&c.pkg.id), auto) {
            (true, _) => "  (fixado)",
            (false, true) => "  (fixado: se atualiza sozinho)",
            _ => "",
        };
        ui.line(&format!("  {:<id_w$}  {}{pin}", c.pkg.id, c.found.version.as_deref().unwrap_or(UNKNOWN_VERSION)));
    }
    for s in &skipped {
        ui.line(&format!("  = {s}"));
    }
    for (name, why) in &failures {
        ui.line(&format!("  ! {name}: {why}"));
    }
    if components > 0 {
        let (n, left) = (count(components, "componentes"), if components == 1 { "ficou" } else { "ficaram" });
        ui.line(&format!("  = {n} do Windows e de outros programas {left} de fora; para incluir um: ulpio adopt <pacote>"));
    }
    let code = i32::from(!failures.is_empty());
    if candidates.is_empty() {
        ui.line(":: Nenhum programa novo para gerenciar");
        return Ok(code);
    }
    let total = count(candidates.len(), "programas");
    if args.dry_run {
        ui.line(&format!(":: {total} a gerenciar; nada foi gravado"));
        return Ok(code);
    }
    ui.line(&format!(":: {total} a gerenciar: entram na lista do Ulpio e no ulpio update; nada é instalado agora"));
    if !args.yes && !ui.confirm("Continuar? [S/n]") {
        ui.line("Cancelado.");
        return Ok(1);
    }

    let mut ids = HashSet::new();
    for (c, auto) in candidates.into_iter().zip(auto) {
        let held = cfg.is_held(&c.pkg.id);
        ids.insert(c.pkg.id.to_lowercase());
        db.upsert(ManagedPackage {
            source: c.pkg.source().into(),
            alias: c.alias,
            pinned: held || auto,
            auto_pinned: auto && !held,
            id: c.pkg.id,
        });
    }
    db.save(&file).with_context(|| format!("não foi possível gravar {}", file.display()))?;
    // O pin de um não gerenciado fica no config.toml; agora ele está na lista.
    let held = cfg.hold.len();
    cfg.hold.retain(|h| !ids.contains(&h.to_lowercase()));
    if cfg.hold.len() != held {
        cfg.save(&cfg_file)?;
    }
    crate::sync::write_sync(paths, ui);
    ui.line(&format!(":: Pronto: {total} na lista; ulpio forget <pacote> desfaz"));
    Ok(code)
}

/// Só mexe na lista: sem catálogo, rede nem registro do Windows.
pub fn forget(paths: &Paths, names: &[String], ui: &dyn Ui) -> Result<i32> {
    let file = paths.packages_file();
    let mut db = PackageDb::load(&file)?;
    let mut code = 0;
    let before = db.packages.len();
    for name in names {
        let pos = db.packages.iter().position(|p| {
            p.id.eq_ignore_ascii_case(name) || p.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(name))
        });
        match pos {
            Some(i) => {
                let p = db.packages.remove(i);
                ui.line(&format!("  - {}: fora da lista; continua instalado", p.id));
            }
            None => {
                ui.line(&format!("  ! {name}: não é gerenciado pelo Ulpio"));
                code = 1;
            }
        }
    }
    if db.packages.len() != before {
        db.save(&file)?;
        crate::sync::write_sync(paths, ui);
    }
    Ok(code)
}
