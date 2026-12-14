//! Linha de comando (clap).

use std::path::PathBuf;

use clap::{Args, CommandFactory, Parser, Subcommand};

use crate::commands::adopt::AdoptArgs;
use crate::commands::install::InstallArgs;
use crate::commands::remove::RemoveArgs;
use crate::commands::repair::RepairArgs;
use crate::commands::restore::RestoreArgs;
use crate::commands::tap::TapCommand;
use crate::commands::update::UpdateArgs;

#[derive(Debug, Parser)]
#[command(
    name = "ulpio",
    bin_name = "ulpio",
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

/// Textos fixos do clap, que não tem tradução própria. As frases mais longas vêm antes das que
/// estão contidas nelas.
const CLAP_PT: &[(&str, &str)] = &[
    ("Print this message or the help of the given subcommand(s)", "Mostra esta ajuda ou a de um comando"),
    ("Print help (see a summary with '-h')", "Mostra esta ajuda (resumida com '-h')"),
    ("Print help (see more with '--help')", "Mostra esta ajuda (completa com '--help')"),
    ("Print help", "Mostra esta ajuda"),
    ("Print version", "Mostra a versão"),
    ("Usage:", "Uso:"),
    ("Commands:", "Comandos:"),
    ("Arguments:", "Argumentos:"),
    ("Options:", "Opções:"),
    ("[OPTIONS]", "[OPÇÕES]"),
    ("<COMMAND>", "<COMANDO>"),
    ("[COMMAND]", "[COMANDO]"),
    ("Possible values:", "Valores possíveis:"),
    ("[possible values:", "[valores possíveis:"),
    ("[default:", "[padrão:"),
    ("For more information, try '", "Para mais detalhes, use '"),
    ("error:", "erro:"),
    ("tip:", "dica:"),
    ("the following required arguments were not provided:", "faltou informar:"),
    ("unrecognized subcommand '", "comando desconhecido '"),
    ("some similar subcommands exist:", "comandos parecidos:"),
    ("a similar subcommand exists:", "comando parecido:"),
    ("some similar arguments exist:", "opções parecidas:"),
    ("a similar argument exists:", "opção parecida:"),
    ("a similar value exists:", "valor parecido:"),
    ("some similar values exist:", "valores parecidos:"),
    ("unexpected argument '", "opção ou argumento inesperado '"),
    ("' found\n", "'\n"),
    ("to pass '", "para usar '"),
    ("' as a value, use '", "' como valor, escreva '"),
    ("invalid value '", "valor inválido '"),
    ("' for '", "' para '"),
    ("the subcommand '", "o comando '"),
    ("the argument '", "a opção '"),
    ("' cannot be used with '", "' não pode ser usado com '"),
    ("' cannot be used multiple times", "' só pode aparecer uma vez"),
];

/// Ajuda ou erro da linha de comando, com as cores do clap e em português.
pub fn message(e: &clap::Error) -> String {
    let text = e.render().ansi().to_string();
    // "Uso:" é mais curto que "Usage:": a segunda forma de uso continua embaixo da primeira.
    let name = text.find("Usage:").map(|i| &text[i..]).and_then(|u| u.lines().nth(1)).filter(|l| l.contains("ulpio"));
    let text = match name {
        Some(l) => text.replacen(l, l.strip_prefix("  ").unwrap_or(l), 1),
        None => text,
    };
    CLAP_PT.iter().fold(text, |t, (en, pt)| t.replace(en, pt))
}

impl Cli {
    /// Como `Cli::parse`, com as mensagens em português.
    pub fn parse_or_exit() -> Cli {
        Cli::try_parse().unwrap_or_else(|e| {
            if e.use_stderr() {
                anstream::eprint!("{}", message(&e));
            } else {
                anstream::print!("{}", message(&e));
            }
            std::process::exit(e.exit_code())
        })
    }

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
    /// Passa a gerenciar programas que já estão no PC, sem instalar nada
    Adopt(AdoptArgs),
    /// Tira pacotes da lista do Ulpio sem desinstalar
    Forget {
        #[arg(required = true)]
        pkgs: Vec<String>,
    },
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
    /// Mostra o que o Ulpio instalou, atualizou e removeu, do mais novo para o mais antigo
    History {
        /// Só os pacotes com este texto no ID
        pkg: Option<String>,
        /// Quantas alterações mostrar
        #[arg(short = 'n', long = "limit", value_name = "N", default_value_t = crate::commands::history::DEFAULT_LIMIT)]
        limit: usize,
        /// Saída em JSON, para scripts
        #[arg(long)]
        json: bool,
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
