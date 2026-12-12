# Taps: publique seus próprios pacotes

Uma tap é um repositório com receitas. Quem usa o Ulpio adiciona a tap uma vez e instala os pacotes dela com os comandos de sempre:

```powershell
ulpio tap add fulano/apps
ulpio install Fulano.Ferramenta
```

`ulpio tap` lista as taps adicionadas e `ulpio tap remove fulano/apps` esquece uma. As receitas são atualizadas sozinhas, junto com o catálogo.

## Antes de adicionar uma tap

Uma receita escolhe qual instalador roda no seu PC, às vezes como administrador. Ninguém do winget nem do Ulpio revisa as taps: adicione só as de quem você confia. O Ulpio garante o seguinte:

- Nenhuma tap entra sem a sua confirmação, nem por uma lista do `ulpio restore`.
- Um ID, um nome ou um app que o catálogo do winget conhece é sempre o de lá. Se a sua receita instala uma variante de um app do winget, dê a ela outro nome em Apps e Recursos; senão, o Ulpio não a encontra para atualizar.
- Um pacote do winget nunca puxa uma dependência de uma tap.
- Um pacote que você já tem não muda de fonte sozinho, e apps que o Ulpio não gerencia nunca são atualizados por uma tap.
- Todo download é por `https` e conferido pelo SHA256 da receita.

## Criar uma tap

1. Crie um repositório público no GitHub.
2. Ponha cada receita em `packages/`, em um arquivo `.yaml`. Subpastas são livres.
3. Confira com `ulpio tap check <pasta do repositório>`. O comando sai com 1 se houver erro, então serve também para a CI.

Uma receita é um manifest **singleton** do winget. Este é um app portátil num zip:

```yaml
PackageIdentifier: Fulano.Ferramenta
PackageVersion: 1.2.0
PackageName: Ferramenta
Publisher: Fulano
License: MIT
ShortDescription: Faz uma coisa bem feita.
Moniker: ferramenta
Installers:
- Architecture: x64
  InstallerType: zip
  NestedInstallerType: portable
  NestedInstallerFiles:
  - RelativeFilePath: ferramenta.exe
    PortableCommandAlias: ferramenta
  InstallerUrl: https://github.com/fulano/ferramenta/releases/download/v1.2.0/ferramenta-x64.zip
  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000
ManifestType: singleton
ManifestVersion: 1.6.0
```

Para instaladores comuns, troque `InstallerType` por `inno`, `nullsoft`, `msi`, `wix`, `burn`, `msix` ou `exe`. O `exe` precisa de `InstallerSwitches` com `Silent`. O SHA256 sai de:

```powershell
(Get-FileHash .\ferramenta-x64.zip).Hash
```

Para publicar uma versão nova, mude a versão, a URL e o SHA256. Se quiser manter a antiga disponível para `ulpio install Fulano.Ferramenta@1.2.0`, deixe-a em outro arquivo.

Para testar antes de publicar, sirva um `.zip` da pasta em `http://127.0.0.1` e rode `ulpio tap add teste/local http://127.0.0.1:8000/tap.zip`.
