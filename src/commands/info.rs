//! `ulpio info`: detalhes de um pacote do catálogo e do estado local.

use crate::{tr, ts};
use anyhow::{Result, bail};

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

#[allow(clippy::too_many_arguments)]
pub async fn info(
    paths: &Paths,
    src: &CatalogSource,
    name: &str,
    versions: bool,
    json: bool,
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
        if json {
            bail!("{input}: {reason}"); // vai para o stderr: o stdout de `--json` só tem JSON
        }
        ui.line(&format!("{input}: {reason}"));
        return Ok(1);
    }
    let Some((_, pkg)) = resolved.into_iter().next() else {
        return Ok(1);
    };
    if versions {
        let versions = fetch_versions(&client, paths, src, &pkg).await?;
        if json {
            ui.line(&serde_json::to_string_pretty(&versions)?);
            return Ok(0);
        }
        for v in versions {
            ui.line(&v);
        }
        return Ok(0);
    }
    let db = PackageDb::load(&paths.packages_file())?;
    let managed = db.get(&pkg.id);
    let detected = detect_ids(&cat, &sys.installed_apps(), std::slice::from_ref(&pkg.id))?;
    // Portátil gerenciado sem entrada no registro (Ulpio antigo): instalado, versão desconhecida.
    let d = detected.get(&pkg.id.to_lowercase()).cloned().or_else(|| managed.and_then(|_| legacy_portable(paths, &pkg.id)));
    if json {
        let m = manifest(&client, paths, src, &pkg).await.ok();
        let text = |f: fn(&crate::catalog::manifest::Texts) -> Option<&String>| m.as_ref().and_then(|m| m.text(&user_locale(), f));
        let held = managed.is_none() && Config::load(&paths.config_file())?.is_held(&pkg.id);
        let out = serde_json::json!({
            "id": pkg.id,
            "name": pkg.name,
            "found": d.is_some(),
            "installed_version": d.as_ref().and_then(|d| d.version.as_ref()),
            "latest_version": pkg.latest_version,
            "source": pkg.source(),
            "managed": managed.is_some(),
            "pinned": held || managed.is_some_and(|m| m.pinned),
            "description": text(|t| t.short_description.as_ref()),
            "publisher": text(|t| t.publisher.as_ref()),
            "homepage": text(|t| t.package_url.as_ref()),
            "license": text(|t| t.license.as_ref()),
            "release_notes_url": text(|t| t.release_notes_url.as_ref()),
        });
        ui.line(&serde_json::to_string_pretty(&out)?);
        return Ok(0);
    }
    let installed = match d {
        Some(d) => d.version.unwrap_or_else(|| UNKNOWN_VERSION.into()),
        None => ts!("não instalado", "not installed").into(),
    };
    let pinned = match managed {
        Some(m) if m.pinned && m.auto_pinned => ts!("sim (auto)", "yes (auto)"),
        Some(m) if m.pinned => ts!("sim", "yes"),
        // Fixado sem ser gerenciado (`hold` no config.toml).
        None if Config::load(&paths.config_file())?.is_held(&pkg.id) => ts!("sim", "yes"),
        _ => ts!("não", "no"),
    };
    ui.line(&format!("ID: {}", pkg.id));
    ui.line(&tr!("Nome: {}", "Name: {}", pkg.name));
    ui.line(&tr!("Versão instalada: {installed}", "Installed version: {installed}"));
    ui.line(&tr!("Versão disponível: {}", "Available version: {}", pkg.latest_version));
    ui.line(&tr!("Fonte: {}", "Source: {}", pkg.source()));
    ui.line(&tr!("Gerenciado: {}", "Managed: {}", if managed.is_some() { ts!("sim", "yes") } else { ts!("não", "no") }));
    ui.line(&tr!("Fixado: {pinned}", "Pinned: {pinned}"));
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
        (ts!("Descrição", "Description"), m.text(locale, |t| t.short_description.as_ref())),
        (ts!("Editor", "Publisher"), m.text(locale, |t| t.publisher.as_ref())),
        (ts!("Site", "Website"), site),
        (ts!("Licença", "License"), m.text(locale, |t| t.license.as_ref())),
        (ts!("Novidades", "Release notes"), m.text(locale, |t| t.release_notes_url.as_ref())),
    ] {
        if let Some(v) = value {
            ui.line(&format!("{label}: {v}"));
        }
    }
}
