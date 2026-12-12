//! `ulpio info`: detalhes de um pacote do catálogo e do estado local.

use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::commands::install::{SystemOps, http_client};
use crate::commands::update::UNKNOWN_VERSION;
use crate::config::Config;
use crate::detect::{detect_ids, legacy_portable};
use crate::paths::Paths;
use crate::resolve::{Chooser, resolve_all, settle};
use crate::state::{AliasDb, PackageDb};
use crate::ui::Ui;

pub async fn info(
    paths: &Paths,
    src: &CatalogSource,
    name: &str,
    chooser: &dyn Chooser,
    ui: &dyn Ui,
    sys: &dyn SystemOps,
) -> Result<i32> {
    paths.ensure_dirs()?;
    let client = http_client()?;
    let index = ensure_index(&client, paths, src, DEFAULT_INDEX_MAX_AGE).await?;
    let cat = Catalog::open(&index)?;
    let mut aliases = AliasDb::load(&paths.aliases_file())?;
    let before = aliases.clone();
    let res = resolve_all(&cat, &aliases, &[name.to_string()])?;
    let (resolved, unresolved) = settle(res, chooser, &mut aliases);
    if aliases != before {
        aliases.save(&paths.aliases_file())?;
    }
    if let Some((input, reason)) = unresolved.into_iter().next() {
        ui.line(&format!("{input}: {reason}"));
        return Ok(1);
    }
    let Some((_, pkg)) = resolved.into_iter().next() else {
        return Ok(1);
    };
    let db = PackageDb::load(&paths.packages_file())?;
    let managed = db.get(&pkg.id);
    let detected = detect_ids(&cat, &sys.installed_apps(), std::slice::from_ref(&pkg.id))?;
    // Portátil gerenciado sem entrada no registro (Ulpio antigo): instalado, versão desconhecida.
    let d = detected.get(&pkg.id.to_lowercase()).cloned().or_else(|| managed.and_then(|_| legacy_portable(paths, &pkg.id)));
    let installed = match d {
        Some(d) => d.version.unwrap_or_else(|| UNKNOWN_VERSION.into()),
        None => "não instalado".into(),
    };
    let pinned = match managed {
        Some(m) if m.pinned && m.auto_pinned => "sim (auto)",
        Some(m) if m.pinned => "sim",
        // Fixado sem ser gerenciado (`hold` no config.toml).
        None if Config::load(&paths.config_file())?.is_held(&pkg.id) => "sim",
        _ => "não",
    };
    ui.line(&format!("ID: {}", pkg.id));
    ui.line(&format!("Nome: {}", pkg.name));
    ui.line(&format!("Versão instalada: {installed}"));
    ui.line(&format!("Versão disponível: {}", pkg.latest_version));
    ui.line("Fonte: winget");
    ui.line(&format!("Gerenciado: {}", if managed.is_some() { "sim" } else { "não" }));
    ui.line(&format!("Fixado: {pinned}"));
    Ok(0)
}
