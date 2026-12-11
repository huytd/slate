//! Locate and link libghostty-vt (pinned 1.1.0).
//!
//! Resolution order:
//! 1. `GHOSTTY_VT_LIB_DIR` — a directory containing only `libghostty-vt.a`
//!    (e.g. from a `zig build -Demit-lib-vt` source build; see
//!    `README.md (Terminal backend section)`).
//! 2. `vendor/libghostty-vt/macos-arm64_x86_64/` inside this repo, if present.
//! 3. macOS only: download the pinned prebuilt XCFramework from
//!    release.files.ghostty.org (SHA-256 verified) into
//!    `target/ghostty-vt-cache/` and link its macOS slice.
//!
//! Linux has no prebuilt static archive published, so (1) or a system
//! install in /usr/local/lib or /usr/lib is required there.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::Digest;

const VERSION: &str = "1.1.0";
const MAC_URL: &str =
    "https://release.files.ghostty.org/libghostty-vt/1.1.0/ghostty-vt-1.1.0.xcframework.zip";
const MAC_ZIP_SHA256: &str = "b5f38b438b152a9814ecb17b97b8303e61a56533613034f4486af4395def236a";
const MAC_LIB_ENTRY: &str = "ghostty-vt.xcframework/macos-arm64_x86_64/libghostty-vt.a";

fn link(dir: &Path) {
    println!("cargo:rustc-link-search=native={}", dir.display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("linux") {
        for l in ["m", "dl", "pthread"] {
            println!("cargo:rustc-link-lib={l}");
        }
    }
    println!("cargo:rerun-if-changed={}", dir.join("libghostty-vt.a").display());
}

fn download(url: &str, dest: &Path) -> bool {
    let st = Command::new("curl")
        .args(["-fsSL", "-o", &dest.to_string_lossy(), url])
        .status();
    matches!(st, Ok(s) if s.success()) && dest.exists()
}

fn sha256_hex(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = sha2::Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn macos_lib_dir(manifest: &Path) -> Option<PathBuf> {
    let cache = manifest.join("target").join(format!("ghostty-vt-cache-{VERSION}"));
    let slice = cache.join("macos-arm64_x86_64");
    let lib = slice.join("libghostty-vt.a");
    if lib.exists() {
        return Some(slice);
    }
    std::fs::create_dir_all(&cache).ok()?;
    let zip_path = cache.join("ghostty-vt.xcframework.zip");
    if !zip_path.exists() {
        eprintln!("slate: downloading libghostty-vt {VERSION} from {MAC_URL}");
        if !download(MAC_URL, &zip_path) {
            eprintln!("slate: download failed; set GHOSTTY_VT_LIB_DIR to a directory containing libghostty-vt.a");
            return None;
        }
    }
    match sha256_hex(&zip_path) {
        Ok(sum) if sum == MAC_ZIP_SHA256 => {}
        Ok(sum) => {
            eprintln!("slate: libghostty-vt checksum mismatch (got {sum}, want {MAC_ZIP_SHA256}); refusing to link");
            return None;
        }
        Err(e) => {
            eprintln!("slate: cannot read downloaded libghostty-vt: {e}");
            return None;
        }
    }
    let file = std::fs::File::open(&zip_path).ok()?;
    let mut zip = zip::ZipArchive::new(file).ok()?;
    let mut entry = zip.by_name(MAC_LIB_ENTRY).ok()?;
    std::fs::create_dir_all(&slice).ok()?;
    let mut out = std::fs::File::create(&lib).ok()?;
    std::io::copy(&mut entry, &mut out).ok()?;
    Some(slice)
}

fn main() {
    println!("cargo:rerun-if-env-changed=GHOSTTY_VT_LIB_DIR");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());

    if let Ok(dir) = std::env::var("GHOSTTY_VT_LIB_DIR") {
        link(&PathBuf::from(dir));
        return;
    }
    let vendored = manifest.join("vendor/libghostty-vt/macos-arm64_x86_64");
    if vendored.join("libghostty-vt.a").exists() {
        link(&vendored);
        return;
    }
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("apple-darwin") {
        match macos_lib_dir(&manifest) {
            Some(dir) => link(&dir),
            None => panic!(
                "libghostty-vt {VERSION} not available: download failed or checksum mismatch. \
                 Set GHOSTTY_VT_LIB_DIR to a directory containing libghostty-vt.a \
                 (see README.md (Terminal backend section))."
            ),
        }
    } else if target.contains("linux") {
        for dir in ["/usr/local/lib", "/usr/lib"] {
            if Path::new(dir).join("libghostty-vt.a").exists() || Path::new(dir).join("libghostty-vt.so").exists() {
                link(Path::new(dir));
                return;
            }
        }
        panic!(
            "libghostty-vt not found on this Linux system. Build it with \
             `zig build -Demit-lib-vt` (see README.md (Terminal backend section)) and set \
             GHOSTTY_VT_LIB_DIR to its lib directory (containing only libghostty-vt.a)."
        );
    } else {
        panic!(
            "libghostty-vt: unsupported target {target}. Set GHOSTTY_VT_LIB_DIR to a \
             directory containing libghostty-vt.a (see README.md (Terminal backend section))."
        );
    }
}
