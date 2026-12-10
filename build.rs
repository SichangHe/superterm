//! Compiles the C shim against `data/vt` (built by `scripts/build-vt.sh`) and links libghostty-vt.
use std::path::PathBuf;

fn main() {
    let vt =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it")).join("data/vt");
    assert!(vt.join("lib").exists(), "run scripts/build-vt.sh first");
    cc::Build::new()
        .file("shim/vt_shim.c")
        .include(vt.join("include"))
        .warnings(true)
        .compile("vt_shim");
    println!("cargo:rustc-link-search=native={}/lib", vt.display());
    println!("cargo:rustc-link-lib=dylib=ghostty-vt");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}/lib", vt.display());
    println!("cargo:rerun-if-changed=shim/vt_shim.c");
}
