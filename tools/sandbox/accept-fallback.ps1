# Dentro de um Sandbox NOVO (sem winget): fallback pelo winget de ponta a ponta.
#   C:\ulpio\accept-fallback.ps1   -> saida em C:\out\accept-fallback.txt (uns 5 min)
# Tres pacotes que o Ulpio nao roda sozinho (zip com instalador dentro), um por vez:
#   ESBConsultancy.ESBUnitConv  zip + inno, sem dependencias (1,3 MB)
#   ApSIC.Xbench                zip + nullsoft, sem dependencias (9 MB)
#   Valve.SteamLink             zip + msi, depende de Microsoft.VCRedist.2015+.x86 (25 MB)
# O primeiro tambem instala o winget (bootstrap). Esperado: exit 0, "(via winget)" no plano e o
# pacote no `ulpio list` com versao.
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Start-Transcript -Path 'C:\out\accept-fallback.txt' -Force | Out-Null
$u = 'C:\ulpio\ulpio.exe'

& $u --version | Out-Host
Write-Host "winget no PATH: $([bool](Get-Command winget -ErrorAction SilentlyContinue))"
& $u config update-scope ulpio | Out-Host

$ok = 0
$pkgs = 'ESBConsultancy.ESBUnitConv', 'ApSIC.Xbench', 'Valve.SteamLink'
foreach ($p in $pkgs) {
  Write-Host "`n===== $p  $(Get-Date -Format HH:mm:ss) =====" -ForegroundColor Cyan
  $t = Measure-Command { & $u install $p -y | Out-Host }
  $code = $LASTEXITCODE
  Write-Host ("install: {0:N1}s exit={1}" -f $t.TotalSeconds, $code)
  $line = & $u list | Where-Object { $_ -like "$p *" }
  Write-Host "list: $line"
  if ($code -eq 0 -and $line -and $line -notmatch 'o encontrado') { $ok++; Write-Host '  OK' -ForegroundColor Green }
  else { Write-Host '  FALHOU' -ForegroundColor Red }
}

Write-Host "`n===== estado final =====" -ForegroundColor Cyan
& $u list | Out-Host
Write-Host "`n:: $ok de $($pkgs.Count) pacotes do fallback OK" -ForegroundColor Cyan
Copy-Item "$env:LOCALAPPDATA\ulpio\logs" 'C:\out\fallback-logs' -Recurse -Force -ErrorAction SilentlyContinue
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
