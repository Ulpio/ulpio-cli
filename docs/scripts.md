# Usar o Ulpio em scripts

Português | [English](scripts.en.md)

Este guia descreve o que um script pode usar sem medo de quebrar numa versão nova. A partir da 1.0:

- comandos, opções, campos do JSON, códigos de saída e arquivos descritos aqui não são renomeados nem retirados numa versão 1.x;
- campos, comandos e opções **podem ser acrescentados**: ignore os que você não conhece;
- as mensagens para pessoas (tudo o que não é `--json`) podem mudar a qualquer momento e mudam com o idioma. Não as leia num script.

## Códigos de saída

| Código | Significado |
|---|---|
| `0` | Deu certo, inclusive quando não havia nada a fazer ou algum pacote foi pulado (fixado, em uso) |
| `1` | Algo falhou, foi cancelado na confirmação ou não foi encontrado. Com vários pacotes, basta um falhar; os outros seguem normalmente |
| `2` | Comando ou opção inválida |
| `130` | Interrompido com Ctrl-C |

`ulpio outdated` sai com `0` mesmo quando há versão nova: veja se a lista está vazia. `search` e `history <texto>` saem com `1` quando não acham nada.

Use `-y` nos comandos que pedem confirmação. Ele não escolhe entre pacotes parecidos: passe o ID exato.

## Saída `--json`

O JSON vai para a saída padrão. Avisos e erros vão para a saída de erro, e numa falha a saída padrão pode ficar vazia: confira o código de saída antes de ler.

`?` marca um campo que pode ser `null`.

### `ulpio list --json` e `ulpio outdated --json`

Uma lista de objetos, vazia (`[]`) se não há nada:

| Campo | Tipo | O que é |
|---|---|---|
| `id` | texto | ID no catálogo |
| `name` | texto? | Nome; `null` se o pacote saiu do catálogo |
| `found` | booleano | Está instalado no Windows |
| `installed_version` | texto? | Versão instalada, se o Windows a informa |
| `latest_version` | texto? | Versão mais nova do catálogo |
| `source` | texto? | `winget` ou a tap (`usuário/repositório`) |
| `outdated` | booleano | Há versão mais nova |
| `managed` | booleano | Está na lista do Ulpio |
| `pinned` | booleano | Está fixado: o `update` não mexe nele |

### `ulpio search <termo> --json`

Uma lista com `id`, `name`, `latest_version`, `source` (textos) e `managed` (booleano). Traz no máximo 30 resultados; com `--all`, todos.

### `ulpio info <pacote> --json`

Um objeto com `id`, `name`, `latest_version`, `source` (textos), `found`, `managed`, `pinned` (booleanos), `installed_version`, `description`, `publisher`, `homepage`, `license` e `release_notes_url` (textos?). A descrição vem no idioma do Windows, se o catálogo a tiver.

Com `--versions`, uma lista de textos, da versão mais nova para a mais antiga.

### `ulpio history [texto] --json`

Uma lista, da alteração mais nova para a mais antiga. Traz 30; `-n` muda a quantidade.

| Campo | Tipo | O que é |
|---|---|---|
| `time` | texto | Hora local, `2026-12-13T14:05:09` |
| `action` | texto | `install`, `update` ou `remove` |
| `id` | texto | ID no catálogo |
| `from` | texto? | Versão anterior |
| `to` | texto? | Versão nova |

## Arquivos

Ficam em `%LOCALAPPDATA%\ulpio`. Uma versão nova do Ulpio lê os arquivos das antigas e ignora campos que não conhece. Prefira mudá-los pelos comandos: ao gravar, o Ulpio descarta comentários e campos desconhecidos.

**`config.toml`**, mudado por `ulpio config`. Todos os campos são opcionais:

| Campo | Valores |
|---|---|
| `update_scope` | `"ulpio"` (padrão) ou `"all"` |
| `sync_path` | Caminho da lista sincronizada |
| `downloads` | Downloads simultâneos, de 1 a 16 (padrão: 6) |
| `language` | `"pt"` ou `"en"`; sem ele, o do Windows |
| `hold` | IDs fixados que o Ulpio não gerencia |
| `first_run_asked` | Uso interno |

**`packages.toml`**, a lista de pacotes gerenciados. Cada `[[package]]` tem `id`, `source`, `alias` (opcional), `pinned` e `auto_pinned` (fixado pelo próprio Ulpio, porque o programa se atualiza sozinho). A versão instalada não fica aqui: quem sabe dela é o Windows.

**Lista exportada** (`ulpio export`, lida por `ulpio restore`):

```toml
format = 1

[[package]]
id = "Git.Git"
source = "winget"
pinned = false
auto_pinned = false
```

`format`, `id` e `source` são obrigatórios. Se um dia o formato mudar de modo incompatível, `format` passa a `2`; um Ulpio antigo recusa o arquivo em vez de lê-lo errado, e um novo continua lendo o `1`.

Os outros arquivos da pasta são internos e podem mudar.

## Variáveis de ambiente

`ULPIO_LANG` (`pt` ou `en`) escolhe o idioma das mensagens e vale mais que a configuração.
