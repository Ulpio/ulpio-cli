# Ulpio — Plano 3: `remove`, `export`/`restore`, lista sincronizada e `search`

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `ulpio remove <pkgs...>` desinstala em silêncio, com no máximo um UAC, e tira o pacote da lista. `ulpio export [arquivo]` e `ulpio restore [arquivo|url]` levam a lista (com os pins) de um PC para outro. Com `sync-path` configurado, a lista exportada é reescrita sozinha a cada mudança. `ulpio search <termo>` busca no catálogo.

**Architecture:** O inventário do P2 (`ArpEntry`) passa a guardar a chave do registro e os comandos de desinstalação. Uma função pura (`plan_uninstall`) decide como desinstalar cada entrada: portátil do Ulpio, `msiexec /x`, `QuietUninstallString`, ou `UninstallString` com o switch silencioso do tipo de instalador. O helper elevado do P1 ganha um segundo tipo de requisição, a desinstalação. Ele **relê a chave em HKLM** para montar o comando: o processo sem privilégio nunca envia uma linha de comando para o helper executar. O `restore` reaproveita o planejamento do `install` e o `pipeline::execute` do P2. A lista exportada é um TOML ordenado por ID, gerado do `packages.toml`.

**Tech Stack:** a do P2 (Rust stable MSVC, tokio, reqwest, rusqlite, winreg, windows, clap, indicatif, dialoguer, toml). Sem dependências novas.

**Spec:** `docs/superpowers/specs/2026-11-30-ulpio-design.md` (seções 3.5, 3.6 (pins no export/restore), 4, 6.5, 6.8 e 6.10). Planos anteriores: `docs/superpowers/plans/2026-11-30-ulpio-p1-install.md`, `docs/superpowers/plans/2026-12-01-ulpio-p2-update-pin.md`. Aceites: `docs/acceptance/p1-install.md`, `docs/acceptance/p2-update.md`.

**Fora deste plano (P4):** fallback pela API COM do winget, pacotes MSIX (no inventário e no `remove`), auto-update do Ulpio e bootstrap. Portáteis instalados pelo **winget** (`*_Microsoft.Winget.Source_8wekyb3d8bbwe`) não são removidos pelo Ulpio: o `remove` falha com a dica `winget uninstall --id <id>`.

## Dados verificados (2026-12-02, registro real do host e do Sandbox)

- Inno: chave `<Nome>_is1`, `UninstallString="C:\…\unins000.exe"`, sem `QuietUninstallString`. Switches silenciosos: `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`.
- MSI: a subchave é o ProductCode (`{23170F69-40C1-2702-2606-000001000000}` no 7-Zip 26.06) e `WindowsInstaller=1`. O `UninstallString` é `MsiExec.exe /I{…}` ou `/X{…}`: não usar, montar `msiexec /x {código} /qn /norestart`.
- Apps Squirrel (Discord) trazem `QuietUninstallString` pronto. Quando existe, é o comando preferido.
- Desinstaladores NSIS se copiam para `%TEMP%` e o processo original sai **antes** de terminar: o código de saída 0 não garante que a entrada saiu do registro.
- As entradas `Ulpio_<id>` gravadas pelo P2 têm `NoRemove=1` e `UninstallString="<ulpio.exe>" remove <id>`.

## Global Constraints

- Tudo do P1 e do P2 continua valendo (exe único, dados em `%LOCALAPPDATA%\ulpio\` ou `ULPIO_HOME`, mensagens em português, identificadores em inglês, exit 0/1, no máximo **um** UAC por operação e nenhum se o processo já está elevado, `packages.toml` sem versões).
- O helper elevado **nunca** executa uma linha de comando vinda do pipe. Para desinstalar, recebe a localização da chave (`ArpKey`) e lê `QuietUninstallString`/`UninstallString` ele mesmo; só os switches fixos de `silent_uninstall_switches` podem ser acrescentados.
- Entradas de escopo `Machine` desinstalam no helper elevado; `User` e portáteis do Ulpio, no processo normal.
- Desinstalações rodam **uma por vez**, na ordem do comando.
- Um pacote só sai do `packages.toml` quando nenhuma entrada dele continua no registro (anti-objetivo da spec: a lista não pode dizer que algo está instalado quando não está, nem o contrário).
- App em uso não é removido: `= <id>: em uso` (mesma detecção do update).
- Saída do `remove`: plano `  - <id> <versão> [user|admin]`, contagem `:: N pacotes, K exigem admin (1 UAC)` (sem o sufixo se `K == 0` ou já elevado), confirmação `Continuar? [S/n]`, resultado `  - <id> removido` e resumo `:: Pronto: X removidos, Y falhas, Z pulados (T s)`.
- Arquivo exportado: TOML com `format = 1`, um `[[package]]` por pacote com `id`, `source`, `pinned`, `auto_pinned`, **ordenado por ID** (diff limpo em git/OneDrive). Sem versões e sem alias.
- `restore` aplica os pins do arquivo, inclusive um unpin manual de um app da lista de auto-pin (spec 3.6).
- Lista sincronizada: depois de todo `install`, `remove`, `pin`, `unpin` e `restore` que mudou o `packages.toml`, o export é reescrito em `sync_path`. Falha ao gravar ali é **aviso**, nunca falha da operação.
- Todo método novo em `SystemOps` ou `Executor` exige atualizar os fakes (`tests/common/fake.rs`, `tests/elevate.rs`) na mesma task.

## Review Focus

1. **Desinstalador que sai antes de terminar** (NSIS se copia para `%TEMP%`): depois do código de sucesso, o `remove` espera a entrada sumir do registro (até `REMOVAL_WAIT = 60 s`, consultando a cada 500 ms). Se não sumir, é falha `o desinstalador terminou, mas o app continua instalado` e o pacote **fica** na lista. → teste na Task 5.
2. **Pacote na lista, mas já desinstalado à mão**: `remove` só tira da lista (`- <id> não estava instalado; removido da lista`, exit 0), sem UAC e sem rodar nada. → teste na Task 5.
3. **Arquivo de restore inválido** (TOML quebrado, `format` desconhecido, URL com 404 ou que devolve HTML): erro claro antes de instalar qualquer coisa, exit 1, `packages.toml` intacto. → teste na Task 6.
4. **`sync_path` inacessível** (pasta do OneDrive que não existe, disco removível ausente): a operação termina normalmente, com uma linha de aviso. → teste na Task 4.
5. **Pins no restore**: Discord com `pinned = false` no arquivo continua liberado depois do restore, mesmo estando no auto-pin; um app já instalado (por fora do Ulpio) é **adotado** na lista com os pins do arquivo, sem reinstalar. → testes na Task 6.

---

### Task 1: Inventário com chave e comandos de desinstalação; entrada dos portáteis removível

**Files:**
- Modify: `src/installed.rs`, `src/detect.rs` (`legacy_portable`), `src/exec/arp.rs`
- Test: `tests/installed.rs`, `tests/arp.rs`; as 15 construções de `ArpEntry` em `tests/detect.rs`, `tests/inuse.rs`, `tests/list_cmd.rs` e `tests/update_cmd.rs` ganham os campos novos.

**Interfaces:**
- Produces (em `installed.rs`):
  - `#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)] pub struct UninstallInfo { pub quiet: Option<String>, pub command: Option<String> }`: os valores `QuietUninstallString` e `UninstallString`, aparados (vazio → `None`).
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] pub struct ArpKey { pub machine: bool, pub wow32: bool, pub key_name: String }`: onde a entrada mora (`HKLM` 64, `HKLM` 32 ou `HKCU`).
  - `ArpEntry` ganha `pub wow32: bool` e `pub uninstall: UninstallInfo`, e o método `pub fn key(&self) -> ArpKey` (`machine` = `scope == Scope::Machine`).
  - `read_entries(base: &RegKey, scope: Scope, wow32: bool)`: `read_all` passa `true` na vista `KEY_WOW64_32KEY` e `false` nas outras.
  - `pub fn open_uninstall_key(k: &ArpKey) -> std::io::Result<RegKey>`: abre `UNINSTALL_KEY\<key_name>` com `KEY_READ` na hive/vista certa. Rejeita `key_name` com `\` ou `/` (`InvalidInput`).
  - `pub fn read_uninstall_info(k: &ArpKey) -> Option<UninstallInfo>`: `None` se a chave não existe.
- Produces (em `exec/arp.rs`):
  - `write_portable_entry` **não grava mais** `NoRemove` e apaga o valor se ele existir (entradas do P2).
  - `pub fn delete_portable_entry(base: &RegKey, id: &str) -> Result<()>`: apaga `Ulpio_<id>`; ausente não é erro.

- [ ] **Step 1: Testes**

```rust
// tests/arp.rs (usa o TestBase existente)
#[test] fn rewrite_drops_no_remove_left_by_p2() {
    /* cria Ulpio_jqlang.jq com NoRemove=1; write_portable_entry(rec("1.8.2"))
       → get_value::<u32,_>("NoRemove") é Err */
}
#[test] fn delete_portable_entry_removes_key_and_ignores_missing() {
    /* write; delete_portable_entry → open_subkey("Ulpio_jqlang.jq") é Err; segundo delete → Ok */
}
// tests/installed.rs
#[test] fn reads_uninstall_strings_and_trims_empty() {
    /* subchave com QuietUninstallString="  " e UninstallString="\"C:\\x\\unins000.exe\""
       → uninstall == UninstallInfo { quiet: None, command: Some("\"C:\\x\\unins000.exe\"") } */
}
#[test] fn key_reports_hive_and_view() {
    /* read_entries(&base, Scope::Machine, true) → e.key() == ArpKey{machine:true, wow32:true, key_name:"App"} */
}
```

- [ ] **Step 2: Rodar** `cargo test --test arp --test installed`. Esperado: FAIL (campos e funções inexistentes).
- [ ] **Step 3: Implementar** os campos, `key()`, `open_uninstall_key`, `read_uninstall_info`, e as mudanças em `arp.rs`; atualizar `legacy_portable` e as construções dos testes.
- [ ] **Step 4: Rodar** `cargo test`. Esperado: tudo PASS.
- [ ] **Step 5: Commit** `feat: inventory keeps uninstall commands; portable ARP entries are removable`

---

### Task 2: Plano e execução de uma desinstalação

**Files:**
- Create: `src/exec/uninstall.rs` (e `pub mod uninstall;` em `src/exec/mod.rs`)
- Modify: `src/exec/portable.rs`
- Test: `tests/uninstall.rs`, `tests/exec.rs`

**Interfaces:**
- Consumes: `ArpEntry`, `ArpKey`, `UninstallInfo`, `read_uninstall_info` (Task 1); `InstallerType`; `InstallOutcome`; `detect::is_winget_portable`.
- Produces (em `uninstall.rs`):
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] pub enum UninstallAction { Portable, Msi { product_code: String }, Quiet { key: ArpKey }, Command { key: ArpKey, switches: String } }`
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] pub struct UninstallJob { pub package_id: String, pub action: UninstallAction, pub elevated: bool }`
  - `pub fn silent_uninstall_switches(t: &InstallerType) -> Option<&'static str>`: `Inno` → `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`; `Nullsoft` → `/S`; `Burn` → `/quiet /norestart`; o resto → `None`.
  - `pub fn plan_uninstall(e: &ArpEntry, installer_type: Option<&InstallerType>) -> Result<UninstallAction, String>`. Ordem, parando na primeira que valer:
    1. `e.ulpio_id` presente → `Portable`;
    2. `is_winget_portable(e)` → `Err("portátil instalado pelo winget (use winget uninstall --id <id>)")`;
    3. `uninstall.quiet` presente → `Quiet`;
    4. `e.msi` e `key_name` no formato `{8-4-4-4-12}` hexadecimal → `Msi`;
    5. `key_name` termina em `_is1` (sem diferenciar maiúsculas) → `Command` com os switches do Inno;
    6. `installer_type` com `silent_uninstall_switches` → `Command` com eles;
    7. `uninstall.command` ausente → `Err("entrada sem comando de desinstalação")`; senão `Err("sem desinstalação silenciosa conhecida para este instalador")`.
  - `pub fn needs_installer_type(e: &ArpEntry) -> bool`: `true` só quando os passos 1 a 5 não decidem. O comando busca o manifest só nesse caso.
  - `pub fn split_command(cmd: &str) -> Option<(PathBuf, String)>`: entre aspas → programa até a aspa de fechamento, resto como argumentos; sem aspas → até o fim do primeiro `.exe` (sem diferenciar maiúsculas); sem `.exe` → `None`. Os argumentos saem aparados.
  - `pub fn uninstall_command(job: &UninstallJob, info: Option<&UninstallInfo>, log: &Path) -> Result<(PathBuf, String), String>` (pura): `Msi` → `("msiexec.exe", "/x {código} /qn /norestart /l*v \"<log>\"")`; `Quiet` → `split_command(quiet)`; `Command` → `split_command(command)` com `" " + switches` acrescentado aos argumentos; `info == None` → `Err("o app não está mais registrado")`. Não se aplica a `Portable`.
  - `pub const UNINSTALL_SUCCESS_CODES: &[i64] = &[1605]`: "produto não instalado" do msiexec conta como sucesso (0, 3010 e 1641 já são sucesso no `run_installer`).
  - `pub fn run_uninstall(paths: &Paths, job: &UninstallJob) -> InstallOutcome` (bloqueante): `Portable` → `portable::uninstall`; os outros leem `read_uninstall_info(key)` (Msi não precisa) e rodam com o mesmo `run_installer_logged` do install, com log em `logs\<id>-<ts>-uninstall.log`.
- Produces (em `portable.rs`): `pub fn uninstall(paths: &Paths, id: &str) -> Result<()>`: apaga de `bin\` os links cuja identidade (`file_identity`) pertence a um arquivo de `apps\<id>`, depois apaga `apps\<id>`. Links de outros programas ficam intactos. Diretório ausente não é erro.

- [ ] **Step 1: Testes**

```rust
// tests/uninstall.rs (helper entry(key_name, msi, quiet, command) monta um ArpEntry de Scope::Machine)
#[test] fn ulpio_portable_wins() { /* ulpio_id = Some("jqlang.jq") → Ok(Portable) */ }
#[test] fn winget_portable_is_refused_with_hint() { /* key "jq_Microsoft.Winget.Source_8wekyb3d8bbwe" → Err contém "winget uninstall" */ }
#[test] fn quiet_string_preferred_over_everything_else() { /* msi=true, quiet=Some(..) → Ok(Quiet{..}) */ }
#[test] fn msi_uses_product_code_from_key() {
    /* key "{23170F69-40C1-2702-2606-000001000000}", msi=true
       → Ok(Msi{product_code:"{23170F69-40C1-2702-2606-000001000000}"}) */
}
#[test] fn inno_detected_by_key_suffix() { /* key "Git_is1", command Some → Command{switches:"/VERYSILENT /SUPPRESSMSGBOXES /NORESTART"} */ }
#[test] fn nullsoft_from_manifest_type() { /* key "Steam", plan_uninstall(e, Some(&InstallerType::Nullsoft)) → Command{switches:"/S"} */ }
#[test] fn plain_exe_without_quiet_is_refused() { /* Some(&InstallerType::Exe) → Err contém "silenciosa" */ }
#[test] fn needs_type_only_when_undecided() { /* Git_is1 → false; Steam (sem quiet, não msi) → true */ }
#[test] fn split_quoted_and_unquoted() {
    assert_eq!(split_command(r#""C:\Program Files\Git\unins000.exe" /x"#), Some((r"C:\Program Files\Git\unins000.exe".into(), "/x".into())));
    assert_eq!(split_command(r"C:\Program Files\Steam\uninstall.exe"), Some((r"C:\Program Files\Steam\uninstall.exe".into(), "".into())));
    assert_eq!(split_command("rundll32 foo"), None);
}
#[test] fn command_appends_switches_and_missing_key_fails() {
    /* Command{switches:"/S"}, info.command = "\"C:\\a\\un.exe\" _?=C:\\a" → args "_?=C:\\a /S";
       info None → Err contém "não está mais registrado" */
}
// tests/exec.rs
#[test] fn portable_uninstall_removes_own_links_only() {
    /* instala zip portátil "jq"; cria bin\other.exe que não é link dele; uninstall
       → apps\<id> não existe, bin\jq.exe não existe, bin\other.exe existe */
}
```

- [ ] **Step 2: Rodar** `cargo test --test uninstall --test exec`. Esperado: FAIL (módulo inexistente).
- [ ] **Step 3: Implementar** `uninstall.rs` e `portable::uninstall`.
- [ ] **Step 4: Rodar.** Esperado: PASS.
- [ ] **Step 5: Commit** `feat: plan and run silent uninstalls`

---

### Task 3: Desinstalação pelo helper elevado

**Files:**
- Modify: `src/elevate.rs`
- Test: `tests/elevate.rs`, `tests/common/fake.rs` (`FakeExec`, `FakeLocal`)

**Interfaces:**
- Consumes: `UninstallJob`, `run_uninstall` (Task 2).
- Produces:
  - `Executor` ganha `async fn uninstall(&self, job: UninstallJob) -> InstallOutcome`. `LocalExecutor` chama `run_uninstall` em `spawn_blocking`.
  - Protocolo: `Request { job_id: u64, work: Work }` com `#[derive(Serialize, Deserialize)] pub enum Work { Install { job: InstallJob, file: PathBuf, verify_hash: bool }, Uninstall(UninstallJob) }`. `serve_requests` despacha pelo `Work`; `Response` não muda.
  - O helper só aceita `Uninstall` cujo `action` não é `Portable` e cuja `ArpKey` tem `machine = true`; qualquer outro vira `Failed { reason: "requisição de desinstalação inválida para o helper elevado" }` sem executar nada.

- [ ] **Step 1: Testes**

```rust
// tests/elevate.rs (sobre o duplex em memória que os testes atuais já usam)
#[tokio::test] async fn uninstall_request_round_trips() {
    /* executor fake no servidor registra o UninstallJob recebido e devolve Success;
       ElevatedExecutor::uninstall(job Msi) → Success; servidor recebeu o mesmo job */
}
#[tokio::test] async fn helper_refuses_user_scope_or_portable_uninstall() {
    /* serve_requests com LocalExecutor real: job Quiet{key: machine:false} → Failed com "inválida";
       job Portable → Failed com "inválida"; nada executado (diretório de logs vazio) */
}
```

- [ ] **Step 2: Rodar** `cargo test --test elevate`. Esperado: FAIL.
- [ ] **Step 3: Implementar** e atualizar os fakes (`FakeExec`/`FakeLocal` gravam os `UninstallJob` recebidos num `Mutex<Vec<_>>` e devolvem um `InstallOutcome` configurável).
- [ ] **Step 4: Rodar** `cargo test`. Esperado: tudo PASS.
- [ ] **Step 5: Commit** `feat: elevated helper runs uninstalls from registry keys`

---

### Task 4: Lista exportada, `sync-path`, `ulpio export` e reescrita automática

**Files:**
- Create: `src/sync.rs` (e `pub mod sync;` em `src/lib.rs`), `src/commands/export.rs`
- Modify: `src/config.rs`, `src/commands/config.rs`, `src/commands/install.rs` (`SaveToDb`), `src/commands/pin.rs`, `src/commands/mod.rs`, `src/cli.rs`, `src/main.rs`
- Test: `tests/sync.rs`, `tests/config.rs`, `tests/pin_cmd.rs`, `tests/install_cmd.rs`

**Interfaces:**
- Consumes: `PackageDb`, `ManagedPackage`, `atomic_write`, `read_optional`.
- Produces (em `sync.rs`):
  - `pub const EXPORT_FORMAT: u32 = 1;`
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] pub struct ExportedPackage { pub id: String, pub source: String, #[serde(default)] pub pinned: bool, #[serde(default)] pub auto_pinned: bool }`
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)] pub struct ExportFile { pub format: u32, #[serde(default, rename = "package")] pub packages: Vec<ExportedPackage> }`
  - `pub fn export_of(db: &PackageDb) -> ExportFile`: ordenado por ID sem diferenciar maiúsculas.
  - `pub fn render(f: &ExportFile) -> Result<String>`: primeira linha `# Lista de pacotes do Ulpio. Restaure com: ulpio restore <arquivo>`, depois o TOML.
  - `pub fn parse(text: &str) -> Result<ExportFile>`: TOML inválido → `arquivo de lista inválido: …`; `format` diferente de 1 → `formato de lista {n} não suportado; atualize o ulpio`; ID vazio → erro.
  - `pub fn write_sync(paths: &Paths, ui: &dyn Ui)`: com `sync_path` configurado, grava `render(export_of(db))` ali com `atomic_write`; qualquer erro vira `aviso: não foi possível atualizar a lista sincronizada <caminho>: <erro>`. Sem `sync_path`, não faz nada.
- `Config` ganha `#[serde(default, skip_serializing_if = "Option::is_none")] pub sync_path: Option<PathBuf>`.
- `ulpio config` mostra também `sync-path = <caminho>` (ou `sync-path = (não configurado)`). `ulpio config sync-path <caminho>` exige caminho absoluto (senão `erro: sync-path precisa ser um caminho absoluto`, exit 1), salva e chama `write_sync` na hora; `ulpio config sync-path none` limpa.
- `ulpio export [arquivo]` (`commands/export.rs`, `pub fn export(paths: &Paths, target: Option<PathBuf>, ui: &dyn Ui) -> Result<i32>`): `-` → stdout (`ui.line` do texto); arquivo → grava e mostra `Exportados N pacotes para <caminho>`; sem argumento → `sync_path` se configurado, senão stdout.
- Reescrita automática: `SaveToDb` ganha `pub changed: AtomicBool` (marcado a cada `installed`); `install` chama `write_sync` no fim se `changed`. `pin` chama `write_sync` quando `changed`. (Remove e restore chamam nas Tasks 5 e 6.)

- [ ] **Step 1: Testes**

```rust
// tests/sync.rs
#[test] fn export_is_sorted_and_has_no_alias() {
    /* db com "zen" (alias "zen-browser", pinned) e "Git.Git" → render começa com "# Lista de pacotes do Ulpio",
       "Git.Git" aparece antes de "Zen-Team.Zen-Browser", texto não contém "alias" */
}
#[test] fn parse_round_trips() { /* parse(&render(&f)).unwrap() == f */ }
#[test] fn parse_rejects_unknown_format() { /* "format = 2" → erro contém "formato de lista 2 não suportado" */ }
#[test] fn parse_rejects_html() { /* "<!doctype html>…" → erro contém "arquivo de lista inválido" */ }
#[test] fn write_sync_to_missing_drive_is_only_a_warning() {
    /* sync_path = "Q:\\nao\\existe\\lista.toml" → write_sync não entra em pânico; MemUi contém "aviso: não foi possível atualizar a lista sincronizada" */
}
// tests/config.rs
#[test] fn sync_path_must_be_absolute_and_writes_immediately() {
    /* "rel\\x.toml" → exit 1; caminho absoluto num tempdir → exit 0 e o arquivo existe; "none" → config sem sync_path */
}
// tests/pin_cmd.rs
#[test] fn pin_rewrites_sync_file() { /* sync_path configurado; pin jq → arquivo contém "pinned = true" */ }
// tests/install_cmd.rs
#[tokio::test] async fn install_rewrites_sync_file() { /* sync_path configurado; instala SQLite → arquivo contém "SQLite.SQLite" */ }
```

- [ ] **Step 2: Rodar** `cargo test --test sync --test config --test pin_cmd --test install_cmd`. Esperado: FAIL nos novos.
- [ ] **Step 3: Implementar** `sync.rs`, o campo em `Config`, a chave em `ulpio config`, `ulpio export` (subcomando `Export { file: Option<PathBuf> }`) e as chamadas a `write_sync`.
- [ ] **Step 4: Rodar** `cargo test`. Esperado: tudo PASS.
- [ ] **Step 5: Commit** `feat: export list, sync-path and automatic sync rewrite`

---

### Task 5: `ulpio remove`

**Files:**
- Create: `src/commands/remove.rs`
- Modify: `src/commands/install.rs` (`SystemOps`, `plan_one` vira `pub(crate)`), `src/commands/mod.rs`, `src/cli.rs`, `src/main.rs`
- Test: `tests/remove_cmd.rs`, `tests/common/fake.rs`

**Interfaces:**
- Consumes: `plan_uninstall`, `needs_installer_type`, `UninstallJob` (Task 2); `Executor::uninstall` (Task 3); `write_sync` (Task 4); `detect_ids`, `legacy_portable`, `app_dir`, `is_in_use`; `resolve_all`/`settle`; `select_installer_for` com `Tech::of_msi` (para o tipo do instalador quando `needs_installer_type`).
- Produces:
  - `SystemOps` ganha `fn unregister_portable(&self, id: &str) -> Result<()>` (`RealSystem`: `delete_portable_entry` em `HKCU\…\Uninstall`). O `FakeSys` grava os IDs e, num campo `uninstalled_keys: Mutex<Vec<String>>` preenchido pelo `FakeExec`/`FakeLocal`, tira essas entradas do que `installed_apps()` devolve (simula o desinstalador). Um campo `linger: usize` faz a entrada continuar aparecendo nas N leituras seguintes (simula o NSIS).
  - `#[derive(Debug, Clone, clap::Args)] pub struct RemoveArgs { #[arg(required = true, value_name = "PKGS")] pub pkgs: Vec<String>, #[arg(short = 'y', long)] pub yes: bool, #[arg(long)] pub dry_run: bool }`
  - `pub const REMOVAL_WAIT: Duration = Duration::from_secs(60);`
  - `pub async fn remove(paths: &Paths, src: &CatalogSource, args: RemoveArgs, chooser: &dyn Chooser, ui: &dyn Ui, sys: &dyn SystemOps, wait: Duration) -> Result<i32>`. Passos:
    1. Cada nome casa primeiro com o `packages.toml` (ID ou alias, como o `pin`); senão é resolvido no catálogo (`resolve_all` + `settle`).
    2. Detecta a instalação (`detect_ids`; para gerenciados, `legacy_portable` como reserva). Não instalado e gerenciado → tira da lista (Review Focus 2). Não instalado e não gerenciado → falha `não está instalado`.
    3. `plan_uninstall` (buscando o manifest só se `needs_installer_type`); `Err` vira falha. App em uso → pulado `em uso`.
    4. Plano, confirmação e execução **sequencial** conforme os Global Constraints; o executor elevado é aberto uma vez, só se algum job for `elevated` e o processo não estiver elevado (`ElevationError` vira falha `[elevação] …` dos jobs elevados, como no install).
    5. Depois de cada sucesso: `Portable` → `sys.unregister_portable`; depois espera a desinstalação (`detect_ids` sobre `sys.installed_apps()` a cada 500 ms, até `wait`). Se não sobrar nada do pacote, tira da lista e imprime `  - <id> removido`; se sobrar, falha (Review Focus 1).
    6. Grava o `packages.toml` a cada pacote tirado da lista e chama `write_sync` no fim, se mudou.

- [ ] **Step 1: Testes** (`tests/remove_cmd.rs`, com o catálogo do wiremock e o `FakeSys` dos testes de update)

```rust
#[tokio::test] async fn removes_managed_portable_without_uac() {
    /* jq gerenciado com entrada Ulpio_jqlang.jq (User) → start_elevated 0 vezes; unregister_portable("jqlang.jq");
       packages.toml sem jq; texto contém "  - jqlang.jq removido" e ":: Pronto: 1 removidos, 0 falhas, 0 pulados" */
}
#[tokio::test] async fn machine_msi_goes_to_elevated_executor_once() {
    /* 7-Zip (Machine, msi, chave {23170F69-…}) + Git (Machine, Git_is1) → start_elevated 1 vez;
       o executor elevado recebeu Msi{..} e Command{switches:"/VERYSILENT …"}; texto contém "(1 UAC)" */
}
#[tokio::test] async fn not_installed_but_managed_is_only_dropped_from_list() {
    /* jq gerenciado sem entrada no registro e sem apps\jqlang.jq → nenhum executor chamado;
       texto contém "não estava instalado; removido da lista"; exit 0 */
}
#[tokio::test] async fn lingering_entry_is_a_failure_and_stays_listed() {
    /* FakeSys{linger: usize::MAX}; wait = 1 s → texto contém "continua instalado"; packages.toml ainda tem o pacote; exit 1 */
}
#[tokio::test] async fn entry_that_disappears_late_still_counts() {
    /* linger = 2 (some na terceira leitura); wait = 5 s → removido; exit 0 */
}
#[tokio::test] async fn in_use_is_skipped() { /* running_executables contém um exe dentro do InstallLocation → "= <id>: em uso"; nada executado */ }
#[tokio::test] async fn denied_elevation_fails_only_machine_jobs() {
    /* start_elevated → Err(Denied); jq (portátil) + 7-Zip → jq removido, 7-Zip "[elevação] elevação negada"; exit 1 */
}
#[tokio::test] async fn dry_run_changes_nothing() { /* --dry-run → plano impresso, nenhum executor chamado, packages.toml igual */ }
```

- [ ] **Step 2: Rodar** `cargo test --test remove_cmd`. Esperado: FAIL (comando inexistente).
- [ ] **Step 3: Implementar** `remove.rs`, `unregister_portable` e o subcomando `Remove(RemoveArgs)` (`main` passa `REMOVAL_WAIT` e o `NeverChooser` com `-y`).
- [ ] **Step 4: Rodar** `cargo test`. Esperado: tudo PASS.
- [ ] **Step 5: Commit** `feat: ulpio remove`

---

### Task 6: `ulpio restore`

**Files:**
- Create: `src/commands/restore.rs`
- Modify: `src/commands/install.rs` (`SaveToDb` com pins do arquivo), `src/commands/mod.rs`, `src/cli.rs`, `src/main.rs`
- Test: `tests/restore_cmd.rs`

**Interfaces:**
- Consumes: `sync::parse`, `ExportedPackage`, `write_sync` (Task 4); `plan_one`, `SaveToDb`, `ignore_set`, `http_client` (install); `pipeline::execute`; `detect_ids`.
- Produces:
  - `SaveToDb` ganha `pub pins: HashMap<String, (bool, bool)>` (ID minúsculo → `(pinned, auto_pinned)`). Se o ID está ali, esses valores substituem os do `job.auto_pin`. O `install` passa um mapa vazio.
  - `#[derive(Debug, Clone, clap::Args)] pub struct RestoreArgs { pub source: Option<String>, #[arg(short = 'y', long)] pub yes: bool, #[arg(long)] pub dry_run: bool, #[arg(long, num_args = 0.., value_name = "IDS")] pub ignore_hash: Option<Vec<String>> }`
  - `pub const MAX_LIST_BYTES: usize = 1 << 20;`
  - `pub async fn restore(paths: &Paths, src: &CatalogSource, args: RestoreArgs, ui: &dyn Ui, sys: &dyn SystemOps) -> Result<i32>`. Passos:
    1. Origem: `http://`/`https://` → GET (status de erro → `erro ao baixar a lista: HTTP <código>`; corpo acima de `MAX_LIST_BYTES` → erro); outro texto → arquivo local; nenhum → `sync_path`; sem `sync_path` → `erro: informe o arquivo ou configure ulpio config sync-path <caminho>`. Tudo antes de instalar qualquer coisa (Review Focus 3).
    2. Para cada pacote do arquivo: instalado e gerenciado → pulado `já gerenciado`; instalado e não gerenciado → **adotado** (`upsert` com os pins do arquivo), pulado `já instalado; adicionado à lista`; não instalado → `find_by_id` no catálogo (ausente → falha `não existe mais no catálogo`) e `plan_one`.
    3. Grava o `packages.toml` (adoções) e executa os planejados com `pipeline::execute` (`done_verb: "instalados"`, `hint_command: "restore"`) e `SaveToDb { pins }`.
    4. `write_sync` no fim, se algo mudou.

- [ ] **Step 1: Testes** (`tests/restore_cmd.rs`)

```rust
#[tokio::test] async fn installs_missing_and_keeps_manual_unpin() {
    /* arquivo com SQLite.SQLite e Discord.Discord (pinned=false, auto_pinned=false), nenhum instalado
       → ambos instalados; packages.toml: Discord pinned=false (apesar do auto-pin), SQLite presente */
}
#[tokio::test] async fn already_installed_is_adopted_not_reinstalled() {
    /* Git.Git instalado (ArpEntry), fora do packages.toml; arquivo pede Git pinned=true
       → nenhum download; packages.toml tem Git.Git pinned=true; texto contém "já instalado; adicionado à lista" */
}
#[tokio::test] async fn unknown_id_fails_alone() { /* arquivo com "Nao.Existe" e SQLite → SQLite instalado; "Nao.Existe: não existe mais no catálogo"; exit 1 */ }
#[tokio::test] async fn invalid_file_changes_nothing() { /* format = 9 → exit 1, mensagem do parse, packages.toml inexistente */ }
#[tokio::test] async fn url_404_is_a_clear_error() { /* wiremock devolve 404 → exit 1, texto contém "HTTP 404", nada instalado */ }
#[tokio::test] async fn no_source_and_no_sync_path_explains() { /* RestoreArgs{source: None} sem sync_path → texto contém "configure ulpio config sync-path" */ }
#[tokio::test] async fn defaults_to_sync_path() { /* sync_path aponta para um arquivo com SQLite → SQLite instalado */ }
```

- [ ] **Step 2: Rodar** `cargo test --test restore_cmd`. Esperado: FAIL.
- [ ] **Step 3: Implementar** `restore.rs`, os pins no `SaveToDb` e o subcomando `Restore(RestoreArgs)`.
- [ ] **Step 4: Rodar** `cargo test`. Esperado: tudo PASS.
- [ ] **Step 5: Commit** `feat: ulpio restore`

---

### Task 7: `ulpio search`

**Files:**
- Create: `src/commands/search.rs`
- Modify: `src/commands/mod.rs`, `src/cli.rs`, `src/main.rs`
- Test: `tests/search_cmd.rs`

**Interfaces:**
- Consumes: `Catalog::search(term, limit)`, `ensure_index`, `PackageDb`.
- Produces: `pub const SEARCH_LIMIT: usize = 30;` e `pub async fn search(paths: &Paths, src: &CatalogSource, terms: &[String], ui: &dyn Ui) -> Result<i32>`. Junta os termos com espaço e imprime uma linha por pacote, `<id>  <versão>  <nome>`, com as colunas de ID e versão alinhadas pela maior largura e o sufixo ` [gerenciado]` nos pacotes do `packages.toml`. Nada encontrado → `Nada encontrado para '<termo>'`, exit 1. Subcomando `Search { #[arg(required = true)] terms: Vec<String> }`.

- [ ] **Step 1: Testes**

```rust
#[tokio::test] async fn lists_matches_aligned_and_marks_managed() {
    /* catálogo de fixture; "sqlite" com SQLite.SQLite gerenciado → linha começa com "SQLite.SQLite", termina com "[gerenciado]" */
}
#[tokio::test] async fn nothing_found_exits_1() { /* "zzzz" → texto "Nada encontrado para 'zzzz'"; exit 1 */ }
```

- [ ] **Step 2: Rodar** `cargo test --test search_cmd`. Esperado: FAIL.
- [ ] **Step 3: Implementar.**
- [ ] **Step 4: Rodar** `cargo test` e `cargo clippy --release --all-targets`. Esperado: tudo PASS, nenhum warning.
- [ ] **Step 5: Commit** `feat: ulpio search`

---

### Task 8: Validação real (manual)

**Files:**
- Create: `tools/sandbox/accept-p3.ps1` (roda sem interação, como o `accept-p2.ps1`), `docs/acceptance/p3-remove-restore.md`

Lembretes do aceite do P2: o Sandbox roda elevado (sem UAC); o UAC se testa no host, **num terminal do usuário** (UAC disparado pela ferramenta do Claude é cancelado). Avise explicitamente quando for para recusar.

- [ ] **Step 1: Sandbox A** (`launch.ps1`, depois `C:\ulpio\accept-p3.ps1`): `ulpio config sync-path C:\out\lista.toml`; `ulpio install jq git 7zip discord -y`; `ulpio unpin discord`; conferir `C:\out\lista.toml` (ordenado, Discord `pinned = false`). `ulpio remove jq git -y`. Esperado: entradas `Ulpio_jqlang.jq` e `Git_is1` somem do registro, `bin\jq.exe` some, a lista não tem mais jq nem Git. `ulpio search sqlite` lista resultados.
- [ ] **Step 2: Sandbox B** (novo, sem nada instalado): `ulpio restore C:\out\lista.toml -y`. Esperado: 7-Zip e Discord instalados, Discord **não** fixado (`ulpio list`), segunda rodada de `restore` só com `já gerenciado`.
- [ ] **Step 3: Host, Configurações:** instalar um portátil (`ulpio install jq`) e removê-lo pelo botão Desinstalar de Apps e Recursos. Esperado: o botão está habilitado e remove o jq.
- [ ] **Step 4: Host, UAC:** `ulpio remove 7zip` com o 7-Zip instalado (Machine): exatamente 1 UAC. Reinstalar e repetir **recusando** o UAC: `elevação negada`, 7-Zip continua instalado e na lista.
- [ ] **Step 5: Commit** `docs: P3 acceptance results`
