# Dentro do Sandbox, num terminal NOVO: confere PATH/hardlinks e o packages.toml.
$r = @()
foreach ($c in 'sqlite3 --version','claude --version','git --version','go version','code --version') {
  $exe = $c.Split(' ')[0]
  try { $v = (Invoke-Expression $c 2>&1 | Select-Object -First 1); $r += "OK   $c -> $v" }
  catch { $r += "FAIL $c -> $($_.Exception.Message)" }
}
$toml = Get-Content "$env:LOCALAPPDATA\ulpio\packages.toml" -Raw
$r += if ($toml -match '(?m)^\s*version\s*=') { 'FAIL packages.toml contem versao' } else { 'OK   packages.toml sem versoes' }
$r += ($toml -split "`n" | Select-String 'auto_pinned|^\[') | ForEach-Object { "     $_" }
$r | Tee-Object -FilePath C:\out\check.txt
