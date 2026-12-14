//! Índice local do catálogo do winget (`index.db`, schema v2), aberto somente para leitura.

use crate::{tr, ts};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, Row, params};

use super::CatalogSource;
use crate::paths::Paths;
use crate::version::compare;
use crate::taps::Recipe;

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
    /// A tap de onde o pacote vem (`usuário/repositório`); `None`: o catálogo do winget.
    pub tap: Option<String>,
}

/// `source` dos pacotes do catálogo do winget em `packages.toml` e na lista exportada.
pub const WINGET_SOURCE: &str = "winget";

impl CatalogPackage {
    pub fn source(&self) -> &str {
        self.tap.as_deref().unwrap_or(WINGET_SOURCE)
    }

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
    /// Pacotes das taps, sem os IDs que o índice já tem.
    taps: Vec<TapPackage>,
}

struct TapPackage {
    pkg: CatalogPackage,
    recipe: Recipe,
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
        CatalogPackage { id: r.get(1)?, name: r.get(2)?, moniker: r.get(3)?, latest_version: r.get(4)?, hash, arp_versions, tap: None },
    ))
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

impl Catalog {
    pub fn open(path: &Path) -> Result<Catalog> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| tr!("abrindo índice {}", "opening index {}", path.display()))?;
        let major: Option<String> = conn
            .query_row("SELECT value FROM metadata WHERE name='majorVersion'", [], |r| r.get(0))
            .with_context(|| tr!("{} não parece um índice do winget", "{} does not look like a winget index", path.display()))?;
        if major.as_deref() != Some("2") {
            bail!(tr!("versão de índice não suportada (majorVersion={:?}, esperado 2)", "unsupported index version (majorVersion={:?}, expected 2)", major));
        }
        let mut cat = Catalog { conn, taps: Vec::new() };
        if let Some(dir) = path.parent() {
            cat.load_taps(&dir.join("taps"))?;
        }
        Ok(cat)
    }

    /// O índice do winget tem prioridade; entre taps, a adicionada primeiro.
    fn load_taps(&mut self, dir: &Path) -> Result<()> {
        let taps = crate::taps::load_dir(dir);
        if taps.is_empty() {
            return Ok(());
        }
        // Uma consulta só: o índice não tem chave por ID, e cada busca varre a tabela.
        let mut taken: HashSet<String> = {
            let mut st = self.conn.prepare(&format!("SELECT lower(p.id) FROM packages p WHERE {HASH_OK}"))?;
            st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        for tap in taps {
            let mut latest: HashMap<String, Recipe> = HashMap::new();
            for r in tap.recipes {
                let key = r.id.to_lowercase();
                if latest.get(&key).is_none_or(|cur| crate::version::compare(&r.version, &cur.version).is_gt()) {
                    latest.insert(key, r);
                }
            }
            for r in latest.into_values() {
                if !taken.insert(r.id.to_lowercase()) {
                    continue;
                }
                let pkg = CatalogPackage {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    moniker: r.moniker.clone(),
                    latest_version: r.version.clone(),
                    hash: [0; 32],
                    arp_versions: r.arp_versions.clone(),
                    tap: Some(tap.name.clone()),
                };
                self.taps.push(TapPackage { pkg, recipe: r });
            }
        }
        self.taps.sort_by(|a, b| a.pkg.id.cmp(&b.pkg.id));
        Ok(())
    }

    /// IDs das taps cuja receita casa. Só vale para o que o índice do winget não reconhece por
    /// nenhum critério (ver [`crate::detect::candidates`]).
    pub fn tap_ids(&self, matches: impl Fn(&Recipe) -> bool) -> Vec<String> {
        self.taps.iter().filter(|t| matches(&t.recipe)).map(|t| t.pkg.id.clone()).collect()
    }

    /// [`Self::find_by_moniker`] nas taps.
    pub fn find_tap_by_moniker(&self, m: &str) -> Vec<CatalogPackage> {
        let norm = |m: &str| m.replace('-', "").to_lowercase();
        let same = |t: &&TapPackage| t.pkg.moniker.as_deref().is_some_and(|x| norm(x) == norm(m));
        self.taps.iter().filter(same).map(|t| t.pkg.clone()).collect()
    }

    /// Pacotes no índice (com hash válido, os que o Ulpio usa).
    pub fn package_count(&self) -> Result<i64> {
        let sql = format!("SELECT count(*) FROM packages p WHERE {HASH_OK}");
        Ok(self.conn.query_row(&sql, [], |r| r.get(0))?)
    }

    /// `PRAGMA quick_check`: estrutura do banco íntegra (pega um arquivo truncado ou com buracos).
    pub fn quick_check(self) -> Result<()> {
        let r: String = self.conn.query_row("PRAGMA quick_check", [], |r| r.get(0)).context(ts!("verificando o índice", "checking the index"))?;
        if r != "ok" {
            bail!(tr!("índice corrompido: {r}", "corrupted index: {r}"));
        }
        Ok(())
    }

    pub fn find_by_id(&self, id: &str) -> Result<Option<CatalogPackage>> {
        if let Some(p) = self.find_winget_by_id(id)? {
            return Ok(Some(p));
        }
        Ok(self.taps.iter().find(|t| t.pkg.id.eq_ignore_ascii_case(id)).map(|t| t.pkg.clone()))
    }

    /// Só no catálogo do winget.
    pub fn find_winget_by_id(&self, id: &str) -> Result<Option<CatalogPackage>> {
        let sql = format!("SELECT {COLS} FROM packages p WHERE {HASH_OK} AND p.id = ?1 COLLATE NOCASE LIMIT 1");
        let mut st = self.conn.prepare(&sql)?;
        let mut rows = st.query_map(params![id], row_to_pkg)?;
        Ok(rows.next().transpose()?.map(|(_, p)| p))
    }

    /// No catálogo do winget. Compara o moniker sem diferenciar maiúsculas e ignorando hífens nos dois lados.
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
        self.search_in(term, limit, true, true)
    }

    /// [`Self::search`] só no catálogo do winget.
    pub fn search_winget(&self, term: &str, limit: usize) -> Result<Vec<CatalogPackage>> {
        self.search_in(term, limit, true, false)
    }

    /// [`Self::search`] só nas taps.
    pub fn search_taps(&self, term: &str, limit: usize) -> Result<Vec<CatalogPackage>> {
        self.search_in(term, limit, false, true)
    }

    fn search_in(&self, term: &str, limit: usize, winget: bool, taps: bool) -> Result<Vec<CatalogPackage>> {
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
        for t in tokens.iter().filter(|_| winget) {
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
        for t in self.taps.iter().filter(|_| taps) {
            let texts = [Some(&t.pkg.id), Some(&t.pkg.name), t.pkg.moniker.as_ref()];
            let texts: Vec<String> = texts.into_iter().flatten().map(|s| s.to_lowercase()).collect();
            let n = tokens.iter().filter(|tok| texts.iter().chain(&t.recipe.keywords).any(|s| s.contains(*tok))).count();
            if n > 0 {
                all.push((n, t.pkg.clone()));
            }
        }
        // Candidatos: qualquer token. Pacotes que casam todos os tokens ganham mais pontos (10 por
        // token), e um token que é exatamente um segmento do id/nome/moniker ganha bônus; assim
        // `claude-desktop` ainda acha `Anthropic.Claude` mesmo havendo pacotes com ambos os tokens.
        let chosen = std::mem::take(&mut all);
        let whole = squash(term);
        let first = &tokens[0];
        let scored: Vec<(i64, CatalogPackage)> = chosen
            .into_iter()
            .map(|(n, p)| {
                let mut score = 10 * n as i64;
                let segs: Vec<String> = family(&p.id).0.split('.').map(squash).collect();
                let name = squash(&p.name);
                let moniker = p.moniker.as_deref().map(squash);
                // O pacote principal (`Mozilla.Firefox`) antes das variantes (`Mozilla.Firefox.af`),
                // e o nome do app antes do nome do editor.
                score += match segs.iter().rposition(|s| *s == whole) {
                    Some(i) if i + 1 == segs.len() => 110,
                    Some(i) if i > 0 => 100,
                    Some(_) => 40,
                    None => 0,
                };
                if name == whole {
                    score += 80;
                }
                if moniker.as_ref() == Some(&whole) {
                    score += 60;
                }
                if tokens.len() > 1 {
                    if name.contains(&whole) {
                        score += 50;
                    }
                    // Só a primeira palavra: "desktop", "studio" e "windows" no fim são nomes de
                    // dezenas de apps sem relação com a busca.
                    if segs[1..].contains(first) || name == *first || moniker.as_ref() == Some(first) {
                        score += 30;
                    }
                }
                if is_translation(&p) {
                    score -= 5;
                }
                if p.name.to_lowercase().starts_with(first.as_str()) {
                    score += 5;
                }
                (score, p)
            })
            .collect();
        // Na mesma pontuação, `Python.Python.3.14`, `3.13`... ficam juntos, do mais novo para o mais
        // antigo; a família entra na posição do seu nome mais curto.
        let mut shortest: HashMap<(i64, String), usize> = HashMap::new();
        for (score, p) in &scored {
            let len = shortest.entry((*score, family(&p.id).0.to_lowercase())).or_insert(usize::MAX);
            *len = (*len).min(p.name.len());
        }
        let mut keyed: Vec<_> = scored
            .into_iter()
            .map(|(score, p)| {
                let (base, version) = family(&p.id);
                let (base, version) = (base.to_lowercase(), version.to_string());
                let key = (score, base);
                (shortest[&key], key.0, key.1, version, p)
            })
            .collect();
        keyed.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.cmp(&b.0))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| b.3.is_empty().cmp(&a.3.is_empty()))
                .then_with(|| compare(&b.3, &a.3))
                .then_with(|| a.4.id.cmp(&b.4.id))
        });
        Ok(keyed.into_iter().take(limit).map(|k| k.4).collect())
    }

    /// Pacotes do winget cujo nome, moniker ou fim do ID difere de `term` por um erro de digitação
    /// (uma ou duas letras). Serve só para sugerir: nunca escolha um deles sem perguntar.
    pub fn suggest(&self, term: &str, limit: usize) -> Result<Vec<CatalogPackage>> {
        let term: Vec<char> = squash(term).chars().collect();
        let max = match term.len() {
            0..=3 => return Ok(vec![]),
            4..=7 => 1,
            _ => 2,
        };
        let mut st = self.conn.prepare_cached(&format!("SELECT {COLS} FROM packages p WHERE {HASH_OK}"))?;
        let mut near: Vec<(usize, CatalogPackage)> = Vec::new();
        for r in st.query_map([], row_to_pkg)? {
            let p = r?.1;
            let texts = [p.moniker.as_deref(), Some(p.name.as_str()), p.id.rsplit('.').next()];
            let best = texts
                .into_iter()
                .flatten()
                .map(|s| squash(s).chars().collect::<Vec<char>>())
                .filter(|s| s.len().abs_diff(term.len()) <= max)
                .map(|s| typos(&s, &term))
                .min();
            if let Some(d) = best.filter(|d| *d <= max) {
                near.push((d, p));
            }
        }
        // Quem tem moniker costuma ser o app mais conhecido com aquele nome.
        near.sort_by(|(da, a), (db, b)| {
            let key = |p: &CatalogPackage| (p.moniker.is_none(), is_translation(p), p.id.len());
            da.cmp(db).then_with(|| key(a).cmp(&key(b))).then_with(|| a.id.cmp(&b.id))
        });
        Ok(near.into_iter().take(limit).map(|(_, p)| p).collect())
    }
}

/// Minúsculas e sem separadores: "Visual Studio Code" e `VisualStudioCode` ficam iguais.
fn squash(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '-' | '_' | '.') && !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// Separa a versão no fim do ID: `Python.Python.3.14` -> (`Python.Python`, `3.14`).
fn family(id: &str) -> (&str, &str) {
    let numeric = |s: &str| s.starts_with(|c: char| c.is_ascii_digit()) && s.chars().all(|c| c.is_ascii_digit() || c == '_');
    let mut base = id;
    while let Some((head, last)) = base.rsplit_once('.')
        && numeric(last)
    {
        base = head;
    }
    (base, id[base.len()..].trim_start_matches('.'))
}

/// `Mozilla.Firefox.af`, de nome "Mozilla Firefox (af)": o último trecho do ID é um idioma, repetido
/// no nome.
fn is_translation(p: &CatalogPackage) -> bool {
    translation(p).is_some()
}

/// O pacote principal e o idioma de uma tradução: `Mozilla.Firefox.af` -> (`Mozilla.Firefox`, `af`).
pub fn translation(p: &CatalogPackage) -> Option<(&str, &str)> {
    let (base, last) = p.id.rsplit_once('.')?;
    let lang = last.split('-').next().unwrap_or(last);
    (base.contains('.')
        && matches!(lang.len(), 2 | 3)
        && lang.bytes().all(|b| b.is_ascii_lowercase())
        && p.name.contains(&format!("({last})")))
    .then_some((base, last))
}

/// Distância de edição em que trocar duas letras vizinhas de lugar conta como um erro só.
fn typos(a: &[char], b: &[char]) -> usize {
    let mut before: Vec<usize> = Vec::new();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i];
        for j in 1..=b.len() {
            let mut d = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(before[j - 2] + 1);
            }
            cur.push(d);
        }
        before = std::mem::replace(&mut prev, cur);
    }
    prev[b.len()]
}

/// Garante um `index.db` local atualizado. Retorna o caminho do índice.
/// Se a rede falhar e já existir um índice, usa o antigo com um aviso.
pub async fn ensure_index(
    client: &reqwest::Client,
    paths: &Paths,
    src: &CatalogSource,
    max_age: Duration,
) -> Result<PathBuf> {
    let db = ensure_winget_index(client, paths, src, max_age).await?;
    crate::taps::refresh(paths, max_age).await;
    Ok(db)
}

async fn ensure_winget_index(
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
            eprintln!("{}", tr!("aviso: não foi possível atualizar o catálogo ({e:#}); usando o índice local existente", "warning: could not update the catalog ({e:#}); using the existing local index"));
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
    crate::taps::refresh(paths, Duration::ZERO).await;
    Ok(paths.index_db())
}

/// Depois de uma falha ao atualizar o índice, quanto tempo esperar antes de tentar de novo.
pub const REFRESH_BACKOFF: Duration = Duration::from_secs(30 * 60);

pub(crate) fn is_recent(p: &Path, within: Duration) -> bool {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok())
        .is_some_and(|age| age <= within)
}

async fn download_index(client: &reqwest::Client, paths: &Paths, src: &CatalogSource) -> Result<()> {
    let url = format!("{}/source2.msix", src.base_url.trim_end_matches('/'));
    let bytes = crate::net::get_bytes(client, &url).await?;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).context(ts!("source2.msix não é um ZIP válido", "source2.msix is not a valid ZIP"))?;
    let mut entry = zip.by_name("Public/index.db").context(ts!("Public/index.db ausente em source2.msix", "Public/index.db is missing from source2.msix"))?;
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
        return Err(e).context(ts!("extraindo index.db", "extracting index.db"));
    }
    // Valida o arquivo extraído (cabeçalho e estrutura) antes de substituir o índice bom.
    if let Err(e) = Catalog::open(&tmp).and_then(|c| c.quick_check()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.context(ts!("índice baixado é inválido", "the downloaded index is invalid")));
    }
    if let Err(e) = std::fs::rename(&tmp, paths.index_db()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).context(ts!("substituindo index.db", "replacing index.db"));
    }
    Ok(())
}
