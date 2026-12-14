//! Linha de comando (clap).

use std::path::PathBuf;

use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand};

use crate::commands::adopt::AdoptArgs;
use crate::commands::install::InstallArgs;
use crate::commands::remove::RemoveArgs;
use crate::commands::repair::RepairArgs;
use crate::commands::restore::RestoreArgs;
use crate::commands::search::SearchArgs;
use crate::commands::tap::TapCommand;
use crate::commands::update::UpdateArgs;
use crate::lang::{Lang, current};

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

/// A ajuda em inglês de cada comando e opção. O português é o comentário `///` de cada um.
const HELP_EN: &[(&str, &str)] = &[
    ("Gerenciador de pacotes para Windows baseado no catálogo do winget", "Package manager for Windows based on the winget catalog"),
    (
        "Sem subcomando, `ulpio` é `ulpio update` (aceita -y, --dry-run e --ignore-hash).",
        "Without a subcommand, `ulpio` is `ulpio update` (it takes -y, --dry-run and --ignore-hash).",
    ),
    ("Não pede confirmação nem escolha entre candidatos", "Do not ask for confirmation or to choose between candidates"),
    ("Não pede confirmação", "Do not ask for confirmation"),
    ("Mostra o plano e sai sem baixar nada", "Show the plan and exit without downloading anything"),
    ("Mostra o plano e sai sem desinstalar nada", "Show the plan and exit without uninstalling anything"),
    ("Mostra o plano e sai sem baixar nada nem gravar a lista", "Show the plan and exit without downloading anything or writing the list"),
    (
        "Tolera hash divergente: sem valores, vale para todos os pacotes do comando",
        "Accept a hash mismatch: without values, for every package in the command",
    ),
    ("Instala um ou mais pacotes", "Install one or more packages"),
    (
        "Pacotes (ID, moniker, nome ou alias); `pacote@versão` instala uma versão específica e a fixa",
        "Packages (ID, moniker, name or alias); `package@version` installs a specific version and pins it",
    ),
    ("Instala de novo mesmo o que já está instalado", "Install again even what is already installed"),
    ("Atualiza os pacotes desatualizados (todos, ou os citados)", "Update outdated packages (all of them, or the ones given)"),
    ("Pacotes (ID, moniker, nome ou alias); sem nenhum, atualiza todos", "Packages (ID, moniker, name or alias); with none, update all"),
    ("Desinstala pacotes em silêncio e os tira da lista", "Uninstall packages silently and take them off the list"),
    ("Pacotes (ID, moniker, nome ou alias)", "Packages (ID, moniker, name or alias)"),
    ("Passa a gerenciar programas que já estão no PC, sem instalar nada", "Start managing programs already on the PC, without installing anything"),
    (
        "Pacotes (ID, moniker, nome ou alias); sem nenhum, todos os programas do PC que o catálogo conhece",
        "Packages (ID, moniker, name or alias); with none, every program on the PC that the catalog knows",
    ),
    ("Mostra o que passaria a ser gerenciado, sem gravar nada", "Show what would be managed, without saving anything"),
    ("Tira pacotes da lista do Ulpio sem desinstalar", "Take packages off Ulpio's list without uninstalling them"),
    (
        "Instala os pacotes de uma lista exportada (arquivo, URL ou o sync-path)",
        "Install the packages of an exported list (file, URL or the sync-path)",
    ),
    ("Arquivo ou URL (https) da lista; sem valor, usa o sync-path", "File or URL (https) of the list; without a value, use the sync-path"),
    (
        "Repara o winget (instala ou reinstala) ou o catálogo (baixa o índice de novo)",
        "Repair winget (install or reinstall it) or the catalog (download the index again)",
    ),
    ("O que reparar", "What to repair"),
    ("Reinstala mesmo que o winget já funcione", "Reinstall even if winget already works"),
    ("Apaga os instaladores baixados e os logs", "Delete the downloaded installers and the logs"),
    ("Mostra quanto seria liberado, sem apagar nada", "Show how much would be freed, without deleting anything"),
    ("Fixa pacotes: `ulpio update` não os atualiza", "Pin packages: `ulpio update` does not update them"),
    ("Libera pacotes fixados para atualizar", "Unpin packages so they can be updated"),
    ("Lista os pacotes gerenciados com a versão instalada", "List the managed packages with their installed version"),
    ("Saída em JSON, para scripts", "JSON output, for scripts"),
    ("Mostra o que tem versão nova, sem atualizar nada", "Show what has a new version, without updating anything"),
    ("Lista, adiciona e remove taps (repositórios de terceiros com receitas)", "List, add and remove taps (third-party repositories with recipes)"),
    ("Adiciona uma tap: ulpio tap add usuário/repositório", "Add a tap: ulpio tap add user/repository"),
    ("Repositório do GitHub (usuário/repositório)", "GitHub repository (user/repository)"),
    ("Endereço de um .zip, se a tap não está no GitHub", "Address of a .zip, if the tap is not on GitHub"),
    ("Esquece uma tap; os pacotes instalados dela continuam no PC", "Forget a tap; the packages installed from it stay on the PC"),
    ("usuário/repositório", "user/repository"),
    ("Valida as receitas de uma pasta local (para quem publica uma tap)", "Check the recipes of a local folder (for tap publishers)"),
    ("Pasta que contém packages\\", "Folder that contains packages\\"),
    (
        "Mostra o que o Ulpio instalou, atualizou e removeu, do mais novo para o mais antigo",
        "Show what Ulpio installed, updated and removed, newest first",
    ),
    ("Só os pacotes com este texto no ID", "Only packages with this text in their ID"),
    ("Quantas alterações mostrar", "How many changes to show"),
    ("Confere a instalação do Ulpio e diz como corrigir os problemas", "Check the Ulpio installation and tell how to fix problems"),
    ("Gera o script que completa comandos com Tab no shell", "Generate the script that completes commands with Tab in the shell"),
    ("Shell de destino", "Target shell"),
    ("Procura pacotes no catálogo (marca os gerenciados)", "Search for packages in the catalog (marks the managed ones)"),
    (
        "Mostra todos os resultados, inclusive as traduções para outros idiomas",
        "Show every result, including the translations to other languages",
    ),
    ("Mostra detalhes de um pacote", "Show the details of a package"),
    ("ID, moniker, nome ou alias", "ID, moniker, name or alias"),
    (
        "Lista as versões que o catálogo tem (para `ulpio install pacote@versão`)",
        "List the versions in the catalog (for `ulpio install package@version`)",
    ),
    (
        "Exporta a lista de pacotes (TOML) para um arquivo, `-` (tela) ou o sync-path",
        "Export the package list (TOML) to a file, `-` (screen) or the sync-path",
    ),
    ("Arquivo de destino; `-` imprime na tela", "Target file; `-` prints it on the screen"),
    (
        "Mostra ou altera configurações (ex.: `ulpio config update-scope all`)",
        "Show or change settings (e.g. `ulpio config update-scope all`)",
    ),
    ("Chave (ex.: update-scope)", "Key (e.g. update-scope)"),
    ("Novo valor", "New value"),
];

fn help_en(pt: Option<&clap::builder::StyledStr>) -> Option<&'static str> {
    let pt = pt?.to_string();
    HELP_EN.iter().find(|(p, _)| *p == pt).map(|(_, en)| *en)
}

fn in_english(mut c: clap::Command) -> clap::Command {
    if let Some(t) = help_en(c.get_about()) {
        c = c.about(t);
    }
    if let Some(t) = help_en(c.get_after_help()) {
        c = c.after_help(t);
    }
    c.mut_args(|a| match help_en(a.get_help()) {
        Some(t) => a.help(t),
        None => a,
    })
    .mut_subcommands(in_english)
}

/// A linha de comando, com a ajuda no idioma atual.
pub fn command() -> clap::Command {
    match current() {
        Lang::Pt => Cli::command(),
        Lang::En => in_english(Cli::command()),
    }
}

/// Ajuda ou erro da linha de comando, com as cores do clap e no idioma atual.
pub fn message(e: &clap::Error) -> String {
    let text = e.render().ansi().to_string();
    if current() == Lang::En {
        return text;
    }
    // "Uso:" é mais curto que "Usage:": a segunda forma de uso continua embaixo da primeira.
    let name = text.find("Usage:").map(|i| &text[i..]).and_then(|u| u.lines().nth(1)).filter(|l| l.contains("ulpio"));
    let text = match name {
        Some(l) => text.replacen(l, l.strip_prefix("  ").unwrap_or(l), 1),
        None => text,
    };
    CLAP_PT.iter().fold(text, |t, (en, pt)| t.replace(en, pt))
}

impl Cli {
    /// Como `Cli::try_parse_from`, com a ajuda no idioma atual.
    pub fn read_from<I, T>(argv: I) -> Result<Cli, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        Cli::from_arg_matches(&command().try_get_matches_from(argv)?)
    }

    /// Como `Cli::parse`, com as mensagens no idioma atual.
    pub fn parse_or_exit() -> Cli {
        Cli::read_from(std::env::args_os()).unwrap_or_else(|e| {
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
    let all = command();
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
    Search(SearchArgs),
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
        #[arg(long, value_parser = |s: &str| Lang::parse(s).ok_or("pt | en"))]
        lang: Lang,
    },
}
