//! `ulpio pin` / `ulpio unpin`: fixa ou libera pacotes para `ulpio update`. Gerenciados: flag no
//! `packages.toml`. Não gerenciados (escopo `all` do update), pelo ID do catálogo: `hold` no
//! `config.toml`, para não entrarem na lista exportada.

use anyhow::Result;

use crate::catalog::index::Catalog;
use crate::config::Config;
use crate::paths::Paths;
use crate::state::PackageDb;
use crate::ui::Ui;

pub fn pin(paths: &Paths, names: &[String], on: bool, ui: &dyn Ui) -> Result<i32> {
    let file = paths.packages_file();
    let mut db = PackageDb::load(&file)?;
    let mut code = 0;
    let mut changed = false;
    for name in names {
        let found = db.packages.iter_mut().find(|p| {
            p.id.eq_ignore_ascii_case(name)
                || p.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(name))
        });
        let Some(p) = found else {
            match hold_unmanaged(paths, name, on) {
                Ok(Some(msg)) => ui.line(&msg),
                Ok(None) => {
                    ui.line(&format!("  ! {name}: não é gerenciado pelo Ulpio nem um ID do catálogo"));
                    code = 1;
                }
                Err(e) => {
                    ui.line(&format!("  ! {name}: {e:#}"));
                    code = 1;
                }
            }
            continue;
        };
        if on {
            if p.pinned {
                ui.line(&format!("  * {}: já estava fixado", p.id));
            } else {
                p.pinned = true;
                changed = true;
                ui.line(&format!("  * {}: fixado", p.id));
            }
        } else if !p.pinned && !p.auto_pinned {
            ui.line(&format!("  * {}: já estava liberado", p.id));
        } else {
            p.pinned = false;
            p.auto_pinned = false;
            changed = true;
            ui.line(&format!("  * {}: liberado para atualizar", p.id));
        }
    }
    if changed {
        db.save(&file)?;
        crate::sync::write_sync(paths, ui);
    }
    Ok(code)
}

/// Pin/unpin de um pacote não gerenciado pelo ID exato do catálogo local (sem rede). `None`: não
/// é um ID do catálogo (nem está no `hold`, no caso do unpin).
fn hold_unmanaged(paths: &Paths, name: &str, on: bool) -> Result<Option<String>> {
    let file = paths.config_file();
    let mut cfg = Config::load(&file)?;
    if !on {
        let before = cfg.hold.len();
        cfg.hold.retain(|h| !h.eq_ignore_ascii_case(name));
        if cfg.hold.len() == before {
            return Ok(None);
        }
        cfg.save(&file)?;
        return Ok(Some(format!("  * {name}: liberado para atualizar")));
    }
    let index = paths.index_db();
    if !index.exists() {
        anyhow::bail!("não é gerenciado pelo Ulpio, e o catálogo ainda não foi baixado para conferir o ID; rode `ulpio repair catalog`");
    }
    let Some(id) = Catalog::open(&index)?.find_by_id(name)?.map(|p| p.id) else { return Ok(None) };
    if cfg.is_held(&id) {
        return Ok(Some(format!("  * {id}: já estava fixado")));
    }
    cfg.hold.push(id.clone());
    cfg.save(&file)?;
    Ok(Some(format!("  * {id}: fixado (não gerenciado: o update não o atualiza)")))
}
