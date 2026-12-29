fn main() {
    // Estilo "fluent" (o do Windows) sem tema fixo: a janela alterna claro e escuro na hora.
    // Os três idiomas vão embutidos: o build escreve os arquivos que o Slint pede a partir das tabelas
    // do kage-text, as mesmas que o código Rust usa.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent".into())
        .with_default_translation_context(slint_build::DefaultTranslationContext::None)
        .with_bundled_translations(translations());
    slint_build::compile_with_config("ui/app.slint", config).expect("falha ao compilar a interface");

    // Nome e ícone no Gerenciador de Tarefas e no Explorer: "Kage", com o símbolo.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        // Fora da pasta deste programa: sem avisar, o ícone trocado não entraria no .exe.
        println!("cargo:rerun-if-changed=../../assets/brand/kage.ico");
        println!("cargo:rerun-if-changed=build.rs");
        res.set_icon("../../assets/brand/kage.ico");
        res.set("FileDescription", "Kage");
        res.set("ProductName", "Kage");
        // Fornecedor na aba Inicializar do Gerenciador de Tarefas e nas propriedades do arquivo.
        res.set("CompanyName", "Lucas Dias");
        res.compile().expect("falha ao gravar o ícone e o nome no executável");
    }
}

/// `<pasta>/<idioma>/LC_MESSAGES/kage-ui.po`, um por idioma traduzido.
fn translations() -> std::path::PathBuf {
    let root = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("idiomas");
    for language in kage_text::Language::ALL {
        let folder = root.join(language.code()).join("LC_MESSAGES");
        std::fs::create_dir_all(&folder).expect("pasta das traduções");
        let (path, text) = (folder.join("kage-ui.po"), kage_text::po(language));
        // Só grava o que mudou, para não recompilar a janela inteira à toa.
        if std::fs::read_to_string(&path).ok().as_deref() != Some(&text) {
            std::fs::write(&path, text).expect("traduções");
        }
    }
    root
}
