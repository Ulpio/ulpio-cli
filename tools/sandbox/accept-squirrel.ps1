# Dentro de um Sandbox NOVO: aceite da fila `exe` (instaladores Squirrel um de cada vez).
#   C:\ulpio\accept-squirrel.ps1   -> saida em C:\out\accept-squirrel.txt (uns 5 min)
# 3 rodadas de `ulpio install discord Anthropic.Claude -y`, limpando entre elas. Esperado em todas:
# exit 0, as duas entradas em Apps & Features com a propria versao e as duas no `ulpio list`.
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Start-Transcript -Path 'C:\out\accept-squirrel.txt' -Force | Out-Null
$u = 'C:\ulpio\ulpio.exe'
$uninst = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$apps = @(
  @{ Key = 'Discord'; Folder = 'Discord'; Proc = 'Discord' },
  @{ Key = 'AnthropicClaude'; Folder = 'AnthropicClaude'; Proc = 'claude' }
)

function Clean {
  foreach ($a in $apps) {
    Get-Process -Name $a.Proc -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    $upd = Join-Path $env:LOCALAPPDATA "$($a.Folder)\Update.exe"
    if (Test-Path $upd) { Start-Process $upd -ArgumentList '--uninstall', '-s' -Wait }
    Start-Sleep -Seconds 3
    Get-Process -Name $a.Proc -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
    Remove-Item (Join-Path $env:LOCALAPPDATA $a.Folder) -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item "$uninst\$($a.Key)" -Recurse -Force -ErrorAction SilentlyContinue
  }
  Remove-Item (Join-Path $env:LOCALAPPDATA 'SquirrelTemp') -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item (Join-Path $env:LOCALAPPDATA 'ulpio\packages.toml') -Force -ErrorAction SilentlyContinue
}

& $u config update-scope ulpio | Out-Host
$ok = 0
foreach ($r in 1..3) {
  Write-Host "`n===== rodada $r  $(Get-Date -Format HH:mm:ss) =====" -ForegroundColor Cyan
  Clean
  $t = Measure-Command { & $u install discord Anthropic.Claude -y | Out-Host }
  $code = $LASTEXITCODE
  Write-Host ("install: {0:N1}s exit={1}" -f $t.TotalSeconds, $code)
  $good = $code -eq 0
  foreach ($a in $apps) {
    $arp = Get-ItemProperty -Path "$uninst\$($a.Key)" -ErrorAction SilentlyContinue
    $ver = if ($arp) { $arp.DisplayVersion } else { 'SEM ENTRADA' }
    Write-Host ("  ARP {0,-16} {1}" -f $a.Key, $ver)
    if (-not $arp) { $good = $false }
  }
  $list = & $u list
  $list | Out-Host
  if ($list -match 'não encontrado') { $good = $false }
  $dv = (Get-ItemProperty "$uninst\Discord" -ErrorAction SilentlyContinue).DisplayVersion
  $cv = (Get-ItemProperty "$uninst\AnthropicClaude" -ErrorAction SilentlyContinue).DisplayVersion
  if ($dv -and $dv -eq $cv) { Write-Host '  ! as duas entradas com a mesma versao (corrompido)' -ForegroundColor Red; $good = $false }
  if ($good) { $ok++; Write-Host '  OK' -ForegroundColor Green } else { Write-Host '  FALHOU' -ForegroundColor Red }
}
Clean
Write-Host "`n:: $ok de 3 rodadas OK" -ForegroundColor Cyan
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
