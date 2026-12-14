//! Parse da linha de comando: `ulpio` sem subcomando é `ulpio update` com as mesmas flags globais.

use clap::Parser;
use ulpio::cli::{Cli, Command};

fn update_args(argv: &[&str]) -> ulpio::commands::update::UpdateArgs {
    let cli = Cli::try_parse_from(argv).unwrap();
    match cli.into_command() {
        Command::Update(a) => a,
        c => panic!("{c:?}"),
    }
}

#[test]
fn bare_ulpio_is_update() {
    let a = update_args(&["ulpio"]);
    assert!(a.pkgs.is_empty() && !a.yes && !a.dry_run && a.ignore_hash.is_none());
}

#[test]
fn bare_ulpio_accepts_yes_and_dry_run() {
    assert!(update_args(&["ulpio", "-y"]).yes);
    assert!(update_args(&["ulpio", "--yes"]).yes);
    assert!(update_args(&["ulpio", "--dry-run"]).dry_run);
    let a = update_args(&["ulpio", "-y", "--dry-run"]);
    assert!(a.yes && a.dry_run);
}

#[test]
fn bare_ulpio_accepts_ignore_hash() {
    assert_eq!(update_args(&["ulpio", "--ignore-hash"]).ignore_hash, Some(vec![]));
}

#[test]
fn subcommands_keep_their_own_flags() {
    let cli = Cli::try_parse_from(["ulpio", "install", "git", "-y"]).unwrap();
    assert!(matches!(cli.into_command(), Command::Install(a) if a.yes && a.pkgs == ["git"]));
    let a = update_args(&["ulpio", "update", "git", "--dry-run"]);
    assert!(a.dry_run && a.pkgs == ["git"]);
}

#[test]
fn unknown_word_is_not_taken_as_package() {
    // Um subcomando digitado errado não pode virar `update instal git`.
    assert!(Cli::try_parse_from(["ulpio", "instal", "git"]).is_err());
}

/// Ajuda e erros saem em português. Se uma atualização do clap mudar um texto, a tradução dele
/// deixa de valer e este teste acusa.
#[test]
fn help_and_errors_are_in_portuguese() {
    let english = [
        "Usage", "Commands", "Arguments", "Options", "OPTIONS", "COMMAND", "Print", "ossible values", "error:", "tip:",
        "For more", "required", "unrecognized", "similar sub", "similar arg", "similar val", "unexpected", " found", "to pass",
        "as a value", "invalid value", " for ", "the sub", "the arg", "cannot",
    ];
    let mut cases: Vec<Vec<String>> = [
        "--help", "-h", "--version", "help install", "tap --help", "tap add --help", "repair --help", "repair -h",
        "completions --help", "instal git", "lisst", "install", "repair", "repair wingt", "install --foo git", "update --dry",
        "completions foo", "completions bas", "--dry-run install git", "-y -y", "-x",
    ]
    .iter()
    .map(|s| s.split(' ').map(String::from).collect())
    .collect();
    for c in ulpio::cli::visible().get_subcommands() {
        cases.push(vec![c.get_name().to_string(), "--help".to_string()]);
    }
    for args in cases {
        let argv = std::iter::once("ulpio".to_string()).chain(args.clone());
        let e = Cli::try_parse_from(argv).expect_err(&args.join(" "));
        let text = ulpio::cli::message(&e);
        for en in english {
            assert!(!text.contains(en), "ulpio {}: \"{en}\" em\n{text}", args.join(" "));
        }
    }
}

/// Editor, produto e versão gravados no exe pelo `build.rs`.
#[test]
fn exe_says_who_it_is() {
    let script = format!(
        "$v = (Get-Item '{}').VersionInfo; \"$($v.CompanyName)|$($v.ProductName)|$($v.OriginalFilename)|$($v.ProductVersion)\"",
        env!("CARGO_BIN_EXE_ulpio")
    );
    let out = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(text.trim(), format!("Ulpio Netto|Ulpio|ulpio.exe|{}", env!("CARGO_PKG_VERSION")));
}
