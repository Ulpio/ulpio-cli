mod common;

use std::io::Write;
use std::time::Duration;

use common::fixture_catalog;
use ulpio::catalog::CatalogSource;
use ulpio::catalog::index::{Catalog, ensure_index};
use ulpio::paths::Paths;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[test]
fn id_lookup_is_case_insensitive() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    assert_eq!(cat.find_by_id("discord.DISCORD").unwrap().unwrap().id, "Discord.Discord");
    assert!(cat.find_by_id("nope.nope").unwrap().is_none());
}

#[test]
fn ids_by_pfn_ignores_case() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    assert_eq!(cat.ids_by_pfn("Microsoft.WindowsTerminal_8wekyb3d8bbwe").unwrap(), vec!["Microsoft.WindowsTerminal"]);
    assert!(cat.ids_by_pfn("Nope_8wekyb3d8bbwe").unwrap().is_empty());
}

#[test]
fn moniker_ignores_hyphens() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    assert_eq!(cat.find_by_moniker("claude-code").unwrap()[0].id, "Anthropic.ClaudeCode");
}

#[test]
fn version_data_url_uses_hash_prefix() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    let pkg = cat.find_by_id("Discord.Discord").unwrap().unwrap();
    assert_eq!(
        pkg.version_data_url(&CatalogSource::default().base_url),
        "https://cdn.winget.microsoft.com/cache/packages/Discord.Discord/a45c99ea/versionData.mszyml"
    );
}

#[test]
fn search_falls_back_to_any_token() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    let ids: Vec<_> = cat.search("claude-desktop", 10).unwrap().into_iter().map(|p| p.id).collect();
    assert!(ids.contains(&"Anthropic.Claude".to_string()));
}

#[test]
fn search_golang_finds_go() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    assert!(cat.search("golang", 10).unwrap().iter().any(|p| p.id == "GoLang.Go"));
}

#[test]
fn search_ranks_exact_segment_first() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    let r = cat.search("golang", 10).unwrap();
    assert!(r.iter().any(|p| p.id == "Foo.GolangCILint"));
    assert_eq!(r[0].id, "GoLang.Go");
    assert_eq!(cat.search("sqlite", 10).unwrap()[0].id, "SQLite.SQLite");
}

#[test]
fn search_all_tokens_and_tags_and_commands() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    // todos os tokens: "claude" + "code"
    let ids: Vec<_> = cat.search("claude code", 10).unwrap().into_iter().map(|p| p.id).collect();
    assert_eq!(ids[0], "Anthropic.ClaudeCode");
    // comando
    assert!(cat.search("sqlite3", 10).unwrap().iter().any(|p| p.id == "SQLite.SQLite"));
    // tag
    assert!(cat.search("database", 10).unwrap().iter().any(|p| p.id == "SQLite.SQLite"));
    // limite
    assert_eq!(cat.search("sqlite", 1).unwrap().len(), 1);
}

#[test]
fn search_is_safe_against_injection_and_wildcards() {
    let d = tempfile::tempdir().unwrap();
    let cat = fixture_catalog(d.path());
    assert!(cat.search("x'OR'1'='1", 10).unwrap().is_empty());
    assert!(cat.search("\"; DROP TABLE packages;--", 10).unwrap().is_empty());
    assert!(cat.find_by_id("x' OR 1=1--").unwrap().is_none());
    assert!(cat.search("%", 10).unwrap().is_empty());
    assert!(cat.search("_", 10).unwrap().is_empty());
}

#[test]
fn open_rejects_wrong_major_version() {
    let d = tempfile::tempdir().unwrap();
    let p = common::build_index_db(d.path());
    rusqlite::Connection::open(&p)
        .unwrap()
        .execute("UPDATE metadata SET value='3' WHERE name='majorVersion'", [])
        .unwrap();
    assert!(Catalog::open(&p).is_err());
}

fn make_msix(db: &[u8]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut zw = zip::ZipWriter::new(&mut buf);
    zw.start_file("Public/index.db", zip::write::SimpleFileOptions::default()).unwrap();
    zw.write_all(db).unwrap();
    zw.finish().unwrap();
    buf.into_inner()
}

#[tokio::test]
async fn ensure_index_downloads_once_then_reuses_fresh() {
    let src_dir = tempfile::tempdir().unwrap();
    let db_bytes = std::fs::read(common::build_index_db(src_dir.path())).unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/source2.msix"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(make_msix(&db_bytes)))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(root.path().to_path_buf());
    let src = CatalogSource { base_url: server.uri() };
    let client = reqwest::Client::new();

    let p = ensure_index(&client, &paths, &src, Duration::from_secs(3600)).await.unwrap();
    assert_eq!(p, paths.index_db());
    assert_eq!(std::fs::read(&p).unwrap(), db_bytes);
    assert!(!paths.catalog_dir().join("index.db.tmp").exists());
    Catalog::open(&p).unwrap();

    // recente: não baixa de novo (expect(1) verifica ao fim)
    ensure_index(&client, &paths, &src, Duration::from_secs(3600)).await.unwrap();
}

#[tokio::test]
async fn ensure_index_falls_back_to_stale_on_network_failure() {
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(root.path().to_path_buf());
    let db = common::build_index_db(&paths.catalog_dir());
    let server = MockServer::start().await; // sem mocks: responde 404
    let src = CatalogSource { base_url: server.uri() };
    let p = ensure_index(&reqwest::Client::new(), &paths, &src, Duration::ZERO).await.unwrap();
    assert_eq!(p, db);

    // sem índice e sem rede: erro
    let root2 = tempfile::tempdir().unwrap();
    let paths2 = Paths::with_root(root2.path().to_path_buf());
    assert!(ensure_index(&reqwest::Client::new(), &paths2, &src, Duration::ZERO).await.is_err());
}

/// Verificação manual contra o índice real: `ULPIO_REAL_INDEX=<caminho> cargo test -- --ignored`.
#[test]
#[ignore]
fn real_index_sanity() {
    let Some(p) = std::env::var_os("ULPIO_REAL_INDEX") else { return };
    let cat = Catalog::open(std::path::Path::new(&p)).unwrap();
    let t = std::time::Instant::now();
    let r = cat.search("golang", 3).unwrap();
    eprintln!("golang took {:?}: {:?}", t.elapsed(), r.iter().map(|p| &p.id).collect::<Vec<_>>());
    assert!(r.iter().any(|p| p.id == "GoLang.Go"));
    let t = std::time::Instant::now();
    let r = cat.search("claude-desktop", 10).unwrap();
    eprintln!("claude-desktop took {:?}: {:?}", t.elapsed(), r.iter().map(|p| &p.id).collect::<Vec<_>>());
    assert!(r.iter().any(|p| p.id == "Anthropic.Claude"));
    let t = std::time::Instant::now();
    let r = cat.search("sqlite", 10).unwrap();
    eprintln!("sqlite took {:?}: {:?}", t.elapsed(), r.iter().map(|p| &p.id).collect::<Vec<_>>());
    assert_eq!(r[0].id, "SQLite.SQLite");
    assert!(cat.find_by_moniker("claude-code").unwrap().iter().any(|p| p.id == "Anthropic.ClaudeCode"));
}

#[tokio::test]
async fn ensure_index_keeps_old_index_when_download_is_garbage() {
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(root.path().to_path_buf());
    let db = common::build_index_db(&paths.catalog_dir());
    let before = std::fs::read(&db).unwrap();
    let mtime = std::fs::metadata(&db).unwrap().modified().unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/source2.msix"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(make_msix(b"this is not a sqlite database at all")))
        .expect(2)
        .mount(&server)
        .await;
    let src = CatalogSource { base_url: server.uri() };
    let p = ensure_index(&reqwest::Client::new(), &paths, &src, Duration::ZERO).await.unwrap();
    assert_eq!(p, db);
    assert_eq!(std::fs::read(&db).unwrap(), before);
    assert_eq!(std::fs::metadata(&db).unwrap().modified().unwrap(), mtime);
    assert!(!paths.catalog_dir().join("index.db.tmp").exists());
    Catalog::open(&db).unwrap();

    // sem índice anterior: erro
    let root2 = tempfile::tempdir().unwrap();
    let paths2 = Paths::with_root(root2.path().to_path_buf());
    assert!(ensure_index(&reqwest::Client::new(), &paths2, &CatalogSource { base_url: server.uri() }, Duration::ZERO).await.is_err());
    assert!(!paths2.catalog_dir().join("index.db.tmp").exists());
}

/// Offline: depois de uma falha, os próximos comandos usam o índice antigo sem tentar baixar de novo.
#[tokio::test]
async fn failed_refresh_backs_off() {
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(root.path().to_path_buf());
    let db = common::build_index_db(&paths.catalog_dir());
    let server = MockServer::start().await;
    Mock::given(method("GET")).and(path("/source2.msix")).respond_with(ResponseTemplate::new(503)).expect(1).mount(&server).await;
    let src = CatalogSource { base_url: server.uri() };
    let client = reqwest::Client::new();
    assert_eq!(ensure_index(&client, &paths, &src, Duration::ZERO).await.unwrap(), db);
    assert_eq!(ensure_index(&client, &paths, &src, Duration::ZERO).await.unwrap(), db);
}

/// Índice local corrompido (disco, antivírus): é descartado e baixado de novo, mesmo recente.
#[tokio::test]
async fn corrupt_local_index_is_replaced_even_when_fresh() {
    let src_dir = tempfile::tempdir().unwrap();
    let db_bytes = std::fs::read(common::build_index_db(src_dir.path())).unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/source2.msix"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(make_msix(&db_bytes)))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(root.path().to_path_buf());
    std::fs::create_dir_all(paths.catalog_dir()).unwrap();
    std::fs::write(paths.index_db(), b"lixo").unwrap();
    // Também com o backoff de uma falha recente ativo.
    std::fs::write(paths.catalog_dir().join("index.failed"), b"").unwrap();
    let src = CatalogSource { base_url: server.uri() };
    let p = ensure_index(&reqwest::Client::new(), &paths, &src, Duration::from_secs(3600)).await.unwrap();
    Catalog::open(&p).unwrap();
}

/// `ulpio repair catalog`: baixa agora, ignorando idade e backoff.
#[tokio::test]
async fn refresh_index_ignores_age_and_backoff() {
    let src_dir = tempfile::tempdir().unwrap();
    let db_bytes = std::fs::read(common::build_index_db(src_dir.path())).unwrap();
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/source2.msix"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(make_msix(&db_bytes)))
        .expect(1)
        .mount(&server)
        .await;
    let root = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(root.path().to_path_buf());
    common::build_index_db(&paths.catalog_dir());
    let failed = paths.catalog_dir().join("index.failed");
    std::fs::write(&failed, b"").unwrap();
    let src = CatalogSource { base_url: server.uri() };
    ulpio::catalog::index::refresh_index(&reqwest::Client::new(), &paths, &src).await.unwrap();
    assert!(!failed.exists());
    assert_eq!(std::fs::read(paths.index_db()).unwrap(), db_bytes);
}
