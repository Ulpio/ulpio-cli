# Bootstrap do Ulpio: irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
# Roda num bloco proprio (& { ... }): sob 'irm | iex' nada vaza para a sessao de quem chamou
# ($ErrorActionPreference e variaveis). So ASCII: o PowerShell 5.1 le o script sem charset.
& {
    $ErrorActionPreference = 'Stop'
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $base = $env:ULPIO_INSTALL_BASE
    if (-not $base) { $base = 'https://github.com/Ulpio/ulpio-cli/releases/latest/download' }
    $base = $base.TrimEnd('/')

    $root = $env:ULPIO_HOME
    if (-not $root) { $root = Join-Path $env:LOCALAPPDATA 'ulpio' }
    $dest = Join-Path $root 'bin'

    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('ulpio-install-' + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $tmp | Out-Null
    try {
        $exeTmp = Join-Path $tmp 'ulpio.exe'
        $shaTmp = Join-Path $tmp 'ulpio.exe.sha256'
        $oldProgress = $ProgressPreference
        $ProgressPreference = 'SilentlyContinue'
        try {
            Invoke-WebRequest -UseBasicParsing -Uri "$base/ulpio.exe" -OutFile $exeTmp
            Invoke-WebRequest -UseBasicParsing -Uri "$base/ulpio.exe.sha256" -OutFile $shaTmp
        } finally {
            $ProgressPreference = $oldProgress
        }

        $expected = ((Get-Content -Raw $shaTmp).Trim() -split '\s+')[0].ToLowerInvariant()
        $actual = (Get-FileHash -Algorithm SHA256 $exeTmp).Hash.ToLowerInvariant()
        if ($expected -ne $actual) { throw 'SHA256 do ulpio.exe nao confere' }

        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        $target = Join-Path $dest 'ulpio.exe'
        if (Test-Path $target) {
            # O Windows deixa renomear um .exe em execucao; o ulpio apaga o .old na proxima execucao.
            $old = "$target.old"
            if (Test-Path $old) { Remove-Item -Force $old }
            Rename-Item -Path $target -NewName 'ulpio.exe.old'
        }
        Move-Item -Force $exeTmp $target
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }

    $norm = $dest.TrimEnd('\')
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not $userPath) { $userPath = '' }
    $entries = $userPath -split ';' | Where-Object { $_ }
    if (-not ($entries | Where-Object { $_.TrimEnd('\') -ieq $norm })) {
        $newPath = if ($userPath) { $userPath.TrimEnd(';') + ';' + $dest } else { $dest }
        [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
    }
    if (-not (($env:Path -split ';') | Where-Object { $_ -and $_.TrimEnd('\') -ieq $norm })) {
        $env:Path = $env:Path.TrimEnd(';') + ';' + $dest
    }

    $version = & (Join-Path $dest 'ulpio.exe') --version
    Write-Host "$version instalado em $dest"
    Write-Host 'Exemplo: ulpio install git vscode'
}
