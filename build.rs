fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");

    #[cfg(target_os = "windows")]
    {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("icons/icon.ico");
        resource.set("ProductName", "PDF Toolkit");
        resource.set("FileDescription", "Offline PDF toolkit for Windows");
        resource.set("LegalCopyright", "Copyright (c) 2026 Ahmed Dourari");
        resource.set("OriginalFilename", "pdf-toolkit.exe");
        if let Err(error) = resource.compile() {
            eprintln!("failed to embed Windows resources: {error}");
            std::process::exit(1);
        }
    }
}
