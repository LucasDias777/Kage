fn main() {
    // Nome e fornecedor nas propriedades da DLL, como nos dois programas do Kage: quem a encontrar carregada
    // no Explorer sabe de onde ela veio.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set("FileDescription", "Kage - barra de tarefas do Windows 11");
        res.set("ProductName", "Kage");
        res.set("CompanyName", "Lucas Dias");
        res.compile().expect("falha ao gravar o nome na DLL");
    }
}
