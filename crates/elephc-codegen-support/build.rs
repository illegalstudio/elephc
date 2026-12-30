use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;

fn hash_rust_sources(dir: &Path, state: &mut DefaultHasher) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            hash_rust_sources(&path, state);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let Ok(bytes) = fs::read(&path) else { continue };
            path.hash(state);
            bytes.hash(state);
        }
    }
}

fn main() {
    let mut state = DefaultHasher::new();
    hash_rust_sources(Path::new("src"), &mut state);
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rustc-env=ELEPHC_RUNTIME_BUILD_ID={:016x}", state.finish());

    // Mirror the root crate's bridge bundle index so `bundles` can verify bundles
    // against the checksums the compiler carries (see root build.rs).
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let index = fs::read_to_string("../../release/bridge-bundles.json").unwrap_or_default();
    println!("cargo:rerun-if-changed=../../release/bridge-bundles.json");
    fs::write(out.join("bridge_bundle_index.json"), index).expect("write bridge_bundle_index.json");
}
