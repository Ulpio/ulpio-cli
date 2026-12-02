//! `ulpio pin` / `ulpio unpin`: fixa ou libera pacotes gerenciados para `ulpio update`.

use anyhow::Result;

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
            ui.line(&format!("  ! {name}: não é gerenciado pelo Ulpio"));
            code = 1;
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
