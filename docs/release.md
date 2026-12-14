# Como publicar uma versão

1. Atualize `version` no `Cargo.toml` (por exemplo `0.4.0`) e rode `cargo build --release` para atualizar o `Cargo.lock`.
2. Confirme que `cargo test --release` e `cargo clippy --release --all-targets` passam, e faça o commit na `main`.
3. Crie e envie a tag, que deve ser `v` mais a versão do `Cargo.toml`:

   ```powershell
   git tag v0.4.0
   git push origin v0.4.0
   ```

4. O workflow `Release` confere a tag, roda os testes, compila e publica no GitHub Releases os assets `ulpio.exe`, `ulpio.exe.sha256` e `install.ps1`.
5. Teste o bootstrap numa máquina limpa:

   ```powershell
   irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
   ```

O `ulpio update` usa os mesmos assets (`ulpio.exe` e `ulpio.exe.sha256`) da última release para se atualizar.

## Manifest do winget

`packaging/winget` tem o manifest de `Ulpio.Ulpio`, o mesmo que vai para `manifests/u/Ulpio/Ulpio/<versão>/` em [microsoft/winget-pkgs](https://github.com/microsoft/winget-pkgs). Ele aponta para uma release já publicada, então é atualizado depois dela:

1. Troque a versão nos quatro arquivos (inclusive em `LicenseUrl`, `ReleaseNotesUrl` e `InstallerUrl`), o `ReleaseDate` e o `InstallerSha256`, que está em `ulpio.exe.sha256`.
2. Confira e teste num Windows limpo, vindo da versão anterior:

   ```powershell
   winget validate --manifest packaging\winget
   powershell -ExecutionPolicy Bypass -File tools\sandbox\run.ps1 accept-winget-manifest.ps1 -ScriptArgs '-From v0.8.1'
   ```

3. O envio é um PR público no winget-pkgs e passa pela revisão da Microsoft.

O Ulpio instalado pelo winget fica fora de `%LOCALAPPDATA%\ulpio\bin` e não se atualiza sozinho: o `ulpio update` só avisa que há versão nova, e quem atualiza é o `winget upgrade Ulpio.Ulpio`.

A v0.8.1 não deve ser enviada: instalada pelo winget, ela cria atalhos de apps portáteis que quebram quando o winget remove o Ulpio. A primeira versão com a correção é a v0.8.2.
