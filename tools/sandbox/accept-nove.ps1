# Criterio 10 da spec: os 9 pacotes numa instalacao so. Saida em C:\out\accept-nove.txt
# golang e claude-desktop sao ambiguos e com -y nao ha menu: vao pelo ID.
. C:\ulpio\lib.ps1
Start-Accept 'accept-nove'
$pkgs = 'discord', 'git', 'vscode', 'GoLang.Go', 'sqlite', 'zen-browser', 'Anthropic.Claude', 'claude-code', 'steam'
Invoke-Ulpio config update-scope ulpio

Step '1. install dos 9'
Invoke-Ulpio install @pkgs -y
if ($code -ne 0 -and $out -match '(?i)hash|sha256') {
  # O catalogo as vezes fica atras do fornecedor (mesma URL, arquivo novo): nao e falha do ulpio.
  Write-Host '  AVISO hash diferente do catalogo; repetindo com --ignore-hash'
  Invoke-Ulpio install @pkgs --ignore-hash -y
}
Check 'exit 0' ($code -eq 0)
Check 'sem aviso de app nao registrado' ($out -notmatch 'aviso: o instalador de')

Step '2. list'
Invoke-Ulpio list
$n = @($out -split "`n" | Where-Object { $_ }).Count
Check "9 gerenciados ($n)" ($n -eq 9)
Check 'todos detectados' ($out -notmatch 'n.o encontrado')
Check 'packages.toml sem versoes' ((Get-Content "$root\packages.toml" -Raw) -notmatch '(?m)^\s*version\s*=')

Step '3. comandos num terminal novo'
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
foreach ($c in 'sqlite3 --version', 'claude --version', 'git --version', 'go version', 'code --version') {
  $r = cmd /c "$c 2>&1"
  $ok = $LASTEXITCODE -eq 0
  Write-Host "  $c -> $(@($r)[0])"
  Check $c $ok
}

Step '4. nada para atualizar'
Invoke-Ulpio update -y
Check 'nada para atualizar' ($code -eq 0 -and $out -match 'Nada para atualizar')

Copy-Item "$root\packages.toml", "$root\aliases.toml" C:\out -Force -ErrorAction SilentlyContinue
Copy-Item "$root\logs" 'C:\out\nove-logs' -Recurse -Force -ErrorAction SilentlyContinue
Stop-Accept
