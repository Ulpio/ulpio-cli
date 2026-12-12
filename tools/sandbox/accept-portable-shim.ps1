# Dentro do Sandbox: portatil em zip com DLLs ao lado do exe (Gyan.FFmpeg.Shared). Os comandos
# em bin\ precisam abrir (atalho .shim), repassar argumentos com espaco e o codigo de saida, e
# sumir no remove. Saida em C:\out\accept-portable-shim.txt. Host: tools\sandbox\run.ps1 accept-portable-shim.ps1
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
. C:\ulpio\no-quickedit.ps1
Start-Transcript -Path 'C:\out\accept-portable-shim.txt' -Force | Out-Null
function Step($t) { Write-Host "`n===== $t =====" }
$fails = 0
function Check($label, $ok) {
  if ($ok) { Write-Host "  OK   $label" } else { Write-Host "  FALHA $label"; $script:fails++ }
}
$u = 'C:\ulpio\ulpio.exe'
$bin = Join-Path $env:LOCALAPPDATA 'ulpio\bin'
& $u config update-scope ulpio | Out-Host

Step '1. install Gyan.FFmpeg.Shared'
& $u install Gyan.FFmpeg.Shared -y | Out-Host
Check 'install exit 0' ($LASTEXITCODE -eq 0)
Get-ChildItem $bin | Select-Object Name, Length | Format-Table | Out-Host
Check 'ffmpeg.shim criado' (Test-Path "$bin\ffmpeg.shim")
if (Test-Path "$bin\ffmpeg.shim") { Write-Host "  shim -> $(Get-Content "$bin\ffmpeg.shim")" }

Step '2. ffmpeg -version pelo bin (DLLs ao lado do exe real)'
$out = & "$bin\ffmpeg.exe" -version 2>&1
Check ("ffmpeg -version exit 0 (exit={0:X})" -f $LASTEXITCODE) ($LASTEXITCODE -eq 0)
Check 'saida tem "ffmpeg version"' ("$out" -match 'ffmpeg version')
$out = & "$bin\ffprobe.exe" -version 2>&1
Check 'ffprobe -version exit 0' ($LASTEXITCODE -eq 0)

Step '3. argumentos com espaco e aspas'
$wav = 'C:\out\saida com espaco.wav'
Remove-Item $wav -ErrorAction SilentlyContinue
& "$bin\ffmpeg.exe" -hide_banner -loglevel error -y -f lavfi -i 'sine=frequency=440:duration=1' $wav
Check 'gerou o arquivo com espaco no nome' ((Test-Path $wav) -and (Get-Item $wav).Length -gt 1000)
Remove-Item $wav -ErrorAction SilentlyContinue

Step '4. codigo de saida repassado'
& "$bin\ffmpeg.exe" -hide_banner -opcao_que_nao_existe 2>$null | Out-Null
Write-Host "  exit=$LASTEXITCODE"
Check 'erro do ffmpeg vira exit != 0' ($LASTEXITCODE -ne 0)

Step '5. pelo PATH num processo novo (como um terminal novo)'
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
$p = Start-Process cmd -ArgumentList '/c', 'ffmpeg -version > C:\out\shim-path.txt 2>&1' -Wait -PassThru -WindowStyle Hidden
Check 'ffmpeg pelo PATH exit 0' ($p.ExitCode -eq 0)

Step '6. list e remove'
& $u list | Out-Host
& $u remove Gyan.FFmpeg.Shared -y | Out-Host
Check 'remove exit 0' ($LASTEXITCODE -eq 0)
Check 'ffmpeg.exe saiu do bin' (-not (Test-Path "$bin\ffmpeg.exe"))
Check 'ffmpeg.shim saiu do bin' (-not (Test-Path "$bin\ffmpeg.shim"))

Step "FIM: $fails falha(s)"
Stop-Transcript | Out-Null
exit $fails
