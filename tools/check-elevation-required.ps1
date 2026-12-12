# Verificacao manual (PC real, UAC ligado, terminal NAO elevado): um instalador com manifest
# requireAdministrator que o catalogo da como `user` (CreateProcess falha com 740) deve rodar por
# runas, receber os argumentos e devolver o codigo de saida. Mostra 2 prompts do UAC: aceite os dois.
# O mesmo teste roda sem cliques no Sandbox: accept-uac, em tools\test-all.ps1.
# Uso: powershell -ExecutionPolicy Bypass -File tools\check-elevation-required.ps1
$ErrorActionPreference = 'Stop'
$work = Join-Path $env:TEMP ('ulpio-elev ' + [guid]::NewGuid().ToString('N').Substring(0, 8))
$exe = & (Join-Path $PSScriptRoot 'sandbox\make-admin-exe.ps1') $work
$env:ULPIO_ADMIN_EXE = $exe
$env:ULPIO_ADMIN_MARKER = Join-Path $work 'marker com espaco.txt'
Push-Location (Join-Path $PSScriptRoot '..')
try {
  cargo test --test exec -- --ignored --exact installer_requiring_admin_runs_through_runas --nocapture
  $code = $LASTEXITCODE
} finally {
  Pop-Location
  Remove-Item Env:ULPIO_ADMIN_EXE, Env:ULPIO_ADMIN_MARKER
}
Remove-Item -Recurse -Force $work
if ($code -eq 0) { Write-Host 'OK: o instalador que exige admin rodou por runas' } else { Write-Host "FALHOU (exit $code)" }
exit $code
