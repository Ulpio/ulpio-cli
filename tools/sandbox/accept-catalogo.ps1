# Catalogo, config, lock e nomes: nada e instalado. Saida em C:\out\accept-catalogo.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-catalogo'

Step '1. repair catalog'
Invoke-Ulpio repair catalog
Check 'exit 0' ($code -eq 0)
Check 'mostra o total de pacotes' ($out -match 'cat.logo atualizado: \d{4,} pacotes')

Step '2. indice corrompido e baixado de novo'
$index = "$root\catalog\index.db"
Check 'index.db existe' (Test-Path $index)
Set-Content $index 'lixo'
Invoke-Ulpio search sqlite
Check 'search responde' ($code -eq 0 -and $out -match 'SQLite\.SQLite')
Check 'index.db voltou' ((Get-Item $index).Length -gt 1MB)

Step '3. nome parecido nao instala sozinho com -y'
Invoke-Ulpio install qbittorre --dry-run -y
Check 'exit 1' ($code -eq 1)
Check 'nada no plano' ($out -notmatch 'exigem admin')

Step '4. outro ulpio rodando: espera o lock'
$fs = [IO.File]::Open("$root\ulpio.lock", 'OpenOrCreate', 'ReadWrite', 'ReadWrite')
$fs.Lock(0, [long]::MaxValue)
$p = Start-Process cmd -ArgumentList '/c', "$u config downloads 4 > C:\out\lock.log 2>&1" -PassThru -WindowStyle Hidden
$null = $p.Handle
Start-Sleep 3
Check 'esperando com o lock ocupado' (-not $p.HasExited)
$fs.Unlock(0, [long]::MaxValue)
$fs.Close()
Check 'termina quando o lock sai' ($p.WaitForExit(10000) -and $p.ExitCode -eq 0)
Check 'avisou que esperava' ((Get-Content C:\out\lock.log -Raw) -match 'aguardando outro ulpio')
Invoke-Ulpio config downloads
Check 'valor gravado' ($out -match 'downloads = 4')

Step '5. pin de ID desconhecido'
Invoke-Ulpio pin Nao.Existe.Mesmo
Check 'exit 1' ($code -eq 1)

Step '6. clean e info'
New-Item -ItemType Directory -Force "$root\cache\A.B\1.0" | Out-Null
Set-Content "$root\cache\A.B\1.0\installer.exe" ('x' * 5000)
Invoke-Ulpio clean --dry-run
Check '--dry-run nao apaga' ($code -eq 0 -and (Test-Path "$root\cache\A.B\1.0\installer.exe"))
Invoke-Ulpio clean
Check 'clean apaga' ($code -eq 0 -and -not (Test-Path "$root\cache\A.B"))
Invoke-Ulpio info Git.Git
Check 'info mostra site e licenca' ($out -match 'Site: https://' -and $out -match 'Licen.a: ')

Stop-Accept
