# Caminho para a 1.0

Os comandos previstos na [spec](superpowers/specs/2026-11-30-ulpio-design.md) já existem. O que falta para a 1.0 é menos função nova e mais confiança para quem não conhece o projeto.

## O que falta

### 1. v0.9.0: inglês

- [x] Publicar a v0.9.0, com o Ulpio em português e inglês.

### 2. Catálogo do winget

- [ ] `Ulpio.Ulpio` aceito no [winget-pkgs](https://github.com/microsoft/winget-pkgs/pull/506067). Depende da revisão da Microsoft.
- [ ] `winget install Ulpio.Ulpio` testado num Windows limpo, a partir do catálogo oficial.
- [ ] Essa forma de instalar e de desinstalar explicada no README.

### 3. Mais PCs

Quase tudo foi testado no Windows Sandbox e num PC só.

- [ ] Windows 10.
- [ ] Windows em inglês, com uso de verdade, além dos testes do CI.
- [ ] De 3 a 5 pessoas usando no dia a dia, seguindo o [roteiro](testers.md), com os problemas registrados nas [issues](https://github.com/Ulpio/ulpio-cli/issues).

### 4. Formatos estáveis

A partir da 1.0, uma versão nova não quebra scripts nem arquivos de quem já usa.

- [x] Revisar nomes de comandos e opções. Ficam como estão.
- [x] Documentar a saída `--json` e os códigos de saída, com testes que acusem mudanças ([guia](scripts.md)).
- [x] Documentar `config.toml`, `packages.toml` e a lista exportada, e garantir que os arquivos antigos continuem sendo lidos.

## Decisões em aberto

- **Assinatura do `ulpio.exe`.** Sem ela, o Windows mostra "Editor desconhecido" ao pedir administrador. O certificado é pago. Não segura a 1.0, mas é desejável antes de divulgar o Ulpio para muita gente.
- **Licença.** A atual, PolyForm Noncommercial, não permite uso comercial. Uma licença open source liberaria o uso em empresas e permitiria pedir a assinatura gratuita do SignPath, mas também permitiria que outros ganhassem dinheiro com o projeto.

## Quando lançar

A v0.9.x serve para os testes com outras pessoas. A 1.0 sai quando os itens 1, 3 e 4 estiverem prontos e tiverem passado umas duas semanas sem problema grave: programa quebrado ou duplicado, lista errada, atualização do próprio Ulpio que falha.

O item 2 depende de terceiros e não segura o lançamento.

## Depois da 1.0

- Versão nativa para ARM64.
- Scoop como fonte de pacotes.
- Evolução das [taps](taps.md).

Interface gráfica, Linux e macOS continuam fora dos planos.
