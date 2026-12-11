# Dentro do Sandbox: Ctrl-C real no meio de um install com varios pacotes. O primeiro Ctrl-C
# nao inicia mais nada, para os downloads, espera quem esta instalando e grava o que terminou
# (exit 130). Saida em C:\out\accept-ctrl-c.txt. Host: tools\sandbox\run.ps1 accept-ctrl-c.ps1
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
Start-Transcript -Path 'C:\out\accept-ctrl-c.txt' -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" }
$fails = 0
function Check($label, $ok) {
  if ($ok) { Write-Host "  OK   $label" } else { Write-Host "  FALHA $label"; $script:fails++ }
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class CtrlC {
  [DllImport("kernel32.dll", SetLastError = true)] static extern bool AttachConsole(uint pid);
  [DllImport("kernel32.dll", SetLastError = true)] static extern bool FreeConsole();
  [DllImport("kernel32.dll", SetLastError = true)] static extern bool SetConsoleCtrlHandler(IntPtr h, bool add);
  [DllImport("kernel32.dll", SetLastError = true)] static extern bool GenerateConsoleCtrlEvent(uint ev, uint group);
  // Envia Ctrl-C ao console do processo pid (este processo ignora o proprio Ctrl-C).
  public static string Send(uint pid) {
    FreeConsole();
    if (!AttachConsole(pid)) return "AttachConsole falhou: " + Marshal.GetLastWin32Error();
    SetConsoleCtrlHandler(IntPtr.Zero, true);
    bool ok = GenerateConsoleCtrlEvent(0, 0);
    System.Threading.Thread.Sleep(500);
    FreeConsole();
    // Ignorar o Ctrl-C e herdado pelos filhos: o proximo ulpio iniciado daqui o ignoraria.
    SetConsoleCtrlHandler(IntPtr.Zero, false);
    return ok ? "ok" : "GenerateConsoleCtrlEvent falhou: " + Marshal.GetLastWin32Error();
  }
}
'@

$u = 'C:\ulpio\ulpio.exe'
$root = Join-Path $env:LOCALAPPDATA 'ulpio'
& $u config update-scope ulpio | Out-Host
$pkgs = 'jqlang.jq', 'Gyan.FFmpeg.Shared', 'Git.Git'

function Start-Ulpio($log) {
  Start-Process cmd -ArgumentList '/c', "$u install $($pkgs -join ' ') -y > $log 2>&1" -PassThru
}
# O processo ulpio filho do cmd, com o handle aberto (para ler o ExitCode depois).
function Get-Ulpio($cmdProc) {
  $c = Get-CimInstance Win32_Process -Filter "Name='ulpio.exe' AND ParentProcessId=$($cmdProc.Id)"
  if (-not $c) { return $null }
  $proc = Get-Process -Id $c.ProcessId
  $null = $proc.Handle
  $proc
}

Step '1. Ctrl-C depois do primeiro pacote instalado'
$p = Start-Ulpio 'C:\out\ctrlc-1.log'
$sw = [Diagnostics.Stopwatch]::StartNew()
$file = Join-Path $root 'packages.toml'
while ($sw.Elapsed.TotalSeconds -lt 600 -and -not ((Test-Path $file) -and (Get-Content $file -Raw) -match 'id =')) {
  Start-Sleep -Milliseconds 300
}
Write-Host "  primeiro pacote gravado em $([int]$sw.Elapsed.TotalSeconds)s"
$ulpio = Get-Ulpio $p
Write-Host "  ulpio pid=$($ulpio.Id) -> $([CtrlC]::Send([uint32]$p.Id))"
$t0 = $sw.Elapsed.TotalSeconds
if (-not $ulpio.WaitForExit(180000)) {
  Write-Host "  ulpio NAO saiu em 180s; processos:"
  Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -gt 8 } |
    Select-Object ProcessId, ParentProcessId, Name, @{n='Cmd';e={ if ($_.CommandLine) { $_.CommandLine.Substring(0, [Math]::Min(150, $_.CommandLine.Length)) } }} |
    Format-Table -AutoSize | Out-String -Width 250 | Out-Host
  Get-ChildItem (Join-Path $root 'logs') -ErrorAction SilentlyContinue | Out-Host
  Get-ChildItem (Join-Path $root 'cache') -Recurse -ErrorAction SilentlyContinue | Select-Object FullName, Length | Out-Host
  Get-Content 'C:\out\ctrlc-1.log' | Out-Host
  Stop-Process -Id $ulpio.Id -Force
}
Write-Host "  terminou $([int]($sw.Elapsed.TotalSeconds - $t0))s depois do Ctrl-C"
Get-Content 'C:\out\ctrlc-1.log' | Out-Host
$log = Get-Content 'C:\out\ctrlc-1.log' -Raw
Write-Host "  exit=$($ulpio.ExitCode)"
Check 'exit 130' ($ulpio.ExitCode -eq 130)
Check 'mensagem de cancelamento' ($log -match 'cancelando')
Check 'algum pacote cancelado' ($log -match 'cancelado \(Ctrl-C\)')
Check 'resumo impresso' ($log -match 'Pronto:')
$toml = Get-Content $file -Raw
Write-Host $toml
$n = ([regex]::Matches($toml, 'id = ')).Count
Check "packages.toml tem os que terminaram ($n)" ($n -ge 1 -and $n -lt $pkgs.Count)
$parts = @(Get-ChildItem (Join-Path $root 'cache') -Recurse -Filter '*.part' -ErrorAction SilentlyContinue)
Check "nenhum .part sobrando ($($parts.Count))" ($parts.Count -eq 0)
Start-Sleep 3
$left = @(Get-Process -Name ulpio -ErrorAction SilentlyContinue)
Check 'nenhum ulpio ficou rodando' ($left.Count -eq 0)

Step '2. ulpio list ve os instalados'
& $u list | Out-Host
Check 'list exit 0' ($LASTEXITCODE -eq 0)

Step '3. dois Ctrl-C: sai na hora'
$p = Start-Ulpio 'C:\out\ctrlc-2.log'
$sw = [Diagnostics.Stopwatch]::StartNew()
# Espera a fase de instalacao comecar (download em andamento).
while ($sw.Elapsed.TotalSeconds -lt 120 -and -not (Get-ChildItem (Join-Path $root 'cache') -Recurse -Filter '*.part' -ErrorAction SilentlyContinue)) {
  Start-Sleep -Milliseconds 200
}
Write-Host "  download em andamento em $([int]$sw.Elapsed.TotalSeconds)s"
$ulpio = Get-Ulpio $p
[CtrlC]::Send([uint32]$p.Id) | Out-Host
[CtrlC]::Send([uint32]$p.Id) | Out-Host
$exited = $ulpio.WaitForExit(10000)
Check 'saiu em ate 10s' $exited
Get-Content 'C:\out\ctrlc-2.log' | Out-Host
Write-Host "  exit=$($ulpio.ExitCode)"
Check 'exit 130' ($ulpio.ExitCode -eq 130)

Step "FIM: $fails falha(s)"
Stop-Transcript | Out-Null
exit $fails
