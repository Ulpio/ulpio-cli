# Ulpio

Português | [English](README.en.md)

Ulpio é um gerenciador de pacotes de linha de comando para Windows, escrito em Rust e construído sobre o catálogo do winget. Ele permite instalar, atualizar e remover programas a partir de um único comando, mantendo um registro local do que foi instalado. O design completo está em [docs/superpowers/specs/2026-11-30-ulpio-design.md](docs/superpowers/specs/2026-11-30-ulpio-design.md).

## Instalação

No PowerShell, sem precisar de administrador:

```powershell
irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
```

O script baixa o `ulpio.exe` da última release, confere o SHA256, instala em `%LOCALAPPDATA%\ulpio\bin` e acrescenta essa pasta ao `Path` do usuário. Depois, abra um novo terminal e use, por exemplo, `ulpio install git vscode`. Para atualizar o Ulpio e seus pacotes, rode `ulpio update`.

Se o PC já está montado, `ulpio adopt` mostra os programas que o catálogo reconhece e, se você confirmar, passa a gerenciá-los: eles entram no `ulpio update` e na lista que `ulpio export` salva para outro PC.

O Ulpio fala português se o seu Windows estiver em português, e inglês nos demais casos. Para escolher, rode `ulpio config language pt` (ou `en`; `auto` volta a seguir o Windows).

## Comandos

| Comando | O que faz |
|---|---|
| `ulpio` / `ulpio update [pacotes...]` | Atualiza os pacotes desatualizados (todos no escopo configurado, ou só os citados). Sem citar pacotes, atualiza antes o próprio Ulpio, e a versão nova faz o resto; `ulpio update ulpio` atualiza só o Ulpio |
| `ulpio install <pacotes...>` | Instala um ou mais pacotes (ID, moniker, nome ou alias). `pacote@versão` instala uma versão específica e a fixa; o que já está no PC só passa a ser gerenciado (`--force` instala de novo) |
| `ulpio remove <pacotes...>` | Desinstala em silêncio e tira da lista |
| `ulpio adopt [pacotes...]` | Passa a gerenciar programas que já estão no PC, sem instalar nada (todos os que o catálogo conhece, ou só os citados). Os que se atualizam sozinhos entram fixados |
| `ulpio forget <pacotes...>` | Tira da lista sem desinstalar |
| `ulpio search <termo>` | Procura no catálogo e marca os pacotes gerenciados. Das traduções de um app, mostra a do idioma do seu Windows; `--all` mostra todas |
| `ulpio info <pacote>` | Detalhes: versões instalada e disponível, pin, descrição, editor, site e licença; `--versions` lista as versões do catálogo |
| `ulpio list` | Lista os pacotes gerenciados com a versão realmente instalada |
| `ulpio tap [add\|remove\|check]` | Repositórios de terceiros com receitas próprias ([como usar e publicar](docs/taps.md)) |
| `ulpio outdated` | Mostra o que tem versão nova, sem atualizar nada |
| `ulpio history [texto] [-n N]` | Mostra o que o Ulpio instalou, atualizou e removeu, com data e versões |
| `ulpio doctor` | Confere a instalação do Ulpio (pastas, PATH, catálogo, lista, comandos) e diz como corrigir cada problema |
| `ulpio completions <shell>` | Gera o script que completa comandos com Tab (`powershell`, `bash`, `zsh`, `fish`, `elvish`) |
| `ulpio pin <pacotes...>` / `ulpio unpin <pacotes...>` | Impede (ou volta a permitir) que o `update` mexa no pacote; com `update-scope all`, também aceita o ID de um app que o Ulpio não gerencia |
| `ulpio export [arquivo]` | Exporta a lista de pacotes (TOML); `-` imprime na tela; sem arquivo, usa o sync-path |
| `ulpio restore [arquivo\|url]` | Instala o que falta de uma lista exportada; sem valor, usa o sync-path |
| `ulpio config [chave] [valor]` | Mostra ou altera configurações: `update-scope` (`ulpio`/`all`), `downloads`, `sync-path`, `language` (`auto`/`pt`/`en`) |
| `ulpio clean [--dry-run]` | Apaga os instaladores baixados e os logs (os com mais de 30 dias saem sozinhos) |
| `ulpio repair winget [--force]` | Instala (ou, com `--force`, reinstala) o winget (App Installer) pelo próprio Ulpio |
| `ulpio repair catalog` | Baixa o índice do catálogo agora (ex.: depois de ficar sem rede; um índice corrompido também é baixado de novo sozinho) |

Em `install`/`update`/`remove`/`restore`/`repair`: `-y/--yes` (sem confirmações) e `--dry-run` (só mostra o plano); em `install`/`update`/`restore`, `--ignore-hash [IDs...]` (tolera hash divergente do catálogo).

`list`, `outdated`, `search`, `info` e `history` aceitam `--json`, para scripts (campos, códigos de saída e arquivos em [docs/scripts.md](docs/scripts.md)):

```powershell
ulpio outdated --json | ConvertFrom-Json | ForEach-Object id
```

Para completar comandos com Tab no PowerShell, acrescente ao seu `$PROFILE`:

```powershell
ulpio completions powershell | Out-String | Invoke-Expression
```

## Taps

Uma tap é um repositório do GitHub com receitas de pacotes que não estão no catálogo do winget:

```powershell
ulpio tap add fulano/apps
ulpio install Fulano.Ferramenta
```

O guia, com as regras de segurança e como publicar a sua, está em [docs/taps.md](docs/taps.md).

## Desinstalar o Ulpio

Os apps portáteis ficam dentro da pasta do Ulpio: remova-os antes com `ulpio remove`. Os demais continuam no PC. Depois:

```powershell
Remove-Item "$env:LOCALAPPDATA\ulpio" -Recurse
```

Por fim, tire `%LOCALAPPDATA%\ulpio\bin` do `Path` do usuário, em Configurações > Sistema > Sobre > Configurações avançadas do sistema > Variáveis de Ambiente.

## Testes

Um comando roda o clippy, os testes do cargo e todos os aceites, estes num Windows Sandbox só, sem cliques (uns 50 minutos):

```powershell
powershell -ExecutionPolicy Bypass -File tools\test-all.ps1
```

Com `-Only catalogo,uac` rodam só esses aceites (os nomes estão em `tools\sandbox\accept-all.ps1`); `-SkipHost` pula o clippy e o cargo; `-Keep` deixa o Sandbox aberto no fim. O detalhe de cada aceite fica em `target\sandbox\out\accept-<nome>.txt`. Não feche a janela do Sandbox durante a rodada; perto do fim ele reinicia sozinho, com o UAC ligado, para o aceite `uac`.

## Licença

[PolyForm Noncommercial 1.0.0](LICENSE.md). Você pode usar, modificar, fazer fork e redistribuir o Ulpio para fins não comerciais, mantendo a licença e o aviso de copyright. Uso comercial precisa de autorização do autor.

O código é aberto para leitura e modificação, mas esta não é uma licença "open source" pela definição da OSI. Os pacotes que o Ulpio instala têm as próprias licenças.
