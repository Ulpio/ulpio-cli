//! Binário `ulpio`: ponto de entrada fino que usa a biblioteca `ulpio`.

use ulpio::tr;
use ulpio::catalog::CatalogSource;
use ulpio::cli::{Cli, Command};
use ulpio::commands::install::{RealSystem, install};
use ulpio::commands::remove::{REMOVAL_WAIT, remove};
use ulpio::commands::repair::repair;
use ulpio::commands::restore::restore;
use ulpio::commands::tap::TapCommand;
use ulpio::commands::update::update;
use ulpio::paths::Paths;
use ulpio::resolve::{Chooser, NeverChooser, TerminalChooser};
use ulpio::ui::RealUi;

fn main() {
    // `bin\<alias>.exe` de um app portátil com DLLs: só repassa para o exe real.
    if let Some(code) = ulpio::shim::run_if_shim() {
        std::process::exit(code);
    }
    ulpio::lang::init();
    let just_updated = ulpio::selfupdate::take_updated_mark();
    let cli = Cli::parse_or_exit();
    let code = match run(cli, just_updated) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}", tr!("erro: {e:#}", "error: {e:#}"));
            1
        }
    };
    // Cancelado com Ctrl-C: o que terminou foi gravado, mas a execução foi interrompida.
    let code = if ulpio::cancel::requested() { ulpio::cancel::EXIT_INTERRUPTED } else { code };
    std::process::exit(code);
}

fn run(cli: Cli, just_updated: bool) -> anyhow::Result<i32> {
    let rt = tokio::runtime::Runtime::new()?;
    let command = cli.into_command();
    if !matches!(command, Command::Elevated { .. })
        && let Ok(exe) = std::env::current_exe()
    {
        ulpio::selfupdate::cleanup_old(&exe);
    }
    // Um comando que altera o estado por vez: o segundo ulpio espera o primeiro terminar.
    // Esses comandos também tratam o Ctrl-C (ver `ulpio::cancel`).
    let _lock = if changes_state(&command) {
        rt.spawn(ulpio::cancel::handle_ctrl_c());
        let paths = Paths::from_env()?;
        let lock = ulpio::lock::acquire(&paths, || eprintln!("{}", tr!(":: aguardando outro ulpio terminar...", ":: waiting for another ulpio to finish...")))?;
        // Antes de tudo: até as migrações e recuperações abaixo ficam para a versão nova.
        if updates_ulpio(&command, just_updated)
            && let Some(exe) = rt.block_on(ulpio::selfupdate::before_update(&paths, false, &RealUi::new()))
        {
            drop(lock);
            return ulpio::selfupdate::rerun(&exe);
        }
        // O cache e os logs não crescem para sempre: sai o que ninguém usa há um mês.
        ulpio::clean::clean(&paths, Some(ulpio::clean::KEEP), false);
        ulpio::sync::migrate_base(&paths)?;
        ulpio::exec::portable::recover_all(&paths);
        Some(lock)
    } else {
        None
    };
    match command {
        Command::Elevated { pipe, root, lang } => {
            // O helper pode rodar com a conta de outro administrador: vale o idioma de quem o abriu.
            ulpio::lang::set(lang);
            rt.block_on(ulpio::elevate::run_elevated_helper(&pipe, root))?;
            Ok(0)
        }
        Command::Export { file } => {
            let paths = Paths::from_env()?;
            ulpio::commands::export::export(&paths, file, &RealUi::new())
        }
        Command::Config { key, value } => {
            let paths = Paths::from_env()?;
            ulpio::commands::config::run_config(&paths, key, value, &RealUi::new())
        }
        Command::Clean { dry_run } => {
            let paths = Paths::from_env()?;
            ulpio::commands::clean::clean(&paths, dry_run, &RealUi::new())
        }
        Command::List { json } => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            rt.block_on(ulpio::commands::list::list(&paths, &src, json, &RealUi::new(), &RealSystem))
        }
        Command::Outdated { json } => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            rt.block_on(ulpio::commands::list::outdated(&paths, &src, json, &RealUi::new(), &RealSystem))
        }
        Command::Tap { command } => {
            let paths = Paths::from_env()?;
            rt.block_on(ulpio::commands::tap::tap(&paths, command, &RealUi::new()))
        }
        Command::History { pkg, limit, json } => {
            let paths = Paths::from_env()?;
            ulpio::commands::history::history(&paths, pkg.as_deref(), limit, json, &RealUi::new())
        }
        Command::Doctor => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            rt.block_on(ulpio::commands::doctor::doctor(&paths, &src, &RealUi::new(), &RealSystem))
        }
        Command::Completions { shell } => {
            clap_complete::generate(shell, &mut ulpio::cli::visible(), "ulpio", &mut std::io::stdout());
            Ok(0)
        }
        Command::Search(args) => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            rt.block_on(ulpio::commands::search::search(&paths, &src, args, &ulpio::select::user_locale(), &RealUi::new()))
        }
        Command::Info { pkg, versions, json } => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            // Um script não responde ao menu de escolha.
            let chooser: Box<dyn Chooser> = if json { Box::new(NeverChooser) } else { Box::new(TerminalChooser) };
            rt.block_on(ulpio::commands::info::info(&paths, &src, &pkg, versions, json, chooser.as_ref(), &RealUi::new(), &RealSystem))
        }
        Command::Adopt(args) => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            let chooser: Box<dyn Chooser> =
                if args.yes { Box::new(NeverChooser) } else { Box::new(TerminalChooser) };
            rt.block_on(ulpio::commands::adopt::adopt(&paths, &src, args, chooser.as_ref(), &RealUi::new(), &RealSystem))
        }
        Command::Forget { pkgs } => {
            let paths = Paths::from_env()?;
            ulpio::commands::adopt::forget(&paths, &pkgs, &RealUi::new())
        }
        Command::Pin { pkgs } => {
            let paths = Paths::from_env()?;
            ulpio::commands::pin::pin(&paths, &pkgs, true, &RealUi::new())
        }
        Command::Unpin { pkgs } => {
            let paths = Paths::from_env()?;
            ulpio::commands::pin::pin(&paths, &pkgs, false, &RealUi::new())
        }
        Command::Install(args) => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            let chooser: Box<dyn Chooser> =
                if args.yes { Box::new(NeverChooser) } else { Box::new(TerminalChooser) };
            let ui = RealUi::new();
            rt.block_on(install(&paths, &src, args, chooser.as_ref(), &ui, &RealSystem))
        }
        Command::Remove(args) => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            let chooser: Box<dyn Chooser> =
                if args.yes { Box::new(NeverChooser) } else { Box::new(TerminalChooser) };
            let ui = RealUi::new();
            rt.block_on(remove(&paths, &src, args, chooser.as_ref(), &ui, &RealSystem, REMOVAL_WAIT))
        }
        Command::Restore(args) => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            rt.block_on(restore(&paths, &src, args, &RealUi::new(), &RealSystem))
        }
        Command::Repair(args) => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            rt.block_on(repair(&paths, &src, args, &RealUi::new(), &RealSystem))
        }
        Command::Update(args) => {
            let paths = Paths::from_env()?;
            let src = CatalogSource::from_env();
            let chooser: Box<dyn Chooser> =
                if args.yes { Box::new(NeverChooser) } else { Box::new(TerminalChooser) };
            let ui = RealUi::new();
            if args.dry_run && args.includes_ulpio() {
                rt.block_on(ulpio::selfupdate::before_update(&paths, true, &ui));
            }
            rt.block_on(update(&paths, &src, args, chooser.as_ref(), &ui, &RealSystem))
        }
    }
}

/// O `update` de tudo, ou que cita o `ulpio`, também atualiza o próprio; o que cita outros pacotes mexe só neles.
fn updates_ulpio(c: &Command, just_updated: bool) -> bool {
    !just_updated && matches!(c, Command::Update(a) if a.includes_ulpio())
}

/// Comandos que gravam `packages.toml`, `config.toml`, aliases ou instalam/removem algo.
/// `--dry-run` só lê. O helper elevado roda sob a trava do processo que o abriu.
fn changes_state(c: &Command) -> bool {
    match c {
        Command::Install(a) => !a.dry_run,
        Command::Adopt(a) => !a.dry_run,
        Command::Forget { .. } => true,
        Command::Update(a) => !a.dry_run,
        Command::Remove(a) => !a.dry_run,
        Command::Restore(a) => !a.dry_run,
        Command::Repair(a) => !a.dry_run,
        Command::Clean { dry_run } => !dry_run,
        Command::Pin { .. } | Command::Unpin { .. } => true,
        Command::Tap { command } => matches!(command, Some(TapCommand::Add { .. } | TapCommand::Remove { .. })),
        Command::Config { value, .. } => value.is_some(),
        // Sem arquivo, grava a lista sincronizada (merge com a base).
        Command::Export { file } => file.is_none(),
        Command::List { .. }
        | Command::Outdated { .. }
        | Command::History { .. }
        | Command::Doctor
        | Command::Completions { .. }
        | Command::Search(_) | Command::Info { .. } | Command::Elevated { .. } => false,
    }
}
