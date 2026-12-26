//! Gives the Windows program its icon, and the name and version that Windows
//! shows for it.

fn main() {
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("assets/icon.ico")
        .set("ProductName", "LiquidNote")
        .set("FileDescription", "LiquidNote")
        .set("OriginalFilename", "LiquidNote.exe");
    resource.compile().expect("the program's icon and version could not be added");
}
