//! `ulpio doctor`: confere a instalação do Ulpio e diz como corrigir cada problema. Só lê.

use crate::{tr, ts};
use std::path::Path;
use std::time::Duration;

use anyhow::Result;

use crate::catalog::CatalogSource;
use crate::catalog::index::{Catalog, DEFAULT_INDEX_MAX_AGE, WINGET_SOURCE, ensure_index};
use crate::commands::install::{SystemOps, http_client};
use crate::config::Config;
use crate::inventory;
use crate::paths::Paths;
use crate::shim::{SHIM_EXT, read_shim};
use crate::state::{AliasDb, PackageDb};
use crate::ui::{Ui, count};

/// Índice mais velho que isto é sinal de que o download vem falhando.
const STALE_INDEX: Duration = Duration::from_secs(7 * 24 * 3600);

struct Report<'a> {
    ui: &'a dyn Ui,
    errors: usize,
    warnings: usize,
}

impl Report<'_> {
    fn ok(&mut self, s: &str) {
        self.ui.line(&format!("  ok     {s}"));
    }
    /// Algo não funciona.
    fn error(&mut self, s: &str, fix: &str) {
        self.errors += 1;
        self.ui.line(&tr!("  erro   {s}\n         {fix}", "  error  {s}\n         {fix}"));
    }
    /// Funciona, mas merece atenção.
    fn warn(&mut self, s: &str, fix: &str) {
        self.warnings += 1;
        self.ui.line(&tr!("  aviso  {s}\n         {fix}", "  warn   {s}\n         {fix}"));
    }
}

pub async fn doctor(paths: &Paths, src: &CatalogSource, ui: &dyn Ui, sys: &dyn SystemOps) -> Result<i32> {
    ui.line(&format!(":: ulpio {}", env!("CARGO_PKG_VERSION")));
    let mut r = Report { ui, errors: 0, warnings: 0 };

    match paths.ensure_dirs().and_then(|()| writable(&paths.root)) {
        Ok(()) => r.ok(&tr!("pasta de dados: {}", "data folder: {}", paths.root.display())),
        Err(e) => r.error(
            &tr!("não dá para gravar em {}: {e:#}", "cannot write to {}: {e:#}", paths.root.display()),
            ts!("confira as permissões e o espaço em disco; um antivírus também pode estar bloqueando", "check the permissions and the disk space; an antivirus may also be blocking it"),
        ),
    }
    let bin = paths.bin_dir();
    match sys.is_on_path(&bin) {
        Ok(true) => r.ok(ts!("a pasta dos comandos está no PATH", "the commands folder is on the PATH")),
        Ok(false) => r.warn(
            &tr!("{} não está no PATH", "{} is not on the PATH", bin.display()),
            ts!("acrescente a pasta ao Path do usuário; a próxima instalação de um app portátil também faz isso", "add the folder to the user Path; the next portable app you install also does it"),
        ),
        Err(e) => r.error(&tr!("não foi possível ler o PATH do usuário: {e:#}", "could not read the user PATH: {e:#}"), ts!("confira HKCU\\Environment no regedit", "check HKCU\\Environment in regedit")),
    }

    let reset = |f: &Path| tr!("corrija {} ou renomeie o arquivo para começar do zero", "fix {} or rename the file to start over", f.display());
    let cfg = match Config::load(&paths.config_file()) {
        Ok(c) => Some(c),
        Err(e) => {
            r.error(&format!("{e:#}"), &reset(&paths.config_file()));
            None
        }
    };
    if let Err(e) = AliasDb::load(&paths.aliases_file()) {
        r.error(&format!("{e:#}"), &reset(&paths.aliases_file()));
    }
    let db = match PackageDb::load(&paths.packages_file()) {
        Ok(db) => {
            r.ok(&count(db.packages.len(), ts!("pacotes gerenciados", "managed packages")));
            Some(db)
        }
        Err(e) => {
            r.error(&format!("{e:#}"), &reset(&paths.packages_file()));
            None
        }
    };
    if let Some(target) = cfg.and_then(|c| c.sync_path) {
        let list = if target.exists() {
            crate::sync::read_list_file(&target).and_then(|t| crate::sync::parse(&t)).map(|_| ())
        } else if target.parent().is_some_and(Path::is_dir) {
            Ok(())
        } else {
            Err(anyhow::anyhow!(tr!("a pasta não existe", "the folder does not exist")))
        };
        match list {
            Ok(()) => r.ok(&tr!("lista sincronizada: {}", "synced list: {}", target.display())),
            Err(e) => r.error(
                &tr!("lista sincronizada {}: {e:#}", "synced list {}: {e:#}", target.display()),
                ts!("corrija o arquivo ou aponte outro com ulpio config sync-path <arquivo>", "fix the file or point to another one with ulpio config sync-path <file>"),
            ),
        }
    }

    let cat = match http_client() {
        Ok(c) => ensure_index(&c, paths, src, DEFAULT_INDEX_MAX_AGE).await.and_then(|i| Catalog::open(&i)),
        Err(e) => Err(e),
    };
    match &cat {
        Ok(c) => {
            let n = c.package_count()?;
            let age = std::fs::metadata(paths.index_db()).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok());
            match age {
                Some(a) if a > STALE_INDEX => r.warn(
                    &tr!("o catálogo tem {} dias", "the catalog is {} days old", a.as_secs() / 86_400),
                    ts!("confira a internet e rode ulpio repair catalog", "check your internet connection and run ulpio repair catalog"),
                ),
                _ => r.ok(&tr!("catálogo: {n} pacotes", "catalog: {n} packages")),
            }
        }
        Err(e) => r.error(&tr!("catálogo: {e:#}", "catalog: {e:#}"), ts!("confira a internet e rode ulpio repair catalog", "check your internet connection and run ulpio repair catalog")),
    }
    match sys.winget_version() {
        Some(v) => r.ok(&tr!("winget {v} (usado só nos pacotes que o Ulpio não instala sozinho)", "winget {v} (only used for packages Ulpio cannot install by itself)")),
        None => r.warn(ts!("winget não encontrado: alguns pacotes dependem dele", "winget not found: some packages depend on it"), ts!("rode ulpio repair winget", "run ulpio repair winget")),
    }

    for (alias, target) in broken_shims(&bin) {
        r.error(
            &tr!("o comando {alias} aponta para {}, que não existe", "the command {alias} points to {}, which does not exist", target.display()),
            ts!("reinstale o pacote com ulpio install --force <pacote>", "reinstall the package with ulpio install --force <package>"),
        );
    }
    if let (Some(db), Ok(cat)) = (&db, &cat) {
        for row in inventory::managed(cat, db, paths, sys)? {
            let id = &row.id;
            let tap = db.get(id).map(|p| p.source.as_str()).filter(|s| *s != WINGET_SOURCE);
            if let (None, Some(tap)) = (&row.name, tap) {
                r.warn(&tr!("{id} vem da tap {tap}, que não está adicionada: não recebe atualizações", "{id} comes from the tap {tap}, which is not added: it gets no updates"), &format!("ulpio tap add {tap}"));
            } else if row.name.is_none() {
                r.warn(&tr!("{id} não está mais no catálogo: não recebe atualizações", "{id} is no longer in the catalog: it gets no updates"), &tr!("ulpio remove {id} tira da lista", "ulpio remove {id} takes it off the list"));
            } else if !row.found {
                r.warn(
                    &tr!("{id} está na lista, mas não foi encontrado no Windows", "{id} is on the list, but was not found in Windows"),
                    &tr!("ulpio install {id} instala de novo; ulpio remove {id} tira da lista", "ulpio install {id} installs it again; ulpio remove {id} takes it off the list"),
                );
            }
        }
    }

    let code = i32::from(r.errors > 0);
    ui.line(&match (r.errors, r.warnings) {
        (0, 0) => ts!(":: Tudo certo", ":: All good").to_string(),
        (e, w) => format!(":: {}, {}", count(e, ts!("erros", "errors")), count(w, ts!("avisos", "warnings"))),
    });
    Ok(code)
}

fn writable(dir: &Path) -> Result<()> {
    let probe = crate::state::unique_tmp(&dir.join("doctor"));
    std::fs::write(&probe, b"ok")?;
    std::fs::remove_file(&probe)?;
    Ok(())
}

/// Atalhos de `bin\` cujo programa sumiu: `(comando, alvo)`.
fn broken_shims(bin: &Path) -> Vec<(String, std::path::PathBuf)> {
    let Ok(rd) = std::fs::read_dir(bin) else { return Vec::new() };
    let mut out: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(SHIM_EXT)))
        .filter_map(|p| Some((p.file_stem()?.to_string_lossy().into_owned(), read_shim(&p)?)))
        .filter(|(_, target)| !target.is_file())
        .collect();
    out.sort();
    out
}
