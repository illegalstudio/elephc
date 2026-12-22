//! Purpose:
//! Compiles `php/pricing.php` into a static library with the elephc library API and tells Cargo
//! to link it into this example.
//!
//! Called from:
//! - Cargo, before compiling the example.
//!
//! Key details:
//! - The archive and its C header land in `OUT_DIR`; a compile error fails the build with the
//!   compiler's rendered diagnostics.
//! - The PHP here needs no bridge. A program that does would also link the bridges, for example
//!   from `Compiler::fetch_bridges()` with a released compiler.

use std::path::PathBuf;

use elephc::{ArtifactKind, CompileOptions, Compiler, Source};

/// Builds the PHP static library and emits the link directives for it.
fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let php = manifest.join("php/pricing.php");
    println!("cargo:rerun-if-changed={}", php.display());

    let compiler = Compiler::with_options(
        CompileOptions::new()
            .artifact(ArtifactKind::StaticLibrary)
            .output_dir(&out),
    );
    let output = match compiler.build(&Source::file(&php)) {
        Ok(output) => output,
        Err(failure) => {
            for diagnostic in &failure.diagnostics {
                eprintln!("{}", diagnostic.rendered());
            }
            panic!("compiling {} failed: {failure}", php.display());
        }
    };
    for diagnostic in &output.diagnostics {
        println!("cargo:warning={}", diagnostic.message);
    }
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=pricing");
}
