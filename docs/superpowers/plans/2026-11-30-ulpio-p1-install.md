# Ulpio — Plano 1: fundação + `ulpio install`

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Entregar o `ulpio install <pkgs...>` de ponta a ponta: resolve os nomes no catálogo do winget, baixa em paralelo com verificação de hash, instala em fila inteligente com no máximo um UAC, registra o que instalou e mostra o resumo.

**Architecture:** Um binário Rust único. O catálogo do winget é lido direto da CDN da Microsoft (índice SQLite + `versionData` MSZIP + manifests YAML). Um scheduler assíncrono (tokio) conecta downloads paralelos a duas filas de instalação: uma "MSI", com 1 vaga, e uma "geral", com 3. Jobs que exigem admin vão para um processo auxiliar elevado (o mesmo `.exe`, aberto uma vez via `runas`), que conversa com o processo principal por named pipe.

**Tech Stack:** Rust stable (MSVC, x86_64-pc-windows-msvc), tokio, reqwest (rustls), rusqlite (bundled), zip, flate2 (backend `zlib-rs`, necessário para `set_dictionary`), sha2, serde + serde_yaml + toml, clap (derive), indicatif, dialoguer, windows (Win32), winreg, anyhow/thiserror, async-trait, uuid. Dev: tempfile, wiremock.

**Spec:** `docs/superpowers/specs/2026-11-30-ulpio-design.md`

**Planos seguintes (fora deste):**
- **P2:** detecção de versão instalada, `update`, `list`, `info`, `pin`/`unpin`, comparação de versões, "em uso", pergunta da primeira execução, `config`.
- **P3:** `remove`, `search`, `export`/`restore`, lista sincronizada.
- **P4:** fallback via API COM do winget, msix, auto-update do Ulpio, script de bootstrap, pipeline de release.

## Formato do catálogo (verificado em 2026-11-30)

- **Índice:** `https://cdn.winget.microsoft.com/cache/source2.msix` é um ZIP que contém `Public/index.db` (SQLite, `metadata.majorVersion = 2`). Tabela `packages(rowid, id, name, moniker, latest_version, arp_min_version, arp_max_version, hash BLOB[32])`, mais tabelas de mapa: `tags2`/`tags2_map`, `commands2`/`commands2_map`, `norm_names2`, `norm_publishers2`, `productcodes2`, `upgradecodes2`, `pfns2`.
- **Versões:** `https://cdn.winget.microsoft.com/cache/packages/{id}/{hex(hash)[0..8]}/versionData.mszyml`. Vem em MSZIP: cabeçalho de 24 bytes (magic `0x0A51E5C0` em LE, tamanho descompactado `u64` no offset 8), seguido de blocos `[u32 tamanho]["CK" + deflate cru]`. Cada bloco usa os últimos 32 KiB da saída do bloco anterior como dicionário. O resultado é um YAML: `sV: 1.0`, `vD: [{v, rP, s256H}]`.
- **Manifest:** `https://cdn.winget.microsoft.com/cache/{rP}` (sem extensão). É um YAML "merged" (`ManifestType: merged`), e seu SHA256 tem que ser igual a `s256H`. Os campos da raiz valem como padrão para cada item de `Installers`, que pode sobrescrevê-los.
- Script de referência que decodifica MSZIP: `tools/mszip.py`.

## Global Constraints

- Windows 10/11 x64; um `.exe` único, sem runtime externo (`ulpio.exe`).
- Rodar o Ulpio não exige admin; **no máximo um prompt UAC por operação**.
- Todos os dados ficam em `%LOCALAPPDATA%\ulpio\`. Nos testes, a variável `ULPIO_HOME` sobrescreve esse caminho.
- Downloads paralelos: padrão **6**. Fila geral: **3**. Fila MSI (msi/wix/burn): **1**.
- Hash SHA256 divergente → o pacote falha e **nunca é executado**, exceto quando o ID está no `--ignore-hash` daquela execução. A flag nunca é persistida.
- Um pacote que falha não interrompe os outros. Exit code 0 se tudo deu certo; 1 se algo falhou.
- `packages.toml` **não guarda versões**.
- Com `-y`, um nome ambíguo faz aquele pacote falhar; o Ulpio não chuta.
- Mensagens ao usuário em **português**. Identificadores de código em inglês.

## Review Focus

1. **Nome inexistente** (`ulpio install discord naoexiste`): `naoexiste` aparece como falha ("não encontrado no catálogo") e o Discord instala normalmente. → teste na Task 6.
2. **Download interrompido ou corrompido:** nada fica no cache como se estivesse completo. Download vai para `.part` e só é renomeado depois de o hash bater; um arquivo em cache com hash errado é baixado de novo. → teste na Task 8.
3. **Usuário recusa o UAC:** os jobs elevados falham com "elevação negada" e os jobs de escopo de usuário completam. → teste na Task 10 (scheduler com helper que falha ao iniciar).
4. **Instalador pede reinicialização** (exit 3010/1641): conta como sucesso, com nota "reinicialização necessária". → teste na Task 9.
5. **Mesmo pacote duas vezes** (`ulpio install vscode Microsoft.VisualStudioCode`): vira um único job. → teste na Task 6.

---

### Task 0: Toolchain e esqueleto do projeto

**Files:**
- Create: `Cargo.toml`, `src/main.rs`, `.gitignore`, `README.md`

**Interfaces:**
- Produces: crate binário `ulpio`; `cargo test` e `cargo build --release` funcionando.

- [ ] **Step 1: Instalar as ferramentas (pedir confirmação ao usuário antes; o download tem vários GB)**

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
winget install --id Rustlang.Rustup
```
Abrir um terminal novo e rodar `rustc --version` e `cargo --version`. Esperado: as duas versões aparecem.

- [ ] **Step 2: `git init`, `cargo init --name ulpio`, `.gitignore` com `/target`**

- [ ] **Step 3: Declarar as dependências do Tech Stack no `Cargo.toml`** (versões estáveis atuais). `reqwest` com `default-features = false, features = ["rustls-tls", "stream"]`. `flate2` com `default-features = false, features = ["zlib-rs"]`. `rusqlite` com `bundled`. Perfil release com `lto = true`, `codegen-units = 1`, `strip = true`.

- [ ] **Step 4: Rodar `cargo build`.** Esperado: compila sem erros.

- [ ] **Step 5: Commit** (inclui `docs/`)

```bash
git add -A && git commit -m "chore: scaffold ulpio crate and design docs"
```

---

### Task 1: Caminhos e erros base

**Files:**
- Create: `src/paths.rs`, `src/error.rs`
- Test: inline `#[cfg(test)]` em `src/paths.rs`

**Interfaces:**
- Produces:
  - `pub struct Paths { pub root: PathBuf }` com `Paths::from_env() -> Result<Paths>` (usa `ULPIO_HOME`; se ausente, `%LOCALAPPDATA%\ulpio`) e `Paths::with_root(root: PathBuf) -> Paths`. Os testes das tasks seguintes usam `with_root` com um tempdir, para não depender de variável de ambiente global.
  - Métodos (só caminhos, sem criar diretório): `catalog_dir()`, `index_db()` (`catalog\index.db`), `manifest_cache()` (`catalog\manifests`), `download_cache()` (`cache`), `apps_dir()` (`apps`), `bin_dir()` (`bin`), `logs_dir()`, `packages_file()` (`packages.toml`), `aliases_file()` (`aliases.toml`).
  - `Paths::ensure_dirs(&self) -> Result<()>`.

- [ ] **Step 1: Teste**

```rust
#[test]
fn ulpio_home_overrides_root() {
    let d = tempfile::tempdir().unwrap();
    unsafe { std::env::set_var("ULPIO_HOME", d.path()) }; // único teste que mexe em env
    let p = Paths::from_env().unwrap();
    assert_eq!(p.index_db(), d.path().join("catalog").join("index.db"));
    assert_eq!(p.bin_dir(), d.path().join("bin"));
}
```

- [ ] **Step 2: Rodar `cargo test paths`.** Esperado: FAIL (não compila).
- [ ] **Step 3: Implementar.**
- [ ] **Step 4: Rodar `cargo test paths`.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: data paths`

---

### Task 2: Decodificador MSZIP

**Files:**
- Create: `src/catalog/mod.rs`, `src/catalog/mszip.rs`
- Create: `tests/fixtures/discord.versionData.mszyml`, `tests/fixtures/discord.versionData.yaml`
- Test: `tests/mszip.rs`

**Interfaces:**
- Produces: `pub fn decompress(data: &[u8]) -> Result<Vec<u8>, MszipError>`. Erros: `BadMagic`, `BadBlock`, `Truncated`, `SizeMismatch`.

- [ ] **Step 1: Gerar as fixtures**

```bash
curl -o tests/fixtures/discord.versionData.mszyml "https://cdn.winget.microsoft.com/cache/packages/Discord.Discord/<hex8>/versionData.mszyml"
python -I tools/mszip.py tests/fixtures/discord.versionData.mszyml > tests/fixtures/discord.versionData.yaml
```
`<hex8>` são os 8 primeiros caracteres hex de `packages.hash` do Discord no `index.db` atual.

- [ ] **Step 2: Testes**

```rust
#[test]
fn decodes_real_version_data() {
    let raw = include_bytes!("fixtures/discord.versionData.mszyml");
    let expected = include_bytes!("fixtures/discord.versionData.yaml");
    assert_eq!(ulpio::catalog::mszip::decompress(raw).unwrap(), expected);
}
#[test]
fn rejects_bad_magic() {
    assert!(matches!(ulpio::catalog::mszip::decompress(&[0u8; 32]), Err(MszipError::BadMagic)));
}
```
(Isso exige `src/lib.rs` reexportando os módulos; `main.rs` usa a lib.)

- [ ] **Step 3: Rodar `cargo test --test mszip`.** Esperado: FAIL.
- [ ] **Step 4: Implementar** conforme "Formato do catálogo". Cada bloco: `flate2::Decompress::new(false)`. Se houver bloco anterior, chamar `set_dictionary(&prev[prev.len().saturating_sub(32768)..])`; depois inflar até o fim do bloco. No final, conferir o tamanho total contra o `u64` do cabeçalho.
- [ ] **Step 5: Rodar `cargo test --test mszip`.** Esperado: PASS.
- [ ] **Step 6: Commit** `feat: MSZIP decoder for winget versionData`

---

### Task 3: Índice do catálogo

**Files:**
- Create: `src/catalog/index.rs`
- Test: `tests/catalog_index.rs` (usa um `index.db` mínimo criado pelo próprio teste com o schema v2; ver "Formato do catálogo")

**Interfaces:**
- Consumes: `Paths`.
- Produces:
  - `pub struct CatalogPackage { pub id: String, pub name: String, pub moniker: Option<String>, pub latest_version: String, pub hash: [u8; 32] }`, com `fn version_data_url(&self) -> String`.
  - `pub struct Catalog` com `Catalog::open(path: &Path) -> Result<Catalog>`, `find_by_id(&self, id: &str) -> Result<Option<CatalogPackage>>` (sem diferenciar maiúsculas), `find_by_moniker(&self, m: &str) -> Result<Vec<CatalogPackage>>` (compara também com hífens removidos dos dois lados), `search(&self, term: &str, limit: usize) -> Result<Vec<CatalogPackage>>`.
  - `pub async fn ensure_index(client: &reqwest::Client, paths: &Paths, max_age: Duration) -> Result<PathBuf>`: se `index.db` não existir ou tiver mais que `max_age` (padrão **6 h**), baixa `source2.msix`, extrai `Public/index.db` para `index.db.tmp` e renomeia de forma atômica. Se a rede falhar e já houver índice, usa o antigo com um aviso.
- Algoritmo de `search`: divide `term` em tokens por `-`, `_`, `.` e espaço. Primeiro busca pacotes em que **todos** os tokens aparecem (LIKE, sem diferenciar maiúsculas) em `id`, `name`, `moniker`, tags (`tags2`) ou comandos (`commands2`). Se não houver nenhum, busca pacotes com **qualquer** token. Ordena pelo número de tokens que bateram e depois por `id`.

- [ ] **Step 1: Testes** (o fixture insere `Discord.Discord`/moniker `discord`, `Anthropic.ClaudeCode`/`claudecode`, `Anthropic.Claude`/`claude`, `GoLang.Go`/`go`, `SQLite.SQLite`/NULL, `DBBrowserForSQLite.DBBrowserForSQLite`)

```rust
#[test] fn id_lookup_is_case_insensitive() { assert_eq!(cat.find_by_id("discord.DISCORD").unwrap().unwrap().id, "Discord.Discord"); }
#[test] fn moniker_ignores_hyphens() { assert_eq!(cat.find_by_moniker("claude-code").unwrap()[0].id, "Anthropic.ClaudeCode"); }
#[test] fn version_data_url_uses_hash_prefix() {
    // hash = a4 5c 99 ea ...
    assert_eq!(pkg.version_data_url(), "https://cdn.winget.microsoft.com/cache/packages/Discord.Discord/a45c99ea/versionData.mszyml");
}
#[test] fn search_falls_back_to_any_token() {
    let ids: Vec<_> = cat.search("claude-desktop", 10).unwrap().into_iter().map(|p| p.id).collect();
    assert!(ids.contains(&"Anthropic.Claude".into()));
}
#[test] fn search_golang_finds_go() { assert!(cat.search("golang", 10).unwrap().iter().any(|p| p.id == "GoLang.Go")); }
```
`ensure_index`: teste com `wiremock` servindo um ZIP que contém `Public/index.db`. Verifica (a) o download quando o arquivo não existe e (b) que não baixa de novo quando o arquivo é recente.

- [ ] **Step 2: Rodar `cargo test --test catalog_index`.** Esperado: FAIL.
- [ ] **Step 3: Implementar.** A URL base vem de `const CDN: &str = "https://cdn.winget.microsoft.com/cache"`, sobrescrevível pela env `ULPIO_CDN` (usada nos testes).
- [ ] **Step 4: Rodar `cargo test --test catalog_index`.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: winget catalog index`

---

### Task 4: Manifests

**Files:**
- Create: `src/catalog/manifest.rs`
- Create fixtures: `tests/fixtures/manifests/{discord,git,vscode,go,sqlite,zen,claude,claudecode,steam}.yaml` (baixar o manifest mais recente de cada um pelo fluxo `versionData` → `rP`)
- Test: `tests/manifest.rs`

**Interfaces:**
- Produces:
  - `pub struct VersionEntry { pub version: String, pub rel_path: String, pub sha256: [u8; 32] }`
  - `pub async fn fetch_version_entry(client, paths, pkg: &CatalogPackage) -> Result<VersionEntry>`: baixa e decodifica o `versionData` e devolve a entrada com `v == pkg.latest_version` (erro se não existir).
  - `pub async fn fetch_manifest(client, paths, e: &VersionEntry) -> Result<Manifest>`: confere o SHA256 contra `e.sha256` (se divergir, erro e nada no cache) e guarda em cache em `manifest_cache()/{rel_path}`. Um cache válido é reusado sem rede.
  - `pub fn parse_manifest(yaml: &str) -> Result<Manifest>`.
  - `pub struct Manifest` (serde, `PascalCase`, campos desconhecidos ignorados), com raiz e itens de `Installers` contendo: `PackageIdentifier`, `PackageVersion`, `InstallerType`, `NestedInstallerType`, `NestedInstallerFiles [{RelativeFilePath, PortableCommandAlias}]`, `Scope`, `InstallerSwitches {Silent, SilentWithProgress, Custom}`, `ElevationRequirement`, `RequireExplicitUpgrade`, `InstallerSuccessCodes`, `ProductCode`, `Commands`, `Architecture`, `InstallerUrl`, `InstallerSha256`.
  - `pub enum InstallerType { Msi, Wix, Burn, Inno, Nullsoft, Exe, Msix, Appx, Zip, Portable, Pwa, Font }` (`camelCase`; valor desconhecido vira erro de "tipo não suportado" na seleção, não erro de parse).
  - `pub enum Arch { X86, X64, Arm, Arm64, Neutral }`, `pub enum Scope { User, Machine }`, `pub enum Elevation { ElevationRequired, ElevationProhibited, ElevatesSelf }`.
  - `impl Manifest { pub fn effective_installers(&self) -> Vec<EffectiveInstaller> }`: para cada item de `Installers`, o valor do item vale; se ausente, usa o da raiz. `InstallerSwitches` é mesclado campo a campo.
  - `pub struct EffectiveInstaller { pub arch: Arch, pub installer_type: InstallerType, pub nested_type: Option<InstallerType>, pub nested_files: Vec<NestedFile>, pub scope: Option<Scope>, pub url: String, pub sha256: [u8; 32], pub silent: Option<String>, pub custom: Option<String>, pub elevation: Option<Elevation>, pub success_codes: Vec<i64>, pub commands: Vec<String>, pub require_explicit_upgrade: bool }`

- [ ] **Step 1: Testes**

```rust
#[test] fn discord_inherits_root_scope_and_type() {
    let m = parse_manifest(include_str!("fixtures/manifests/discord.yaml")).unwrap();
    let i = &m.effective_installers()[0];
    assert_eq!(i.installer_type, InstallerType::Exe);
    assert_eq!(i.scope, Some(Scope::User));
    assert!(i.require_explicit_upgrade);
}
#[test] fn git_has_user_and_machine_x64() {
    let m = parse_manifest(include_str!("fixtures/manifests/git.yaml")).unwrap();
    let x64: Vec<_> = m.effective_installers().into_iter().filter(|i| i.arch == Arch::X64).collect();
    assert_eq!(x64.len(), 2);
    assert!(x64.iter().all(|i| i.elevation == Some(Elevation::ElevatesSelf)));
}
#[test] fn sqlite_is_zip_with_portable_aliases() {
    let i = &parse_manifest(include_str!("fixtures/manifests/sqlite.yaml")).unwrap().effective_installers()[0];
    assert_eq!(i.nested_type, Some(InstallerType::Portable));
    assert!(i.nested_files.iter().any(|f| f.portable_command_alias.as_deref() == Some("sqlite3")));
}
#[tokio::test] async fn manifest_hash_mismatch_is_rejected_and_not_cached() { /* wiremock serves yaml, entry.sha256 = [0;32] → Err, cache file absent */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: winget manifest fetch and parse`

---

### Task 5: Estado (packages, aliases) e auto-pin

**Files:**
- Create: `src/state.rs`, `src/autopin.rs`
- Test: `tests/state.rs`

**Interfaces:**
- Produces:
  - `pub struct ManagedPackage { pub id: String, pub source: String /* "winget" */, pub alias: Option<String>, pub pinned: bool, pub auto_pinned: bool }`
  - `pub struct PackageDb { pub packages: Vec<ManagedPackage> }`: `load(path) -> Result<Self>` (arquivo ausente vira vazio), `save(&self, path) -> Result<()>` (atômico: `.tmp` + rename), `get(&self, id) -> Option<&ManagedPackage>` (sem diferenciar maiúsculas), `upsert(&mut self, p: ManagedPackage)`.
  - `pub struct AliasDb { pub aliases: BTreeMap<String, String> }`: `load`/`save` atômicos, `get(&self, name) -> Option<&str>` com chave em minúsculas, `set(&mut self, name, id)`.
  - `autopin::should_auto_pin(id: &str, inst: &EffectiveInstaller) -> bool`: true se `inst.require_explicit_upgrade` ou se `id` está em `KNOWN_SELF_UPDATING` (sem diferenciar maiúsculas): `Discord.Discord`, `Valve.Steam`, `Anthropic.Claude`, `Anthropic.ClaudeCode`, `Google.Chrome`, `Mozilla.Firefox`, `Zen-Team.Zen-Browser`, `Spotify.Spotify`, `Microsoft.Edge`, `Microsoft.Teams`, `SlackTechnologies.Slack`, `Zoom.Zoom`.

- [ ] **Step 1: Testes:** roundtrip de `PackageDb` sem campo de versão no TOML (`assert!(!toml.contains("version"))`); `upsert` substitui por ID; `AliasDb::get("GOLANG")` acha a chave salva como `golang`; `should_auto_pin("valve.steam", &inst_sem_flag)` retorna `true`; e retorna `true` para um ID desconhecido com `require_explicit_upgrade = true`.
- [ ] **Step 2: Rodar `cargo test --test state`.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: managed package state, aliases and auto-pin list`

---

### Task 6: Resolução de nomes

**Files:**
- Create: `src/resolve.rs`
- Test: `tests/resolve.rs` (reusa o fixture de índice da Task 3)

**Interfaces:**
- Consumes: `Catalog`, `AliasDb`.
- Produces:
  - `pub enum Resolution { Found { input: String, pkg: CatalogPackage, via: Via }, Ambiguous { input: String, candidates: Vec<CatalogPackage> }, NotFound { input: String } }`, com `pub enum Via { Alias, Id, Moniker, ExactName, Search, UserChoice }`.
  - `pub fn resolve_one(cat: &Catalog, aliases: &AliasDb, input: &str) -> Result<Resolution>`. Ordem: alias salvo → ID exato → moniker (1 resultado) → busca. Na busca, se **exatamente um** candidato tiver `name` ou o último segmento do `id` igual ao input (sem diferenciar maiúsculas), aceita como `ExactName`. Senão, com 1 candidato aceita como `Search`; com mais de 1 é `Ambiguous` (até 10 candidatos); com 0 é `NotFound`.
  - `pub fn resolve_all(cat, aliases, inputs: &[String]) -> Result<Vec<Resolution>>`: deduplica os `Found` pelo `pkg.id`, mantendo o primeiro.
  - `pub trait Chooser { fn choose(&self, input: &str, candidates: &[CatalogPackage]) -> Option<usize>; }`, com `TerminalChooser` (menu numerado via `dialoguer::Select`; devolve `None` se stdin não for TTY) e `NeverChooser` (usado com `-y`).
  - `pub fn settle(res: Vec<Resolution>, chooser: &dyn Chooser, aliases: &mut AliasDb) -> (Vec<(String, CatalogPackage)>, Vec<(String, String /*motivo*/)>)`: transforma `Ambiguous` em escolha (e salva o alias) ou em falha "nome ambíguo; use o ID exato". `NotFound` vira falha "não encontrado no catálogo". Deduplica de novo depois das escolhas.

- [ ] **Step 1: Testes**

```rust
#[test] fn sqlite_resolves_by_exact_name() { assert!(matches!(resolve_one(&cat,&al,"sqlite").unwrap(), Resolution::Found{ via: Via::ExactName, ref pkg, .. } if pkg.id=="SQLite.SQLite")); }
#[test] fn claude_code_resolves_by_moniker() { /* "claude-code" → Anthropic.ClaudeCode via Moniker */ }
#[test] fn saved_alias_wins() { al.set("golang","GoLang.Go"); /* → Found via Alias */ }
#[test] fn unknown_is_not_found() { /* "naoexiste" → NotFound */ }
#[test] fn duplicates_collapse() { /* resolve_all(["vscode","Microsoft.VisualStudioCode"]) → 1 Found */ }
#[test] fn ambiguous_with_never_chooser_fails() { /* settle with NeverChooser → failure reason contains "ambíguo", alias not saved */ }
#[test] fn choice_is_remembered() { /* fake chooser returns Some(0) → aliases.get(input) == Some(candidate id) */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: package name resolution with remembered choices`

---

### Task 7: Seleção de instalador e montagem do job

**Files:**
- Create: `src/select.rs`
- Test: `tests/select.rs` (usa as fixtures de manifest da Task 4)

**Interfaces:**
- Consumes: `Manifest`, `EffectiveInstaller`, `autopin::should_auto_pin`.
- Produces:
  - `pub fn host_arch() -> Arch`
  - `pub fn select_installer(m: &Manifest, host: Arch) -> Result<EffectiveInstaller, SelectError>`. Ordem de preferência:
    - **Arquitetura:** host x64 → `[X64, X86, Neutral]`; host arm64 → `[Arm64, X64, X86, Neutral]`.
    - **Escopo** (entre os da melhor arquitetura): `User` > não declarado > `Machine`.
    - **Tipo:** qualquer tipo suportado antes de `Msix`/`Appx`.
    - Tipos suportados no P1: `Msi`, `Wix`, `Burn`, `Inno`, `Nullsoft`, `Exe`, `Portable`, `Zip`+`Portable`. Os demais dão `SelectError::Unsupported(tipo)`.
  - `pub struct InstallJob { pub package_id: String, pub version: String, pub url: String, pub sha256: [u8; 32], pub file_ext: String, pub action: JobAction, pub elevated: bool, pub msi_lane: bool, pub success_codes: Vec<i64>, pub auto_pin: bool }`
  - `pub enum JobAction { Run { via_msiexec: bool, raw_args: String }, Portable { from_zip: bool, files: Vec<PortableFile> } }`, com `pub struct PortableFile { pub rel_path: Option<String>, pub alias: String }`.
  - `pub fn build_job(m: &Manifest, inst: &EffectiveInstaller) -> Result<InstallJob, SelectError>`.
- Regras que o implementador precisa seguir exatamente:
  - `file_ext`: msi/wix → `"msi"`; zip → `"zip"`; o resto → `"exe"`.
  - Switches silenciosos: se o manifest tiver `Silent`, usa ele; senão, o padrão do tipo. Os padrões são: inno `/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART`; nullsoft `/S`; msi/wix `/quiet /norestart`; burn `/quiet /norestart`. Para `exe` sem `Silent`, erro `SelectError::NoSilentSwitch`. `Custom` é adicionado ao final, separado por espaço.
  - Inno com escopo: user → acrescenta `/CURRENTUSER`; machine → `/ALLUSERS`.
  - msi/wix: `via_msiexec = true`. O executor monta `msiexec.exe /i "<arquivo>" <raw_args>`.
  - `elevated = !(clearly_user && elevation ∉ {ElevationRequired, ElevatesSelf})`, em que `clearly_user = scope == Some(User) || tipo ∈ {Portable, Zip}`.
  - `msi_lane = tipo ∈ {Msi, Wix, Burn}`.
  - `success_codes`: `[0, 3010, 1641]` mais os `InstallerSuccessCodes` do manifest.
  - Portable avulso: o alias vem de `Commands[0]`; se não houver, do nome do arquivo na URL sem extensão.
  - Zip: um `PortableFile` por item de `NestedInstallerFiles`; o alias é `PortableCommandAlias` ou o nome do arquivo sem extensão.

- [ ] **Step 1: Testes** (host = X64)

```rust
#[test] fn discord_user_exe_unelevated() { let j = job("discord"); assert!(!j.elevated); assert!(!j.msi_lane); assert!(j.auto_pin); }
#[test] fn git_prefers_user_scope_but_elevates_because_elevates_self() {
    let j = job("git");
    assert!(matches!(&j.action, JobAction::Run{ raw_args, .. } if raw_args == "/SP- /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER"));
    assert!(j.elevated);
}
#[test] fn go_is_msi_lane_elevated_machine() { let j = job("go"); assert!(j.msi_lane && j.elevated); assert_eq!(j.file_ext, "msi"); }
#[test] fn zen_nullsoft_uses_manifest_silent_plus_custom() { /* raw_args == "/S /PreventRebootRequired=true /DesktopShortcut=false", elevated (Scope machine) */ }
#[test] fn claude_prefers_exe_over_msix() { /* installer_type Exe, raw_args "--silent", !elevated */ }
#[test] fn sqlite_zip_portable_files() { /* Portable{from_zip:true}, aliases contain "sqlite3", !elevated */ }
#[test] fn steam_x86_on_x64_host_elevated() { /* Steam only x86 → selected; elevated (ElevatesSelf) */ }
#[test] fn msix_only_manifest_is_unsupported() { /* synthetic manifest → Err(Unsupported(Msix)) */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: installer selection and job building`

---

### Task 8: Downloader paralelo

**Files:**
- Create: `src/download.rs`
- Test: `tests/download.rs` (wiremock)

**Interfaces:**
- Consumes: `InstallJob`, `Paths`.
- Produces:
  - `pub struct DownloadOptions { pub concurrency: usize /* 6 */, pub ignore_hash: HashSet<String> /* IDs em minúsculas */ }`
  - `pub enum DownloadEvent { Progress { package_id: String, bytes: u64, total: Option<u64> }, Done { package_id: String, path: PathBuf, hash_ignored: bool }, Failed { package_id: String, reason: DownloadFailure } }`
  - `pub enum DownloadFailure { Network(String), HashMismatch { expected: String, actual: String } }`
  - `pub fn spawn_downloads(client: reqwest::Client, paths: &Paths, jobs: Vec<InstallJob>, opts: DownloadOptions) -> tokio::sync::mpsc::Receiver<DownloadEvent>`
- Regras:
  - O destino é `cache/{id}/{version}/installer.{file_ext}`. Um arquivo que já existe com hash certo vira `Done` imediato, sem rede. Um arquivo que existe com hash errado é apagado e baixado de novo.
  - O stream é gravado em `.part`, com SHA256 calculado durante o download, e só é renomeado quando o hash bate. Se divergir: com o ID em `ignore_hash`, renomeia e devolve `Done{hash_ignored: true}`; senão, apaga o `.part` e devolve `HashMismatch`.
  - Erro de rede: 1 nova tentativa; depois disso, `Network`.
  - A concorrência é limitada por `Semaphore(concurrency)`.

- [ ] **Step 1: Testes:** `hash_mismatch_never_leaves_file` (sem `.part` e sem arquivo final); `ignore_hash_keeps_file_and_flags_it`; `cached_valid_file_skips_network` (o mock espera 0 chamadas); `corrupted_cache_is_redownloaded`; `concurrency_is_capped` (o mock responde com atraso e um contador atômico de requisições simultâneas registra o máximo; com `concurrency = 2` e 5 jobs, o máximo é 2); `retries_once_then_fails`.
- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: parallel verified downloader`

---

### Task 9: Executor de instalação (local)

**Files:**
- Create: `src/exec/mod.rs`, `src/exec/portable.rs`, `src/exec/env_path.rs`
- Test: `tests/exec.rs`

**Interfaces:**
- Consumes: `InstallJob`, `Paths`.
- Produces:
  - `pub enum InstallOutcome { Success, SuccessRebootRequired, Failed { code: Option<i64>, reason: String } }`
  - `pub fn run_job(paths: &Paths, job: &InstallJob, file: &Path) -> InstallOutcome`: bloqueante; quem chama usa `spawn_blocking`.
  - `pub fn run_installer(program: &Path, raw_args: &str, success_codes: &[i64]) -> InstallOutcome`: usa `std::process::Command` com `CommandExt::raw_arg` e janela oculta (`CREATE_NO_WINDOW`). Códigos 3010/1641 dão `SuccessRebootRequired`; outros códigos de sucesso, `Success`. A saída vai para `logs/{id}-{timestamp}.log`.
  - `portable::install(paths, job_id: &str, files: &[PortableFile], src: &Path, from_zip: bool) -> Result<()>`: extrai ou copia para `apps/{id}/` (substituindo o conteúdo anterior) e cria um **hardlink** `bin/{alias}.exe` → `apps/{id}/{rel_path}`, trocando o link se já existir.
  - `env_path::ensure_user_path_contains(dir: &Path) -> Result<bool>`: edita `HKCU\Environment\Path` (`REG_EXPAND_SZ`) só se o diretório estiver ausente (sem diferenciar maiúsculas) e faz broadcast de `WM_SETTINGCHANGE` "Environment". Devolve `true` se alterou.

- [ ] **Step 1: Testes**

```rust
#[test] fn exit_3010_is_reboot_required() {
    assert!(matches!(run_installer(Path::new(r"C:\Windows\System32\cmd.exe"), "/c exit 3010", &[0,3010,1641]), InstallOutcome::SuccessRebootRequired));
}
#[test] fn custom_success_code_is_success() { /* "/c exit 5", codes [0,5] → Success */ }
#[test] fn unknown_code_fails_with_code() { /* "/c exit 7" → Failed{code:Some(7)} */ }
#[test] fn zip_portable_creates_hardlinked_alias() { /* zip with tool.exe (bytes qualquer) → bin/mytool.exe exists, same content */ }
#[test] fn reinstall_replaces_existing_link() { /* run twice, no error, link points to new content */ }
```
`env_path` não ganha teste automatizado, porque mexe no registro real. Validar manualmente na Task 12.

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: installer and portable executors`

---

### Task 10: Helper elevado e scheduler

**Files:**
- Create: `src/elevate.rs`, `src/scheduler.rs`
- Test: `tests/scheduler.rs`

**Interfaces:**
- Consumes: `spawn_downloads`, `run_job`, `InstallJob`.
- Produces:
  - **Protocolo:** linhas JSON pelo pipe. `Request { job_id: u64, job: InstallJob, file: PathBuf, verify_hash: bool }` → `Response { job_id: u64, outcome: InstallOutcome }`. Os tipos ganham `Serialize`/`Deserialize`.
  - `#[async_trait] pub trait Executor: Send + Sync { async fn execute(&self, job: InstallJob, file: PathBuf, verify_hash: bool) -> InstallOutcome; }` (`async_trait` é necessário porque o trait é usado como `dyn`), com `LocalExecutor` (chama `run_job`) e `ElevatedExecutor` (manda pelo pipe e espera a resposta pelo `job_id`).
  - `pub async fn start_elevated() -> Result<ElevatedExecutor, ElevationError>`: cria o servidor de named pipe `\\.\pipe\ulpio-{uuid v4}` com `FILE_FLAG_FIRST_PIPE_INSTANCE` e abre `ulpio.exe __elevated --pipe <nome>` via `ShellExecuteExW` com verbo `runas`. Se o usuário recusar (`ERROR_CANCELLED`), devolve `ElevationError::Denied`. Espera a conexão por até 120 s.
  - **Subcomando oculto `__elevated --pipe <nome>`:** conecta ao pipe; confere com `GetNamedPipeServerProcessId` que o servidor é o processo pai (encerra se não for); para cada `Request`, se `verify_hash`, recalcula o SHA256 do arquivo antes de executar (divergiu → `Failed{reason:"arquivo alterado após download"}`); roda os jobs concorrentemente (os limites de fila são do cliente); encerra quando o pipe fecha.
  - `pub struct SchedulerConfig { pub general_slots: usize /* 3 */, pub msi_slots: usize /* 1 */ }`
  - `pub enum JobResult { Installed { id: String, reboot: bool, hash_ignored: bool }, Failed { id: String, stage: Stage, reason: String } }`, com `pub enum Stage { Download, Elevation, Install }`.
  - `pub async fn run(jobs: Vec<InstallJob>, downloads: mpsc::Receiver<DownloadEvent>, local: Arc<dyn Executor>, elevated: Result<Arc<dyn Executor>, ElevationError>, cfg: SchedulerConfig, ui: &dyn ProgressSink) -> Vec<JobResult>`. Cada `Done` dispara a instalação logo em seguida, usando o executor certo (`job.elevated`) e a fila certa (`job.msi_lane`: `Semaphore(msi_slots)`; senão, `Semaphore(general_slots)`). Se `elevated` for `Err`, os jobs elevados falham com `Stage::Elevation` ("elevação negada") e os locais continuam.
  - `pub trait ProgressSink: Send + Sync { fn download(&self, ev: &DownloadEvent); fn install_started(&self, id: &str); fn install_finished(&self, r: &JobResult); }`
- **Fluxo no comando:** `start_elevated` é chamado antes dos downloads, e só se algum job tiver `elevated == true`. Assim o único UAC aparece logo no começo.

- [ ] **Step 1: Testes** (executores falsos que registram concorrência e ordem)

```rust
#[tokio::test] async fn msi_jobs_never_overlap() { /* 3 msi_lane jobs, fake executor sleeps 50ms, max concurrent msi == 1 */ }
#[tokio::test] async fn general_jobs_capped_at_three() { /* 6 jobs → max concurrent 3 */ }
#[tokio::test] async fn install_starts_before_all_downloads_finish() { /* emit Done(a); assert a installs while b's Done is still pending */ }
#[tokio::test] async fn denied_elevation_fails_only_elevated_jobs() { /* elevated=Err(Denied) → elevated job Failed{stage:Elevation}, local job Installed */ }
#[tokio::test] async fn download_failure_skips_install() { /* Failed event → JobResult::Failed{stage:Download}, executor never called */ }
```
O pipe e o `runas` reais não ganham teste automatizado; validar manualmente na Task 12.

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: elevated helper and install scheduler`

---

### Task 11: Comando `ulpio install` e saída no terminal

**Files:**
- Create: `src/cli.rs`, `src/commands/mod.rs`, `src/commands/install.rs`, `src/ui.rs`
- Modify: `src/main.rs`
- Test: `tests/install_cmd.rs`

**Interfaces:**
- Consumes: todas as tasks anteriores.
- Produces:
  - CLI (clap): `ulpio install <PKGS>... [-y|--yes] [--ignore-hash <IDS>...] [--dry-run]`. `--ignore-hash` sem valor vale para todos os pacotes citados no comando. Subcomando oculto `__elevated --pipe <NOME>`. `ulpio` sem argumentos imprime "update chega no próximo plano" e sai com 0 (o P2 substitui).
  - `pub async fn install(paths: &Paths, args: InstallArgs, chooser: &dyn Chooser, ui: &dyn Ui) -> Result<i32 /*exit code*/>`
- **Fluxo:**
  1. `ensure_index`.
  2. `resolve_all` + `settle`.
  3. Pacotes que já estão no `PackageDb` são pulados com "já gerenciado pelo Ulpio — use `ulpio update`".
  4. Buscar os manifests em paralelo, depois `select_installer` e `build_job`. Uma falha aqui afeta só aquele pacote.
  5. Mostrar o plano (tabela `entrada → ID (versão) [user/admin]` e a linha `:: N pacotes, M exigem admin (1 UAC)`) e pedir confirmação `[S/n]` (pulada com `-y`). Com `--dry-run`, termina aqui com 0.
  6. Chamar `start_elevated` se necessário, depois `spawn_downloads` e `scheduler::run`.
  7. Gravar no `PackageDb` cada `Installed` (`auto_pinned` e `pinned` vêm de `job.auto_pin`; `alias` é a entrada do usuário, se diferente do ID) e salvar. Se um portable foi instalado, chamar `ensure_user_path_contains(bin_dir)`.
  8. Resumo: `:: Pronto: X instalados, Y falhas, Z pulados (tempo)`. Uma linha por falha com etapa e motivo; para `HashMismatch`, sugerir `ulpio install <id> --ignore-hash`. Notas "(auto-pin)", "reinicialização necessária" e "hash ignorado" ao lado dos pacotes afetados.
  9. Exit code 1 se houve falha; senão 0.
- `Ui` concentra toda a saída (indicatif `MultiProgress`: uma barra agregada de download em bytes e MB/s, e uma linha "Instalando k/N: nome"). Os testes usam um `Ui` que grava em memória.

- [ ] **Step 1: Testes** (wiremock para CDN e instaladores; `ULPIO_HOME`/`ULPIO_CDN` temporários; o "instalador" é um zip com um portable, para não precisar de admin)

```rust
#[tokio::test] async fn installs_portable_and_records_without_version() { /* exit 0; packages.toml has id; no "version" */ }
#[tokio::test] async fn not_found_does_not_block_others() { /* ["tool","naoexiste"] → exit 1, tool installed, summary lists naoexiste "não encontrado" */ }
#[tokio::test] async fn already_managed_is_skipped() { /* pre-seeded PackageDb → skipped, no download request */ }
#[tokio::test] async fn hash_mismatch_suggests_flag_and_exit_1() { /* summary contains "--ignore-hash" */ }
#[tokio::test] async fn dry_run_downloads_nothing() { /* mock expects 0 installer requests */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar `cargo test`** (suíte inteira). Esperado: PASS.
- [ ] **Step 5: Commit** `feat: ulpio install command`

---

### Task 12: Validação real (manual, Windows Sandbox)

**Files:**
- Create: `docs/acceptance/p1-install.md` (checklist + resultados)

- [ ] **Step 1: Habilitar o Windows Sandbox, se preciso (perguntar ao usuário; exige reiniciar):** `Enable-WindowsOptionalFeature -Online -FeatureName Containers-DisposableClientVM`
- [ ] **Step 2:** `cargo build --release`; copiar `target\release\ulpio.exe` para o Sandbox via pasta mapeada (`.wsb` com `MappedFolder`).
- [ ] **Step 3: Rodar no Sandbox:** `ulpio install discord git vscode golang sqlite zen-browser claude-desktop claude-code steam`. Na primeira vez, escolher no menu os itens ambíguos (`golang`, `claude-desktop`).
- [ ] **Step 4: Verificar e registrar no checklist:**
  - apareceu **exatamente 1** prompt UAC;
  - o resumo lista os 9 como instalados (falha só por hash desatualizado é aceitável, desde que passe ao repetir com `--ignore-hash`);
  - `sqlite3` e `claude` funcionam num terminal novo (PATH e hardlinks);
  - `packages.toml` não tem versões, e Discord, Steam, Claude, Claude Code e Zen estão com `auto_pinned = true`;
  - recusar o UAC numa segunda rodada (pacote novo e elevado) faz só os elevados falharem;
  - tempo total comparado com `winget install` sequencial dos mesmos 9 (anotar os dois tempos).
- [ ] **Step 5: Commit** `docs: P1 acceptance results`
