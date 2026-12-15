//! Windows only: embed the app icon and version info in quack-overlay.exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/quack.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/quack.ico")
        .set("ProductName", "Quack")
        .set("FileDescription", "Quack, the QA test card")
        .set("InternalName", "quack-overlay");
    if let Err(e) = res.compile() {
        // Without a resource compiler (cargo check from another OS) the build still works, just with no icon.
        if cfg!(windows) {
            panic!("could not embed the Windows icon: {e}");
        }
        println!("cargo:warning=no Windows icon embedded: {e}");
    }
}
