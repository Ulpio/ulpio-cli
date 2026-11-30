# Ulpio — Design

**Data:** 2026-11-30
**Status:** aguardando aprovação do autor

## 1. Intenção e porquê

Ulpio é um gerenciador de pacotes de linha de comando para Windows, no espírito do `yay`/`pacman` do Arch Linux: um único comando curto para instalar, atualizar e remover aplicativos, rápido e sem atrito.

O autor formata o PC a cada ~3 meses e usa majoritariamente o terminal. Ferramentas existentes não servem:

- **Chocolatey:** problemas constantes de permissão.
- **UniGetUI:** faz uma coisa de cada vez; lento.
- **winget puro:** sem paralelismo, saída verbosa, sem noção de "o que eu instalei".

O que o autor gosta no yay: dispara vários pacotes de uma vez e o trabalho (download) acontece em paralelo.

## 2. Casos de uso principais

**Pós-formatação (caso nº 1):**
```
ulpio install discord git vscode golang sqlite zen-browser claude-desktop claude-code steam
```
Resolve os nomes, baixa tudo em paralelo, instala em fila inteligente e termina com um resumo (instalados / falhas / pulados).

**Restaurar depois de formatar:**
```
ulpio restore            # reinstala tudo da lista salva
```

**Manutenção:**
```
ulpio                    # igual a `ulpio update`
ulpio update
```

Exemplo de saída esperada (estilo, não contrato exato):
```
> ulpio install discord git vscode golang ...
:: Resolvendo 9 pacotes...
   discord        -> Discord.Discord          (winget)
   golang         -> GoLang.Go                (winget)
:: Baixando   [████████░░] 6/9   142 MB/s
:: Instalando [███░░░░░░░] 3/9   steam...
:: Pronto: 9 instalados, 0 falhas (2m14s)
```

## 3. Objetivos

1. **Desempenho máximo** em todas as operações: inicialização instantânea, downloads paralelos e verificação de versões sem chamar processos externos lentos.
2. **Instalação em lote**: N pacotes em um comando, com download paralelo e instalação em fila inteligente.
3. **Uma única elevação (UAC) por operação**, no máximo. Preferir sempre escopo de usuário quando o pacote suportar, evitando admin.
4. **Nomes amigáveis**: `golang`, `vscode`, `zen-browser` funcionam. Ambiguidades geram um menu numerado (estilo yay) e a escolha é lembrada.
5. **Lista salva + restore**: o Ulpio registra o que instalou; `ulpio export` / `ulpio restore` permitem reinstalar tudo após formatar. O arquivo pode morar numa pasta sincronizada (OneDrive, repositório git).
6. **Update seguro**:
   - Por padrão atualiza **apenas o que o Ulpio instalou**.
   - **Na primeira execução**, pergunta uma vez se quer incluir todos os programas do PC nas atualizações em massa (padrão: **não**). Escolha salva, alterável via `ulpio config`.
   - **Sempre** lê a versão realmente instalada no sistema antes de agir. Nunca confia em versão registrada pelo próprio Ulpio, porque apps como Discord, Steam e Claude se atualizam sozinhos.
   - **Não atualiza app em execução**: pula e reporta "pulado: em uso".
   - **`ulpio pin <pacote>`**: marca o pacote como "se atualiza sozinho". O Ulpio continua gerenciando instalação, remoção e a lista, mas nunca o atualiza (equivalente ao `IgnorePkg` do pacman). `ulpio unpin` desfaz.
   - **Auto-pin (decisão do autor):** o Ulpio traz embutida uma lista de apps conhecidos por se atualizarem sozinhos (Discord, Steam, Claude Desktop, Chrome, Spotify etc.) e os fixa automaticamente ao instalá-los, mostrando "(auto-pin)" na saída. A lista embutida vem junto com o Ulpio e é atualizada a cada versão dele. Um `unpin` manual é respeitado e fica salvo, e o `export`/`restore` preserva os pins.
7. **Falha isolada**: um pacote que falha não interrompe os outros; tudo aparece no resumo final, com código de saída diferente de zero se houve falha.
8. **Bootstrap em uma linha** num PC zerado (PowerShell): `irm <url> | iex` baixa o `.exe` e coloca no PATH.

## 4. Comandos (v1)

| Comando | Função |
|---|---|
| `ulpio` / `ulpio update [pkgs...]` | Atualiza tudo no escopo configurado (ou só os pacotes dados) |
| `ulpio install <pkgs...>` | Instala um ou mais pacotes |
| `ulpio remove <pkgs...>` | Desinstala silenciosamente e tira da lista |
| `ulpio search <termo>` | Busca no catálogo |
| `ulpio info <pkg>` | Detalhes (ID, versão instalada/disponível, fonte, pin) |
| `ulpio list` | Lista o que o Ulpio gerencia (com versões reais) |
| `ulpio pin/unpin <pkg>` | Liga/desliga atualização automática pelo Ulpio |
| `ulpio export [arquivo]` | Exporta a lista de pacotes |
| `ulpio restore [arquivo\|url]` | Instala tudo de uma lista |
| `ulpio config` | Ver/alterar configurações (escopo do update, paralelismo, caminho da lista) |

Flags globais úteis: `-y/--yes` (sem confirmações) e `--dry-run`.

## 5. Abordagens consideradas

1. **Wrapper do `winget.exe` (ler a saída de texto).** O mais rápido de construir, mas cada chamada custa 1–2 s, a saída depende do idioma do Windows e trunca colunas, e o paralelismo fica limitado ao que o winget permite. **Descartada.**
2. **Rust usando a API COM oficial do winget** (`Microsoft.Management.Deployment`). Dados estruturados e o winget decide instalador e parâmetros. Porém download e instalação ficam acoplados dentro do winget, com pouco controle sobre "baixar tudo em paralelo, instalar em fila". **Usada apenas como fallback.**
3. **Motor próprio em Rust sobre o catálogo do winget.** ⭐ **Escolhida pelo autor.** Lê o catálogo público do winget, baixa instaladores em paralelo com verificação de hash, instala numa fila controlada pelo Ulpio e detecta versões instaladas direto do registro do Windows. É o mais rápido e dá controle total; em troca, o Ulpio implementa a seleção de instalador e os switches silenciosos.

**Linguagem: Rust.** Gera um `.exe` único, sem runtime (essencial num PC recém-formatado), com inicialização instantânea e bom suporte a APIs Windows (crate `windows`). Go foi considerado, mas a interop com WinRT/COM é mais trabalhosa. A stack foi delegada pelo autor, que prioriza performance.

## 6. Arquitetura

### 6.1 Catálogo (fonte de pacotes)
- Fonte única na v1: **catálogo público do winget** (o mesmo de `winget-pkgs`, servido pela CDN da Microsoft).
- O Ulpio baixa e mantém um **índice local** do catálogo, atualizado automaticamente quando estiver velho (TTL configurável; proposta: algumas horas) ou sob demanda. Os manifests de cada pacote são buscados na hora em que forem necessários e ficam em cache.
- O formato exato do índice e dos manifests deve ser **verificado pelo construtor** contra o que o winget usa hoje (historicamente um `index.db` SQLite dentro de `source.msix`, além de manifests na CDN; existe uma versão v2 do formato).

### 6.2 Resolução de nomes
Ordem: (1) escolha previamente lembrada pelo usuário → (2) ID exato do winget → (3) campo `Moniker` do manifest (ex.: `vscode`) → (4) busca por nome/tags. Mais de um candidato plausível gera um menu numerado; a escolha é salva como alias. Com `--yes`, se for ambíguo, falha aquele pacote em vez de chutar.

### 6.3 Seleção de instalador
A partir do manifest: escolher arquitetura (nativa > x64 > x86), escopo (**user** preferido, depois machine), tipo e switches silenciosos (`InstallerSwitches` do manifest ou padrões por tipo: msi/wix, msix, inno, nullsoft, burn, exe, zip/portable). Respeitar `PackageDependencies` declaradas, instalando-as antes.

### 6.4 Pipeline de execução
1. **Resolver** todos os pacotes → lista de jobs. Mostrar o plano e pedir confirmação (pular com `-y`).
2. **Baixar em paralelo** (concorrência configurável; proposta de padrão: 6) para o cache em `%LOCALAPPDATA%\ulpio\cache`, verificando **SHA256** do manifest. Se o hash não bater, o pacote falha e nunca é executado. O resumo explica o motivo e sugere o comando com `--ignore-hash`. **Decisão do autor:** a flag `--ignore-hash` é explícita, vale só para a execução atual e só para os pacotes citados no comando (ex.: `ulpio install steam --ignore-hash`). Nunca vira configuração permanente. É comum o hash não bater em apps com URL de "última versão" (Discord, Steam, Claude).
3. **Instalar numa fila** que começa assim que cada download termina:
   - Instaladores **MSI/WiX/Burn: um por vez**, porque o Windows Installer tem trava global.
   - **Demais tipos: em paralelo** com limite pequeno (proposta: 3), desde que não sejam MSI por baixo.
4. **Registrar** na lista do Ulpio os pacotes instalados com sucesso.
5. **Resumo** final com instalados, falhas (com motivo e log) e pulados.

### 6.5 Elevação (UAC)
O processo principal roda sem privilégios. Se algum job exigir admin, o Ulpio abre **um único processo auxiliar elevado** (um UAC por operação), que recebe os jobs de instalação/remoção por IPC (ex.: named pipe) e devolve progresso e resultados. Jobs de escopo de usuário rodam no processo normal.

*(Decisão do Claude.)* Quando "preferir escopo de usuário" conflita com "um UAC só", **vence o UAC único**: todo job que não estiver *claramente* marcado como escopo de usuário no manifest (ex.: `Scope: user` ou tipo portable/zip) roda no processo elevado. Isso cobre instaladores como Steam (NSIS), que pedem UAC por conta própria. O caso suportado é uma conta que é **administradora local** (o caso do autor). Usuário padrão que digita credenciais de outro admin fica fora da v1.

### 6.6 Detecção de versão instalada
- Ler as chaves de desinstalação do registro (`HKLM` 64/32 bits e `HKCU` `...\Uninstall`) e os pacotes MSIX instalados (API de pacotes do Windows).
- Casar com o catálogo por `ProductCode`, `AppsAndFeaturesEntries` do manifest e, por último, por nome/publisher.
- Isso roda **sempre**, a cada `update`/`list`/`info`. Não deve depender de chamar o winget.

### 6.7 Update
1. Determinar o escopo: pacotes do Ulpio, ou todos se o usuário optou por isso.
2. Excluir os pacotes com pin.
3. Para cada um, comparar a versão real instalada com a do catálogo (comparação de versões compatível com a do winget).
4. Se o app estiver rodando (processo executando a partir do diretório de instalação), pular e reportar "em uso".
5. O resto segue o pipeline da seção 6.4.

### 6.8 Remoção
Usar `QuietUninstallString`, `msiexec /x {ProductCode}` ou remoção de MSIX conforme o caso. Elevação pelo mesmo mecanismo de 6.5. Remover da lista ao concluir.

### 6.9 Fallback
Se o Ulpio não souber instalar um pacote (tipo de instalador sem suporte ou falha de seleção), ele tenta via **API COM do winget** e marca na saída que usou fallback.

### 6.10 Estado e configuração
`%LOCALAPPDATA%\ulpio\`:
- `config.toml`: escopo do update, paralelismo, caminho da lista sincronizada, flag de "primeira execução já perguntada".
- `packages.toml`: lista gerenciada (ID, fonte, alias usado, pin). **Não guarda versões.**
- `aliases.toml`: escolhas de nomes ambíguos.
- `cache\` e `logs\`.

`ulpio export` gera um arquivo portátil (subconjunto de `packages.toml`). `ulpio restore` aceita arquivo local ou URL.

*(Decisão do Claude.)* `packages.toml` é o **registro vivo desta máquina** e fica sempre local; nunca é sincronizado diretamente. Quando há um "caminho da lista sincronizada" configurado, o Ulpio **reescreve automaticamente o arquivo exportado** nesse caminho a cada install/remove/pin bem-sucedido. Esse arquivo é só a lista de pacotes *desejados*: o `restore` instala o que falta e ignora o que já está presente. Não existe merge entre PCs na v1; quem escreve por último vence.

### 6.11 Bootstrap
Script PowerShell publicado (URL definitiva a decidir; GitHub Releases é a opção natural) que baixa o `ulpio.exe` mais recente para `%LOCALAPPDATA%\ulpio\bin` e o adiciona ao PATH do usuário, sem pedir admin.

### 6.12 Atualização do próprio Ulpio e assinatura
*(Decisão do Claude.)* O `ulpio update` também verifica se há uma versão nova do Ulpio no GitHub Releases e se substitui sozinho (renomeia o `.exe` em execução e grava o novo no lugar), como o yay faz ao se atualizar. Na v1 o `.exe` **não é assinado**: o prompt do UAC vai mostrar "Editor desconhecido", o que é aceitável para uso pessoal. Assinatura de código (ex.: Azure Trusted Signing, que é pago) fica para quando o projeto for distribuído para outras pessoas.

## 7. Restrições

- Windows 10/11 x64 (arm64 desejável, não obrigatório na v1).
- `.exe` único, sem runtime externo.
- Não pode exigir admin para rodar o Ulpio em si.
- Não depender de o winget estar instalado para o caminho principal; o winget só é necessário no fallback (ele vem no Windows 11).

## 8. Não-objetivos (v1)

- Interface gráfica.
- Repositório próprio de pacotes ou submissão de pacotes (nada parecido com o AUR).
- Scoop, Chocolatey, Microsoft Store como fontes. O Scoop é candidato a v2 e a arquitetura de fonte deve permitir adicioná-lo.
- Linux/macOS.

## 9. Anti-objetivos (seria fracasso mesmo funcionando)

- Ser mais lento que usar o winget diretamente.
- Mais de um prompt UAC por operação.
- Quebrar ou duplicar apps que se atualizam sozinhos (Discord, Steam, Claude).
- Falhar em silêncio ou deixar a lista dizendo que algo está instalado quando não está.
- Executar um instalador cujo hash não confere.

## 10. Critério de aceitação principal

Num Windows 11 limpo (VM ou Windows Sandbox), após o bootstrap:
```
ulpio install discord git vscode golang sqlite zen-browser claude-desktop claude-code steam
```
instala todos com no máximo um UAC (um pacote que falhar só por hash desatualizado no catálogo é aceitável, desde que seja reportado com clareza e passe ao repetir com `--ignore-hash`), termina com resumo correto e é visivelmente mais rápido que instalar os mesmos pacotes em sequência com o winget. Em seguida, `ulpio` sem nada para atualizar deve responder em poucos segundos com o índice já atualizado.

## 11. Deixado para o construtor

- Formato exato do catálogo do winget e estratégia de atualização do índice local.
- Estrutura do código (crates/módulos), bibliotecas de HTTP, CLI e TUI.
- Detalhes de IPC com o processo elevado.
- Heurísticas de "app em execução" e de casamento registro ↔ catálogo.
- Valores padrão de concorrência e TTL (as propostas acima são pontos de partida).
- Estratégia de testes (unitários para resolução, seleção de instalador e comparação de versão; aceitação em Windows Sandbox).
