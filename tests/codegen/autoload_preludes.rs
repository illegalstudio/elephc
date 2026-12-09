//! Purpose:
//! Exercises Random, BcMath, GMP, proc_open(), DateTimeZone::listIdentifiers, preg_grep, and
//! the per-function OPcache/INI and version preludes when only Composer-autoloaded files use
//! those surfaces.
//!
//! Called from:
//! - The codegen integration harness on every executable supported target.
//!
//! Key details:
//! - Compiles through the production CLI. The entry file never names the surfaces
//!   and the command never passes `--with-random`, `--with-bcmath`, or `--with-gmp`.
//! - GMP is its own test so a missing managed `gmp` package skips only that case.
//!   A cache whose toolchain fingerprint is stale still has to typecheck; the
//!   test then checks that `--emit-asm` emits the GMP bridge call.
//! - Expected numbers match PHP 8.5: `Mt19937(42)->getInt(1, 6)` is 1,
//!   `mt_srand(42); mt_rand(1, 100)` is 43, and `Number("1.5")->add("2.25")` is 3.75.
//! - The INI fixture's expected output is PHP 8.5's for the same project under the CLI SAPI,
//!   except for the `autoload.files` stub, which PHP rejects (see its test).

use crate::support::*;
use std::path::{Path, PathBuf};

/// Owns one Composer fixture until the assertions finish.
struct AutoloadPreludeProject(PathBuf);

impl Drop for AutoloadPreludeProject {
    /// Removes only this test's project on success and unwinding.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Writes the PSR-4 map and one autoloaded class file.
fn write_composer_class(dir: &Path, file: &str, source: &str) {
    fs::create_dir_all(dir.join("src")).unwrap();
    if !dir.join("composer.json").exists() {
        fs::write(
            dir.join("composer.json"),
            r#"{"autoload":{"psr-4":{"App\\":"src/"}}}"#,
        )
        .unwrap();
    }
    fs::write(dir.join("src").join(file), source).unwrap();
}

/// Compiles `main.php` with the production CLI and no prelude force flag.
fn compile_autoload_project(dir: &Path, bridges: &[&str]) -> std::process::Output {
    compile_autoload_project_with_ini(dir, bridges, Some("display_errors=stderr"))
}

/// Compiles the project with an optional `--ini` override; `None` keeps php CLI's shipped
/// defaults (`ini_get('display_errors')` is `"1"`).
fn compile_autoload_project_with_ini(
    dir: &Path,
    bridges: &[&str],
    ini: Option<&str>,
) -> std::process::Output {
    ensure_cli_bridge_staticlibs(bridges);
    let mut command = elephc_cli_command(dir);
    configure_prebuilt_cli_bridges(&mut command);
    // Runtime diagnostics (a deprecated `lcg_value()`) stay on stderr, like the in-process
    // harness, so the stdout assertions compare program output only.
    if let Some(ini) = ini {
        command.args(["--ini", ini]);
    }
    command
        .args(["--target", target().as_str(), "main.php"])
        .output()
        .expect("run autoload prelude compiler")
}

/// Random, BcMath, and listIdentifiers used only from autoloaded classes compile and run.
#[test]
fn test_autoload_random_bcmath_and_list_identifiers() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_preludes"));
    let dir = &project.0;
    write_composer_class(
        dir,
        "Dice.php",
        r#"<?php
namespace App;
class Dice {
    public function roll(): int {
        return (new \Random\Randomizer(new \Random\Engine\Mt19937(42)))->getInt(1, 6);
    }
    public function legacy(): int {
        \mt_srand(42);
        return \mt_rand(1, 100);
    }
}
"#,
    );
    write_composer_class(
        dir,
        "Money.php",
        r#"<?php
namespace App;
class Money {
    public function sum(): string {
        return (string) (new \BcMath\Number("1.5"))->add("2.25");
    }
}
"#,
    );
    write_composer_class(
        dir,
        "Zones.php",
        r#"<?php
namespace App;
class Zones {
    public function hasEurope(): int {
        $by_class = \count(\DateTimeZone::listIdentifiers(\DateTimeZone::EUROPE)) > 10 ? 1 : 0;
        $by_function = \count(\timezone_identifiers_list()) > 10 ? 1 : 0;
        return $by_class === 1 && $by_function === 1 ? 1 : 0;
    }
}
"#,
    );
    fs::write(
        dir.join("main.php"),
        r#"<?php
$dice = new App\Dice();
$money = new App\Money();
$zones = new App\Zones();
echo $dice->roll(), "\n";
echo $dice->legacy(), "\n";
echo $money->sum(), "\n";
echo $zones->hasEurope(), "\n";
"#,
    )
    .unwrap();
    let compiled = compile_autoload_project(dir, &["elephc_random", "elephc_bcmath"]);
    assert!(
        compiled.status.success(),
        "autoloaded prelude compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(
        output.status.success(),
        "autoloaded prelude execution failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "1\n43\n3.75\n1\n"
    );
}

/// `array_rand` calls alone retain the prelude after direct and imported calls are rewritten.
#[test]
fn test_autoload_array_rand_without_other_random_uses() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_array_rand"));
    let dir = &project.0;
    write_composer_class(
        dir,
        "Picker.php",
        r#"<?php
namespace App;
use function array_rand as choose;
class Picker {
    public function index(): int { return \array_rand([10]); }
    public function key(): string { return choose(["selected" => 20]); }
}
"#,
    );
    fs::write(
        dir.join("main.php"),
        "<?php $picker = new App\\Picker(); echo $picker->index(), \"\\n\", $picker->key(), \"\\n\";",
    )
    .unwrap();
    let compiled = compile_autoload_project(dir, &["elephc_random"]);
    assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "0\nselected\n");
}

/// Unqualified Random calls and callables fall back globally while entry-file namespace functions win.
#[test]
fn test_autoload_unqualified_random_prelude_functions() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_random_fallback"));
    let dir = &project.0;
    write_composer_class(
        dir,
        "Seed.php",
        r#"<?php
namespace App;
class Seed {
    public function roll(): int {
        Mt_SrAnD(42);
        return mt_rand(1, 100);
    }
    public function fraction(): bool {
        $value = lcg_value();
        return $value > 0.0 && $value < 1.0;
    }
    public function maximum(): int { return getrandmax(); }
    public function localMaximum(): int { return mt_getrandmax(); }
    public function callableMaximum(): int {
        $maximum = getrandmax(...);
        return $maximum();
    }
}
"#,
    );
    fs::write(
        dir.join("main.php"),
        r#"<?php
namespace App { function mt_getrandmax(): int { return 7; } }
namespace {
    $seed = new App\Seed();
    echo $seed->roll(), "\n", $seed->fraction() ? 1 : 0, "\n";
    echo $seed->maximum(), "\n", $seed->localMaximum(), "\n";
    echo $seed->callableMaximum(), "\n";
}
"#,
    )
    .unwrap();
    let compiled = compile_autoload_project(dir, &["elephc_random"]);
    assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let (stdout, stderr) = split_display_diagnostics(
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
    );
    assert_eq!(stdout, "43\n1\n2147483647\n7\n2147483647\n");
    assert!(
        stderr.contains("Function lcg_value() is deprecated since 8.4"),
        "{stderr}"
    );
}

/// GMP used only from an autoloaded class compiles and prints the successor.
///
/// A current managed artifact links through the production CLI. A stale toolchain
/// fingerprint cannot supply `libgmp.a`, which is independent of prelude injection:
/// the compiler must already be past type checking, and `--emit-asm` must emit the
/// bridge call.
#[test]
fn test_autoload_gmp_prelude() {
    if skip_without_gmp_native("test_autoload_gmp_prelude") {
        return;
    }
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_gmp"));
    let dir = &project.0;
    fs::write(dir.join("elephc.toml"), include_str!("../../examples/gmp/elephc.toml")).unwrap();
    fs::write(dir.join("elephc.lock"), include_str!("../../examples/gmp/elephc.lock")).unwrap();
    write_composer_class(
        dir,
        "Big.php",
        r#"<?php
namespace App;
class Big {
    public function next(): string {
        return \gmp_strval(\gmp_add("123456789012345678901234567890", "1"));
    }
}
"#,
    );
    fs::write(
        dir.join("main.php"),
        r#"<?php
$big = new App\Big();
echo $big->next(), "\n";
"#,
    )
    .unwrap();
    let cache = managed_native_cache_root().expect("gmp managed native cache");
    ensure_cli_bridge_staticlibs(&["elephc_gmp"]);
    let mut command = elephc_cli_command(dir);
    configure_prebuilt_cli_bridges(&mut command);
    let compiled = command
        .args(["--target", target().as_str(), "main.php"])
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("run autoload gmp compiler");
    if compiled.status.success() {
        let output = run_binary_with_args(&dir.join("main"), dir, &[]);
        assert!(
            output.status.success(),
            "autoloaded GMP execution failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "123456789012345678901234567891\n"
        );
        return;
    }
    let stderr = String::from_utf8_lossy(&compiled.stderr);
    assert!(
        stderr.contains("native artifact is missing or corrupt"),
        "autoloaded GMP compilation failed: {stderr}"
    );
    let mut emitted = elephc_cli_command(dir);
    configure_prebuilt_cli_bridges(&mut emitted);
    let emitted = emitted
        .args(["--target", target().as_str(), "--emit-asm", "main.php"])
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("emit autoload gmp assembly");
    assert!(
        emitted.status.success(),
        "autoloaded GMP assembly failed: {}",
        String::from_utf8_lossy(&emitted.stderr)
    );
    let user_asm = fs::read_to_string(dir.join("main.s")).expect("read autoload gmp assembly");
    assert!(
        user_asm.contains("elephc_gmp_binary"),
        "autoloaded GMP assembly did not call the bridge"
    );
}

/// `preg_grep()` called only from an autoloaded class still gets its prelude declaration.
#[test]
fn test_autoload_preg_grep() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_preg_grep"));
    let dir = &project.0;
    write_composer_class(
        dir,
        "Digits.php",
        r#"<?php
namespace App;
class Digits {
    public function keep(array $items): array {
        $kept = preg_grep('/^\d+$/', $items);
        return $kept === false ? [] : $kept;
    }
}
"#,
    );
    fs::write(
        dir.join("main.php"),
        r#"<?php
echo implode(',', (new App\Digits())->keep(['1', 'x', '23'])), "\n";
"#,
    )
    .unwrap();
    let compiled = elephc_cli_command_with_managed_pcre2(dir)
        .args(["--target", target().as_str(), "main.php"])
        .output()
        .expect("run autoload preg_grep compiler");
    assert!(
        compiled.status.success(),
        "autoloaded preg_grep compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(
        output.status.success(),
        "autoloaded preg_grep execution failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "1,23\n");
}

/// Composer-only `ini_*`, `opcache_*` and `php_sapi_name` calls keep their prelude functions,
/// and a global prelude function an `autoload.files` stub declares is left to the stub.
///
/// The class reads and writes a directive and asks the cache, as symfony/config and
/// symfony/var-exporter do; the entry file names none of these functions.
///
/// PHP 8.5 rejects the stub's `zend_version` with "Cannot redeclare function". elephc lets a
/// user declaration win, as it does for one in the entry file, so that line is elephc's: it
/// guards against the prelude declaring the same function a second time.
#[test]
fn test_autoload_ini_opcache_and_version_preludes() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_ini"));
    let dir = &project.0;
    fs::write(
        dir.join("composer.json"),
        r#"{"autoload":{"psr-4":{"App\\":"src/"},"files":["stubs.php"]}}"#,
    )
    .unwrap();
    fs::write(
        dir.join("stubs.php"),
        r#"<?php
function zend_version() { return "stub"; }
"#,
    )
    .unwrap();
    write_composer_class(
        dir,
        "Settings.php",
        r#"<?php
namespace App;
final class Settings {
    public static function report(): void {
        var_dump(\ini_get("display_errors"));
        var_dump(\ini_set("display_errors", "0"));
        var_dump(\ini_get("display_errors"));
        \ini_restore("display_errors");
        var_dump(\ini_get("display_errors"));
        var_dump(\ini_get("opcache.enable_cli"));
        var_dump(\is_array(\ini_get_all("date")));
        var_dump(\opcache_get_status());
        var_dump(\function_exists('opcache_reset'));
        var_dump(php_sapi_name());
        var_dump(\zend_version());
    }
}
"#,
    );
    fs::write(dir.join("main.php"), "<?php\nApp\\Settings::report();\n").unwrap();
    let compiled = compile_autoload_project_with_ini(dir, &[], None);
    assert!(
        compiled.status.success(),
        "autoloaded INI compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(
        output.status.success(),
        "autoloaded INI execution failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "string(1) \"1\"\nstring(1) \"1\"\nstring(1) \"0\"\nstring(1) \"1\"\nstring(1) \"0\"\n\
         bool(true)\nbool(false)\nbool(true)\nstring(3) \"cli\"\nstring(4) \"stub\"\n",
    );
}

/// `proc_open()` called only from an autoloaded class method, with a local `$pipes`,
/// still injects the proc prelude and links the `elephc_proc` bridge.
#[test]
fn test_autoload_proc_prelude() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_proc"));
    let dir = &project.0;
    write_composer_class(
        dir,
        "Runner.php",
        r#"<?php
namespace App;
class Runner {
    public function run(): string {
        $process = proc_open(['echo', 'hi'], [1 => ['pipe', 'w']], $pipes);
        $out = (string) stream_get_contents($pipes[1]);
        fclose($pipes[1]);
        return $out . proc_close($process);
    }
}
"#,
    );
    fs::write(
        dir.join("main.php"),
        r#"<?php
echo (new App\Runner())->run(), "\n";
"#,
    )
    .unwrap();
    let compiled = compile_autoload_project(dir, &["elephc_proc"]);
    assert!(
        compiled.status.success(),
        "autoloaded proc compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "hi\n0\n");
}

/// `parse_str()` named only by a Composer-autoloaded class, bare in a namespace and rooted, in a
/// class that also owns a private method, gets its prelude. Before the late gate the call lowered
/// to `Error: Call to undefined function parse_str()` (Symfony's `EnvVarProcessor`). Expected
/// output is `php -n`'s for the same classes.
#[test]
fn test_autoload_parse_str_prelude() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_parse_str"));
    let dir = &project.0;
    write_composer_class(
        dir,
        "Env.php",
        r#"<?php
namespace App;
class Env {
    private function hidden(): string { return 'h'; }
    public function query(string $query): array {
        parse_str($query, $result);
        return $result;
    }
    public static function rooted(string $query): array {
        \parse_str($query, $result);
        return $result;
    }
    public function both(string $query): string {
        return $this->hidden() . json_encode($this->query($query)) . json_encode(self::rooted($query));
    }
}
"#,
    );
    fs::write(
        dir.join("main.php"),
        r#"<?php
$env = new App\Env();
echo json_encode($env->query('a=1&b[]=2&b[]=3')), "\n";
echo json_encode(App\Env::rooted('x[y]=z')), "\n";
echo $env->both('k=v'), "\n";
"#,
    )
    .unwrap();
    let compiled = compile_autoload_project(dir, &[]);
    assert!(
        compiled.status.success(),
        "autoloaded parse_str compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(
        output.status.success(),
        "autoloaded parse_str execution failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "{\"a\":\"1\",\"b\":[\"2\",\"3\"]}\n{\"x\":{\"y\":\"z\"}}\nh{\"k\":\"v\"}{\"k\":\"v\"}\n",
    );
}

/// Compiles and runs a one-class Composer project whose entry file names none of the surface the
/// class uses, and returns its stdout. Each caller pins `php -n`'s output for the same classes.
fn run_autoloaded_surface(tag: &str, class_body: &str, main_body: &str) -> String {
    let project = AutoloadPreludeProject(make_cli_test_dir(tag));
    let dir = &project.0;
    write_composer_class(
        dir,
        "Surface.php",
        &format!("<?php\nnamespace App;\nclass Surface {{\n{class_body}\n}}\n"),
    );
    fs::write(dir.join("main.php"), format!("<?php\n{main_body}\n")).unwrap();
    let compiled = compile_autoload_project(dir, &[]);
    assert!(
        compiled.status.success(),
        "autoloaded {tag} compilation failed: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert!(
        output.status.success(),
        "autoloaded {tag} execution failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// `filter_var()` named only by an autoloaded class gets the filter prelude. Before the probe
/// group the call lowered to `Error: Call to undefined function filter_var()`.
#[test]
fn test_autoload_filter_prelude() {
    let out = run_autoloaded_surface(
        "elephc_autoload_filter",
        "public static function check(string $v): string {\n\
         return var_export(filter_var($v, FILTER_VALIDATE_INT), true) . '|' . \
         var_export(\\filter_var('x', FILTER_VALIDATE_INT), true);\n}",
        "echo App\\Surface::check('12'), \"\\n\";",
    );
    assert_eq!(out, "12|false\n");
}

/// `pack()` named only by an autoloaded class gets the pack prelude. Before the probe group the
/// call lowered to `Error: Call to undefined function pack()`.
#[test]
fn test_autoload_pack_prelude() {
    let out = run_autoloaded_surface(
        "elephc_autoload_pack",
        "public static function hex(): string {\n\
         return bin2hex(pack('nvc', 1, 2, 3)) . '|' . bin2hex(\\pack('N', 258));\n}",
        "echo App\\Surface::hex(), \"\\n\";",
    );
    assert_eq!(out, "0001020003|00000102\n");
}

/// `session_status()` named only by an autoloaded class gets the CLI session surface. Before the
/// probe group the call lowered to `Error: Call to undefined function session_status()`.
#[test]
fn test_autoload_session_surface() {
    let out = run_autoloaded_surface(
        "elephc_autoload_session",
        "public static function status(): int {\nreturn session_status();\n}",
        "echo App\\Surface::status(), \"\\n\";",
    );
    assert_eq!(out, "1\n");
}

/// A class the entry names only through `class_exists()` probes is compiled so a probe can answer,
/// but `class_exists($n, false)` must still report it NOT loaded until a loading probe runs.
/// `symfony/runtime` reads exactly that for `MissingDotenv`: answering true skipped
/// `Dotenv::bootEnv()`, so no `.env` was loaded. Compiled through the production CLI (the
/// in-process harness never reached the activation-cell path that answered `true`); php -n
/// prints `ftt`.
#[test]
fn test_probe_only_class_is_unloaded_until_a_loading_probe_through_the_cli() {
    let project = AutoloadPreludeProject(make_cli_test_dir("elephc_autoload_probe_only"));
    let dir = &project.0;
    write_composer_class(dir, "Fallback.php", "<?php\nnamespace App;\nclass Fallback {}\n");
    fs::write(
        dir.join("main.php"),
        "<?php\n\
         echo class_exists(\\App\\Fallback::class, false) ? 't' : 'f';\n\
         echo class_exists(\\App\\Fallback::class) ? 't' : 'f';\n\
         echo class_exists(\\App\\Fallback::class, false) ? 't' : 'f', \"\\n\";\n",
    )
    .unwrap();
    let compiled = compile_autoload_project(dir, &[]);
    assert!(compiled.status.success(), "{}", String::from_utf8_lossy(&compiled.stderr));
    let output = run_binary_with_args(&dir.join("main"), dir, &[]);
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "ftt\n");
}
