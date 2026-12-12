# Dentro do Sandbox: o tools\install.ps1 local preserva o PATH do usuario (REG_EXPAND_SZ com
# %USERPROFILE%) e nao duplica a entrada. Usa o ulpio.exe de C:\ulpio via file://.
# Saida em C:\out\accept-install-ps1.txt. Uso: C:\ulpio\run.ps1 accept-install-ps1.ps1 (host).
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
. C:\ulpio\no-quickedit.ps1
Start-Transcript -Path 'C:\out\accept-install-ps1.txt' -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" }
$fails = 0
function Check($label, $ok) {
  if ($ok) { Write-Host "  OK   $label" } else { Write-Host "  FALHA $label"; $script:fails++ }
}

# "Release" local: ulpio.exe + .sha256 numa pasta servida por file://.
$rel = Join-Path $env:TEMP 'ulpio-rel'
New-Item -ItemType Directory -Force $rel | Out-Null
Copy-Item C:\ulpio\ulpio.exe $rel -Force
$hash = (Get-FileHash -Algorithm SHA256 "$rel\ulpio.exe").Hash.ToLowerInvariant()
[IO.File]::WriteAllText("$rel\ulpio.exe.sha256", "$hash  ulpio.exe`n")
$env:ULPIO_INSTALL_BASE = 'file:///' + ($rel -replace '\\', '/')

$key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
function Raw-Path { [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames) }

Step '1. PATH inicial REG_EXPAND_SZ com %USERPROFILE%'
$key.SetValue('Path', '%USERPROFILE%\ferramentas;C:\fixo', [Microsoft.Win32.RegistryValueKind]::ExpandString)
Write-Host "  antes: $(Raw-Path) ($($key.GetValueKind('Path')))"

Step '2. install.ps1 (1a vez)'
& { . C:\ulpio\install.ps1 } | Out-Host
$raw = Raw-Path
Write-Host "  depois: $raw ($($key.GetValueKind('Path')))"
$bin = Join-Path $env:LOCALAPPDATA 'ulpio\bin'
Check 'tipo continua REG_EXPAND_SZ' ($key.GetValueKind('Path') -eq 'ExpandString')
Check '%USERPROFILE% continua literal' ($raw -like '%USERPROFILE%\ferramentas;*')
Check 'bin adicionado' ((($raw -split ';') | Where-Object { $_ -ieq $bin }).Count -eq 1)
Check 'ulpio.exe instalado' (Test-Path "$bin\ulpio.exe")

Step '3. install.ps1 (2a vez): nao duplica, deixa .old'
& { . C:\ulpio\install.ps1 } | Out-Host
$raw = Raw-Path
Check 'bin uma vez so' ((($raw -split ';') | Where-Object { $_ -ieq $bin }).Count -eq 1)
Check '.old criado' (Test-Path "$bin\ulpio.exe.old")

Step '4. entrada ja presente na forma %LOCALAPPDATA%\ulpio\bin'
$key.SetValue('Path', '%LOCALAPPDATA%\ulpio\bin;C:\fixo', [Microsoft.Win32.RegistryValueKind]::ExpandString)
& { . C:\ulpio\install.ps1 } | Out-Host
Check 'nao acrescenta o caminho expandido' ((Raw-Path) -eq '%LOCALAPPDATA%\ulpio\bin;C:\fixo')

Step '5. PATH REG_SZ continua REG_SZ'
$key.SetValue('Path', 'C:\fixo', [Microsoft.Win32.RegistryValueKind]::String)
& { . C:\ulpio\install.ps1 } | Out-Host
Check 'tipo REG_SZ preservado' ($key.GetValueKind('Path') -eq 'String')
Check 'bin adicionado no REG_SZ' ((Raw-Path) -eq "C:\fixo;$bin")

Step '6. .old travado (como por um ulpio antigo rodando): usa outro nome'
# Handle sem FILE_SHARE_DELETE: o Remove-Item do .old falha, como com o exe em execucao.
$lock = [IO.File]::Open("$bin\ulpio.exe.old", 'Open', 'Read', 'Read')
& { . C:\ulpio\install.ps1 } | Out-Host
Check 'install.ps1 nao abortou (ulpio.exe existe)' (Test-Path "$bin\ulpio.exe")
Check '.old travado continua no lugar' (Test-Path "$bin\ulpio.exe.old")
Check 'exe anterior foi para um .old.<guid>' (@(Get-ChildItem "$bin\ulpio.exe.old.*").Count -eq 1)
$lock.Close()

$key.Close()
Step "FIM: $fails falha(s)"
Stop-Transcript | Out-Null
exit $fails
