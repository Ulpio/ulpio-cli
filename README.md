# Ulpio

Ulpio é um gerenciador de pacotes de linha de comando para Windows, escrito em Rust e construído sobre o catálogo do winget. Ele permite instalar, atualizar e remover programas a partir de um único comando, mantendo um registro local do que foi instalado. O design completo está em [docs/superpowers/specs/2026-11-30-ulpio-design.md](docs/superpowers/specs/2026-11-30-ulpio-design.md).

## Instalação

No PowerShell, sem precisar de administrador:

```powershell
irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
```

O script baixa o `ulpio.exe` da última release, confere o SHA256, instala em `%LOCALAPPDATA%\ulpio\bin` e acrescenta essa pasta ao `Path` do usuário. Depois, abra um novo terminal e use, por exemplo, `ulpio install git vscode`. Para atualizar o Ulpio e seus pacotes, rode `ulpio update`.

## Comandos

| Comando | O que faz |
|---|---|
| `ulpio` / `ulpio update [pacotes...]` | Atualiza os pacotes desatualizados (todos no escopo configurado, ou só os citados) e o próprio Ulpio |
| `ulpio install <pacotes...>` | Instala um ou mais pacotes (ID, moniker, nome ou alias) |
| `ulpio remove <pacotes...>` | Desinstala em silêncio e tira da lista |
| `ulpio search <termo>` | Procura no catálogo e marca os pacotes gerenciados |
| `ulpio info <pacote>` | Detalhes: versões instalada e disponível, pin, descrição, editor, site e licença |
| `ulpio list` | Lista os pacotes gerenciados com a versão realmente instalada |
| `ulpio pin <pacotes...>` / `ulpio unpin <pacotes...>` | Impede (ou volta a permitir) que o `update` mexa no pacote; com `update-scope all`, também aceita o ID de um app que o Ulpio não gerencia |
| `ulpio export [arquivo]` | Exporta a lista de pacotes (TOML); `-` imprime na tela; sem arquivo, usa o sync-path |
| `ulpio restore [arquivo\|url]` | Instala o que falta de uma lista exportada; sem valor, usa o sync-path |
| `ulpio config [chave] [valor]` | Mostra ou altera configurações: `update-scope` (`ulpio`/`all`), `downloads`, `sync-path` |
| `ulpio clean [--dry-run]` | Apaga os instaladores baixados e os logs (os com mais de 30 dias saem sozinhos) |
| `ulpio repair winget [--force]` | Instala (ou, com `--force`, reinstala) o winget (App Installer) pelo próprio Ulpio |
| `ulpio repair catalog` | Baixa o índice do catálogo agora (ex.: depois de ficar sem rede; um índice corrompido também é baixado de novo sozinho) |

Em `install`/`update`/`remove`/`restore`/`repair`: `-y/--yes` (sem confirmações) e `--dry-run` (só mostra o plano); em `install`/`update`/`restore`, `--ignore-hash [IDs...]` (tolera hash divergente do catálogo).
