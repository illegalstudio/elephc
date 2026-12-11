//! Purpose:
//! End-to-end tests of the library API (`elephc::Compiler`): checking, EIR, assembly and
//! artifact builds from files and in-memory code, with every message returned as a value.
//!
//! Called from:
//! - `cargo test --test integration library_api_tests::` through Rust's test harness.
//!
//! Key details:
//! - The compiler runs in this test process, as an embedding program would run it; nothing it
//!   reports may reach the process streams, and a failure must return instead of exiting.
//! - Builds target the host and run the produced program; outputs go to a per-test directory.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use elephc::{
    ArtifactKind, CompileOptions, Compiler, FailureKind, Mode, Severity, Source, Target,
};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

/// Creates an empty directory unique to one test, across threads and processes.
fn test_dir(name: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "elephc_library_api_{name}_{}_{id}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create the test directory");
    dir
}

/// Checking valid in-memory code succeeds and writes nothing.
#[test]
fn check_accepts_valid_code_and_writes_nothing() {
    let dir = test_dir("check_ok");
    let source = Source::code_at("<?php echo strlen('abc');", dir.join("main.php"));
    let output = Compiler::new().check(&source).expect("valid code checks");
    assert!(output.artifact.is_none() && output.assembly.is_none() && output.ir.is_none());
    assert_eq!(fs::read_dir(&dir).expect("read the test directory").count(), 0);
    let _ = fs::remove_dir_all(&dir);
}

/// A source error is returned with its kind, file, line and column instead of exiting.
#[test]
fn source_errors_are_returned_with_their_location() {
    let dir = test_dir("check_error");
    let path = dir.join("broken.php");
    fs::write(&path, "<?php\n$x = 1;\n$y = ;\n").expect("write the fixture");
    let failure = Compiler::new()
        .check(&Source::file(&path))
        .expect_err("a syntax error must fail");
    assert_eq!(failure.kind, FailureKind::Source);
    let error = failure.error().expect("the failure carries its error");
    assert_eq!(error.severity, Severity::Error);
    assert_eq!(error.line, Some(3));
    assert!(error.column.is_some());
    assert_eq!(error.file.as_deref(), Some(path.as_path()));
    assert!(error.rendered().contains("broken.php:3:"), "{}", error.rendered());
    let _ = fs::remove_dir_all(&dir);
}

/// The EIR text is returned in the output rather than printed.
#[test]
fn emit_ir_returns_the_program_text() {
    let output = Compiler::new()
        .compile(&Source::code("<?php function twice(int $n): int { return $n * 2; } echo twice($argc);"), Mode::Ir)
        .expect("EIR lowering succeeds");
    let ir = output.ir.expect("the EIR text is returned");
    assert!(ir.contains("twice"), "{ir}");
}

/// An assembly-only run writes the assembly into the output directory and stops there.
#[test]
fn emit_assembly_writes_into_the_output_directory() {
    let dir = test_dir("asm");
    let out = dir.join("out");
    let compiler = Compiler::with_options(CompileOptions::new().output_dir(&out));
    let output = compiler
        .emit_assembly(&Source::code_at("<?php echo 'hi';", dir.join("hello.php")))
        .expect("assembly generation succeeds");
    let assembly = output.assembly.expect("the assembly path is reported");
    assert_eq!(assembly, out.join("hello.s"));
    assert!(assembly.is_file());
    assert!(output.artifact.is_none());
    let _ = fs::remove_dir_all(&dir);
}

/// Options the command line refuses together are refused with the same message.
#[test]
fn incompatible_options_are_a_configuration_failure() {
    let options = CompileOptions::new()
        .target(Target::parse("ios-arm64").expect("ios-arm64 is a target"))
        .artifact(ArtifactKind::Executable);
    let failure = Compiler::with_options(options)
        .build(&Source::code("<?php echo 1;"))
        .expect_err("iOS executables are refused");
    assert_eq!(failure.kind, FailureKind::Configuration);
    assert!(failure.to_string().contains("iOS targets do not emit standalone executables"));
}

/// An output path that is one of the build's own intermediates, or the logical path of
/// in-memory code when a file is there, is refused before anything is written, as for a file.
#[test]
fn in_memory_builds_refuse_colliding_outputs() {
    let dir = test_dir("collisions");
    let failure = Compiler::with_options(CompileOptions::new().output_file(dir.join("app.o")))
        .build(&Source::code_at("<?php echo 1;", dir.join("app.php")))
        .expect_err("the binary cannot replace the object it links");
    assert_eq!(failure.kind, FailureKind::Io);
    assert!(failure.to_string().contains("both the object and the binary"), "{failure}");

    let saved = dir.join("saved.php");
    fs::write(&saved, "<?php echo 'saved';").expect("write the saved source");
    let failure = Compiler::with_options(CompileOptions::new().output_file(&saved))
        .build(&Source::code_at("<?php echo 'edited';", &saved))
        .expect_err("the binary cannot replace the source file");
    assert_eq!(failure.kind, FailureKind::Io);
    assert!(failure.to_string().contains("it is the source file"), "{failure}");
    assert_eq!(fs::read_to_string(&saved).expect("the source survives"), "<?php echo 'saved';");
    let _ = fs::remove_dir_all(&dir);
}

/// A host executable built from in-memory code runs and prints its output; compiler warnings
/// are returned as diagnostics.
#[test]
fn build_produces_a_runnable_executable() {
    let dir = test_dir("build_exe");
    let out = dir.join("bin");
    let compiler = Compiler::with_options(CompileOptions::new().output_dir(&out));
    let output = compiler
        .build(&Source::code_at("<?php echo 'sum=' . (20 + $argc);", dir.join("app.php")))
        .expect("the executable builds");
    let artifact = output.artifact.expect("the executable path is reported");
    assert_eq!(artifact, out.join("app"));
    let run = Command::new(&artifact).output().expect("run the executable");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "sum=21");
    let _ = fs::remove_dir_all(&dir);
}

/// A static library build reports the archive and its C header.
#[test]
fn build_static_library_reports_archive_and_header() {
    let dir = test_dir("build_staticlib");
    let options = CompileOptions::new()
        .artifact(ArtifactKind::StaticLibrary)
        .output_dir(dir.join("lib"));
    let source = Source::code_at(
        "<?php #[Export] function add(int $a, int $b): int { return $a + $b; }",
        dir.join("math.php"),
    );
    let output = Compiler::with_options(options).build(&source).expect("the archive builds");
    let archive = output.artifact.expect("the archive path is reported");
    let header = output.header.expect("the header path is reported");
    assert_eq!(archive, dir.join("lib").join("libmath.a"));
    assert!(archive.is_file() && header.is_file());
    let header_text = fs::read_to_string(&header).expect("read the header");
    assert!(header_text.contains("add"), "{header_text}");
    let _ = fs::remove_dir_all(&dir);
}

/// Compilations in one process do not leak state into each other: a strict-PHP refusal, a
/// different PHP profile and a library kind in between leave a plain compilation unchanged.
#[test]
fn consecutive_compilations_do_not_share_state() {
    let code = "<?php function f(int $x): int { return $x + 1; } echo f($argc), PHP_VERSION_ID > 0 ? 'y' : 'n';";
    let plain = || {
        Compiler::new()
            .emit_ir(&Source::code(code))
            .expect("the plain program lowers")
            .ir
            .expect("EIR text")
    };
    let before = plain();
    let extension = Source::code("<?php $p = ptr_null(); echo ptr_is_null($p) ? 'null' : 'set';");
    let strict = Compiler::with_options(CompileOptions::new().strict_php(true).php_version("8.1"))
        .check(&extension);
    assert!(strict.is_err(), "strict PHP must refuse an elephc extension");
    Compiler::new()
        .check(&extension)
        .expect("strict mode must not outlive the compilation that asked for it");
    let library = Compiler::with_options(
        CompileOptions::new().artifact(ArtifactKind::StaticLibrary).php_version("8.0"),
    )
    .emit_ir(&Source::code(code));
    assert!(library.is_ok());
    assert_eq!(plain(), before);
}

/// Several compilations run in parallel from different threads, each with its own result.
#[test]
fn parallel_compilations_stay_separate() {
    let handles: Vec<_> = (0..4)
        .map(|index| {
            std::thread::spawn(move || {
                let code = format!("<?php function value_{index}(): int {{ return {index}; }} echo value_{index}();");
                Compiler::new()
                    .emit_ir(&Source::code(code))
                    .expect("each program lowers")
                    .ir
                    .expect("EIR text")
            })
        })
        .collect();
    for (index, handle) in handles.into_iter().enumerate() {
        let ir = handle.join().expect("the compiling thread finishes");
        assert!(ir.contains(&format!("value_{index}")), "{ir}");
        for other in (0..4).filter(|other| *other != index) {
            assert!(!ir.contains(&format!("value_{other}")), "compilation {index} saw {other}");
        }
    }
}

/// A program that needs a bridge library fails with `MissingBridge` when bridges are disabled,
/// and an explicit directory without the archive is named in the error.
#[test]
fn missing_bridges_are_reported_with_where_they_were_looked_for() {
    let dir = test_dir("missing_bridge");
    let source = Source::code_at("<?php echo hash('sha256', 'abc');", dir.join("digest.php"));
    let disabled = Compiler::with_options(
        CompileOptions::new()
            .output_dir(dir.join("out"))
            .bridges(elephc::Bridges::Disabled),
    )
    .build(&source)
    .expect_err("the crypto bridge is unavailable");
    assert_eq!(disabled.kind, FailureKind::MissingBridge);
    assert!(disabled.to_string().contains("libelephc_crypto.a"), "{disabled}");

    let empty = dir.join("no-bridges-here");
    fs::create_dir_all(&empty).expect("create the empty bridge directory");
    let missing = Compiler::with_options(
        CompileOptions::new()
            .output_dir(dir.join("out"))
            .bridges(elephc::Bridges::directory(&empty)),
    )
    .build(&source)
    .expect_err("the directory has no crypto bridge");
    assert_eq!(missing.kind, FailureKind::MissingBridge);
    assert!(missing.to_string().contains(&empty.display().to_string()), "{missing}");
    let _ = fs::remove_dir_all(&dir);
}

/// Preflight for the host lists the assembler and linker a build runs, finds them on a machine
/// that runs these tests, and adds the archiver only for a static library.
#[test]
fn preflight_reports_the_tools_a_build_needs() {
    let executable = Compiler::new().preflight();
    assert!(executable.is_ready(), "missing: {:?}", executable.problems().collect::<Vec<_>>());
    let roles: Vec<&str> = executable.checks.iter().map(|check| check.role.as_str()).collect();
    assert!(roles.starts_with(&["assembler", "linker"]), "{roles:?}");
    assert!(!roles.contains(&"archiver"));

    let library = Compiler::with_options(
        CompileOptions::new().artifact(elephc::ArtifactKind::StaticLibrary),
    )
    .preflight();
    assert!(library.checks.iter().any(|check| check.role == "archiver"));
}

/// With the default `Bridges::Auto`, a compiler built from its source tree links a program that
/// needs a bridge (hashing, through `elephc_crypto`) from that tree's build output.
#[test]
fn auto_bridges_link_from_the_compiler_source_tree() {
    stage_source_tree_crypto();
    let dir = test_dir("auto_bridges");
    let source = Source::code_at("<?php echo hash('crc32b', 'elephc');", dir.join("digest.php"));
    let output = Compiler::with_options(CompileOptions::new().output_dir(dir.join("out")))
        .build(&source)
        .unwrap_or_else(|failure| panic!("the crypto bridge should link: {failure}"));
    let binary = output.artifact.expect("an executable");
    let run = std::process::Command::new(&binary).output().expect("run the program");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "94af1b2a");
    let _ = fs::remove_dir_all(&dir);
}

/// Puts the crypto bridge where a source build of this compiler leaves it, which is where
/// `Bridges::Auto` looks.
///
/// A checkout already has it there, or `Bridges::Auto` builds it on demand. An archived CI
/// shard runs these tests beside a fresh checkout whose `target/` is empty, and may not run
/// cargo, so the copy that came with the same build is staged there. Its modification time is
/// set to now, so the compiler does not take the sources checked out earlier for newer and
/// try to rebuild it.
fn stage_source_tree_crypto() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut output = match std::env::var_os("CARGO_TARGET_DIR").filter(|dir| !dir.is_empty()) {
        Some(dir) => root.join(dir),
        None => root.join("target"),
    };
    // Cargo puts a build for an explicit target under its triple, and the lookup follows it.
    if let Some(triple) = std::env::var_os("CARGO_BUILD_TARGET").filter(|triple| !triple.is_empty()) {
        let triple = std::path::PathBuf::from(triple);
        match triple.extension().filter(|extension| *extension == "json") {
            Some(_) => output.push(triple.file_stem().expect("a target specification has a name")),
            None => output.push(triple),
        }
    }
    let staged = output.join("debug").join("libelephc_crypto.a");
    if staged.is_file() || output.join("release").join("libelephc_crypto.a").is_file() {
        return;
    }
    let built = built_bridge_dir().join("libelephc_crypto.a");
    if !built.is_file() {
        return;
    }
    fs::create_dir_all(output.join("debug")).expect("create the source tree's Cargo output");
    let partial = output.join("debug").join(format!("libelephc_crypto.a.{}.partial", std::process::id()));
    fs::copy(&built, &partial).expect("copy the crypto bridge");
    fs::File::options()
        .write(true)
        .open(&partial)
        .and_then(|file| file.set_modified(std::time::SystemTime::now()))
        .expect("date the staged crypto bridge");
    fs::rename(&partial, &staged).expect("stage the crypto bridge");
}

/// A managed native package the program needs but no project declares fails as
/// `NativeDependency`, with the `elephc native add` command and its directory as data.
#[test]
fn missing_native_packages_carry_their_recovery_command() {
    let dir = test_dir("native_recovery");
    let source = Source::code_at(
        "<?php echo preg_match('/a+/', 'caat');",
        dir.join("match.php"),
    );
    let failure = Compiler::with_options(
        CompileOptions::new()
            .output_dir(dir.join("out"))
            .native_cache_dir(dir.join("native-cache")),
    )
    .build(&source)
    .expect_err("no project declares pcre2");
    assert_eq!(failure.kind, FailureKind::NativeDependency, "{failure}");
    let recovery = failure.recovery.expect("a recovery command");
    assert_eq!(recovery.command, "elephc native add pcre2");
    let directory = recovery.directory.clone().expect("the directory to run it in");
    assert_eq!(directory, fs::canonicalize(&dir).expect("canonical test dir"));
    assert!(recovery.to_string().ends_with("&& elephc native add pcre2"), "{recovery}");
    let _ = fs::remove_dir_all(&dir);
}

/// The `elephc` binary built with these tests.
fn elephc_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_elephc").map(PathBuf::from) {
        if path.exists() {
            return path;
        }
    }
    let mut path = std::env::current_exe().expect("test executable");
    path.pop();
    if path.ends_with("deps") {
        path.pop();
    }
    path.join("elephc")
}

/// The directory of the `elephc` binary built with these tests, which holds the host bridge
/// archives of the same build: `target/debug` in a checkout, the extracted target in an
/// archived CI shard.
fn built_bridge_dir() -> PathBuf {
    elephc_bin().parent().expect("the elephc binary has a directory").to_path_buf()
}

/// The host's real crypto bridge archive: the one built with these tests, else the source
/// tree's Cargo output, else built through the source tree.
fn host_crypto_archive() -> PathBuf {
    let built = built_bridge_dir().join("libelephc_crypto.a");
    if built.is_file() {
        return built;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map(|dir| if dir.is_relative() { root.join(dir) } else { dir })
        .unwrap_or_else(|| root.join("target"));
    let find = || {
        ["debug", "release"]
            .iter()
            .map(|profile| target_dir.join(profile).join("libelephc_crypto.a"))
            .find(|path| path.is_file())
    };
    if let Some(found) = find() {
        return found;
    }
    let dir = test_dir("crypto_build");
    let source = Source::code_at("<?php echo hash('crc32b', 'x');", dir.join("build.php"));
    Compiler::with_options(CompileOptions::new().output_dir(dir.join("out")))
        .build(&source)
        .unwrap_or_else(|failure| panic!("building the crypto bridge failed: {failure}"));
    let _ = fs::remove_dir_all(&dir);
    find().expect("the crypto bridge archive after a source-tree build")
}

/// Runs the `elephc` binary with `args` and returns its stdout, failing the test on error.
fn elephc_ok(args: &[&std::ffi::OsStr]) -> String {
    let output = Command::new(elephc_bin()).args(args).output().expect("spawn elephc");
    assert!(
        output.status.success(),
        "elephc {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A host bundle packed by `elephc bridges pack` (the real crypto bridge, placeholders for the
/// rest) and indexed by `elephc bridges index` is fetched from a `file://` mirror by
/// `Bridges::Release`, links a hashing program, and is reported by `fetch_bridges`; offline with
/// an empty cache, the same build fails with the fetch command as recovery.
#[test]
fn release_bundles_link_programs_from_a_mirror() {
    let dir = test_dir("release_bundle");
    let archives = dir.join("archives");
    let mirror = dir.join("mirror");
    fs::create_dir_all(&archives).expect("create archives");
    let host = Target::host().name();
    let expected = elephc_ok(&["bridges".as_ref(), "list".as_ref(), "--target".as_ref(), host.as_ref()]);
    assert!(expected.lines().any(|name| name == "libelephc_crypto.a"), "{expected}");
    for name in expected.lines() {
        fs::write(archives.join(name), b"!<arch>\n").expect("write placeholder");
    }
    fs::copy(host_crypto_archive(), archives.join("libelephc_crypto.a")).expect("copy crypto");
    elephc_ok(&[
        "bridges".as_ref(),
        "pack".as_ref(),
        "--target".as_ref(),
        host.as_ref(),
        "--archives".as_ref(),
        archives.as_os_str(),
        "--out".as_ref(),
        mirror.as_os_str(),
    ]);
    let bundle = fs::read_dir(&mirror)
        .expect("read mirror")
        .map(|entry| entry.expect("entry").path())
        .find(|path| path.to_string_lossy().ends_with(".tar.gz"))
        .expect("a packed bundle");
    elephc_ok(&["bridges".as_ref(), "index".as_ref(), "--out".as_ref(), mirror.as_os_str(), bundle.as_os_str()]);

    let options = CompileOptions::new()
        .output_dir(dir.join("out"))
        .bridges(elephc::Bridges::Release)
        .bridge_cache_dir(dir.join("cache"))
        .bridge_bundle_url(format!("file://{}", mirror.display()));
    let source = Source::code_at("<?php echo hash('crc32b', 'elephc');", dir.join("digest.php"));
    let output = Compiler::with_options(options.clone())
        .build(&source)
        .unwrap_or_else(|failure| panic!("the bundle should provide the crypto bridge: {failure}"));
    let run = Command::new(output.artifact.expect("an executable")).output().expect("run");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "94af1b2a");
    let fetched = Compiler::with_options(options).fetch_bridges().expect("installed bundle");
    assert!(fetched.archives.contains(&fetched.directory.join("libelephc_crypto.a")));

    let offline = Compiler::with_options(
        CompileOptions::new()
            .output_dir(dir.join("out"))
            .bridges(elephc::Bridges::Offline)
            .bridge_cache_dir(dir.join("empty-cache")),
    )
    .build(&source)
    .expect_err("nothing is cached");
    assert_eq!(offline.kind, FailureKind::MissingBridge, "{offline}");
    let recovery = offline.recovery.expect("a recovery command");
    assert_eq!(recovery.command, format!("elephc bridges fetch --target {host}"));

    // The same index over a bundle whose bytes changed: the download is refused before any file
    // is installed.
    let corrupt_mirror = dir.join("corrupt-mirror");
    fs::create_dir_all(&corrupt_mirror).expect("create the corrupt mirror");
    for entry in fs::read_dir(&mirror).expect("read mirror") {
        let path = entry.expect("entry").path();
        fs::copy(&path, corrupt_mirror.join(path.file_name().expect("name"))).expect("copy asset");
    }
    let corrupt_bundle = corrupt_mirror.join(bundle.file_name().expect("bundle name"));
    let mut bytes = fs::read(&corrupt_bundle).expect("read bundle");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xff;
    fs::write(&corrupt_bundle, bytes).expect("write corrupt bundle");
    let corrupt = Compiler::with_options(
        CompileOptions::new()
            .output_dir(dir.join("out"))
            .bridges(elephc::Bridges::Release)
            .bridge_cache_dir(dir.join("corrupt-cache"))
            .bridge_bundle_url(format!("file://{}", corrupt_mirror.display())),
    )
    .build(&source)
    .expect_err("a corrupt bundle is refused");
    assert_eq!(corrupt.kind, FailureKind::MissingBridge, "{corrupt}");
    assert!(corrupt.to_string().contains("SHA-256"), "{corrupt}");
    let _ = fs::remove_dir_all(&dir);
}

/// `Bridges::directory` links from exactly the given directory: a program that hashes links the
/// crypto bridge copied there and runs.
#[test]
fn explicit_bridge_directories_link_programs() {
    let dir = test_dir("explicit_bridges");
    let bridges = dir.join("bridges");
    fs::create_dir_all(&bridges).expect("create the bridge directory");
    fs::copy(host_crypto_archive(), bridges.join("libelephc_crypto.a")).expect("copy crypto");
    let output = Compiler::with_options(
        CompileOptions::new()
            .output_dir(dir.join("out"))
            .bridges(elephc::Bridges::directory(&bridges)),
    )
    .build(&Source::code_at("<?php echo hash('crc32b', 'elephc');", dir.join("digest.php")))
    .unwrap_or_else(|failure| panic!("the directory provides the crypto bridge: {failure}"));
    let run = Command::new(output.artifact.expect("an executable")).output().expect("run");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "94af1b2a");
    let _ = fs::remove_dir_all(&dir);
}

/// A shared library build reports the library under the platform's name for it.
#[test]
fn build_shared_library_reports_the_library() {
    let dir = test_dir("build_cdylib");
    let options = CompileOptions::new()
        .artifact(ArtifactKind::SharedLibrary)
        .output_dir(dir.join("lib"));
    let source = Source::code_at(
        "<?php #[Export] function add(int $a, int $b): int { return $a + $b; }",
        dir.join("math.php"),
    );
    let output = Compiler::with_options(options).build(&source).expect("the library builds");
    let library = output.artifact.expect("the library path is reported");
    let extension = if cfg!(target_os = "macos") { "dylib" } else { "so" };
    assert_eq!(library, dir.join("lib").join(format!("libmath.{extension}")));
    assert!(library.is_file());
    let _ = fs::remove_dir_all(&dir);
}

/// Both iOS targets compile through the API as far as their assembly on any host: the
/// target-aware backend needs no iOS toolchain before the assembler runs.
#[test]
fn ios_targets_emit_assembly_through_the_api() {
    let dir = test_dir("ios_asm");
    for target in ["ios-arm64", "ios-sim-arm64"] {
        let out = dir.join(target);
        let options = CompileOptions::new()
            .target(Target::parse(target).expect("an iOS target"))
            .artifact(ArtifactKind::StaticLibrary)
            .output_dir(&out);
        let source = Source::code_at(
            "<?php #[Export] function greet(string $name): string { return 'hi ' . $name; }",
            dir.join("greet.php"),
        );
        let output = Compiler::with_options(options)
            .emit_assembly(&source)
            .unwrap_or_else(|failure| panic!("{target} assembly: {failure}"));
        let assembly = output.assembly.expect("the assembly path is reported");
        let text = fs::read_to_string(&assembly).expect("read the assembly");
        assert!(text.contains("greet"), "{target}: no exported symbol in {}", assembly.display());
    }
    let _ = fs::remove_dir_all(&dir);
}

/// A PHP extension builds against the PHP SDK chosen with `php_config`. Ignored by default:
/// it needs a PHP 8.5 development SDK, like `tests/phpext_tests.rs`, selected the same way
/// (`ELEPHC_PHPEXT_PHP_CONFIG`, else `php-config` on `PATH`) and passed as an option.
#[test]
#[ignore = "requires a real PHP 8.5 development SDK"]
fn build_php_extension_with_the_host_sdk() {
    let dir = test_dir("phpext");
    let php_config = std::env::var_os("ELEPHC_PHPEXT_PHP_CONFIG").unwrap_or_else(|| "php-config".into());
    let options = CompileOptions::new()
        .artifact(ArtifactKind::PhpExtension)
        .php_config(php_config)
        .output_dir(dir.join("ext"));
    let source = Source::code_at("<?php #[Export] function elephc_twice(int $n): int { return $n * 2; }", dir.join("twice.php"));
    let output = Compiler::with_options(options)
        .build(&source)
        .unwrap_or_else(|failure| panic!("the extension builds: {failure}"));
    let module = output.artifact.expect("the module path is reported");
    assert!(module.is_file(), "{}", module.display());
    let _ = fs::remove_dir_all(&dir);
}
