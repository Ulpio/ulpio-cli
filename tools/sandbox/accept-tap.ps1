# Taps: adiciona uma tap servida em 127.0.0.1, instala dela um app real (ripgrep, do GitHub) e
# confere que o winget tem prioridade. Saida em C:\out\accept-tap.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-tap'
$rgUrl = 'https://github.com/BurntSushi/ripgrep/releases/download/14.1.1/ripgrep-14.1.1-x86_64-pc-windows-msvc.zip'
$src = 'C:\tap-src'
New-Item -ItemType Directory -Force "$src\apps-main\packages\t" | Out-Null

Step '0. receitas'
for ($i = 0; $i -lt 5; $i++) {
  try { Invoke-WebRequest $rgUrl -OutFile "$env:TEMP\rg.zip" -UseBasicParsing; break } catch { Write-Host "  $_"; Start-Sleep 5 }
}
$sha = (Get-FileHash "$env:TEMP\rg.zip").Hash
function Write-Recipe($id, $version, $file) {
  [IO.File]::WriteAllText("$src\apps-main\packages\t\$file", @"
PackageIdentifier: $id
PackageVersion: $version
PackageName: Busca Teste
Publisher: Teste
Moniker: buscateste
ManifestType: singleton
Installers:
- Architecture: x64
  InstallerType: zip
  NestedInstallerType: portable
  NestedInstallerFiles:
  - RelativeFilePath: ripgrep-14.1.1-x86_64-pc-windows-msvc\rg.exe
    PortableCommandAlias: buscateste
  InstallerUrl: $rgUrl
  InstallerSha256: $sha
"@)
}
Write-Recipe 'Teste.Busca' '14.1.1' 'busca.yaml'
Write-Recipe 'jqlang.jq' '99.0' 'jq-falso.yaml'
Invoke-Ulpio tap check "$src\apps-main"
Check 'check aceita as duas' ($code -eq 0)
Compress-Archive "$src\apps-main" 'C:\tap.zip' -Force
# Servidor minimo: devolve o zip em qualquer pedido.
$srv = Start-Job {
  $l = New-Object Net.HttpListener; $l.Prefixes.Add('http://127.0.0.1:8123/'); $l.Start()
  while ($true) {
    $c = $l.GetContext(); $b = [IO.File]::ReadAllBytes('C:\tap.zip')
    $c.Response.ContentLength64 = $b.Length; $c.Response.OutputStream.Write($b, 0, $b.Length); $c.Response.Close()
  }
}
Start-Sleep 3

Step '1. adicionar'
Invoke-Ulpio repair catalog
Invoke-Ulpio tap add teste/apps http://exemplo.com/tap.zip -y
Check 'http comum recusado' ($code -eq 1 -and $out -match 'precisa ser https')
'' | & $u tap add teste/apps http://127.0.0.1:8123/tap.zip | Out-Host
Check 'sem um sim, nao adiciona' ($LASTEXITCODE -eq 1)
Invoke-Ulpio tap add teste/apps http://127.0.0.1:8123/tap.zip -y
Check 'adicionada' ($code -eq 0)
Check 'avisa do ID que o winget ja tem' ($out -match 'jqlang\.jq j. existe em winget')
Invoke-Ulpio tap
Check 'na lista' ($out -match 'teste/apps  2 pacotes')

Step '2. instalar'
Invoke-Ulpio search buscateste
Check 'na busca' ($out -match 'Teste\.Busca .*\[teste/apps\]')
Invoke-Ulpio install buscateste -y
Check 'instalado da tap' ($code -eq 0 -and $out -match '\(tap teste/apps\)')
& "$bin\buscateste.exe" --version | Select-Object -First 1 | Tee-Object -Variable v | Out-Host
Check 'comando roda' ($v -match 'ripgrep 14\.1\.1')
Invoke-Ulpio info jqlang.jq
Check 'jq continua do winget' ($out -match 'Fonte: winget' -and $out -notmatch '99\.0')
Invoke-Ulpio doctor
Check 'doctor sem erros' ($code -eq 0)

Step '3. atualizar pela tap'
Remove-Item "$src\apps-main\packages\t\*.yaml"
Write-Recipe 'Teste.Busca' '14.2.0' 'busca.yaml'
Compress-Archive "$src\apps-main" 'C:\tap.zip' -Force
Invoke-Ulpio repair catalog
Invoke-Ulpio outdated
Check 'outdated ve a versao nova' ($out -match 'Teste\.Busca\s+14\.1\.1 . 14\.2\.0')
Invoke-Ulpio update -y
Check 'atualizado' ($code -eq 0 -and $out -match '\+ Teste\.Busca 14\.2\.0')

Step '4. esquecer a tap'
Invoke-Ulpio tap remove teste/apps
Check 'avisa do que ficou' ($code -eq 0 -and $out -match 'Teste\.Busca')
Check 'app continua' (Test-Path "$bin\buscateste.exe")
Invoke-Ulpio remove Teste.Busca -y
Check 'remove funciona sem a tap' ($code -eq 0 -and -not (Test-Path "$bin\buscateste.exe"))
Stop-Job $srv; Remove-Job $srv -Force
Stop-Accept
