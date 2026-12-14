//! Grava no `ulpio.exe` quem ele é (editor, produto, versão), que o Windows mostra nas
//! propriedades, no Gerenciador de Tarefas e na janela do UAC, e o manifest de aplicativo.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=ulpio.exe.manifest");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_language(0x0416) // pt-BR
        .set("CompanyName", "Ulpio Netto")
        .set("ProductName", "Ulpio")
        .set("FileDescription", "Ulpio - gerenciador de pacotes")
        .set("InternalName", "ulpio")
        .set("OriginalFilename", "ulpio.exe")
        .set("LegalCopyright", "Copyright 2026 Ulpio Netto. PolyForm Noncommercial 1.0.0")
        .set_manifest_file("ulpio.exe.manifest");
    res.compile().expect("gravando os recursos do ulpio.exe (precisa do rc.exe do Windows SDK)");
}
