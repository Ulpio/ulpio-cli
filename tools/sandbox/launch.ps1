# Gera um .wsb com o ulpio.exe de release mapeado e abre o Windows Sandbox.
# Uso (host): powershell -File tools\sandbox\launch.ps1
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$exe  = Join-Path $repo 'target\release\ulpio.exe'
if (-not (Test-Path $exe)) { throw "rode 'cargo build --release' antes" }

$work = Join-Path $repo 'target\sandbox'
$bin  = Join-Path $work 'bin'
$out  = Join-Path $work 'out'
New-Item -ItemType Directory -Force $bin, $out | Out-Null
Copy-Item $exe $bin -Force
Copy-Item "$PSScriptRoot\*.ps1" $bin -Force

$wsb = @"
<Configuration>
  <Networking>Enable</Networking>
  <MappedFolders>
    <MappedFolder><HostFolder>$bin</HostFolder><SandboxFolder>C:\ulpio</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>
    <MappedFolder><HostFolder>$out</HostFolder><SandboxFolder>C:\out</SandboxFolder><ReadOnly>false</ReadOnly></MappedFolder>
  </MappedFolders>
  <LogonCommand><Command>powershell -NoProfile -Command "Set-ExecutionPolicy Bypass -Scope LocalMachine -Force; Start-Process powershell -ArgumentList '-NoExit','-ExecutionPolicy','Bypass','-Command','Set-Location C:\ulpio; Write-Host ''Rode: .\run-ulpio.ps1  (ou .\run-winget.ps1 num Sandbox novo)'''"</Command></LogonCommand>
</Configuration>
"@
$wsbPath = Join-Path $work 'ulpio.wsb'
Set-Content -Path $wsbPath -Value $wsb -Encoding utf8
Write-Host "Resultados em $out"
Start-Process $wsbPath
