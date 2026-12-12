//! Portáteis: os arquivos que o app grava na própria pasta sobrevivem ao update e ao remove, e os
//! comandos em `bin\` são trocados mesmo com o app rodando.

use std::io::Write;
use std::path::{Path, PathBuf};

use ulpio::exec::portable;
use ulpio::paths::Paths;
use ulpio::select::PortableFile;

const ID: &str = "Pub.Tool";

struct T {
    d: tempfile::TempDir,
    paths: Paths,
}

impl T {
    fn new() -> T {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::with_root(d.path().join("ulpio"));
        paths.ensure_dirs().unwrap();
        T { d, paths }
    }
    fn app(&self) -> PathBuf {
        self.paths.apps_dir().join(ID)
    }
    fn bin(&self) -> Vec<String> {
        let mut v: Vec<String> =
            std::fs::read_dir(self.paths.bin_dir()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }
    fn install(&self, alias: &str, files: &[(&str, &[u8])]) -> anyhow::Result<()> {
        let zip = self.d.path().join("a.zip");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
        for (name, data) in files {
            z.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
        let f = PortableFile { rel_path: Some("tool.exe".into()), alias: alias.into() };
        portable::install(&self.paths, ID, &[f], &zip, true)
    }
    fn forget_record(&self) {
        std::fs::remove_file(self.paths.portable_files_dir().join(format!("{ID}.json"))).unwrap();
    }
}

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).unwrap()
}

#[test]
fn update_keeps_what_the_app_saved() {
    let t = T::new();
    t.install("tool", &[("tool.exe", b"v1"), ("tool.dll", b"d1"), ("config.ini", b"padrao"), ("velho.txt", b"x")]).unwrap();
    std::fs::create_dir_all(t.app().join("perfil")).unwrap();
    std::fs::write(t.app().join("perfil/dados.db"), "meus dados").unwrap();
    std::fs::write(t.app().join("config.ini"), "minha config").unwrap();

    t.install("tool", &[("tool.exe", b"v2"), ("tool.dll", b"d2"), ("config.ini", b"padrao novo")]).unwrap();
    assert_eq!(read(t.app().join("tool.exe")), "v2");
    assert_eq!(read(t.app().join("tool.dll")), "d2");
    assert_eq!(read(t.app().join("perfil/dados.db")), "meus dados");
    assert_eq!(read(t.app().join("config.ini")), "minha config");
    assert_eq!(read(t.app().join("config.ini.novo")), "padrao novo");
    assert!(!t.app().join("velho.txt").exists(), "arquivo do pacote antigo");

    // Mais uma versão: a config continua do usuário, sem `.novo.novo`.
    t.install("tool", &[("tool.exe", b"v3"), ("config.ini", b"padrao 3")]).unwrap();
    assert_eq!(read(t.app().join("config.ini")), "minha config");
    assert_eq!(read(t.app().join("config.ini.novo")), "padrao 3");
    assert!(!t.app().join("config.ini.novo.novo").exists());
}

/// Instalado pela v0.5.0 (sem registro dos arquivos): vale a data de gravação.
#[test]
fn update_without_a_record_uses_the_dates() {
    let t = T::new();
    t.install("tool", &[("tool.exe", b"v1"), ("tool.dll", b"d1"), ("velho.txt", b"x")]).unwrap();
    t.forget_record();
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    let f = std::fs::File::create(t.app().join("config.ini")).unwrap();
    (&f).write_all(b"minha config").unwrap();
    f.set_modified(later).unwrap();
    drop(f);
    t.install("tool", &[("tool.exe", b"v2"), ("tool.dll", b"d2")]).unwrap();
    assert_eq!(read(t.app().join("config.ini")), "minha config");
    assert!(!t.app().join("velho.txt").exists());
}

#[test]
fn uninstall_keeps_only_what_the_app_saved() {
    let t = T::new();
    t.install("tool", &[("tool.exe", b"v1"), ("tool.dll", b"d1")]).unwrap();
    std::fs::write(t.app().join("dados.db"), "meus dados").unwrap();
    portable::uninstall(&t.paths, ID).unwrap();
    assert_eq!(read(t.app().join("dados.db")), "meus dados");
    assert!(!t.app().join("tool.exe").exists() && !t.app().join("tool.dll").exists());
    assert!(t.bin().is_empty(), "{:?}", t.bin());

    // Reinstalado: os dados voltam a ser usados. Sem dados, não sobra pasta.
    t.install("tool", &[("tool.exe", b"v1")]).unwrap();
    assert_eq!(read(t.app().join("dados.db")), "meus dados");
    std::fs::remove_file(t.app().join("dados.db")).unwrap();
    portable::uninstall(&t.paths, ID).unwrap();
    assert!(!t.app().exists());
}

/// Um comando que a versão nova não tem mais não continua rodando a antiga.
#[test]
fn renamed_command_leaves_no_old_link() {
    let t = T::new();
    t.install("antigo", &[("tool.exe", b"v1")]).unwrap();
    t.install("novo", &[("tool.exe", b"v2")]).unwrap();
    assert_eq!(t.bin(), ["novo.exe"]);
}

/// O app foi aberto durante o download: a troca funciona, e os próximos comandos também.
#[test]
fn running_command_does_not_break_the_update() {
    let t = T::new();
    let ping = std::fs::read(r"C:\Windows\System32\PING.EXE").unwrap();
    t.install("tool", &[("tool.exe", &ping)]).unwrap();
    let mut child = std::process::Command::new(t.paths.bin_dir().join("tool.exe"))
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let updated = t.install("tool", &[("tool.exe", b"v2")]);
    child.kill().unwrap();
    child.wait().unwrap();
    updated.unwrap();
    assert_eq!(std::fs::read(t.paths.bin_dir().join("tool.exe")).unwrap(), b"v2");
    t.install("tool", &[("tool.exe", b"v3")]).unwrap();
    assert_eq!(t.bin(), ["tool.exe"], "sobra do comando antigo");
    portable::uninstall(&t.paths, ID).unwrap();
    assert!(t.bin().is_empty());
}

/// Falha depois de tirar a versão antiga do lugar: tudo volta, inclusive os comandos e os dados.
#[test]
fn failure_during_the_swap_restores_everything() {
    let t = T::new();
    t.install("tool", &[("tool.exe", b"v1"), ("tool.dll", b"d")]).unwrap();
    std::fs::write(t.app().join("dados.db"), "meus dados").unwrap();
    let before = t.bin();
    let zip = t.d.path().join("b.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    z.start_file("tool.exe", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"v2").unwrap();
    z.finish().unwrap();
    let f = |alias: &str| PortableFile { rel_path: Some("tool.exe".into()), alias: alias.into() };
    // Nome longo demais para o NTFS: o segundo comando falha no fim da troca, com o primeiro já criado.
    assert!(portable::install(&t.paths, ID, &[f("tool"), f(&"x".repeat(300))], &zip, true).is_err());
    assert_eq!(read(t.app().join("tool.exe")), "v1");
    assert_eq!(read(t.app().join("dados.db")), "meus dados");
    assert_eq!(t.bin(), before);
    assert_eq!(std::fs::read_dir(t.paths.apps_dir()).unwrap().count(), 1, "sobras em apps");
}

/// Queda no meio da troca: a pasta antiga (com os dados) volta no próximo comando.
#[test]
fn interrupted_swap_is_recovered() {
    let t = T::new();
    t.install("tool", &[("tool.exe", b"v1")]).unwrap();
    std::fs::write(t.app().join("dados.db"), "meus dados").unwrap();
    std::fs::rename(t.app(), t.paths.apps_dir().join(format!(".old-{ID}-1"))).unwrap();
    t.install("tool", &[("tool.exe", b"v2")]).unwrap();
    assert_eq!(read(t.app().join("dados.db")), "meus dados");
    assert_eq!(read(t.app().join("tool.exe")), "v2");
}

/// Onde a troca v1 → v2 parou, em cada ponto possível.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Crash {
    CommandsAside,
    OldOut,
    NewIn,
}

/// Monta o disco como uma queda o deixaria: o diário gravado e só parte da troca feita.
fn crash_at(t: &T, at: Crash) {
    t.install("tool", &[("tool.exe", b"v1"), ("app.asar", b"a1")]).unwrap();
    std::fs::write(t.app().join("dados.db"), "meus dados").unwrap();
    let (apps, files) = (t.paths.apps_dir(), t.paths.portable_files_dir());
    let (bak, rec) = (apps.join(format!(".bak-{ID}-1")), files.join(format!("{ID}.json")));
    let v1_record = read(&rec);

    // A versão nova e o registro dela, como a troca os prepararia.
    let links = ulpio::exec::portable::owned_links(&t.paths, ID);
    assert_eq!(links.len(), 2, "o exe e o .shim");
    let mut aside = Vec::new();
    for (n, l) in links.iter().enumerate() {
        let to = format!(".ulpio-old-1-{n}-{ID}");
        std::fs::rename(l, t.paths.bin_dir().join(&to)).unwrap();
        aside.push((l.file_name().unwrap().to_string_lossy().into_owned(), to));
    }
    let aside = serde_json::to_string(&aside).unwrap();
    std::fs::rename(t.app(), &bak).unwrap();
    std::fs::create_dir(t.app()).unwrap();
    for (n, d) in [("tool.exe", "v2"), ("app.asar", "a2")] {
        std::fs::write(t.app().join(n), d).unwrap();
    }
    let v2_record = serde_json::to_string(&ulpio::exec::portable_files::snapshot(&t.app()).unwrap()).unwrap();
    std::fs::hard_link(bak.join("dados.db"), t.app().join("dados.db")).unwrap();
    std::fs::write(&rec, v1_record).unwrap();
    let journal = format!(r#"{{"old":".bak-{ID}-1","aside":{aside},"moves":[],"record":{v2_record}}}"#);
    std::fs::write(files.join(format!("{ID}.swap")), journal).unwrap();
    if at != Crash::NewIn {
        std::fs::remove_dir_all(t.app()).unwrap();
    }
    if at == Crash::CommandsAside {
        std::fs::rename(&bak, t.app()).unwrap();
    }
}

/// Depois de uma queda, os arquivos do programa não viram "do usuário": nada de exe novo com o
/// resto antigo.
#[test]
fn crash_during_the_swap_never_mixes_versions() {
    for at in [Crash::CommandsAside, Crash::OldOut, Crash::NewIn] {
        let t = T::new();
        crash_at(&t, at);
        t.install("tool", &[("tool.exe", b"v3"), ("app.asar", b"a3")]).unwrap();
        assert_eq!(read(t.app().join("tool.exe")), "v3", "{at:?}");
        assert_eq!(read(t.app().join("app.asar")), "a3", "{at:?}");
        assert_eq!(read(t.app().join("dados.db")), "meus dados", "{at:?}");
        assert!(!t.app().join("app.asar.novo").exists(), "{at:?}");
        assert_eq!(std::fs::read_dir(t.paths.apps_dir()).unwrap().count(), 1, "sobras: {at:?}");
        assert_eq!(std::fs::read_dir(t.paths.portable_files_dir()).unwrap().count(), 1, "diário: {at:?}");
        assert_eq!(t.bin(), ["tool.exe", "tool.shim"], "{at:?}");
    }
}

/// O próximo comando do Ulpio, qualquer que seja, devolve o app que a queda tirou do lugar.
#[test]
fn any_command_recovers_an_interrupted_swap() {
    for at in [Crash::CommandsAside, Crash::OldOut] {
        let t = T::new();
        crash_at(&t, at);
        portable::recover_all(&t.paths);
        assert_eq!(read(t.app().join("tool.exe")), "v1", "{at:?}");
        assert_eq!(read(t.app().join("dados.db")), "meus dados");
        assert_eq!(t.bin(), ["tool.exe", "tool.shim"], "{at:?}");
        // E o registro da v1 continua valendo.
        t.install("tool", &[("tool.exe", b"v3")]).unwrap();
        assert!(!t.app().join("app.asar").exists(), "{at:?}");
    }
}

/// Outro pacote instalado ao mesmo tempo (ou depois da queda) não apaga os comandos guardados.
#[test]
fn another_install_keeps_the_commands_set_aside() {
    let t = T::new();
    crash_at(&t, Crash::OldOut);
    let exe = t.d.path().join("x.exe");
    std::fs::write(&exe, "outro").unwrap();
    portable::install(&t.paths, "Pub.Outro", &[PortableFile { rel_path: None, alias: "outro".into() }], &exe, false).unwrap();
    portable::recover_all(&t.paths);
    assert_eq!(t.bin(), ["outro.exe", "tool.exe", "tool.shim"]);
}

/// Parte da versão anterior ficou presa (em uso) depois da troca: é lixo, não volta num reinstall.
#[test]
fn leftover_of_a_finished_swap_is_not_restored() {
    let t = T::new();
    t.install("tool", &[("tool.exe", b"v1"), ("app.asar", b"a1")]).unwrap();
    portable::uninstall(&t.paths, ID).unwrap();
    let bak = t.paths.apps_dir().join(format!(".bak-{ID}-1"));
    std::fs::create_dir(&bak).unwrap();
    std::fs::write(bak.join("app.asar"), "a1").unwrap();
    t.install("tool", &[("tool.exe", b"v9"), ("app.asar", b"a9")]).unwrap();
    assert_eq!(read(t.app().join("app.asar")), "a9");
    assert!(!bak.exists());
}

fn junction(link: &Path, target: &Path) {
    let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(ok.status.success(), "{ok:?}");
}

/// Pasta de dados em outro lugar, por junção: continua no lugar no update, na falha e no remove.
#[test]
fn user_junctions_survive() {
    let t = T::new();
    let data = t.d.path().join("outro-disco");
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("dados.db"), "meus dados").unwrap();
    t.install("tool", &[("tool.exe", b"v1")]).unwrap();
    junction(&t.app().join("data"), &data);
    let linked = || read(t.app().join("data/dados.db"));

    // A versão nova traz uma pasta com o mesmo nome.
    t.install("tool", &[("tool.exe", b"v2"), ("data/padrao.ini", b"p")]).unwrap();
    assert_eq!(linked(), "meus dados");
    assert_eq!(read(t.app().join("data.novo/padrao.ini")), "p");
    assert!(!data.join("padrao.ini").exists());
    t.install("tool", &[("tool.exe", b"v3"), ("data/padrao.ini", b"p3")]).unwrap();
    assert_eq!(linked(), "meus dados");

    let zip = t.d.path().join("a.zip");
    let f = |alias: &str| PortableFile { rel_path: Some("tool.exe".into()), alias: alias.into() };
    assert!(portable::install(&t.paths, ID, &[f("tool"), f(&"x".repeat(300))], &zip, true).is_err());
    assert_eq!((read(t.app().join("tool.exe")), linked()), ("v3".into(), "meus dados".into()));

    portable::uninstall(&t.paths, ID).unwrap();
    assert_eq!(linked(), "meus dados");
    assert!(!t.app().join("tool.exe").exists());
    assert_eq!(read(data.join("dados.db")), "meus dados");
}

/// O mesmo comando declarado duas vezes no pacote: vale o último, como na v0.5.0.
#[test]
fn repeated_command_uses_the_last_one() {
    let t = T::new();
    t.install("tool", &[("tool.exe", b"v1"), ("b/outro.exe", b"o1")]).unwrap();
    let f = |rel: &str, alias: &str| PortableFile { rel_path: Some(rel.into()), alias: alias.into() };
    portable::install(&t.paths, ID, &[f("tool.exe", "tool"), f("b/outro.exe", "TOOL")], &t.d.path().join("a.zip"), true).unwrap();
    assert_eq!(t.bin().len(), 1);
    assert_eq!(read(t.paths.bin_dir().join("tool.exe")), "o1");
}
