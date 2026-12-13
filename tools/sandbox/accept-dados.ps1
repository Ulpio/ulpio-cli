# Instalado pela v0.5.0 publicada e atualizado pela versao nova: os arquivos que o app portatil
# gravou na propria pasta continuam, e a lista do sync-path mantem os pacotes de outro PC.
# PHP: zip com DLLs ao lado do exe (atalho .shim). ripgrep: zip com um exe so (hard link).
# Saida em C:\out\accept-dados.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-dados'
$new = $u
$old = Join-Path $env:TEMP 'ulpio-0.5.0.exe'
$ids = 'PHP.PHP.8.4', 'BurntSushi.ripgrep.MSVC'
$sync = 'C:\sync\ulpio.toml'
function Get-App($id) { Join-Path $root "apps\$id" }
function Get-Names($id) {
  $d = Get-App $id
  @(Get-ChildItem $d -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object { $_.FullName.Substring($d.Length + 1) } | Sort-Object)
}
# O `update` so age se a versao registrada for antiga.
function Set-OldVersion { foreach ($id in $ids) { Set-ItemProperty "$hkcuUninstall\Ulpio_$id" DisplayVersion '0.0.1' } }

Step '0. v0.5.0 publicada'
for ($i = 0; $i -lt 5 -and -not (Test-Path $old); $i++) {
  try { Invoke-WebRequest 'https://github.com/Ulpio/ulpio-cli/releases/download/v0.5.0/ulpio.exe' -OutFile $old -UseBasicParsing }
  catch { Write-Host "  $_"; Start-Sleep 5 }
}
$u = $old
Invoke-Ulpio --version
Check 'e a 0.5.0' ($out -match '0\.5\.0')
New-Item -ItemType Directory -Force 'C:\sync' | Out-Null
[IO.File]::WriteAllText($sync, "format = 1`n[[package]]`nid = `"Git.Git`"`nsource = `"winget`"`n")
Invoke-Ulpio config sync-path $sync
Invoke-Ulpio install @ids jqlang.jq -y
Check 'portateis instalados' ($code -eq 0)
$before = @{}; foreach ($id in $ids) { $before[$id] = Get-Names $id; Write-Host "  $id $($before[$id].Count) arquivos" }
Check 'Git do outro PC na lista' ((Get-Content $sync -Raw) -match 'Git\.Git')

# Um unico comando na v0.5.0: o segundo ja tiraria o Git da lista (o defeito que a v0.5.1 corrige).
Step '1a. primeiro comando da versao nova e um remove: so o pacote deste PC sai da lista'
Check 'jq na lista' ((Get-Content $sync -Raw) -match 'jqlang')
$u = $new
Invoke-Ulpio remove jqlang.jq -y
$l = Get-Content $sync -Raw
Check 'jq saiu; Git, PHP e ripgrep ficam' ($l -notmatch 'jqlang' -and $l -match 'Git\.Git' -and $l -match 'PHP' -and $l -match 'ripgrep')

Step '1b. o app grava dados; a versao nova atualiza'
Start-Sleep 12
foreach ($id in $ids) {
  New-Item -ItemType Directory -Force "$(Get-App $id)\perfil" | Out-Null
  Set-Content "$(Get-App $id)\perfil\dados.db" 'meus dados'
}
# Um arquivo do proprio pacote, alterado pelo usuario.
Add-Content "$(Get-App 'PHP.PHP.8.4')\php.ini-development" '; minha linha'
Set-OldVersion
$u = $new
Invoke-Ulpio update -y
Check 'update exit 0' ($code -eq 0 -and $out -match '2 atualizados')
foreach ($id in $ids) {
  $mine = @('perfil\dados.db')
  if ($id -like 'PHP*') { $mine += 'php.ini-development.novo' }
  $extra = @(Get-Names $id | Where-Object { $_ -notin $before[$id] })
  $gone = @($before[$id] | Where-Object { $_ -notin (Get-Names $id) })
  Write-Host "  $id a mais: $extra / sumiram: $gone"
  Check "$id so ganhou os arquivos do usuario" (-not $gone -and -not (Compare-Object $extra $mine))
  Check "$id dados intactos" ((Get-Content "$(Get-App $id)\perfil\dados.db") -eq 'meus dados')
}
Check 'arquivo alterado continua do usuario' ((Get-Content "$(Get-App 'PHP.PHP.8.4')\php.ini-development" -Raw) -match 'minha linha')
& "$bin\rg.exe" --version | Select-Object -First 1 | Out-Host
Check 'rg roda' ($LASTEXITCODE -eq 0)
Check 'Git do outro PC continua na lista' ((Get-Content $sync -Raw) -match 'Git\.Git')

Step '2. mais um update, agora com o registro dos arquivos'
Set-OldVersion
Invoke-Ulpio update -y
Check 'update exit 0' ($code -eq 0 -and $out -match '2 atualizados')
Check 'dados intactos' (@($ids | Where-Object { (Get-Content "$(Get-App $_)\perfil\dados.db") -eq 'meus dados' }).Count -eq 2)
Check 'sem sobras em apps' (-not (Get-ChildItem "$root\apps" -Force | Where-Object Name -match '^\.(new|old)-'))

Step '3. remove mantem os dados e a lista'
Invoke-Ulpio remove @ids -y
Check 'remove exit 0' ($code -eq 0)
Check 'avisa da pasta' ($out -match 'continuam em')
Check 'ripgrep: so os dados' (-not (Compare-Object (Get-Names 'BurntSushi.ripgrep.MSVC') @('perfil\dados.db')))
Check 'comandos removidos' (-not (Test-Path "$bin\rg.exe") -and -not (Test-Path "$bin\php.exe"))
Check 'lista: fica so o Git do outro PC' ((Get-Content $sync -Raw) -match 'Git\.Git' -and (Get-Content $sync -Raw) -notmatch 'ripgrep|PHP')
Remove-Item $old -ErrorAction SilentlyContinue
Stop-Accept
