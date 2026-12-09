fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        let icon_path = std::path::Path::new("../../resources/icons/app.ico");
        if icon_path.exists() {
            res.set_icon(icon_path.to_str().unwrap());
        }
        res.set("ProductName", "Nyan-Q");
        res.set("FileDescription", "Nyan-Q");
        res.set("OriginalFilename", "Nyan-Q.exe");
        res.set("InternalName", "NyanQ");
        res.set("CompanyName", "Nyan-Q contributors");
        res.set("LegalCopyright", "Copyright (c) 2026 Nyan-Q contributors");
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource compile skipped: {e}");
        }
    }
}
