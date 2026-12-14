# Dentro de um Sandbox NOVO: todos os aceites em sequencia, com o estado limpo entre eles.
# Host: powershell -ExecutionPolicy Bypass -File tools\test-all.ps1 [-Only catalogo,uac]
# Resumo em C:\out\accept-all.txt; o detalhe de cada um em C:\out\accept-<nome>.txt.
# O `uac` e o ultimo: liga o UAC e reinicia o Sandbox. O LogonCommand roda este script de novo
# depois do boot, e ele continua de C:\suite (que sobrevive a reinicializacao).
param([string]$Only = '')
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'

# nome, tempo maximo (min). A ordem importa: `fallback` precisa comecar sem winget; `adopt` e
# `update` usam o winget que ele instala.
$suite = @(
  @('install-ps1', 5), @('catalogo', 5), @('fallback', 30), @('adopt', 15), @('msix', 10), @('portable-shim', 10), @('dados', 15),
  @('dia', 15), @('tap', 10),
  @('ctrl-c', 20), @('squirrel', 20), @('lista', 20), @('update', 20), @('nove', 40), @('release', 10),
  @('uac', 15)
)
if ($Only) {
  $want = @($Only -split '[,\s]+' | Where-Object { $_ })
  $names = @($suite | ForEach-Object { $_[0] })
  $unknown = @($want | Where-Object { $_ -notin $names })
  if ($unknown) { "aceite desconhecido: $unknown (existem: $names)" | Tee-Object C:\out\progress.txt; exit 2 }
  $suite = @($suite | Where-Object { $_[0] -in $want })
}

$dir = 'C:\suite'
$results = "$dir\results.csv"
$progress = 'C:\out\progress.txt'
$policy = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System'
$resumed = Test-Path "$dir\rebooted"
$envKey = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')

if (-not $resumed) {
  New-Item -ItemType Directory -Force $dir | Out-Null
  Remove-Item C:\out\accept-*.txt, C:\out\hang-*.txt, $progress -ErrorAction SilentlyContinue
  $pathRaw = $envKey.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
}
function Say($t) { Write-Host $t; Add-Content $progress $t -Encoding utf8 }
# O run.ps1 espera esta linha: sem ela, conecta de novo ao Sandbox.
if ($resumed) { Say 'retomado depois do reinicio' }

# Desinstala o que um aceite pode deixar para tras e zera o estado do ulpio.
function Clear-State {
  Get-Process ulpio, Discord, Update, claude, steam, steamwebhelper, Code, zen, 7zFM -ErrorAction SilentlyContinue |
    Stop-Process -Force -ErrorAction SilentlyContinue
  $local = $env:LOCALAPPDATA
  $un = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall'
  foreach ($a in 'Discord', 'AnthropicClaude') {
    if (Test-Path "$local\$a\Update.exe") { Start-Process "$local\$a\Update.exe" -ArgumentList '--uninstall', '-s' -Wait }
    Remove-Item "$local\$a", "$un\$a" -Recurse -Force -ErrorAction SilentlyContinue
  }
  Remove-Item "$local\SquirrelTemp" -Recurse -Force -ErrorAction SilentlyContinue
  $git = 'C:\Program Files\Git\unins000.exe'
  if (Test-Path $git) {
    Start-Process $git -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -Wait
    Start-Sleep 3
  }
  Remove-Item "$local\ulpio" -Recurse -Force -ErrorAction SilentlyContinue
  Remove-Item "$un\Ulpio_*" -Recurse -Force -ErrorAction SilentlyContinue
  if (-not $resumed) { $envKey.SetValue('Path', $pathRaw, [Microsoft.Win32.RegistryValueKind]::ExpandString) }
}

# Aceite que estourou o tempo: o que estava rodando, as conexoes do ulpio e os logs dele.
function Save-Hang($name) {
  $f = "C:\out\hang-$name.txt"
  $all = Get-CimInstance Win32_Process
  $all | Where-Object { $_.ProcessId -gt 8 } | Sort-Object CreationDate |
    Select-Object CreationDate, ProcessId, ParentProcessId, Name, CommandLine | Format-Table -AutoSize |
    Out-String -Width 400 | Out-File $f -Encoding utf8
  # Titulo com 'Selecionar' = console parado por um clique (veja no-quickedit.ps1).
  Get-Process | Where-Object MainWindowTitle | Format-Table Id, ProcessName, MainWindowTitle -AutoSize |
    Out-String -Width 200 | Out-File $f -Append -Encoding utf8
  $ids = @($all | Where-Object Name -eq 'ulpio.exe' | ForEach-Object ProcessId)
  Get-NetTCPConnection -ErrorAction SilentlyContinue | Where-Object OwningProcess -in $ids |
    Format-Table -AutoSize | Out-String -Width 200 | Out-File $f -Append -Encoding utf8
  foreach ($l in Get-ChildItem "$env:LOCALAPPDATA\ulpio\logs", "$env:LOCALAPPDATA\ulpio\cache" -Recurse -File -ErrorAction SilentlyContinue) {
    "--- $($l.FullName) $($l.Length) $($l.LastWriteTime.ToString('HH:mm:ss'))" | Out-File $f -Append -Encoding utf8
    if ($l.Extension -in '.log', '.txt') { Get-Content $l.FullName -Tail 60 | Out-File $f -Append -Encoding utf8 }
  }
}

function Invoke-Accept($name, $minutes) {
  Clear-State
  # Como um terminal novo: PATH relido do registro.
  $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
  $sw = [Diagnostics.Stopwatch]::StartNew()
  $p = Start-Process powershell -PassThru -ArgumentList '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "C:\ulpio\accept-$name.ps1"
  $null = $p.Handle
  $timeout = -not $p.WaitForExit($minutes * 60000)
  if ($timeout) { Save-Hang $name; taskkill /PID $p.Id /T /F | Out-Null }
  $log = @(Get-Content "C:\out\accept-$name.txt" -Encoding utf8 -ErrorAction SilentlyContinue)
  $ok = @($log | Where-Object { $_ -cmatch '^\s+OK\s' }).Count
  $bad = @($log | Where-Object { $_ -cmatch '^\s+FALHA\s' } | ForEach-Object { $_.Trim() })
  # Sem nenhum OK o script morreu antes de verificar algo: tambem e falha.
  $result = if ($timeout) { 'TIMEOUT' } elseif ($p.ExitCode -ne 0 -or $bad.Count -or -not $ok) { 'FALHOU' } else { 'OK' }
  [pscustomobject]@{
    Aceite = $name; Resultado = $result; OK = $ok; Falhas = $bad.Count
    Min = $sw.Elapsed.TotalMinutes.ToString('n1'); Detalhe = $bad -join ' / '
  } | Export-Csv $results -Append -NoTypeInformation -Encoding utf8
  Say ("{0,-14} {1,-8} {2} ok, {3} falhas, {4:n1} min" -f $name, $result, $ok, $bad.Count, $sw.Elapsed.TotalMinutes)
  $bad | ForEach-Object { Say "    $_" }
}

foreach ($s in $suite) {
  if ($s[0] -ne 'uac') {
    if (-not $resumed) { Invoke-Accept $s[0] $s[1] }
    continue
  }
  if (-not $resumed) {
    Clear-State
    Set-ItemProperty $policy EnableLUA 1 -Type DWord
    # 0 = administradores elevam sem prompt: o caminho do runas e real, so nao ha clique.
    Set-ItemProperty $policy ConsentPromptBehaviorAdmin 0 -Type DWord
    New-Item "$dir\rebooted" -ItemType File | Out-Null
    Say 'reiniciando o Sandbox com o UAC ligado...'
    Restart-Computer -Force
    Start-Sleep 600
    Say 'uac            FALHOU   o Sandbox nao reiniciou'
    exit 1
  }
  Invoke-Accept $s[0] $s[1]
}

$rows = @(Import-Csv $results)
$failed = @($rows | Where-Object Resultado -ne 'OK')
$summary = ($rows | Format-Table Aceite, Resultado, OK, Falhas, Min -AutoSize | Out-String -Width 200).Trim()
$detail = $failed | ForEach-Object { "$($_.Aceite): $($_.Detalhe)" }
@($summary, '') + $detail | Out-File C:\out\accept-all.txt -Encoding utf8
Say "FIM: $($rows.Count - $failed.Count) de $($rows.Count) aceites OK"
exit $failed.Count
