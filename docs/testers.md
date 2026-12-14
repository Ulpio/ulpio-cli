# Roteiro para testadores

Português | [English](testers.en.md)

Obrigado por testar o Ulpio! Ele é um gerenciador de programas para Windows: instala, atualiza e remove programas pelo terminal. Queremos descobrir o que quebra em PCs diferentes antes da versão 1.0.

**Tempo:** uns 15 minutos para o roteiro. Depois, se puder, use no dia a dia por duas semanas.

**Você precisa de:** Windows 10 ou 11 de 64 bits. Não use um PC em que uma falha atrapalharia seu trabalho.

**Antes de começar, saiba que:**

- o Ulpio instala, atualiza e remove programas de verdade. Ele mostra o plano e pergunta antes; com `--dry-run`, só mostra;
- o `ulpio.exe` ainda não tem assinatura digital, então o Windows mostra "Editor desconhecido" quando ele pede permissão de administrador;
- se o antivírus bloquear algo, **não desative a proteção**: pare e relate.

## 1. Instalar

Abra o PowerShell (não como administrador) e rode:

```powershell
irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex
```

Feche o terminal, abra outro e rode:

```powershell
ulpio doctor
```

**Esperado:** a última linha diz `Tudo certo`.

## 2. Instalar, atualizar e remover

O exemplo usa o `jq`, um programa pequeno que não pede administrador. Se você já usa o `jq`, pule esta parte.

```powershell
ulpio install jqlang.jq@1.7.1
```

Abra outro terminal:

```powershell
jq --version
ulpio unpin jqlang.jq
ulpio outdated
ulpio update jqlang.jq
jq --version
ulpio history
ulpio remove jqlang.jq
```

**Esperado:** o primeiro `jq --version` mostra a 1.7.1, e o segundo, uma versão mais nova. O `history` mostra a instalação e a atualização. No fim, o `jq` sai do PC.

## 3. Os programas que você já tem

```powershell
ulpio adopt --dry-run
```

**Esperado:** uma lista dos seus programas que o Ulpio reconhece. Nada muda no PC. Veja se há algum nome errado, repetido ou que você não tem: **isso é o que mais nos ajuda.**

Se a lista estiver boa e você quiser que o Ulpio cuide desses programas:

```powershell
ulpio adopt
ulpio update --dry-run
```

O segundo comando só mostra o que seria atualizado. Para atualizar, rode `ulpio update`. Salve seu trabalho antes, porque alguns instaladores fecham o programa.

## 4. Um programa que você queira

Procure e instale algo que você usaria de verdade, de preferência um que peça administrador:

```powershell
ulpio search <nome>
ulpio install <ID>
```

**Esperado:** no máximo uma janela pedindo permissão, e o programa abre normalmente depois.

## 5. Contar como foi

Conte **mesmo que tudo tenha dado certo**: saber em que Windows funcionou também ajuda.

- [Relatar o teste](https://github.com/Ulpio/ulpio-cli/issues/new?template=teste.yml)
- [Relatar um problema](https://github.com/Ulpio/ulpio-cli/issues/new?template=problema.yml)

As issues são **públicas**, e é preciso ter conta no GitHub. Antes de colar a saída de um comando ou um log, tire o que for pessoal, como seu nome em `C:\Users\...` e programas que você não quer mostrar. Se preferir, mande o relato direto para quem convidou você.

Os logs dos instaladores ficam em `%LOCALAPPDATA%\ulpio\logs`.

## No dia a dia

Rode `ulpio update` quando quiser atualizar os programas. Avise logo se:

- um programa parar de funcionar ou aparecer duas vezes no Windows;
- o `ulpio list` mostrar algo que não é verdade;
- o Ulpio não conseguir atualizar a si mesmo.

## Desistir

O Ulpio não prende nada: os programas continuam no PC, exceto os portáteis (como o `jq`), que ficam dentro da pasta dele. Veja [como desinstalar](../README.md#desinstalar-o-ulpio).
