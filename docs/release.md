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
