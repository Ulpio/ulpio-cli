# P2 — aceite do `ulpio update` / `pin` / `list` / `info` (Windows Sandbox + host)

Preparação (host): `cargo build --release` e `powershell -File tools\sandbox\launch.ps1`.
No Sandbox: `C:\ulpio\accept-p2.ps1` (roda sem interação; chama `setup-p2.ps1`, que instala winget,
Git e 7-Zip em versões antigas e o `jq` pelo ulpio). Saída em `target\sandbox\out\p2-accept.txt`.

Build testado: 13473e1.

## Checklist

| # | Critério | Resultado |
|---|----------|-----------|
| 1 | Plano lista Git e 7-Zip com `antiga → nova`, sem "(1 UAC)" no processo já elevado | ✅ `7zip.7zip 26.04.00.0 → 26.06 [admin]`, `Git.Git 2.56.0.3 → 2.56.1 [admin]`, `= Microsoft.Edge: se atualiza sozinho`; sem "(1 UAC)" |
| 2 | Ambos atualizados, sem duplicata em Apps e Recursos | ✅ 2/2; Git `Git_is1` 2.56.1 e 7-Zip MSI com o GUID novo da 26.06, 1 entrada cada |
| 3 | 2º `ulpio` → `Nada para atualizar` em poucos segundos (critério 10 da spec) | ✅ **0,1 s** |
| 4 | App aberto do diretório de instalação → `em uso` | ✅ 7-Zip 26.04 reinstalado + `7zFM.exe` aberto → `= 7zip.7zip: em uso`; fechado, a rodada seguinte atualiza sem duplicar |
| 5 | `pin`/`list`/`info`/`unpin` | ✅ `jqlang.jq 1.8.2 fixado`; `info git` mostra instalada/disponível 2.56.1, gerenciado não; `unpin` → `liberado para atualizar`; entrada `Ulpio_jqlang.jq` presente no registro |
| 6 | Host: exatamente 1 UAC; UAC recusado → `elevação negada` só nos elevados | ✅ 7-Zip 26.04 (EXE) via winget → `ulpio update 7zip -y`: `(1 UAC)`, 1/1 em 20,7 s. Rodada 2 com UAC recusado: `! 7zip.7zip: [elevação] elevação negada`, 0/1, 1,8 s |

## Observações

- Cada update do MSI do 7-Zip no Sandbox levou ~122 s. O log do msiexec mostra os 120 s inteiros na
  verificação de *Software Restriction Policy* do MSI não assinado. `tools/sandbox/msi-delay.ps1` rodou
  `msiexec /a` direto sobre o MSI em cache, com e sem um handle `FILE_SHARE_READ` aberto (o que o ulpio mantém
  para travar o hash): 121,6 s / 121,7 s / 121,7 s. O atraso é do Windows no Sandbox, não do ulpio.
  No host o 7-Zip está instalado via EXE, então o caminho MSI não foi medido lá.
- O `ulpio list` mostra só os pacotes gerenciados (aqui só o `jq`); Git e 7-Zip, instalados pelo winget,
  aparecem no `update` com `update-scope = all` e no `info`, como previsto na spec.
- Ao fim do aceite no host o 7-Zip ficou na 26.04 (rodada com UAC recusado).
