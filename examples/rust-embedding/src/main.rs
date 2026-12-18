//! Purpose:
//! Shows a Rust program compiling PHP with the elephc library API: a toolchain preflight, a
//! check that reports a source error, an executable built from in-memory code, and a static library built from a
//! file.
//!
//! Called from:
//! - `cargo run` inside `examples/rust-embedding`.
//!
//! Key details:
//! - Outputs go to `out/` beside this example; nothing the compiler reports is printed by the
//!   compiler itself, the program decides what to show.

use std::path::Path;
use std::process::{Command, ExitCode};

use elephc::{ArtifactKind, CompileFailure, CompileOptions, Compiler, Source};

/// Runs the three demonstrations and exits non-zero when one of them fails unexpectedly.
fn main() -> ExitCode {
    let example_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out_dir = example_dir.join("out");
    match run(example_dir, &out_dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("compilation failed ({:?}):", failure.kind);
            for diagnostic in &failure.diagnostics {
                eprintln!("  {diagnostic}");
            }
            ExitCode::FAILURE
        }
    }
}

/// Checks the toolchain and broken code, builds and runs an executable, then builds a static
/// library.
fn run(example_dir: &Path, out_dir: &Path) -> Result<(), CompileFailure> {
    // 0. The tools a build needs, checked before compiling anything.
    let preflight = Compiler::new().preflight();
    if !preflight.is_ready() {
        for problem in preflight.problems() {
            println!("missing {} ({}): {:?}", problem.role, problem.tool, problem.problem);
        }
    }
    println!("toolchain for {}: ready = {}", preflight.target, preflight.is_ready());

    // 1. A source error comes back as a value with its location.
    let broken = Source::code_at("<?php\necho 'missing semicolon'\necho 2;\n", example_dir.join("broken.php"));
    match Compiler::new().check(&broken) {
        Ok(_) => println!("unexpected: the broken program type-checked"),
        Err(failure) => {
            let error = failure.error().expect("a failure carries its error");
            println!("check reported {:?} at line {:?}: {}", failure.kind, error.line, error.message);
        }
    }

    // 2. An executable from in-memory code, written into out/.
    let program = Source::code_at(
        "<?php\nfunction square(int $n): int { return $n * $n; }\necho 'square(12) = ', square(12), PHP_EOL;\n",
        example_dir.join("square.php"),
    );
    let executable = Compiler::with_options(CompileOptions::new().output_dir(out_dir)).build(&program)?;
    let path = executable.artifact.expect("a build reports its artifact");
    let run = Command::new(&path).output().expect("run the compiled program");
    print!("{} printed: {}", path.display(), String::from_utf8_lossy(&run.stdout));

    // 3. A static library and its C header from a PHP file.
    let library = Compiler::with_options(
        CompileOptions::new()
            .artifact(ArtifactKind::StaticLibrary)
            .output_dir(out_dir),
    )
    .build(&Source::file(example_dir.join("php/greet.php")))?;
    println!(
        "static library {} with header {}",
        library.artifact.expect("a build reports its artifact").display(),
        library.header.expect("a library build reports its header").display()
    );
    for diagnostic in executable.diagnostics.iter().chain(&library.diagnostics) {
        println!("compiler said: {diagnostic}");
    }
    Ok(())
}
