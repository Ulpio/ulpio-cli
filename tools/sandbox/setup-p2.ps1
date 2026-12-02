# Dentro do Sandbox: prepara o aceite do P2 (apps desatualizados + um portátil do ulpio).
$ProgressPreference = 'SilentlyContinue'
Install-PackageProvider -Name NuGet -Force | Out-Null
Install-Module Microsoft.WinGet.Client -Force -Repository PSGallery | Out-Null
Repair-WinGetPackageManager -AllUsers -Force -Latest
foreach ($id in 'Git.Git','7zip.7zip') {
  # Terceira versão mais nova do catálogo: desatualizada, mas recente o bastante para instalar.
  $vers = winget show --id $id -e --versions --source winget --accept-source-agreements |
          Where-Object { $_ -match '^\s*\d+(\.\d+)+\s*$' } | ForEach-Object { $_.Trim() }
  $old = $vers[2]
  Write-Host "Instalando $id $old (versão antiga)" -ForegroundColor Cyan
  winget install --id $id -e --version $old --source winget --silent --accept-package-agreements --accept-source-agreements
  Add-Content C:\out\p2-setup.txt "$id $old exit=$LASTEXITCODE"
}
& C:\ulpio\ulpio.exe install jq -y
Write-Host "`nPronto. Agora rode: C:\ulpio\ulpio.exe" -ForegroundColor Green
