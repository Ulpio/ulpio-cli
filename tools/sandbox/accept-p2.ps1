# Dentro do Sandbox: roda todo o aceite do P2 sem interação e grava a saída em C:\out\p2-accept.txt.
$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
$u = 'C:\ulpio\ulpio.exe'
$keys = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*',
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
Start-Transcript -Path C:\out\p2-accept.txt -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" -ForegroundColor Cyan }
function Uninstall-Entries {
  $all = Get-ItemProperty $keys -ErrorAction SilentlyContinue | Where-Object DisplayName -match 'Git|7-Zip|jq'
  $all | Select-Object DisplayName, DisplayVersion, PSChildName, WindowsInstaller | Format-Table -AutoSize | Out-String | Write-Host
  foreach ($n in 'Git', '7-Zip') {
    $c = @($all | Where-Object DisplayName -match "^$n").Count
    Write-Host ("{0}: {1} entrada(s) {2}" -f $n, $c, $(if ($c -gt 1) { '<-- DUPLICATA' } else { 'ok' }))
  }
}
function Install-Old7zip {
  winget uninstall --id 7zip.7zip -e --all-versions --silent --force --accept-source-agreements | Out-Null
  winget install --id 7zip.7zip -e --version 26.04 --source winget --silent --accept-package-agreements --accept-source-agreements | Out-Null
  Write-Host '7-Zip antigo reinstalado:'
  Uninstall-Entries
}

Step '1. Preparacao (winget + Git/7-Zip antigos + jq pelo ulpio)'
& C:\ulpio\setup-p2.ps1
Uninstall-Entries

Step '2. Primeiro update (escopo: todos os programas)'
& $u config update-scope all
$t = Measure-Command { & $u update -y | Out-Host }
Write-Host ("tempo: {0:n1}s" -f $t.TotalSeconds)

Step '3. Entradas no registro (procurar duplicatas)'
Uninstall-Entries

Step '3b. Segundo update (deve ser "Nada para atualizar")'
$t = Measure-Command { & $u update -y | Out-Host }
Write-Host ("tempo: {0:n1}s" -f $t.TotalSeconds)

Step '4. Em uso: 7-Zip antigo aberto (deve sair "em uso")'
Install-Old7zip
$p = Start-Process 'C:\Program Files\7-Zip\7zFM.exe' -PassThru
Start-Sleep 3
& $u update -y | Out-Host
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

Step '4b. 7-Zip fechado: agora deve atualizar, sem duplicar'
& $u update -y | Out-Host
Uninstall-Entries

Step '5. Pin, list, info'
& $u pin jq | Out-Host
& $u list | Out-Host
& $u info git | Out-Host
& $u unpin jq | Out-Host

Step 'FIM'
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
