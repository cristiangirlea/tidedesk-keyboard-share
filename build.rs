fn main() {
    println!("cargo:rerun-if-changed=src/macos/dialogs.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/macos/dialogs.m")
            .flag("-fobjc-arc")
            .compile("tidedesk_dialogs");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
}
