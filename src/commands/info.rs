//! `ulpio info`: detalhes de um pacote do catálogo e do estado local.

use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, CatalogPackage, DEFAULT_INDEX_MAX_AGE, ensure_index};
use crate::catalog::manifest::{Manifest, fetch_manifest, fetch_version_entry, fetch_versions};
use crate::commands::install::{SystemOps, http_client};
use crate::commands::update::UNKNOWN_VERSION;
use crate::config::Config;
use crate::detect::{detect_ids, legacy_portable};
use crate::paths::Paths;
use crate::resolve::{Chooser, resolve_all, settle};
use crate::select::user_locale;
use crate::state::{AliasDb, PackageDb};
use crate::ui::Ui;

pub async fn info(
    paths: &Paths,
    src: &CatalogSource,
    name: &str,
    versions: bool,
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
    if versions {
        for v in fetch_versions(&client, src, &pkg).await? {
            ui.line(&v);
        }
        return Ok(0);
    }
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
    // Os detalhes vêm do manifest (rede ou cache); sem eles, o resto do `info` continua valendo.
    if let Ok(m) = manifest(&client, paths, src, &pkg).await {
        show_details(&m, &user_locale(), ui);
    }
    Ok(0)
}

async fn manifest(client: &reqwest::Client, paths: &Paths, src: &CatalogSource, pkg: &CatalogPackage) -> Result<Manifest> {
    let entry = fetch_version_entry(client, paths, src, pkg).await?;
    fetch_manifest(client, paths, src, &entry).await
}

pub fn show_details(m: &Manifest, locale: &str, ui: &dyn Ui) {
    let site = m.text(locale, |t| t.package_url.as_ref()).or_else(|| m.text(locale, |t| t.publisher_url.as_ref()));
    for (label, value) in [
        ("Descrição", m.text(locale, |t| t.short_description.as_ref())),
        ("Editor", m.text(locale, |t| t.publisher.as_ref())),
        ("Site", site),
        ("Licença", m.text(locale, |t| t.license.as_ref())),
        ("Novidades", m.text(locale, |t| t.release_notes_url.as_ref())),
    ] {
        if let Some(v) = value {
            ui.line(&format!("{label}: {v}"));
        }
    }
}
