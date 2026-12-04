fn main() {
    println!("cargo:rerun-if-changed=build.rs");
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
}
