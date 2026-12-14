# Bootstrap do Ulpio: irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
# Roda num bloco proprio (& { ... }): sob 'irm | iex' nada vaza para a sessao de quem chamou
# ($ErrorActionPreference e variaveis). So ASCII: o PowerShell 5.1 le o script sem charset.
& {
    $ErrorActionPreference = 'Stop'
    $pt = (Get-UICulture).TwoLetterISOLanguageName -eq 'pt'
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
        if ($expected -ne $actual) { throw $(if ($pt) { 'SHA256 do ulpio.exe nao confere' } else { 'The SHA256 of ulpio.exe does not match' }) }

        New-Item -ItemType Directory -Force -Path $dest | Out-Null
        $target = Join-Path $dest 'ulpio.exe'
        $old = $null
        if (Test-Path $target) {
            # O Windows deixa renomear um .exe em execucao; o ulpio apaga o .old na proxima execucao.
            $old = "$target.old"
            if (Test-Path $old) {
                # Um ulpio antigo ainda rodando do .old o trava: usa outro nome.
                try { Remove-Item -Force $old } catch { $old = "$target.old." + [Guid]::NewGuid().ToString('N') }
            }
            Rename-Item -Path $target -NewName (Split-Path -Leaf $old)
        }
        try {
            Move-Item -Force $exeTmp $target
        } catch {
            # Nao deixa o bin sem ulpio.exe: volta o antigo.
            if ($old -and (Test-Path $old) -and -not (Test-Path $target)) { Rename-Item -Path $old -NewName 'ulpio.exe' }
            throw
        }
    } finally {
        Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
    }

    $norm = $dest.TrimEnd('\')
    # PATH do usuario lido e gravado direto no registro, sem expandir: o
    # [Environment]::SetEnvironmentVariable troca REG_EXPAND_SZ por REG_SZ e grava
    # %USERPROFILE%\... ja expandido, estragando o PATH.
    $key = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Environment')
    try {
        $userPath = [string]$key.GetValue('Path', '', [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        if ($key.GetValueNames() -contains 'Path' -and $key.GetValueKind('Path') -eq [Microsoft.Win32.RegistryValueKind]::String) {
            $kind = [Microsoft.Win32.RegistryValueKind]::String
        }
        $entries = $userPath -split ';' | Where-Object { $_ }
        $present = $entries | Where-Object { [Environment]::ExpandEnvironmentVariables($_).TrimEnd('\') -ieq $norm }
        $changed = $false
        if (-not $present) {
            $newPath = if ($userPath) { $userPath.TrimEnd(';') + ';' + $dest } else { $dest }
            $key.SetValue('Path', $newPath, $kind)
            $changed = $true
        }
    } finally {
        $key.Close()
    }
    if ($changed) {
        # Avisa o Explorer (WM_SETTINGCHANGE) para terminais novos verem o PATH, sem tocar no Path.
        [Environment]::SetEnvironmentVariable('ULPIO_INSTALL_REFRESH', '1', 'User')
        [Environment]::SetEnvironmentVariable('ULPIO_INSTALL_REFRESH', $null, 'User')
    }
    if (-not (($env:Path -split ';') | Where-Object { $_ -and $_.TrimEnd('\') -ieq $norm })) {
        $env:Path = $env:Path.TrimEnd(';') + ';' + $dest
    }

    $version = & (Join-Path $dest 'ulpio.exe') --version
    Write-Host $(if ($pt) { "$version instalado em $dest" } else { "$version installed to $dest" })
    Write-Host $(if ($pt) { 'Exemplo: ulpio install git vscode' } else { 'Example: ulpio install git vscode' })
}
