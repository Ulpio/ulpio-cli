# Dentro do Sandbox: aceite do P3 sem interação.
#   Sandbox A: C:\ulpio\accept-p3.ps1 A   -> instala, exporta, remove, busca  (saída em C:\out\p3-accept-A.txt)
#   Sandbox B: C:\ulpio\accept-p3.ps1 B   -> num Sandbox NOVO, restaura a lista do A (saída em C:\out\p3-accept-B.txt)
param([ValidateSet('A','B')][string]$Fase = 'A')
$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$u = 'C:\ulpio\ulpio.exe'
$lista = 'C:\out\lista.toml'
$keys = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
Start-Transcript -Path "C:\out\p3-accept-$Fase.txt" -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" -ForegroundColor Cyan }
function Uninstall-Entries {
  Get-ItemProperty $keys -ErrorAction SilentlyContinue |
    Where-Object { $_.DisplayName -match 'Git|7-Zip|jq|Discord' -or $_.PSChildName -like 'Ulpio_*' } |
    Select-Object DisplayName, DisplayVersion, PSChildName |
    Format-Table -AutoSize | Out-String | Write-Host
}
function Show-List {
  if (Test-Path $lista) { Get-Content $lista -Encoding utf8 | Write-Host } else { Write-Host "(sem $lista)" }
}

if ($Fase -eq 'A') {
  Step 'A1. sync-path + install (jq git 7zip discord) + unpin discord'
  Remove-Item $lista -ErrorAction SilentlyContinue   # sync-path não sobrescreve lista existente
  & $u config sync-path $lista | Out-Host
  $t = Measure-Command { & $u install jq git 7zip discord -y | Out-Host }
  Write-Host ("tempo: {0:n1}s" -f $t.TotalSeconds)
  & $u unpin discord | Out-Host
  & $u list | Out-Host
  Write-Host '--- lista sincronizada (ordenada, Discord pinned = false):'
  Show-List
  Uninstall-Entries
  Write-Host ("bin\jq.exe existe: {0}" -f (Test-Path "$env:LOCALAPPDATA\ulpio\bin\jq.exe"))

  Step 'A2. remove jq git'
  $t = Measure-Command { & $u remove jq git -y | Out-Host }
  Write-Host ("tempo: {0:n1}s" -f $t.TotalSeconds)
  Write-Host '--- registro (Ulpio_jqlang.jq e Git_is1 devem sumir):'
  Uninstall-Entries
  Write-Host ("Ulpio_jqlang.jq presente: {0}" -f (Test-Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Ulpio_jqlang.jq'))
  Write-Host ("Git_is1 presente: {0}" -f (Test-Path 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Git_is1'))
  Write-Host ("bin\jq.exe existe: {0}" -f (Test-Path "$env:LOCALAPPDATA\ulpio\bin\jq.exe"))
  Write-Host '--- lista (sem jq e Git):'
  Show-List
  & $u list | Out-Host

  Step 'A3. remove de algo nao gerenciado / inexistente'
  & $u remove pacote-que-nao-existe -y | Out-Host
  Write-Host "exit=$LASTEXITCODE"

  Step 'A4. search sqlite'
  & $u search sqlite | Out-Host

  Step 'A5. export para stdout'
  & $u export - | Out-Host
} else {
  Step 'B1. restore da lista do Sandbox A'
  if (-not (Test-Path $lista)) { Write-Host "falta ${lista}: rode a fase A antes" -ForegroundColor Red }
  Show-List
  $t = Measure-Command { & $u restore $lista -y | Out-Host }
  Write-Host ("tempo: {0:n1}s exit={1}" -f $t.TotalSeconds, $LASTEXITCODE)
  & $u list | Out-Host
  Uninstall-Entries

  Step 'B2. segundo restore (so "ja gerenciado")'
  $t = Measure-Command { & $u restore $lista -y | Out-Host }
  Write-Host ("tempo: {0:n1}s exit={1}" -f $t.TotalSeconds, $LASTEXITCODE)

  Step 'B3. sync-path apontando para a lista existente (nao pode sobrescrever)'
  $antes = (Get-FileHash $lista).Hash
  & $u config sync-path $lista | Out-Host
  Write-Host ("lista intacta: {0}" -f ((Get-FileHash $lista).Hash -eq $antes))
  & $u config sync-path none | Out-Host
}

Step 'FIM'
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
