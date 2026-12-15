fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/mdm.ico");
        res.set("ProductName", "Media Downloader");
        res.set("FileDescription", "Media Downloader");
        res.set("CompanyName", "Md Omar Faruk");
        let _ = res.compile();
    }
    println!("cargo:rerun-if-changed=assets/mdm.ico");
}
