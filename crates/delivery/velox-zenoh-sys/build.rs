fn main() {
    println!("cargo:rerun-if-changed=csrc/zenoh_shim.c");
    println!("cargo:rerun-if-env-changed=ZENOH_PICO_INCLUDE_DIR");
    println!("cargo:rerun-if-env-changed=ZENOH_PICO_LIB_DIR");
    if std::env::var_os("CARGO_FEATURE_FFI").is_none() {
        return;
    }
    let include = std::env::var("ZENOH_PICO_INCLUDE_DIR")
        .expect("Provide pinned Zenoh-pico include directory");
    let lib = std::env::var("ZENOH_PICO_LIB_DIR")
        .expect("Provide pinned Zenoh-pico static library directory");
    cc::Build::new()
        .file("csrc/zenoh_shim.c")
        .include(include)
        .flag("-std=c11")
        .flag("-D_POSIX_C_SOURCE=200809L")
        .flag("-DZENOH_LINUX")
        .warnings(true)
        .compile("velox_zenoh_shim");
    println!("cargo:rustc-link-search=native={lib}");
    println!("cargo:rustc-link-lib=static=zenohpico");
    println!("cargo:rustc-link-lib=pthread");
}
