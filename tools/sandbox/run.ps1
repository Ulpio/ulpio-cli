# Roda um script de aceite num Windows Sandbox novo, sem interacao, e espera ele terminar.
# Uso (host): powershell -File tools\sandbox\run.ps1 accept-fallback.ps1 [-ScriptArgs 'B'] [-TimeoutMin 60] [-Keep]
#
# O script roda pelo LogonCommand, que no Sandbox ja e elevado (sem UAC). O `wsb exec`
# roda sem elevacao e o UAC falha, por isso nao serve para instalar pacotes de maquina.
# Ao terminar, o Sandbox fecha (a menos que -Keep) e a saida fica em target\sandbox\out.
param(
  [Parameter(Mandatory)][string]$Script,
  [string]$ScriptArgs = '',
  [int]$TimeoutMin = 60,
  [switch]$Keep
)
$ErrorActionPreference = 'Stop'
if (-not (Get-Command wsb -ErrorAction SilentlyContinue)) { throw 'wsb.exe (CLI do Windows Sandbox) nao encontrado' }

$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$exe  = Join-Path $repo 'target\release\ulpio.exe'
if (-not (Test-Path $exe)) { throw "rode 'cargo build --release' antes" }
$work = Join-Path $repo 'target\sandbox'
$bin  = Join-Path $work 'bin'
$out  = Join-Path $work 'out'
New-Item -ItemType Directory -Force $bin, $out | Out-Null
Copy-Item $exe $bin -Force
Copy-Item "$PSScriptRoot\*.ps1" $bin -Force
Copy-Item "$PSScriptRoot\..\install.ps1" $bin -Force
Copy-Item "$repo\packaging\winget" $bin -Recurse -Force
if (-not (Test-Path (Join-Path $bin $Script))) { throw "script $Script nao existe em tools\sandbox" }

$done = Join-Path $out 'run.done'
$progress = Join-Path $out 'progress.txt'
Remove-Item $done, $progress, (Join-Path $out 'run.error.txt') -ErrorAction SilentlyContinue

# Wrapper que roda o script e grava o exit code no marcador.
$wrapper = @"
`$ErrorActionPreference = 'Continue'
Set-Location C:\ulpio
. C:\ulpio\no-quickedit.ps1
try { & C:\ulpio\$Script $ScriptArgs; `$code = `$LASTEXITCODE } catch { `$_ | Out-File C:\out\run.error.txt; `$code = -1 }
"exit=`$code" | Out-File C:\out\run.done -Encoding ascii
"@
Set-Content (Join-Path $bin 'run-wrapper.ps1') -Value $wrapper -Encoding ascii

$cfg = @"
<Configuration>
  <Networking>Enable</Networking>
  <MappedFolders>
    <MappedFolder><HostFolder>$bin</HostFolder><SandboxFolder>C:\ulpio</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$out</HostFolder><SandboxFolder>C:\out</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <LogonCommand><Command>powershell -NoProfile -ExecutionPolicy Bypass -File C:\ulpio\run-wrapper.ps1</Command></LogonCommand>
</Configuration>
"@

$id = ((wsb start --config $cfg --raw) | ConvertFrom-Json).Id
Write-Host ":: Sandbox $id iniciado; rodando $Script $ScriptArgs"
# Sem uma sessao de usuario o LogonCommand nao roda: o connect faz o logon.
Start-Process wsb -ArgumentList 'connect', '--id', $id

$deadline = (Get-Date).AddMinutes($TimeoutMin)
# O accept-all grava uma linha por aceite em progress.txt: mostra conforme chegam.
$shown = 0
$nextConnect = Get-Date
$restartSeen = $null
do {
  $finished = (Test-Path $done) -or (Get-Date) -ge $deadline
  $lines = @(Get-Content $progress -Encoding utf8 -ErrorAction SilentlyContinue)
  for (; $shown -lt $lines.Count; $shown++) { Write-Host "   $($lines[$shown])" }
  # Quando o Sandbox reinicia (accept-uac), a janela pode cair ou ficar aberta sem fazer o logon
  # (conectou cedo demais). Sem logon o script nao continua: conecta de novo ate ele dizer que
  # retomou. So ha um Sandbox por vez no Windows, entao a janela e a desta rodada.
  if (-not $finished -and ($lines -match '^reiniciando') -and -not ($lines -match '^retomado')) {
    if (-not $restartSeen) { $restartSeen = Get-Date; $nextConnect = $restartSeen.AddSeconds(20) }
    $window = Get-Process WindowsSandboxRemoteSession -ErrorAction SilentlyContinue
    $stuck = $window -and (Get-Date) -ge $restartSeen.AddSeconds(120)
    if ((Get-Date) -ge $nextConnect -and (-not $window -or $stuck)) {
      if ($stuck) {
        Write-Host '   a janela do Sandbox esta aberta, mas sem logon; conectando de novo'
        $window | Stop-Process -Force -ErrorAction SilentlyContinue
      } else {
        Write-Host '   a janela do Sandbox caiu; conectando de novo'
      }
      Start-Process wsb -ArgumentList 'connect', '--id', $id
      $nextConnect = (Get-Date).AddSeconds(90)
    }
  }
  if (-not $finished) { Start-Sleep 5 }
} until ($finished)

if (Test-Path $done) {
  $result = (Get-Content $done -Raw).Trim()
  Write-Host ":: terminou ($result)"
} else {
  $result = 'timeout'
  Write-Host ":: TIMEOUT depois de $TimeoutMin min"
}
if (-not $Keep) { wsb stop --id $id | Out-Null; Write-Host ':: Sandbox encerrado' }
if ($result -ne 'exit=0') { exit 1 }
exit 0
