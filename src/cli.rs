//! Linha de comando (clap).

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::commands::install::InstallArgs;
use crate::commands::remove::RemoveArgs;
use crate::commands::repair::RepairArgs;
use crate::commands::restore::RestoreArgs;
use crate::commands::update::UpdateArgs;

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
    /// Atualiza os pacotes desatualizados (todos, ou os citados)
    Update(UpdateArgs),
    /// Desinstala pacotes em silêncio e os tira da lista
    Remove(RemoveArgs),
    /// Instala os pacotes de uma lista exportada (arquivo, URL ou o sync-path)
    Restore(RestoreArgs),
    /// Instala ou reinstala uma ferramenta externa (hoje: winget)
    Repair(RepairArgs),
    /// Fixa pacotes: `ulpio update` não os atualiza
    Pin {
        #[arg(required = true)]
        pkgs: Vec<String>,
    },
    /// Libera pacotes fixados para atualizar
    Unpin {
        #[arg(required = true)]
        pkgs: Vec<String>,
    },
    /// Lista os pacotes gerenciados com a versão instalada
    List,
    /// Procura pacotes no catálogo (marca os gerenciados)
    Search {
        #[arg(required = true)]
        terms: Vec<String>,
    },
    /// Mostra detalhes de um pacote
    Info {
        /// ID, moniker, nome ou alias
        pkg: String,
    },
    /// Exporta a lista de pacotes (TOML) para um arquivo, `-` (tela) ou o sync-path
    Export {
        /// Arquivo de destino; `-` imprime na tela
        file: Option<PathBuf>,
    },
    /// Mostra ou altera configurações (ex.: `ulpio config update-scope all`)
    Config {
        /// Chave (ex.: update-scope)
        key: Option<String>,
        /// Novo valor
        value: Option<String>,
    },
    /// Interno: helper elevado que atende o processo principal por um named pipe.
    #[command(name = "__elevated", hide = true)]
    Elevated {
        #[arg(long)]
        pipe: String,
        #[arg(long)]
        root: PathBuf,
    },
}
