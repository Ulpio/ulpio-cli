# UAC de verdade: o accept-all liga o UAC no Sandbox (la ele vem desligado), reinicia e roda isto
# sem elevacao. O UAC fica em "elevar sem perguntar", entao ninguem precisa clicar.
# Nao cobre o "UAC recusado". Saida em C:\out\accept-uac.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-uac'
$me = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
$lua = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System').EnableLUA
Check 'UAC ligado' ($lua -eq 1)
Check 'processo sem elevacao' (-not $me.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))

Step '1. instalador que exige admin (erro 740) roda por runas'
$work = 'C:\suite\elev com espaco'
$env:ULPIO_ADMIN_EXE = & C:\ulpio\make-admin-exe.ps1 $work
$env:ULPIO_ADMIN_MARKER = "$work\marker com espaco.txt"
Copy-Item C:\ulpio\exec-tests.exe C:\suite -Force
$r = @(& C:\suite\exec-tests.exe --ignored --exact installer_requiring_admin_runs_through_runas --nocapture 2>&1 | ForEach-Object { "$_" })
$testCode = $LASTEXITCODE
$r | Out-Host
Check 'teste passou' ($testCode -eq 0 -and ($r -join "`n") -match '1 passed')

Step '2. helper elevado: install de maquina a partir de um terminal comum'
Copy-Item C:\ulpio\ulpio.exe C:\suite -Force
$u = 'C:\suite\ulpio.exe'
Invoke-Ulpio config update-scope ulpio
Invoke-Ulpio install git jq -y
Check 'exit 0' ($code -eq 0)
Check 'plano com 1 UAC' ($out -match '\(1 UAC\)')
Check 'Git na maquina (HKLM)' (Test-Path "$hklmUninstall\Git_is1")
Check 'jq no usuario' (Test-Path "$bin\jq.exe")

Step '3. helper elevado: remove'
Invoke-Ulpio remove git jq -y
Check 'exit 0' ($code -eq 0)
Check 'plano com 1 UAC' ($out -match '\(1 UAC\)')
Check 'Git saiu' (-not (Test-Path "$hklmUninstall\Git_is1"))
Check 'jq saiu' (-not (Test-Path "$bin\jq.exe"))

Stop-Accept
