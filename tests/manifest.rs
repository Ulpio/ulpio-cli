use std::time::Duration;

use ulpio::catalog::CatalogSource;
use ulpio::catalog::index::CatalogPackage;
use ulpio::catalog::manifest::*;
use ulpio::paths::Paths;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn eff(yaml: &str) -> Vec<EffectiveInstaller> {
    parse_manifest(yaml).unwrap().effective_installers()
}

#[test]
fn discord_inherits_root_scope_and_type() {
    let m = parse_manifest(include_str!("fixtures/manifests/discord.yaml")).unwrap();
    let i = &m.effective_installers()[0];
    assert_eq!(i.installer_type, InstallerType::Exe);
    assert_eq!(i.scope, Some(Scope::User));
    assert!(i.require_explicit_upgrade);
}

#[test]
fn git_has_user_and_machine_x64() {
    let m = parse_manifest(include_str!("fixtures/manifests/git.yaml")).unwrap();
    let x64: Vec<_> = m.effective_installers().into_iter().filter(|i| i.arch == Arch::X64).collect();
    assert_eq!(x64.len(), 2);
    assert!(x64.iter().all(|i| i.elevation == Some(Elevation::ElevatesSelf)));
    assert!(x64.iter().any(|i| i.scope == Some(Scope::User)));
    assert!(x64.iter().any(|i| i.scope == Some(Scope::Machine)));
    assert!(x64.iter().all(|i| i.installer_type == InstallerType::Inno));
    assert!(x64[0].silent.as_deref().unwrap().contains("/VERYSILENT"));
    assert_eq!(x64[0].commands, vec!["git".to_string()]);
}

#[test]
fn sqlite_is_zip_with_portable_aliases() {
    let i = &parse_manifest(include_str!("fixtures/manifests/sqlite.yaml")).unwrap().effective_installers()[0];
    assert_eq!(i.installer_type, InstallerType::Zip);
    assert_eq!(i.nested_type, Some(InstallerType::Portable));
    assert!(i.nested_files.iter().any(|f| f.portable_command_alias.as_deref() == Some("sqlite3")));
}

#[test]
fn zen_switches_and_steam_x86_machine() {
    let z = &eff(include_str!("fixtures/manifests/zen.yaml"))[0];
    assert_eq!(z.installer_type, InstallerType::Nullsoft);
    assert_eq!(z.silent.as_deref(), Some("/S /PreventRebootRequired=true"));
    assert_eq!(z.custom.as_deref(), Some("/DesktopShortcut=false"));
    let s = eff(include_str!("fixtures/manifests/steam.yaml"));
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].arch, Arch::X86);
    assert_eq!(s[0].scope, Some(Scope::Machine));
    assert_eq!(s[0].elevation, Some(Elevation::ElevatesSelf));
}

#[test]
fn claude_has_msix_and_exe() {
    let v = eff(include_str!("fixtures/manifests/claude.yaml"));
    assert!(v.iter().any(|i| i.installer_type == InstallerType::Msix));
    assert!(v.iter().any(|i| i.installer_type == InstallerType::Exe));
}

#[test]
fn all_fixtures_parse_with_sane_installers() {
    for y in [
        include_str!("fixtures/manifests/discord.yaml"),
        include_str!("fixtures/manifests/git.yaml"),
        include_str!("fixtures/manifests/vscode.yaml"),
        include_str!("fixtures/manifests/go.yaml"),
        include_str!("fixtures/manifests/sqlite.yaml"),
        include_str!("fixtures/manifests/zen.yaml"),
        include_str!("fixtures/manifests/claude.yaml"),
        include_str!("fixtures/manifests/claudecode.yaml"),
        include_str!("fixtures/manifests/steam.yaml"),
    ] {
        let m = parse_manifest(y).unwrap();
        let v = m.effective_installers();
        assert!(!v.is_empty(), "{}", m.package_identifier);
        assert!(v.iter().all(|i| i.url.starts_with("http") && i.sha256 != [0; 32]));
    }
}

const MERGE: &str = r#"
PackageIdentifier: A.B
PackageVersion: 1.0
InstallerType: exe
Scope: machine
InstallerSuccessCodes: [3010]
Commands: [rootcmd]
InstallerSwitches:
  Silent: /rootsilent
  Custom: /rootcustom
Installers:
- Architecture: x64
  InstallerUrl: https://e.com/a.exe
  InstallerSha256: 0D03D3B67A2C41335F65BE94A0F7814AF28E1C5D5DAC3F1D525A7F28A63DF856
  InstallerSwitches:
    Silent: /own
- Architecture: arm64
  InstallerType: msi
  Scope: user
  InstallerUrl: https://e.com/b.msi
  InstallerSha256: 0D03D3B67A2C41335F65BE94A0F7814AF28E1C5D5DAC3F1D525A7F28A63DF856
  InstallerSuccessCodes: [1, 2]
  Commands: [own]
"#;

#[test]
fn switches_codes_commands_merge_with_root() {
    let v = eff(MERGE);
    assert_eq!(v.len(), 2);
    assert_eq!(v[0].silent.as_deref(), Some("/own"));
    assert_eq!(v[0].custom.as_deref(), Some("/rootcustom"));
    assert_eq!(v[0].success_codes, vec![3010]);
    assert_eq!(v[0].commands, vec!["rootcmd".to_string()]);
    assert_eq!(v[0].scope, Some(Scope::Machine));
    assert_eq!(v[1].installer_type, InstallerType::Msi);
    assert_eq!(v[1].scope, Some(Scope::User));
    assert_eq!(v[1].success_codes, vec![1, 2]);
    assert_eq!(v[1].commands, vec!["own".to_string()]);
    assert_eq!(v[1].silent.as_deref(), Some("/rootsilent"));
}

#[test]
fn unknown_installer_type_does_not_fail_parsing() {
    let y = MERGE.replace("InstallerType: exe", "InstallerType: quantum");
    let v = eff(&y);
    assert_eq!(v[0].installer_type, InstallerType::Unknown("quantum".into()));
}

#[test]
fn installer_with_invalid_sha_or_arch_is_skipped() {
    let y = MERGE.replace("0D03D3B67A2C41335F65BE94A0F7814AF28E1C5D5DAC3F1D525A7F28A63DF856", "XYZ").replacen(
        "Architecture: arm64",
        "Architecture: mips",
        1,
    );
    assert!(eff(&y).is_empty());
}

fn discord_pkg() -> CatalogPackage {
    let mut hash = [0u8; 32];
    hash.copy_from_slice(&hex::decode("a45c99ea8ccee69cb43c38907519a8bc16c2e9959cd9e9bffae9920b2a9123cd").unwrap());
    CatalogPackage {
        id: "Discord.Discord".into(),
        name: "Discord".into(),
        moniker: None,
        latest_version: "1.0.9270".into(),
        hash,
        arp_versions: Vec::new(),
        tap: None,
    }
}

async fn serve_version_data(srv: &MockServer) {
    Mock::given(method("GET"))
        .and(path("/packages/Discord.Discord/a45c99ea/versionData.mszyml"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(&include_bytes!("fixtures/discord.versionData.mszyml")[..]))
        .mount(srv)
        .await;
}

fn client() -> reqwest::Client {
    reqwest::Client::builder().timeout(Duration::from_secs(5)).build().unwrap()
}

#[tokio::test]
async fn version_entry_found_and_missing() {
    let srv = MockServer::start().await;
    serve_version_data(&srv).await;
    let src = CatalogSource { base_url: srv.uri() };
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let e = fetch_version_entry(&client(), &paths, &src, &discord_pkg()).await.unwrap();
    assert_eq!(e.version, "1.0.9270");
    assert_eq!(e.rel_path, "manifests/d/Discord/Discord/1.0.9270/6469");
    assert_eq!(
        hex::encode(e.sha256),
        "5368d477148ce034258018c5eef513bf8eaff7bcc819d0a28e598b7d608f42ab"
    );
    let mut p = discord_pkg();
    p.latest_version = "9.9.9".into();
    assert!(fetch_version_entry(&client(), &paths, &src, &p).await.is_err());
}

#[tokio::test]
async fn manifest_hash_mismatch_is_rejected_and_not_cached() {
    let srv = MockServer::start().await;
    let yaml = include_bytes!("fixtures/manifests/discord.yaml");
    Mock::given(method("GET"))
        .and(path("/manifests/d/Discord/Discord/1.0.9270/6469"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(&yaml[..]))
        .mount(&srv)
        .await;
    let src = CatalogSource { base_url: srv.uri() };
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let e = VersionEntry {
        version: "1.0.9270".into(),
        rel_path: "manifests/d/Discord/Discord/1.0.9270/6469".into(),
        sha256: [0; 32],
        yaml: None,
    };
    assert!(fetch_manifest(&client(), &paths, &src, &e).await.is_err());
    assert!(!paths.manifest_cache().join(&e.rel_path).exists());
}

#[tokio::test]
async fn manifest_is_cached_and_reused_without_network() {
    use sha2::{Digest, Sha256};
    let srv = MockServer::start().await;
    let yaml = include_bytes!("fixtures/manifests/discord.yaml");
    Mock::given(method("GET"))
        .and(path("/manifests/d/Discord/Discord/1.0.9270/6469"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(&yaml[..]))
        .expect(1)
        .mount(&srv)
        .await;
    let src = CatalogSource { base_url: srv.uri() };
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let e = VersionEntry {
        version: "1.0.9270".into(),
        rel_path: "manifests/d/Discord/Discord/1.0.9270/6469".into(),
        sha256: Sha256::digest(&yaml[..]).into(),
        yaml: None,
    };
    let m = fetch_manifest(&client(), &paths, &src, &e).await.unwrap();
    assert_eq!(m.package_identifier, "Discord.Discord");
    assert!(paths.manifest_cache().join(&e.rel_path).exists());
    // Segunda chamada: o servidor só aceita 1 requisição (verificado ao dropar); cache deve bastar.
    let m2 = fetch_manifest(&client(), &paths, &src, &e).await.unwrap();
    assert_eq!(m2.package_version, m.package_version);
    // Servidor inalcançável: o cache válido basta.
    let dead = CatalogSource { base_url: "http://127.0.0.1:1".into() };
    assert!(fetch_manifest(&client(), &paths, &dead, &e).await.is_ok());
}

#[tokio::test]
async fn rel_path_traversal_is_rejected() {
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let src = CatalogSource { base_url: "http://127.0.0.1:1".into() };
    let e = VersionEntry { version: "1".into(), rel_path: "../../evil".into(), sha256: [0; 32], yaml: None };
    assert!(fetch_manifest(&client(), &paths, &src, &e).await.is_err());
}

#[test]
fn skipped_installers_explains_each_drop() {
    let y = r#"
PackageIdentifier: A.B
PackageVersion: 1
InstallerType: exe
Installers:
- Architecture: x64
  InstallerUrl: https://e.com/a.exe
  InstallerSha256: 0D03D3B67A2C41335F65BE94A0F7814AF28E1C5D5DAC3F1D525A7F28A63DF856
- Architecture: riscv64
  InstallerUrl: https://e.com/b.exe
  InstallerSha256: 0D03D3B67A2C41335F65BE94A0F7814AF28E1C5D5DAC3F1D525A7F28A63DF856
- Architecture: x86
  InstallerUrl: https://e.com/c.exe
  InstallerSha256: nothex
- Architecture: arm64
  InstallerSha256: 0D03D3B67A2C41335F65BE94A0F7814AF28E1C5D5DAC3F1D525A7F28A63DF856
"#;
    let m = parse_manifest(y).unwrap();
    assert_eq!(m.effective_installers().len(), 1);
    assert_eq!(
        m.skipped_installers(),
        vec![
            "instalador #2: arquitetura desconhecida 'riscv64'".to_string(),
            "instalador #3: InstallerSha256 inválido".to_string(),
            "instalador #4: sem InstallerUrl".to_string(),
        ]
    );
    let n = parse_manifest(&y.replace("InstallerType: exe\n", "")).unwrap();
    assert!(n.skipped_installers().contains(&"instalador #1: sem InstallerType".to_string()));
}

#[tokio::test]
async fn corrupt_cache_is_refetched_and_replaced() {
    use sha2::{Digest, Sha256};
    let srv = MockServer::start().await;
    let yaml = include_bytes!("fixtures/manifests/discord.yaml");
    Mock::given(method("GET"))
        .and(path("/manifests/d/Discord/Discord/1.0.9270/6469"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(&yaml[..]))
        .expect(1)
        .mount(&srv)
        .await;
    let src = CatalogSource { base_url: srv.uri() };
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let e = VersionEntry {
        version: "1.0.9270".into(),
        rel_path: "manifests/d/Discord/Discord/1.0.9270/6469".into(),
        sha256: Sha256::digest(&yaml[..]).into(),
        yaml: None,
    };
    let f = paths.manifest_cache().join(&e.rel_path);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(&f, b"garbage").unwrap();
    fetch_manifest(&client(), &paths, &src, &e).await.unwrap();
    assert_eq!(Sha256::digest(std::fs::read(&f).unwrap()).as_slice(), e.sha256);
}

#[test]
fn numeric_looking_versions_keep_original_text() {
    for v in ["2.50", "1.10", "25.00", "1e3"] {
        let m = parse_manifest(&format!("PackageIdentifier: A.B\nPackageVersion: {v}\n")).unwrap();
        assert_eq!(m.package_version, v);
    }
}

#[test]
fn architecture_scalar_text_is_preserved() {
    let m = parse_manifest(
        "PackageIdentifier: A.B\nPackageVersion: 1\nInstallers:\n- Architecture: x64\n  InstallerUrl: https://x/a.exe\n",
    )
    .unwrap();
    assert_eq!(m.installers[0].architecture.as_deref(), Some("x64"));
}

#[tokio::test]
async fn version_data_with_wrong_hash_is_rejected() {
    let srv = MockServer::start().await;
    let mut altered = include_bytes!("fixtures/discord.versionData.mszyml").to_vec();
    let n = altered.len();
    altered[n - 1] ^= 0xff;
    Mock::given(method("GET"))
        .and(path("/packages/Discord.Discord/a45c99ea/versionData.mszyml"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(altered))
        .mount(&srv)
        .await;
    let src = CatalogSource { base_url: srv.uri() };
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    let err = fetch_version_entry(&client(), &paths, &src, &discord_pkg()).await.unwrap_err();
    assert!(format!("{err:#}").contains("SHA256 do versionData diverge"), "{err:#}");
}

#[test]
fn arp_versions_from_root_and_installers() {
    let y = format!("PackageIdentifier: A.B
PackageVersion: 1.0
AppsAndFeaturesEntries:
- DisplayVersion: 1.10
- DisplayName: x
Installers:
- Architecture: x64
  InstallerUrl: https://x/a.exe
  InstallerSha256: {}
  AppsAndFeaturesEntries:
  - DisplayVersion: 1.0.9271.0
  - DisplayVersion: ''
", "00".repeat(32));
    assert_eq!(parse_manifest(&y).unwrap().arp_display_versions(), vec!["1.10", "1.0.9271.0"]);
}

#[test]
fn default_install_location_installer_overrides_root() {
    let y = "PackageIdentifier: A.B
PackageVersion: 1.0
InstallerType: exe
InstallationMetadata:
  DefaultInstallLocation: '%ProgramFiles%\\Root'
Installers:
- Architecture: x64
  InstallerUrl: https://x/a.exe
  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000
  InstallationMetadata:
    DefaultInstallLocation: '%ProgramFiles%\\Own'
- Architecture: x86
  InstallerUrl: https://x/b.exe
  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000
";
    let v = eff(y);
    assert_eq!(v[0].default_install_location.as_deref(), Some(r"%ProgramFiles%\Own"));
    assert_eq!(v[1].default_install_location.as_deref(), Some(r"%ProgramFiles%\Root"));
}

#[test]
fn default_install_location_absent_is_none() {
    let y = "PackageIdentifier: A.B
PackageVersion: 1.0
InstallerType: exe
Installers:
- Architecture: x64
  InstallerUrl: https://x/a.exe
  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000
";
    assert_eq!(eff(y)[0].default_install_location, None);
}

#[test]
fn package_dependencies_are_parsed_and_deduped() {
    let y = "PackageIdentifier: A.B
PackageVersion: 1.0
InstallerType: exe
Dependencies:
  PackageDependencies:
  - PackageIdentifier: Microsoft.VCRedist.2015+.x64
    MinimumVersion: 14.0
Installers:
- Architecture: x64
  InstallerUrl: https://x/a.exe
  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000
  Dependencies:
    PackageDependencies:
    - PackageIdentifier: microsoft.vcredist.2015+.x64
      MinimumVersion: 14.0
- Architecture: arm64
  InstallerUrl: https://x/b.exe
  InstallerSha256: 0000000000000000000000000000000000000000000000000000000000000000
  Dependencies:
    PackageDependencies:
    - PackageIdentifier: Microsoft.VCRedist.2015+.arm64
";
    let m = parse_manifest(y).unwrap();
    let vc = PackageDependency { id: "Microsoft.VCRedist.2015+.x64".into(), minimum_version: Some("14.0".into()) };
    let arm = PackageDependency { id: "Microsoft.VCRedist.2015+.arm64".into(), minimum_version: None };
    assert_eq!(m.package_dependencies(), vec![vc.clone(), arm.clone()]);
    // Cada instalador efetivo leva as da raiz e as próprias.
    let v = m.effective_installers();
    assert_eq!(v[0].package_dependencies, vec![vc.clone()]);
    assert_eq!(v[1].package_dependencies, vec![vc, arm]);
}

#[test]
fn malformed_dependencies_do_not_fail_parsing() {
    let y = "PackageIdentifier: A.B
PackageVersion: 1.0
Dependencies:
  PackageDependencies: oops
Installers: []
";
    assert!(parse_manifest(y).unwrap().package_dependencies().is_empty());
}

/// Gravar o cache é opcional: um erro ali não derruba o pacote.
#[tokio::test]
async fn cache_write_failure_does_not_fail_the_manifest() {
    use sha2::{Digest, Sha256};
    let srv = MockServer::start().await;
    let yaml = include_bytes!("fixtures/manifests/discord.yaml");
    Mock::given(method("GET"))
        .and(path("/manifests/d/Discord/Discord/1.0.9270/6469"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(&yaml[..]))
        .mount(&srv)
        .await;
    let src = CatalogSource { base_url: srv.uri() };
    let d = tempfile::tempdir().unwrap();
    let paths = Paths::with_root(d.path().to_path_buf());
    // Um arquivo no lugar da pasta do cache: create_dir_all falha.
    std::fs::create_dir_all(paths.manifest_cache().parent().unwrap()).unwrap();
    std::fs::write(paths.manifest_cache(), b"x").unwrap();
    let e = VersionEntry {
        version: "1.0.9270".into(),
        rel_path: "manifests/d/Discord/Discord/1.0.9270/6469".into(),
        sha256: Sha256::digest(&yaml[..]).into(),
        yaml: None,
    };
    let m = fetch_manifest(&client(), &paths, &src, &e).await.unwrap();
    assert_eq!(m.package_identifier, "Discord.Discord");
}
