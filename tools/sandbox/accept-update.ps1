# Update de apps antigos (Git e 7-Zip postos pelo winget), pin de nao gerenciado e "em uso".
# Cada MSI do 7-Zip leva 2 min no Sandbox (e do Windows, nao do ulpio).
# Saida em C:\out\accept-update.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-update'
$keys = "$hklmUninstall\*", 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*', "$hkcuUninstall\*"
function Get-Apps($re) { Get-ItemProperty $keys -ErrorAction SilentlyContinue | Where-Object DisplayName -match $re }
function Show-Apps { Get-Apps '^Git|^7-Zip' | Select-Object DisplayName, DisplayVersion, PSChildName | Format-Table -AutoSize | Out-Host }

Step '0. versoes antigas pelo winget'
if (-not (Test-Path $wingetExe)) { Invoke-Ulpio repair winget -y }
foreach ($id in 'Git.Git', '7zip.7zip') {
  $vers = @(& $wingetExe show --id $id -e --versions --source winget --accept-source-agreements |
    Where-Object { $_ -match '^\s*\d+(\.\d+)+\s*$' } | ForEach-Object { $_.Trim() })
  # A terceira mais nova: desatualizada, mas recente o bastante para instalar.
  & $wingetExe install --id $id -e --version $vers[2] --source winget --silent --accept-package-agreements --accept-source-agreements | Out-Null
  Write-Host "  $id $($vers[2]) (a mais nova e $($vers[0])) exit=$LASTEXITCODE"
}
Show-Apps
$git0 = @(Get-Apps '^Git')[0].DisplayVersion
$zip0 = @(Get-Apps '^7-Zip')[0].DisplayVersion
Check 'Git e 7-Zip antigos instalados' ($git0 -and $zip0)

Step '1. escopo all com o 7-Zip fixado (nao gerenciado): so o Git atualiza'
Invoke-Ulpio config update-scope all
# O DNS do Sandbox as vezes falha por um instante; sem catalogo o pin nao tem como conferir o ID.
for ($i = 0; $i -lt 5; $i++) {
  Invoke-Ulpio repair catalog
  if ($code -eq 0) { break }
  Start-Sleep 5
}
Check 'catalogo baixado' ($code -eq 0)
Invoke-Ulpio pin 7zip.7zip
Check 'pin de nao gerenciado' ($code -eq 0 -and $out -match '7zip\.7zip: fixado')
Invoke-Ulpio update -y
Check 'update exit 0' ($code -eq 0)
Check 'sem aviso de app nao registrado' ($out -notmatch 'aviso: o instalador de')
Check 'Git atualizado' ($out -match '\+ Git\.Git')
Check '7-Zip pulado por pin' ($out -match '7zip\.7zip: fixado')
Show-Apps
$g = @(Get-Apps '^Git')
Check 'Git: uma entrada, versao nova' ($g.Count -eq 1 -and $g[0].DisplayVersion -ne $git0)
Check '7-Zip intacto' (@(Get-Apps '^7-Zip')[0].DisplayVersion -eq $zip0)
Invoke-Ulpio list
Check 'fixar nao torna gerenciado' ($out -notmatch '7zip')

Step '2. solto, mas aberto: em uso'
Invoke-Ulpio unpin 7zip.7zip
$fm = @("$env:ProgramFiles\7-Zip\7zFM.exe", "${env:ProgramFiles(x86)}\7-Zip\7zFM.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
$p = Start-Process $fm -PassThru
Start-Sleep 3
Invoke-Ulpio update -y
Check 'em uso' ($out -match '7zip\.7zip: em uso')
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
Start-Sleep 2

Step '3. fechado: atualiza sem duplicar'
Invoke-Ulpio update -y
if ($code -ne 0 -and $out -match 'sem conex.o com') {
  Write-Host '  AVISO o DNS do Sandbox falhou; repetindo'
  Start-Sleep 10
  Invoke-Ulpio update -y
}
Check 'exit 0' ($code -eq 0)
Show-Apps
$z = @(Get-Apps '^7-Zip')
Check '7-Zip: uma entrada, versao nova' ($z.Count -eq 1 -and $z[0].DisplayVersion -ne $zip0)

Step '4. de novo: nada a fazer'
Invoke-Ulpio update -y
Check 'nada para atualizar' ($code -eq 0 -and $out -match 'Nada para atualizar')
Invoke-Ulpio info git
Check 'info: nao gerenciado' ($out -match 'Gerenciado: n.o')

Step '5. remove de nao gerenciado'
Invoke-Ulpio remove 7zip.7zip Git.Git -y
Check 'exit 0' ($code -eq 0)
Check 'os dois sairam' (@(Get-Apps '^Git|^7-Zip').Count -eq 0)

Stop-Accept
