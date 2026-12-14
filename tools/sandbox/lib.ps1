# Funcoes comuns dos accept-*.ps1 (dentro do Sandbox). Uso:
#   . C:\ulpio\lib.ps1; Start-Accept 'accept-x'   ...   Stop-Accept
# So ASCII: o PowerShell 5.1 le .ps1 sem BOM como ANSI. Para comparar texto acentuado do ulpio,
# use '.' no lugar da letra (ex.: 'n.o encontrado').
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
. C:\ulpio\no-quickedit.ps1
$u = 'C:\ulpio\ulpio.exe'
$env:ULPIO_LANG = 'pt' # os aceites conferem os textos em portugues
$root = Join-Path $env:LOCALAPPDATA 'ulpio'
$bin = Join-Path $root 'bin'
$wingetExe = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\winget.exe'
$hkcuUninstall = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$hklmUninstall = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
$fails = 0
$code = 0
$out = ''

function Start-Accept($name) { Start-Transcript -Path "C:\out\$name.txt" -Force | Out-Null }
function Step($t) { Write-Host "`n===== $t  $(Get-Date -Format HH:mm:ss) =====" -ForegroundColor Cyan }
function Check($label, $ok) {
  if ($ok) { Write-Host "  OK   $label" -ForegroundColor Green }
  else { Write-Host "  FALHA $label" -ForegroundColor Red; $script:fails++ }
}
# Roda o ulpio mostrando a saida; deixa o texto em $out e o codigo de saida em $code.
function Invoke-Ulpio {
  Write-Host "> ulpio $args"
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $lines = @(& $script:u @args 2>&1 | ForEach-Object { "$_" })
  $script:code = $LASTEXITCODE
  $script:out = $lines -join "`n"
  $lines | ForEach-Object { Write-Host "  | $_" }
  Write-Host ("  exit={0} {1:n1}s" -f $script:code, $sw.Elapsed.TotalSeconds)
}
function Stop-Accept {
  Step "FIM: $script:fails falha(s)"
  Stop-Transcript | Out-Null
  exit $script:fails
}
