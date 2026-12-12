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
    // Um diretório no lugar do link novo faz a criação falhar no fim da troca.
    let zip = t.d.path().join("b.zip");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&zip).unwrap());
    z.start_file("tool.exe", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"v2").unwrap();
    z.finish().unwrap();
    let f = |alias: &str| PortableFile { rel_path: Some("tool.exe".into()), alias: alias.into() };
    // O mesmo alias duas vezes: o segundo link não pode ser criado.
    assert!(portable::install(&t.paths, ID, &[f("tool"), f("TOOL")], &zip, true).is_err());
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
