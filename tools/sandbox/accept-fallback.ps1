# Fallback pelo winget de ponta a ponta, com o bootstrap do proprio winget. Precisa comecar SEM
# winget. Saida em C:\out\accept-fallback.txt
#   ESBConsultancy.ESBUnitConv  zip + inno, sem dependencias
#   ApSIC.Xbench                zip + nullsoft, sem dependencias
#   Valve.SteamLink             zip + msi, depende de Microsoft.VCRedist.2015+.x86 (uns 6 min)
. C:\ulpio\lib.ps1
Start-Accept 'accept-fallback'
Invoke-Ulpio config update-scope ulpio

Step '1. dry-run sem winget planeja o App Installer'
Check 'comeca sem winget' (-not (Test-Path $wingetExe))
Invoke-Ulpio install ESBConsultancy.ESBUnitConv --dry-run
Check 'exit 0' ($code -eq 0)
Check 'winget no plano' ($out -match 'winget, para o fallback de')

foreach ($p in 'ESBConsultancy.ESBUnitConv', 'ApSIC.Xbench', 'Valve.SteamLink') {
  Step "2. install $p"
  Invoke-Ulpio install $p -y
  Check "$p exit 0" ($code -eq 0)
  Check "$p via winget" ($out -match 'via winget')
  Invoke-Ulpio list
  Check "$p no list com versao" ($out -match "(?m)^$([regex]::Escape($p)) {2,}\d")
}

Step '3. winget instalado'
$v = & $wingetExe --version 2>&1
Write-Host "  winget --version: $v"
Check 'winget responde' ("$v" -match '^v\d')

Step '4. repair winget'
Invoke-Ulpio repair winget
Check 'ja funciona' ($code -eq 0 -and $out -match 'funciona')
Invoke-Ulpio repair winget --force -y
Check '--force reinstala' ($code -eq 0 -and $out -match 'pronto')
$v = & $wingetExe --version 2>&1
Check 'winget responde depois do --force' ("$v" -match '^v\d')

Copy-Item "$root\logs" 'C:\out\fallback-logs' -Recurse -Force -ErrorAction SilentlyContinue
Stop-Accept
