# O manifest de packaging\winget num Windows limpo: instala, atualiza e remove o Ulpio pelo winget,
# com os pacotes do Ulpio no lugar em cada etapa. Nao faz parte da suite (baixa a release do
# manifest, que ja precisa estar publicada). Host:
#   powershell -ExecutionPolicy Bypass -File tools\sandbox\run.ps1 accept-winget-manifest.ps1 -ScriptArgs '-From v0.8.0'
# Saida em C:\out\accept-winget-manifest.txt
param([Parameter(Mandatory)][string]$From)
. C:\ulpio\lib.ps1
Start-Accept 'accept-winget-manifest'
$manifest = 'C:\ulpio\winget'
$new = ([regex]'PackageVersion: (\S+)').Match((Get-Content "$manifest\Ulpio.Ulpio.yaml" -Raw)).Groups[1].Value
$old = $From.TrimStart('v')

function Invoke-Winget {
  Write-Host "> winget $args"
  $lines = @(& $script:wingetExe @args 2>&1 | ForEach-Object { "$_" } | Where-Object { $_ -match '\w' })
  $script:code = $LASTEXITCODE
  $script:out = $lines -join "`n"
  $lines | ForEach-Object { Write-Host "  | $_" }
  Write-Host "  exit=$script:code"
}
# Como um terminal novo: PATH relido do registro.
function Reset-Path {
  $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
}
# Um atalho quebrado lanca excecao, que encerraria o script.
function Get-Version($name) { try { "$(& $name --version 2>&1)" } catch { "$_" } }
function Check-Apps($when) {
  Check "jq responde $when" ((Get-Version jq) -match '^jq-')
  Check "sqlite3 responde $when" ((Get-Version sqlite3) -match '^3\.')
}

Step '0. winget no Sandbox e manifest da versao anterior'
Invoke-Ulpio repair winget -y
Check 'winget instalado' ($code -eq 0 -and (Test-Path $wingetExe))
Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue
Invoke-Winget settings --enable LocalManifestFiles
$oldManifest = Join-Path $env:TEMP 'manifest-old'
New-Item -ItemType Directory -Force $oldManifest | Out-Null
$sha = (Invoke-WebRequest "https://github.com/Ulpio/ulpio-cli/releases/download/$From/ulpio.exe.sha256" -UseBasicParsing).Content
if ($sha -is [byte[]]) { $sha = [Text.Encoding]::ASCII.GetString($sha) }
$sha = ($sha.Trim() -split '\s+')[0]
foreach ($f in Get-ChildItem $manifest -Filter *.yaml) {
  $t = [IO.File]::ReadAllText($f.FullName).Replace($new, $old) -replace 'InstallerSha256: \S+', "InstallerSha256: $sha"
  [IO.File]::WriteAllText("$oldManifest\$($f.Name)", $t)
}

Step '1. winget validate'
Invoke-Winget validate --manifest $manifest
Check 'manifest valido, sem avisos' ($code -eq 0)

Step "2. winget install da $old"
Invoke-Winget install --manifest $oldManifest --accept-package-agreements --accept-source-agreements --disable-interactivity
Check 'exit 0' ($code -eq 0)
Reset-Path
$cmd = Get-Command ulpio -ErrorAction SilentlyContinue
Write-Host "  ulpio: $($cmd.Source)"
Get-Item $cmd.Source -ErrorAction SilentlyContinue | Format-List FullName, LinkType, Target | Out-Host
Check "ulpio no PATH, na $old" ("$(ulpio --version)" -eq "ulpio $old")

Step '3. o Ulpio do winget instala portateis (um sozinho, um com arquivos ao lado)'
$u = 'ulpio'
Invoke-Ulpio config update-scope all
Invoke-Ulpio install jq SQLite.SQLite -y
Check 'exit 0' ($code -eq 0)
Get-ChildItem $bin | Format-Table Name, Length, LinkType, Target -AutoSize | Out-String -Width 250 | Out-Host
Reset-Path
Check-Apps 'depois de instalar'
Invoke-Ulpio doctor
Check 'doctor sem erros' ($code -eq 0)
Invoke-Ulpio update -y
Check 'ulpio update exit 0' ($code -eq 0)
Check 'nao se troca por fora do winget' ("$(ulpio --version)" -eq "ulpio $old")

Step "4. winget leva para a $new"
Invoke-Winget install --manifest $manifest --accept-package-agreements --accept-source-agreements --disable-interactivity
Check 'exit 0' ($code -eq 0)
Check "ulpio na $new" ("$(ulpio --version)" -eq "ulpio $new")
Check-Apps 'depois de atualizar o Ulpio'
Invoke-Ulpio list
Check 'list mostra os dois' ($code -eq 0 -and $out -match 'jqlang\.jq' -and $out -match 'SQLite\.SQLite')
Invoke-Ulpio install --force SQLite.SQLite -y
Check 'reinstala com a versao nova' ($code -eq 0)
Check-Apps 'depois de reinstalar'

Step '5. winget uninstall: so o Ulpio sai'
Invoke-Winget uninstall --manifest $manifest --accept-source-agreements --disable-interactivity
Check 'exit 0' ($code -eq 0)
Reset-Path
Check 'ulpio fora do PATH' (-not (Get-Command ulpio -ErrorAction SilentlyContinue))
Check-Apps 'depois de remover o Ulpio'

Step '6. este build, aberto por um link como o do winget: os atalhos nao dependem do link'
$pkg = Join-Path $env:TEMP 'pkg'
$links = Join-Path $env:TEMP 'links'
New-Item -ItemType Directory -Force $pkg, $links | Out-Null
Copy-Item C:\ulpio\ulpio.exe $pkg -Force
New-Item -ItemType SymbolicLink -Path "$links\ulpio.exe" -Target "$pkg\ulpio.exe" -Force | Out-Null
$u = "$links\ulpio.exe"
Invoke-Ulpio install --force SQLite.SQLite -y
Check 'exit 0' ($code -eq 0)
Check 'atalho nao e link simbolico' ((Get-Item "$bin\sqlite3.exe").LinkType -ne 'SymbolicLink')
Remove-Item $links, $pkg -Recurse -Force
Check-Apps 'sem o ulpio no PC'

Stop-Accept
