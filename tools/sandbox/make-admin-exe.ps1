# Compila em $Dir um exe com manifest requireAdministrator, que grava os argumentos e se e admin no
# arquivo do 2o argumento e sai com o codigo do 1o. Devolve o caminho do exe.
# Usado por accept-uac.ps1 e por tools\check-elevation-required.ps1.
param([Parameter(Mandatory)][string]$Dir)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Dir | Out-Null
$manifest = Join-Path $Dir 'admin.manifest'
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
$exe = Join-Path $Dir 'admin.exe'
$cp = New-Object System.CodeDom.Compiler.CompilerParameters
$cp.GenerateExecutable = $true
$cp.OutputAssembly = $exe
$cp.CompilerOptions = "/win32manifest:`"$manifest`""
Add-Type -TypeDefinition $src -CompilerParameters $cp
$exe
