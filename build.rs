fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/tidedesk.ico");
        println!("cargo:rerun-if-changed=packaging/windows-ui.manifest");
        winresource::WindowsResource::new()
            .set_icon("assets/tidedesk.ico")
            .set_manifest_file("packaging/windows-ui.manifest")
            .set("FileDescription", "TideDesk Keyboard Share")
            .set("ProductName", "TideDesk Keyboard Share")
            .set("CompanyName", "TideDesk")
            .compile()
            .expect("compile Windows application resources");
    }
    println!("cargo:rerun-if-changed=src/macos/dialogs.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/macos/dialogs.m")
            .flag("-fobjc-arc")
            .compile("tidedesk_dialogs");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
}
