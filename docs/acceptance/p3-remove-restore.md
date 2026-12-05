# P3 — aceite do `ulpio remove` / `export` / `restore` / `search` / lista sincronizada (Windows Sandbox + host)

Preparação (host): `cargo build --release` e `powershell -File tools\sandbox\launch.ps1`.
No Sandbox A: `C:\ulpio\accept-p3.ps1 A`; num Sandbox novo (B): `C:\ulpio\accept-p3.ps1 B`. O B restaura a
`C:\out\lista.toml` escrita pelo A (pasta mapeada do host). Saída em `target\sandbox\out\p3-accept-{A,B}.txt`.

Build testado: c3a47bd.

## Checklist

| # | Critério | Resultado |
|---|----------|-----------|
| 1 | Sandbox A: `config sync-path` + `install jq git 7zip discord` + `unpin discord` → lista ordenada, Discord `pinned = false` | ✅ 4/4 instalados em 31,3 s; `lista.toml` com 7zip, Discord, Git, jq em ordem, todos `pinned = false` |
| 2 | Sandbox A: `remove jq git` → `Ulpio_jqlang.jq` e `Git_is1` somem, `bin\jq.exe` some, lista sem jq/Git | ✅ 2/2 removidos em 1,4 s; as duas entradas e o `jq.exe` sumiram; lista e `ulpio list` só com 7zip e Discord |
| 3 | Sandbox A: `search sqlite` lista resultados; `export -` imprime a lista | ✅ 30 resultados em colunas alinhadas; `export -` igual à lista sincronizada |
| 4 | Sandbox B (novo): `restore C:\out\lista.toml -y` → 7-Zip e Discord, Discord **não** fixado; 2ª rodada só `já gerenciado` | ✅ 2/2 em 17,1 s; `ulpio list` sem `fixado`; 2ª rodada: 2 × `já gerenciado pelo Ulpio`, 0,2 s |
| 5 | Sandbox B: `config sync-path` apontando para lista existente não a sobrescreve (correção C1 da revisão final) | ✅ hash igual antes/depois; mensagem `a lista em C:\out\lista.toml já existe; rode ulpio restore…` |
| 6 | Host: portátil removido pelo botão Desinstalar de Apps e Recursos | ✅ botão habilitado; abriu o console do ulpio, confirmação `S`, `Ulpio_jqlang.jq` e `bin\jq.exe` sumiram |
| 7 | Host: `remove 7zip` (Machine) → exatamente 1 UAC; UAC recusado → `elevação negada`, continua instalado e na lista | ✅ `(1 UAC)`, removido em 3,3 s. Reinstalado (`(1 UAC)`, 2,3 s). Recusado: `! 7zip.7zip: [elevação] elevação negada`, 0/1, 1,2 s; `7z.exe` presente e `7zip.7zip 26.06` no `ulpio list` |

## Observações

- O jq do host era da era P1 (portátil sem entrada em Apps e Recursos, `versão desconhecida` no `list`).
  `ulpio remove jq` o removeu normalmente; a reinstalação criou a entrada `Ulpio_jqlang.jq` sem `NoRemove`.
  Portáteis instalados no P2 mantêm `NoRemove=1` até serem reinstalados/atualizados (minor M1, adiado).
- `ulpio remove pacote-que-nao-existe -y` responde `nome ambíguo; use o ID exato` em vez de "não encontrado":
  a resolução por nome (do P1) acha candidatos parecidos no catálogo e com `-y` não há escolha. Sai com 1.
- No `restore`, a linha de instalação do Discord mostra `(auto-pin)`, mas o estado final segue a lista (sem pin).
- O `search` corta em 30 resultados sem avisar (minor adiado).
- A `UninstallString` aponta para o `ulpio.exe` que fez a instalação (aqui `target\release\ulpio.exe`).
- Ao fim do aceite no host o 7-Zip 26.06 ficou instalado e gerenciado pelo ulpio.
