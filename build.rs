fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_LIBDEFLATE").is_some() {
        assert!(
            std::env::var_os("DEP_LIBDEFLATE_ROOT").is_some(),
            "froot's libdeflate feature requires the bundled libdeflate-sys library"
        );
    }
    if std::env::var_os("CARGO_FEATURE_ZSTD").is_some() {
        println!("cargo:rerun-if-env-changed=ZSTD_SYS_USE_PKG_CONFIG");
        // zstd-sys exports its native build directory only for the bundled
        // build. Its environment override takes precedence over vendored.
        assert!(
            std::env::var_os("ZSTD_SYS_USE_PKG_CONFIG").is_none()
                && std::env::var_os("DEP_ZSTD_ROOT").is_some(),
            "froot's zstd feature requires the bundled zstd-sys library"
        );
    }
    if std::env::var_os("CARGO_FEATURE_LZMA").is_some() {
        assert!(
            std::env::var_os("DEP_LZMA_ROOT").is_some(),
            "froot's lzma feature requires the bundled liblzma-sys library"
        );
    }
}
