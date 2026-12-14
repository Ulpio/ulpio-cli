# adopt/forget com apps instalados de verdade pelo winget, e os portateis do winget, que continuam
# com ele. Saida em C:\out\accept-adopt.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-adopt'
$winArgs = '--source', 'winget', '--silent', '--accept-package-agreements', '--accept-source-agreements', '--disable-interactivity'
function Install-Winget($id, $version) {
  & $wingetExe install --id $id -e --version $version @winArgs 2>&1 | Where-Object { "$_" -match '\w{3}' } | Out-Host
  Check "winget instalou $id $version" ($LASTEXITCODE -eq 0)
}

Step '0. um PC ja montado: 7-Zip e jq antigos, pelo winget'
Invoke-Ulpio repair winget -y
Check 'winget pronto' ($code -eq 0)
Install-Winget '7zip.7zip' '24.09'
Install-Winget 'jqlang.jq' '1.7.1'

Step '1. lista vazia: avisa em vez de dizer que esta tudo em dia'
Invoke-Ulpio config update-scope ulpio
Invoke-Ulpio outdated
Check 'sugere o adopt' ($code -eq 0 -and $out -match 'ulpio adopt')

Step '2. adopt'
Invoke-Ulpio adopt --dry-run
Check 'dry-run mostra o 7-Zip e nao o jq' ($code -eq 0 -and $out -match '7zip\.7zip +24\.09' -and $out -notmatch 'jqlang')
Check 'partes do Windows ficam de fora' ($out -notmatch 'Microsoft\.(Edge|AppInstaller)' -and $out -match 'de fora')
Check 'dry-run nao grava' (-not (Test-Path "$root\packages.toml"))
Invoke-Ulpio adopt -y
Check 'exit 0' ($code -eq 0)
Invoke-Ulpio list
Check '7-Zip na lista' ($out -match '(?m)^7zip\.7zip +24\.09')

Step '3. jq continua com o winget'
Invoke-Ulpio install jq -y
Check 'explica e nao instala outra copia' ($code -eq 0 -and $out -match 'winget upgrade --id jqlang\.jq' -and -not (Test-Path "$bin\jq.exe"))

Step '4. update atualiza o adotado'
Invoke-Ulpio update 7zip.7zip -y
Check 'exit 0' ($code -eq 0 -and $out -match '\+ 7zip\.7zip')
Invoke-Ulpio list
Check '7-Zip em dia' ($out -match '(?m)^7zip\.7zip +\d' -and $out -notmatch '7zip\.7zip +24\.09')
$n = @(Get-ChildItem $hklmUninstall, "HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall", $hkcuUninstall -ErrorAction SilentlyContinue |
  Where-Object { $_.GetValue('DisplayName') -like '7-Zip*' }).Count
Check "um 7-Zip so no Windows ($n)" ($n -eq 1)

Step '5. forget'
Invoke-Ulpio forget 7zip.7zip
Check 'exit 0' ($code -eq 0)
Invoke-Ulpio list
Check 'fora da lista' ($out -notmatch '7zip')
Check 'continua instalado' (Test-Path 'C:\Program Files\7-Zip\7z.exe')

Step '6. ingles pela configuracao'
$env:ULPIO_LANG = $null
Invoke-Ulpio config language en
Check 'a resposta ja sai em ingles' ($code -eq 0 -and $out -match 'language = en')
Invoke-Ulpio list
Invoke-Ulpio remove 7zip.7zip --dry-run
Check 'comandos em ingles' ($code -eq 0 -and $out -match 'to remove|package')
Invoke-Ulpio config language xx
Check 'idioma desconhecido e recusado' ($code -eq 1 -and $out -match 'invalid value')
Invoke-Ulpio config language auto
$env:ULPIO_LANG = 'pt'

Step '7. limpeza'
Invoke-Ulpio remove 7zip.7zip -y
Check 'remove ainda desinstala' ($code -eq 0 -and -not (Test-Path 'C:\Program Files\7-Zip\7z.exe'))
& $wingetExe uninstall --id jqlang.jq --accept-source-agreements --disable-interactivity 2>&1 | Out-Host
Stop-Accept
