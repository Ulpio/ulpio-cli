# Verificacao manual (PC real, UAC ligado, terminal NAO elevado): um instalador com manifest
# requireAdministrator que o catalogo da como `user` (CreateProcess falha com 740) deve rodar por
# runas, receber os argumentos e devolver o codigo de saida. Mostra 2 prompts do UAC: aceite os dois.
# No Windows Sandbox nao da para testar: la o UAC esta desligado (EnableLUA=0) e o 740 nao ocorre.
# Uso: powershell -ExecutionPolicy Bypass -File tools\check-elevation-required.ps1
$ErrorActionPreference = 'Stop'
$work = Join-Path $env:TEMP ('ulpio-elev ' + [guid]::NewGuid().ToString('N').Substring(0, 8))
New-Item -ItemType Directory $work | Out-Null
$manifest = Join-Path $work 'admin.manifest'
@'
<?xml version="1.0" encoding="utf-8"?>
<assembly manifestVersion="1.0" xmlns="urn:schemas-microsoft-com:asm.v1">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges>
      <requestedExecutionLevel level="requireAdministrator" uiAccess="false"/>
    </requestedPrivileges></security>
  </trustInfo>
</assembly>
'@ | Set-Content $manifest -Encoding utf8
$src = @'
using System;
using System.Security.Principal;
public static class P {
  public static int Main(string[] a) {
    bool admin = new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator);
    System.IO.File.WriteAllText(a[1], "admin=" + admin + " args=" + string.Join("|", a));
    return int.Parse(a[0]);
  }
}
'@
$exe = Join-Path $work 'admin.exe'
$cp = New-Object System.CodeDom.Compiler.CompilerParameters
$cp.GenerateExecutable = $true
$cp.OutputAssembly = $exe
$cp.CompilerOptions = "/win32manifest:`"$manifest`""
Add-Type -TypeDefinition $src -CompilerParameters $cp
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
