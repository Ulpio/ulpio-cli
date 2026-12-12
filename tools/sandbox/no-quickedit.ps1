# Desliga o QuickEdit deste console. Com ele, um clique na janela dentro do Sandbox comeca uma
# selecao e bloqueia qualquer escrita no console: o aceite para ate alguem apertar uma tecla.
Add-Type -Namespace Ulpio -Name Console -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern IntPtr GetStdHandle(int n);
[DllImport("kernel32.dll")] public static extern bool GetConsoleMode(IntPtr h, out uint m);
[DllImport("kernel32.dll")] public static extern bool SetConsoleMode(IntPtr h, uint m);
'@
$conIn = [Ulpio.Console]::GetStdHandle(-10)
$conMode = [uint32]0
if ([Ulpio.Console]::GetConsoleMode($conIn, [ref]$conMode)) {
  # 0x40 = ENABLE_QUICK_EDIT_MODE, 0x80 = ENABLE_EXTENDED_FLAGS
  $null = [Ulpio.Console]::SetConsoleMode($conIn, ($conMode -band 0xFFFFFFBF) -bor 0x80)
}
