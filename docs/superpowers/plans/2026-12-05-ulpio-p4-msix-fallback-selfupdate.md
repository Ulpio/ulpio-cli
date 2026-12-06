# Ulpio — Plano 4: MSIX, fallback pelo winget, dependências, auto-atualização e bootstrap

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fechar a v1 da spec. Pacotes MSIX entram no inventário, no `install`/`update` e no `remove`. Um pacote que o motor próprio não sabe instalar cai no winget (marcado `(via winget)`). As `PackageDependencies` dos manifests são instaladas antes do pacote. O `ulpio update` atualiza o próprio Ulpio a partir do GitHub Releases. Um PC zerado instala o Ulpio com `irm <url> | iex`.

**Architecture:**
- **MSIX:** usa a API de pacotes do Windows (`Windows.Management.Deployment.PackageManager`, WinRT pelo crate `windows`), por usuário e sem elevação. Cada pacote MSIX instalado vira um `ArpEntry` sintético, então detecção, update, "em uso" e remove reaproveitam o caminho das entradas do registro. O casamento com o catálogo usa a tabela `pfns2` do índice.
- **Fallback:** é um terceiro tipo de job, `JobAction::Winget`, que não passa pelo download do Ulpio. Ele executa `winget.exe` com argumentos fixos e lê **só o código de saída**. Jobs de máquina vão para o helper elevado, que valida o ID e a versão antes de montar a linha de comando.
- **Dependências:** viram jobs normais no mesmo plano. O scheduler segura o pacote dependente até as dependências dele terminarem.
- **Auto-atualização:** roda no fim do `ulpio update` em massa. Baixa o `.exe` do release mais recente, confere o SHA256 publicado e troca o executável por renomeação.
- **Bootstrap e releases:** um `install.ps1`, publicado junto com o `.exe` por um workflow de release do GitHub Actions.

**Tech Stack:** a do P3. Novas features do crate `windows`: `Management_Deployment`, `ApplicationModel`, `Foundation`, `Foundation_Collections`. Nenhuma crate nova. GitHub Actions (`windows-latest`) para CI e release.

**Spec:** `docs/superpowers/specs/2026-11-30-ulpio-design.md`, seções 3.8, 6.3 (dependências), 6.6 (MSIX instalados), 6.8 (remoção de MSIX), 6.9, 6.11, 6.12 e 10. Planos anteriores: `docs/superpowers/plans/2026-11-30-ulpio-p1-install.md`, `2026-12-01-ulpio-p2-update-pin.md` e `2026-12-02-ulpio-p3-remove-restore.md`. Aceites em `docs/acceptance/`.

**Branch:** `feat/p4-msix-fallback-selfupdate`, criada a partir de `feat/p3-remove-restore`. O PR #3 ainda não foi mergeado; quando for, rebase sobre a `main`.

## Decisões do autor (2026-12-05)

- **Fallback pelo `winget.exe` e só pelo código de saída**, em vez da API COM que a spec 6.9 cita. O servidor COM do winget recusa processos elevados, e o fallback de pacotes de máquina roda no helper elevado. Os motivos que levaram a descartar o `winget.exe` (lentidão e saída no idioma do Windows) não pesam aqui: o fallback é raro e o texto da saída não é lido.
- **O repositório `Ulpio/ulpio-cli` passa a ser público**: os releases e o `install.ps1` moram nele. A mudança de visibilidade é feita pelo autor no GitHub e é pré-requisito da Task 8, não das tasks de código.

## Dados verificados (2026-12-05, host)

- **Índice do winget:** a tabela é `pfns2(pfn TEXT, package INT64)`, com 332 linhas. O PFN fica em **minúsculas**, por exemplo `microsoft.windowsterminal_8wekyb3d8bbwe → Microsoft.WindowsTerminal`.
- **Windows Terminal instalado:**
  - `PackageFamilyName = Microsoft.WindowsTerminal_8wekyb3d8bbwe`;
  - `Version = 1.25.3131.0`;
  - `SignatureKind = Store`.
- **WinGet no host:** é o `Microsoft.DesktopAppInstaller_1.29.380.0`, e o `winget.exe` é um *app execution alias* em `%LOCALAPPDATA%\Microsoft\WindowsApps\winget.exe`.
- **Elevado:** no Sandbox do P2, que roda elevado, `winget install --id … -e --version … --silent --accept-package-agreements --accept-source-agreements` funcionou.

## Global Constraints

- Tudo do P1–P3 continua valendo:
  - exe único;
  - dados em `%LOCALAPPDATA%\ulpio\` ou `ULPIO_HOME`;
  - mensagens em português e identificadores em inglês;
  - exit 0/1;
  - no máximo **um** UAC por operação, e nenhum se o processo já está elevado;
  - `packages.toml` sem versões;
  - o helper elevado nunca executa uma linha de comando vinda do pipe.
- MSIX instala e remove **por usuário, no processo normal, nunca no helper**. Um job MSIX tem `elevated = false` sempre, inclusive com `Scope: machine` no manifest.
- **Fallback pelo winget:**
  - só entra quando a seleção falha por `Unsupported`, `NoSilentSwitch` ou `NoInstaller`;
  - `NoInstallerForScope` e `NoInstallerForTech` continuam como estão: são pulo ou falha, nunca fallback, para não duplicar o app;
  - o plano mostra `(via winget)` na linha do pacote, e o resultado também;
  - o Ulpio não lê o stdout do winget, só o código de saída;
  - os argumentos são montados pelo Ulpio, com o ID e a versão validados pelo padrão `^[A-Za-z0-9][A-Za-z0-9._+-]*$`.
- `--ignore-hash` **não** se aplica a jobs do winget, que verifica o hash por conta própria. Se o usuário citar um pacote que caiu no fallback, aparece o aviso `aviso: --ignore-hash não vale para <id> (instalado pelo winget)`.
- **Auto-atualização:**
  - só acontece quando o `ulpio.exe` em execução está em `<raiz>\bin\` (cópia instalada); builds em outro lugar nunca se substituem;
  - falha nela é **aviso** e não muda o código de saída do `update`;
  - roda **depois** dos pacotes, porque o helper elevado é iniciado a partir do executável atual e o protocolo do pipe pode mudar entre versões.
- **Release:**
  - os assets são exatamente `ulpio.exe`, `ulpio.exe.sha256` (64 dígitos hex minúsculos, opcionalmente seguidos de espaço e nome) e `install.ps1`;
  - a tag é `v<versão do Cargo.toml>`;
  - a versão desta entrega é `0.4.0`.
- O bootstrap **não** pede admin e não exige winget nem git instalados (spec 7).
- Todo método novo em `SystemOps` ou `Executor` exige atualizar os fakes (`tests/common/fake.rs`, `tests/elevate.rs`) na mesma task. Toda variante nova de `JobAction`/`UninstallAction` exige cobrir os `match` existentes.

## Review Focus

1. **MSIX instalado pela Store e também presente no catálogo** (Windows Terminal), com `update-scope = all`:
   - o update usa um instalador MSIX, nunca um EXE ou MSI do mesmo pacote (senão o app duplica);
   - pacotes `SignatureKind = System`, frameworks e pacotes de recurso nunca entram no inventário.

   → testes na Task 1 (filtro) e na Task 2 (`Tech::Msix`).
2. **Fallback com o winget ausente** (Windows 10 sem App Installer, ou alias desligado): o pacote falha com `instalador não suportado (<motivo>) e o winget não foi encontrado para o fallback`. Os outros pacotes seguem. → teste na Task 3.
3. **Dependência que falha:**
   - o dependente falha com `dependência <id> falhou`, sem ser executado;
   - uma dependência já instalada (versão ≥ `MinimumVersion`) não é reinstalada;
   - a mesma dependência pedida por dois pacotes entra uma vez só.

   → testes na Task 4.
4. **Auto-atualização sem rede, com asset faltando ou com SHA256 divergente:**
   - só uma linha de aviso;
   - o `ulpio.exe` em uso fica intacto;
   - nenhum `ulpio.exe.new` sobra;
   - o `ulpio.exe.old` de uma troca anterior é apagado na inicialização seguinte.

   → testes na Task 5.
5. **Bootstrap repetido** num PC que já tem o Ulpio no PATH, inclusive com o `ulpio.exe` rodando: não duplica a entrada no PATH e troca o executável. → verificação na Task 6 e no aceite (Task 8).

---

### Task 1: MSIX no inventário e casamento por PFN

**Files:**
- Create: `src/msix.rs`
- Modify:
  - `Cargo.toml` (features `Management_Deployment`, `ApplicationModel`, `Foundation`, `Foundation_Collections`);
  - `src/lib.rs`;
  - `src/installed.rs` (`ArpEntry.msix`);
  - `src/catalog/index.rs` (`ids_by_pfn`);
  - `src/detect.rs` (`candidates`, `legacy_portable`);
  - `src/commands/install.rs` (`RealSystem::installed_apps`).
- Test:
  - `tests/msix.rs`;
  - `tests/catalog_index.rs`;
  - `tests/detect.rs`;
  - toda construção de `ArpEntry` nos testes ganha `msix: None`.

**Interfaces:**
- Produces:
  - `ArpEntry` ganha `pub msix: Option<String>`, o PackageFamilyName como o Windows devolve (com caixa). Em entradas MSIX:
    - `key_name` = PackageFullName;
    - `display_version` = `Package.Id.Version` em `a.b.c.d`;
    - `install_location` = `InstalledLocation`;
    - `scope` = `User`;
    - `msi` = `false`;
    - `uninstall` = default;
    - `ulpio_id` = `None`.
  - `pub struct MsixPackage { pub family_name: String, pub full_name: String, pub display_name: String, pub publisher: String, pub version: String, pub install_location: Option<PathBuf>, pub is_framework: bool, pub is_resource: bool, pub system: bool }`.
  - `pub fn msix::to_entries(pkgs: Vec<MsixPackage>) -> Vec<ArpEntry>`, puro. Descarta `is_framework`, `is_resource` e `system` (`SignatureKind::System`).
  - `pub fn msix::read_packages() -> Vec<MsixPackage>`: chama `PackageManager::new()?.FindPackagesByUserSecurityId("")`. Erro vira lista vazia.
  - `RealSystem::installed_apps()` passa a devolver `read_all()` + `msix::to_entries(msix::read_packages())`.
  - `Catalog::ids_by_pfn(&self, pfn: &str) -> Result<Vec<String>>`: compara com `pfn.to_lowercase()` e aplica o mesmo `HASH_OK` das outras consultas.
  - `detect::candidates`: para uma entrada com `msix: Some(pfn)`, o primeiro passo é `ids_by_pfn`. Sem resultado, ela não tem candidatos (não cai em nome + publisher).

- [ ] **Step 1: Testes**

```rust
// tests/msix.rs
fn pkg(name: &str) -> MsixPackage { /* família "<name>_8wekyb3d8bbwe", full "<name>_1.2.3.0_x64__8wekyb3d8bbwe", versão "1.2.3.0", resto false/None */ }
#[test] fn to_entries_drops_frameworks_resources_and_system() {
    // pkg("A"), pkg("B") com is_framework, pkg("C") com is_resource, pkg("D") com system → só "A"
}
#[test] fn to_entries_maps_fields() {
    // e.msix == Some("A_8wekyb3d8bbwe"), e.key_name == full_name, e.display_version == Some("1.2.3.0"), e.scope == Scope::User, !e.msi
}
#[test] #[ignore = "lê os pacotes reais do usuário"] fn read_packages_finds_app_installer() {
    // read_packages() contém família que começa com "Microsoft.DesktopAppInstaller_"
}
// tests/catalog_index.rs (fixture ganha a tabela pfns2 com "microsoft.windowsterminal_8wekyb3d8bbwe")
#[test] fn ids_by_pfn_ignores_case() {
    // ids_by_pfn("Microsoft.WindowsTerminal_8wekyb3d8bbwe") == ["Microsoft.WindowsTerminal"]
}
// tests/detect.rs
#[test] fn msix_entry_matches_only_by_pfn() {
    // entrada msix com display_name/publisher que casariam por nome, mas PFN fora do índice → candidates vazio
}
```

- [ ] **Step 2:** `cargo test --release --test msix --test catalog_index --test detect`. Esperado: FAIL (tipos inexistentes).
- [ ] **Step 3:** Implementar. Em `read_packages`, os campos vêm de:
  - `Package::Id()` (`FamilyName`, `FullName`, `Version`);
  - `DisplayName`, `PublisherDisplayName`, `InstalledLocation().Path()`;
  - `IsFramework`, `IsResourcePackage`;
  - `SignatureKind() == PackageSignatureKind::System`.

  Um campo que falha num pacote faz só aquele pacote ser pulado.
- [ ] **Step 4:** `cargo test --release` passa, `cargo test --release --test msix -- --ignored` passa no host, e `cargo clippy --release --all-targets` não dá avisos.
- [ ] **Step 5: Commit** `feat: MSIX packages in the inventory, matched by package family name`

### Task 2: Instalar, atualizar e remover MSIX

**Files:**
- Modify:
  - `src/select.rs` (suporte a `Msix`/`Appx`, `JobAction::Msix`, `Tech::Msix`);
  - `src/msix.rs` (`add_package`, `remove_package`);
  - `src/exec/mod.rs` (`run_job`);
  - `src/exec/uninstall.rs` (`UninstallAction::Msix`, `plan_uninstall`);
  - `src/elevate.rs` (`uninstall_allowed`);
  - `src/commands/update.rs` e `src/commands/remove.rs` (`Tech::of_entry`).
- Test: `tests/select.rs`, `tests/uninstall.rs`, `tests/elevate.rs`, `tests/update_cmd.rs`.

**Interfaces:**
- Consumes: `ArpEntry.msix` (Task 1).
- Produces:
  - `JobAction::Msix`. `build_job` para `InstallerType::Msix | Appx` dá `file_ext = "msix"`, `elevated = false`, `msi_lane = false` e `success_codes = [0]`.
  - `Tech` ganha `Msix`, que aceita só `Msix`/`Appx`. `Tech::NonMsi` passa a recusar `Msix`/`Appx`.
  - `pub fn Tech::of_entry(e: &ArpEntry) -> Tech`: `msix.is_some()` → `Msix`, `msi` → `Msi`, senão `NonMsi`. Substitui `Tech::of_msi` em `update.rs` e `remove.rs`; `of_msi` é removido.
  - `pub fn msix::add_package(file: &Path) -> Result<(), String>`: `AddPackageAsync(Uri::CreateUri("file:///…"), None, DeploymentOptions::ForceTargetApplicationShutdown)?.get()`. Em falha, devolve `ErrorText` e o HRESULT em hex.
  - `pub fn msix::remove_package(full_name: &str) -> Result<(), String>`: `RemovePackageAsync(full_name)`.
  - `UninstallAction::Msix { full_name: String }`. Em `plan_uninstall`, uma entrada com `msix: Some(_)` vira `Msix { full_name: entry.key_name }` antes de qualquer outro passo, com `elevated = false`. O helper **recusa** `Msix` (`uninstall_allowed` → `false`).
  - `run_uninstall` e `run_job` despacham para `remove_package` e `add_package`. Falha vira `InstallOutcome::Failed { code: None, reason }`.

- [ ] **Step 1: Testes**

```rust
// tests/select.rs
#[test] fn msix_installer_builds_unelevated_job() {
    // manifest só com InstallerType: msix, Scope: machine → job.action == JobAction::Msix, !job.elevated, job.file_ext == "msix"
}
#[test] fn msix_install_only_accepts_msix_on_update() {
    // manifest com msix e exe: select_installer_for(.., Some(Tech::Msix)) → msix; com Some(Tech::NonMsi) → exe
}
// tests/uninstall.rs
#[test] fn msix_entry_plans_msix_removal_first() {
    // entrada com msix Some e uninstall.quiet Some → UninstallAction::Msix { full_name: key_name }, !elevated
}
// tests/elevate.rs
#[test] fn helper_refuses_msix_uninstall() { /* resposta == INVALID_UNINSTALL e nada executado */ }
// tests/update_cmd.rs
#[test] fn update_of_msix_app_keeps_msix() {
    // FakeSys com entrada msix "1.0.0.0" do id X; manifest X 2.0.0.0 com exe (machine) e msix → plano usa JobAction::Msix
}
```

- [ ] **Step 2:** Rodar os testes novos. Esperado: FAIL.
- [ ] **Step 3:** Implementar.
- [ ] **Step 4:** `cargo test --release` passa e o clippy não dá avisos.
- [ ] **Step 5: Commit** `feat: install, update and remove MSIX packages per user`

### Task 3: Fallback pelo winget

**Files:**
- Create: `src/exec/winget.rs`
- Modify:
  - `src/select.rs` (`JobAction::Winget`, `fallback_job`);
  - `src/commands/install.rs` (`plan_one`);
  - `src/commands/update.rs`;
  - `src/download.rs` (jobs sem download);
  - `src/exec/mod.rs`;
  - `src/elevate.rs` (validação no helper e sem trava de hash);
  - `src/commands/pipeline.rs` (aviso do `--ignore-hash`).
- Test: `tests/winget.rs`, `tests/install_cmd.rs`, `tests/download.rs`, `tests/elevate.rs`, `tests/update_cmd.rs`.

**Interfaces:**
- Produces:
  - Os tipos e o job do fallback:

    ```rust
    pub enum WingetMode { Install, Upgrade }
    // JobAction::Winget { mode: WingetMode, scope: Option<Scope> }
    pub fn fallback_job(m: &Manifest, reason: &SelectError, mode: WingetMode, scope: Option<Scope>) -> Option<InstallJob>
    ```

    `fallback_job` devolve `Some` só para `Unsupported`/`NoSilentSwitch`/`NoInstaller`. O job tem:
    - `url` vazio, `sha256 = [0; 32]`, `file_ext` vazio;
    - `msi_lane = true` (o winget roda um por vez);
    - `elevated = scope != Some(Scope::User)`;
    - `success_codes = [0]`;
    - `auto_pin` como no caminho normal (`should_auto_pin` pelo ID).
  - `pub fn exec::winget::winget_path() -> Option<PathBuf>`: procura `%LOCALAPPDATA%\Microsoft\WindowsApps\winget.exe` e depois o PATH.
  - `pub fn exec::winget::valid_token(s: &str) -> bool`: o padrão das Global Constraints.
  - `pub fn exec::winget::args(job: &InstallJob) -> Option<Vec<String>>`. `None` se o ID ou a versão forem inválidos. Senão:

    ```
    [install|upgrade, "--id", id, "--exact", "--version", ver, "--source", "winget",
     "--silent", "--disable-interactivity", "--accept-package-agreements", "--accept-source-agreements"]
    ```

    mais `"--scope", "user"|"machine"` quando `scope` for `Some`.
  - `pub fn exec::winget::outcome(code: i64) -> InstallOutcome`, com o código como `u32`:
    - `0` → `Success`;
    - `0x8A150109` e `0x8A15010A` (reboot) → `SuccessRebootRequired`;
    - qualquer outro → `Failed { code, reason: "winget falhou (0x…)" }`, acrescentando o nome do erro quando ele estiver numa tabela curta de códigos conhecidos.

    Antes de implementar, conferir os valores e montar a tabela a partir de `doc/windows-package-manager/winget/returnCodes.md` no repositório `microsoft/winget-cli`; os valores de reboot acima são os esperados.
  - Downloads: `spawn_downloads` não baixa jobs com `JobAction::Winget` e emite `DownloadEvent::Done { path: PathBuf::new(), hash_ignored: false }` para eles.
  - Execução: `run_job` com `JobAction::Winget` roda `winget_path()` com `args(job)`, sem janela (`CREATE_NO_WINDOW`), e mapeia o resultado com `outcome`. Sem o winget, falha com `instalador não suportado (<motivo>) e o winget não foi encontrado para o fallback`. O motivo vai num campo novo, `InstallJob.fallback_reason: Option<String>`.
  - Helper elevado:
    - não trava nem verifica hash de jobs `Winget`;
    - rejeita `args(job) == None` com `requisição de instalação inválida para o helper elevado`.
  - Plano e resultado mostram ` (via winget)` depois da versão.
  - `install`/`restore` usam o fallback com `mode = Install` e o escopo do manifest. O `update` usa `mode = Upgrade` e o escopo da entrada.

- [ ] **Step 1: Testes**

```rust
// tests/winget.rs
#[test] fn args_are_fixed_and_validated() {
    // job id "Foo.Bar" versão "1.2" scope Some(User) → contém ["--id","Foo.Bar","--exact","--version","1.2","--scope","user"] e começa com "install"
    // id "Foo.Bar --override x" → None; versão "1.2\"" → None
}
#[test] fn outcome_maps_codes() { /* 0 → Success; 0x8A150109 → SuccessRebootRequired; 1 → Failed com "0x00000001" */ }
// tests/install_cmd.rs
#[test] fn unsupported_installer_falls_back_to_winget() {
    // manifest só com InstallerType: pwa → plano contém "(via winget)"; o executor fake recebe JobAction::Winget
}
#[test] fn fallback_without_winget_fails_only_that_package() {
    // dois pacotes, um sem suporte; fake sem winget → 1 instalado, 1 falha com "o winget não foi encontrado"
}
// tests/download.rs
#[test] fn winget_jobs_are_done_without_network() { /* Done com path vazio, nenhum request no wiremock */ }
// tests/elevate.rs
#[test] fn helper_refuses_winget_job_with_bad_id() { /* id com espaço → resposta de inválido, nada executado */ }
// tests/update_cmd.rs
#[test] fn scope_mismatch_is_never_fallback() { /* NoInstallerForScope na atualização em massa continua pulo, sem JobAction::Winget */ }
```

O teste sem winget precisa de uma costura. `SystemOps` ganha `fn winget_available(&self) -> bool`; o `RealSystem` usa `winget_path().is_some()`. O planejamento consulta esse método, e a falha sai no plano, sem chegar a executar.

- [ ] **Step 2:** Rodar os testes novos. Esperado: FAIL.
- [ ] **Step 3:** Implementar.
- [ ] **Step 4:** `cargo test --release` passa e o clippy não dá avisos.
- [ ] **Step 5: Commit** `feat: fall back to winget for installers the engine cannot handle`

### Task 4: `PackageDependencies`

**Files:**
- Modify:
  - `src/catalog/manifest.rs` (dependências tipadas);
  - `src/commands/install.rs` (expansão do plano);
  - `src/select.rs` (`InstallJob.after`);
  - `src/scheduler.rs` (espera pelas dependências).
- Test: `tests/manifest.rs`, `tests/install_cmd.rs`, `tests/scheduler.rs`.

**Interfaces:**
- Produces:
  - `pub struct PackageDependency { pub id: String, pub minimum_version: Option<String> }`.
  - `Manifest::package_dependencies(&self) -> Vec<PackageDependency>`, da raiz e do instalador escolhido, sem duplicatas. Substitui `declares_package_dependencies`; o aviso "declara dependências que o Ulpio ainda não instala" some.
  - `InstallJob.after: Vec<String>`: IDs que precisam terminar com sucesso antes deste job começar a instalar. O download não espera.
  - Expansão no `install`/`restore`, recursiva até a profundidade `MAX_DEP_DEPTH = 4`, para cada dependência:
    - **já planejada** → só entra no `after`;
    - **instalada**, com versão ≥ `minimum_version` ou sem mínimo (detectada por `detect_ids` sobre `sys.installed_apps()`) → ignorada;
    - **senão** → planejada antes do dependente, com a linha `  <id> (<versão>) [user|admin] (dependência de <pai>)`.

    Uma dependência que não está no catálogo faz o **pai** falhar com `dependência <id> não encontrada no catálogo`.
  - Scheduler: um job com `after` não começa enquanto alguma dependência não tiver `JobResult::Installed`. Se uma dependência falhar, o job falha com `Stage::Install` e o motivo `dependência <id> falhou`, sem ser executado.
  - Dependências instaladas entram no `packages.toml` como pacotes gerenciados comuns. *(Revisto no P4.2: dependência nova não é registrada — frameworks/runtimes não aparecem em Apps & Features e o `list`/`update` os mostravam como "não encontrado".)*
  - O `update` não expande dependências, como o winget.

- [ ] **Step 1: Testes**

```rust
// tests/manifest.rs
#[test] fn package_dependencies_are_parsed_and_deduped() {
    // raiz e instalador declaram Microsoft.VCRedist.2015+.x64 (MinimumVersion 14.0) → 1 item com minimum_version Some("14.0")
}
// tests/scheduler.rs
#[test] fn dependent_waits_for_dependency() { /* dep demora 200 ms; ordem de install_started == [dep, pai] */ }
#[test] fn dependent_fails_when_dependency_fails() { /* dep Failed → pai Failed "dependência <dep> falhou", executor nunca chamado para o pai */ }
// tests/install_cmd.rs
#[test] fn installed_dependency_is_not_reinstalled() { /* FakeSys com a dep instalada na versão 14.1 → plano só com o pai */ }
#[test] fn shared_dependency_is_planned_once() { /* dois pais com a mesma dep → dep aparece uma vez, os dois com after == [dep] */ }
```

- [ ] **Step 2:** Rodar os testes novos. Esperado: FAIL.
- [ ] **Step 3:** Implementar.
- [ ] **Step 4:** `cargo test --release` passa e o clippy não dá avisos.
- [ ] **Step 5: Commit** `feat: install declared package dependencies first`

### Task 5: Auto-atualização do Ulpio

**Files:**
- Create: `src/selfupdate.rs`
- Modify:
  - `src/lib.rs`;
  - `src/main.rs` (limpeza do `.old` na inicialização);
  - `src/commands/update.rs` (chamada no fim do update em massa);
  - `src/paths.rs` (`self_exe_in_bin`).
- Test: `tests/selfupdate.rs` (wiremock e tempdir).

**Interfaces:**
- Produces:
  - `pub const RELEASES_API: &str = "https://api.github.com/repos/Ulpio/ulpio-cli/releases/latest";`, sobrescrito por `ULPIO_RELEASES_URL` (como o `CatalogSource::from_env`).
  - `pub struct Release { pub version: String, pub exe_url: String, pub sha_url: String }`, com a versão sem o `v` da tag.
  - `pub async fn fetch_latest(client: &reqwest::Client, api: &str) -> Result<Release>`: lê `tag_name` e `assets[].{name, browser_download_url}`. Falta de `ulpio.exe` ou `ulpio.exe.sha256` é erro `release sem os arquivos ulpio.exe/ulpio.exe.sha256`.
  - `pub async fn self_update(client, release: &Release, current: &str, exe: &Path) -> Result<Option<String>>`:
    - `Ok(None)` se `version::compare(release, current)` não for `Greater`;
    - senão baixa para `<exe>.new`, confere o SHA256 contra o primeiro token do `.sha256`, renomeia `exe → <exe>.old` e `<exe>.new → exe`, e devolve `Some(nova versão)`;
    - em qualquer erro, apaga o `.new` e desfaz o primeiro rename se o segundo falhar.
  - `pub fn cleanup_old(exe: &Path)`: apaga `<exe>.old` ignorando erro. `main` chama no início de todo comando, menos `Elevated`.
  - `pub fn Paths::self_exe_in_bin(&self) -> Option<PathBuf>`: `current_exe()` canonizado, se estiver dentro de `bin_dir()` canonizado.
  - No `update`, só quando `args.pkgs.is_empty()`:
    - depois do resumo (inclusive em `Nada para atualizar`), com `self_exe_in_bin()` `Some`, roda `fetch_latest` com timeout de 10 s;
    - com `--dry-run`, só imprime `:: ulpio <atual> → <nova> disponível`;
    - sem ele, atualiza e imprime `:: ulpio atualizado: <atual> → <nova>`;
    - erro vira `aviso: não foi possível verificar/atualizar o ulpio: <motivo>`.

- [ ] **Step 1: Testes**

```rust
// tests/selfupdate.rs
#[tokio::test] async fn fetch_latest_reads_tag_and_assets() { /* JSON do GitHub → version "0.4.1", urls dos dois assets */ }
#[tokio::test] async fn fetch_latest_errors_without_assets() { /* sem ulpio.exe.sha256 → erro com "ulpio.exe.sha256" */ }
#[tokio::test] async fn newer_release_replaces_exe() {
    // exe = tmp/bin/ulpio.exe ("velho"); servidor serve "novo" + sha certo; current "0.4.0", release "0.4.1"
    // → Ok(Some("0.4.1")); exe contém "novo"; ulpio.exe.old contém "velho"; sem ulpio.exe.new
}
#[tokio::test] async fn same_version_does_nothing() { /* release "0.4.0", current "0.4.0" → Ok(None), nenhum request ao exe */ }
#[tokio::test] async fn bad_hash_keeps_current_exe() { /* sha errado → Err; exe contém "velho"; sem .new nem .old */ }
#[test] fn cleanup_old_removes_leftover() { /* cria ulpio.exe.old → cleanup_old → não existe */ }
```

- [ ] **Step 2:** Rodar os testes novos. Esperado: FAIL.
- [ ] **Step 3:** Implementar. O download do `.exe` usa um client com o mesmo redirect que o `list_client` do restore (só https). O GitHub redireciona os assets para `objects.githubusercontent.com`, também em https.
- [ ] **Step 4:** `cargo test --release` passa e o clippy não dá avisos.
- [ ] **Step 5: Commit** `feat: ulpio update also updates ulpio itself from GitHub Releases`

### Task 6: Bootstrap, CI e release

**Files:**
- Create:
  - `tools/install.ps1`;
  - `.github/workflows/ci.yml`;
  - `.github/workflows/release.yml`;
  - `docs/release.md` (como publicar uma versão).
- Modify: `Cargo.toml` (`version = "0.4.0"`), `README` do repositório (seção "Instalação" com o comando do bootstrap).

**Interfaces:**
- `install.ps1`, compatível com PowerShell 5.1, sem `param()` (roda via `irm | iex`). Em ordem:
  1. `$ErrorActionPreference = 'Stop'`; TLS 1.2 ligado.
  2. A base de download é `$env:ULPIO_INSTALL_BASE` ou `https://github.com/Ulpio/ulpio-cli/releases/latest/download`.
  3. O destino é `"$($env:ULPIO_HOME ?? "$env:LOCALAPPDATA\ulpio")\bin"`, escrito sem `??`, que não existe no 5.1.
  4. Baixa `ulpio.exe` e `ulpio.exe.sha256` para `%TEMP%` e compara com `Get-FileHash`. Se divergir, `throw "SHA256 do ulpio.exe não confere"` sem tocar no destino.
  5. Se `ulpio.exe` já existe no destino, renomeia para `ulpio.exe.old` (funciona com ele em execução) antes de mover o novo.
  6. Acrescenta o diretório ao `Path` do usuário (`[Environment]::SetEnvironmentVariable(..., 'User')`) só se ainda não estiver lá (comparação sem caixa e sem `\` final). Também acrescenta ao `$env:Path` da sessão.
  7. Imprime `ulpio <saída de 'ulpio --version'> instalado em <dir>` e `Exemplo: ulpio install git vscode`.
- `ci.yml`: em `pull_request` e `push` para `main`, roda em `windows-latest` `cargo clippy --release --all-targets -- -D warnings` e `cargo test --release`. Os testes `#[ignore]` não rodam.
- `release.yml`: em `push` de tag `v*`, roda em `windows-latest`:
  1. falha se a tag não for `v` + versão do `Cargo.toml`;
  2. `cargo test --release`;
  3. `cargo build --release`;
  4. gera `ulpio.exe.sha256` (`<hex minúsculo>  ulpio.exe`);
  5. `gh release create $TAG target/release/ulpio.exe ulpio.exe.sha256 tools/install.ps1 --generate-notes`, com `GITHUB_TOKEN` e `permissions: contents: write`.

- [ ] **Step 1:** Escrever o `install.ps1` e testar no host com `ULPIO_HOME` apontando para uma pasta temporária e `ULPIO_INSTALL_BASE` servido por `python -m http.server` sobre uma pasta com o `ulpio.exe` do `target\release` e o `.sha256` gerado. Esperado:
  - o 1º run instala e acrescenta ao PATH;
  - o 2º run não duplica a entrada no PATH;
  - com o `.sha256` adulterado, aparece o erro e o destino fica intacto.

  Ao terminar, remover do `Path` do usuário a entrada do teste.
- [ ] **Step 2:** Validar a sintaxe dos workflows com `gh workflow view` depois do push. Se o `actionlint` existir, rodar também.
- [ ] **Step 3:** `cargo test --release` passa e o clippy não dá avisos (com a versão `0.4.0`).
- [ ] **Step 4: Commit** `build: bootstrap script, CI and release workflow (v0.4.0)`

### Task 7: Pendências do P3 e paralelismo configurável

**Files:**
- Modify:
  - `src/exec/arp.rs` e `src/commands/update.rs` (limpeza do `NoRemove`);
  - `src/commands/remove.rs` (nome inexistente);
  - `src/commands/search.rs` e `src/catalog/index.rs` (aviso de corte);
  - `src/config.rs`, `src/commands/config.rs` e os três comandos que baixam (`downloads`).
- Test: `tests/arp.rs`, `tests/remove_cmd.rs`, `tests/search_cmd.rs`, `tests/config.rs`.

**Interfaces:**
- `pub fn arp::clear_legacy_no_remove(base: &RegKey) -> usize`: apaga `NoRemove` de toda subchave `Ulpio_*` e devolve quantas mudou. `RealSystem` expõe isso como `SystemOps::clear_legacy_no_remove(&self)`, e o `update` chama uma vez por execução, em silêncio.
- `remove`: quando a resolução de um nome dá `Ambiguous` ou `NotFound` e nenhum candidato está no `packages.toml` ou instalado, a falha passa a ser `<nome>: não está instalado nem é gerenciado pelo Ulpio`, sem menu. Com candidatos instalados, o menu continua limitado a eles.
- `search` consulta `SEARCH_LIMIT + 1`. Quando vem o resultado extra, mostra só 30 e termina com `:: mais de 30 resultados; refine a busca`.
- Paralelismo configurável (spec 4: "`ulpio config` … paralelismo"):
  - `Config` ganha `downloads: Option<usize>`;
  - `ulpio config downloads <1..16>|default` grava o valor (`default` volta ao padrão);
  - um valor fora da faixa sai com `erro: downloads precisa estar entre 1 e 16` e exit 1;
  - `install`, `update` e `restore` passam `cfg.downloads.unwrap_or(6)` para `DownloadOptions.concurrency`;
  - `ulpio config` sem argumentos também mostra `downloads = <n>`.

- [ ] **Step 1: Testes**

```rust
// tests/arp.rs
#[test] fn clear_legacy_no_remove_only_touches_ulpio_keys() { /* Ulpio_a com NoRemove, Outro com NoRemove → 1; Outro mantém */ }
// tests/remove_cmd.rs
#[test] fn unknown_name_says_not_installed() { /* "pacote-que-nao-existe" -y → falha com "não está instalado nem é gerenciado", exit 1, sem chooser */ }
// tests/search_cmd.rs
#[test] fn search_says_when_results_are_cut() { /* fixture com 31 matches → 30 linhas + ":: mais de 30 resultados; refine a busca" */ }
// tests/config.rs
#[test] fn downloads_is_validated_and_shown() { /* "downloads 8" → salva Some(8); "downloads 0" → exit 1; "downloads default" → None; sem args mostra "downloads = 6" */ }
```

- [ ] **Step 2:** Rodar os testes novos. Esperado: FAIL.
- [ ] **Step 3:** Implementar.
- [ ] **Step 4:** `cargo test --release` passa e o clippy não dá avisos.
- [ ] **Step 5: Commit** `fix: clear P2 NoRemove flags, clearer remove of unknown names, search cut notice, configurable downloads`

### Task 8: Validação real (manual)

Pré-requisitos: o branch está mergeado na `main` e o autor tornou o `Ulpio/ulpio-cli` **público**. O controlador cria a tag `v0.4.0` **só com o OK do autor** (é publicação) e confere o release gerado pelo workflow: três assets e o `.sha256` batendo.

Lembretes:
- o Sandbox roda elevado (sem UAC);
- o UAC se testa no host, num terminal do usuário;
- avise explicitamente quando for para recusar.

**Files:**
- Create: `tools/sandbox/accept-p4.ps1` (sem interação) e `docs/acceptance/p4-msix-fallback-selfupdate.md`.

- [ ] **Step 1: Sandbox, critério principal da spec (seção 10)**
  1. Bootstrap: `irm https://github.com/Ulpio/ulpio-cli/releases/latest/download/install.ps1 | iex`.
  2. Num terminal **novo**, rodar `ulpio install discord git vscode golang sqlite zen-browser claude-desktop claude-code steam -y`, medir o tempo e comparar com o `times.txt` do P1.
  3. Em seguida, `ulpio` sem nada para atualizar deve responder em poucos segundos.
- [ ] **Step 2: Sandbox, MSIX:**
  - `ulpio install microsoft.windowsterminal -y`: aparece em `Get-AppxPackage` e em `ulpio list`;
  - `ulpio remove microsoft.windowsterminal -y`: some.
  - Se o Sandbox já trouxer o Terminal, usar outro pacote MSIX escolhido por consulta ao índice (`pfns2` com `InstallerType: msix` no manifest).
- [ ] **Step 3: Sandbox, fallback.** Escolher no índice um pacote cujo único instalador seja de tipo sem suporte (ou `exe` sem `Silent` e sem `InstallModes: silent`), instalar com `-y` e conferir `(via winget)` e o pacote instalado. Para ter o winget, rodar antes as linhas de `setup-p2.ps1` que o instalam.
- [ ] **Step 4: Sandbox, dependências.** Escolher no índice um pacote com `PackageDependencies` (por exemplo, um que dependa de `Microsoft.VCRedist.2015+.x64`), instalar e conferir a ordem no plano e as duas entradas em Apps e Recursos.
- [ ] **Step 5: Auto-atualização.**
  1. Num worktree temporário, gerar um build com `version = "0.0.1"` no `Cargo.toml` e copiá-lo sobre `%LOCALAPPDATA%\ulpio\bin\ulpio.exe` no Sandbox.
  2. `ulpio update -y` → `:: ulpio atualizado: 0.0.1 → 0.4.0`.
  3. `ulpio --version` → `0.4.0`.
  4. No próximo comando, o `ulpio.exe.old` some.
- [ ] **Step 6: Host, UAC no fallback.** Pacote de máquina instalado pelo fallback: exatamente 1 UAC. O autor roda no terminal dele.
- [ ] **Step 7: Commit** `docs: P4 acceptance results`
