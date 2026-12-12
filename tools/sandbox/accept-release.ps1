# Contra a release publicada no GitHub: bootstrap (install.ps1) e auto-atualizacao a partir de um
# build 0.0.1 do codigo atual (feito por tools\test-all.ps1). Saida em C:\out\accept-release.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-release'
$url = 'https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1'

Step '1. bootstrap, duas vezes'
Invoke-RestMethod $url | Invoke-Expression
Invoke-RestMethod $url | Invoke-Expression
$u = "$bin\ulpio.exe"
Check 'ulpio.exe instalado' (Test-Path $u)
$n = @(([Environment]::GetEnvironmentVariable('Path', 'User') -split ';') | Where-Object { $_.TrimEnd('\') -ieq $bin }).Count
Check "uma entrada no PATH ($n)" ($n -eq 1)
$release = "$(& $u --version)"
Write-Host "  release: $release"
Check '--version responde' ($release -match '^ulpio \d')

Step '2. auto-atualizacao 0.0.1 -> release'
Copy-Item C:\ulpio\ulpio-0.0.1.exe $u -Force
Check 'comeca na 0.0.1' ("$(& $u --version)" -match '0\.0\.1')
Invoke-Ulpio config update-scope ulpio
Invoke-Ulpio update -y
Check 'exit 0' ($code -eq 0)
Check 'chegou na release' ("$(& $u --version)" -eq $release)
Invoke-Ulpio list
Check '.old apagado no comando seguinte' (-not (Test-Path "$u.old"))

Stop-Accept
