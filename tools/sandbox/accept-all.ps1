# Dentro de um Sandbox NOVO (elevado, sem winget): aceite unico de P4 + P4.1 + criterio 10 da spec.
#   C:\ulpio\accept-all.ps1   -> saida em C:\out\accept-all.txt
# Nao cobre a fase B do P4 (bootstrap/auto-atualizacao contra o release real) nem UAC (o Sandbox ja roda elevado).
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Start-Transcript -Path 'C:\out\accept-all.txt' -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" -ForegroundColor Cyan }
function Timed($label, [scriptblock]$b) {
  $t = Measure-Command { & $b | Out-Host }
  Write-Host ("{0}: {1:n1}s exit={2}" -f $label, $t.TotalSeconds, $LASTEXITCODE)
}

$u = 'C:\ulpio\ulpio.exe'
$alias = "$env:LOCALAPPDATA\Microsoft\WindowsApps\winget.exe"

Step '0. versao e estado inicial (sem winget)'
& $u --version
Write-Host ("winget no PATH: {0}" -f [bool](Get-Command winget -ErrorAction SilentlyContinue))
Write-Host ("alias existe: {0}" -f (Test-Path $alias))

Step '1. config update-scope ulpio (marca a 1a execucao como respondida)'
& $u config update-scope ulpio | Out-Host

# Fallback: zip com instalador Inno dentro (o Ulpio nao roda; o winget sim) e sem dependencias.
# (drsaint.WixTool.Red exige o recurso NetFx3 do Windows, que o winget nao ativa no Sandbox;
#  Greatis.DesktopSecretLock.Premium falhou no hash. ESBUnitConv: 1,3 MB, passou no accept-fallback.)
$fb = 'ESBConsultancy.ESBUnitConv'

Step 'P4.1-a. dry-run: deve mostrar "(winget, para o fallback de ...)"'
Timed 'install --dry-run' { & $u install $fb jqlang.jq --dry-run }

Step 'P4.1-b. install real: instala o winget e depois os pacotes (fallback real)'
Timed 'install real' { & $u install $fb jqlang.jq -y }

Step 'P4.1-c. verificacao pos-install'
try { $v = & $alias --version 2>&1; Write-Host ("winget (alias) --version: {0}" -f $v) } catch { Write-Host "winget (alias) falhou: $_" }
$cmd = Get-Command winget -ErrorAction SilentlyContinue
if ($cmd) {
  Write-Host ("Get-Command winget: {0}" -f $cmd.Source)
  try { $v = & winget --version 2>&1; Write-Host ("winget --version: {0}" -f $v) } catch { Write-Host "winget falhou: $_" }
} else { Write-Host 'Get-Command winget: NAO encontrado' }
'Microsoft.DesktopAppInstaller', 'Microsoft.VCLibs.140.00.UWPDesktop', 'Microsoft.VCLibs.140.00', 'Microsoft.WindowsAppRuntime.1.8' |
  ForEach-Object { Get-AppxPackage -Name $_ } | Select-Object Name, Version, PackageFamilyName | Format-Table -AutoSize | Out-Host
& $u list | Out-Host

Step 'P4.1-d. repair winget (esperado: ja funciona, exit 0)'
Timed 'repair winget' { & $u repair winget }

Step 'P4.1-e. repair winget --force -y (esperado: pronto, exit 0)'
Timed 'repair winget --force' { & $u repair winget --force -y }
try { $v = & $alias --version 2>&1; Write-Host ("winget (alias) --version apos --force: {0}" -f $v) } catch { Write-Host "winget (alias) falhou: $_" }

Step 'P4-A1. MSIX + dependencia: Windows Terminal (depende de Microsoft.UI.Xaml.2.8)'
'*WindowsTerminal*', '*UI.Xaml*' | ForEach-Object { Get-AppxPackage -Name $_ } | Select-Object Name, Version | Format-Table | Out-Host
Timed 'install terminal' { & $u install microsoft.windowsterminal -y }
'*WindowsTerminal*', '*UI.Xaml*' | ForEach-Object { Get-AppxPackage -Name $_ } | Select-Object Name, Version, PackageFamilyName | Format-Table | Out-Host
& $u list | Out-Host
& $u info microsoft.windowsterminal | Out-Host

Step 'P4-A2. remove MSIX'
Timed 'remove terminal' { & $u remove microsoft.windowsterminal -y }
Write-Host ("Terminal ainda instalado: {0}" -f [bool](Get-AppxPackage Microsoft.WindowsTerminal))
& $u list | Out-Host

Step 'SPEC-10. criterio principal (9 pacotes)'
# golang e claude-desktop sao ambiguos: com -y nao ha menu (no uso normal o usuario escolhe e o
# Ulpio lembra), entao aqui vao os IDs exatos.
$pkgs = 'discord','git','vscode','GoLang.Go','sqlite','zen-browser','Anthropic.Claude','claude-code','steam'
Timed 'ulpio 9 pacotes' { & $u install @pkgs -y }
if ($LASTEXITCODE -ne 0) {
  Step 'SPEC-10b. repete com --ignore-hash (os ja instalados aparecem como ja gerenciados)'
  Timed 'ulpio 9 pacotes --ignore-hash' { & $u install @pkgs --ignore-hash -y }
}
& $u list | Out-Host

Step 'P4-A7. ulpio sem nada para atualizar'
Timed 'ulpio update -y' { & $u update -y }
Timed 'ulpio (2a vez)' { & $u }
& $u list | Out-Host

Step 'Copia estado e logs para C:\out'
Copy-Item "$env:LOCALAPPDATA\ulpio\packages.toml", "$env:LOCALAPPDATA\ulpio\aliases.toml" C:\out -ErrorAction SilentlyContinue
if (Test-Path "$env:LOCALAPPDATA\ulpio\logs") { Copy-Item "$env:LOCALAPPDATA\ulpio\logs" C:\out -Recurse -Force }

Step 'FIM'
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
