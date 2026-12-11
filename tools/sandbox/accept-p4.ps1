# Dentro do Sandbox: aceite do P4 sem interacao.
#   Fase A (build local, antes do release): C:\ulpio\accept-p4.ps1 A   -> saida em C:\out\p4-accept-A.txt
#   Fase B (depois do release v0.4.0, Sandbox NOVO): C:\ulpio\accept-p4.ps1 B -> bootstrap + auto-atualizacao
param([ValidateSet('A','B')][string]$Fase = 'A')
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Start-Transcript -Path "C:\out\p4-accept-$Fase.txt" -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" -ForegroundColor Cyan }
function Timed($label, [scriptblock]$b) {
  $t = Measure-Command { & $b | Out-Host }
  Write-Host ("{0}: {1:n1}s exit={2}" -f $label, $t.TotalSeconds, $LASTEXITCODE)
}

if ($Fase -eq 'A') {
  $u = 'C:\ulpio\ulpio.exe'
  Step 'A0. versao'
  & $u --version | Out-Host

  Step 'A1. MSIX + dependencia: Windows Terminal (depende de Microsoft.UI.Xaml.2.8)'
  Get-AppxPackage *WindowsTerminal*, *UI.Xaml* | Select-Object Name, Version | Format-Table | Out-Host
  Timed 'install terminal' { & $u install microsoft.windowsterminal -y }
  Get-AppxPackage *WindowsTerminal*, *UI.Xaml* | Select-Object Name, Version, PackageFamilyName | Format-Table | Out-Host
  & $u list | Out-Host
  & $u info microsoft.windowsterminal | Out-Host

  Step 'A2. remove MSIX'
  Timed 'remove terminal' { & $u remove microsoft.windowsterminal -y }
  Write-Host ("Terminal ainda instalado: {0}" -f [bool](Get-AppxPackage Microsoft.WindowsTerminal))
  & $u list | Out-Host

  Step 'A3. fallback sem winget (deve falhar so esse pacote, com motivo claro)'
  Write-Host ("winget presente: {0}" -f [bool](Get-Command winget -ErrorAction SilentlyContinue))
  & $u install drsaint.WixTool.Red jq -y | Out-Host

  Step 'A4. instala o winget (como no setup do P2)'
  Install-PackageProvider -Name NuGet -Force | Out-Null
  Install-Module Microsoft.WinGet.Client -Force -Repository PSGallery | Out-Null
  Repair-WinGetPackageManager -AllUsers -Force -Latest
  Write-Host ("winget presente: {0}" -f [bool](Get-Command winget -ErrorAction SilentlyContinue))

  Step 'A5. fallback com winget: zip com MSI dentro'
  $ok = $false
  foreach ($id in 'drsaint.WixTool.Red', 'Greatis.DesktopSecretLock.Premium') {
    Timed "install $id" { & $u install $id -y }
    if ($LASTEXITCODE -eq 0) { $ok = $true; & $u list | Out-Host; break }
  }
  Write-Host "fallback ok: $ok"

  Step 'A6. criterio principal da spec (9 pacotes)'
  $pkgs = 'discord','git','vscode','golang','sqlite','zen-browser','claude-desktop','claude-code','steam'
  Timed 'ulpio 9 pacotes' { & $u install @pkgs -y }
  Write-Host '--- tempos anteriores (P1):'
  if (Test-Path C:\out\times.txt) { Get-Content C:\out\times.txt | Out-Host }

  Step 'A7. ulpio sem nada para atualizar'
  & $u config update-scope ulpio | Out-Host   # marca a 1a execucao como respondida (sem prompt)
  Timed 'ulpio update -y' { & $u update -y }
  Timed 'ulpio (2a vez)' { & $u }
} else {
  Step 'B1. bootstrap do release publicado'
  Timed 'bootstrap' { irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex }
  $bin = "$env:LOCALAPPDATA\ulpio\bin"
  $u = "$bin\ulpio.exe"
  & $u --version | Out-Host
  Write-Host ("bin no PATH do usuario: {0}" -f ([Environment]::GetEnvironmentVariable('Path','User') -like "*$bin*"))
  Write-Host ("ErrorActionPreference da sessao: {0}" -f $ErrorActionPreference)

  Step 'B2. bootstrap repetido (nao duplica PATH)'
  irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
  $n = @(([Environment]::GetEnvironmentVariable('Path','User') -split ';') | Where-Object { $_.TrimEnd('\') -ieq $bin }).Count
  Write-Host "entradas do bin no PATH: $n"

  Step 'B3. auto-atualizacao a partir de um build 0.0.1'
  Copy-Item C:\ulpio\ulpio-0.0.1.exe $u -Force
  & $u --version | Out-Host
  Timed 'update' { & $u update -y }
  & $u --version | Out-Host
  Write-Host ("ulpio.exe.old existe: {0}" -f (Test-Path "$u.old"))
  & $u list | Out-Null
  Write-Host ("ulpio.exe.old depois de outro comando: {0}" -f (Test-Path "$u.old"))
}

Step 'FIM'
Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
