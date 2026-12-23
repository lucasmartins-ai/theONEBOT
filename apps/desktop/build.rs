fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    // The resource compiler only runs on a Windows host.
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set("ProductName", "theONEBOT")
            .set("FileDescription", "theONEBOT")
            .set("LegalCopyright", "Copyright 2026 The theONEBOT Authors. Apache-2.0.")
            .compile()
            .expect("embed the icon in theonebot.exe");
    }
}
