# Dentro de um Sandbox NOVO: por que o Claude Desktop (MSIX) vira "nao encontrado" no `ulpio list`?
#   C:\ulpio\diag-claude.ps1   -> saida em C:\out\diag-claude.txt (uns 25 min)
# Reproduz as condicoes da rodada completa (winget + WindowsAppRuntime, Terminal instalado e removido,
# 9 pacotes em paralelo) e le o pacote do Claude pela mesma API do Ulpio (PackageManager), campo a
# campo, mostrando qual campo da erro. Se aparecer o dialogo de erro do Discord, feche na hora.
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Start-Transcript -Path 'C:\out\diag-claude.txt' -Force | Out-Null
$u = 'C:\ulpio\ulpio.exe'
$null = [Windows.Management.Deployment.PackageManager, Windows.Management.Deployment, ContentType = WindowsRuntime]
$pm = New-Object Windows.Management.Deployment.PackageManager

function Field($label, [scriptblock]$get) {
  try { Write-Host ("  {0,-22} {1}" -f $label, (& $get)) }
  catch { Write-Host ("  {0,-22} ERRO: {1}" -f $label, $_.Exception.Message) -ForegroundColor Red }
}

function Dump-Claude {
  $all = @($pm.FindPackagesForUser(''))
  $c = @($all | Where-Object { try { $_.Id.Name -like '*Claude*' } catch { $false } })
  Write-Host "--- PackageManager: $($all.Count) pacotes do usuario, $($c.Count) do Claude"
  foreach ($p in $c) {
    Field 'Id.FullName' { $p.Id.FullName }
    Field 'Id.FamilyName' { $p.Id.FamilyName }
    Field 'Id.Version' { $v = $p.Id.Version; "$($v.Major).$($v.Minor).$($v.Build).$($v.Revision)" }
    Field 'DisplayName' { $p.DisplayName }
    Field 'PublisherDisplayName' { $p.PublisherDisplayName }
    Field 'InstalledPath' { $p.InstalledPath }
    Field 'IsFramework' { $p.IsFramework }
    Field 'IsResourcePackage' { $p.IsResourcePackage }
    Field 'SignatureKind' { $p.SignatureKind }
    Field 'Status.VerifyIsOK()' { $p.Status.VerifyIsOK() }
    Field 'Status (flags true)' { $s = $p.Status; ($s | Get-Member -MemberType Property | Where-Object { $s.($_.Name) -eq $true } | ForEach-Object Name) -join ',' }
  }
  $prov = @(Get-AppxProvisionedPackage -Online | Where-Object DisplayName -like '*Claude*')
  Write-Host "--- provisionados do Claude: $($prov.Count)"
  Get-Process | Where-Object { $_.Path -like '*Claude*' -and $_.Path -notlike '*ClaudeCode*' } | ForEach-Object { Write-Host "  processo: $($_.Name) $($_.Path)" }
}

function Snapshot($label) {
  Write-Host "`n===== $label  $(Get-Date -Format HH:mm:ss) =====" -ForegroundColor Cyan
  Dump-Claude
  Write-Host '--- ulpio list / info'
  & $u list | Out-Host
  & $u info Anthropic.Claude | Out-Host
}

& $u config update-scope ulpio | Out-Host
Write-Host "`n===== winget (repair --force) e Terminal instala/remove =====" -ForegroundColor Cyan
& $u repair winget --force -y | Out-Host
& $u install Microsoft.WindowsTerminal -y | Out-Host
& $u remove Microsoft.WindowsTerminal -y | Out-Host
Snapshot 'antes do Claude'

Write-Host "`n===== 9 pacotes em paralelo =====" -ForegroundColor Cyan
& $u install discord git vscode GoLang.Go sqlite zen-browser Anthropic.Claude claude-code steam -y | Out-Host
Snapshot 'logo apos os 9 pacotes'
foreach ($m in 1..20) {
  Start-Sleep -Seconds 60
  Snapshot "minuto $m"
}

Stop-Transcript | Out-Null
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
