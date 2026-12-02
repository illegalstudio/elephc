//! Purpose:
//! Guards `setlocale()` named only by an autoloaded class file.
//!
//! Called from:
//! - `cargo test --test locale_autoloaded_class_tests` through Rust's test harness.
//!
//! Key details:
//! - The locale surface is injected from the program text. The first injection ran before the
//!   autoloaded files were merged, so a program whose only `setlocale()` call sits in an autoloaded
//!   class (Symfony's `AbstractDumper::dump`, the single caller in the Demo console) failed at
//!   run time with "Call to undefined function setlocale()".
//! - Expected output captured from `php -n` 8.5: `locale=C now=C`.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

/// Creates a fresh project directory with a `src/` folder.
fn make_test_dir(prefix: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), id));
    fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

/// Resolves the compiler binary built next to this test.
fn elephc_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut exe = std::env::current_exe().expect("failed to resolve current test binary");
        exe.pop();
        if exe.ends_with("deps") {
            exe.pop();
        }
        exe.join("elephc").to_string_lossy().into_owned()
    })
}

const DUMPER: &str = r#"<?php
class LocaleDumper
{
    public function dump(bool $comma): string
    {
        if ($locale = $comma ? setlocale(\LC_NUMERIC, 0) : null) {
            setlocale(\LC_NUMERIC, 'C');
        }

        return 'locale='.$locale.' now='.setlocale(\LC_NUMERIC, 0);
    }
}
"#;

const ENTRY: &str = r#"<?php
spl_autoload_register(function (string $class): void {
    $file = __DIR__ . '/src/' . $class . '.php';
    if (is_file($file)) { require $file; }
});
echo (new LocaleDumper())->dump(true), "\n";
"#;

/// A `setlocale()` call that only an autoloaded class makes is compiled like any other.
#[test]
fn setlocale_named_only_by_an_autoloaded_class_is_declared() {
    let dir = make_test_dir("locale_autoloaded");
    fs::write(dir.join("src/LocaleDumper.php"), DUMPER).unwrap();
    fs::write(dir.join("entry.php"), ENTRY).unwrap();
    let output = Command::new(elephc_bin()).arg("build")
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .current_dir(&dir)
        .arg("entry.php")
        .output()
        .expect("failed to spawn elephc");
    assert!(
        output.status.success(),
        "elephc entry.php failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = Command::new(dir.join("entry")).output().expect("failed to run compiled binary");
    assert!(run.status.success(), "binary failed: {}", String::from_utf8_lossy(&run.stdout));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "locale=C now=C\n");
    let _ = fs::remove_dir_all(&dir);
}
