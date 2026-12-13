//! Linha de comando (clap).

use std::path::PathBuf;

use clap::{Args, CommandFactory, Parser, Subcommand};

use crate::commands::install::InstallArgs;
use crate::commands::remove::RemoveArgs;
use crate::commands::repair::RepairArgs;
use crate::commands::restore::RestoreArgs;
use crate::commands::tap::TapCommand;
use crate::commands::update::UpdateArgs;

#[derive(Debug, Parser)]
#[command(
    name = "ulpio",
    version,
    about = "Gerenciador de pacotes para Windows baseado no catálogo do winget",
    after_help = "Sem subcomando, `ulpio` é `ulpio update` (aceita -y, --dry-run e --ignore-hash).",
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[command(flatten)]
    pub update: BareUpdateFlags,
}

/// Flags de `ulpio` sem subcomando (= `ulpio update`). Sem pacotes posicionais: uma palavra
/// solta é subcomando (um `ulpio instal git` errado não vira `update`).
#[derive(Debug, Args)]
pub struct BareUpdateFlags {
    /// Não pede confirmação nem escolha entre candidatos
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Mostra o plano e sai sem baixar nada
    #[arg(long)]
    pub dry_run: bool,
    /// Tolera hash divergente: sem valores, vale para todos os pacotes do comando
    #[arg(long, num_args = 0.., value_name = "IDS")]
    pub ignore_hash: Option<Vec<String>>,
}

impl Cli {
    /// O subcomando dado ou, sem nenhum, `update` com as flags de `ulpio`.
    pub fn into_command(self) -> Command {
        let f = self.update;
        self.command.unwrap_or(Command::Update(UpdateArgs {
            pkgs: Vec::new(),
            yes: f.yes,
            dry_run: f.dry_run,
            ignore_hash: f.ignore_hash,
        }))
    }
}

/// A linha de comando sem os subcomandos internos: o clap_complete os incluiria no Tab.
pub fn visible() -> clap::Command {
    let all = Cli::command();
    clap::Command::new("ulpio")
        .version(env!("CARGO_PKG_VERSION"))
        .args(all.get_arguments().cloned())
        .subcommands(all.get_subcommands().filter(|c| !c.is_hide_set()).cloned())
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
    /// Repara o winget (instala ou reinstala) ou o catálogo (baixa o índice de novo)
    Repair(RepairArgs),
    /// Apaga os instaladores baixados e os logs
    Clean {
        /// Mostra quanto seria liberado, sem apagar nada
        #[arg(long)]
        dry_run: bool,
    },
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
    List {
        /// Saída em JSON, para scripts
        #[arg(long)]
        json: bool,
    },
    /// Mostra o que tem versão nova, sem atualizar nada
    Outdated {
        /// Saída em JSON, para scripts
        #[arg(long)]
        json: bool,
    },
    /// Lista, adiciona e remove taps (repositórios de terceiros com receitas)
    Tap {
        #[command(subcommand)]
        command: Option<TapCommand>,
    },
    /// Confere a instalação do Ulpio e diz como corrigir os problemas
    Doctor,
    /// Gera o script que completa comandos com Tab no shell
    Completions {
        /// Shell de destino
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Procura pacotes no catálogo (marca os gerenciados)
    Search {
        #[arg(required = true)]
        terms: Vec<String>,
        /// Saída em JSON, para scripts
        #[arg(long)]
        json: bool,
    },
    /// Mostra detalhes de um pacote
    Info {
        /// ID, moniker, nome ou alias
        pkg: String,
        /// Lista as versões que o catálogo tem (para `ulpio install pacote@versão`)
        #[arg(long)]
        versions: bool,
        /// Saída em JSON, para scripts
        #[arg(long)]
        json: bool,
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
