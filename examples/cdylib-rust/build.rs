//! Links the elephc-generated static library and its Rust bindings.
//!
//! `run.sh` compiles `auth.php` first, which writes `libauth.a` and `libauth.rs`
//! next to this manifest. The generated module is included by `src/main.rs`.

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    println!("cargo:rustc-link-search=native={manifest}");
    println!("cargo:rustc-link-lib=static=auth");
    println!("cargo:rerun-if-changed=libauth.a");
    println!("cargo:rerun-if-changed=libauth.rs");

    // Linux and Android need libm explicitly; Darwin's libSystem carries it.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        println!("cargo:rustc-link-lib=dylib=m");
    }
}
