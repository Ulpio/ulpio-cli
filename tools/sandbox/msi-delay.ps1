# Dentro do Sandbox: mede o msiexec sobre o MSI em cache com e sem um handle FILE_SHARE_READ aberto
# (o mesmo que o ulpio mantém durante a instalação para travar o hash).
$msi = "$env:LOCALAPPDATA\ulpio\cache\7zip.7zip\26.06\installer.msi"
$res = 'C:\out\msi-delay.txt'
Set-Content $res "msi: $msi"
function Test-Msi($name, [bool]$lock) {
  $dir = "C:\t\$name"; Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
  $h = $null
  if ($lock) { $h = [IO.File]::Open($msi, 'Open', 'Read', 'Read') }
  $t = Measure-Command {
    $p = Start-Process msiexec.exe -ArgumentList "/a `"$msi`" /qn TARGETDIR=$dir /l*v C:\out\msi-$name.log" -Wait -PassThru
  }
  if ($h) { $h.Dispose() }
  $line = "{0}: lock={1} exit={2} tempo={3:n1}s" -f $name, $lock, $p.ExitCode, $t.TotalSeconds
  Write-Host $line; Add-Content $res $line
}
Test-Msi 'lock1' $true
Test-Msi 'nolock' $false
Test-Msi 'lock2' $true
Write-Host "`nTerminou. Pode avisar o Claude." -ForegroundColor Green
