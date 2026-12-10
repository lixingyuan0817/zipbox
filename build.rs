fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets/AppIcon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/AppIcon.ico");
        resource
            .compile()
            .expect("failed to embed the Windows application icon");
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Avoid MSVC's PDB size limit without changing dependency or macOS builds.
        println!("cargo::rustc-link-arg-bin=zipbox=/DEBUG:NONE");
    }
}
