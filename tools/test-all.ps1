# Todos os testes do Ulpio com um comando: clippy, cargo test e os aceites, estes num Windows
# Sandbox so, sem cliques.
# Uso: powershell -ExecutionPolicy Bypass -File tools\test-all.ps1 [-Only catalogo,uac] [-SkipHost] [-Keep]
#   -Only      so estes aceites no Sandbox (nomes em tools\sandbox\accept-all.ps1)
#   -SkipHost  pula clippy e cargo test
#   -Keep      deixa o Sandbox aberto no fim
param([string]$Only = '', [switch]$SkipHost, [switch]$Keep)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..").Path
$bin = Join-Path $repo 'target\sandbox\bin'
New-Item -ItemType Directory -Force $bin | Out-Null

function Invoke-Cargo($label, [string[]]$cargoArgs) {
  Write-Host ":: $label"
  # Com 'Stop', o PowerShell 5.1 pode tratar o stderr do cargo como erro.
  $ErrorActionPreference = 'Continue'
  & cargo $cargoArgs
  if ($LASTEXITCODE -ne 0) { throw "falhou: $label" }
}

Push-Location $repo
try {
  if (-not $SkipHost) {
    Invoke-Cargo 'clippy' @('clippy', '-q', '--release', '--all-targets', '--', '-D', 'warnings')
    Invoke-Cargo 'cargo test' @('test', '-q', '--release')
  }
  Invoke-Cargo 'build de release' @('build', '-q', '--release')

  # Binario de teste do accept-uac (roda o teste ignorado que precisa de UAC).
  $json = Invoke-Cargo 'binario de teste (uac)' @('test', '-q', '--release', '--test', 'exec', '--no-run', '--message-format=json')
  $testExe = $json | Where-Object { $_ -like '{*' } | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.executable -and $_.target.name -eq 'exec' } | Select-Object -Last 1 -ExpandProperty executable
  if (-not $testExe) { throw 'o cargo nao informou o binario do teste exec' }
  Copy-Item $testExe (Join-Path $bin 'exec-tests.exe') -Force

  # O mesmo codigo com versao 0.0.1, para a auto-atualizacao do accept-release.
  $old = Join-Path $repo 'target\v0.0.1\src-tree'
  if (Test-Path $old) { Remove-Item $old -Recurse -Force }
  New-Item -ItemType Directory -Force $old | Out-Null
  Copy-Item src, .cargo, build.rs, ulpio.exe.manifest, Cargo.toml, Cargo.lock $old -Recurse
  $toml = [IO.File]::ReadAllText("$old\Cargo.toml")
  [IO.File]::WriteAllText("$old\Cargo.toml", ([regex]'(?m)^version\s*=\s*"[^"]+"').Replace($toml, 'version = "0.0.1"', 1))
  Push-Location $old
  try { Invoke-Cargo 'build 0.0.1' @('build', '-q', '--release', '--target-dir', "$repo\target\v0.0.1\target") } finally { Pop-Location }
  Copy-Item "$repo\target\v0.0.1\target\release\ulpio.exe" (Join-Path $bin 'ulpio-0.0.1.exe') -Force
} finally { Pop-Location }

$summary = Join-Path $repo 'target\sandbox\out\accept-all.txt'
Remove-Item $summary -ErrorAction SilentlyContinue
$run = @{ Script = 'accept-all.ps1'; TimeoutMin = 180; Keep = $Keep }
if ($Only) { $run.ScriptArgs = "-Only '$Only'" }
& "$PSScriptRoot\sandbox\run.ps1" @run
$code = $LASTEXITCODE
if (Test-Path $summary) { Get-Content $summary -Encoding utf8 | Out-Host }
exit $code
