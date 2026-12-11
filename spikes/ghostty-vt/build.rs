use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    // Directory containing libghostty-vt.a. Set GHOSTTY_VT_LIB_DIR to:
    //  - the macos-arm64_x86_64 slice of the prebuilt XCFramework
    //    (ghostty-vt-<version>.xcframework), or
    //  - a directory containing ONLY libghostty-vt.a from a source build
    //    (if the .dylib sits beside it, ld picks the dylib and the binary
    //    then needs @rpath/libghostty-vt.1.dylib at runtime).
    // Defaults to ../xc/... relative to this crate (the original spike layout).
    let dir = std::env::var("GHOSTTY_VT_LIB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest.join("../xc/ghostty-vt.xcframework/macos-arm64_x86_64"));
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
    println!("cargo:rerun-if-env-changed=GHOSTTY_VT_LIB_DIR");
    println!("cargo:rerun-if-changed={}/libghostty-vt.a", dir.display());
}
