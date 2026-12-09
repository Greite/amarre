fn main() {
    println!("cargo:rerun-if-changed=locales");
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico")
            .set("FileDescription", "Amarre")
            .set("ProductName", "Amarre")
            .set("LegalCopyright", "Copyright © 2026 Gauthier Painteaux")
            .set("FileVersion", env!("CARGO_PKG_VERSION"))
            .set("ProductVersion", env!("CARGO_PKG_VERSION"));
        res.compile().expect("compile Windows resources");
    }
}
