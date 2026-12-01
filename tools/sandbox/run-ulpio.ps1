# Dentro do Sandbox: instala os 9 pacotes do critério de aceite e mede o tempo.
$pkgs = 'discord','git','vscode','golang','sqlite','zen-browser','claude-desktop','claude-code','steam'
$extra = $args   # ex.: .\run-ulpio.ps1 --ignore-hash
$sw = [Diagnostics.Stopwatch]::StartNew()
& C:\ulpio\ulpio.exe install @pkgs @extra
$code = $LASTEXITCODE
$sw.Stop()
$line = "ulpio: {0:n1}s exit={1} {2}" -f $sw.Elapsed.TotalSeconds, $code, ($extra -join ' ')
Write-Host "`n$line" -ForegroundColor Cyan
Add-Content C:\out\times.txt $line
Copy-Item "$env:LOCALAPPDATA\ulpio\packages.toml","$env:LOCALAPPDATA\ulpio\aliases.toml" C:\out -ErrorAction SilentlyContinue
if (Test-Path "$env:LOCALAPPDATA\ulpio\logs") { Copy-Item "$env:LOCALAPPDATA\ulpio\logs" C:\out -Recurse -Force }
Write-Host 'Agora abra um terminal NOVO e rode: C:\ulpio\check.ps1'
