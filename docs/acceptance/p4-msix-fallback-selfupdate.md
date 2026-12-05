# P4 — aceite de MSIX / fallback do winget / dependências / bootstrap / auto-atualização (host)

Rodado no host, sem UAC, num `ULPIO_HOME` isolado (catálogo e `config.toml` copiados do home real), para
não tocar nos pacotes gerenciados. Bootstrap e auto-atualização usaram um release falso servido por
`python -m http.server` em `127.0.0.1:8765` (`ULPIO_INSTALL_BASE`, `ULPIO_RELEASES_URL`). O exe 0.0.1 foi
compilado numa worktree temporária com a versão trocada no `Cargo.toml`.

Build testado: f322840. `tools\sandbox\accept-p4.ps1` (fases A/B no Windows Sandbox) fica no repositório
para um aceite completo, que inclui as instalações elevadas e o release real do GitHub.

## Checklist

| # | Critério | Resultado |
|---|----------|-----------|
| 1 | `install Microsoft.WindowsTerminal.Preview -y` (MSIX, `.msixbundle`, por usuário, sem helper) | ✅ `[user]`, `0 exigem admin`, instalado em 4,3 s; `Get-AppxPackage` mostra `Microsoft.WindowsTerminalPreview_1.26.3133.0_x64__8wekyb3d8bbwe`; aparece no `ulpio list` |
| 2 | `remove Microsoft.WindowsTerminal.Preview -y` | ✅ removido em 3,8 s; some do `Get-AppxPackage` e do `ulpio list` |
| 3 | Dependências: framework MSIX já instalado satisfaz a dependência (correção I1) | ✅ `install Microsoft.WindowsTerminal --dry-run` no home real não planeja `Microsoft.UI.Xaml.2.8` (já presente como framework) |
| 4 | Fallback sem winget (`LOCALAPPDATA` falso e PATH sem `WindowsApps`) | ✅ `drsaint.WixTool.Red`: `instalador não suportado (tipo de instalador não suportado: Zip) e o winget não foi encontrado para o fallback`; jq segue planejado; exit 1 |
| 5 | Fallback com winget (plano) | ✅ `drsaint.WixTool.Red → … (via winget) [admin]`, `1 exigem admin (1 UAC)` |
| 6 | `ulpio update --dry-run` sem nada a atualizar | ✅ ~0,5 s no home real (3 rodadas: 1,5 s a frio, 0,48 s, 0,54 s) |
| 7 | Bootstrap `irm …/install.ps1 \| iex` no PowerShell 5.1 (2×) | ✅ `ulpio 0.4.0 instalado em …\bin`; 2ª rodada não duplica a entrada no PATH do usuário (1 entrada, PATH idêntico); PATH da sessão inclui `bin`; `Get-Command ulpio` aponta para `bin\ulpio.exe`; `$ErrorActionPreference` da sessão intacto (`Continue`); 2ª rodada deixa `ulpio.exe.old` |
| 8 | Auto-atualização 0.0.1 → 0.4.0 (`update --dry-run`, depois `update -y`) | ✅ dry-run: `:: ulpio 0.0.1 → 0.4.0 disponível`, exe inalterado; real: `:: ulpio atualizado: 0.0.1 → 0.4.0`, `--version` = 0.4.0, bytes iguais ao release; a execução seguinte apaga o `.old` e não atualiza de novo |
| 9 | SHA256 do release errado | ✅ `aviso: … SHA256 do ulpio.exe baixado não confere`; exe continua 0.0.1, sem `.new`/`.old`; exit 0 |
| 10 | API de releases inacessível | ✅ aviso com o erro de conexão; exit 0 |
| 11 | Exe fora de `<root>\bin` | ✅ `update --dry-run` não consulta releases (nenhuma linha sobre o ulpio) |

## Não coberto neste aceite

- Execução real do fallback (winget elevado pelo helper) e os 9 pacotes do critério da spec: exigem UAC.
  O caminho elevado é o mesmo helper aceito no P2/P3; `accept-p4.ps1 A` cobre isso no Sandbox.
- Instalação real de uma dependência MSIX ausente (o host já tem os frameworks).
- Bootstrap e auto-atualização contra o release real do GitHub (`accept-p4.ps1 B`): dependem do repositório
  público e da tag `v0.4.0`.

## Observações

- `ulpio --version` sai antes da limpeza do `.old` (o clap trata a flag); qualquer outro comando a faz.
- No host o Terminal Preview foi instalado e removido; nada ficou instalado e o PATH do usuário foi
  restaurado ao valor original.
