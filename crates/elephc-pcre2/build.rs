//! Links libpcre2-8 for the shim's own test binaries; generated PHP binaries
//! link it themselves via the `pcre2-8` required library.
fn main() {
    println!("cargo:rustc-link-lib=pcre2-8");
}
