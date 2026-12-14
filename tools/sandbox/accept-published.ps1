# Depois de publicar uma release: a versao anterior publicada se atualiza para ela e os pacotes
# instalados antes continuam funcionando. Nao faz parte da suite. Host:
#   powershell -ExecutionPolicy Bypass -File tools\sandbox\run.ps1 accept-published.ps1 -ScriptArgs '-From v0.5.0 -To v0.5.1'
# Saida em C:\out\accept-published.txt
param([Parameter(Mandatory)][string]$From, [Parameter(Mandatory)][string]$To)
. C:\ulpio\lib.ps1
Start-Accept 'accept-published'
$base = 'https://github.com/Ulpio/ulpio-cli/releases/download'
function Get-Release($tag, $file) {
  for ($i = 0; $i -lt 5; $i++) {
    try { Invoke-WebRequest "$base/$tag/ulpio.exe" -OutFile $file -UseBasicParsing; return } catch { Write-Host "  $_"; Start-Sleep 5 }
  }
}

Step "0. $From publicada, com pacotes instalados"
New-Item -ItemType Directory -Force $bin | Out-Null
$u = "$bin\ulpio.exe"
Get-Release $From $u
Check "comeca na $From" ("$(& $u --version)" -eq "ulpio $($From.TrimStart('v'))")
Invoke-Ulpio config update-scope ulpio
Invoke-Ulpio install jq SQLite.SQLite -y
Check 'pacotes instalados' ($code -eq 0)
# Desatualizado: quem deve atualiza-lo e a versao nova, no mesmo comando.
Invoke-Ulpio install BurntSushi.ripgrep.MSVC@14.1.0 -y
Check 'ripgrep 14.1.0 instalado' ($code -eq 0)
Invoke-Ulpio unpin BurntSushi.ripgrep.MSVC

Step "1. ulpio update leva para a $To"
Invoke-Ulpio update -y
Check 'exit 0' ($code -eq 0)
$self = $out.IndexOf(':: ulpio atualizado')
$rg = $out.IndexOf('+ BurntSushi.ripgrep.MSVC')
Check 'o ulpio se atualizou antes, e o ripgrep no mesmo comando' ($self -ge 0 -and $rg -gt $self)
Check "chegou na $To" ("$(& $u --version)" -eq "ulpio $($To.TrimStart('v'))")
$new = "$env:TEMP\published.exe"
Get-Release $To $new
Check 'mesmo arquivo da release' ((Get-FileHash $u).Hash -eq (Get-FileHash $new).Hash)

Step '2. os pacotes de antes continuam no lugar'
Invoke-Ulpio list
Check 'list mostra os dois' ($code -eq 0 -and $out -match 'jqlang\.jq' -and $out -match 'SQLite\.SQLite')
Check '.old apagado' (-not (Test-Path "$u.old"))
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
Check 'jq responde' ("$(jq --version)" -match '^jq-')
Check 'sqlite3 responde' ("$(sqlite3 --version)" -match '^3\.')
Invoke-Ulpio update -y
Check 'segundo update exit 0' ($code -eq 0)
Invoke-Ulpio remove jq SQLite.SQLite BurntSushi.ripgrep.MSVC -y
Check 'remove exit 0' ($code -eq 0)

Stop-Accept
