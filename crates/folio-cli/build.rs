fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // The same stack as on Linux: Windows gives the main thread only 1 MB, and
    // odd PDFs make MuPDF go deep.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
}
