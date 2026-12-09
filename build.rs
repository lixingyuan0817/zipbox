fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // Avoid MSVC's PDB size limit without changing dependency or macOS builds.
        println!("cargo::rustc-link-arg-bin=zipbox=/DEBUG:NONE");
    }
}
