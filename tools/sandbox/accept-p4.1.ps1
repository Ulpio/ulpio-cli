# Dentro do Sandbox (elevado, sem winget): aceite do P4.1 (bootstrap do winget + ulpio repair winget).
#   C:\ulpio\accept-p4.1.ps1   -> saida em C:\out\p4.1-accept.txt
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Start-Transcript -Path 'C:\out\p4.1-accept.txt' -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" -ForegroundColor Cyan }
function Timed($label, [scriptblock]$b) {
  $t = Measure-Command { & $b | Out-Host }
  Write-Host ("{0}: {1:n1}s exit={2}" -f $label, $t.TotalSeconds, $LASTEXITCODE)
}

$u = 'C:\ulpio\ulpio.exe'
$alias = "$env:LOCALAPPDATA\Microsoft\WindowsApps\winget.exe"

Step '0. versao e estado inicial (sem winget)'
& $u --version
Write-Host ("winget no PATH: {0}" -f [bool](Get-Command winget -ErrorAction SilentlyContinue))
Write-Host ("alias existe: {0}" -f (Test-Path $alias))

Step '1. config update-scope ulpio (marca a 1a execucao como respondida)'
& $u config update-scope ulpio | Out-Host

Step '2. dry-run: deve mostrar "(winget, para o fallback de ...)"'
Timed 'install --dry-run' { & $u install drsaint.WixTool.Red jqlang.jq --dry-run }

Step '3. install real (-y): instala o winget e depois os pacotes'
Timed 'install real' { & $u install drsaint.WixTool.Red jqlang.jq -y }

Step '3b. verificacao pos-install'
try { $v = & $alias --version 2>&1; Write-Host ("winget (alias) --version: {0}" -f $v) } catch { Write-Host "winget (alias) falhou: $_" }
$cmd = Get-Command winget -ErrorAction SilentlyContinue
if ($cmd) {
  Write-Host ("Get-Command winget: {0}" -f $cmd.Source)
  try { $v = & winget --version 2>&1; Write-Host ("winget --version: {0}" -f $v) } catch { Write-Host "winget falhou: $_" }
} else {
  Write-Host 'Get-Command winget: NAO encontrado'
}
Get-AppxPackage Microsoft.DesktopAppInstaller, Microsoft.VCLibs.140.00.UWPDesktop, Microsoft.VCLibs.140.00, Microsoft.WindowsAppRuntime.1.8 |
  Select-Object Name, Version, PackageFamilyName | Format-Table -AutoSize | Out-Host
& $u list | Out-Host

Step '4. repair winget (esperado: ja funciona)'
Timed 'repair winget' { & $u repair winget }

Step '5. repair winget --force -y (esperado: pronto)'
Timed 'repair winget --force' { & $u repair winget --force -y }
try { $v = & $alias --version 2>&1; Write-Host ("winget (alias) --version apos --force: {0}" -f $v) } catch { Write-Host "winget (alias) falhou: $_" }

Step 'FIM'
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
