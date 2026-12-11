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
