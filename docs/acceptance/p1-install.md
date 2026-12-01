# P1 — aceite do `ulpio install` (Windows Sandbox)

Preparação (host): `cargo build --release` e `powershell -File tools\sandbox\launch.ps1`.
Resultados brutos ficam em `target\sandbox\out\` (times.txt, check.txt, packages.toml, logs).

Comando: `C:\ulpio\run-ulpio.ps1` → `ulpio install discord git vscode golang sqlite zen-browser claude-desktop claude-code steam`
(na 1ª vez escolher no menu `golang` e `claude-desktop`).

## Checklist

| # | Critério | Resultado |
|---|----------|-----------|
| 1 | Exatamente **1** prompt UAC | ✅ no host (Sandbox já roda elevado, sem prompt): `GoLang.Go zen-browser sqlite` → 1 UAC para 2 pacotes admin, 3/3 em 41,0 s |
| 2 | Resumo lista os 9 como instalados (falha só por hash desatualizado aceita se passar com `--ignore-hash`) | ✅ após o fix 084d249 (1ª rodada: 7/9, Git e VS Code falharam pelo bug do `/LOG` do Inno; refeito: 2/2 em 46,9 s) |
| 3 | `sqlite3` e `claude` funcionam num terminal novo (`C:\ulpio\check.ps1`) | ✅ sqlite3 3.54.1, claude 2.1.332, git 2.56.1, go 1.27.4, code 1.148.0 |
| 4 | `packages.toml` sem versões; Discord, Steam, Claude, Claude Code e Zen com `auto_pinned = true` | ✅ sem versões; auto-pin exatamente nesses 5 |
| 5 | 2ª rodada com pacote novo elevado e UAC recusado: só os elevados falham | ✅ no host: `steam` com UAC recusado → `[elevação] elevação negada`, resumo completo, exit 1. Mistura user+admin na mesma rodada coberta só pelo teste `elevation_denied_fails_only_elevated_job` |
| 6 | Tempo ulpio vs. `winget install` sequencial (`C:\ulpio\run-winget.ps1` em Sandbox novo) | ✅ ulpio: **184,2 s** (9/9, exit 0, inclui o tempo de escolher no menu) · winget sequencial: **396,2 s** (9/9) → ~2,15× mais rápido |

## Observações

- Bug encontrado e corrigido (084d249): o Inno recebia em `/LOG=` o mesmo arquivo que o ulpio mantinha aberto para capturar stdout. O Inno abre o log negando escrita compartilhada e falhava ao inicializar (código 1, log vazio).
- Cosmético: com o processo já elevado, o plano ainda diz "(1 UAC)"; uma linha "Instalando k/N" saiu duplicada no console do Sandbox.
- Fix (1a9cc22): nomes ambíguos/não encontrados e pacotes já gerenciados agora aparecem junto do plano, antes do "Continuar?" (antes só no resumo final).
- Pendente: interrupção no meio (Ctrl+C) deixa portáteis instalados sem registro no `packages.toml` (estado só é gravado no fim); visto com `jq` no host.
