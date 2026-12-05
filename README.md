# Ulpio

Ulpio é um gerenciador de pacotes de linha de comando para Windows, escrito em Rust e construído sobre o catálogo do winget. Ele permite instalar, atualizar e remover programas a partir de um único comando, mantendo um registro local do que foi instalado. O design completo está em [docs/superpowers/specs/2026-11-30-ulpio-design.md](docs/superpowers/specs/2026-11-30-ulpio-design.md).

## Instalação

No PowerShell, sem precisar de administrador:

```powershell
irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
```

O script baixa o `ulpio.exe` da última release, confere o SHA256, instala em `%LOCALAPPDATA%\ulpio\bin` e acrescenta essa pasta ao `Path` do usuário. Depois, abra um novo terminal e use, por exemplo, `ulpio install git vscode`. Para atualizar o Ulpio e seus pacotes, rode `ulpio update`.

## Comandos

- `ulpio repair winget`: instala (ou, com `--force`, reinstala) o winget (App Installer) pelo próprio Ulpio.
