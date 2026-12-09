//! Relay Optics shared-library rpaths published by `optics-app` so `ufm`,
//! `unframed`, and tests find locally built `liboptics_*.so` without requiring
//! `LD_LIBRARY_PATH` (empty during static links).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if let Ok(rpaths) = std::env::var("DEP_OPTICS_APP_RS_RPATHS") {
        let dirs: Vec<&str> = rpaths.split(';').filter(|d| !d.is_empty()).collect();
        if !dirs.is_empty() {
            if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
                println!("cargo:rustc-link-arg=-Wl,--disable-new-dtags");
            }
            for dir in dirs {
                println!("cargo:rustc-link-arg=-Wl,-rpath,{dir}");
            }
        }
    }
}
