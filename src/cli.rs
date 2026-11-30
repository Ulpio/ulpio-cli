//! Linha de comando (clap).

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::commands::install::InstallArgs;

#[derive(Debug, Parser)]
#[command(name = "ulpio", version, about = "Gerenciador de pacotes para Windows baseado no catálogo do winget")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Instala um ou mais pacotes
    Install(InstallArgs),
    /// Interno: helper elevado que atende o processo principal por um named pipe.
    #[command(name = "__elevated", hide = true)]
    Elevated {
        #[arg(long)]
        pipe: String,
        #[arg(long)]
        root: PathBuf,
    },
}
