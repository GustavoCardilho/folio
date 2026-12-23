fn main() {
    // Windows gives the main thread 1 MB of stack, and 0.5.0 needed more just to
    // open the window: it closed at once. Linux gives 8 MB; ask for the same.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    tauri_build::build();
}
