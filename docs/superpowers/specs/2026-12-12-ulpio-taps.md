# Taps: repositórios de terceiros

Data: 2026-12-12. Versão-alvo: v0.7.0.

## Objetivo

Qualquer pessoa pode publicar receitas num repositório do GitHub, e quem usa o Ulpio instala a partir dele com os mesmos comandos, como as taps do Homebrew. O catálogo do winget continua sendo a fonte principal.

```powershell
ulpio tap add fulano/apps
ulpio install Fulano.Ferramenta
```

## Formato

- Uma tap é um repositório com arquivos `packages/**/*.yaml`.
- Cada arquivo é um manifest **singleton** do winget (o formato que o Ulpio já lê): uma versão de um pacote. Vários arquivos podem trazer versões do mesmo ID; a mais nova é a `latest`.
- Uma receita é aceita só se: tem ID com ponto e sem caracteres de caminho, nome, versão, ao menos um instalador utilizável, e **todas** as URLs são `https`. O SHA256 já é obrigatório no formato.
- Receita inválida é ignorada com aviso; o resto da tap vale. `ulpio tap check <pasta>` mostra os erros e sai com 1, para a CI de quem publica.

## Comandos

| Comando | Efeito |
|---|---|
| `ulpio tap` | Lista as taps e quantos pacotes cada uma tem |
| `ulpio tap add <usuário/repositório> [url]` | Baixa, mostra o que é, pede confirmação (`-y` pula) e grava. `url`: um `.zip` fora do GitHub |
| `ulpio tap remove <usuário/repositório>` | Esquece a tap. Os pacotes instalados ficam, sem receber atualizações |
| `ulpio tap check <pasta>` | Valida as receitas de uma pasta local |

## Confiança

Uma receita decide qual instalador roda, inclusive com administrador. Regras:

1. Nenhuma tap é adicionada sem um pedido explícito. Um `restore` que cita uma tap desconhecida falha naquele pacote e mostra o comando para adicioná-la.
2. **O catálogo do winget tem prioridade.** Um ID que existe nele é ignorado na tap. Moniker e nome de app instalado também: a tap só é consultada quando o winget não tem resposta.
3. Entre taps, vale a adicionada primeiro.
4. Um pacote gerenciado não muda de fonte sozinho: se o `source` gravado não é a fonte atual do ID, o `update` pula e avisa.
5. `update-scope all` não usa taps para apps que o Ulpio não gerencia.
6. O plano de instalação mostra a tap de cada pacote.
7. Pacote de tap nunca cai no fallback do winget (que não conhece o ID).
8. Só `https` (e `http` em `127.0.0.1`, para testar uma tap localmente). Sem scripts nas receitas.

## Implementação

- `taps.rs`: baixa o zip (`https://codeload.github.com/<usuário>/<repositório>/zip/HEAD`), valida e compila para `catalog\taps\<usuário>+<repositório>.json`: um registro por receita com os campos de busca, os de detecção e o YAML. Limites: 32 MB de zip, 5000 receitas, 1 MB por receita.
- `Catalog::open` carrega esses arquivos; `find_by_id`, `find_by_moniker`, `search` e os `ids_by_*` consultam o índice do winget e depois as taps. `CatalogPackage.tap` diz a fonte.
- `fetch_version_entry`, `fetch_versions` e `fetch_manifest` leem o YAML compilado quando o pacote é de tap.
- `ensure_index` renova as taps com mais de 6 horas. Sem rede, vale a cópia local, com aviso.
- `packages.toml` e a lista exportada já têm `source`: passa a ser `winget` ou `<usuário>/<repositório>`.

## Fora desta versão

Scripts de instalação nas receitas, taps privadas, dependências entre taps, assinatura de taps, `user/repo/pacote` para desempatar IDs iguais.
