#![allow(dead_code)]
//! Utilidades de teste compartilhadas: constrói um `index.db` mínimo (schema v2 do winget).

use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};
use ulpio::catalog::index::Catalog;

pub const DISCORD_HASH_PREFIX: [u8; 4] = [0xa4, 0x5c, 0x99, 0xea];

fn hash_for(i: u8) -> Vec<u8> {
    let mut h = vec![i; 32];
    if i == 1 {
        h[..4].copy_from_slice(&DISCORD_HASH_PREFIX);
    }
    h
}

/// Cria `index.db` em `dir` (v2) e devolve o caminho.
pub fn build_index_db(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("index.db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE packages(rowid INTEGER PRIMARY KEY, id TEXT NOT NULL, name TEXT NOT NULL,
            moniker TEXT, latest_version TEXT NOT NULL, arp_min_version TEXT, arp_max_version TEXT, hash BLOB);
         CREATE TABLE tags2(rowid INTEGER PRIMARY KEY, tag TEXT NOT NULL);
         CREATE TABLE tags2_map(tag INT64 NOT NULL, package INT64 NOT NULL, PRIMARY KEY(tag, package)) WITHOUT ROWID;
         CREATE TABLE commands2(rowid INTEGER PRIMARY KEY, command TEXT NOT NULL);
         CREATE TABLE commands2_map(command INT64 NOT NULL, package INT64 NOT NULL, PRIMARY KEY(command, package)) WITHOUT ROWID;
         CREATE TABLE metadata(name TEXT PRIMARY KEY, value TEXT) WITHOUT ROWID;
         INSERT INTO metadata VALUES('majorVersion','2'),('minorVersion','0');",
    )
    .unwrap();
    let pkgs: [(&str, &str, Option<&str>, &str); 10] = [
        ("Discord.Discord", "Discord", Some("discord"), "1.0.9"),
        ("Anthropic.ClaudeCode", "Claude Code", Some("claudecode"), "2.0.0"),
        ("Anthropic.Claude", "Claude", Some("claude"), "1.5.0"),
        ("GoLang.Go", "Go", Some("go"), "1.22.0"),
        ("SQLite.SQLite", "SQLite", None, "3.45.0"),
        ("DBBrowserForSQLite.DBBrowserForSQLite", "DB Browser for SQLite", None, "3.12.2"),
        ("Foo.GolangCILint", "Golang CI Lint", Some("golangci-lint"), "1.0.0"),
        ("Microsoft.VisualStudioCode", "Visual Studio Code", Some("vscode"), "1.90.0"),
        ("Discord.Discord.arm64", "Discord (ARM64)", None, "1.0.9"),
        ("Microsoft.WindowsTerminal", "Windows Terminal", None, "1.25.0"),
    ];
    for (i, (id, name, mon, ver)) in pkgs.iter().enumerate() {
        let n = (i + 1) as u8;
        conn.execute(
            "INSERT INTO packages(rowid,id,name,moniker,latest_version,hash) VALUES(?1,?2,?3,?4,?5,?6)",
            params![n as i64, id, name, mon, ver, hash_for(n)],
        )
        .unwrap();
    }
    conn.execute_batch(
        "INSERT INTO tags2(rowid,tag) VALUES(1,'chat'),(2,'ai'),(3,'database');
         INSERT INTO tags2_map VALUES(1,1),(2,2),(2,3),(3,5),(3,6);
         INSERT INTO commands2(rowid,command) VALUES(1,'claude'),(2,'go'),(3,'sqlite3');
         INSERT INTO commands2_map VALUES(1,2),(2,4),(3,5);
         CREATE TABLE productcodes2(productcode TEXT NOT NULL, package INT64 NOT NULL, PRIMARY KEY(productcode, package)) WITHOUT ROWID;
         CREATE TABLE pfns2(pfn TEXT NOT NULL, package INT64 NOT NULL, PRIMARY KEY(pfn, package)) WITHOUT ROWID;
         CREATE TABLE norm_names2(norm_name TEXT NOT NULL, package INT64 NOT NULL, PRIMARY KEY(norm_name, package)) WITHOUT ROWID;
         CREATE TABLE norm_publishers2(norm_publisher TEXT NOT NULL, package INT64 NOT NULL, PRIMARY KEY(norm_publisher, package)) WITHOUT ROWID;
         INSERT INTO productcodes2 VALUES('discord',1),('discord',9),('{9febb373-7c3f-4693-a296-bebb83edf4a4}',4);
         INSERT INTO pfns2 VALUES('microsoft.windowsterminal_8wekyb3d8bbwe',10);
         INSERT INTO norm_names2 VALUES('visualstudiocode',8),('microsoftvisualstudiocode',8),('claude',3);
         INSERT INTO norm_publishers2 VALUES('microsoft',8),('anthropic',3);",
    )
    .unwrap();
    path
}

pub fn fixture_catalog(dir: &Path) -> Catalog {
    Catalog::open(&build_index_db(dir)).unwrap()
}
