# Contribuir

1. Abra uma issue antes de uma mudança grande.
2. Escreva um teste que falha sem a sua mudança. Os testes dos comandos usam um Windows de mentira (`tests/common/fake.rs`): nada é instalado no seu PC. Toda mensagem precisa do texto em português e em inglês, lado a lado: `tr!("{n} pacotes", "{n} packages")`; a ajuda em inglês fica em `HELP_EN` (`src/cli.rs`).
3. Antes do pull request:

   ```powershell
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```

4. Se a mudança toca em instaladores, registro ou PATH, rode também os aceites no Windows Sandbox (`tools\test-all.ps1`, veja o [README](README.md#testes)).

Não rode `cargo fmt`: o código tem formatação própria. Mensagens para o usuário são em português e dizem o que fazer em seguida. Os scripts `.ps1` são só ASCII, porque o PowerShell 5.1 lê UTF-8 sem BOM errado.

## Publicar uma versão

1. Suba a versão em `Cargo.toml` e escreva `docs/releases/vX.Y.Z.md`.
2. A suíte inteira precisa passar no commit exato da tag.
3. Crie a tag `vX.Y.Z`: o workflow confere a versão, testa e publica os arquivos.
