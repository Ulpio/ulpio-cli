# MSIX com dependencia: Windows Terminal (Microsoft.UI.Xaml). Saida em C:\out\accept-msix.txt
. C:\ulpio\lib.ps1
Start-Accept 'accept-msix'
Invoke-Ulpio config update-scope ulpio

Step '1. install'
Invoke-Ulpio install Microsoft.WindowsTerminal -y
Check 'exit 0' ($code -eq 0)
Check 'Terminal registrado' ([bool](Get-AppxPackage Microsoft.WindowsTerminal))
Check 'dependencia UI.Xaml registrada' ([bool](Get-AppxPackage 'Microsoft.UI.Xaml*'))
Invoke-Ulpio list
Check 'no list com versao' ($out -match '(?m)^Microsoft\.WindowsTerminal {2,}\d')
Check 'dependencia fora do list' ($out -notmatch 'UI\.Xaml')

Step '2. remove'
Invoke-Ulpio remove Microsoft.WindowsTerminal -y
Check 'exit 0' ($code -eq 0)
Check 'Terminal saiu' (-not (Get-AppxPackage Microsoft.WindowsTerminal))
Invoke-Ulpio list
Check 'saiu do list' ($out -notmatch 'WindowsTerminal')

Stop-Accept
