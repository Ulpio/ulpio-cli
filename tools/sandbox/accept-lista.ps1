# Lista: sync-path, remove, search, export, merge com outro PC e restore.
# Saida em C:\out\accept-lista.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-lista'
$lista = 'C:\suite\lista.toml'
New-Item -ItemType Directory -Force C:\suite | Out-Null
Remove-Item $lista -ErrorAction SilentlyContinue
function Get-Lista { if (Test-Path $lista) { (Get-Content $lista -Raw -Encoding utf8) -replace "`r", '' } else { '' } }
function Get-Ids { @([regex]::Matches((Get-Lista), '(?m)^id = "(.+)"') | ForEach-Object { $_.Groups[1].Value }) }
Invoke-Ulpio config update-scope ulpio

Step '1. sync-path + install'
Invoke-Ulpio config sync-path $lista
Invoke-Ulpio install jq git discord -y
Check 'install exit 0' ($code -eq 0)
Check 'sem aviso de app nao registrado' ($out -notmatch 'aviso: o instalador de')
Invoke-Ulpio unpin discord
Write-Host "  lista: $((Get-Ids) -join ', ')"
Check 'lista com os 3, em ordem' (((Get-Ids) -join ',') -eq 'Discord.Discord,Git.Git,jqlang.jq')
Check 'Discord sem pin na lista' ((Get-Lista) -match 'id = "Discord\.Discord"\nsource = "winget"\npinned = false')
Check 'jq no bin' (Test-Path "$bin\jq.exe")
Check 'Git no registro' (Test-Path "$hklmUninstall\Git_is1")

Step '2. remove jq git'
Invoke-Ulpio remove jq git -y
Check 'exit 0' ($code -eq 0)
Check 'jq saiu' (-not (Test-Path "$bin\jq.exe") -and -not (Test-Path "$hkcuUninstall\Ulpio_jqlang.jq"))
Check 'Git saiu' (-not (Test-Path "$hklmUninstall\Git_is1"))
Check 'lista so com o Discord' (((Get-Ids) -join ',') -eq 'Discord.Discord')

Step '3. remove de nome inexistente, search e export'
Invoke-Ulpio remove pacote-que-nao-existe -y
Check 'remove inexistente exit 1' ($code -eq 1)
Invoke-Ulpio search sqlite
Check 'search acha SQLite.SQLite' ($code -eq 0 -and $out -match 'SQLite\.SQLite')
Invoke-Ulpio export -
Check 'export - imprime a lista' ($code -eq 0 -and $out -match 'id = "Discord\.Discord"')

Step '4. outro PC mudou a lista: o merge mantem a mudanca dele'
Add-Content $lista "`n[[package]]`nid = `"SQLite.SQLite`"`nsource = `"winget`"`npinned = false`nauto_pinned = false" -Encoding ascii
Invoke-Ulpio install jq -y
Check 'jq entrou' ((Get-Ids) -contains 'jqlang.jq')
Check 'SQLite do outro PC continua' ((Get-Ids) -contains 'SQLite.SQLite')

Step '5. PC novo: estado zerado e restore'
Invoke-Ulpio config sync-path none
Get-Process Discord, Update -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Start-Sleep 2
Invoke-Ulpio remove jq discord -y
Check 'remove exit 0' ($code -eq 0)
Remove-Item $root -Recurse -Force
Invoke-Ulpio config update-scope ulpio
Invoke-Ulpio restore $lista -y
Check 'restore exit 0' ($code -eq 0)
Check 'sem aviso de app nao registrado' ($out -notmatch 'aviso: o instalador de')
Invoke-Ulpio list
foreach ($id in 'Discord.Discord', 'jqlang.jq', 'SQLite.SQLite') {
  Check "$id restaurado" ($out -match "(?m)^$([regex]::Escape($id)) {2,}\d")
}
Check 'pin segue a lista (Discord solto)' ($out -notmatch 'Discord\.Discord.*fixado')
Invoke-Ulpio restore $lista -y
Check '2o restore nao instala nada' ($code -eq 0 -and ([regex]::Matches($out, 'j. gerenciado')).Count -eq 3)

Step '6. sync-path para lista existente nao sobrescreve'
$antes = (Get-FileHash $lista).Hash
Invoke-Ulpio config sync-path $lista
Check 'lista intacta' ((Get-FileHash $lista).Hash -eq $antes)

Copy-Item $lista C:\out\lista.toml -Force
Stop-Accept
