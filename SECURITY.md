# Segurança

## Relatar uma falha

Use **Security → Report a vulnerability** neste repositório, para o relato ficar privado. Se a opção não aparecer, abra uma issue pedindo um contato, sem detalhes da falha. Só a última versão recebe correções.

## O que o Ulpio garante

- O índice do winget é baixado por HTTPS. Os dados de versões são conferidos pelo SHA256 do índice, e cada manifest pelo SHA256 dos dados de versões.
- Todo instalador é conferido pelo SHA256 do manifest antes de rodar. `--ignore-hash` desliga isso, só no comando em que aparece.
- O Ulpio roda sem administrador. Os instaladores que precisam passam por um processo elevado, aberto com um UAC por comando.
- A autoatualização confere o SHA256 publicado na release. Os executáveis ainda **não são assinados**.

## O que ele não garante

- O conteúdo dos instaladores: o Ulpio confere que o arquivo é o que o catálogo descreve, não o que ele faz.
- As [taps](docs/taps.md): ninguém do winget nem do Ulpio revisa as receitas de terceiros.
