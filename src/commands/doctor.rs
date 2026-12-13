//! `ulpio doctor`: confere a instalação do Ulpio e diz como corrigir cada problema. Só lê.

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
        self.ui.line(&format!("  erro   {s}\n         {fix}"));
    }
    /// Funciona, mas merece atenção.
    fn warn(&mut self, s: &str, fix: &str) {
        self.warnings += 1;
        self.ui.line(&format!("  aviso  {s}\n         {fix}"));
    }
}

pub async fn doctor(paths: &Paths, src: &CatalogSource, ui: &dyn Ui, sys: &dyn SystemOps) -> Result<i32> {
    ui.line(&format!(":: ulpio {}", env!("CARGO_PKG_VERSION")));
    let mut r = Report { ui, errors: 0, warnings: 0 };

    match paths.ensure_dirs().and_then(|()| writable(&paths.root)) {
        Ok(()) => r.ok(&format!("pasta de dados: {}", paths.root.display())),
        Err(e) => r.error(
            &format!("não dá para gravar em {}: {e:#}", paths.root.display()),
            "confira as permissões e o espaço em disco; um antivírus também pode estar bloqueando",
        ),
    }
    let bin = paths.bin_dir();
    match sys.is_on_path(&bin) {
        Ok(true) => r.ok("a pasta dos comandos está no PATH"),
        Ok(false) => r.warn(
            &format!("{} não está no PATH", bin.display()),
            "acrescente a pasta ao Path do usuário; a próxima instalação de um app portátil também faz isso",
        ),
        Err(e) => r.error(&format!("não foi possível ler o PATH do usuário: {e:#}"), "confira HKCU\\Environment no regedit"),
    }

    let reset = |f: &Path| format!("corrija {} ou renomeie o arquivo para começar do zero", f.display());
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
            r.ok(&count(db.packages.len(), "pacotes gerenciados"));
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
            Err(anyhow::anyhow!("a pasta não existe"))
        };
        match list {
            Ok(()) => r.ok(&format!("lista sincronizada: {}", target.display())),
            Err(e) => r.error(
                &format!("lista sincronizada {}: {e:#}", target.display()),
                "corrija o arquivo ou aponte outro com ulpio config sync-path <arquivo>",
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
                    &format!("o catálogo tem {} dias", a.as_secs() / 86_400),
                    "confira a internet e rode ulpio repair catalog",
                ),
                _ => r.ok(&format!("catálogo: {n} pacotes")),
            }
        }
        Err(e) => r.error(&format!("catálogo: {e:#}"), "confira a internet e rode ulpio repair catalog"),
    }
    match sys.winget_version() {
        Some(v) => r.ok(&format!("winget {v} (usado só nos pacotes que o Ulpio não instala sozinho)")),
        None => r.warn("winget não encontrado: alguns pacotes dependem dele", "rode ulpio repair winget"),
    }

    for (alias, target) in broken_shims(&bin) {
        r.error(
            &format!("o comando {alias} aponta para {}, que não existe", target.display()),
            "reinstale o pacote com ulpio install --force <pacote>",
        );
    }
    if let (Some(db), Ok(cat)) = (&db, &cat) {
        for row in inventory::managed(cat, db, paths, sys)? {
            let id = &row.id;
            let tap = db.get(id).map(|p| p.source.as_str()).filter(|s| *s != WINGET_SOURCE);
            if let (None, Some(tap)) = (&row.name, tap) {
                r.warn(&format!("{id} vem da tap {tap}, que não está adicionada: não recebe atualizações"), &format!("ulpio tap add {tap}"));
            } else if row.name.is_none() {
                r.warn(&format!("{id} não está mais no catálogo: não recebe atualizações"), &format!("ulpio remove {id} tira da lista"));
            } else if !row.found {
                r.warn(
                    &format!("{id} está na lista, mas não foi encontrado no Windows"),
                    &format!("ulpio install {id} instala de novo; ulpio remove {id} tira da lista"),
                );
            }
        }
    }

    let code = i32::from(r.errors > 0);
    ui.line(&match (r.errors, r.warnings) {
        (0, 0) => ":: Tudo certo".to_string(),
        (e, w) => format!(":: {}, {}", count(e, "erros"), count(w, "avisos")),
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
