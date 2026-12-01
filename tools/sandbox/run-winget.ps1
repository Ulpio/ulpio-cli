# Em um Sandbox NOVO: instala o winget e mede a instalação sequencial dos mesmos 9.
$ProgressPreference = 'SilentlyContinue'
Install-PackageProvider -Name NuGet -Force | Out-Null
Install-Module Microsoft.WinGet.Client -Force -Repository PSGallery | Out-Null
Repair-WinGetPackageManager -AllUsers -Force -Latest
$ids = 'Discord.Discord','Git.Git','Microsoft.VisualStudioCode','GoLang.Go','SQLite.SQLite',
       'Zen-Team.Zen-Browser','Anthropic.Claude','Anthropic.ClaudeCode','Valve.Steam'
$sw = [Diagnostics.Stopwatch]::StartNew()
foreach ($id in $ids) {
  winget install --id $id -e --source winget --silent --accept-package-agreements --accept-source-agreements
  Add-Content C:\out\winget-each.txt ("{0} exit={1}" -f $id, $LASTEXITCODE)
}
$sw.Stop()
$line = "winget (sequencial): {0:n1}s" -f $sw.Elapsed.TotalSeconds
Write-Host "`n$line" -ForegroundColor Cyan
Add-Content C:\out\times.txt $line
