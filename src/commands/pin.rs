//! `ulpio pin` / `ulpio unpin`: fixa ou libera pacotes para `ulpio update`. Gerenciados: flag no
//! `packages.toml`. Não gerenciados (escopo `all` do update), pelo ID do catálogo: `hold` no
//! `config.toml`, para não entrarem na lista exportada.

use crate::tr;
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
                    ui.line(&tr!("  ! {name}: não é gerenciado pelo Ulpio nem um ID do catálogo", "  ! {name}: not managed by Ulpio and not a catalog ID"));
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
                ui.line(&tr!("  * {}: já estava fixado", "  * {}: was already pinned", p.id));
            } else {
                p.pinned = true;
                changed = true;
                ui.line(&tr!("  * {}: fixado", "  * {}: pinned", p.id));
            }
        } else if !p.pinned && !p.auto_pinned {
            ui.line(&tr!("  * {}: já estava liberado", "  * {}: was already unpinned", p.id));
        } else {
            p.pinned = false;
            p.auto_pinned = false;
            changed = true;
            ui.line(&tr!("  * {}: liberado para atualizar", "  * {}: can be updated again", p.id));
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
        return Ok(Some(tr!("  * {name}: liberado para atualizar", "  * {name}: can be updated again")));
    }
    let index = paths.index_db();
    if !index.exists() {
        anyhow::bail!(tr!("não é gerenciado pelo Ulpio, e o catálogo ainda não foi baixado para conferir o ID; rode `ulpio repair catalog`", "not managed by Ulpio, and the catalog has not been downloaded yet to check the ID; run `ulpio repair catalog`"));
    }
    let Some(id) = Catalog::open(&index)?.find_by_id(name)?.map(|p| p.id) else { return Ok(None) };
    if cfg.is_held(&id) {
        return Ok(Some(tr!("  * {id}: já estava fixado", "  * {id}: was already pinned")));
    }
    cfg.hold.push(id.clone());
    cfg.save(&file)?;
    Ok(Some(tr!("  * {id}: fixado (não gerenciado: o update não o atualiza)", "  * {id}: pinned (not managed: update will not touch it)")))
}
