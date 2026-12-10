# Dentro de um Sandbox NOVO: dois instaladores Squirrel (Discord e Claude Desktop) ao mesmo tempo
# se atrapalham? Ambos extraem para %LOCALAPPDATA%\SquirrelTemp.
#   C:\ulpio\diag-squirrel.ps1   -> saida em C:\out\diag-squirrel.txt (uns 10 min)
# Controle: um de cada vez. Depois 3 rodadas com os dois disparados juntos. Em cada rodada, confere
# o codigo de saida, a entrada em Apps & Features (HKCU) e o fim do SquirrelSetup.log.
# Se aparecer o dialogo "Installation has failed", feche na hora (o script registra a falha).
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
Start-Transcript -Path 'C:\out\diag-squirrel.txt' -Force | Out-Null

$dir = 'C:\squirrel-diag'
New-Item -ItemType Directory -Force $dir | Out-Null
$apps = @(
  @{ Name = 'Discord'; Key = 'Discord'; Folder = 'Discord'; Proc = 'Discord'
     Url = 'https://stable.dl2.discordapp.net/distro/app/stable/win/x64/1.0.9273/DiscordSetup.exe' },
  @{ Name = 'Claude'; Key = 'AnthropicClaude'; Folder = 'AnthropicClaude'; Proc = 'claude'
     Url = 'https://downloads.claude.ai/releases/win32/x64/18.35363.2/Claude-46c892d3651cef29a7cebafbbdd8b13e91f4be30.exe' }
)
foreach ($a in $apps) {
  $a.File = Join-Path $dir "$($a.Name)Setup.exe"
  Invoke-WebRequest -Uri $a.Url -OutFile $a.File -UseBasicParsing
  Write-Host "baixado $($a.Name): $((Get-Item $a.File).Length) bytes"
}
$uninst = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$log = Join-Path $env:LOCALAPPDATA 'SquirrelTemp\SquirrelSetup.log'

function Report($label, $procs) {
  Write-Host "--- $label"
  foreach ($a in $apps) {
    $p = $procs[$a.Name]
    $code = if ($p) { $p.ExitCode } else { '-' }
    $arp = Get-ItemProperty -Path "$uninst\$($a.Key)" -ErrorAction SilentlyContinue
    $ver = if ($arp) { $arp.DisplayVersion } else { 'SEM ENTRADA' }
    $exe = Test-Path (Join-Path $env:LOCALAPPDATA "$($a.Folder)\Update.exe")
    Write-Host ("  {0,-8} saida={1,-12} ARP={2,-14} Update.exe={3}" -f $a.Name, $code, $ver, $exe)
  }
  if (Test-Path $log) { Write-Host '  SquirrelSetup.log (fim):'; Get-Content $log -Tail 8 | ForEach-Object { "    $_" } | Out-Host }
}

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
}

Write-Host "`n===== controle: um de cada vez  $(Get-Date -Format HH:mm:ss) =====" -ForegroundColor Cyan
Clean
$procs = @{}
foreach ($a in $apps) { $procs[$a.Name] = Start-Process $a.File -ArgumentList '--silent' -PassThru -Wait }
Start-Sleep -Seconds 5
Report 'resultado' $procs

foreach ($r in 1..3) {
  Write-Host "`n===== rodada $r : os dois juntos  $(Get-Date -Format HH:mm:ss) =====" -ForegroundColor Cyan
  Clean
  $procs = @{}
  foreach ($a in $apps) { $procs[$a.Name] = Start-Process $a.File -ArgumentList '--silent' -PassThru; $null = $procs[$a.Name].Handle }
  foreach ($a in $apps) { $procs[$a.Name].WaitForExit() }
  Start-Sleep -Seconds 5
  Report 'resultado' $procs
}

Clean
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
