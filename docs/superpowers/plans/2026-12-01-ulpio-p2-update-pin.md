# Ulpio — Plano 2: versões instaladas, `update`, `pin`, `list`/`info`, `config`

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `ulpio` (sozinho) e `ulpio update [pkgs...]` atualizam o que está desatualizado, lendo a versão real do registro do Windows, pulando pins e apps em uso, com no máximo um UAC; mais `pin`/`unpin`, `list`, `info` e `config`, além das duas pendências do P1.

**Architecture:** O inventário vem das chaves `Uninstall` do registro (HKLM 64/32 e HKCU). Cada entrada é casada com o catálogo pelas tabelas `productcodes2`, `norm_names2` e `norm_publishers2` do `index.db`, ou pela marca `UlpioPackageId` que o próprio Ulpio grava para os apps portáteis. O `update` monta `InstallJob`s com o mesmo seletor do P1, restrito ao escopo da instalação existente, e os executa pelo mesmo pipeline do `install` (downloads paralelos, scheduler, helper elevado), que é extraído para `src/commands/pipeline.rs`.

**Tech Stack:** a do P1 (Rust stable MSVC, tokio, reqwest, rusqlite, winreg, windows, clap, indicatif, dialoguer, toml). Novas features do crate `windows`: nenhuma (ToolHelp, Threading e Registry já estão no `Cargo.toml`).

**Spec:** `docs/superpowers/specs/2026-11-30-ulpio-design.md` (seções 3.6, 4, 6.6, 6.7 e 6.10). Plano anterior: `docs/superpowers/plans/2026-11-30-ulpio-p1-install.md`. Aceite do P1: `docs/acceptance/p1-install.md`.

**Fora deste plano:** `remove`, `search`, `export`/`restore` e lista sincronizada (P3); fallback COM, MSIX, auto-update do Ulpio e bootstrap (P4). Pacotes MSIX não aparecem no inventário do P2.

## Dados verificados (2026-12-01, `index.db` real)

- `productcodes2(productcode TEXT, package INT64)` guarda, **em minúsculas**, tanto GUIDs de MSI (`{9febb373-…}` → GoLang.Go) quanto **nomes de subchave do Uninstall** (`discord`, `zen browser`, `anthropicclaude`). Um código pode apontar para mais de um pacote (`discord` → `Discord.Discord` e `Discord.Discord.arm64`).
- `norm_names2(norm_name, package)` e `norm_publishers2(norm_publisher, package)`: minúsculas, sem espaços nem pontuação, sem sufixo jurídico (`git`/`thegitdevelopmentcommunity`, `steam`/`valve`, `zenbrowser`, `goprogramminglanguage`).
- Registro real do host: Git → chave `Git_is1`, `DisplayName=Git`, `Publisher=The Git Development Community`, sem productcode no índice (casa por nome+publisher). Steam → chave `Steam`, `InstallLocation` vazio, `DisplayIcon` aponta para o `steam.exe`. Zen → `DisplayName=Zen Browser (x64 en-US)`.
- `packages.arp_min_version`/`arp_max_version` vêm vazios na maioria dos pacotes: **não usar**.
- Apps portáteis instalados pelo Ulpio (jq, sqlite, claude-code) não têm entrada no registro hoje.

## Global Constraints

- Tudo do P1 continua valendo (exe único, dados em `%LOCALAPPDATA%\ulpio\` ou `ULPIO_HOME`, downloads 6, fila geral 3, fila MSI 1, hash divergente nunca executa, exit 0/1, mensagens em português, identificadores em inglês).
- **No máximo um prompt UAC por operação**; se o processo já está elevado, **nenhum** (e o plano não mostra "(1 UAC)").
- `packages.toml` **não guarda versões**. A versão instalada vem **sempre** do registro, a cada `update`/`list`/`info`.
- Escopo padrão do update: **só os pacotes do Ulpio** (`update_scope = "ulpio"`). Na primeira execução do `update` num terminal, pergunta uma vez, com padrão **não**: `Incluir todos os programas do PC nas atualizações em massa? [s/N]`. A resposta vai para `config.toml`.
- Pacote com `pinned = true` **nunca** é atualizado, nem quando citado explicitamente: aparece como `= <id>: fixado (ulpio unpin <id> para liberar)`.
- No escopo "all", apps fora do `packages.toml` que estão em `KNOWN_SELF_UPDATING` ou têm `RequireExplicitUpgrade` são pulados como `se atualiza sozinho`.
- App em execução não é atualizado: `= <id>: em uso`.
- O update mantém o escopo da instalação existente (HKCU → instalador `user` ou sem escopo; HKLM → `machine` ou sem escopo). Nunca instala no escopo oposto.
- `packages.toml` é gravado **a cada pacote concluído**, não só no fim.
- Todo método novo em `SystemOps` exige atualizar o `FakeSys` dos testes na mesma task (em `tests/install_cmd.rs`, e a partir da Task 9 em `tests/common/fake.rs`), para tudo continuar compilando.

## Review Focus

1. **Uma entrada do registro casa com mais de um pacote** (`discord` → `Discord.Discord` e `Discord.Discord.arm64`): ao detectar um pacote gerenciado, a entrada conta para ele; no escopo "all", uma entrada ambígua é ignorada (não atualiza nada por chute). → teste na Task 5.
2. **Versão do registro em formato diferente da do catálogo** (`1.0.9271.0` × `1.0.9271`, ou `DisplayVersion` declarada no manifest): não pode virar "update disponível" eterno. Zeros à direita são ignorados e um `AppsAndFeaturesEntries.DisplayVersion` igual à versão instalada conta como atualizado. → testes nas Tasks 1 e 9.
3. **Mesmo app instalado duas vezes** (x86 + x64, ou HKCU + HKLM): vale a entrada de maior versão, e o escopo dela decide o instalador. → teste na Task 5.
4. **Diretório genérico na detecção de "em uso"** (`InstallLocation = C:\Program Files\` ou `DisplayIcon` em `C:\Windows\System32`): não pode marcar tudo como em uso. → teste na Task 7.
5. **Versão não comparável ou ausente** (catálogo `latest`/`Unknown`, registro sem `DisplayVersion`): o pacote é pulado com motivo, nunca reinstalado em loop. → teste na Task 9.

---

### Task 1: Comparação de versões

**Files:**
- Create: `src/version.rs` (e `pub mod version;` em `src/lib.rs`)
- Test: `tests/version.rs`

**Interfaces:**
- Produces:
  - `pub fn compare(a: &str, b: &str) -> std::cmp::Ordering`
  - `pub fn is_comparable(v: &str) -> bool`: `true` se, depois de tirar espaços e um `v`/`V` inicial, o primeiro caractere é dígito.
- Regras (compatíveis com o winget): tira um `v`/`V` inicial; divide em `.`; cada parte é `(inteiro do prefixo numérico, resto)`; compara inteiro e depois o resto sem diferenciar maiúsculas. Com inteiros iguais, parte **sem** resto > parte **com** resto (`1.0` > `1.0b`). Partes ausentes valem `(0, "")`, então zeros à direita não importam.

- [ ] **Step 1: Testes**

```rust
#[test] fn numeric_not_lexicographic() { assert_eq!(compare("1.10", "1.9"), Greater); }
#[test] fn trailing_zeros_ignored() { assert_eq!(compare("1.0.9271.0", "1.0.9271"), Equal); }
#[test] fn leading_v_ignored() { assert_eq!(compare("v2.56.1", "2.56.1"), Equal); }
#[test] fn suffix_is_prerelease() { assert_eq!(compare("1.25", "1.25b"), Greater); assert_eq!(compare("1.25b", "1.26b"), Less); }
#[test] fn suffix_case_insensitive() { assert_eq!(compare("2.56.1.Windows.1", "2.56.1.windows.1"), Equal); }
#[test] fn comparable() { assert!(is_comparable("v1.2")); assert!(!is_comparable("latest")); assert!(!is_comparable("Unknown")); assert!(!is_comparable("")); }
```

- [ ] **Step 2: Rodar** `cargo test --test version`. Esperado: FAIL (módulo inexistente).
- [ ] **Step 3: Implementar** em `src/version.rs`.
- [ ] **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: winget-compatible version comparison`

---

### Task 2: Pipeline compartilhado, estado gravado a cada pacote e processo já elevado (pendências do P1)

**Files:**
- Create: `src/commands/pipeline.rs`
- Modify: `src/commands/install.rs` (passa a usar o pipeline), `src/commands/mod.rs`
- Test: `tests/install_cmd.rs` (os testes atuais continuam passando sem mudar as asserções), `tests/pipeline.rs`

**Interfaces:**
- Consumes: `InstallJob`, `scheduler::run`, `spawn_downloads`, `LocalExecutor`, `SystemOps`, `Ui`.
- Produces (em `pipeline.rs`):
  - `pub struct Planned { pub input: String, pub job: InstallJob, pub line: String }`: `line` é a linha do plano, já formatada pelo comando.
  - `#[derive(Default)] pub struct Problems { pub failures: Vec<(String, String, Option<String>)>, pub skipped: Vec<String> }`: `(nome, motivo, dica)` e `"<id>: <motivo>"`.
  - `pub struct RunOptions { pub yes: bool, pub dry_run: bool, pub ignore_hash: HashSet<String>, pub done_verb: &'static str }`: `done_verb` é `"instalados"` ou `"atualizados"`.
  - `pub trait OnInstalled: Send + Sync { fn installed(&self, p: &Planned, reboot: bool) -> anyhow::Result<()>; }`: chamado **assim que** cada job termina com sucesso (via `ProgressSink::install_finished`), não no fim. Um erro vira linha de falha `("packages.toml", motivo, None)`.
  - `pub async fn execute(paths: &Paths, client: &reqwest::Client, planned: Vec<Planned>, problems: Problems, opts: RunOptions, ui: &dyn Ui, sys: &dyn SystemOps, hook: &dyn OnInstalled, started: Instant) -> Result<i32>`: imprime as linhas do plano, os problemas e `:: N pacotes, K exigem admin (1 UAC)` (sem o sufixo se `K == 0` **ou** `sys.is_elevated()`), confirma, executa, imprime o resumo `:: Pronto: X <done_verb>, Y falhas, Z pulados (T s)` e devolve o exit code. É o corpo atual do `install` a partir da montagem do plano, movido sem mudar mensagens.
  - `SystemOps` (em `install.rs`) ganha `fn is_elevated(&self) -> bool`. `RealSystem` lê `TokenElevation` do token do processo (`OpenProcessToken` + `GetTokenInformation`). Com `true`, os jobs elevados usam o `LocalExecutor` e `start_elevated` não é chamado.
  - `install` passa a usar um `OnInstalled` que faz `upsert` + `save` do `PackageDb` (guardado num `Mutex`) a cada chamada.

- [ ] **Step 1: Testes**

```rust
// tests/install_cmd.rs (FakeSys ganha o campo `elevated: bool`, `is_elevated()` devolve ele e `start_elevated` conta chamadas)
#[tokio::test] async fn already_elevated_runs_elevated_jobs_locally_without_uac_note() {
    /* FakeSys{elevated:true}; instala GoLang.Go (Kind::Elevated)
       → start_elevated chamado 0 vezes; texto não contém "UAC"; packages.toml contém GoLang.Go */
}
#[tokio::test] async fn each_installed_package_is_saved_before_the_run_ends() {
    /* SQLite (portátil, local) + GoLang.Go (elevado). O executor elevado do FakeSys, ao executar GoLang.Go,
       espera até 2 s que packages.toml contenha "SQLite.SQLite" e falha se não contiver.
       → GoLang.Go instalado; código 0 */
}
```

- [ ] **Step 2: Rodar** `cargo test --test install_cmd`. Esperado: os 2 novos falham (FAIL); os antigos passam.
- [ ] **Step 3: Implementar** `pipeline.rs`, mover o corpo do `install` e acrescentar `is_elevated`.
- [ ] **Step 4: Rodar** `cargo test`. Esperado: tudo PASS.
- [ ] **Step 5: Commit** `refactor: shared install pipeline; save state per package; skip UAC when elevated`

---

### Task 3: Entrada no registro para apps portáteis

**Files:**
- Create: `src/exec/arp.rs`
- Modify: `src/exec/mod.rs`, `src/commands/install.rs` (`SystemOps`), `src/commands/pipeline.rs`
- Test: `tests/arp.rs`, `tests/install_cmd.rs`

**Interfaces:**
- Produces:
  - `pub const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";`
  - `pub struct PortableArp { pub id: String, pub name: String, pub version: String, pub install_dir: PathBuf, pub ulpio_exe: PathBuf }`
  - `pub fn write_portable_entry(base: &winreg::RegKey, rec: &PortableArp) -> Result<()>`: cria a subchave `Ulpio_<id>` sob `base` com `DisplayName=<name>`, `DisplayVersion=<version>`, `Publisher=Ulpio`, `InstallLocation=<install_dir>`, `UninstallString="<ulpio_exe>" remove <id>`, `NoModify=1`, `NoRepair=1` (DWORD) e `UlpioPackageId=<id>`. Se a chave existir, sobrescreve os valores.
  - `SystemOps::register_portable(&self, rec: &PortableArp) -> Result<()>`. `RealSystem` abre `HKCU\<UNINSTALL_KEY>`.
  - O pipeline chama `register_portable` para todo job `JobAction::Portable` instalado com sucesso, antes do hook. `name` é o `CatalogPackage::name`, então `Planned` ganha `pub name: String`. Uma falha aqui vira aviso (`aviso: não foi possível registrar <id> no Windows: …`) e não falha o pacote.

- [ ] **Step 1: Testes**

```rust
// tests/arp.rs: base = HKCU\Software\ulpio-tests\<uuid>, apagada no fim do teste
#[test] fn writes_entry_with_package_marker() {
    /* write_portable_entry(base, jq 1.8.2) → subchave "Ulpio_jqlang.jq" com DisplayVersion "1.8.2",
       UlpioPackageId "jqlang.jq", NoModify 1u32 e UninstallString terminando em "remove jqlang.jq" */
}
#[test] fn rewrite_updates_version() { /* grava 1.7.1 e depois 1.8.2 → DisplayVersion "1.8.2" */ }
// tests/install_cmd.rs
#[tokio::test] async fn portable_install_registers_in_windows() { /* FakeSys registra as chamadas → 1 PortableArp com id SQLite.SQLite e version "3.45.0" */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: register portable apps in Apps & Features`

---

### Task 4: Inventário do registro e normalização de nomes

**Files:**
- Create: `src/installed.rs`
- Test: `tests/installed.rs`

**Interfaces:**
- Consumes: `manifest::Scope`.
- Produces:
  - `pub struct ArpEntry { pub key_name: String, pub display_name: String, pub display_version: Option<String>, pub publisher: Option<String>, pub install_location: Option<PathBuf>, pub display_icon: Option<PathBuf>, pub scope: Scope, pub ulpio_id: Option<String> }`
  - `pub fn read_entries(base: &winreg::RegKey, scope: Scope) -> Vec<ArpEntry>`: lê as subchaves de `base`, ignorando as que não têm `DisplayName` ou têm `SystemComponent = 1` ou `ParentKeyName`. Strings vazias viram `None`. `display_icon` sem aspas e sem o sufixo `,<n>`. Uma subchave ilegível é pulada.
  - `pub fn read_all() -> Vec<ArpEntry>`: `HKLM\…\Uninstall` (vista 64 bits, `KEY_WOW64_64KEY`) e `HKLM\…\Uninstall` (vista 32 bits, `KEY_WOW64_32KEY`) como `Machine`, mais `HKCU\…\Uninstall` como `User`.
  - `pub fn normalize_name(s: &str) -> String` e `pub fn normalize_publisher(s: &str) -> String`: minúsculas; removem trechos entre parênteses que contenham só arquitetura ou locale (`x64`, `x86`, `amd64`, `arm64`, `64-bit`, `32-bit`, `en-US`…); removem tokens de versão (tokens com dígito e `.`, opcionalmente com prefixo de letras, como `go1.27.4` ou `v2.1`) e tokens de arquitetura soltos. `normalize_publisher` também tira os sufixos jurídicos `inc`, `corporation`, `corp`, `llc`, `ltd`, `limited`, `gmbh`, `co`, `company`, `sa`, `srl`. No fim, mantêm só letras e dígitos.

- [ ] **Step 1: Testes**

```rust
#[test] fn names() {
    assert_eq!(normalize_name("Zen Browser (x64 en-US)"), "zenbrowser");
    assert_eq!(normalize_name("Go Programming Language amd64 go1.27.4"), "goprogramminglanguage");
    assert_eq!(normalize_name("Git"), "git");
}
#[test] fn publishers() {
    assert_eq!(normalize_publisher("Valve Corporation"), "valve");
    assert_eq!(normalize_publisher("Discord Inc."), "discord");
    assert_eq!(normalize_publisher("The Git Development Community"), "thegitdevelopmentcommunity");
}
// base = HKCU\Software\ulpio-tests\<uuid>
#[test] fn reads_and_filters_entries() {
    /* subchaves: "Git_is1" (DisplayName Git, DisplayVersion 2.56.1, DisplayIcon "\"C:\\Program Files\\Git\\git-bash.exe\",0"),
       "Hidden" (SystemComponent 1), "Patch" (ParentKeyName x), "NoName" (só DisplayVersion)
       → 1 entrada; display_icon == C:\Program Files\Git\git-bash.exe; scope == User */
}
#[test] fn reads_ulpio_marker() { /* entrada gravada por write_portable_entry → ulpio_id == Some("jqlang.jq") */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: read installed apps from the Uninstall registry keys`

---

### Task 5: Casamento registro → catálogo

**Files:**
- Modify: `src/catalog/index.rs`, `tests/common/mod.rs` (fixture ganha `productcodes2`, `norm_names2`, `norm_publishers2`)
- Create: `src/detect.rs`
- Test: `tests/detect.rs`

**Interfaces:**
- Consumes: `Catalog`, `ArpEntry`, `normalize_name`, `normalize_publisher`, `version::compare`.
- Produces:
  - `Catalog::ids_by_product_code(&self, code: &str) -> Result<Vec<String>>`: compara em minúsculas.
  - `Catalog::ids_by_name_publisher(&self, norm_name: &str, norm_publisher: &str) -> Result<Vec<String>>`: pacotes presentes nas duas tabelas.
  - `pub fn candidates(cat: &Catalog, e: &ArpEntry) -> Result<Vec<String>>`: em ordem, (1) `ulpio_id`, (2) `ids_by_product_code(key_name)`, (3) `ids_by_name_publisher` (só se houver publisher). Para no primeiro passo que devolver algo.
  - `pub struct Detected { pub id: String, pub version: Option<String>, pub entry: ArpEntry }`
  - `pub fn detect_ids(cat: &Catalog, entries: &[ArpEntry], ids: &[String]) -> Result<HashMap<String /*id minúsculo*/, Detected>>`: uma entrada conta para cada id pedido que esteja entre os seus candidatos. Havendo várias entradas para o mesmo id, fica a de maior `display_version` (`None` perde).
  - `pub fn detect_all(cat: &Catalog, entries: &[ArpEntry]) -> Result<HashMap<String, Detected>>`: só entradas com **exatamente um** candidato. Mesma regra de maior versão.
- Fixture: `productcodes2` com `('discord',1)`, `('discord',9)` (novo pacote 9 `Discord.Discord.arm64`) e `('{9febb373-7c3f-4693-a296-bebb83edf4a4}',4)`; `norm_names2`/`norm_publishers2` com `('visualstudiocode',8)`/`('microsoft',8)`.

- [ ] **Step 1: Testes**

```rust
#[test] fn product_code_guid_case_insensitive() { /* key_name "{9FEBB373-7C3F-4693-A296-BEBB83EDF4A4}" → candidates == ["GoLang.Go"] */ }
#[test] fn name_and_publisher() { /* "Microsoft Visual Studio Code (User)"/"Microsoft Corporation" → ["Microsoft.VisualStudioCode"] */ }
#[test] fn ulpio_marker_wins() { /* ulpio_id Some("SQLite.SQLite") → ["SQLite.SQLite"] */ }
#[test] fn ambiguous_entry_counts_for_managed_id() { /* key "Discord" → detect_ids(["Discord.Discord"]) contém discord.discord */ }
#[test] fn ambiguous_entry_ignored_in_all_scope() { /* key "Discord" → detect_all não contém nenhum Discord */ }
#[test] fn highest_version_wins() { /* duas entradas Go (1.22.0 HKLM, 1.27.4 HKCU) → version "1.27.4", entry.scope == User */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: match installed apps to catalog packages`

---

### Task 6: Versões ARP do manifest e seleção por escopo

**Files:**
- Modify: `src/catalog/manifest.rs`, `src/select.rs`, `src/commands/install.rs` (chamada passa `None`)
- Test: `tests/manifest.rs`, `tests/select.rs`

**Interfaces:**
- Produces:
  - `Manifest::arp_display_versions(&self) -> Vec<String>`: todos os `AppsAndFeaturesEntries[].DisplayVersion` não vazios, da raiz e de cada instalador.
  - `select_installer(m: &Manifest, host: Arch, want: Option<Scope>) -> Result<EffectiveInstaller, SelectError>`. Com `Some(s)`, descarta instaladores com escopo declarado oposto e ordena `s` > não declarado. Sem nenhum restante: `SelectError::NoInstallerForScope(String /*"user"|"machine"*/)`, com a mensagem `nenhum instalador para o escopo <x>`. `None` mantém o comportamento do P1.

- [ ] **Step 1: Testes**

```rust
#[test] fn arp_versions_from_root_and_installers() { /* manifest sintético com DisplayVersion "1.0.9271.0" no instalador → vec!["1.0.9271.0"] */ }
#[test] fn machine_scope_keeps_machine_installer() { /* manifest com user+machine → want Some(Machine) → scope Some(Machine) */ }
#[test] fn user_only_manifest_cannot_update_machine_install() { /* só user → want Some(Machine) → Err(NoInstallerForScope("machine")) */ }
#[test] fn unscoped_installer_fits_any_scope() { /* Discord (sem Scope) → want Some(User) → Ok */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: ARP display versions and scope-constrained installer selection`

---

### Task 7: Detecção de "em uso"

**Files:**
- Create: `src/inuse.rs`
- Modify: `src/commands/install.rs` (`SystemOps`)
- Test: `tests/inuse.rs`

**Interfaces:**
- Consumes: `ArpEntry`, `Paths::apps_dir`.
- Produces:
  - `pub fn app_dir(e: &ArpEntry) -> Option<PathBuf>`: `install_location`; senão, o diretório pai de `display_icon`. Devolve `None` se o diretório for genérico: uma raiz de unidade, `%ProgramFiles%`, `%ProgramFiles(x86)%`, `%LOCALAPPDATA%`, `%LOCALAPPDATA%\Programs`, `%APPDATA%`, `%windir%` ou qualquer coisa abaixo de `%windir%`. A comparação ignora maiúsculas e a barra final.
  - `pub fn is_in_use(dir: &Path, running: &[PathBuf]) -> bool`: algum executável está dentro de `dir`, respeitando o limite de componente (`C:\App` não contém `C:\App2\x.exe`).
  - `SystemOps::running_executables(&self) -> Vec<PathBuf>`. `RealSystem` usa `CreateToolhelp32Snapshot` + `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW` e pula processos que não puder abrir.

- [ ] **Step 1: Testes**

```rust
#[test] fn component_boundary() { assert!(is_in_use(Path::new(r"C:\Apps\Foo"), &[r"C:\apps\foo\bin\foo.exe".into()])); assert!(!is_in_use(Path::new(r"C:\Apps\Foo"), &[r"C:\Apps\Foo2\x.exe".into()])); }
#[test] fn icon_parent_used_when_no_location() { /* display_icon C:\Program Files (x86)\Steam\steam.exe → app_dir == C:\Program Files (x86)\Steam */ }
#[test] fn generic_dirs_are_ignored() { /* install_location "C:\Program Files\" → None; display_icon C:\Windows\System32\msiexec.exe → None; "D:\" → None */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: detect apps running from their install directory`

---

### Task 8: `config.toml` e `ulpio config`

**Files:**
- Create: `src/config.rs`, `src/commands/config.rs`
- Modify: `src/paths.rs` (`config_file()` → `<root>\config.toml`), `src/cli.rs`, `src/main.rs`, `src/state.rs` (expor `atomic_write`/`read_optional` como `pub(crate)`)
- Test: `tests/config.rs`

**Interfaces:**
- Produces:
  - `#[derive(Serialize, Deserialize, Default, …)] pub struct Config { #[serde(default)] pub update_scope: UpdateScope, #[serde(default)] pub first_run_asked: bool }`
  - `#[serde(rename_all = "lowercase")] pub enum UpdateScope { #[default] Ulpio, All }`
  - `Config::load(path) -> Result<Config>` (arquivo ausente → `Default`; corrompido → erro com o caminho) e `Config::save(&self, path) -> Result<()>` (atômico).
  - CLI: `ulpio config` lista `update-scope = ulpio|all`; `ulpio config update-scope <ulpio|all>` grava e marca `first_run_asked = true`. Chave ou valor desconhecido → `erro: chave desconhecida: <k>` / `erro: valor inválido para update-scope: <v> (use ulpio ou all)`, exit 1.
  - `pub fn run_config(paths: &Paths, key: Option<String>, value: Option<String>, ui: &dyn Ui) -> Result<i32>`

- [ ] **Step 1: Testes**

```rust
#[test] fn missing_file_is_default() { /* update_scope Ulpio, first_run_asked false */ }
#[test] fn roundtrip() { /* All + asked → save → load igual; arquivo contém `update_scope = "all"` */ }
#[test] fn set_scope_marks_asked() { /* run_config(Some("update-scope"), Some("all")) → 0; load → All, first_run_asked true */ }
#[test] fn invalid_value_fails() { /* Some("update-scope"), Some("tudo") → 1; arquivo não criado */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: config file and ulpio config`

---

### Task 9: `ulpio update` (e `ulpio` sem argumentos)

**Files:**
- Create: `src/commands/update.rs`
- Modify: `src/cli.rs`, `src/main.rs` (`None` → update com os argumentos padrão), `src/ui.rs` (`Ui::confirm_default_no`), `src/commands/install.rs` (`SystemOps::installed_apps`)
- Test: `tests/update_cmd.rs` (reaproveita `mount`/`env` do `install_cmd`, movidos para `tests/common/fake.rs`)

**Interfaces:**
- Consumes: `pipeline::execute`, `detect_ids`/`detect_all`, `version::{compare, is_comparable}`, `Manifest::arp_display_versions`, `select_installer(.., Some(scope))`, `build_job`, `inuse::{app_dir, is_in_use}`, `Config`, `PackageDb`, `KNOWN_SELF_UPDATING`.
- Produces:
  - `pub struct UpdateArgs { pub pkgs: Vec<String>, pub yes: bool, pub dry_run: bool, pub ignore_hash: Option<Vec<String>> }` (clap, mesmas flags do install; `pkgs` opcional).
  - `SystemOps::installed_apps(&self) -> Vec<ArpEntry>` (`RealSystem` → `installed::read_all()`).
  - `Ui::confirm_default_no(&self, prompt: &str) -> bool`: só "s"/"sim"/"y" confirma; vazio ou EOF é não.
  - `pub async fn update(paths, src, args: UpdateArgs, chooser: &dyn Chooser, ui: &dyn Ui, sys: &dyn SystemOps) -> Result<i32>`
- Fluxo:
  1. `ensure_index`. Carrega `Config` e `PackageDb`. Se `!first_run_asked && !args.yes && args.pkgs.is_empty()` e o stdin é terminal: pergunta `Incluir todos os programas do PC nas atualizações em massa? [s/N]`, grava a resposta e `first_run_asked = true`.
  2. Alvos: com `pkgs`, resolve cada nome (alias do `packages.toml` → `resolve_all`/`settle`), gerenciado ou não. Sem `pkgs`: os ids do `packages.toml`; no escopo `All`, também os de `detect_all`.
  3. Por alvo, nesta ordem (as checagens baratas vêm antes, e o manifest só é buscado para quem parece desatualizado): pinado → `= <id>: fixado (ulpio unpin <id> para liberar)`; não gerenciado e em `KNOWN_SELF_UPDATING` → `= <id>: se atualiza sozinho`; não detectado → falha `não está instalado (use ulpio install)` se foi citado, ou `= <id>: não encontrado no sistema` se veio do `packages.toml`; versão ausente ou não comparável (instalada ou do catálogo) → `= <id>: versão não comparável (<instalada> / <catálogo>)`; `compare(instalada, latest) != Less` → atualizado (não listado); manifest do latest com `arp_display_versions` contendo uma versão `Equal` à instalada → atualizado; não gerenciado e instalador escolhido com `require_explicit_upgrade` → `= <id>: se atualiza sozinho`; `app_dir` + `is_in_use` → `= <id>: em uso`; senão, job com `select_installer(m, host_arch(), Some(entry.scope))`.
  4. Linha do plano: `  <id>  <instalada> → <nova> [user|admin]`. Sem jobs e sem falhas: imprime `:: Nada para atualizar` mais os pulados e sai com 0, **sem** confirmação.
  5. `pipeline::execute` com `done_verb = "atualizados"`. O hook não altera o `packages.toml` (não adiciona pacotes não gerenciados nem mexe em pins).

- [ ] **Step 1: Testes** (o FakeSys devolve entradas de registro fixas; a versão do catálogo vem do fixture)

```rust
#[tokio::test] async fn outdated_managed_package_is_updated() { /* SQLite gerenciado, registro 3.40.0 (User), catálogo 3.45.0 → plano contém "3.40.0 → 3.45.0"; instalado; exit 0 */ }
#[tokio::test] async fn up_to_date_says_nothing_to_update_without_prompt() { /* registro == catálogo → "Nada para atualizar"; prompts == 0; nenhum download */ }
#[tokio::test] async fn pinned_is_skipped_even_when_named() { /* Discord pinned, `update discord` → "fixado"; nenhum download */ }
#[tokio::test] async fn running_app_is_skipped() { /* install_location C:\Apps\Go; running [C:\Apps\Go\bin\go.exe] → "em uso" */ }
#[tokio::test] async fn manifest_arp_version_counts_as_current() { /* catálogo "2025.1", registro "25.1.0", manifest do 2025.1 com AppsAndFeaturesEntries DisplayVersion "25.1.0" → "Nada para atualizar"; nenhum download do instalador */ }
#[tokio::test] async fn non_comparable_version_is_skipped() { /* registro sem DisplayVersion → "versão não comparável"; nenhum download */ }
#[tokio::test] async fn unmanaged_ignored_by_default_scope() { /* Go no registro e fora do packages.toml; config padrão → nada para atualizar */ }
#[tokio::test] async fn all_scope_updates_unmanaged_but_not_self_updating() { /* config All; Go desatualizado e Discord desatualizado fora do packages.toml → só Go no plano; Discord "se atualiza sozinho"; packages.toml continua sem Go */ }
#[tokio::test] async fn machine_install_uses_machine_scope() { /* entrada Go com scope Machine → job.elevated */ }
#[tokio::test] async fn first_run_question_not_asked_with_yes() { /* -y → config.first_run_asked continua false */ }
```

- [ ] **Step 2: Rodar** `cargo test --test update_cmd`. Esperado: FAIL.
- [ ] **Step 3: Implementar** `update.rs`, CLI (`Update(UpdateArgs)`) e `main` (`None` → `update` com `UpdateArgs { pkgs: vec![], yes: false, dry_run: false, ignore_hash: None }`).
- [ ] **Step 4: Rodar** `cargo test`. Esperado: PASS.
- [ ] **Step 5: Commit** `feat: ulpio update`

---

### Task 10: `ulpio pin` / `ulpio unpin`

**Files:**
- Create: `src/commands/pin.rs`
- Modify: `src/cli.rs`, `src/main.rs`
- Test: `tests/pin_cmd.rs`

**Interfaces:**
- Produces: `pub fn pin(paths: &Paths, names: &[String], on: bool, ui: &dyn Ui) -> Result<i32>`. Cada nome casa com um pacote gerenciado por id (sem diferenciar maiúsculas) ou por `alias`. Pin: `pinned = true`. Unpin: `pinned = false` e `auto_pinned = false`. Saídas: `  * <id>: fixado`, `  * <id>: liberado para atualizar`, `  * <id>: já estava fixado`/`liberado`. Nome não gerenciado: `  ! <nome>: não é gerenciado pelo Ulpio`, exit 1, sem impedir os outros. Grava uma vez, no fim, se algo mudou.

- [ ] **Step 1: Testes**

```rust
#[test] fn pin_by_alias() { /* alias "sqlite" → SQLite pinned; exit 0 */ }
#[test] fn unpin_clears_auto_pin() { /* Discord auto_pinned → unpin → pinned=false, auto_pinned=false */ }
#[test] fn unknown_name_fails_but_others_apply() { /* ["naoexiste","sqlite"] → exit 1; SQLite pinned */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: ulpio pin and unpin`

---

### Task 11: `ulpio list` e `ulpio info`

**Files:**
- Create: `src/commands/list.rs`, `src/commands/info.rs`
- Modify: `src/cli.rs`, `src/main.rs`
- Test: `tests/list_cmd.rs`

**Interfaces:**
- Consumes: `PackageDb`, `Catalog`, `detect_ids`, `version::compare`, `SystemOps::installed_apps`, `ensure_index`.
- Produces:
  - `pub async fn list(paths, src, ui, sys) -> Result<i32>`: uma linha por pacote gerenciado, ordenada por id: `<id>  <instalada|não encontrado>  [→ <latest>]  [fixado]`. O `→ <latest>` só aparece quando `compare(instalada, latest) == Less` (sem buscar manifest, para ser rápido). Lista vazia: `Nenhum pacote gerenciado pelo Ulpio.`
  - `pub async fn info(paths, src, name: &str, chooser, ui, sys) -> Result<i32>`: resolve como o install e imprime `ID`, `Nome`, `Versão instalada` (ou `não instalado`), `Versão disponível`, `Fonte: winget`, `Gerenciado: sim|não`, `Fixado: sim (auto)|sim|não`.

- [ ] **Step 1: Testes**

```rust
#[tokio::test] async fn list_shows_real_versions_and_pins() { /* SQLite (3.40.0 no registro) e Discord (pinned, ausente do registro) → "SQLite.SQLite  3.40.0  → 3.45.0" e "Discord.Discord  não encontrado  fixado" */ }
#[tokio::test] async fn info_unmanaged_installed() { /* Go no registro, fora do packages.toml → "Gerenciado: não", "Versão instalada: 1.22.0" */ }
```

- [ ] **Step 2: Rodar.** Esperado: FAIL. **Step 3: Implementar.** **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: ulpio list and info`

---

### Task 12: Validação real (manual)

**Files:**
- Modify: `tools/sandbox/` (novo `run-p2.ps1`, se for útil), `docs/acceptance/p2-update.md` (checklist e resultados)

Lembrete do aceite do P1: o Windows Sandbox já roda elevado, então **nada de UAC é testável nele**. O UAC do update se testa no host. O usuário aprova UACs por hábito, então avise explicitamente quando for para recusar.

- [ ] **Step 1: Sandbox** (`launch.ps1`; instalar o winget como em `run-winget.ps1`): `winget install --id Git.Git -v <versão antiga> -e --source winget` e o mesmo para `7zip.7zip`; `ulpio install jq`.
- [ ] **Step 2:** `ulpio` → responder **s** à pergunta da primeira execução. Esperado: o plano lista Git e 7-Zip com `antiga → nova`, sem "(1 UAC)"; ambos atualizados; nenhuma duplicata em Apps e Recursos (`Get-ItemProperty …Uninstall\*`).
- [ ] **Step 3:** `ulpio` de novo, cronometrado. Esperado: `Nada para atualizar` em **poucos segundos** (critério 10 da spec; anotar o tempo).
- [ ] **Step 4: em uso:** reinstalar o Git antigo, abrir o Git Bash e rodar `ulpio`. Esperado: `= Git.Git: em uso`.
- [ ] **Step 5:** `ulpio pin jq`, `ulpio list` (jq fixado, versões reais), `ulpio info git`, `ulpio unpin discord` num pacote auto-pinado. Conferir o `packages.toml` e a entrada `Ulpio_jqlang.jq` em Apps e Recursos.
- [ ] **Step 6: Host, UAC:** com um app de escopo machine desatualizado (ou `ulpio update <pacote>` em algo instalado com versão antiga), conferir exatamente 1 UAC e, numa segunda rodada, o UAC recusado → `elevação negada` só nos elevados.
- [ ] **Step 7: Commit** `docs: P2 acceptance results`
