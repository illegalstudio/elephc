//! Purpose:
//! Exercises unqualified function calls in Composer-autoloaded class files that resolve to
//! functions declared by `autoload.files` entries or by the entry program.
//!
//! Called from:
//! - The codegen integration harness on every executable supported target.
//!
//! Key details:
//! - PHP resolves an unqualified call in a namespace to the namespaced function when it exists,
//!   else to the global one; the autoload pass resolves each file separately, so the functions
//!   the rest of the program declares must reach that resolution.
//! - Uses the production CLI and resolver, and removes the fixture even after assertion failures.

use crate::support::*;

/// Owns the Composer fixture until compilation and execution assertions finish.
struct AutoloadFilesProject(crate::support::TestDir);

/// A class file calls `autoload.files` functions unqualified: a global one (namespace fallback),
/// a namespaced one from a later `files` entry, and a namespaced one that shadows a global.
#[test]
fn test_autoloaded_class_calls_functions_from_autoload_files() {
    let project = AutoloadFilesProject(make_cli_test_dir("elephc_autoload_files_functions"));
    let dir = &project.0;
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"src/"},"files":["fn.php","more.php"]}}"#).unwrap();
    fs::write(dir.join("fn.php"), r#"<?php
function gfn(int $x): int { return $x + 1; }
function shadowed(): string { return "global"; }
"#).unwrap();
    fs::write(dir.join("more.php"), r#"<?php
namespace App;
function helper(): string { return "ns-" . gfn(1); }
function shadowed(): string { return "app"; }
"#).unwrap();
    fs::write(dir.join("src/A.php"), r#"<?php
namespace App;
final class A {
    public static function go(): string { return gfn(1) . "|" . helper() . "|" . shadowed() . "|" . \shadowed(); }
}
"#).unwrap();
    fs::write(dir.join("main.php"), "<?php\necho App\\A::go(), \"\\n\";\n").unwrap();
    let compiled = elephc_cli_command(dir)
        .args(["--target", target().as_str(), "main.php"])
        .output()
        .expect("run compiler");
    assert!(compiled.status.success(), "autoload files compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(output.status.success(), "autoload files execution failed: {}",
        String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "2|ns-2|app|global\n");
}

/// A class file calls functions the entry program declares: one after the call site and one in
/// a `require`d file, both through the namespace fallback to the global function.
#[test]
fn test_autoloaded_class_calls_functions_from_entry_program() {
    let project = AutoloadFilesProject(make_cli_test_dir("elephc_autoload_entry_functions"));
    let dir = &project.0;
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::write(dir.join("helpers.php"), "<?php\nfunction inc(): string { return 'included'; }\n")
        .unwrap();
    fs::write(dir.join("src/A.php"), r#"<?php
namespace App;
final class A {
    public static function go(): string { return late() . "|" . inc(); }
}
"#).unwrap();
    fs::write(dir.join("main.php"), r#"<?php
require __DIR__ . '/helpers.php';
echo App\A::go(), "\n";
function late(): string { return 'late'; }
"#).unwrap();
    let compiled = elephc_cli_command(dir)
        .args(["--target", target().as_str(), "main.php"])
        .output()
        .expect("run compiler");
    assert!(compiled.status.success(), "entry functions compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(output.status.success(), "entry functions execution failed: {}",
        String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "late|included\n");
}

/// Two class files loaded in the same autoload round: the entry program declares a global
/// `helper()`, `B.php` declares `App\helper()`, and `A::go()` calls `helper()` unqualified after
/// `B` is loaded, so PHP binds it to `App\helper`, not to the global the entry program declares.
#[test]
fn test_autoloaded_class_prefers_namespaced_function_from_sibling_class_file() {
    let project = AutoloadFilesProject(make_cli_test_dir("elephc_autoload_sibling_ns_function"));
    let dir = &project.0;
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::write(dir.join("src/A.php"), r#"<?php
namespace App;
final class A {
    public static function go(): string { return helper(); }
}
"#).unwrap();
    fs::write(dir.join("src/B.php"), r#"<?php
namespace App;
function helper(): string { return "app"; }
final class B {
    public static function load(): string { return "b"; }
}
"#).unwrap();
    fs::write(dir.join("main.php"), r#"<?php
function helper(): string { return "global"; }
echo App\B::load(), "|", App\A::go(), "|", helper(), "\n";
"#).unwrap();
    let compiled = elephc_cli_command(dir)
        .args(["--target", target().as_str(), "main.php"])
        .output()
        .expect("run compiler");
    assert!(compiled.status.success(), "sibling namespaced function compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(output.status.success(), "sibling namespaced function execution failed: {}",
        String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "b|app|global\n");
}

/// Box's shape: the same alias guarded by `if (false === class_exists(Alias::class))` in an
/// `autoload.files` function AND in an autoloaded class's static method. php creates the alias on
/// the first guard and skips the second; the alias pass runs per file, so the second file must
/// not declare the class again. `get_class()` is left out on purpose: the alias is a subclass in
/// the AOT class table, a documented difference. Expected values match php -n 8.5.10.
#[test]
fn test_guarded_class_alias_in_two_autoloaded_files_declares_the_alias_once() {
    let project = AutoloadFilesProject(make_cli_test_dir("elephc_guarded_class_alias"));
    let dir = &project.0;
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"src/"},"files":["functions.php"]}}"#).unwrap();
    fs::write(dir.join("src/Finder.php"), r#"<?php
namespace App;
class Finder { public function name(): string { return "finder"; } }
"#).unwrap();
    fs::write(dir.join("functions.php"), r#"<?php
namespace App;
use App\Finder as AppFinder;
use Isolated\App\Finder as IsolatedFinder;
function register_aliases(): void {
    if (false === class_exists(IsolatedFinder::class)) {
        class_alias(AppFinder::class, IsolatedFinder::class);
    }
}
"#).unwrap();
    fs::write(dir.join("src/Bootstrap.php"), r#"<?php
namespace App;
use App\Finder as AppFinder;
use Isolated\App\Finder as IsolatedFinder;
final class Bootstrap {
    public static function registerAliases(): void {
        if (!class_exists(IsolatedFinder::class)) {
            class_alias(AppFinder::class, IsolatedFinder::class);
        }
    }
}
"#).unwrap();
    fs::write(dir.join("main.php"), r#"<?php
App\Bootstrap::registerAliases();
App\register_aliases();
$finder = new Isolated\App\Finder();
echo $finder->name(), "|", $finder instanceof App\Finder ? "is-finder" : "not-finder", "|",
    class_exists('Isolated\App\Finder') ? "exists" : "missing", "\n";
"#).unwrap();
    let compiled = elephc_cli_command(dir)
        .args(["--target", target().as_str(), "main.php"])
        .output()
        .expect("run compiler");
    assert!(compiled.status.success(), "guarded alias compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(output.status.success(), "guarded alias execution failed: {}",
        String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "finder|is-finder|exists\n");
}
