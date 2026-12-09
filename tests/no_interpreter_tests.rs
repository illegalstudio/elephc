//! Purpose:
//! End-to-end tests for the interpreter not being linked: a build that links no interpreter (the eval bridge).
//!
//! Called from:
//! - `cargo test --test no_interpreter_tests` through Rust's test harness.
//!
//! Key details:
//! - Every test drives the elephc CLI (CARGO_BIN_EXE_elephc) as a subprocess in an isolated temp
//!   dir, like `opcache_preload_tests`. Host-target only.
//! - Runtime-include behaviour is compared against reference php: the value of an include, the
//!   `_once` answers and the two failed-open warnings. The one normalization is php's
//!   `(include_path='…')` suffix, which depends on the php installation and which elephc (having no
//!   include_path) does not print.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

fn make_test_dir(prefix: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), id));
    fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn elephc_bin() -> String {
    std::env::var("CARGO_BIN_EXE_elephc").unwrap_or_else(|_| {
        let mut path = std::env::current_exe().expect("failed to resolve current test binary");
        path.pop();
        if path.ends_with("deps") {
            path.pop();
        }
        path.join("elephc").to_string_lossy().into_owned()
    })
}

/// Compiles `main.php` of `dir` with `flags`; returns the compiler's output.
fn compile(dir: &Path, flags: &[&str]) -> Output {
    let mut cmd = Command::new(elephc_bin());
    cmd.arg("build");
    cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
    cmd.current_dir(dir);
    // `@never-link-interpreter` in a test's flags pins the native include table: the project's own
    // computed include/eval must not link the interpreter (`ELEPHC_NEVER_LINK_INTERPRETER`).
    if flags.contains(&"@never-link-interpreter") {
        cmd.env("ELEPHC_NEVER_LINK_INTERPRETER", "1");
    }
    cmd.args(flags.iter().filter(|flag| **flag != "@never-link-interpreter"));
    cmd.arg("--php-version").arg("8.5");
    cmd.arg(dir.join("main.php"));
    cmd.output().expect("failed to spawn elephc")
}

fn compile_ok(dir: &Path, flags: &[&str]) {
    let output = compile(dir, flags);
    assert!(
        output.status.success(),
        "elephc failed with {flags:?}:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run(dir: &Path) -> Output {
    Command::new(dir.join("main")).current_dir(dir).output().expect("failed to run main")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

// Every Reflection object and literal eval is answered natively now; a class file the compiler
// refuses, handed to the runtime autoloader, is what still needs the interpreter.
#[test]
fn no_interpreter_refuses_to_link_the_bridge_and_lists_every_reason() {
    let dir = make_test_dir("cw_refuse");
    // The checker refuses `strlen(1, 2, 3)`, so the class file is handed to the runtime
    // autoloader, which only the interpreter can run. The class is the project's, declared to
    // Composer; the autoloader is Composer's, a dependency's: the project's own computed include
    // would link the interpreter by itself.
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("vendor")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Lib.php"),
        "<?php\nnamespace App;\nclass Lib {\n    public function hi(): string { return 'lib'; }\n    public function bad(): int { return strlen(1, 2, 3); }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor/autoload.php"),
        "<?php\nspl_autoload_register(function (string $class): void { require __DIR__ . '/../src/' . substr($class, 4) . '.php'; });\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
require __DIR__ . '/vendor/autoload.php';
echo (new App\Lib())->hi(), "\n";
"#,
    )
    .unwrap();
    // A default build links no interpreter: a program that still needs it fails with the reasons
    // (there is no second compilation with the interpreter linked), and leaves no binary.
    let refused = compile(&dir, &[]);
    assert!(!refused.status.success(), "a program that needs the interpreter must not build");
    assert!(!dir.join("main").exists(), "no binary may be left behind");
    let stdout = text(&refused.stdout);
    assert!(stdout.contains("error: the program still needs the interpreter"), "{stdout}");
    assert!(stdout.contains("Lib.php"), "the reason must name the file:\n{stdout}");
    assert!(!text(&refused.stdout).contains("note: the program needs the interpreter"));

    // `--with-eval` asks for the interpreter explicitly, and the program runs.
    let linked = compile(&dir, &["--with-eval"]);
    assert!(linked.status.success(), "{}{}", text(&linked.stdout), text(&linked.stderr));
    assert_eq!(text(&run(&dir).stdout), "lib\n");
}

#[test]
fn no_interpreter_non_literal_eval_raises_a_runtime_error() {
    let dir = make_test_dir("cw_eval");
    fs::write(
        dir.join("main.php"),
        r#"<?php
$code = $argc > 5 ? "return 1;" : "return 2;";
try {
    $r = eval($code);
    echo "got $r\n";
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
$literal = eval('return 6 * 7;');
echo "literal $literal\n";
echo "done\n";
"#,
    )
    .unwrap();
    // A default build cannot run the computed string: it fails, naming the site and the hint,
    // instead of compiling an eval() that raises at run time.
    let refused = compile(&dir, &["@never-link-interpreter"]);
    assert_refused_with_eval_hint(&dir, &refused, "main.php:4");
    // `--with-eval` links the interpreter, which evaluates it (`php -n` prints the same).
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "got 2\nliteral 42\ndone\n");
}

/// A dependency's `eval()` of a computed string compiles to php's runtime `Error`, not a build
/// refusal: a framework's container, lazy-proxy and Twig caches carry such sites, and a
/// production build never reaches them. The project's own computed `eval()` still fails the
/// build with the `--with-eval` hint (see the test above).
#[test]
fn no_interpreter_compiles_a_dependency_computed_eval_to_a_runtime_error() {
    let dir = make_test_dir("cw_eval_vendor");
    fs::create_dir_all(dir.join("vendor/pkg")).unwrap();
    fs::write(
        dir.join("composer.json"),
        r#"{"autoload":{"files":["vendor/pkg/code.php"]}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("vendor/pkg/code.php"),
        "<?php\nfunction vendor_eval(string $source): mixed { return eval($source); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
require __DIR__ . '/vendor/pkg/code.php';
if ($argc > 5) {
    echo vendor_eval('return 1;'), "\n";
}
echo "ok\n";
"#,
    )
    .unwrap();
    compile_ok(&dir, &[]);
    assert_eq!(text(&run(&dir).stdout), "ok\n");

    // The same program reaching the site reports php's Error instead of running the string.
    fs::write(
        dir.join("main.php"),
        r#"<?php
require __DIR__ . '/vendor/pkg/code.php';
echo "before\n";
try { vendor_eval('return 1;'); } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
"#,
    )
    .unwrap();
    compile_ok(&dir, &[]);
    assert_eq!(
        text(&run(&dir).stdout),
        "before\nError: eval() is not available in a build without the interpreter\n"
    );
}

/// Whether the binary of `dir` carries the interpreter.
fn links_interpreter(dir: &Path) -> bool {
    let binary = fs::read(dir.join("main")).unwrap();
    ["elephc_magician", "__elephc_eval_execute"]
        .iter()
        .any(|needle| binary.windows(needle.len()).any(|window| window == needle.as_bytes()))
}

/// A default build links no interpreter when nothing needs one: no flag is needed for it.
#[test]
fn default_build_links_no_interpreter_when_nothing_needs_it() {
    let dir = make_test_dir("cw_default_closed");
    fs::write(
        dir.join("main.php"),
        "<?php\nclass A { public function hi(): string { return 'hi'; } }\n$n = $argc > 5 ? 'B' : 'A';\necho (new $n)->hi(), \"\\n\";\necho eval('return 6 * 7;'), \"\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!text(&output.stdout).contains("needs the interpreter"), "{}", text(&output.stdout));
    assert_eq!(text(&run(&dir).stdout), "hi\n42\n");
    assert!(!links_interpreter(&dir), "a literal eval and a dynamic new need no interpreter");

    // `--with-eval` still links it on request.
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "hi\n42\n");
    assert!(links_interpreter(&dir));
}

/// A dependency's computed eval does not link the interpreter: in a default build it raises php's
/// `Error` if a path ever reaches it, the way a framework's proxy generators sit unused once their
/// output is cached. The project's own computed eval does link it.
#[test]
fn default_build_links_the_interpreter_for_the_projects_eval_only() {
    let dir = make_test_dir("cw_default_vendor_eval");
    fs::create_dir_all(dir.join("vendor/acme/gen")).unwrap();
    fs::write(
        dir.join("vendor/acme/gen/Gen.php"),
        "<?php\nclass Gen { public static function run(string $code): mixed { return eval($code); } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/vendor/acme/gen/Gen.php';\ntry { echo Gen::run('return 1;'), \"\\n\"; } catch (\\Error $e) { echo $e->getMessage(), \"\\n\"; }\n",
    )
    .unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "vendor/acme/gen/Gen.php:2");
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "1\n");
    assert!(links_interpreter(&dir), "--with-eval covers a dependency's eval");

    fs::create_dir_all(dir.join("src")).unwrap();
    fs::rename(dir.join("vendor/acme/gen/Gen.php"), dir.join("src/Gen.php")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/src/Gen.php';\ntry { echo Gen::run('return 1;'), \"\\n\"; } catch (\\Error $e) { echo $e->getMessage(), \"\\n\"; }\n",
    )
    .unwrap();
    // The `--with-eval` build above left its binary: a refused build must leave none.
    fs::remove_file(dir.join("main")).unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "src/Gen.php:2");
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "1\n");
    assert!(links_interpreter(&dir), "the project's own computed eval needs the flag too");
}

/// The project's own include of a computed path can reach any file, run in the caller's scope, so
/// a default build links the interpreter for it and the program runs as php runs it. A
/// dependency's computed include keeps the build closed.
#[test]
fn default_build_links_the_interpreter_for_the_projects_computed_include_only() {
    let dir = make_test_dir("cw_default_include");
    fs::write(dir.join("payload.php"), "<?php\necho 'hello ';\nfunction payload_loaded(): string { return 'loaded'; }\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\n$file = __DIR__ . '/' . ($argc > 5 ? 'none' : 'payload') . '.php';\nrequire $file;\necho payload_loaded(), \"\\n\";\n",
    )
    .unwrap();
    let expected = php_stdout(&dir);
    assert_eq!(expected, "hello loaded\n");
    // The path is a run-time variable, so no finite set of files bounds it: a default build fails
    // with the site and the hint instead of linking the interpreter or missing the file.
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "main.php:3");
    assert!(text(&refused.stdout).contains("include of a computed path"), "{}", text(&refused.stdout));
    // `--with-eval` runs the include in the interpreter, as php runs it.
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), expected);
    assert!(links_interpreter(&dir));

    // The same include from a dependency is answered from the build without the interpreter, which compiles the
    // project's data files (a Composer project) as include units.
    fs::write(dir.join("composer.json"), "{}").unwrap();
    fs::create_dir_all(dir.join("vendor/acme/conf")).unwrap();
    fs::write(dir.join("vendor/acme/conf/data.php"), "<?php\nreturn ['answer' => 42];\n").unwrap();
    fs::write(
        dir.join("vendor/acme/conf/Loader.php"),
        "<?php\nclass Loader { public static function load(string $name): array { return require __DIR__ . '/' . $name . '.php'; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/vendor/acme/conf/Loader.php';\necho Loader::load($argc > 5 ? 'none' : 'data')['answer'], \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    assert_eq!(text(&run(&dir).stdout), "42\n");
    assert!(!links_interpreter(&dir), "a dependency's computed include keeps the build closed");

    // A path the compiler folds is no computed one, `dirname()` included (`bin/console` requires
    // `dirname(__DIR__).'/vendor/autoload_runtime.php'`).
    fs::create_dir_all(dir.join("conf")).unwrap();
    fs::write(dir.join("conf/data.php"), "<?php\nreturn 7;\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction load() { return require dirname(__DIR__ . '/sub') . '/conf/data.php'; }\nif ($argc > 0) { echo load(), \"\\n\"; }\n",
    )
    .unwrap();
    let output = compile(&dir, &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!text(&output.stderr).contains("note: the interpreter"), "{}", text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
    assert!(!links_interpreter(&dir), "a folded dirname() path keeps the build closed");
}

/// Laravel's stock `public/index.php` includes its maintenance file through a variable its `if`
/// condition binds to a literal path: that include reaches one known file, so the build stays
/// closed, and with the file absent the program runs as php runs it.
#[test]
fn default_build_stays_closed_for_an_include_of_a_path_the_condition_binds() {
    let dir = make_test_dir("cw_condition_bound_include");
    fs::write(
        dir.join("main.php"),
        "<?php\nif (file_exists($maintenance = __DIR__.'/../storage/framework/maintenance.php')) {\n    require $maintenance;\n}\necho \"ok\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &[]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!text(&output.stderr).contains("interpreter"), "{}", text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
    assert!(!links_interpreter(&dir), "an include of a condition-bound literal path keeps the build closed");
}

/// The files beside the `opcache.preload` script are the framework's generated code, not the
/// project's: Symfony's dumped container loads its factories with `require $this->containerDir.'/'.$file`, which the
/// build without the interpreter answers from the units it compiled for the preload. Counted as the project's own
/// computed include, it linked the interpreter into every Symfony build.
#[test]
fn default_build_stays_closed_for_a_computed_include_the_preload_brings_in() {
    let dir = make_test_dir("cw_preload_include");
    fs::create_dir_all(dir.join("cache")).unwrap();
    fs::write(
        dir.join("cache/Container.php"),
        "<?php\nclass Container {\n    public string $dir = __DIR__;\n    public function load(string $file) { return require $this->dir . '/' . $file; }\n}\n",
    )
    .unwrap();
    fs::write(dir.join("cache/factory.php"), "<?php\nreturn 'factory';\n").unwrap();
    fs::write(
        dir.join("cache/preload.php"),
        "<?php\nrequire __DIR__ . '/Container.php';\nopcache_compile_file(__DIR__ . '/factory.php');\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\n$c = new Container();\necho $c->load($argc > 5 ? 'none.php' : 'factory.php'), \"\\n\";\n",
    )
    .unwrap();
    let preload = format!("opcache.preload={}", dir.join("cache/preload.php").display());
    let output = compile(&dir, &["--ini", "opcache.enable_cli=1", "--ini", &preload]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert!(!text(&output.stderr).contains("note: the interpreter"), "{}", text(&output.stderr));
    assert!(!links_interpreter(&dir), "the preload's computed include linked the interpreter");
    let php = Command::new("php")
        .args(["-d", "display_errors=stderr", "-d", "opcache.enable_cli=1", "-d", &preload])
        .arg(dir.join("main.php"))
        .current_dir(&dir)
        .output()
        .expect("php must be installed to pin the reference behaviour");
    assert_eq!(text(&php.stdout), "factory\n", "{}", text(&php.stderr));
    assert_eq!(text(&run(&dir).stdout), "factory\n");
}

const PRELOAD: &str = r#"<?php
require __DIR__ . '/decl.php';
opcache_compile_file(__DIR__ . '/ret.php');
"#;

const RET: &str = "<?php\nreturn ['a' => 1, 'b' => [2, 3]];\n";

const DECL: &str = "<?php\nnamespace T;\n\nclass Decl\n{\n    const X = 7;\n}\n";

/// The include probe. `$argc` keeps every path computed at run time so no include is resolved
/// statically. The declaration file is only reached by its constant: php (with no preload) would
/// print `int(1)` for its first include, which is exactly what a build without the interpreter must NOT repeat.
const MAIN: &str = r#"<?php
$dir = __DIR__;
$ret = $argc > 9 ? 'x.php' : 'ret.php';
var_dump(include $dir . '/' . $ret);
var_dump(include_once $dir . '/' . $ret);
var_dump(include_once $dir . '/' . $ret);
var_dump(@include $dir . '/nope-' . $argc . '.php');
var_dump(include $dir . '/nope-' . $argc . '.php');
var_dump(include_once $dir . '/nope-' . $argc . '.php');
echo "end\n";
require $dir . '/nope-' . $argc . '.php';
echo "unreachable\n";
"#;

fn include_fixture(prefix: &str) -> PathBuf {
    let dir = make_test_dir(prefix);
    fs::write(dir.join("main.php"), MAIN).unwrap();
    fs::write(dir.join("ret.php"), RET).unwrap();
    fs::write(dir.join("decl.php"), DECL).unwrap();
    fs::write(dir.join("preload.php"), PRELOAD).unwrap();
    dir
}

fn closed_flags(dir: &Path) -> Vec<String> {
    vec![
        "@never-link-interpreter".to_string(),
        "--ini".to_string(),
        "opcache.enable_cli=1".to_string(),
        "--ini".to_string(),
        format!("opcache.preload={}", dir.join("preload.php").display()),
    ]
}

/// Drops php's installation-dependent ` (include_path='…')` suffix.
fn without_include_path(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(" (include_path='") {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        match tail.find("')") {
            Some(end) => rest = &tail[end + 2..],
            None => {
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[test]
fn no_interpreter_runtime_include_runs_units_answers_once_and_fails_like_php() {
    let dir = include_fixture("cw_include");
    let mut flags = closed_flags(&dir);
    flags.extend(["--ini".to_string(), "display_errors=stderr".to_string()]);
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    compile_ok(&dir, &flags);
    let ours = run(&dir);

    let php = Command::new("php")
        .args(["-d", "display_errors=stderr", "-d", "log_errors=0", "-d", "html_errors=0"])
        .arg(dir.join("main.php"))
        .current_dir(&dir)
        .output()
        .expect("php must be installed to pin the reference behaviour");

    // The values: a compiled unit's return value, then `true` twice for `_once`, false for the
    // failed includes (the first silenced). Both sides display diagnostics, the warnings and the
    // failed `require`'s uncaught `Error`, on stderr, so stdout holds the values alone.
    let values = text(&ours.stdout);
    assert_eq!(values, text(&php.stdout), "stdout differs from php");
    assert!(values.starts_with("array(2) {"));

    // The warnings: same text, php's include_path suffix aside, in the same order.
    let theirs = without_include_path(&text(&php.stderr));
    let warnings = |stream: &str| -> Vec<String> {
        stream
            .lines()
            .filter(|line| line.starts_with("Warning: "))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(warnings(&text(&ours.stderr)), warnings(&theirs), "warnings differ from php");
    assert_eq!(warnings(&theirs).len(), 5, "{theirs}");

    // `require` of a missing file is fatal in both, with php's message.
    let missing = format!("Failed opening required '{}/nope-1.php'", dir.display());
    assert!(
        text(&ours.stderr).contains(&format!("Fatal error: Uncaught Error: {missing}")),
        "{}",
        text(&ours.stderr)
    );
    assert!(theirs.contains(&format!("Fatal error: Uncaught Error: {missing}")));
    assert_eq!(ours.status.code(), php.status.code());
    assert!(!text(&ours.stdout).contains("unreachable"));
}

/// The failed `require`'s warnings and uncaught `Error` follow `display_errors` like php: stdout
/// by default, stderr for `stderr`, nowhere for `0`; the values on stdout stay the same.
#[test]
fn no_interpreter_failed_require_follows_the_three_display_modes() {
    let dir = include_fixture("cw_include_modes");
    let missing = format!("Failed opening required '{}/nope-1.php'", dir.display());
    let run_mode = |mode: Option<&str>| {
        let mut flags = closed_flags(&dir);
        if let Some(mode) = mode {
            flags.extend(["--ini".to_string(), format!("display_errors={mode}")]);
        }
        let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
        compile_ok(&dir, &flags);
        run(&dir)
    };
    let off = run_mode(Some("0"));
    let values = text(&off.stdout);
    assert!(values.starts_with("array(2) {"), "{values}");
    assert_eq!(text(&off.stderr), "");
    assert_eq!(off.status.code(), Some(255));

    let default = run_mode(None);
    let shown = text(&default.stdout);
    assert!(shown.starts_with("array(2) {"), "{shown}");
    assert!(shown.contains("\nWarning: "), "{shown}");
    assert!(shown.contains(&format!("\n\nFatal error: Uncaught Error: {missing}")), "{shown}");
    assert_eq!(text(&default.stderr), "");
    assert_eq!(default.status.code(), Some(255));

    let stderr_mode = run_mode(Some("stderr"));
    assert_eq!(text(&stderr_mode.stdout), values);
    let err = text(&stderr_mode.stderr);
    assert!(err.contains("Warning: ") && err.contains(&format!("Fatal error: Uncaught Error: {missing}")), "{err}");
    assert_eq!(stderr_mode.status.code(), Some(255));
}

#[test]
fn no_interpreter_include_of_a_declaration_file_runs_nothing() {
    let dir = make_test_dir("cw_decl");
    fs::write(
        dir.join("main.php"),
        r#"<?php
$file = __DIR__ . '/' . ($argc > 9 ? 'x.php' : 'decl.php');
var_dump(include_once $file);
var_dump(include_once $file);
echo \T\Decl::X, "\n";
"#,
    )
    .unwrap();
    fs::write(dir.join("decl.php"), DECL).unwrap();
    fs::write(
        dir.join("preload.php"),
        "<?php\nrequire __DIR__ . '/decl.php';\n",
    )
    .unwrap();
    let flags = closed_flags(&dir);
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    compile_ok(&dir, &flags);
    let output = run(&dir);
    // The preloaded file is already part of the binary: no redeclaration, `_once` says true.
    assert_eq!(text(&output.stdout), "bool(true)\nbool(true)\n7\n", "{}", text(&output.stderr));
}

/// A file only an autoload callback requires is not active until that callback runs: its class and
/// function do not exist before the first use (`class_exists(..., false)`, `function_exists()`),
/// the first use runs the loader (which includes the file, runs its top-level statements and
/// reaches its `class_alias()`), and the declarations exist afterwards. `php -n` prints the same:
/// `start bool(false) / bool(false) / use [load:Thing][top-of-file][end-of-file]7 bool(true) /
/// bool(true) / fn`.
#[test]
fn no_interpreter_file_only_a_loader_requires_activates_when_the_loader_runs() {
    let dir = make_test_dir("cw_loader_activation");
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $class): void {
    echo "[load:$class]";
    if ($class === 'Thing') {
        require __DIR__ . '/Thing.php';
    }
});
echo "start ";
var_dump(class_exists('Thing', false));
var_dump(function_exists('late_fn'));
echo "use ";
echo Thing::C, " ";
var_dump(class_exists('ThingAlias', false));
var_dump(function_exists('late_fn'));
echo late_fn(), "\n";
"#,
    )
    .unwrap();
    fs::write(
        dir.join("Thing.php"),
        r#"<?php
echo "[top-of-file]";
function late_fn() { return "fn"; }
class Thing { const C = 7; }
class_alias("Thing", "ThingAlias");
echo "[end-of-file]";
"#,
    )
    .unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    assert_eq!(
        text(&output.stdout),
        "start bool(false)\nbool(false)\nuse [load:Thing][top-of-file][end-of-file]7 bool(true)\nbool(true)\nfn\n",
        "{}",
        text(&output.stderr)
    );
}

/// A class no loader can load is php's `Class "X" not found` Error, not a silent use of the
/// compiled declaration, even though the declaring file is part of the binary.
#[test]
fn no_interpreter_use_of_a_class_whose_file_nobody_includes_is_class_not_found() {
    let dir = make_test_dir("cw_loader_missing");
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $class): void {
    echo "[load:$class]";
    if ($class === 'Never') {
        require __DIR__ . '/Never.php';
    }
});
function never_called() { require __DIR__ . '/Other.php'; }
try {
    echo Other::C;
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
"#,
    )
    .unwrap();
    fs::write(dir.join("Never.php"), "<?php\nclass Never { const C = 1; }\n").unwrap();
    fs::write(dir.join("Other.php"), "<?php\nclass Other { const C = 2; }\n").unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    assert_eq!(
        text(&output.stdout),
        "[load:Other]Error: Class \"Other\" not found\n",
        "{}",
        text(&output.stderr)
    );
}

/// A dynamic `function_exists($name)` reads the function's activation cell like the literal
/// call does: false before the loader requires the file that declares it, true after.
/// `php -n` prints `bool(false) 7 bool(true) bool(true)`.
#[test]
fn no_interpreter_dynamic_function_exists_follows_the_activation_cell() {
    let dir = make_test_dir("cw_dynamic_function_exists");
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $class): void {
    if ($class === 'Thing') {
        require __DIR__ . '/Thing.php';
    }
});
$n = $argc ? 'late_fn' : 'other';
var_dump(function_exists($n));
echo Thing::C, "\n";
var_dump(function_exists($n));
var_dump(function_exists(strtoupper($n)));
"#,
    )
    .unwrap();
    fs::write(
        dir.join("Thing.php"),
        "<?php\nfunction late_fn() { return 'fn'; }\nclass Thing { const C = 7; }\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    assert_eq!(
        text(&output.stdout),
        "bool(false)\n7\nbool(true)\nbool(true)\n",
        "{}",
        text(&output.stderr)
    );
}

/// A conditionally declared class that an included file's loop reaches twice fatals at its
/// statement the second time, naming the file that declares it (not the including file), as
/// `php -n` does: `Cannot redeclare class K (previously declared in .../k.php:6) in .../k.php on line 6`.
#[test]
fn no_interpreter_hoisted_conditional_class_redeclares_in_its_own_file() {
    let dir = make_test_dir("cw_conditional_source");
    fs::write(
        dir.join("main.php"),
        "<?php\necho \"start\\n\";\ninclude __DIR__ . '/k.php';\necho \"unreachable\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("k.php"),
        "<?php\necho \"in k\\n\";\nforeach ([1, 2] as $i) {\n    echo \"pass $i\\n\";\n    if ($GLOBALS['argc']) {\n        class K {}\n    }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    let stdout = text(&output.stdout);
    assert!(stdout.starts_with("start\nin k\npass 1\npass 2\n"), "{stdout}");
    assert!(stdout.contains("Cannot redeclare class K (previously declared in "), "{stdout}");
    assert!(stdout.contains("k.php:6) in "), "{stdout}");
    assert!(stdout.contains("k.php on line 6"), "{stdout}");
    assert!(!stdout.contains("unreachable"), "{stdout}");
}

/// A class declared under a condition in a file that a plain `include` runs twice: each included
/// copy raises the same class cell and the second one fatals at its statement, after that file's
/// earlier output, as `php -n` does:
/// `Cannot redeclare class K (previously declared in .../k.php:4) in .../k.php on line 4`.
#[test]
fn no_interpreter_conditional_class_in_a_file_included_twice_redeclares() {
    let dir = make_test_dir("cw_conditional_twice");
    fs::write(
        dir.join("main.php"),
        "<?php\necho \"start\\n\";\ninclude __DIR__ . '/k.php';\necho \"second\\n\";\ninclude __DIR__ . '/k.php';\necho \"unreachable\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("k.php"),
        "<?php\necho \"in k\\n\";\nif ($GLOBALS['argc']) {\n    class K {}\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    let stdout = text(&output.stdout);
    assert!(stdout.starts_with("start\nin k\nsecond\nin k\n"), "{stdout}");
    assert!(stdout.contains("Cannot redeclare class K (previously declared in "), "{stdout}");
    assert!(stdout.contains("k.php:4) in "), "{stdout}");
    assert!(stdout.contains("k.php on line 4"), "{stdout}");
    assert!(!stdout.contains("unreachable"), "{stdout}");
}

/// A conditional class of a file that a nested include reaches (main includes `sub/mid.php`
/// twice, which `require_once`s `sub/k.php`) names its own file in the redeclaration fatal, never
/// the entry file: `php -n` prints
/// `Cannot redeclare class M (previously declared in .../sub/mid.php:5) in .../sub/mid.php on line 5`.
#[test]
fn no_interpreter_conditional_class_of_a_nested_include_names_its_own_file() {
    let dir = make_test_dir("cw_conditional_nested");
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\necho \"start\\n\";\nrequire __DIR__ . '/sub/mid.php';\nrequire __DIR__ . '/sub/mid.php';\necho \"unreachable\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("sub/mid.php"),
        "<?php\necho \"mid\\n\";\nrequire_once __DIR__ . '/k.php';\nif ($GLOBALS['argc']) {\n    class M {}\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("sub/k.php"),
        "<?php\nif ($GLOBALS['argc']) {\n    class K {}\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    let stdout = text(&output.stdout);
    assert!(stdout.starts_with("start\nmid\nmid\n"), "{stdout}");
    assert!(stdout.contains("Cannot redeclare class M (previously declared in "), "{stdout}");
    assert!(stdout.contains("sub/mid.php:5) in "), "{stdout}");
    assert!(stdout.contains("sub/mid.php on line 5"), "{stdout}");
    assert!(!stdout.contains("unreachable"), "{stdout}");
}

/// A class declared in an `else` branch of a file that a literal `require_once` splices and that
/// the autoloader also resolves (a `new` of the class) is spliced once, not twice: the second
/// copy was "Duplicate class declaration: Auth\EL" (Symfony's security-core `ExpressionLanguage`
/// shares its short name with the aliased class it extends). `php -n` prints `auth+base`.
#[test]
fn no_interpreter_conditional_class_required_and_autoloadable_is_spliced_once() {
    let dir = make_test_dir("cw_conditional_required_autoloaded");
    fs::create_dir_all(dir.join("Base")).unwrap();
    fs::create_dir_all(dir.join("Auth")).unwrap();
    fs::write(
        dir.join("Base/EL.php"),
        "<?php\nnamespace Base;\nclass EL { public function hi() { return \"base\"; } }\n",
    )
    .unwrap();
    fs::write(dir.join("Auth/Prov.php"), "<?php\nnamespace Auth;\nclass Prov {}\n").unwrap();
    fs::write(
        dir.join("Auth/EL.php"),
        "<?php\nnamespace Auth;\nuse Base\\EL as BaseEL;\nif (!class_exists(BaseEL::class)) {\n    throw new \\LogicException(\"no\");\n} else {\n    class_exists(Prov::class);\n    class EL extends BaseEL { public function hi() { return \"auth+\" . parent::hi(); } }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function ($c) { $f = __DIR__ . '/' . str_replace('\\\\', '/', $c) . '.php'; if (is_file($f)) require_once $f; });\nrequire_once __DIR__ . '/Auth/EL.php';\necho (new Auth\\EL)->hi(), \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), "auth+base\n");
}

/// The first-use guard's helper is compiler-internal: the `Class "X" not found` Error's trace
/// shows the PHP function that used the class and nothing above it, and its line is the
/// `new`'s. `php -n` prints `o`, then `Error: Class "Missing" not found line 7`, one frame, `f`.
#[test]
fn no_interpreter_class_not_found_trace_hides_the_guard_helper() {
    let dir = make_test_dir("cw_guard_trace");
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $class): void {
    if ($class === 'Other') {
        require __DIR__ . '/Other.php';
    }
});
function f() { return new Missing(); }
function g() { return Other::C; }
function unused() { require __DIR__ . '/Missing.php'; }
echo g(), "\n";
try { f(); } catch (Error $e) {
    echo get_class($e), ': ', $e->getMessage(), ' line ', $e->getLine(), "\n";
    echo count($e->getTrace()), ' ', $e->getTrace()[0]['function'], "\n";
}
"#,
    )
    .unwrap();
    fs::write(dir.join("Other.php"), "<?php\nclass Other { const C = 'o'; }\n").unwrap();
    fs::write(dir.join("Missing.php"), "<?php\nclass Missing {}\n").unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    assert_eq!(
        text(&output.stdout),
        "o\nError: Class \"Missing\" not found line 7\n1 f\n",
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn no_interpreter_program_carries_no_interpreter_symbol() {
    let dir = include_fixture("cw_symbols");
    let mut flags = closed_flags(&dir);
    flags.push("--emit-asm".to_string());
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    compile_ok(&dir, &flags);
    let asm = fs::read_to_string(dir.join("main.s")).expect("assembly was emitted");
    for forbidden in [
        "__elephc_eval_execute",
        "__elephc_eval_include",
        "__elephc_eval_register",
        "__elephc_eval_call",
        "elephc_magician",
        "magician",
    ] {
        assert!(!asm.contains(forbidden), "no-interpreter assembly mentions {forbidden}");
    }
    assert!(asm.contains("__rt_compiled_include"), "runtime includes go through the shared routine");
    // One call per include site: the include code does not grow with the number of sites.
    let calls = asm.matches("__rt_compiled_include").count();
    assert!(calls < 20, "unexpectedly many references to the shared include routine: {calls}");

    // The linked program carries no interpreter either.
    let mut flags = closed_flags(&dir);
    flags.retain(|flag| flag != "--emit-asm");
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    compile_ok(&dir, &flags);
    let binary = fs::read(dir.join("main")).unwrap();
    let hit = |needle: &str| {
        binary.windows(needle.len()).any(|window| window == needle.as_bytes())
    };
    assert!(!hit("elephc_magician"));
    assert!(!hit("__elephc_eval_execute"));
}

/// Compiles `source` as `main.php` in a fresh dir with `@never-link-interpreter --heap-debug`, runs it, and
/// returns `(stdout, heap summary line, dir)`.
fn closed_run(prefix: &str, source: &str) -> (String, String, PathBuf) {
    closed_run_with(prefix, source, &[])
}

/// `closed_run` with extra compiler flags, e.g. `--ini display_errors=stderr` to keep a runtime
/// diagnostic off the stdout that is compared with php's.
fn closed_run_with(prefix: &str, source: &str, extra: &[&str]) -> (String, String, PathBuf) {
    let dir = make_test_dir(prefix);
    fs::write(dir.join("main.php"), source).unwrap();
    let mut flags = vec!["@never-link-interpreter", "--heap-debug"];
    flags.extend_from_slice(extra);
    compile_ok(&dir, &flags);
    let output = run(&dir);
    let heap = text(&output.stderr)
        .lines()
        .filter(|line| line.contains("leak summary") || line.starts_with("Fatal"))
        .collect::<Vec<_>>()
        .join("\n");
    (text(&output.stdout), heap, dir)
}

/// Runs `main.php` of `dir` under php and returns its stdout.
fn php_stdout(dir: &Path) -> String {
    let output = Command::new("php")
        .args(["-d", "display_errors=stderr", "-d", "log_errors=0"])
        .arg(dir.join("main.php"))
        .current_dir(dir)
        .output()
        .expect("php must be installed to pin the reference behaviour");
    text(&output.stdout)
}

const AUTOLOAD_CHAIN: &str = r#"<?php
final class Loader
{
    public array $seen = [];
    public function load(string $class): void
    {
        $this->seen[] = $class;
        echo "Loader::load($class)\n";
    }
}
function secondLoader(string $class): void
{
    echo "secondLoader($class)\n";
}
$loader = new Loader();
var_dump(spl_autoload_register([$loader, 'load']));
var_dump(spl_autoload_register('secondLoader'));
var_dump(spl_autoload_register([$loader, 'load']));
echo count(spl_autoload_functions()), "\n";
$prepended = function (string $class): void {
    echo "prepended($class)\n";
};
spl_autoload_register($prepended, true, true);
echo count(spl_autoload_functions()), "\n";
$name = 'Missing' . ($argc > 5 ? 'A' : 'B');
var_dump(class_exists($name));
var_dump(class_exists($name, false));
var_dump(interface_exists($name));
spl_autoload_call('Direct');
var_dump(spl_autoload_unregister('secondLoader'));
var_dump(spl_autoload_unregister('secondLoader'));
echo count(spl_autoload_functions()), "\n";
var_dump(class_exists('Loader'));
var_dump(class_exists($name));
echo implode(',', $loader->seen), "\n";
"#;

#[test]
fn no_interpreter_autoload_chain_runs_natively_like_php() {
    let (stdout, heap, dir) = closed_run("cw_autoload", AUTOLOAD_CHAIN);
    assert_eq!(stdout, php_stdout(&dir), "autoload chain differs from php");
    assert_eq!(heap, "HEAP DEBUG: leak summary: clean");
    // The interpreter owns no part of it.
    compile_ok(&dir, &["@never-link-interpreter", "--emit-asm"]);
    let asm = fs::read_to_string(dir.join("main.s")).unwrap();
    assert!(!asm.contains("__elephc_eval_register") && !asm.contains("__elephc_eval_execute"));
}

const EXTRACT_AND_CLOSURES: &str = r#"<?php
function f(array $a, mixed $x = null, mixed $y = null)
{
    $x = "orig";
    $n = extract($a);
    return $n . ":" . $x . ":" . ($y ?? "none");
}
function g(array $a, mixed $x = null, mixed $y = null)
{
    $x = "orig";
    $n = extract($a, EXTR_SKIP);
    return $n . ":" . $x . ":" . ($y ?? "none");
}
echo f(['x' => 'new', 'y' => 'why']), "\n";
echo g(['x' => 'new', 'y' => 'why']), "\n";
function wrap(mixed $c, int $v)
{
    $f = Closure::fromCallable($c);
    return $f($v);
}
echo wrap('abs', -4), "\n";
echo wrap(fn(int $q) => $q * 2, 21), "\n";
class K { public function m(int $q) { return $q + 1; } public static function s(int $q) { return $q + 100; } }
echo wrap([new K(), 'm'], 1), "\n";
echo wrap('K::s', 1), "\n";
try {
    wrap('no_such_fn', 1);
} catch (TypeError $e) {
    echo "TypeError\n";
}
"#;

#[test]
fn no_interpreter_extract_and_closure_from_callable_run_natively_like_php() {
    let (stdout, heap, dir) = closed_run("cw_extract", EXTRACT_AND_CLOSURES);
    assert_eq!(stdout, php_stdout(&dir), "extract/fromCallable differ from php");
    assert_eq!(heap, "HEAP DEBUG: leak summary: clean");
}

const EXTRACT_INTO_REFERENCE: &str = r#"<?php
$a = 1; $b = &$a; extract(['a' => 5]); echo $a, $b, "\n";
function f() { $a = 1; $b = &$a; extract(['a' => 7]); echo $a, $b, "\n"; }
f();
"#;

/// `extract()` writes through a local that is bound by reference: both names read the new value.
#[test]
fn no_interpreter_extract_writes_through_a_reference_bound_local() {
    let (stdout, heap, dir) = closed_run("cw_extract_ref", EXTRACT_INTO_REFERENCE);
    assert_eq!(stdout, php_stdout(&dir), "extract into a reference differs from php");
    assert_eq!(heap, "HEAP DEBUG: leak summary: clean");
}

const GET_DEFINED_VARS_AFTER_EXTRACTS: &str = r#"<?php
function f() { extract(['a' => 1]); extract(['b' => 2]); echo json_encode(array_keys(get_defined_vars())), "\n"; }
f();
function h() { extract(['a' => 1]); extract(['a' => 5, 'b' => 2], EXTR_SKIP); echo json_encode(get_defined_vars()), "\n"; }
h();
"#;

/// `get_defined_vars()` lists the keys of every earlier `extract()` of the frame, not only the last.
#[test]
fn no_interpreter_get_defined_vars_lists_every_extract_call() {
    let (stdout, heap, dir) = closed_run("cw_extract_seen", GET_DEFINED_VARS_AFTER_EXTRACTS);
    assert_eq!(stdout, php_stdout(&dir), "get_defined_vars after extract differs from php");
    assert_eq!(heap, "HEAP DEBUG: leak summary: clean");
}

/// `Closure::fromCallable([$context, $name])` with a method name known only at run time -- Carbon's
/// mixins and Laravel's `Component::createVariableFromMethod()` -- is an ARRAY literal, so it took
/// the eval bridge and refused the build without the interpreter. It converts like a gradual value now, keeping the
/// call's scope for a protected method and php's TypeError for a method the class lacks.
const FROM_CALLABLE_RUNTIME_PAIR: &str = r#"<?php
final class Greeter {
    public function hi(string $who): string { return "hi $who"; }
    protected function bye(string $who): string { return "bye $who"; }
    public function own(string $name): Closure { return Closure::fromCallable([$this, $name]); }
}
function make(object $context, string $name): Closure {
    return Closure::fromCallable([$context, $name]);
}
$g = new Greeter();
$names = $argc > 5 ? ['x'] : ['hi', 'bye', 'nope'];
echo $g->own($names[0])('c'), ' ', $g->own($names[1])('c'), ' ', make($g, $names[0])('a'), "\n";
try {
    make($g, $names[2]);
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#;

/// A named-argument static call to a class the build without the interpreter lacks is php's `Class "X" not found`
/// like the positional form, not an eval-bridge call. Laravel's `ApplicationBuilder` calls
/// `Folio::route($pages, middleware: ...)` behind `class_exists(Folio::class)` without
/// laravel/folio installed, and the routing closure refused the build without the interpreter.
#[test]
fn no_interpreter_named_argument_call_to_an_absent_class_is_class_not_found() {
    let dir = make_test_dir("cw_absent_named");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\n$b = new Builder();\necho $b->routes(\"pages\"), \"\\n\";\ntry { echo $b->force(); } catch (Error $e) { echo get_class($e), \": \", $e->getMessage(), \"\\n\"; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Builder.php"),
        "<?php\nclass Builder {\n    public function routes(?string $pages): string {\n        if (is_string($pages) && class_exists(\\Laravel\\Folio\\Folio::class)) {\n            \\Laravel\\Folio\\Folio::route($pages, middleware: [\"web\"]);\n            return \"folio\";\n        }\n        return \"none\";\n    }\n    public function force(): string { return \\Laravel\\Folio\\Folio::route(\"x\", middleware: []); }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert!(text(&output.stderr).contains("HEAP DEBUG: leak summary: clean"));
}

/// A class file whose file-scope code php runs when the class is first loaded is compiled: the code
/// becomes an initializer that the first `new`, static call, static property or constant of the
/// class (or of a subclass) runs, where php's autoload would. psysh's Hoa readline files end with
/// `register_shutdown_function(...)` and `Console::advancedInteraction()`; a build without the interpreter has no
/// autoloader to hand them to, and splicing them would run that code at boot.
#[test]
fn no_interpreter_class_file_scope_code_runs_on_first_use() {
    let dir = make_test_dir("cw_lazy_file_scope");
    fs::create_dir_all(dir.join("src/Hoa")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\necho \"boot\\n\";\nfunction open(): string { $f = new Hoa\\File(\"a\"); return $f->name(); }\nfunction count_streams(): int { return Hoa\\Stream::$opened; }\nfunction kind(): string { return Hoa\\Stream::KIND . \"/\" . Hoa\\Node::tag(); }\necho \"before\\n\";\necho open(), \" \", count_streams(), \" \", kind(), \"\\n\";\necho open(), \"\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Hoa/Stream.php"),
        "<?php\nnamespace Hoa;\nabstract class Stream {\n    public const KIND = \"stream\";\n    public static int $opened = 0;\n    public function __construct(protected string $n) { self::$opened++; }\n    public static function shutdown(): void { echo \"shutdown \", self::$opened, \"\\n\"; }\n}\nclass Node { public static function tag(): string { return \"node\"; } }\n\\register_shutdown_function([Stream::class, \"shutdown\"]);\n$registry = [\"Library\"];\necho \"Stream.php loaded \", \\count($registry), \"\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Hoa/Node.php"),
        "<?php\nnamespace Hoa;\nrequire_once __DIR__ . \"/Stream.php\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Hoa/File.php"),
        "<?php\nnamespace Hoa;\nfinal class File extends Stream {\n    public function name(): string { return \"file:\" . $this->n; }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert!(text(&output.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&output.stderr));
}

/// A class file with file-scope code that the checker then refuses is handed to the runtime
/// autoloader WHOLE: its file-scope code (hoisted in the no-interpreter round, spliced in the
/// interpreter round) is the autoloader's to run, once, and the compiled program no longer names
/// the removed class. psysh's `ProtocolWrapper.php` ends with
/// `stream_wrapper_register('hoa', ProtocolWrapper::class)`, which failed the build as an undefined
/// class once the file was deferred.
#[test]
fn deferred_class_file_takes_its_file_scope_code_along() {
    let dir = make_test_dir("cw_lazy_deferred");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("vendor")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"Hoa\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Wrapper.php"),
        "<?php\nnamespace Hoa;\nclass Wrapper {\n    public $context;\n    public function stream_open(string $path, string $mode, int $options, &$opened): bool { return true; }\n    public function stream_eof(): bool { return true; }\n    public function bad(): int { return strlen(1, 2, 3); }\n    public static function hi(): string { return 'hi'; }\n}\n\\stream_wrapper_register('hoa', Wrapper::class);\necho \"registered\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor/autoload.php"),
        "<?php\nspl_autoload_register(function (string $class): void { require __DIR__ . '/../src/' . substr($class, 4) . '.php'; });\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/vendor/autoload.php';\necho \"boot\\n\";\necho Hoa\\Wrapper::hi(), \"\\n\";\necho Hoa\\Wrapper::hi(), \"\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &["--with-eval"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// The php-parser shape of a lazy file: `Lexer.php` requires a file that declares a function behind
/// `if (!function_exists(...))` and then calls it to define its compatibility tokens. The guarded
/// declaration stays a declaration, and the call runs when `Lexer` is first used.
#[test]
fn no_interpreter_required_guarded_function_and_its_call_run_on_first_use() {
    let dir = make_test_dir("cw_lazy_required_compat");
    fs::create_dir_all(dir.join("src/P")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\nfunction lex(): string { return (new P\\Lexer())->kind(); }\necho defined(\"T_COMPAT_X\") ? \"early\" : \"late\", \"\\n\";\necho lex(), \" \", defined(\"T_COMPAT_X\") ? T_COMPAT_X : -1, \"\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/P/Lexer.php"),
        "<?php\nnamespace P;\nrequire __DIR__ . \"/compat.php\";\nclass Lexer { public function kind(): string { return \"lexer\"; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/P/compat.php"),
        "<?php\nnamespace P;\nif (!\\function_exists(\"P\\\\defineCompat\")) {\n    function defineCompat(): void { if (!\\defined(\"T_COMPAT_X\")) { \\define(\"T_COMPAT_X\", 4242); } }\n}\ndefineCompat();\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert!(text(&output.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&output.stderr));
}

/// A class file php itself refuses to load (an override incompatible with its parent's method)
/// and the files whose classes extend it never run in php, so they are notes, not a refused
/// build. psysh's Hoa `FileLink::create(string $name, string $target)` overrides
/// `File::create(string $name)`, and `FileLinkRead` / `FileLinkReadWrite` extend it.
#[test]
fn no_interpreter_class_file_php_refuses_to_load_is_a_note() {
    let dir = make_test_dir("cw_php_load_fatal");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . $class . \".php\";\n    if (is_file($file)) { require $file; }\n});\nfunction never(): string { return Worse::create('a', 'b') ? 'y' : 'n'; }\necho (new Base())->name(), \"\\n\";\nif ($argc > 5) { echo never(), \"\\n\"; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Base.php"),
        "<?php\nclass Base {\n    public static function create(string $name): bool { return true; }\n    public function name(): string { return 'base'; }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Bad.php"),
        "<?php\nclass Bad extends Base {\n    public static function create(string $name, string $target): bool { return false; }\n}\n",
    )
    .unwrap();
    fs::write(dir.join("src/Worse.php"), "<?php\nclass Worse extends Bad {}\n").unwrap();
    let output = compile(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("php refuses to load it"), "{stderr}");
    let run = run(&dir);
    assert_eq!(text(&run.stdout), php_stdout(&dir));
    assert!(text(&run.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&run.stderr));
}

/// Dumped cache files reached through computed paths run from the include table: a translation
/// catalogue that builds its result in locals, and a cache value holding anonymous classes. Both
/// were missing from it, so a binary with no interpreter answered `Failed to open stream`.
#[test]
fn no_interpreter_includes_dumped_cache_files_through_computed_paths() {
    let dir = make_test_dir("cw_dumped_cache");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("var")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Catalogue.php"),
        "<?php\nnamespace App;\nfinal class Catalogue {\n    private ?Catalogue $fallback = null;\n    public function __construct(public string $locale, private array $messages) {}\n    public function add(Catalogue $c): void { $this->fallback = $c; }\n    public function get(string $k): string { return $this->messages[$k] ?? $this->fallback?->get($k) ?? $k; }\n}\n",
    )
    .unwrap();
    fs::write(dir.join("src/Value.php"), "<?php\nnamespace App;\ninterface Value { public function value(): mixed; }\n").unwrap();
    fs::write(
        dir.join("var/catalogue.fr.php"),
        "<?php\n\nuse App\\Catalogue;\n\n$catalogue = new Catalogue('fr', array (\n  'a' => 'A-fr',\n));\n$catalogueEn = new Catalogue('en', array (\n  'b' => 'B-en',\n));\n$catalogue->add($catalogueEn);\n\nreturn $catalogue;\n",
    )
    .unwrap();
    fs::write(
        dir.join("var/metadata.php"),
        "<?php\n\n// This file has been auto-generated.\n\nreturn [['k' => 0], [0 => new class() implements \\App\\Value { public function value(): mixed { return ['deep' => 42]; } }]];\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nforeach (['fr'] as $locale) {\n    $c = include __DIR__ . '/var/catalogue.' . $locale . '.php';\n    echo $c->locale, ' ', $c->get('a'), ' ', $c->get('b'), ' ', $c->get('c'), \"\\n\";\n}\n$name = 'metadata';\n[$keys, $values] = include __DIR__ . \"/var/$name.php\";\necho json_encode($keys), ' ', json_encode($values[0]->value()), \"\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter", "--heap-debug"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    let run = run(&dir);
    assert_eq!(text(&run.stdout), "fr A-fr B-en c\n{\"k\":0} {\"deep\":42}\n");
    assert!(text(&run.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&run.stderr));
}

/// A method or function reflected from a run-time value knows where it was declared: the Symfony
/// Demo reads its controller's source through `getFileName()` on every page, and its row carried
/// no location, so the file was `""`.
#[test]
fn no_interpreter_reflected_members_know_their_file_and_lines() {
    let dir = make_test_dir("cw_member_location");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Ctl.php"),
        "<?php\nnamespace App;\n\nabstract class Base {\n    public function inherited(int $a): int {\n        return $a;\n    }\n}\n\nfinal class Ctl extends Base {\n    public function index(string $x = 'd'): string\n    {\n        return $x;\n    }\n    public static function st(): int { return 1; }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nuse App\\Ctl;\nfunction plain(int $x) {\n    return $x;\n}\n$cases = [\n    new ReflectionMethod(new Ctl(), 'index'),\n    new ReflectionMethod(Ctl::class, 'st'),\n    new ReflectionMethod(new Ctl(), 'inherited'),\n    new ReflectionFunction('plain'),\n];\nforeach ($cases as $r) {\n    echo $r->getName(), ' ', basename($r->getFileName()), ' ', $r->getStartLine(), ' ', $r->getEndLine(), \"\\n\";\n}\n$m = new ReflectionMethod(new Ctl(), 'index');\necho trim(file($m->getFileName())[$m->getStartLine() - 1]), \"\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(
        text(&run(&dir).stdout),
        "index Ctl.php 11 14\nst Ctl.php 15 15\ninherited Ctl.php 5 7\nplain main.php 3 5\n\
         public function index(string $x = 'd'): string\n"
    );
}

/// The project's data files are parsed after the entry's includes and join the same compile. They
/// went through the resolver that starts a compile, which numbered files from 1 again, so a data
/// file took the identity of a class file: `getFileName()` answered `sg.php` for a Symfony Demo
/// controller, and every exception named a language table.
#[test]
fn no_interpreter_data_files_keep_the_identity_of_included_class_files() {
    let dir = make_test_dir("cw_source_identity");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::write(dir.join("aaa_data.php"), "<?php\nreturn ['a' => 1];\n").unwrap();
    fs::write(
        dir.join("lib.php"),
        "<?php\nclass Lib {\n    public function go() {\n        throw new Exception('x');\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/lib.php';\necho basename((new ReflectionMethod('Lib', 'go'))->getFileName()), \"\\n\";\ntry { (new Lib())->go(); } catch (Exception $e) { echo basename($e->getFile()), ':', $e->getLine(), \"\\n\"; }\n",
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), "lib.php\nlib.php:4\n");
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// `include` goes by a file's content, not its name: a dumped `.map` is a data file like any other.
#[test]
fn no_interpreter_includes_a_php_data_file_of_any_extension() {
    let dir = make_test_dir("cw_map_extension");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(dir.join("templates.map"), "<?php\n\nreturn ['a' => 'first'];\n").unwrap();
    fs::write(dir.join("notes.map"), "not php at all\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\n$file = __DIR__ . '/templates' . '.map';\n$map = include $file;\necho $map['a'], \"\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), "first\n");
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// A class file whose parent no file declares stays out of the program, but loading it still does
/// what php does: it asks the autoloaders for the parent, then fails. Symfony's
/// `ClassExistenceResource` turns that into the `ReflectionException` its `FileLoader` skips, so a
/// fixture over a dev-only bundle does not stop `debug:autowiring`.
#[test]
fn no_interpreter_loading_a_class_with_a_missing_parent_fails_like_php() {
    let dir = make_test_dir("cw_missing_parent");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(dir.join("src/Fix.php"), "<?php\nnamespace App;\nuse Vendor\\Missing\\Base;\nclass Fix extends Base {}\n").unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
class Loader {
    public function load(string $c): void {
        $f = __DIR__ . '/src/' . substr($c, 4) . '.php';
        if (str_starts_with($c, 'App\\') && is_file($f)) { require $f; }
    }
}
spl_autoload_register([new Loader(), 'load']);
try { var_dump(class_exists('App\Fix')); } catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), "\n"; }
spl_autoload_register(function (string $c) { echo "asked $c\n"; throw new ReflectionException("no $c"); });
try { var_dump(class_exists('App\Fix')); } catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), "\n"; }
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// A config file returning a closure is reached by a computed path, as a framework's loader does
/// with ux-live-component's `config/routes.php`, and the closure needs no `static` to be a unit.
#[test]
fn no_interpreter_answers_a_computed_include_of_a_file_returning_a_closure() {
    let dir = make_test_dir("cw_config_closure");
    fs::create_dir_all(dir.join("config")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("config/routes.php"),
        "<?php\nreturn function (array $routes) {\n    $routes[] = 'live';\n    return $routes;\n};\n",
    )
    .unwrap();
    // doctrine-bundle's config files open with this directive.
    fs::write(
        dir.join("config/dbal.php"),
        "<?php\n\ndeclare(strict_types=1);\n\nnamespace App\\Config;\n\nreturn static function (array $routes) {\n    $routes[] = 'dbal';\n    return $routes;\n};\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
class Loader {
    public function load(string $path): mixed { return include $path; }
}
foreach (['routes', 'dbal'] as $name) {
    $configure = (new Loader)->load(__DIR__ . '/config/' . $name . '.php');
    echo get_debug_type($configure), ' ', implode(',', $configure(['home'])), "\n";
}
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// Every refused condition of a `match` is compiled to php's fault in one round: each round is a
/// full check of the program, and `SymfonyCaster` spent four of them on four arms of one `match`.
///
/// The default build types each demotable fault in the round that meets it
/// (`CheckOptions::tolerate_runtime_faults`), so the whole program is checked once.
#[test]
fn no_interpreter_demotes_every_match_condition_in_one_round() {
    let log = compile_match_rounds_fixture("cw_match_rounds", None);
    let checks = log.matches("[elephc-typecheck] round").count();
    assert_eq!(checks, 1, "the round that meets the faults also types their demotion");
}

/// The same `match` with fault tolerance off (`ELEPHC_TOLERATE_RUNTIME_FAULTS=0`): the first check
/// refuses, and it must refuse every arm at once, so a single re-check passes.
#[test]
fn no_interpreter_demotes_every_match_condition_in_one_refusing_round() {
    let log = compile_match_rounds_fixture("cw_match_rounds_untolerated", Some("0"));
    let checks = log.matches("[elephc-typecheck] round").count();
    // The undefined constants are no longer refusals, so even without fault tolerance the first
    // check passes and no re-check is needed.
    assert_eq!(checks, 1, "nothing refuses, so one check passes");
}

/// Compiles the three-undefined-constant `match` project, asserts each arm is compiled to php's
/// `Error` and the binary prints what php prints, and returns the compiler's log.
fn compile_match_rounds_fixture(prefix: &str, tolerate_runtime_faults: Option<&str>) -> String {
    let dir = make_test_dir(prefix);
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Caster.php"),
        "<?php\nnamespace App;\nclass State { public const KNOWN = 0; }\nclass Caster {\n    public static function name(int $s): string {\n        return match ($s) {\n            State::KNOWN => 'known',\n            State::ONE => 'one',\n            State::TWO => 'two',\n            State::THREE => 'three',\n            default => 'other',\n        };\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $c): void {
    $f = __DIR__ . '/src/' . substr($c, 4) . '.php';
    if (str_starts_with($c, 'App\\') && is_file($f)) { require $f; }
});
echo App\Caster::name(0), "\n";
try { echo App\Caster::name(5), "\n"; } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
"#,
    )
    .unwrap();
    let mut command = Command::new(elephc_bin());
    command.arg("build");
    command
        .env("XDG_CACHE_HOME", dir.join("cache-root"))
        .env("ELEPHC_TYPECHECK_TIMES", "1")
        .env("ELEPHC_NEVER_LINK_INTERPRETER", "1")
        .current_dir(&dir)
        .args(["--php-version", "8.5"])
        .arg(dir.join("main.php"));
    if let Some(value) = tolerate_runtime_faults {
        command.env("ELEPHC_TOLERATE_RUNTIME_FAULTS", value);
    }
    let output = command.output().expect("failed to spawn elephc");
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    let log = format!("{}{}", text(&output.stdout), text(&output.stderr));
    // An undefined class constant is a run-time lookup, not a demoted fault: no note names it.
    assert!(!log.contains("Undefined constant App\\State::"), "constants need no demotion note:\n{log}");
    // php -n 8.5.10 on the same files prints exactly this.
    assert_eq!(text(&run(&dir).stdout), "known\nError: Undefined constant App\\State::ONE\n");
    log
}

/// A rebuild starts from the refusals the first build remembered. A class php cannot load, and
/// what extends it at any depth, must then come out the same as on the first build: the memo used
/// to hand them to a run-time autoloader that a build without the interpreter does not have, and every rebuild of
/// the Symfony Demo failed.
#[test]
fn no_interpreter_rebuild_keeps_what_php_cannot_load() {
    let dir = make_test_dir("cw_rebuild_memo");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Base.php"),
        "<?php\nnamespace App;\nuse Vendor\\Missing\\Parent1;\nabstract class Base extends Parent1 {}\n",
    )
    .unwrap();
    fs::write(dir.join("src/Middle.php"), "<?php\nnamespace App;\nabstract class Middle extends Base {}\n").unwrap();
    fs::write(dir.join("src/Leaf.php"), "<?php\nnamespace App;\nclass Leaf extends Middle {}\n").unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $c): void {
    $f = __DIR__ . '/src/' . substr($c, 4) . '.php';
    if (str_starts_with($c, 'App\\') && is_file($f)) { require $f; }
});
foreach (['App\Leaf', 'App\Middle'] as $name) {
    try { var_dump(class_exists($name)); } catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), "\n"; }
}
"#,
    )
    .unwrap();
    let expected = php_stdout(&dir);
    for round in 0..2 {
        let output = compile(&dir, &["@never-link-interpreter"]);
        assert!(output.status.success(), "build {round}: {}{}", text(&output.stdout), text(&output.stderr));
        assert_eq!(text(&run(&dir).stdout), expected, "build {round}");
    }
}

/// A dependency class reached only through a name concatenated at run time is compiled: each
/// branch the concatenation can spell is a candidate. Scripts of a package are not classes, and a
/// package installed for development stays out.
#[test]
fn no_interpreter_compiles_a_dependency_class_a_concatenated_name_reaches() {
    let dir = make_test_dir("cw_vendor_roots");
    fs::create_dir_all(dir.join("vendor/acme/lib/src/bin")).unwrap();
    fs::create_dir_all(dir.join("vendor/acme/devtool/src")).unwrap();
    fs::create_dir_all(dir.join("vendor/composer")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("vendor/composer/installed.json"),
        r#"{"packages":[
{"name":"acme/lib","autoload":{"psr-4":{"Acme\\Lib\\":"src/"}},"install-path":"../acme/lib"},
{"name":"acme/devtool","autoload":{"psr-4":{"Acme\\Dev\\":"src/"}},"install-path":"../acme/devtool"}
],"dev-package-names":["acme/devtool"]}"#,
    )
    .unwrap();
    fs::write(
        dir.join("vendor/acme/lib/composer.json"),
        r#"{"name":"acme/lib","autoload":{"psr-4":{"Acme\\Lib\\":"src/"}}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("vendor/acme/devtool/composer.json"),
        r#"{"name":"acme/devtool","autoload":{"psr-4":{"Acme\\Dev\\":"src/"}}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("vendor/acme/lib/src/Listed.php"),
        "<?php\nnamespace Acme\\Lib;\nclass Listed { public function hi(): string { return 'listed'; } }\n",
    )
    .unwrap();
    // A script whose require fails: compiling it as a class would stop the build.
    fs::write(
        dir.join("vendor/acme/lib/src/bin/tool.php"),
        "<?php\nrequire __DIR__ . '/no-such-file.php';\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor/acme/devtool/src/Dev.php"),
        "<?php\nnamespace Acme\\Dev;\nclass Dev { public function hi(): int { return strlen(1, 2, 3); } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $class): void {
    $file = __DIR__ . '/vendor/acme/lib/src/' . substr($class, strlen('Acme\Lib\\')) . '.php';
    if (is_file($file)) { require $file; }
});
$name = 'Acme\Lib\\' . ($argc > 5 ? 'Other' : 'Listed');
echo (new $name)->hi(), "\n";
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), "listed\n");
}

/// A container registration globs a dependency's directory, as symfony's validator constraints are
/// registered (`$loader->load('Ns\\', $dir.'/*Validator.php')`): every class the glob matches is
/// compiled, though only the listing at run time names it. A class of the same dependency that
/// nothing reaches stays out of the binary: the project's classes and the globbed ones are the
/// roots, not every class of every dependency.
#[test]
fn no_interpreter_compiles_the_dependency_classes_a_registration_globs() {
    let dir = make_test_dir("cw_glob_roots");
    fs::create_dir_all(dir.join("vendor/acme/lib/src/Rules")).unwrap();
    fs::create_dir_all(dir.join("vendor/composer")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("vendor/composer/installed.json"),
        r#"{"packages":[{"name":"acme/lib","autoload":{"psr-4":{"Acme\\Lib\\":"src/"}},"install-path":"../acme/lib"}]}"#,
    )
    .unwrap();
    fs::write(
        dir.join("vendor/acme/lib/composer.json"),
        r#"{"name":"acme/lib","autoload":{"psr-4":{"Acme\\Lib\\":"src/"}}}"#,
    )
    .unwrap();
    for (class, word) in [("LengthRule", "length"), ("RangeRule", "range")] {
        fs::write(
            dir.join(format!("vendor/acme/lib/src/Rules/{class}.php")),
            format!("<?php\nnamespace Acme\\Lib\\Rules;\nclass {class} {{ public function hi(): string {{ return '{word}'; }} }}\n"),
        )
        .unwrap();
    }
    fs::write(
        dir.join("vendor/acme/lib/src/Rules/Helper.php"),
        "<?php\nnamespace Acme\\Lib\\Rules;\nclass Helper { public function hi(): string { return 'never-reached-marker'; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $class): void {
    $file = __DIR__ . '/vendor/acme/lib/src/' . str_replace('\\', '/', substr($class, strlen('Acme\Lib\\'))) . '.php';
    if (is_file($file)) { require $file; }
});
final class Loader
{
    public function load(string $prefix, string $resource): void
    {
        $found = [];
        foreach (glob($resource) as $file) { $found[] = $prefix . basename($file, '.php'); }
        sort($found);
        foreach ($found as $class) { echo (new $class)->hi(), "\n"; }
    }
}
(new Loader())->load('Acme\\Lib\\Rules\\', __DIR__ . '/vendor/acme/lib/src/Rules/*Rule.php');
"#,
    )
    .unwrap();
    assert_eq!(php_stdout(&dir), "length\nrange\n");
    compile_ok(&dir, &[]);
    assert_eq!(text(&run(&dir).stdout), "length\nrange\n");
    let binary = fs::read(dir.join("main")).unwrap();
    let marker = b"never-reached-marker";
    assert!(
        !binary.windows(marker.len()).any(|window| window == marker),
        "a dependency class nothing reaches is not compiled"
    );
}

/// php autoloads nothing for a class named only in a parameter type, an `instanceof` or a
/// `catch`: such a class is not compiled, and `class_exists($name, false)` stays false for it as in
/// php. An interface a used class implements is still loaded through that class.
#[test]
fn no_interpreter_does_not_load_a_class_only_types_name() {
    let dir = make_test_dir("cw_lazy_types");
    // A Composer dependency: its classes are compiled only when something reaches them.
    fs::create_dir_all(dir.join("vendor/acme/lib/src")).unwrap();
    fs::create_dir_all(dir.join("vendor/composer")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("vendor/composer/installed.json"),
        r#"{"packages":[{"name":"acme/lib","autoload":{"psr-4":{"Acme\\":"src/"}},"install-path":"../acme/lib"}]}"#,
    )
    .unwrap();
    fs::write(dir.join("vendor/acme/lib/composer.json"), r#"{"name":"acme/lib","autoload":{"psr-4":{"Acme\\":"src/"}}}"#).unwrap();
    let class = |name: &str, body: &str| {
        fs::write(dir.join(format!("vendor/acme/lib/src/{name}.php")), format!("<?php\nnamespace Acme;\n{body}\n")).unwrap();
    };
    class("Shape", "interface Shape { public function name(): string; }");
    class("Used", "class Used implements Shape { public function name(): string { return 'used'; } }");
    class("OnlyTyped", "class OnlyTyped { public function marker(): string { return 'only-typed-marker'; } }");
    class("NeverThrown", "class NeverThrown extends \\Exception { public function marker(): string { return 'never-thrown-marker'; } }");
    fs::write(
        dir.join("vendor/autoload.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/acme/lib/src/' . substr($c, 5) . '.php'; if (is_file($f)) { require $f; } });\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
require __DIR__ . '/vendor/autoload.php';
use Acme\{Shape, OnlyTyped, Used, NeverThrown};
function show(Shape $s, ?OnlyTyped $o = null): string { return $s->name() . ($o instanceof OnlyTyped ? '!' : ''); }
try { echo show(new Used()), "\n"; } catch (NeverThrown $e) { echo $e->marker(); }
var_dump(class_exists('Acme\OnlyTyped', false));
var_dump(new Used() instanceof OnlyTyped);
var_dump(new Used() instanceof Shape);
"#,
    )
    .unwrap();
    let expected = php_stdout(&dir);
    assert_eq!(expected, "used\nbool(false)\nbool(false)\nbool(true)\n");
    compile_ok(&dir, &[]);
    assert_eq!(text(&run(&dir).stdout), expected);
    let binary = fs::read(dir.join("main")).unwrap();
    for marker in [&b"only-typed-marker"[..], b"never-thrown-marker"] {
        assert!(
            !binary.windows(marker.len()).any(|window| window == marker),
            "{} is compiled though only types name its class",
            String::from_utf8_lossy(marker)
        );
    }
}

/// A bridge to an optional dependency is compiled too. Its class over the missing package cannot
/// load, so what uses that class only has to compile: `AmpResponse` writes `AmpClientState`
/// properties, and flex's `Downloader` indexes what a Composer method returns.
#[test]
fn no_interpreter_compiles_code_over_a_class_that_cannot_load() {
    let dir = make_test_dir("cw_absent_bridge");
    fs::write(
        dir.join("main.php"),
        r#"<?php
class Gone { public function load(): void {} }
function write(AbsentState $multi, int $id) {
    $multi->lastTimeout = null;
    $multi->openHandles[$id] = 1;
    ++$multi->responseCount;
    unset($multi->pushed['site'][$id]);
}
function read(Gone $repo) {
    $result = $repo->load();
    return $result['packages'] ?? [];
}
echo function_exists('write') ? "compiled\n" : "missing\n";
if ($argc > 5) { write(new stdClass, 1); read(new Gone); }
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), "compiled\n");
}

/// A builtin without a run-time wrapper stays reachable by the name a string holds: twig registers
/// `'json_encode'` as a filter and `ReflectionCallable` turns the name into a closure.
#[test]
fn no_interpreter_calls_a_builtin_a_string_names() {
    let dir = make_test_dir("cw_builtin_by_name");
    fs::write(
        dir.join("main.php"),
        r#"<?php
function close(mixed $name) { return \Closure::fromCallable($name); }
foreach (['json_encode', 'max', 'min', 'range', 'implode', 'round', 'strip_tags', 'number_format'] as $name) {
    echo (new ReflectionFunction(close($name)))->getNumberOfParameters(), ' ';
}
echo "\n", close('json_encode')(['a' => 1]), ' ', close('max')(1, 5, 3), ' ', close('max')([2, 9]), ' ';
echo close('min')(4, 2), ' ', implode(',', close('range')(1, 3)), ' ', close('implode')('-', [1, 2]), ' ';
echo close('round')(1.26, 1), ' ', close('strip_tags')('<b>x</b>'), ' ', close('number_format')(1234.5, 1), "\n";
$name = 'json_encode';
echo $name([1]), ' ', implode(',', array_map('round', [1.4, 2.6])), ' ', call_user_func('max', 3, 8), "\n";
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// A literal that only names an array element or asks whether a function exists is never a value
/// a call receives, so it declares no wrapper: the throwable trace prelude's `$frame['file']`
/// gave every program that throws a `file()` wrapper and the seven stream helpers it calls, 8% of
/// a small program's assembly. A builtin name held as a value keeps its wrapper.
#[test]
fn no_interpreter_declares_no_wrapper_for_a_literal_only_used_as_a_key() {
    let dir = make_test_dir("cw_builtin_key_literal");
    fs::write(
        dir.join("main.php"),
        r#"<?php
$frame = [];
$frame['file'] = 'a.php';
$frame['strip_tags'] = 'b';
echo $frame['file'], isset($frame['json_encode']) ? 'y' : 'n';
echo array_key_exists('number_format', $frame) ? 'y' : 'n', function_exists('implode') ? 'y' : 'n';
$name = 'round';
echo ' ', $name(1.6), "\n";
"#,
    )
    .unwrap();
    let output = compile(&dir, &["--emit-asm"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    let asm = fs::read_to_string(dir.join("main.s")).unwrap();
    for key in ["file", "strip_tags", "json_encode", "number_format", "implode"] {
        assert!(
            !asm.contains(&format!("@fn name=__elephc_callable_{key} ")),
            "a wrapper was declared for the key '{key}'"
        );
    }
    assert!(asm.contains("@fn name=__elephc_callable_round "), "the called name lost its wrapper");
    assert!(!asm.contains("@fn name=__elephc_file_context "), "the stream helpers came back");
    let output = compile(&dir, &[]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// A literal naming what a wrapper cannot call declares none, and the program runs as php's:
/// an extension builtin `--strict-php` hides (`clamp`), the user function that shadows one, and a
/// dedicated syntax (`buffer_new`), which is no function a name can call.
#[test]
fn no_interpreter_declares_no_wrapper_a_name_cannot_call() {
    let cases: [(&str, &[&str], &str); 3] = [
        (
            "hidden",
            &["--strict-php", "--php-version", "8.5"],
            "<?php\n$n = $argc > 5 ? 'clamp' : 'strlen';\necho $n('abc'), \"\\n\";\n",
        ),
        (
            "shadowed",
            &["--strict-php", "--php-version", "8.5"],
            "<?php\nfunction clamp(int $v, int $lo, int $hi): int { return max($lo, min($hi, $v)); }\n$n = $argc > 5 ? 'strlen' : 'clamp';\necho $n(15, 1, 9), \"\\n\";\n",
        ),
        (
            "syntax",
            &[],
            "<?php\n$m = $argc > 5 ? 'buffer_new' : 'strtoupper';\necho $m('x'), \"\\n\";\n",
        ),
    ];
    for (label, flags, source) in cases {
        let dir = make_test_dir(&format!("cw_no_wrapper_{label}"));
        fs::write(dir.join("main.php"), source).unwrap();
        let output = compile(&dir, flags);
        assert!(output.status.success(), "{label}: {}{}", text(&output.stdout), text(&output.stderr));
        assert_eq!(text(&run(&dir).stdout), php_stdout(&dir), "{label}");
    }
}

/// php evaluates a class constant when it is read, so a class naming a constant of an extension
/// that is not installed still loads: symfony's `RedisCaster` and `\Redis::FAILOVER_NONE`.
#[test]
fn no_interpreter_reflects_a_class_whose_constant_names_an_absent_extension() {
    let dir = make_test_dir("cw_absent_constant");
    fs::write(
        dir.join("main.php"),
        r#"<?php
class Caster { public const OK = 1; public const MODES = [\AbsentExt::NONE => 'none']; }
$class = new ReflectionClass(class_exists($argv[1] ?? 'Caster') ? ($argv[1] ?? 'Caster') : 'stdClass');
echo $class->getName(), ' ', Caster::OK, ' ', var_export($class->hasConstant('OK'), true), "\n";
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// PHPUnit-based helpers ship with production packages (`Symfony\Component\Form\Test\TypeTestCase`)
/// while phpunit stays uninstalled. A build without the interpreter compiles them, and php fails to load them: the
/// compiler's `PHPUnit\Framework\TestCase` alias, whose API is partial, must not stand in for it.
#[test]
fn no_interpreter_declares_no_phpunit_alias() {
    let dir = make_test_dir("cw_phpunit_alias");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Helper.php"),
        "<?php\nnamespace App;\nuse PHPUnit\\Framework\\TestCase;\nabstract class Helper extends TestCase {\n    public function mock(): object { return $this->createMock(\\stdClass::class); }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
spl_autoload_register(function (string $c): void {
    $f = __DIR__ . '/src/' . substr($c, 4) . '.php';
    if (str_starts_with($c, 'App\\') && is_file($f)) { require $f; }
});
var_dump(class_exists('PHPUnit\Framework\TestCase'));
try { var_dump(class_exists('App\Helper')); } catch (Throwable $t) { echo get_class($t), ': ', $t->getMessage(), "\n"; }
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// A function no code calls can still be reached by the name a string holds: a build without the interpreter keeps
/// it for `ReflectionFunction`, `function_exists()` and a call through the name.
#[test]
fn no_interpreter_keeps_a_function_only_a_string_names() {
    let source = r#"<?php
namespace App { function by_name(int $v): int { return $v + 1; } }
namespace {
function pick() { return ['n' => 'App\by_name']; }
$name = pick()['n'];
$r = new ReflectionFunction($name);
echo $r->getName(), ' ', $r->getNumberOfParameters(), "\n";
var_dump(function_exists($name));
}
"#;
    let (stdout, _, dir) = closed_run("cw_function_by_string", source);
    assert_eq!(stdout, php_stdout(&dir));
}

/// The project's `autoload` classes are compiled whether or not code names them, the ones of
/// `autoload-dev` are not: a test class's `bootstrap.php` requires `vendor/autoload.php`.
#[test]
fn no_interpreter_roots_the_project_autoload_but_not_its_dev_autoload() {
    let dir = make_test_dir("cw_project_roots");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("tests")).unwrap();
    fs::write(
        dir.join("composer.json"),
        r#"{"autoload":{"psr-4":{"App\\\\":"src/"}},"autoload-dev":{"psr-4":{"App\\\\Tests\\\\":"tests/"}}}"#,
    )
    .unwrap();
    fs::write(dir.join("src/Listed.php"), "<?php\nnamespace App;\nclass Listed { public function hi() { return 'listed'; } }\n").unwrap();
    fs::write(dir.join("lib.php"), "<?php\nclass Lib {}\n").unwrap();
    fs::write(dir.join("tests/Boot.php"), "<?php\nnamespace App\\Tests;\nrequire __DIR__ . '/../lib.php';\nclass Boot {}\n").unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
require __DIR__ . '/lib.php';
$class = 'App\\' . 'Listed';
var_dump(class_exists($class, false));
echo (new ReflectionClass($class))->getShortName(), "\n";
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert!(text(&run(&dir).stdout).ends_with("Listed\n"), "{}", text(&run(&dir).stdout));
}

/// `class_exists()` runs the loaders whatever spelling names the class: a property read was asked
/// natively only, so `ClassExistenceResource` never learned that a fixture over a dev-only bundle
/// cannot load. A name held in an element and one that takes the variant path too.
#[test]
fn no_interpreter_probe_of_a_property_runs_the_autoloaders() {
    let (stdout, _, dir) = closed_run(
        "cw_probe_property",
        r#"<?php
class Holder { public string $name = 'Far\\Away'; public array $names = ['k' => 'Far\\Other'];
    public function probe() { return class_exists($this->name); }
    public function element() { return class_exists($this->names['k']); } }
spl_autoload_register(function (string $c) { echo "asked $c\n"; });
$h = new Holder();
var_dump($h->probe(), $h->element());
"#,
    );
    assert!(stdout.contains("asked Far\\Away"), "{stdout}");
    assert_eq!(stdout, php_stdout(&dir));
}

/// A function of an included file is compiled under a generated symbol and answers to its public
/// name: `debug:twig` reflects `twig_get_form_parent()` from a string.
#[test]
fn no_interpreter_reflects_a_function_of_an_included_file_by_name() {
    let dir = make_test_dir("cw_variant_reflection");
    fs::write(dir.join("lib.php"), "<?php\nnamespace App;\nfunction by_name(int $v): int { return $v + 1; }\n").unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
require __DIR__ . '/lib.php';
$name = 'App\\' . 'by_' . 'name';
$r = new ReflectionFunction($name);
echo $r->getName(), ' ', $r->getNumberOfParameters(), "\n";
echo $name(2), "\n";
"#,
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    assert!(output.status.success(), "{}{}", text(&output.stdout), text(&output.stderr));
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// A backend re-run is a new process: a file the first round classified as harmless (here, one
/// php refuses to load) stays harmless, while one it inherits with no such verdict still refuses
/// the build. `KernelBrowser` was a note in the first round of the Symfony Demo build and a
/// reason to refuse it in the second.
#[test]
fn no_interpreter_rerun_keeps_the_harmless_verdict_of_a_deferred_file() {
    let dir = make_test_dir("cw_rerun_harmless");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . $class . \".php\";\n    if (is_file($file)) { require $file; }\n});\nfunction never(): string { return (new Browser())->name(); }\necho \"ok\\n\";\nif ($argc > 5) { echo never(), \"\\n\"; }\n",
    )
    .unwrap();
    fs::write(dir.join("src/Browser.php"), "<?php\nclass Browser {}\n").unwrap();
    let file = dir.join("src/Browser.php").canonicalize().unwrap();
    let rerun = |harmless: bool| {
        let mut cmd = Command::new(elephc_bin());
        cmd.arg("build");
        cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
        cmd.env("ELEPHC_DEFERRED_CLASS_FILES", &file);
        if harmless {
            cmd.env("ELEPHC_HARMLESS_DEFERRED_CLASS_FILES", &file);
        }
        cmd.env("ELEPHC_NEVER_LINK_INTERPRETER", "1");
        cmd.current_dir(&dir).arg("--php-version").arg("8.5").arg(dir.join("main.php"));
        cmd.output().expect("failed to spawn elephc")
    };
    let refused = rerun(false);
    let refused_text = format!("{}{}", text(&refused.stdout), text(&refused.stderr));
    assert!(!refused.status.success(), "{refused_text}");
    assert!(refused_text.contains("handed to the runtime autoloader"), "{refused_text}");
    let kept = rerun(true);
    assert!(kept.status.success(), "{}{}", text(&kept.stdout), text(&kept.stderr));
}

/// A class file whose parent no file declares (symfony/framework-bundle's `KernelBrowser` over
/// the dev-only browser-kit) is one php refuses to load (`Class "…" not found`), so it and its
/// subclasses are notes, not a refused build without the interpreter.
#[test]
fn no_interpreter_class_file_with_a_missing_parent_is_a_note() {
    let dir = make_test_dir("cw_missing_parent");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . $class . \".php\";\n    if (is_file($file)) { require $file; }\n});\nfunction never(): string { return (new Browser2())->name(); }\necho (new Base())->name(), \"\\n\";\nif ($argc > 5) { echo never(), \"\\n\"; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Base.php"),
        "<?php\nclass Base {\n    public function name(): string { return 'base'; }\n}\n",
    )
    .unwrap();
    fs::write(dir.join("src/Browser.php"), "<?php\nclass Browser extends AbstractBrowserFromDevPackage {}\n").unwrap();
    fs::write(dir.join("src/Browser2.php"), "<?php\nclass Browser2 extends Browser {}\n").unwrap();
    let output = compile(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("php refuses to load it"), "{stderr}");
    let run = run(&dir);
    assert_eq!(text(&run.stdout), php_stdout(&dir));
    assert!(text(&run.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&run.stderr));
}

#[test]
fn no_interpreter_closure_from_callable_of_a_runtime_method_pair() {
    let (stdout, heap, dir) = closed_run("cw_fromcallable_pair", FROM_CALLABLE_RUNTIME_PAIR);
    assert_eq!(stdout, php_stdout(&dir), "fromCallable pair differs from php");
    assert_eq!(heap, "HEAP DEBUG: leak summary: clean");
}

#[test]
fn no_interpreter_indexes_composers_generated_runtime_classes() {
    let dir = make_test_dir("cw_composer");
    fs::write(
        dir.join("composer.json"),
        r#"{"autoload": {"psr-4": {"App\\": "src/"}}}"#,
    )
    .unwrap();
    fs::create_dir_all(dir.join("vendor/composer")).unwrap();
    fs::write(
        dir.join("vendor/composer/autoload_classmap.php"),
        "<?php\n\n$vendorDir = dirname(__DIR__);\n$baseDir = dirname($vendorDir);\n\nreturn array(\n    'Composer\\\\InstalledVersions' => $vendorDir . '/composer/InstalledVersions.php',\n);\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor/composer/InstalledVersions.php"),
        "<?php\nnamespace Composer;\nclass InstalledVersions\n{\n    public static function isInstalled(string $package): bool\n    {\n        return $package === 'known/package';\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        r#"<?php
use Composer\InstalledVersions;
$package = $argc > 5 ? 'other/package' : 'known/package';
var_dump(InstalledVersions::isInstalled($package));
var_dump(InstalledVersions::isInstalled('absent/package'));
"#,
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    assert_eq!(text(&run(&dir).stdout), "bool(true)\nbool(false)\n");
}

const MIXED_RECEIVER_CONSTANT_DEFAULT: &str = r####"<?php
namespace K;

interface HttpKernelInterface
{
    public const MAIN_REQUEST = 1;
    public function handle(Req $request, int $type = HttpKernelInterface::MAIN_REQUEST, bool $catch = true): string;
}

final class Req {}

abstract class Base implements HttpKernelInterface
{
    public function handle(Req $request, int $type = HttpKernelInterface::MAIN_REQUEST, bool $catch = true): string
    {
        return "handled $type";
    }
}

final class App extends Base {}

final class Other
{
    public function handle(string $x = 'a'): string { return "other $x"; }
}

function make(int $n): mixed
{
    return $n > 5 ? new Other() : new App();
}

$k = make($argc);
echo $k->handle(new Req()), "\n";
"####;

/// A boxed receiver calling a method with an OMITTED parameter whose default is a constant
/// expression (`int $type = HttpKernelInterface::MAIN_REQUEST`): the dispatch folds the default
/// to its literal. Before, the candidate was dropped and a build without the interpreter (which has no
/// interpreter to answer the call) died as "Call to undefined method".
#[test]
fn no_interpreter_mixed_receiver_call_stages_a_constant_expression_default() {
    let (stdout, heap, dir) = closed_run("cw_const_default", MIXED_RECEIVER_CONSTANT_DEFAULT);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "handled 1\n");
    assert!(heap.contains("clean"), "{heap}");
}

const CALLABLE_PARAMETER_THROUGH_BOXED_RECEIVER: &str = r####"<?php
class Resolver
{
    public function run(callable $callable, string $arg): string
    {
        $reflected = new ReflectionFunction($callable(...));
        return $reflected->getNumberOfParameters() . ':' . $callable($arg);
    }

    public function maybe(?callable $callable): string
    {
        return $callable === null ? 'none' : (string) $callable('x');
    }

    public function twice(string $name): string
    {
        return $name . $name;
    }
}

class Other
{
    public function run(string $a, string $b): string
    {
        return $a . $b;
    }
}

function make(int $n): mixed
{
    return $n > 5 ? new Other() : new Resolver();
}

$resolver = make($argc);
$suffix = static fn (string $s): string => $s . '!';
echo $resolver->run($suffix, 'a'), "\n";
echo $resolver->maybe($suffix), "\n";
echo $resolver->maybe(null), "\n";
"####;

/// A `mixed` receiver's candidate call must hand a `callable` parameter the descriptor inside the
/// boxed argument, not the box. The callee's `$callable(...)` and `new ReflectionFunction($callable)`
/// read the box as a descriptor: Symfony's runtime (`GenericRuntime::getResolver()`) died on it.
#[test]
fn no_interpreter_boxed_receiver_passes_a_callable_parameter_its_descriptor() {
    let (stdout, heap, dir) =
        closed_run("cw_callable_param", CALLABLE_PARAMETER_THROUGH_BOXED_RECEIVER);
    assert_eq!(stdout, php_stdout(&dir));
    assert!(heap.contains("clean"), "{heap}");
}

/// A class string handed to a private helper that probes and instantiates its parameter
/// (`$this->addIfExists(Pass::class)` → `if (class_exists($class)) { new $class(); }`) is part of
/// the world. symfony/framework-bundle registers a dozen compiler passes this way, and the
/// no-interpreter console could not build its container without them.
#[test]
fn no_interpreter_class_string_parameter_reaches_the_probed_class() {
    let dir = make_test_dir("cw_param_class_string");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/Pass.php"),
        "<?php\nnamespace App;\nclass Pass { public function name(): string { return 'pass'; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Bundle.php"),
        "<?php\nnamespace App;\nclass Bundle {\n    private array $passes = [];\n    public function build(): array {\n        $this->addIfExists(Pass::class);\n        $this->addIfExists('App\\\\Missing');\n        return $this->passes;\n    }\n    private function addIfExists(string $class): void {\n        if (class_exists($class)) { $this->passes[] = new $class(); }\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\nforeach ((new App\\Bundle())->build() as $p) { echo $p->name(), \"\\n\"; }\necho \"done\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "pass\ndone\n");
}

/// An inherited method that derives a class name from `static::class`
/// (`substr_replace(static::class, '\Configuration', strrpos(static::class, '\\'))`, which is how
/// every Symfony bundle extension finds its `Configuration`) reaches the derived class of each
/// concrete subclass.
#[test]
fn no_interpreter_class_derived_from_static_class_is_part_of_the_world() {
    let dir = make_test_dir("cw_static_class_derived");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src/DI")).unwrap();
    fs::write(
        dir.join("src/BaseExtension.php"),
        // In two steps, as Symfony writes it: the second assignment reads the first.
        "<?php\nnamespace App;\nabstract class BaseExtension {\n    public function configuration(): ?object {\n        $class = static::class;\n        $class = substr_replace($class, '\\\\Configuration', strrpos($class, '\\\\'));\n        return class_exists($class) ? new $class() : null;\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/DI/TwigExtension.php"),
        "<?php\nnamespace App\\DI;\nclass TwigExtension extends \\App\\BaseExtension {}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/DI/Configuration.php"),
        "<?php\nnamespace App\\DI;\nclass Configuration { public function name(): string { return 'twig config'; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . str_replace('\\\\', '/', substr($c, 4)) . '.php'; if (is_file($f)) { require $f; } });\n$config = (new App\\DI\\TwigExtension())->configuration();\necho $config === null ? 'none' : $config->name(), \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "twig config\n");
}

/// `new ReflectionFunction($closure)` on a closure literal written in a METHOD: its name is
/// `{closure:Bundle::load():N}`, and the `::` there is not a method closure's `Class::method`.
const METHOD_CLOSURE_REFLECTION: &str = r#"<?php
class Def { public array $tags = []; }
class Registry {
    private array $configurators = [];
    public function register(string $attr, callable $c): void { $this->configurators[$attr] = $c; }
    public function inspect(): void {
        foreach ($this->configurators as $attr => $c) {
            $r = new ReflectionFunction($c);
            echo $attr, ": ", $r->getNumberOfParameters(), " ", $r->getParameters()[0]->getType(), "\n";
        }
    }
}
class Bundle {
    public function load(Registry $reg): void {
        $reg->register("A", static function (Def $d) { $d->tags[] = "a"; });
        $reg->register("B", static function (Def $d, object $attr, \ReflectionClass|\ReflectionMethod $m) { $d->tags[] = "b"; });
    }
}
$reg = new Registry();
(new Bundle())->load($reg);
$reg->inspect();
"#;

/// A builtin named by a string that reaches `new ReflectionFunction($f)` through data (twig's
/// `new TwigFunction('max', 'max')`, reflected by `debug:twig`) has a row, and it is internal.
const BUILTIN_REFLECTION_THROUGH_DATA: &str = r#"<?php
class TwigFn { public function __construct(public string $name, public $callable) {} }
$fns = [new TwigFn("max", "max"), new TwigFn("upper", "strtoupper")];
foreach ($fns as $f) {
    $r = new ReflectionFunction($f->callable);
    echo $f->name, ":", $r->getName(), ":", $r->getNumberOfParameters(), ":", $r->isInternal() ? "internal" : "user", "\n";
}
"#;

#[test]
fn no_interpreter_reflection_of_a_builtin_named_through_data() {
    let (stdout, heap, dir) = closed_run("cw_builtin_reflection_data", BUILTIN_REFLECTION_THROUGH_DATA);
    assert_eq!(stdout, php_stdout(&dir), "{heap}");
    assert_eq!(stdout, "max:max:2:internal\nupper:strtoupper:1:internal\n");
}

/// `isAnonymous()` and the closure's scope class answer from the callable: a first-class callable
/// of a static method is not anonymous and is scoped to its class; a closure literal is anonymous.
const CLOSURE_ORIGIN_REFLECTION: &str = r#"<?php
class K { public static function m(): int { return 1; } }
foreach ([K::m(...), fn() => 1, strlen(...)] as $f) {
    $r = new ReflectionFunction($f);
    echo var_export($r->isAnonymous(), true), " ", var_export($r->getClosureScopeClass()?->name, true), " ", var_export($r->getClosureCalledClass()?->name, true), "\n";
}
"#;

#[test]
fn no_interpreter_reflection_reports_closure_origin() {
    let (stdout, heap, dir) = closed_run("cw_closure_origin_reflection", CLOSURE_ORIGIN_REFLECTION);
    assert_eq!(stdout, php_stdout(&dir), "{heap}");
}

/// An interface's doc comment is reflected (`debug:autowiring` prints the first line of
/// `Psr\Log\LoggerInterface`'s, "Describes a logger instance.").
const INTERFACE_DOC_COMMENT: &str = r#"<?php
/**
 * Describes a logger instance.
 */
interface LoggerI { public function log(): void; }
/** A class doc. */
class Impl implements LoggerI { public function log(): void {} }
$n = $argc > 5 ? "Impl" : "LoggerI";
var_dump((new ReflectionClass($n))->getDocComment(), (new ReflectionClass("Impl"))->getDocComment());
"#;

#[test]
fn no_interpreter_reflection_of_an_interface_doc_comment() {
    let (stdout, heap, dir) = closed_run("cw_interface_doc_comment", INTERFACE_DOC_COMMENT);
    assert_eq!(stdout, php_stdout(&dir), "{heap}");
}

/// Every `is_*` type probe is callable by a name built at run time
/// (symfony/dependency-injection's `CheckTypeDeclarationsPass` calls `sprintf('is_%s', $type)`);
/// `is_null`, `is_numeric` and `is_callable` had no wrapper and died "Call to undefined function".
const TYPE_PROBES_BY_RUNTIME_NAME: &str = r#"<?php
foreach (["int", "string", "array", "bool", "float", "object", "iterable", "callable", "null", "numeric", "scalar", "countable"] as $t) {
    $f = sprintf("is_%s", $t);
    echo $t, ":", var_export($f(5), true), " ";
}
$f = "is_callable";
echo var_export($f("strlen"), true), var_export($f("no_such_fn"), true), "\n";
"#;

#[test]
fn no_interpreter_type_probes_by_runtime_name() {
    let (stdout, heap, dir) = closed_run("cw_type_probes_runtime_name", TYPE_PROBES_BY_RUNTIME_NAME);
    assert_eq!(stdout, php_stdout(&dir), "{heap}");
}

#[test]
fn no_interpreter_reflection_of_a_closure_written_in_a_method() {
    let (stdout, heap, dir) = closed_run("cw_method_closure_reflection", METHOD_CLOSURE_REFLECTION);
    assert_eq!(stdout, php_stdout(&dir), "{heap}");
    assert_eq!(stdout, "A: 1 Def\nB: 3 Def\n");
}

/// A class named only as `X::class` is part of a build without the interpreter: a framework instantiates it from
/// the string later (`Route::compile()` calls `$class::compile()` on its `'compiler_class' =>
/// RouteCompiler::class` option), and no loader can bring it in at run time.
#[test]
fn no_interpreter_class_named_only_by_class_constant_is_compiled() {
    let dir = make_test_dir("cw_class_constant_probe");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/Compiler.php"),
        "<?php\nnamespace App;\nclass Compiler { public static function compile(Route $r): string { return 'compiled ' . $r->path; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Route.php"),
        "<?php\nnamespace App;\nclass Route {\n    private array $options;\n    public function __construct(public string $path, array $options = []) { $this->options = array_merge(['compiler_class' => Compiler::class], $options); }\n    public function compile(): string { $class = $this->options['compiler_class']; return $class::compile($this); }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\nvar_dump(class_exists('App\\\\Compiler', false));\necho (new App\\Route('/blog'))->compile(), \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "bool(false)\ncompiled /blog\n");
}

/// A class named only inside a project config file -- a `return static function ($c) {...}` the
/// program includes through a computed path, as a bundle's `Resources/config/*.php` -- is part of
/// the world: the file is an include unit, and the classes its body names are walked like any
/// other reference (a Symfony container rebuild checks every service class named there).
#[test]
fn no_interpreter_class_named_in_a_config_file_is_compiled() {
    let dir = make_test_dir("cw_config_file_class");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::create_dir_all(dir.join("config")).unwrap();
    fs::write(
        dir.join("src/Helper.php"),
        "<?php\nnamespace App;\nclass Helper { public function hi(): string { return 'helper'; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("config/services.php"),
        "<?php\n\nreturn static function (\\ArrayObject $c) {\n    $c['helper'] = \\App\\Helper::class;\n};\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\n$name = $argc > 5 ? 'other' : 'services';\n$load = require __DIR__ . '/config/' . $name . '.php';\n$c = new ArrayObject();\n$load($c);\n$class = $c['helper'];\necho class_exists($class) ? (new $class())->hi() : 'missing', \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "helper\n");
}

/// A first-class callable on a receiver typed by a class nothing declares (an uninstalled
/// package's: symfony/cache's `DoctrineDbalAdapter` does `$this->conn->executeStatement(...)` on a
/// `Doctrine\DBAL\Connection` property) compiles, and behaves as php at run time.
#[test]
fn no_interpreter_first_class_callable_on_an_uninstalled_class_receiver() {
    let dir = make_test_dir("cw_uninstalled_receiver");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/Adapter.php"),
        "<?php\nnamespace App;\nclass Adapter {\n    private \\Missing\\Dependency $conn;\n    public function run(\\Closure $same): bool { return $same($this->conn->go(...)); }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\n$a = new App\\Adapter();\ntry { var_dump($a->run(fn($x) => true)); } catch (\\Error $e) { echo get_class($e), \": \", $e->getMessage(), \"\\n\"; }\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir), "{}", text(&output.stderr));
}

/// A class file whose file scope calls `trigger_deprecation()` (symfony/http-kernel's deprecated
/// `Config/FileLocator.php`) is compiled in a build without the interpreter without that call, reported as a note,
/// instead of being left to an autoloader the binary does not have.
#[test]
fn no_interpreter_class_file_with_a_file_scope_deprecation_is_compiled() {
    let dir = make_test_dir("cw_file_scope_deprecation");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("src/Old.php"),
        "<?php\nnamespace App;\n\ntrigger_deprecation('app/old', '1.0', 'The \"%s\" class is deprecated.', Old::class);\n\nclass Old { public function hi(): string { return 'old'; } }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction trigger_deprecation(string $package, string $version, string $message, mixed ...$args): void { @trigger_error($package . ' ' . $version . ': ' . vsprintf($message, $args), E_USER_DEPRECATED); }\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\nfunction make(): App\\Old { return new App\\Old(); }\necho make()->hi(), \"\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("without its file-scope `trigger_deprecation()`"), "{stderr}");
    assert!(!stderr.contains("warning: autoload:"), "{stderr}");
    let run_output = run(&dir);
    assert_eq!(text(&run_output.stdout), php_stdout(&dir));
    assert_eq!(text(&run_output.stdout), "old\n");
}

/// A file the program names only through existence probes (`X::class`) that the compiler refuses
/// does not refuse a build without the interpreter: php would load it only if something used it. The build
/// says so in a note, not a warning.
#[test]
fn no_interpreter_refused_probe_only_file_is_a_note() {
    let dir = make_test_dir("cw_probe_only_refused");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    // `Missing\Dependency` is installed nowhere, as Doctrine is not for symfony/cache's
    // `DoctrineDbalAdapter`.
    // A construct the checker refuses: a push onto an `int` property.
    fs::write(
        dir.join("src/Adapter.php"),
        "<?php\nnamespace App;\nclass Adapter {\n    private int $n = 5;\n    public function run(): int { $this->n[] = 3; return 1; }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\n$known = [App\\Adapter::class => 'adapter'];\necho count($known), \"\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("note: autoload:") && stderr.contains("Adapter.php"), "{stderr}");
    assert!(!stderr.contains("warning: autoload:"), "{stderr}");
    assert_eq!(text(&run(&dir).stdout), "1\n");
    // The second build replays the deferral from the memo the first one left: the file is still
    // only probed, so it is still a note. The replay used to warn and refuse the build.
    let output = compile(&dir, &["@never-link-interpreter"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("remembered from an earlier build"), "{stderr}");
    assert!(stderr.contains("note: autoload:") && stderr.contains("Adapter.php"), "{stderr}");
    assert!(!stderr.contains("warning: autoload:"), "{stderr}");
    assert_eq!(text(&run(&dir).stdout), "1\n");
}

/// The probe-only classification reads the program the autoload pass left, not the one the check
/// rounds hand back after a refusal. A refused file whose only mention is an `X::class` inside a
/// function nothing calls (a bundle's `->set('test.client', KernelBrowser::class)`, whose parent
/// class lives in a package that is not installed) is still only probed: a note, not a refusal.
#[test]
fn no_interpreter_probe_only_class_in_uncalled_code_is_a_note() {
    let dir = make_test_dir("cw_probe_only_uncalled");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("src")).unwrap();
    // A construct the checker refuses: a push onto an `int` property.
    fs::write(
        dir.join("src/Adapter.php"),
        "<?php\nnamespace App;\nclass Adapter {\n    private int $n = 5;\n    public function run(): int { $this->n[] = 3; return 1; }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $c): void { $f = __DIR__ . '/src/' . substr($c, 4) . '.php'; if (is_file($f)) { require $f; } });\nclass Cfg {\n    public array $s = [];\n    public function set(string $id, string $class): static { $this->s[$id] = $class; return $this; }\n}\nfunction register(Cfg $c): void {\n    $c->set('adapter', App\\Adapter::class);\n}\necho \"ok\\n\";\n",
    )
    .unwrap();
    let output = compile(&dir, &["@never-link-interpreter"]);
    let stderr = text(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("note: autoload:") && stderr.contains("Adapter.php"), "{stderr}");
    assert!(!stderr.contains("warning: autoload:"), "{stderr}");
    assert_eq!(text(&run(&dir).stdout), "ok\n");
}

/// Without `--heap-size`, a CLI program gets php's default `memory_limit` (128 MB), as a `--web`
/// one already did: the old 8 MB default exhausted while the Symfony console rebuilt its
/// container. 20 MB of live strings fit, as they do under `php -n`.
#[test]
fn cli_default_heap_is_phps_memory_limit() {
    let dir = make_test_dir("cli_default_heap");
    fs::write(
        dir.join("main.php"),
        "<?php\n$parts = [];\nfor ($i = 0; $i < 20; $i++) { $parts[] = str_repeat(chr(65 + $i % 26), 1048576); }\necho count($parts), ' ', strlen(implode('', $parts)), \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "20 20971520\n");
}

/// A data file of the project (`<?php return [...];`) reached through a path computed at run time
/// is answered by a compiled unit. Symfony's kernel requires `$this->getBundlesPath()` and the
/// intl polyfills `__DIR__.'/Resources/unidata/'.$name.'.php'` through a variable; nothing at the
/// include site names the file, and the no-interpreter console died on both.
#[test]
fn no_interpreter_runtime_computed_path_reaches_a_project_data_file() {
    let dir = make_test_dir("cw_data_units");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::create_dir_all(dir.join("data")).unwrap();
    fs::write(dir.join("data/table.php"), "<?php\n\nreturn ['a' => 1, 'b' => [2, 3]];\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction table(string $name): array { $file = __DIR__ . '/data/' . $name . '.php'; return require $file; }\n$name = $argc > 5 ? 'other' : 'table';\n$t = table($name);\necho $t['a'], ' ', implode(',', $t['b']), \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert_eq!(text(&output.stdout), "1 2,3\n");
    assert!(text(&output.stderr).contains("leak summary: clean"), "{}", text(&output.stderr));
}

/// A literal `require` inside a method stays a run-time include (the resolver only inlines one
/// at the top level), and a no-interpreter binary has no interpreter to run it. Its file is
/// compiled as an include unit like a preloaded one. `Composer\InstalledVersions` reads
/// `installed.php` this way, and the compiled Symfony console died there on every command.
#[test]
fn no_interpreter_literal_require_inside_a_method_runs_its_compiled_unit() {
    let dir = make_test_dir("cw_method_require");
    fs::write(
        dir.join("data.php"),
        "<?php\nreturn ['root' => ['pretty_version' => 'v1.2'], 'n' => 3];\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nclass Versions {\n    private static $installed = null;\n    public static function get(): array {\n        if (self::$installed === null) { self::$installed = require __DIR__ . '/data.php'; }\n        return self::$installed;\n    }\n}\necho Versions::get()['root']['pretty_version'], ' ', Versions::get()['n'], \"\\n\";\n// An entry that ends with a top-level return, as bin/console does: the unit must not be\n// placed after it, where the optimizer drops it.\nreturn 1;\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert_eq!(text(&output.stdout), "v1.2 3\n");
    assert!(text(&output.stderr).contains("leak summary: clean"), "{}", text(&output.stderr));
}

/// `get_defined_vars()` after a no-interpreter `extract()` lists the keys that named no compiled
/// local too, and never the compiler's own extract temporaries: they are variables of the frame
/// for php. A template renderer extracts its context and hands the scope on this way.
#[test]
fn no_interpreter_defined_vars_list_what_extract_created() {
    let source = "<?php\nfunction scope(array $context): array { $own = 1; extract($context, EXTR_SKIP); return get_defined_vars(); }\n$vars = scope(['own' => 9, 'extra' => 'x', 'n' => $argc]);\nksort($vars);\necho implode(',', array_keys($vars)), ' ', $vars['own'], $vars['extra'], \"\\n\";\n";
    let (stdout, heap, dir) = closed_run("cw_defined_vars_extract", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "context,extra,n,own 1x\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// A method that includes a template through a computed path renders it in its own scope: the
/// template reads the extracted context, `$this` and a private method, and includes a stylesheet
/// the same way. Symfony's `HtmlErrorRenderer` renders its error pages exactly like this; the
/// no-interpreter binary answered every one of them with an empty 404 body.
#[test]
fn no_interpreter_computed_template_include_runs_in_the_callers_scope() {
    let dir = make_test_dir("cw_scoped_templates");
    fs::create_dir_all(dir.join("lib/Renderer")).unwrap();
    fs::create_dir_all(dir.join("lib/Resources/views")).unwrap();
    fs::create_dir_all(dir.join("lib/Resources/assets")).unwrap();
    fs::write(
        dir.join("lib/Renderer/Html.php"),
        "<?php\nnamespace Lib\\Renderer;\nclass Html {\n    private string $charset = 'UTF-8';\n    public function render(string $status, array $items): string { return $this->include('views/page.html.php', ['status' => $status, 'items' => $items]); }\n    private function escape(string $text): string { return htmlspecialchars($text, \\ENT_QUOTES, $this->charset); }\n    private function include(string $name, array $context = []): string {\n        extract($context, \\EXTR_SKIP);\n        ob_start();\n        include is_file(\\dirname(__DIR__).'/Resources/'.$name) ? \\dirname(__DIR__).'/Resources/'.$name : $name;\n        return trim(ob_get_clean());\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/Resources/views/page.html.php"),
        "<html><head><meta charset=\"<?= $this->charset; ?>\"><style><?= $this->include('assets/page.css'); ?></style></head>\n<body><h1><?= $this->escape($status); ?></h1>\n<?php $count = 0; foreach ($items as $index => $item) { $count++; ?>\n<li data-i=\"<?= $index; ?>\"><?= $this->escape($item); ?></li>\n<?php } ?>\n<p><?= $count, ' item', 1 === $count ? '' : 's'; ?><?= isset($missing) ? ' missing' : ''; ?></p>\n</body></html>\n",
    )
    .unwrap();
    fs::write(dir.join("lib/Resources/assets/page.css"), "body { color: #333; }\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/lib/Renderer/Html.php';\n$items = $argc > 5 ? [] : ['a<b', 'c'];\necho (new \\Lib\\Renderer\\Html())->render('Not Found & gone', $items), \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    let stdout = text(&output.stdout);
    assert_eq!(stdout, php_stdout(&dir), "{}", text(&output.stderr));
    assert!(stdout.contains("<style>body { color: #333; }</style>"), "{stdout}");
    assert!(stdout.contains("<li data-i=\"0\">a&lt;b</li>"), "{stdout}");
    assert!(text(&output.stderr).contains("leak summary: clean"), "{}", text(&output.stderr));
}

/// `new ReflectionMethod($closure, '__invoke')` reflects `Closure::__invoke` with the closure's own
/// signature, and like any internal method's its parameters show no default value. Twig's
/// `debug:twig` reads every closure filter this way and died with `Class "Closure" does not exist`.
#[test]
fn no_interpreter_reflection_method_of_a_closure_invoke() {
    let source = "<?php\nclass Ext { public function filters(): array { return ['up' => function (string $value, int $times = 2, ?string $sep = null): string { return str_repeat(strtoupper($value), $times); }]; } }\nforeach ((new Ext())->filters() as $name => $cb) {\n    $refl = new \\ReflectionMethod($cb, '__invoke');\n    echo $name, ': ', $refl->getName(), ' ', $refl->class, ' ', $refl->getNumberOfParameters(), '/', $refl->getNumberOfRequiredParameters(), ' ', (string) $refl->getReturnType(), \"\\n\";\n    foreach ($refl->getParameters() as $param) { echo '  ', $param->getName(), $param->isOptional() ? '?' : '', $param->isDefaultValueAvailable() ? ' = ' . json_encode($param->getDefaultValue()) : '', \"\\n\"; }\n}\n";
    let (stdout, heap, dir) = closed_run("cw_reflection_closure_invoke", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "up: __invoke Closure 3/1 string\n  value\n  times?\n  sep?\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// A `$this->method(...)` closure is reflected like its method: `ReflectionFunction` and
/// `ReflectionMethod($closure, '__invoke')` find it by its receiver's class. The descriptor was
/// named `object::method`, which names no class ("Function object::createtranslatable() does not
/// exist" from Twig's `debug:twig`).
#[test]
fn no_interpreter_reflection_of_a_method_first_class_callable() {
    let source = "<?php\nclass Ext {\n    public function getFilters(): array { return ['trans' => $this->createTranslatable(...)]; }\n    public function createTranslatable(string $message, array $parameters = [], ?string $domain = null): string { return $message . count($parameters) . ($domain ?? '-'); }\n}\nforeach ((new Ext())->getFilters() as $name => $cb) {\n    $r = new \\ReflectionMethod($cb, '__invoke');\n    echo $name, ' ', $r->getNumberOfParameters(), '/', $r->getNumberOfRequiredParameters(), \"\\n\";\n    foreach ($r->getParameters() as $p) { echo '  ', $p->getName(), \"\\n\"; }\n    $f = new \\ReflectionFunction($cb);\n    echo $f->getName(), ' ', $f->getNumberOfParameters(), ' ', $cb('m', [1]), \"\\n\";\n}\n";
    let (stdout, heap, dir) = closed_run("cw_reflection_method_callable", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "trans 3/1\n  message\n  parameters\n  domain\ncreateTranslatable 3 m1-\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// A variadic parameter reflects no default value, builtin or user: Twig's `debug:twig` printed
/// `max(value, values = [])` where php prints `max(value, values)`.
#[test]
fn no_interpreter_variadic_parameters_reflect_no_default() {
    let source = "<?php\nfunction mine(int $a, string ...$rest): int { return $a + count($rest); }\nforeach (['max', 'min', 'mine', 'sprintf'] as $fn) {\n    $r = new \\ReflectionFunction($fn);\n    $parts = [];\n    foreach ($r->getParameters() as $p) {\n        $parts[] = ($p->isVariadic() ? '...' : '') . $p->getName() . ($p->isDefaultValueAvailable() ? ' = ' . json_encode($p->getDefaultValue()) : '') . ($p->isOptional() ? '?' : '');\n    }\n    echo $fn, '(', implode(', ', $parts), \")\\n\";\n}\n";
    let (stdout, heap, dir) = closed_run("cw_variadic_no_default", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert!(stdout.contains("max(value, ...values?)"), "{stdout}");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// `['Closure', 'fromCallable']` called at run time builds the closure: Symfony's container uses it
/// as a service factory (`$factory(...$arguments)`), and `lint:container` died with "callable array
/// did not resolve to an invokable target" because `Closure` is no compiled class.
#[test]
fn no_interpreter_runtime_closure_from_callable_factory() {
    let source = "<?php\nclass Lazy { public static function fromCallable(callable $cb, mixed ...$args): string { return 'lazy:' . $cb(...$args); } }\nfunction make(array|string $factory, array $arguments): mixed { return $factory(...$arguments); }\n$names = $argc > 5 ? ['X', 'y'] : ['Closure', 'fromCallable'];\n$c = make($names, ['strtoupper']);\necho get_class($c), ' ', $c('abc'), \"\\n\";\necho make([Lazy::class, 'fromCallable'], ['strrev', 'xyz']), \"\\n\";\n";
    let (stdout, heap, dir) = closed_run("cw_closure_from_callable_factory", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "Closure ABC\nlazy:zyx\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// `Closure::fromCallable([$this, 'protectedMethod'])` converts with its caller's access, whether
/// written directly over a dynamic value or reached as a run-time `['Closure', 'fromCallable']`
/// factory: Symfony's `container.getenv` service wraps the protected `[$container, 'getEnv']`,
/// and `lint:container` died with "cannot access protected method ContainerBuilder::getEnv()".
#[test]
fn no_interpreter_closure_from_callable_keeps_the_callers_access() {
    let source = "<?php\nclass Base {\n    protected function getEnv(string $name): string { return 'base:' . $name; }\n    public function create(array $factory, array $arguments): mixed { return $factory(...$arguments); }\n}\nclass Builder extends Base {\n    protected function getEnv(string $name): string { return 'builder:' . $name; }\n    public function wrap(mixed $callable): \\Closure { return \\Closure::fromCallable($callable); }\n    public function direct(): \\Closure { return $this->wrap($GLOBALS['argc'] > 5 ? 'strlen' : [$this, 'getEnv']); }\n    public function factory(): \\Closure { return $this->create([\\Closure::class, 'fromCallable'], [[$this, 'getEnv']]); }\n}\n$b = new Builder();\necho $b->direct()('A'), ' ', $b->factory()('B'), \"\\n\";\n";
    let (stdout, heap, dir) = closed_run("cw_from_callable_access", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "builder:A builder:B\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// `is_a($interface, $parentInterface, true)` and `is_subclass_of()` over run-time interface NAMES
/// walk what the interface extends: they answered false, and Symfony's `lint:container` reported
/// its DI `ContainerInterface` as incompatible with PSR's `ContainerInterface`.
#[test]
fn no_interpreter_runtime_is_a_between_interface_names() {
    let source = "<?php\nnamespace Psr { interface Base { public function get(string $id); } }\nnamespace Sym { interface Child extends \\Psr\\Base { public function set(string $id): void; } class Impl implements Child { public function get(string $id) { return $id; } public function set(string $id): void {} } }\nnamespace {\n    function check(string $class, string $type): string { return is_a($class, $type, true) ? 'y' : 'n'; }\n    $keep = new Sym\\Impl();\n    $pairs = [['Sym\\Child', 'Psr\\Base'], ['Sym\\Impl', 'Psr\\Base'], ['Sym\\Impl', 'Sym\\Child'], ['Psr\\Base', 'Sym\\Child'], ['Sym\\Child', 'Sym\\Child'], ['Sym\\Child', 'Sym\\Impl']];\n    foreach ($pairs as [$c, $t]) { echo check($c, $t), is_subclass_of($c, $t) ? 'y' : 'n', ' '; }\n    echo get_class($keep), \"\\n\";\n}\n";
    let (stdout, heap, dir) = closed_run("cw_is_a_interface_names", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "yy yy yy nn yn nn Sym\\Impl\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// `ReflectionClass('Closure')` and `ReflectionMethod('Closure', 'fromCallable')` reflect php's
/// signature in a program that names the factory at run time: Symfony's `lint:container` checks
/// its `['Closure', 'fromCallable']` factories this way and threw `Class "Closure" does not exist`.
#[test]
fn no_interpreter_reflection_of_closure_from_callable() {
    let source = "<?php\n$class = $argc > 5 ? 'X' : 'Closure';\ntry {\n    $r = new \\ReflectionClass($class);\n    echo $r->getName(), ' ', $r->isFinal() ? 'final' : '', ' ', $r->isInternal() ? 'internal' : '', \"\\n\";\n    $m = $r->getMethod('fromCallable');\n    echo $m->getName(), ' ', $m->isStatic() ? 'static' : '', ' ', $m->getNumberOfParameters(), \"\\n\";\n    foreach ($m->getParameters() as $p) { echo '  ', $p->getName(), ' ', (string) $p->getType(), \"\\n\"; }\n    echo (string) $m->getReturnType(), \"\\n\";\n    $m2 = new \\ReflectionMethod($class, 'fromCallable');\n    echo $m2->class, '::', $m2->name, \"\\n\";\n} catch (\\Throwable $e) { echo get_class($e), ': ', $e->getMessage(), \"\\n\"; }\n";
    let (stdout, heap, dir) = closed_run("cw_reflection_closure_class", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "Closure final internal\nfromCallable static 1\n  callback callable\nClosure\nClosure::fromCallable\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// `class_alias()` with run-time names (Laravel's AliasLoader reads them from config) registers an
/// alias the by-name lookups resolve: `new $alias`, `$alias::CONST`, `class_exists($alias)`, and a
/// second alias of an alias. An unknown original or a name already in use answers false.
#[test]
fn no_interpreter_runtime_class_alias_resolves_through_the_by_name_lookups() {
    let dir = make_test_dir("cw_runtime_class_alias");
    fs::create_dir_all(dir.join("src/App")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\nclass Loader {\n    public function __construct(private array $aliases) {}\n    public function register(): void {\n        foreach ($this->aliases as $alias => $class) { var_dump(@class_alias($class, $alias)); }\n    }\n}\n$aliases = ['Svc' => App\\Service::class, 'Other' => 'App\\Missing'];\nif ($argc > 5) { $aliases['Svc'] = 'App\\Nope'; }\n(new Loader($aliases))->register();\n$name = $argc > 5 ? 'x' : 'Svc';\nvar_dump(class_exists($name), class_exists('svc'), class_exists('Other'));\n$o = new $name();\necho get_class($o), \" \", $o->hello(), \" \", $name::KIND, \"\\n\";\nvar_dump(@class_alias($name, 'Svc2'), @class_alias('App\\\\Service', $name));\n$n2 = 'Svc' . ($argc > 5 ? '' : '2');\n$p = new $n2();\nvar_dump($p instanceof App\\Service);\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/App/Service.php"),
        "<?php\nnamespace App;\nclass Service {\n    public const KIND = \"svc\";\n    public function hello(): string { return \"hi\"; }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert!(text(&output.stderr).contains("HEAP DEBUG: leak summary: clean"));
}

/// A class file that declares its class only under a run-time condition (nunomaduro/collision's
/// PHPUnit subscriber, under `if (class_exists(Version::class) && (int) Version::series() >= 10)`)
/// is compiled: the condition is checked on the class's first use, which raises php's
/// `Class "X" not found` when it does not hold. A build without the interpreter has no autoloader to leave it to.
#[test]
fn no_interpreter_conditionally_declared_class_checks_its_condition_on_first_use() {
    let dir = make_test_dir("cw_conditional_class");
    fs::create_dir_all(dir.join("src/Runner")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\nuse Runner\\Version;\nif (class_exists(Version::class) && (int) Version::series() >= 10) {\n    echo Subscriber::register(), \"\\n\";\n}\ntry { echo Legacy::register(), \"\\n\"; } catch (Error $e) { echo get_class($e), \": \", $e->getMessage(), \"\\n\"; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Runner/Version.php"),
        "<?php\nnamespace Runner;\nfinal class Version {\n    public static function series(): string { return implode('.', array_slice(explode('.', '12.5.40'), 0, 2)); }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Subscriber.php"),
        "<?php\nuse Runner\\Version;\nif (class_exists(Version::class) && (int) Version::series() >= 10) {\n    final class Subscriber { public static function register(): string { return 'registered'; } }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Legacy.php"),
        "<?php\nuse Runner\\Version;\nif ((int) Version::series() < 10) {\n    final class Legacy { public static function register(): string { return 'legacy'; } }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert!(text(&output.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&output.stderr));
}

/// php-parser's `Lexer.php` requires `compatibility_tokens.php`, whose
/// `if (!function_exists('PhpParser\defineCompatibilityTokens')) { function ...; defineCompatibilityTokens(); }`
/// declares the function and calls it under one guard. The call runs on the lexer's first use,
/// as php runs it when the autoloader includes the file; the mixed `if` left the file to the
/// autoloader.
#[test]
fn no_interpreter_guarded_function_declared_and_called_in_one_if_runs_on_first_use() {
    let dir = make_test_dir("cw_guarded_fn_call");
    fs::create_dir_all(dir.join("src/PhpParser")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\necho defined('T_ELEPHC_COMPAT') ? 'early' : 'late', \"\\n\";\n$lexer = new PhpParser\\Lexer();\necho $lexer->token(), \"\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/PhpParser/compatibility_tokens.php"),
        "<?php\nnamespace PhpParser;\nif (!\\function_exists('PhpParser\\defineCompatibilityTokens')) {\n    function defineCompatibilityTokens(): void {\n        if (!\\defined('T_ELEPHC_COMPAT')) { \\define('T_ELEPHC_COMPAT', -1); }\n    }\n    defineCompatibilityTokens();\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/PhpParser/Lexer.php"),
        "<?php\nnamespace PhpParser;\nrequire __DIR__ . '/compatibility_tokens.php';\nclass Lexer {\n    public function token(): string { return 'token ' . \\constant('T_ELEPHC_COMPAT'); }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
}

/// A LITERAL name no compiled class carries (`class_exists('svc')`) is looked up in the run-time
/// `class_alias()` table too, when the program registers aliases: it was folded to false.
#[test]
fn no_interpreter_literal_class_exists_sees_a_runtime_alias() {
    let dir = make_test_dir("cw_literal_alias");
    fs::write(dir.join("main.php"), "<?php\nnamespace App { class Service { public const KIND = \"svc\"; public function hello(): string { return \"hi\"; } } }\nnamespace {\nclass Loader {\n    public function __construct(private array $aliases) {}\n    public function register(): void {\n        foreach ($this->aliases as $alias => $class) { var_dump(@class_alias($class, $alias)); }\n    }\n}\n$aliases = ['Svc' => App\\Service::class, 'Other' => 'App\\Missing'];\n(new Loader($aliases))->register();\n$name = $argc > 5 ? 'x' : 'Svc';\nvar_dump(class_exists($name), class_exists('svc'), class_exists('Other'));\n$o = new $name();\necho get_class($o), \" \", $o->hello(), \" \", $name::KIND, \"\\n\";\nvar_dump(@class_alias($name, 'Svc2'), @class_alias('App\\\\Service', $name));\n}\n").unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert!(text(&output.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&output.stderr));
}

/// nikic/php-parser's `Internal/TokenPolyfill.php` declares `class TokenPolyfill extends \PhpToken`
/// (on php 8) and `Token extends Internal\TokenPolyfill`: the parent `PhpToken`, which the compiler
/// supplies, must count as known when the file is autoloaded, or the polyfill was dropped and
/// `Token` deferred.
#[test]
fn no_interpreter_autoloaded_class_extending_php_token_is_compiled() {
    let dir = make_test_dir("cw_php_token");
    fs::create_dir_all(dir.join("src/Parser/Internal")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\n$tokens = Parser\\Token::tokenize('<?php echo 1;');\necho get_class($tokens[1]), ' ', $tokens[1]->text, ' ', $tokens[1]->getEndPos(), \"\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Parser/Internal/TokenPolyfill.php"),
        "<?php\nnamespace Parser\\Internal;\nif (\\PHP_VERSION_ID >= 80000) {\n    class TokenPolyfill extends \\PhpToken {}\n    return;\n}\nclass TokenPolyfill {\n    private const IGNORABLE = [\\T_WHITESPACE => true];\n    public function isIgnorable(): bool { return isset(self::IGNORABLE[0]); }\n    public function __toString(): string { return ''; }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/Parser/Token.php"),
        "<?php\nnamespace Parser;\nclass Token extends Internal\\TokenPolyfill {\n    public function getEndPos(): int { return $this->pos + \\strlen($this->text); }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
}

/// `extract($this->code['use'], EXTR_OVERWRITE | EXTR_REFS)` (laravel/serializable-closure's
/// `Native::__unserialize()`) binds each local the function spells to the array's element, so a
/// write through the local reaches the array: it needed the interpreter's scope. The bindings are
/// two element references into one property array, which leaked that array (bead elephc-872).
#[test]
fn no_interpreter_extract_by_reference_binds_the_elements() {
    let dir = make_test_dir("cw_extract_refs");
    fs::write(dir.join("main.php"), "<?php\nclass Native {\n    public $code = [];\n    public function unserialize(array $use): string {\n        $greeting = '';\n        $n = 0;\n        $this->code['use'] = $use;\n        extract($this->code['use'], EXTR_OVERWRITE | EXTR_REFS);\n        $before = $greeting . ' ' . $n;\n        $greeting .= '!';\n        $n = $n * 2;\n        return $before . ' ' . json_encode($this->code['use']);\n    }\n    public function plain(array $vars): string {\n        $x = null;\n        extract($vars, EXTR_SKIP);\n        return $x ?? 'none';\n    }\n}\n$o = new Native();\necho $o->unserialize(['greeting' => 'hi', 'n' => 21, 'other' => 1]), \"\\n\";\n\n").unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
    assert!(text(&output.stderr).contains("HEAP DEBUG: leak summary: clean"), "{}", text(&output.stderr));
}

/// Under an 8.5 profile php 8.6's `SortDirection` is a free name, which symfony/polyfill-php86's
/// stub declares: the autoloader loads it (it took the catalogued 8.6 enum as already declared),
/// and a reflected parameter default `SortDirection::Ascending` (Laravel's
/// `BelongsToMany::orderByPivot()`) is that enum's case.
#[test]
fn no_interpreter_newer_builtin_enum_name_is_autoloaded_from_its_polyfill() {
    let dir = make_test_dir("cw_sort_direction");
    fs::create_dir_all(dir.join("src/App")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function (string $class): void {\n    $file = __DIR__ . \"/src/\" . str_replace(\"\\\\\", \"/\", $class) . \".php\";\n    if (is_file($file)) { require $file; }\n});\n$m = new ReflectionMethod(App\\Relation::class, 'orderByPivot');\n$d = $m->getParameters()[1]->getDefaultValue();\nvar_dump($d === SortDirection::Ascending, $d->name);\necho (new App\\Relation())->orderByPivot('x'), \"\\n\";\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/SortDirection.php"),
        "<?php\nif (\\PHP_VERSION_ID < 80600 && \\PHP_VERSION_ID >= 80100) {\n    enum SortDirection\n    {\n        case Ascending;\n        case Descending;\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/App/Relation.php"),
        "<?php\nnamespace App;\nuse SortDirection;\nclass Relation {\n    public function orderByPivot($column, $direction = SortDirection::Ascending): string {\n        return $column . ' ' . ($direction === SortDirection::Ascending ? 'asc' : 'desc');\n    }\n}\n",
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter", "--php-version", "8.5"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
}

/// Compiles `source` no-interpreter, runs it and returns (ours, php's) stdout.
fn closed_vs_php(prefix: &str, source: &str) -> (String, String) {
    let dir = make_test_dir(prefix);
    fs::write(dir.join("main.php"), source).unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    (text(&output.stdout), php_stdout(&dir))
}

/// `!$r instanceof C || $r->prop` in an `if`: the right operand runs once the left proved the
/// class, so the property read is on `C` (symfony/framework-bundle's `ConsoleProfilerListener`
/// reads `CliRequest::$command` off a `?Request`). The condition tree lowered the right operand
/// with the declared class and the backend refused "prop_get for dynamic or missing property".
#[test]
fn no_interpreter_instanceof_narrows_the_right_operand_of_a_condition() {
    let (ours, php) = closed_vs_php(
        "cw_cond_narrow",
        r#"<?php
class Req { public $x = 1; }
class CliReq extends Req { public function __construct(public string $command = 'a') {} }
class Stack { function cur(): ?Req { return new CliReq('a'); } }
class L {
    public function __construct(private Stack $s) {}
    function f(string $cmd) {
        $request = $this->s->cur();
        if (!$request instanceof CliReq || $request->command !== $cmd) { return 'no'; }
        return 'yes';
    }
    function g(string $cmd) {
        $request = $this->s->cur();
        if ($request instanceof CliReq && $request->command === $cmd) { return 'yes'; }
        return 'no';
    }
}
$l = new L(new Stack);
echo $l->f('a'), $l->f('b'), $l->g('a'), $l->g('b'), "\n";
"#,
    );
    assert_eq!(ours, php);
}

/// `~$value` over a `mixed` holding an integer (a `foreach` key), as `ErrorHandler::setLoggers()`
/// does. The unary lowered to a one-operand runtime call no backend implements.
#[test]
fn no_interpreter_bitwise_not_of_a_mixed_integer() {
    let (ours, php) = closed_vs_php(
        "cw_bitnot_mixed",
        r#"<?php
class H {
    private int $logged = 0;
    public function setLoggers(array $loggers): void {
        foreach ($loggers as $type => $log) {
            if (null === $log) { $this->logged &= ~$type; } else { $this->logged |= $type; }
        }
    }
    public function get(): int { return $this->logged; }
}
$h = new H;
$h->setLoggers([4 => 'x', 8 => 'y']);
$h->setLoggers([4 => null]);
echo $h->get(), "\n";
"#,
    );
    assert_eq!(ours, php);
}

/// `$a[$k] = $b['x'][$k] = $closure`: the string-offset arm of the nested write casts the stored
/// value to a string, which for a statically known closure has no lowering ("string cast for PHP
/// type Callable") though only a string container ever reaches it (symfony/framework-bundle's
/// `TestContainer::set()`).
#[test]
fn no_interpreter_chained_nested_write_of_a_closure() {
    let (ours, php) = closed_vs_php(
        "cw_nested_closure_write",
        r#"<?php
class C { public array $factories = []; }
class TC {
    private array $nonShared = ['a' => true];
    function pub(): C { static $c; return $c ??= new C; }
    function set(string $id, mixed $service): void {
        $container = $this->pub();
        if (isset($this->nonShared[$id])) {
            if (!$service instanceof \Closure) { throw new Exception('bad'); }
            $container->factories[$id] = $container->factories['service_container'][$id] = $service;
        }
    }
    function n() { return count($this->pub()->factories); }
}
$t = new TC;
$t->set('a', fn() => 1);
echo $t->n(), "\n";
"#,
    );
    assert_eq!(ours, php);
}

/// A closure bound to a class that does not declare the static property it reads through `self`
/// (symfony/routing's `Router` closures, rebound at every scope a bind site can name). PHP raises
/// `Error: Access to undeclared static property Other::$cache` only when the access runs; the
/// backend refused the whole body ("load_static_property for missing static property").
#[test]
fn no_interpreter_closure_bound_to_a_class_without_the_static_property_throws_like_php() {
    let source = r#"<?php
class R {
    private static ?array $cache = ['x' => 1, 'y' => 2];
    public $tag = 't';
    public function f() {
        return function ($p) {
            unset(self::$cache[$p]);
            return $this->tag . count(self::$cache);
        };
    }
}
class Other { public $tag = 'o'; }
$c = (new R)->f();
echo $c('x'), "\n";
$b = Closure::bind($c, new Other, Other::class);
try { echo $b('y'), "\n"; } catch (Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
echo $c('y'), "\n";
"#;
    let dir = make_test_dir("cw_closure_scope_static");
    fs::write(dir.join("main.php"), source).unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
}

/// `unset($this->prop[$key])` inside a closure. A closure's `$this` can be rebound by
/// `Closure::bind()`, so it is a runtime-shaped (boxed) receiver rather than an object of the
/// lexical class; the declared-array unset fetched the property for write through that boxed
/// receiver, which the backend refused ("prop_get_for_write for receiver PHP type Mixed") and
/// which kept symfony/cache's `ContractsTrait::doGet()` closure out of a build without the interpreter.
#[test]
fn no_interpreter_unset_property_element_in_a_closure_matches_php() {
    let source = r#"<?php
trait Computing {
    private array $computing = [];
    private function run(callable $cb) { $save = true; return $cb(new stdClass, $save); }
    public function doGet(string $key, callable $callback) {
        return $this->run(function ($item, bool &$save) use ($callback, $key) {
            if (isset($this->computing[$key])) { return 0; }
            $this->computing[$key] = $key;
            $this->computing['other'] = 'x';
            try {
                return $callback($item, $save) . count($this->computing);
            } finally {
                unset($this->computing[$key]);
            }
        });
    }
    public function left() { return implode(',', array_keys($this->computing)); }
}
class A { use Computing; }
class B { use Computing; }
$a = new A;
echo $a->doGet("k", fn($i, $s) => 5), " ", $a->left(), "\n";
$b = new B;
echo $b->doGet("z", fn($i, $s) => 6), " ", $b->left(), "\n";
"#;
    // Heap-checked: the by-ref closure parameter's refcount defect this test was once written
    // around is gone, and symfony/cache runs this shape on every `doGet()` of a `--web` worker.
    let (stdout, heap, dir) = closed_run("cw_unset_closure", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(heap, "HEAP DEBUG: leak summary: clean");
}

/// A date/time method called on a receiver whose class is only known at run time dispatches
/// through the source vtable, so its body must be lowered even though no call site names a
/// date/time class. Symfony's `AboutCommand::isExpired()` re-assigns a string parameter from
/// `DateTimeImmutable::createFromFormat()` and calls `->modify()` on it: the no-interpreter console
/// jumped to a null vtable slot (SIGSEGV). An eval bridge masks the defect, because it lowers the
/// whole alias surface, so this must be a `@never-link-interpreter` build.
#[test]
fn no_interpreter_date_method_on_a_runtime_typed_receiver_is_lowered() {
    let source = r#"<?php
function parse(string $date): mixed {
    return \DateTimeImmutable::createFromFormat('d/m/Y', '01/' . $date);
}
function shift(string $date): string {
    $date = \DateTimeImmutable::createFromFormat('d/m/Y', '01/' . $date);
    return false !== $date ? $date->modify('last day of this month 23:59:59')->format('Y-m-d H:i:s') : 'bad';
}
$d = parse($argc > 5 ? '13/2026' : '02/2024');
echo get_class($d), "\n";
echo $d->modify('last day of this month 23:59:59')->format('Y-m-d H:i:s'), "\n";
echo $d->setDate(2020, 5, 17)->format('Y-m-d'), "\n";
echo shift($argc > 5 ? '13/2026' : '12/2026'), "\n";
"#;
    let dir = make_test_dir("cw_date_dynamic_receiver");
    fs::write(dir.join("main.php"), source).unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    let output = run(&dir);
    assert!(output.status.success(), "run failed: {:?}", output.status);
    assert_eq!(text(&output.stdout), php_stdout(&dir));
}

/// A first-class callable of a static method on a class a build without the interpreter never has
/// (`\GuzzleHttp\UriTemplate\UriTemplate::expand(...)` behind `class_exists()`, symfony/http-client's
/// `UriTemplateHttpClient`) compiles: the guarded branch is never taken, and an unguarded one
/// raises php's `Error: Class "X" not found`. It was `Undefined class`, which handed the class
/// file to the runtime and failed the build without the interpreter.
#[test]
fn no_interpreter_static_callable_of_an_absent_class_raises_at_run_time() {
    let dir = make_test_dir("cw_absent_fcc");
    fs::write(dir.join("main.php"), r#"<?php
final class Expander {
    private function create(): \Closure
    {
        if (class_exists(\GuzzleHttp\UriTemplate\UriTemplate::class)) {
            return \GuzzleHttp\UriTemplate\UriTemplate::expand(...);
        }
        if (class_exists(\League\Uri\UriTemplate::class)) {
            return static fn (string $url, array $vars): string => (new \League\Uri\UriTemplate($url))->expand($vars);
        }
        if (class_exists(\Rize\UriTemplate::class)) {
            return (new \Rize\UriTemplate())->expand(...);
        }
        return static fn (string $url, array $vars): string => strtr($url, $vars);
    }
    public function run(): string { return ($this->create())('/{a}', ['{a}' => 'x']); }
}
echo (new Expander())->run(), "\n";
try { $f = \Missing\Tool::make(...); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
"#).unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    assert_eq!(text(&run(&dir).stdout), "/x\nError: Class \"Missing\\Tool\" not found\n");
}

/// A method returning a constant of a class nothing declares, the shape of Symfony's
/// `EqualToValidator::getErrorCode()` over an `EqualTo` the program never loads: it compiles (the
/// backend used to refuse the whole file) and raises php's catchable `Class "X" not found`.
#[test]
fn no_interpreter_constant_of_an_absent_class_is_class_not_found() {
    let source = r#"<?php
class Validator {
    protected function getErrorCode(): ?string { return \Missing\EqualTo::NOT_EQUAL_ERROR; }
    public function code(): ?string { return $this->getErrorCode(); }
}
echo "start\n";
try { var_dump((new Validator)->code()); } catch (\Error $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
"#;
    let (stdout, _, dir) = closed_run("cw_absent_constant", source);
    assert_eq!(stdout, php_stdout(&dir));
    assert_eq!(stdout, "start\nError: Class \"Missing\\EqualTo\" not found\n");
}

/// A string that names one of elephc's buffer builtins (`'buffer_free'`, a key of the opcache
/// status array) declares no callable wrapper for it: the wrapper failed the checker
/// ("buffer_free() argument must be buffer<T>") and stopped the build. Output from php.
#[test]
fn no_interpreter_buffer_builtin_name_in_a_string_compiles() {
    let source = "<?php\n$a = ['buffer_free' => 1, 'buffer_len' => 2];\necho implode(',', array_keys($a)), ':', array_sum($a), \"\\n\";\n";
    let (stdout, _, dir) = closed_run("cw_buffer_name", source);
    assert_eq!(stdout, "buffer_free,buffer_len:3\n");
    assert_eq!(stdout, php_stdout(&dir));
}

/// A no-interpreter `require` of a path nothing compiled answers raises php's catchable `Error`
/// after the stream warning: `catch` and `finally` run and the program goes on. The include
/// routine used to write a fatal line and `exit(255)`, so no handler ever saw it. php's
/// installation-dependent ` (include_path='…')` suffix is the one normalization.
#[test]
fn no_interpreter_failed_require_throws_a_catchable_error() {
    let source = "<?php\n$p = __DIR__ . '/missing-' . $argc . '.php';\ntry { require $p; }\ncatch (\\Error $e) { echo 'fallback: ', get_class($e), ': ', str_replace(__DIR__, 'DIR', $e->getMessage()), \"\\n\"; }\nfinally { echo \"finally\\n\"; }\necho \"after\\n\";\n";
    let (stdout, heap, dir) = closed_run_with("cw_require_catch", source, &["--ini", "display_errors=stderr"]);
    assert_eq!(stdout, without_include_path(&php_stdout(&dir)));
    assert_eq!(stdout, "fallback: Error: Failed opening required 'DIR/missing-1.php'\nfinally\nafter\n");
    assert!(heap.contains("leak summary: clean"), "{heap}");
}

/// A Reflection method named only at run time still has a body in a strict build without the interpreter.
#[test]
fn no_interpreter_runtime_named_reflection_method_has_a_body() {
    let dir = make_test_dir("cw_reflection_dynamic");
    fs::write(
        dir.join("main.php"),
        r#"<?php
namespace App\Models;
class Foo {}
$r = new \ReflectionClass(Foo::class);
$m = $argc > 5 ? 'getName' : 'getShortName';
echo $r->$m(), "\n";
"#,
    )
    .unwrap();
    compile_ok(&dir, &["@never-link-interpreter"]);
    assert_eq!(text(&run(&dir).stdout), "Foo\n");
}

/// By-reference write-back through run-time callables (elements, properties, static properties,
/// named and variadic arguments) prints what php prints with a clean heap, in the strict closed
/// world (no interpreter linked) and with the interpreter linked (`--with-eval`).
#[test]
fn by_ref_write_back_through_callables_matches_php_closed_and_with_the_interpreter() {
    let dir = make_test_dir("cw_write_back");
    fs::write(dir.join("main.php"), include_str!("fixtures/by_ref_write_back_through_callables.php")).unwrap();
    let expected = php_stdout(&dir);
    compile_ok(&dir, &["@never-link-interpreter", "--heap-debug", "--ini", "display_errors=stderr"]);
    let closed = run(&dir);
    assert_eq!(text(&closed.stdout), expected, "build without the interpreter");
    assert!(text(&closed.stderr).contains("leak summary: clean"), "{}", text(&closed.stderr));
    assert!(!links_interpreter(&dir), "the by-reference query is answered from the descriptor");
    compile_ok(&dir, &["--with-eval", "--heap-debug", "--ini", "display_errors=stderr"]);
    let linked = run(&dir);
    assert!(links_interpreter(&dir));
    assert_eq!(text(&linked.stdout), expected, "interpreter linked");
    assert!(text(&linked.stderr).contains("leak summary: clean"), "{}", text(&linked.stderr));
}

/// Runs the elephc CLI in `dir` with the user's real cache (the managed libxml2 package lives
/// there), in the strict build without the interpreter; returns the compiler's output.
fn elephc_strict_in(dir: &Path, args: &[&str]) -> Output {
    Command::new(elephc_bin()).arg("build")
        .env("ELEPHC_NEVER_LINK_INTERPRETER", "1")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("failed to spawn elephc")
}

/// Declares the managed libxml2 native package in `dir` and installs its lock for the host;
/// `false` means the host has no such package cached (the test then skips).
fn install_xml_native(dir: &Path) -> bool {
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-aarch64",
        ("linux", "x86_64") => "linux-x86_64",
        ("linux", "aarch64") => "linux-aarch64",
        _ => return false,
    };
    fs::write(dir.join("elephc.toml"), "[native]\nschema = 1\n\n[native.dependencies]\nlibxml2 = \"2.15.3\"\n").unwrap();
    elephc_strict_in(dir, &["native", "install", "--target", target]).status.success()
}

/// The Symfony Demo's passing-mode query shapes and the loop/element matrix compile with the real
/// CLI in the strict build without the interpreter, with SimpleXMLElement in the program: no interpreter is linked
/// and the output is what php prints, with a clean heap.
#[test]
fn no_interpreter_strict_cli_compiles_passing_mode_query_shapes_with_simplexml() {
    for (prefix, source) in [
        ("cw_strict_demo", include_str!("fixtures/no_interpreter_by_ref_demo_shapes.php")),
        ("cw_strict_loops", include_str!("fixtures/descriptor_element_arguments_in_loops.php")),
    ] {
        let dir = make_test_dir(prefix);
        fs::write(dir.join("main.php"), source).unwrap();
        if !install_xml_native(&dir) {
            eprintln!("skipping {prefix}: managed native libxml2 is not installed for this host");
            continue;
        }
        let compiled = elephc_strict_in(&dir, &["--heap-debug", "--php-version", "8.5", "main.php"]);
        assert!(compiled.status.success(), "{prefix}: {}{}", text(&compiled.stdout), text(&compiled.stderr));
        let output = run(&dir);
        assert_eq!(text(&output.stdout), php_stdout(&dir), "{prefix}");
        assert!(text(&output.stderr).contains("leak summary: clean"), "{prefix}: {}", text(&output.stderr));
        assert!(!links_interpreter(&dir), "{prefix}: the by-reference query is answered from the descriptor");
    }
}

/// Composer's `autoload.files` shape: `autoload_real.php` binds a closure and `require`s every
/// `ComposerStaticInit::$files` entry through a computed path. The entry is a guarded function
/// declaration (`symfony/deprecation-contracts/function.php`). In a build without the interpreter the file is
/// carried by the compiler, so the run-time `require` of it must behave like php's (the function
/// declared exactly once), not fatal because its top level "cannot be run from an include".
fn composer_files_fixture(prefix: &str, main: &str) -> PathBuf {
    let dir = make_test_dir(prefix);
    fs::create_dir_all(dir.join("vendor/composer")).unwrap();
    fs::create_dir_all(dir.join("vendor/sym/contracts")).unwrap();
    fs::write(
        dir.join("composer.json"),
        r#"{"autoload":{"files":["vendor/sym/contracts/function.php"]}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("vendor/sym/contracts/function.php"),
        "<?php\nif (!function_exists('cw_trigger')) {\n    function cw_trigger(string $package, string $message): string { return $package . ':' . $message; }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor/composer/autoload_static.php"),
        "<?php\nnamespace Composer\\Autoload;\nclass ComposerStaticInitCw\n{\n    public static $files = array (\n        'abc123' => __DIR__ . '/..' . '/sym/contracts/function.php',\n    );\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor/composer/autoload_real.php"),
        "<?php\nclass ComposerAutoloaderInitCw\n{\n    public static function getLoader()\n    {\n        require __DIR__ . '/autoload_static.php';\n        $filesToLoad = \\Composer\\Autoload\\ComposerStaticInitCw::$files;\n        $requireFile = \\Closure::bind(static function ($fileIdentifier, $file) {\n            if (empty($GLOBALS['__composer_autoload_files'][$fileIdentifier])) {\n                $GLOBALS['__composer_autoload_files'][$fileIdentifier] = true;\n\n                require $file;\n            }\n        }, null, null);\n        foreach ($filesToLoad as $fileIdentifier => $file) {\n            $requireFile($fileIdentifier, $file);\n        }\n    }\n}\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), main).unwrap();
    dir
}

/// Compiles the fixture strictly closed and compares its stdout with php's.
fn assert_composer_files_like_php(prefix: &str, main: &str) {
    let dir = composer_files_fixture(prefix, main);
    compile_ok(&dir, &["@never-link-interpreter"]);
    let ours = run(&dir);
    assert_eq!(text(&ours.stdout), php_stdout(&dir), "{}", text(&ours.stderr));
    assert!(ours.status.success(), "{}", text(&ours.stderr));
}

#[test]
fn no_interpreter_composer_files_entry_runs_its_guarded_function_once() {
    assert_composer_files_like_php(
        "cw_composer_files",
        "<?php\nrequire __DIR__ . '/vendor/composer/autoload_real.php';\nComposerAutoloaderInitCw::getLoader();\necho cw_trigger('pkg', 'msg'), \"\\n\";\n",
    );
}

#[test]
fn no_interpreter_composer_files_entry_survives_a_second_require_and_require_once() {
    assert_composer_files_like_php(
        "cw_composer_files_again",
        "<?php\nrequire __DIR__ . '/vendor/composer/autoload_real.php';\nComposerAutoloaderInitCw::getLoader();\n$file = __DIR__ . '/vendor/sym/contracts/function.php';\nrequire $file;\nvar_dump(require_once $file);\nvar_dump(require $file);\necho cw_trigger('pkg', 'again'), \"\\n\";\n",
    );
}

/// The program the eval tests below share: a computed string evaluated at run time. php prints 42.
const COMPUTED_EVAL_MAIN: &str =
    "<?php\necho eval('return ' . ($argc > 5 ? '0' : '6 * 7') . ';'), \"\\n\";\n";

/// Asserts that a build refused because of an `eval()` it cannot compile: the failure goes to
/// stdout, names the eval's `site` (file:line), carries the hint, and leaves no binary.
fn assert_refused_with_eval_hint(dir: &Path, output: &Output, site: &str) {
    assert!(!output.status.success(), "an eval the build cannot compile must fail it");
    assert!(!dir.join("main").exists(), "no binary may be left behind");
    let stdout = text(&output.stdout);
    assert!(stdout.contains("error: the program still needs the interpreter"), "{stdout}");
    assert!(stdout.contains(site), "the reason must name {site}:\n{stdout}");
    assert!(
        stdout.contains("rebuild with --with-eval, or enable eval in elephc.toml"),
        "the hint must name both ways to ask for the interpreter:\n{stdout}"
    );
}

/// A computed `eval()` in the program fails a default build with its site and the hint, never
/// links the interpreter on its own.
#[test]
fn default_build_with_a_computed_eval_fails_with_the_hint() {
    let dir = make_test_dir("cw_computed_eval_default");
    fs::write(dir.join("main.php"), COMPUTED_EVAL_MAIN).unwrap();
    let output = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &output, "main.php:2");
}

/// `--with-eval` links the interpreter from the start of the same build: the computed eval runs
/// and prints what php does (`php -n` prints 42).
#[test]
fn with_eval_flag_runs_a_computed_eval() {
    let dir = make_test_dir("cw_computed_eval_flag");
    fs::write(dir.join("main.php"), COMPUTED_EVAL_MAIN).unwrap();
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "42\n");
    assert!(links_interpreter(&dir), "--with-eval links the interpreter");
}

/// `[build] with = ["eval"]` in `elephc.toml` asks for the interpreter as `--with-eval` does.
#[test]
fn elephc_toml_build_with_eval_runs_a_computed_eval() {
    let dir = make_test_dir("cw_computed_eval_toml");
    fs::write(dir.join("main.php"), COMPUTED_EVAL_MAIN).unwrap();
    fs::write(dir.join("elephc.toml"), "[build]\nwith = [\"eval\"]\n").unwrap();
    compile_ok(&dir, &[]);
    assert_eq!(text(&run(&dir).stdout), "42\n");
    assert!(links_interpreter(&dir), "the toml option links the interpreter");
}

/// A name `[build] with` does not know fails the build like an unknown `--with-<name>`.
#[test]
fn elephc_toml_build_with_unknown_name_fails_the_build() {
    let dir = make_test_dir("cw_toml_unknown_with");
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    fs::write(dir.join("elephc.toml"), "[build]\nwith = [\"nonesuch\"]\n").unwrap();
    let output = compile(&dir, &[]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("unknown capability `nonesuch`"), "{}", text(&output.stderr));
}

/// A computed eval in a dependency (a `vendor` directory) fails a default build exactly as one in
/// the project does, and runs with the flag (`php -n` prints 42).
#[test]
fn dependencys_computed_eval_needs_the_flag() {
    let dir = make_test_dir("cw_vendor_computed_eval");
    fs::create_dir_all(dir.join("vendor/acme/gen")).unwrap();
    fs::write(
        dir.join("vendor/acme/gen/Gen.php"),
        "<?php\nfunction run_expr(string $e) { return eval('return ' . $e . ';'); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/vendor/acme/gen/Gen.php';\necho run_expr($argc > 5 ? '0' : '6 * 7'), \"\\n\";\n",
    )
    .unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "vendor/acme/gen/Gen.php:2");
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "42\n");
    assert!(links_interpreter(&dir));
}

/// A literal `eval()` that declares a class cannot be compiled natively: a default build fails
/// with the reason and the hint, and `--with-eval` runs it (`php -n` prints hi).
#[test]
fn literal_eval_declaring_a_class_needs_the_flag() {
    let dir = make_test_dir("cw_project_literal_eval");
    fs::write(
        dir.join("main.php"),
        "<?php\neval('class Evald { public function hi(): string { return \"hi\"; } }');\necho (new Evald())->hi(), \"\\n\";\n",
    )
    .unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "literal eval()");
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "hi\n");
    assert!(links_interpreter(&dir));
}

/// The same literal eval inside a dependency fails the build with the reason and the hint.
#[test]
fn dependencys_literal_eval_declaring_a_class_fails_the_build_with_the_reason() {
    let dir = make_test_dir("cw_vendor_literal_eval");
    fs::create_dir_all(dir.join("vendor/acme/gen")).unwrap();
    fs::write(
        dir.join("vendor/acme/gen/Gen.php"),
        "<?php\nfunction make_evald() { eval('class Evald { public function hi(): string { return \"hi\"; } }'); return new Evald(); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/vendor/acme/gen/Gen.php';\necho make_evald()->hi(), \"\\n\";\n",
    )
    .unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "literal eval()");
}

/// The project's own class file reached only through the autoloader evaluates a computed string:
/// a default build names the file and line, and `--with-eval` runs it (`php -n` prints 42).
#[test]
fn projects_autoloaded_class_with_a_computed_eval_needs_the_flag() {
    let dir = make_test_dir("cw_autoloaded_computed_eval");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(dir.join("composer.json"), r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#).unwrap();
    fs::write(
        dir.join("src/Calc.php"),
        "<?php\nnamespace App;\nfinal class Calc {\n    public static function run(string $expr): mixed { return eval('return ' . $expr . ';'); }\n}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/vendor/autoload.php';\necho \\App\\Calc::run($argc > 5 ? '0' : '6 * 7'), \"\\n\";\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("vendor")).unwrap();
    fs::write(dir.join("vendor/autoload.php"), "<?php\n").unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "src/Calc.php:4");
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), "42\n");
    assert!(links_interpreter(&dir));
}

/// An include whose path the condition binds, and one computed from a variable, with no eval in
/// the program: the build answers both from the compiled sources and links no interpreter. The
/// output is php's (`php -n` prints maint, data, end).
#[test]
fn computed_include_without_eval_builds_without_the_interpreter() {
    let dir = make_test_dir("cw_computed_include_no_eval");
    // The path's literal parts bound it to inc/*.php: the build compiles those files as include
    // units and answers the include from them.
    fs::create_dir_all(dir.join("inc")).unwrap();
    fs::write(dir.join("maint.php"), "<?php\necho \"maint\\n\";\n").unwrap();
    fs::write(dir.join("inc/a.php"), "<?php\necho \"a\\n\";\n").unwrap();
    fs::write(dir.join("inc/b.php"), "<?php\necho \"b\\n\";\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nif (file_exists($m = __DIR__ . '/maint.php')) {\n    require $m;\n}\n$n = $argc > 5 ? 'b' : 'a';\nrequire __DIR__ . '/inc/' . $n . '.php';\necho \"end\\n\";\n",
    )
    .unwrap();
    let expected = php_stdout(&dir);
    assert_eq!(expected, "maint\na\nend\n");
    compile_ok(&dir, &[]);
    assert!(!links_interpreter(&dir), "a bounded include is no reason to link the interpreter");
    assert_eq!(text(&run(&dir).stdout), expected);
    // `--with-eval` runs the include in the interpreter: same output.
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), expected);
    assert!(links_interpreter(&dir));
}

/// A bounded include that can reach a file the build cannot compile as an include unit (one that
/// declares a function) fails the build, naming the site and the file, and runs with `--with-eval`.
#[test]
fn bounded_computed_include_reaching_an_uncompilable_file_fails_with_the_hint() {
    let dir = make_test_dir("cw_computed_include_uncompilable");
    fs::create_dir_all(dir.join("inc")).unwrap();
    fs::write(dir.join("inc/a.php"), "<?php\necho \"a\\n\";\n").unwrap();
    fs::write(dir.join("inc/b.php"), "<?php\nfunction from_b() { return \"b\"; }\necho from_b(), \"\\n\";\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\n$n = $argc > 5 ? 'b' : 'a';\nrequire __DIR__ . '/inc/' . $n . '.php';\n",
    )
    .unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "main.php:3");
    assert!(text(&refused.stdout).contains("inc/b.php"), "{}", text(&refused.stdout));
    compile_ok(&dir, &["--with-eval"]);
    assert_eq!(text(&run(&dir).stdout), php_stdout(&dir));
}

/// A computed eval at the same kind of site (behind the file_exists guard, next to a computed
/// include) fails the build with the hint instead of linking the interpreter.
#[test]
fn computed_eval_next_to_a_computed_include_fails_with_the_hint() {
    let dir = make_test_dir("cw_computed_eval_with_include");
    fs::write(dir.join("maint.php"), "<?php\necho \"maint\\n\";\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nif (file_exists($m = __DIR__ . '/maint.php')) {\n    require $m;\n    eval('echo ' . ($argc > 5 ? '1' : '2') . ';');\n}\n",
    )
    .unwrap();
    let refused = compile(&dir, &[]);
    assert_refused_with_eval_hint(&dir, &refused, "main.php:4");
}

/// A fully static literal `eval()` assigned into an array element inside a method with locals
/// owns no eval context: the build links no interpreter, and the output is php's.
#[test]
fn static_literal_eval_in_a_method_with_locals_links_no_interpreter() {
    let dir = make_test_dir("cw_static_eval_in_method");
    fs::write(
        dir.join("main.php"),
        "<?php\nclass Adapter {\n    private array $files = [];\n    private function getFile(string $id): string { return \"/d/$id\"; }\n    public function fetch(array $ids): array {\n        $values = [];\n        foreach ($ids as $id) {\n            $values[$id] = eval('return 1;');\n            $values[$id] .= $this->files[$id] ??= $this->getFile($id);\n        }\n        return $values;\n    }\n}\necho json_encode((new Adapter)->fetch(['a', 'b'])), \"\\n\";\n",
    )
    .unwrap();
    compile_ok(&dir, &[]);
    assert_eq!(text(&run(&dir).stdout), "{\"a\":\"1\\/d\\/a\",\"b\":\"1\\/d\\/b\"}\n");
    assert!(!links_interpreter(&dir), "a fully static literal eval must not link the interpreter");
}
