# Comandos do dia a dia: install com versao, adocao do que ja existe, reinstalacao do que sumiu,
# outdated, doctor, --json e completions. Saida em C:\out\accept-dia.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-dia'

Step '1. versoes e pacote@versao'
Invoke-Ulpio info jqlang.jq --versions
Check 'lista versoes antigas' ($code -eq 0 -and $out -match '(?m)^1\.7\.1$')
Invoke-Ulpio install jqlang.jq@1.7.1 -y
Check 'instala a 1.7.1 e fixa' ($code -eq 0 -and $out -match 'fixado nesta vers')
$v = & "$bin\jq.exe" --version
Check "comando da versao pedida ($v)" ($v -match '1\.7\.1')
Invoke-Ulpio update -y
Check 'update respeita a fixacao' ($out -notmatch '\+ jqlang')
Invoke-Ulpio install jqlang.jq@1.8.1 -y
Check 'outra versao por cima: recusa e explica' ($code -eq 1 -and $out -match '--force')

Step '2. outdated e --json'
Invoke-Ulpio unpin jqlang.jq
Invoke-Ulpio outdated
Check 'outdated mostra o jq' ($code -eq 0 -and $out -match 'jqlang\.jq\s+1\.7\.1')
Invoke-Ulpio outdated --json
$j = $out | ConvertFrom-Json
Check 'json' (@($j).Count -eq 1 -and @($j)[0].id -eq 'jqlang.jq' -and @($j)[0].installed_version -eq '1.7.1')
Invoke-Ulpio search ripgrep --json
# No PowerShell 5.1 o ConvertFrom-Json entrega o array como um objeto so: o .id direto o percorre.
Check 'search --json' (($out | ConvertFrom-Json).id -contains 'BurntSushi.ripgrep.MSVC')
Invoke-Ulpio update -y
$v = & "$bin\jq.exe" --version
Check "update leva para a ultima ($v)" ($code -eq 0 -and $v -notmatch '1\.7\.1')
Invoke-Ulpio outdated
Check 'nada a atualizar' ($out -match 'Tudo em dia')

Step '2b. historico, busca e sugestoes'
Invoke-Ulpio history jq
Check 'history mostra install e update' ($code -eq 0 -and $out -match 'instalado\s+jqlang\.jq\s+1\.7\.1' -and $out -match 'atualizado\s+jqlang\.jq\s+1\.7\.1')
Invoke-Ulpio search visual studio code
Check 'a frase inteira vem primeiro' ($out.TrimStart() -match '^Microsoft\.VisualStudioCode\s')
Invoke-Ulpio install spotfy -y
Check 'erro de digitacao sugere, nao instala' ($code -eq 1 -and $out -match 'quis dizer Spotify\.Spotify')

Step '3. adota o que ja esta no PC'
# Um 7-Zip instalado por fora do Ulpio.
$msi = "$env:TEMP\7z.msi"
for ($i = 0; $i -lt 5 -and -not (Test-Path $msi); $i++) {
  try { Invoke-WebRequest 'https://github.com/ip7z/7zip/releases/download/24.09/7z2409-x64.msi' -OutFile $msi -UseBasicParsing } catch { Write-Host "  $_"; Start-Sleep 5 }
}
$p = Start-Process msiexec -ArgumentList '/i', "`"$msi`"", '/qn', '/norestart' -PassThru -Wait
Write-Host "  msiexec $($p.ExitCode)"
Invoke-Ulpio install 7zip.7zip -y
Check 'adotado, sem instalar' ($code -eq 0 -and $out -match 'j. estava instalado \(24\.09')
Invoke-Ulpio list
Check 'na lista' ($out -match '7zip\.7zip')

Step '4. desinstalado por fora: install traz de volta'
Start-Process msiexec -ArgumentList '/x', "`"$msi`"", '/qn', '/norestart' -Wait
Invoke-Ulpio install 7zip.7zip -y
Check 'reinstalado' ($code -eq 0 -and $out -match '\+ 7zip\.7zip' -and (Test-Path 'C:\Program Files\7-Zip\7z.exe'))
Invoke-Ulpio remove 7zip.7zip -y
Check 'removido' ($code -eq 0 -and -not (Test-Path 'C:\Program Files\7-Zip\7z.exe'))

Step '5. doctor'
# O PATH deste processo e anterior a instalacao: o doctor le o do registro.
Invoke-Ulpio doctor
Check 'tudo certo' ($code -eq 0)
Remove-Item "$root\apps\jqlang.jq" -Recurse -Force
Remove-Item "$bin\jq.exe" -Force
Invoke-Ulpio doctor
Check 'acusa o app apagado' ($out -match 'jqlang\.jq')
Invoke-Ulpio install jqlang.jq -y
Check 'install traz o app apagado de volta' ($code -eq 0 -and "$(& "$bin\jq.exe" --version)" -match '^jq-')
Invoke-Ulpio doctor
Check 'tudo certo de novo' ($code -eq 0 -and $out -notmatch 'jqlang\.jq')

Step '6. completions'
$s = (& $u completions powershell | Out-String)
Check 'script carrega no PowerShell' ($s -match 'Register-ArgumentCompleter' -and $(try { Invoke-Expression $s; $true } catch { Write-Host "  $_"; $false }))
$c = (TabExpansion2 'ulpio outd' 10).CompletionMatches | ForEach-Object CompletionText
Check "Tab completa ($c)" ($c -contains 'outdated')
Stop-Accept
