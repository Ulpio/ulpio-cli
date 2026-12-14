# UAC de verdade: o accept-all liga o UAC no Sandbox (la ele vem desligado), reinicia e roda isto
# sem elevacao. O UAC fica em "elevar sem perguntar", entao ninguem precisa clicar.
# O passo 4 liga o prompt e nao responde: o Windows recusa sozinho (levou menos de 1 minuto).
# Saida em C:\out\accept-uac.txt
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

Step '4. UAC recusado (o prompt expira sem resposta)'
# Ainda da para elevar sem prompt: liga o prompt na area de trabalho segura (o padrao do Windows); fora dela ele nao expira.
$set = @'
$p = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System'
Set-ItemProperty $p ConsentPromptBehaviorAdmin 5 -Type DWord
Set-ItemProperty $p PromptOnSecureDesktop 1 -Type DWord
'@
$enc = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($set))
Start-Process powershell -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile', '-EncodedCommand', $enc
$prompt = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System').ConsentPromptBehaviorAdmin
Check 'prompt do UAC ligado' ($prompt -eq 5)
Remove-Item "$root\cache\*" -Recurse -Force -ErrorAction SilentlyContinue
# Quanto tempo o consent.exe (a janela do UAC) ficou aberto: separa "alguem clicou" de "a janela nem apareceu".
$watch = Start-Job {
  $open = $null
  while ($true) {
    $on = [bool](Get-Process consent -ErrorAction SilentlyContinue)
    if ($on -and -not $open) { $open = Get-Date; "consent.exe abriu $($open.ToString('HH:mm:ss.f'))" }
    if (-not $on -and $open) { "consent.exe fechou depois de {0:n1}s" -f ((Get-Date) - $open).TotalSeconds; $open = $null }
    Start-Sleep -Milliseconds 100
  }
}
Start-Sleep -Seconds 3
Invoke-Ulpio install git jq -y
Start-Sleep -Seconds 1
Stop-Job $watch
Receive-Job $watch | ForEach-Object { "  $_" } | Out-Host
Remove-Job $watch -Force
Check 'exit 1' ($code -eq 1)
Check 'avisa que espera a permissao' ($out -match 'aguardando a permiss.o de administrador')
Check 'Git: permissao negada' ($out -match '! .*Git\.Git: \[eleva..o\] permiss.o de administrador negada')
Check 'uma dica de rodar de novo' ([regex]::Matches($out, 'dica: rode o mesmo comando de novo').Count -eq 1)
Check 'Git nao foi instalado' (-not (Test-Path "$hklmUninstall\Git_is1"))
Check 'Git nem foi baixado' (-not (Get-ChildItem "$root\cache" -Recurse -File -ErrorAction SilentlyContinue | Where-Object FullName -match 'Git'))
Check 'jq instalado mesmo assim' (Test-Path "$bin\jq.exe")
Invoke-Ulpio list
Check 'list so tem o jq' ($out -match 'jqlang\.jq' -and $out -notmatch 'Git\.Git')

Stop-Accept
