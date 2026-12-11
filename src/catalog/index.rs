//! Índice local do catálogo do winget (`index.db`, schema v2), aberto somente para leitura.

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, Row, params};

use super::CatalogSource;
use crate::paths::Paths;

/// Idade máxima padrão do índice antes de baixar de novo.
pub const DEFAULT_INDEX_MAX_AGE: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogPackage {
    pub id: String,
    pub name: String,
    pub moniker: Option<String>,
    pub latest_version: String,
    pub hash: [u8; 32],
    /// Menor e maior versão de Apps e Recursos (`DisplayVersion`) da última versão, quando o
    /// manifest declara (`arp_min_version`/`arp_max_version` do índice).
    pub arp_versions: Vec<String>,
}

impl CatalogPackage {
    /// `{base}/packages/{id}/{4 primeiros bytes do hash em hex}/versionData.mszyml`.
    pub fn version_data_url(&self, base: &str) -> String {
        format!(
            "{}/packages/{}/{}/versionData.mszyml",
            base.trim_end_matches('/'),
            self.id,
            hex::encode(&self.hash[..4])
        )
    }
}

pub struct Catalog {
    conn: Connection,
}

// Linhas com `hash` NULL ou com tamanho diferente de 32 bytes são ignoradas pelas consultas
// (não há como montar a URL do versionData sem o hash).
const COLS: &str = "p.rowid, p.id, p.name, p.moniker, p.latest_version, p.hash, p.arp_min_version, p.arp_max_version";
const HASH_OK: &str = "length(p.hash) = 32";

fn row_to_pkg(r: &Row) -> rusqlite::Result<(i64, CatalogPackage)> {
    let blob: Vec<u8> = r.get(5)?;
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&blob);
    let mut arp_versions: Vec<String> = Vec::new();
    for i in [6, 7] {
        if let Some(v) = r.get::<_, Option<String>>(i)?
            && !v.trim().is_empty()
            && !arp_versions.contains(&v)
        {
            arp_versions.push(v);
        }
    }
    Ok((
        r.get(0)?,
        CatalogPackage { id: r.get(1)?, name: r.get(2)?, moniker: r.get(3)?, latest_version: r.get(4)?, hash, arp_versions },
    ))
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

impl Catalog {
    pub fn open(path: &Path) -> Result<Catalog> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| format!("abrindo índice {}", path.display()))?;
        let major: Option<String> = conn
            .query_row("SELECT value FROM metadata WHERE name='majorVersion'", [], |r| r.get(0))
            .with_context(|| format!("{} não parece um índice do winget", path.display()))?;
        if major.as_deref() != Some("2") {
            bail!("versão de índice não suportada (majorVersion={:?}, esperado 2)", major);
        }
        Ok(Catalog { conn })
    }

    /// Pacotes no índice (com hash válido, os que o Ulpio usa).
    pub fn package_count(&self) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM packages p WHERE {HASH_OK}");
        Ok(self.conn.query_row(&sql, [], |r| r.get(0))?)
    }

    /// `PRAGMA quick_check`: estrutura do banco íntegra (pega um arquivo truncado ou com buracos).
    pub fn quick_check(self) -> Result<()> {
        let r: String = self.conn.query_row("PRAGMA quick_check", [], |r| r.get(0)).context("verificando o índice")?;
        if r != "ok" {
            bail!("índice corrompido: {r}");
        }
        Ok(())
    }

    pub fn find_by_id(&self, id: &str) -> Result<Option<CatalogPackage>> {
        let sql = format!("SELECT {COLS} FROM packages p WHERE {HASH_OK} AND p.id = ?1 COLLATE NOCASE LIMIT 1");
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query_map(params![id], row_to_pkg)?;
        Ok(rows.next().transpose()?.map(|(_, p)| p))
    }

    /// Compara o moniker sem diferenciar maiúsculas e ignorando hífens nos dois lados.
    pub fn find_by_moniker(&self, m: &str) -> Result<Vec<CatalogPackage>> {
        let norm = m.replace('-', "").to_lowercase();
        let sql = format!(
            "SELECT {COLS} FROM packages p WHERE {HASH_OK} AND p.moniker IS NOT NULL \
             AND lower(replace(p.moniker, '-', '')) = ?1 ORDER BY p.id"
        );
        let mut st = self.conn.prepare(&sql)?;
        let v = st.query_map(params![norm], row_to_pkg)?.map(|r| r.map(|(_, p)| p)).collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Ids dos pacotes cujo PackageFamilyName (guardado em minúsculas no índice) é `pfn`.
    pub fn ids_by_pfn(&self, pfn: &str) -> Result<Vec<String>> {
        let sql = format!(
            "SELECT p.id FROM pfns2 c JOIN packages p ON p.rowid = c.package WHERE c.pfn = ?1 AND {HASH_OK} ORDER BY p.id"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let v = st.query_map(params![pfn.to_lowercase()], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Ids dos pacotes cujo ProductCode (guardado em minúsculas no índice) é `code`.
    pub fn ids_by_product_code(&self, code: &str) -> Result<Vec<String>> {
        let sql = format!(
            "SELECT p.id FROM productcodes2 c JOIN packages p ON p.rowid = c.package              WHERE c.productcode = ?1 AND {HASH_OK} ORDER BY p.id"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let v = st.query_map(params![code.to_lowercase()], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    /// Ids dos pacotes presentes em `norm_names2` e `norm_publishers2` com os valores dados.
    pub fn ids_by_name_publisher(&self, norm_name: &str, norm_publisher: &str) -> Result<Vec<String>> {
        let sql = format!(
            "SELECT p.id FROM norm_names2 n              JOIN norm_publishers2 u ON u.package = n.package              JOIN packages p ON p.rowid = n.package              WHERE n.norm_name = ?1 AND u.norm_publisher = ?2 AND {HASH_OK} ORDER BY p.id"
        );
        let mut st = self.conn.prepare_cached(&sql)?;
        let v = st.query_map(params![norm_name, norm_publisher], |r| r.get::<_, String>(0))?.collect::<Result<_, _>>()?;
        Ok(v)
    }

    pub fn search(&self, term: &str, limit: usize) -> Result<Vec<CatalogPackage>> {
        let tokens: Vec<String> = term
            .split(|c: char| matches!(c, '-' | '_' | '.') || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .map(|t| t.to_lowercase())
            .collect();
        if tokens.is_empty() {
            return Ok(vec![]);
        }
        // Por token: conjunto de rowids de pacotes que batem em id/name/moniker, tags ou comandos.
        // Tags e comandos são resolvidos via join com as tabelas *_map (índice na chave primária).
        let mut counts: HashMap<i64, usize> = HashMap::new();
        for t in &tokens {
            let pat = format!("%{}%", escape_like(t));
            let mut set: HashSet<i64> = HashSet::new();
            for sql in [
                "SELECT rowid FROM packages WHERE id LIKE ?1 ESCAPE '\\' OR name LIKE ?1 ESCAPE '\\' OR moniker LIKE ?1 ESCAPE '\\'",
                "SELECT m.package FROM tags2 t JOIN tags2_map m ON m.tag = t.rowid WHERE t.tag LIKE ?1 ESCAPE '\\'",
                "SELECT m.package FROM commands2 c JOIN commands2_map m ON m.command = c.rowid WHERE c.command LIKE ?1 ESCAPE '\\'",
            ] {
                let mut st = self.conn.prepare_cached(sql)?;
                for r in st.query_map(params![pat], |r| r.get::<_, i64>(0))? {
                    set.insert(r?);
                }
            }
            for id in set {
                *counts.entry(id).or_insert(0) += 1;
            }
        }
        let mut st = self
            .conn
            .prepare_cached(&format!("SELECT {COLS} FROM packages p WHERE {HASH_OK} AND p.rowid = ?1"))?;
        let mut all: Vec<(usize, CatalogPackage)> = Vec::new();
        for (rowid, n) in counts {
            if let Some(r) = st.query_map(params![rowid], row_to_pkg)?.next() {
                all.push((n, r?.1));
            }
        }
        // Candidatos: qualquer token. Pacotes que casam todos os tokens ganham mais pontos (10 por
        // token), e um token que é exatamente um segmento do id/nome/moniker ganha bônus; assim
        // `claude-desktop` ainda acha `Anthropic.Claude` mesmo havendo pacotes com ambos os tokens.
        let chosen = std::mem::take(&mut all);
        let norm = |s: &str| s.to_lowercase().replace('-', "");
        let whole = norm(term.trim());
        let first = &tokens[0];
        let mut scored: Vec<(i64, CatalogPackage)> = chosen
            .into_iter()
            .map(|(n, p)| {
                let mut score = 10 * n as i64;
                if p.id.split('.').any(|seg| norm(seg) == whole) {
                    score += 100;
                }
                if norm(&p.name) == whole {
                    score += 80;
                }
                if p.moniker.as_deref().is_some_and(|m| norm(m) == whole) {
                    score += 60;
                }
                if tokens.len() > 1 {
                    let exact = tokens.iter().any(|t| {
                        p.id.split('.').any(|seg| norm(seg) == *t)
                            || norm(&p.name) == *t
                            || p.moniker.as_deref().is_some_and(|m| norm(m) == *t)
                    });
                    if exact {
                        score += 30;
                    }
                }
                if p.name.to_lowercase().starts_with(first.as_str()) {
                    score += 5;
                }
                (score, p)
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.name.len().cmp(&b.1.name.len()))
                .then_with(|| a.1.id.cmp(&b.1.id))
        });
        Ok(scored.into_iter().take(limit).map(|(_, p)| p).collect())
    }
}

/// Garante um `index.db` local atualizado. Retorna o caminho do índice.
/// Se a rede falhar e já existir um índice, usa o antigo com um aviso.
pub async fn ensure_index(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    max_age: Duration,
) -> Result<PathBuf> {
    let db = paths.index_db();
    // Um índice que não abre (corrompido) não serve nem como reserva: baixa de novo.
    let existing = std::fs::metadata(&db).ok().filter(|_| Catalog::open(&db).is_ok());
    if let Some(md) = &existing {
        let fresh = md
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age <= max_age);
        if fresh {
            return Ok(db);
        }
    }
    // Sem rede: depois de uma falha, usa o índice antigo por um tempo sem tentar de novo, para
    // cada comando não esperar o timeout do download.
    let failed = paths.catalog_dir().join("index.failed");
    if existing.is_some() && is_recent(&failed, REFRESH_BACKOFF) {
        return Ok(db);
    }
    match download_index(client, paths, src).await {
        Ok(()) => {
            let _ = std::fs::remove_file(&failed);
            Ok(db)
        }
        Err(e) if existing.is_some() => {
            eprintln!("aviso: não foi possível atualizar o catálogo ({e:#}); usando o índice local existente");
            let _ = std::fs::write(&failed, b"");
            Ok(db)
        }
        Err(e) => Err(e),
    }
}

/// Baixa o índice agora, ignorando a idade e a espera depois de uma falha (`ulpio repair catalog`).
/// Falhou: o índice anterior continua no lugar.
pub async fn refresh_index(client: &reqwest::Client, paths: &Paths, src: &CatalogSource) -> Result<PathBuf> {
    download_index(client, paths, src).await?;
    let _ = std::fs::remove_file(paths.catalog_dir().join("index.failed"));
    Ok(paths.index_db())
}

/// Depois de uma falha ao atualizar o índice, quanto tempo esperar antes de tentar de novo.
pub const REFRESH_BACKOFF: Duration = Duration::from_secs(30 * 60);

fn is_recent(p: &Path, within: Duration) -> bool {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|age| age <= within)
}

async fn download_index(client: &reqwest::Client, paths: &Paths, src: &CatalogSource) -> Result<()> {
    let url = format!("{}/source2.msix", src.base_url.trim_end_matches('/'));
    let bytes = client
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .with_context(|| format!("baixando {url}"))?
        .bytes()
        .await
        .with_context(|| format!("lendo {url}"))?;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).context("source2.msix não é um ZIP válido")?;
    let mut entry = zip.by_name("Public/index.db").context("Public/index.db ausente em source2.msix")?;
    let dir = paths.catalog_dir();
    std::fs::create_dir_all(&dir)?;
    // Temporário único: dois ulpio atualizando ao mesmo tempo não escrevem no mesmo arquivo.
    let tmp = crate::state::unique_tmp(&paths.index_db());
    let extracted = (|| -> std::io::Result<()> {
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut entry.by_ref(), &mut out)?;
        out.sync_all()
    })();
    if let Err(e) = extracted {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context("extraindo index.db");
    }
    // Valida o arquivo extraído (cabeçalho e estrutura) antes de substituir o índice bom.
    if let Err(e) = Catalog::open(&tmp).and_then(|c| c.quick_check()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.context("índice baixado é inválido"));
    }
    if let Err(e) = std::fs::rename(&tmp, paths.index_db()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context("substituindo index.db");
    }
    Ok(())
}
