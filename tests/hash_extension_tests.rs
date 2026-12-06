//! Purpose:
//! End-to-end coverage of the part of `ext/hash` written in elephc-PHP on the
//! `elephc-crypto` bridge: HMAC streaming, the `seed` / `secret` options, key derivation,
//! file and stream digests, the deprecated `mhash*` family and its constants, and
//! `clone` of a `HashContext`.
//!
//! Called from:
//! - `cargo test --test integration hash_extension_tests::` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was captured from the PHP 8.6 CLI running the same program,
//!   so a test asserts parity rather than a digest computed by the code under test.
//! - The programs create their own fixture files by relative path and run inside a
//!   per-test temp dir, which is removed afterwards.
//! - Warnings and deprecations are printed in PHP's own format, which ends with the
//!   script path; the tests that compare them strip the per-test directory first, which
//!   is why `make_test_dir` returns the canonical path the diagnostics print.
//! - The `eval()` test tolerates one compiler note, the reminder that the fixture is
//!   built without the optional regex support it does not use.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static TEST_ID: AtomicUsize = AtomicUsize::new(0);

/// Expected capability reminder for eval fixtures that intentionally omit regex support.
const EVAL_WITHOUT_REGEX_REMINDER: &str =
    "warning: dynamic eval was compiled without optional regex support";

/// Creates an isolated temp dir unique across parallel test threads/processes.
///
/// Returns it canonicalized: diagnostics name the script by its resolved path, and on
/// macOS `std::env::temp_dir()` is reached through the `/var` symlink to `/private/var`,
/// so a prefix built from the unresolved directory would not match the output.
fn make_test_dir(prefix: &str) -> PathBuf {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let tid = std::thread::current().id();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("{}_{}_{:?}_{}", prefix, pid, tid, id));
    fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// Resolves the elephc CLI binary path (cargo env var, fallback next to the test binary).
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

/// Runs the compiler on `source` with `extra_args` and returns its raw output.
fn compile_raw(
    dir: &Path,
    source: &str,
    stem: &str,
    extra_args: &[&str],
) -> std::process::Output {
    let php = dir.join(format!("{}.php", stem));
    fs::write(&php, source).unwrap();
    let mut cmd = Command::new(elephc_bin());
    cmd.arg("build");
    cmd.env("XDG_CACHE_HOME", dir.join("cache-root"));
    cmd.env("ELEPHC_RUNTIME_CACHE_DIR", crate::shared_runtime_cache_dir());
    cmd.current_dir(dir);
    cmd.args(extra_args);
    cmd.arg(&php);
    cmd.output().expect("failed to spawn elephc")
}

/// Keeps only elephc's own diagnostics from a compile's stderr.
///
/// Linking also surfaces the HOST linker's warnings, which are environmental rather than
/// anything elephc emitted: GNU `ld` on Linux reports the static-`getaddrinfo` glibc notes
/// and the `.note.GNU-stack` deprecation, while Apple's linker stays silent.
fn elephc_diagnostics(stderr: &str) -> String {
    stderr
        .lines()
        .filter(|line| {
            line.starts_with("error")
                || line.starts_with("Error")
                || line.starts_with("warning")
                || line.starts_with("Warning: ")
                || line.starts_with("EIR backend error")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Compiles `source` to a plain executable, asserting elephc reported no diagnostic.
fn compile(dir: &Path, source: &str, stem: &str, extra_args: &[&str]) -> PathBuf {
    let output = compile_raw(dir, source, stem, extra_args);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(
        output.status.success(),
        "elephc compile failed:\n{diagnostics}"
    );
    assert!(
        diagnostics.is_empty(),
        "unexpected elephc diagnostic:\n{diagnostics}"
    );
    dir.join(stem)
}

/// Runs a compiled executable in its own temp dir and returns its stdout, asserting a
/// clean exit. The working directory matters: the programs create and read fixture
/// files by relative path, and those must land in `dir`, not in the repository root.
fn run_binary_in(dir: &Path, bin: &Path) -> String {
    let output = Command::new(bin)
        .current_dir(dir)
        .output()
        .expect("failed to run compiled binary");
    assert!(
        output.status.success(),
        "compiled binary exited non-zero ({:?}):\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Compiles `source`, runs it, and asserts stdout equals `expected`.
fn assert_program_output(prefix: &str, source: &str, expected: &str) {
    let dir = make_test_dir(prefix);
    let bin = compile(&dir, source, prefix, &[]);
    assert_eq!(run_binary_in(&dir, &bin), expected);
    let _ = fs::remove_dir_all(&dir);
}

/// Compiles `source` with `--heap-debug`, runs it, and asserts stdout plus a clean heap.
///
/// `--heap-debug` reports on the program's STDERR after `main` returns, so stdout stays
/// exactly what the PHP program printed. Both halves are asserted: a program that
/// silently stopped producing output would otherwise "leak nothing" and pass.
fn assert_program_output_and_clean_heap(prefix: &str, source: &str, expected_stdout: &str) {
    let dir = make_test_dir(prefix);
    let bin = compile(&dir, source, prefix, &["--heap-debug"]);
    let output = Command::new(&bin)
        .current_dir(&dir)
        .output()
        .expect("failed to run compiled binary");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "compiled binary exited non-zero ({:?}):\n{stderr}",
        output.status.code()
    );
    assert_eq!(stdout, expected_stdout, "program stdout diverged:\n{stderr}");
    assert!(
        stderr.contains("live_blocks=0"),
        "heap blocks leaked:\n{stderr}"
    );
    assert!(
        stderr.contains("leak summary: clean"),
        "heap summary is not clean:\n{stderr}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `hash_init()` with `HASH_HMAC` streams an HMAC: the pieces fed to the context give the
/// digest of `hash_hmac()`, a copy diverges, a flag without the HMAC bit stays a plain
/// context, and the three argument errors carry PHP's messages.
#[test]
fn hmac_streaming_matches_hash_hmac() {
    assert_program_output(
        "hash_ext_1",
        r####"<?php
$c = hash_init("sha256", HASH_HMAC, "the key");
hash_update($c, "the ");
hash_update($c, "message");
echo hash_final($c), "\n";
echo hash_hmac("sha256", "the message", "the key"), "\n";
$c = hash_init("MD5", HASH_HMAC, "k");
var_dump($c);
$d = hash_copy($c);
hash_update($c, "a");
hash_update($d, "b");
echo hash_final($c), " ", hash_final($d), "\n";
echo hash_hmac("md5", "a", "k"), " ", hash_hmac("md5", "b", "k"), "\n";
$c = hash_init("sha1", 2, "ignored");
hash_update($c, "abc");
echo hash_final($c), "\n";
foreach ([["crc32b", HASH_HMAC, "k"], ["sha256", HASH_HMAC, ""], ["nope", 0, ""], ["xxh32", HASH_HMAC, "k"]] as $case) {
    try {
        hash_init($case[0], $case[1], $case[2]);
        echo "no error\n";
    } catch (ValueError $e) {
        echo $e->getMessage(), "\n";
    }
}
"####,
        r####"47366702fcbcb197a425e67ab95292bd159a66919cfb94b0b49a39cbc0242d7b
47366702fcbcb197a425e67ab95292bd159a66919cfb94b0b49a39cbc0242d7b
object(HashContext)#2 (1) {
  ["algo"]=>
  string(3) "md5"
}
ddcf3d210049e7135f61affae73731cd 681c83990e2f2b2a4e716d5690510cdc
ddcf3d210049e7135f61affae73731cd 681c83990e2f2b2a4e716d5690510cdc
a9993e364706816aba3e25717850c26c9cd0d89d
hash_init(): Argument #1 ($algo) must be a cryptographic hashing algorithm if HMAC is requested
hash_init(): Argument #3 ($key) must not be empty when HMAC is requested
hash_init(): Argument #1 ($algo) must be a valid hashing algorithm
hash_init(): Argument #1 ($algo) must be a cryptographic hashing algorithm if HMAC is requested
"####,
    );
}

/// The `seed` and `secret` options of MurmurHash3 and xxHash reach `hash()`, `hash_file()`
/// and `hash_init()` as a fourth argument, a named argument and a spread; other
/// algorithms ignore them, and the option errors are PHP's.
#[test]
fn seed_and_secret_options_match_php() {
    assert_program_output(
        "hash_ext_2",
        r####"<?php
echo hash("xxh32", "hello", false, ["seed" => 42]), "\n";
echo hash("XXH64", "hello", options: ["seed" => 42]), "\n";
echo hash("xxh3", "hello", false, ["seed" => -1]), "\n";
echo hash("xxh128", "hello", false, ["seed" => 7]), "\n";
echo hash("murmur3a", "hello", false, ["seed" => 4294967297]), "\n";
echo hash("murmur3c", "hello", false, ["seed" => 1]), "\n";
echo hash("murmur3f", "hello", false, ["seed" => 4294967297]), "\n";
echo bin2hex(hash("murmur3a", "hello", true, ["seed" => 1])), "\n";
echo hash("sha256", "hello", false, ["seed" => 42]), "\n";
echo hash("xxh32", "hello", false, []), "\n";
$secret = str_repeat("0123456789abcdef", 9);
echo hash("xxh3", "hello", false, ["secret" => $secret]), "\n";
echo hash("xxh128", "hello", false, ["secret" => $secret]), "\n";
$c = hash_init("xxh64", 0, "", ["seed" => 42]);
hash_update($c, "hel");
hash_update($c, "lo");
echo hash_final($c), "\n";
$c = hash_init("xxh3", options: ["secret" => $secret]);
hash_update($c, "hello");
echo hash_final($c), "\n";
$arguments = ["xxh32", "hello", false, ["seed" => 42]];
echo hash(...$arguments), "\n";
file_put_contents("data.txt", "hello");
echo hash_file("xxh32", "data.txt", false, ["seed" => 42]), "\n";
echo hash_file("murmur3f", "data.txt", options: ["seed" => 3]), "\n";
foreach ([["seed" => 1, "secret" => $secret], ["secret" => "short"]] as $options) {
    try {
        echo hash("xxh3", "hello", false, $options), "\n";
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
try {
    echo hash("nope", "hello", false, ["seed" => 1]), "\n";
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
"####,
        r####"4d02c966
c3629e6318d53932
241e5d5372565724
c8769d644becd6cd8d1d1dc6a128ff15
bb4abcad
eba4da841759b52f7c10bd197c10bd19
ed778c03f8920fb29e5c590bb6570679
bb4abcad
2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
fb0077f9
3909093906e0ed83
e2c9900bc076cffd58ee72d9e1a2427f
c3629e6318d53932
3909093906e0ed83
4d02c966
4d02c966
084ad4bb6b86b133d402ea7a9c40497b
Error: xxh3: Only one of seed or secret is to be passed for initialization
Error: xxh3: Secret length must be >= 136 bytes, 5 bytes passed
hash(): Argument #1 ($algo) must be a valid hashing algorithm
"####,
    );
}

/// `hash_pbkdf2()` and `hash_hkdf()` produce PHP's keys, including binary-safe inputs and
/// the length conventions, and refuse bad arguments with PHP's messages.
#[test]
fn key_derivation_matches_php() {
    assert_program_output(
        "hash_ext_3",
        r####"<?php
echo hash_pbkdf2("sha256", "password", "salt", 1000), "\n";
echo hash_pbkdf2("sha1", "password", "salt", 2, 20), "\n";
echo bin2hex(hash_pbkdf2("sha512", "password", "salt", 10, 24, true)), "\n";
echo hash_pbkdf2("SHA256", "pass\0word", "sa\0lt", 3, 70), "\n";
echo strlen(hash_pbkdf2("md5", "p", "s", 1, 0, true)), "\n";
echo bin2hex(hash_hkdf("sha256", "key material")), "\n";
echo bin2hex(hash_hkdf("sha256", "key material", 42, "info", "salt")), "\n";
echo bin2hex(hash_hkdf("sha1", "k", 5, salt: "pepper")), "\n";
echo strlen(hash_hkdf("sha512", "k", 16320)), "\n";
$cases = [
    fn() => hash_pbkdf2("crc32", "p", "s", 1),
    fn() => hash_pbkdf2("sha256", "p", "s", 0),
    fn() => hash_pbkdf2("sha256", "p", "s", 1, -1),
    fn() => hash_hkdf("adler32", "k"),
    fn() => hash_hkdf("sha256", ""),
    fn() => hash_hkdf("sha256", "k", -1),
    fn() => hash_hkdf("sha256", "k", 8161),
];
foreach ($cases as $case) {
    try {
        $case();
        echo "no error\n";
    } catch (ValueError $e) {
        echo $e->getMessage(), "\n";
    }
}
"####,
        r####"632c2812e46d4604102ba7618e9d6d7d2f8128f6266b4a03264d2a0460b7dcb3
ea6c014dc72d6f8ccd1e
ded5fd36ace28019108070acb5acc9db892eb04230f71ecd
f9ae1a3213f419738b54954ba60cd651cedf04072d5ce4aa389079556a50e0ff8d1a97
16
ebebccd9e2e8cb5b6efd9bc199ac2feedaf1413d400cb3e6af6e8d58860d5a17
346761a5aee2311e52d614ac6f6c53d1b553214eab7de607257fb5767c578f575567d1e366434d47e480
ff9d991b3f
16320
hash_pbkdf2(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm
hash_pbkdf2(): Argument #4 ($iterations) must be greater than 0
hash_pbkdf2(): Argument #5 ($length) must be greater than or equal to 0
hash_hkdf(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm
hash_hkdf(): Argument #2 ($key) must not be empty
hash_hkdf(): Argument #3 ($length) must be greater than or equal to 0
hash_hkdf(): Argument #3 ($length) must be less than or equal to 8160
"####,
    );
}

/// `md5_file()`, `sha1_file()`, `hash_hmac_file()`, `hash_update_file()` and
/// `hash_update_stream()` digest a multi-chunk file like PHP, report a missing file as
/// `false`, and raise PHP's errors for bad paths, finalized contexts and non-streams.
#[test]
fn file_and_stream_digests_match_php() {
    assert_program_output(
        "hash_ext_4",
        r####"<?php
file_put_contents("data.txt", str_repeat("elephc hashes files in chunks. ", 1000));
echo md5_file("data.txt"), "\n";
echo sha1_file("data.txt"), "\n";
echo bin2hex(md5_file("data.txt", true)), "\n";
echo hash_hmac_file("sha256", "data.txt", "secret"), "\n";
echo bin2hex(hash_hmac_file("md5", "data.txt", "", true)), "\n";
$c = hash_init("sha256");
hash_update($c, "prefix:");
var_dump(hash_update_file($c, "data.txt"));
echo hash_final($c), "\n";
$c = hash_init("md5");
$f = fopen("data.txt", "rb");
var_dump(hash_update_stream($c, $f, 10));
var_dump(hash_update_stream($c, $f, 0));
var_dump(hash_update_stream($c, $f));
var_dump(hash_update_stream($c, $f));
fclose($f);
echo hash_final($c), "\n";
var_dump(@md5_file("missing.txt"));
var_dump(@sha1_file("missing.txt"));
var_dump(@hash_hmac_file("sha256", "missing.txt", "k"));
$c = hash_init("md5");
var_dump(@hash_update_file($c, "missing.txt"));
echo hash_final($c), "\n";
$cases = [
    fn() => md5_file("a\0b"),
    fn() => sha1_file(""),
    fn() => hash_hmac_file("crc32", "data.txt", "k"),
    fn() => hash_hmac_file("sha256", "a\0b", "k"),
    fn() => hash_update_file($c, "data.txt"),
    fn() => hash_update_stream($c, STDIN),
    fn() => hash_update_stream(hash_init("md5"), "nope"),
];
foreach ($cases as $case) {
    try {
        $case();
        echo "no error\n";
    } catch (Throwable $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
"####,
        r####"c5892a88a14bb09ae464a75e54abb533
d3cefe6d5215d941387be7dd7e79c2bd0c45cbd8
c5892a88a14bb09ae464a75e54abb533
6a698a0ffb099d42861d60403ac5f5b94eaae87aa69f9b32d173845203fb1f80
948106d4b9e8e102e35f6bbb48e58e55
bool(true)
cffc900cd92c48108a5b1f68051495a5f7f1575c953be69afb7e761500312dfb
int(10)
int(0)
int(30990)
int(0)
c5892a88a14bb09ae464a75e54abb533
bool(false)
bool(false)
bool(false)
bool(false)
d41d8cd98f00b204e9800998ecf8427e
ValueError: md5_file(): Argument #1 ($filename) must not contain any null bytes
ValueError: Path must not be empty
ValueError: hash_hmac_file(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm
ValueError: hash_hmac_file(): Argument #2 ($filename) must not contain any null bytes
TypeError: hash_update_file(): Argument #1 ($context) must be a valid, non-finalized HashContext
TypeError: hash_update_stream(): Argument #1 ($context) must be a valid, non-finalized HashContext
TypeError: hash_update_stream(): Argument #2 ($stream) must be of type resource, string given
"####,
    );
}

/// The deprecated `mhash*()` functions, the `MHASH_*` constants, `HASH_HMAC` and
/// `hash_hmac_algos()` agree with PHP.
#[test]
fn mhash_family_and_constants_match_php() {
    assert_program_output(
        "hash_ext_5",
        r####"<?php
error_reporting(E_ALL & ~E_DEPRECATED);
echo mhash_count(), "\n";
echo bin2hex(mhash(MHASH_SHA256, "hello")), "\n";
echo bin2hex(mhash(MHASH_MD5, "hello", "key")), "\n";
echo bin2hex(mhash(MHASH_CRC32B, "hello")), "\n";
var_dump(mhash(4, "hello"));
var_dump(mhash_get_hash_name(MHASH_SHA512), mhash_get_hash_name(MHASH_TIGER), mhash_get_hash_name(26));
var_dump(mhash_get_block_size(MHASH_SHA512), mhash_get_block_size(MHASH_XXH3), mhash_get_block_size(99));
echo bin2hex(mhash_keygen_s2k(MHASH_SHA1, "password", "saltsalt", 40)), "\n";
echo bin2hex(mhash_keygen_s2k(MHASH_MD5, "pw", "s", 5)), "\n";
var_dump(mhash_keygen_s2k(4, "pw", "salt", 8));
var_dump(MHASH_CRC32, MHASH_XXH128, HASH_HMAC);
$cases = [
    fn() => mhash(MHASH_ADLER32, "hello", "key"),
    fn() => mhash_keygen_s2k(MHASH_MD5, "pw", "salt", 0),
];
foreach ($cases as $case) {
    try {
        $case();
        echo "no error\n";
    } catch (ValueError $e) {
        echo $e->getMessage(), "\n";
    }
}
$names = hash_hmac_algos();
echo count($names), " ", $names[0], " ", $names[count($names) - 1], " ", in_array("crc32", $names) ? "has" : "lacks", " crc32\n";
"####,
        r####"41
2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
04130747afca4d79e32e87cf2104f087
3610a686
bool(false)
string(6) "SHA512"
string(5) "TIGER"
bool(false)
int(64)
int(8)
bool(false)
fd5538aabcab06d6c9f6a2bae06401274ea33a3bde6147720dcf3fb5cd375b3b4117323751397430
25c7c755bf
bool(false)
int(0)
int(41)
int(1)
mhash(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm
mhash_keygen_s2k(): Argument #4 ($length) must be a greater than 0
44 md2 haval256,5 lacks crc32
"####,
    );
}

/// `clone` gives a context its own state, a finalized context refuses to be cloned or
/// fed from a file or stream, and a prelude function works as a callable string and
/// answers `function_exists()`.
#[test]
fn clone_finalized_contexts_and_callable_strings_match_php() {
    assert_program_output(
        "hash_ext_6",
        r####"<?php
$a = hash_init("sha256");
hash_update($a, "shared-");
$b = clone $a;
hash_update($a, "left");
hash_update($b, "right");
echo hash_final($a), "\n", hash_final($b), "\n";
echo hash("sha256", "shared-left"), "\n", hash("sha256", "shared-right"), "\n";
try {
    $c = clone $a;
    echo "no error\n";
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
foreach (["hash_update_file", "hash_update_stream"] as $function) {
    try {
        $function === "hash_update_file" ? hash_update_file($a, "x.txt") : hash_update_stream($a, STDIN);
        echo "no error\n";
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
echo implode(",", array_map("md5_file", [__FILE__])) === md5_file(__FILE__) ? "callable ok\n" : "callable differs\n";
var_dump(function_exists("hash_hkdf"), function_exists("mhash"), function_exists("hash_update_stream"));
"####,
        r####"da547d70d70f876508deac873a44b83f63bf2028954709c76919fdf85e904de7
67fc074e792410ea49041814d784141b87c5024874f5f796fe5f7040dd611b89
da547d70d70f876508deac873a44b83f63bf2028954709c76919fdf85e904de7
67fc074e792410ea49041814d784141b87c5024874f5f796fe5f7040dd611b89
Cannot clone a finalized HashContext
hash_update_file(): Argument #1 ($context) must be a valid, non-finalized HashContext
hash_update_stream(): Argument #1 ($context) must be a valid, non-finalized HashContext
callable ok
bool(true)
bool(true)
bool(true)
"####,
    );
}

/// A loop over the whole surface (HMAC contexts, copies, clones, file and stream feeds,
/// options, key derivation, a context left open, and two refused calls) frees every
/// block it allocates.
#[test]
fn the_whole_surface_leaves_a_clean_heap() {
    assert_program_output_and_clean_heap(
        "hash_ext_heap",
        r####"<?php
function digest_all(string $path): string {
    $c = hash_init("sha256", HASH_HMAC, "key");
    hash_update($c, "a");
    $d = hash_copy($c);
    $e = clone $c;
    hash_update_file($d, $path);
    $f = fopen($path, "rb");
    hash_update_stream($e, $f, 4);
    fclose($f);
    return hash_final($c) . hash_final($d) . hash_final($e);
}
file_put_contents("heap.txt", str_repeat("0123456789", 50));
$out = "";
for ($i = 0; $i < 3; $i++) {
    $out = digest_all("heap.txt");
    $out .= hash("xxh64", "x" . $i, false, ["seed" => $i]);
    $out .= hash_file("murmur3a", "heap.txt", false, ["seed" => $i]);
    $out .= hash_pbkdf2("sha1", "pw", "salt" . $i, 2, 16);
    $out .= bin2hex(hash_hkdf("sha256", "key" . $i, 8, "info", "salt"));
    $out .= md5_file("heap.txt") . sha1_file("heap.txt");
    $out .= hash_hmac_file("md5", "heap.txt", "k" . $i);
    $out .= count(hash_hmac_algos());
}
echo md5($out), "\n";
$unfinished = hash_init("xxh3", 0, "", ["seed" => 9]);
hash_update($unfinished, "left open");
try {
    hash_init("crc32", HASH_HMAC, "k");
} catch (ValueError $e) {
    echo "caught\n";
}
try {
    hash("xxh3", "x", false, ["secret" => "short"]);
} catch (Error $e) {
    echo "caught\n";
}
unlink("heap.txt");
"####,
        r####"868dfca252dc66d24b42b4cd69a244ce
caught
caught
"####,
    );
}

/// Deprecations and warnings carry PHP's text and the caller's line: the `mhash*()`
/// functions and `MHASH_*` constants, a non-int seed, a secret past 256 bytes, and a
/// file that does not open. The expected text is PHP 8.5's, the default profile, which
/// still names the path in a "Failed to open stream" origin (8.6 drops it).
#[test]
fn diagnostics_match_php() {
    let prefix = "hash_ext_diag";
    let dir = make_test_dir(prefix);
    let bin = compile(&dir, r####"<?php
echo bin2hex(mhash(MHASH_MD5, "a")), "\n";
echo mhash_count(), "\n";
echo hash("xxh32", "a", false, ["seed" => "7"]), "\n";
echo hash("xxh3", "a", false, ["secret" => str_repeat("s", 300)]), "\n";
var_dump(md5_file("missing.txt"));
var_dump(hash_hmac_file("sha1", "missing.txt", "k"));
$c = hash_init("md5");
var_dump(hash_update_file($c, "missing.txt"));
"####, prefix, &[]);
    let stdout = run_binary_in(&dir, &bin);
    let script = format!(" in {}/{prefix}.php on line ", dir.display());
    let normalized = stdout.replace(&script, " in t8.php on line ");
    assert_eq!(
        normalized,
        r####"
Deprecated: Constant MHASH_MD5 is deprecated since 8.5, as the mhash*() functions were deprecated in t8.php on line 2

Deprecated: Function mhash() is deprecated since 8.1 in t8.php on line 2
0cc175b9c0f1b6a831c399e269772661

Deprecated: Function mhash_count() is deprecated since 8.1 in t8.php on line 3
41

Deprecated: hash(): Passing a seed of a type other than int is deprecated because it is the same as setting the seed to 0 in t8.php on line 4
550d7456

Warning: hash(): xxh3: Secret content exceeding 256 bytes discarded in t8.php on line 5
cd209ae1e9ac4426

Warning: md5_file(missing.txt): Failed to open stream: No such file or directory in t8.php on line 6
bool(false)

Warning: hash_hmac_file(missing.txt): Failed to open stream: No such file or directory in t8.php on line 7
bool(false)

Warning: hash_update_file(missing.txt): Failed to open stream: No such file or directory in t8.php on line 9
bool(false)
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The same surface inside `eval()`, which Magician implements natively on the same
/// bridge: digests, return values and error messages are PHP's.
#[test]
fn eval_matches_php() {
    let prefix = "hash_ext_eval";
    let dir = make_test_dir(prefix);
    let output = compile_raw(&dir, r####"<?php
file_put_contents("eval.txt", str_repeat("eval data ", 400));
eval('
$c = hash_init("sha256", HASH_HMAC, "the key");
hash_update($c, "the ");
hash_update($c, "message");
echo hash_final($c), "\n";
echo hash("xxh32", "hello", false, ["seed" => 42]), "\n";
echo hash("XXH64", "hello", false, ["seed" => 42]), "\n";
echo hash_file("murmur3f", "eval.txt", false, ["seed" => 3]), "\n";
$c = hash_init("xxh64", 0, "", ["seed" => 42]);
hash_update($c, "hello");
echo hash_final($c), "\n";
echo hash_pbkdf2("sha256", "password", "salt", 1000), "\n";
echo hash_pbkdf2("sha1", "password", "salt", 2, 20), "\n";
echo bin2hex(hash_pbkdf2("sha512", "password", "salt", 10, 24, true)), "\n";
echo bin2hex(hash_hkdf("sha256", "key material", 42, "info", "salt")), "\n";
echo md5_file("eval.txt"), " ", sha1_file("eval.txt"), "\n";
echo hash_hmac_file("sha256", "eval.txt", "secret"), "\n";
$c = hash_init("md5");
var_dump(hash_update_file($c, "eval.txt"));
echo hash_final($c), "\n";
$c = hash_init("md5");
$f = fopen("eval.txt", "rb");
var_dump(hash_update_stream($c, $f, 10));
var_dump(hash_update_stream($c, $f));
var_dump(hash_update_stream($c, $f));
fclose($f);
echo hash_final($c), "\n";
var_dump(@md5_file("missing.txt"));
var_dump(@hash_hmac_file("sha256", "missing.txt", "k"));
echo count(hash_hmac_algos()), " ", hash_hmac_algos()[0], "\n";
error_reporting(E_ALL & ~E_DEPRECATED);
echo mhash_count(), " ", bin2hex(mhash(MHASH_SHA256, "hello")), " ", bin2hex(mhash(MHASH_MD5, "hello", "key")), "\n";
var_dump(mhash_get_hash_name(MHASH_SHA512), mhash_get_block_size(MHASH_SHA512), mhash(4, "x"));
echo bin2hex(mhash_keygen_s2k(MHASH_SHA1, "password", "saltsalt", 40)), "\n";
try { hash_init("crc32b", HASH_HMAC, "k"); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_init("sha256", HASH_HMAC, ""); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_pbkdf2("crc32", "p", "s", 1); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_pbkdf2("sha256", "p", "s", 0); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_hkdf("sha256", ""); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_hkdf("sha256", "k", 8161); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { md5_file("a\0b"); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { sha1_file(""); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash("xxh3", "x", false, ["seed" => 1, "secret" => str_repeat("s", 136)]); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash("xxh3", "x", false, ["secret" => "short"]); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { mhash_keygen_s2k(MHASH_MD5, "pw", "salt", 0); echo "no error\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
');
unlink("eval.txt");
"####, prefix, &[]);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    let unexpected: Vec<&str> = diagnostics
        .lines()
        .filter(|line| *line != EVAL_WITHOUT_REGEX_REMINDER)
        .collect();
    assert!(unexpected.is_empty(), "unexpected elephc diagnostic:\n{diagnostics}");
    assert_eq!(
        run_binary_in(&dir, &dir.join(prefix)),
        r####"47366702fcbcb197a425e67ab95292bd159a66919cfb94b0b49a39cbc0242d7b
4d02c966
c3629e6318d53932
2200acacf44c59194122e106c2f0d517
c3629e6318d53932
632c2812e46d4604102ba7618e9d6d7d2f8128f6266b4a03264d2a0460b7dcb3
ea6c014dc72d6f8ccd1e
ded5fd36ace28019108070acb5acc9db892eb04230f71ecd
346761a5aee2311e52d614ac6f6c53d1b553214eab7de607257fb5767c578f575567d1e366434d47e480
85dbff3605239af9f69e7b564f4bb125 ff7cae0466e50fc0360d9b2d8cb55c7d825ae1b6
502156af7534a59f2667305ef848cf4c16a58a25486a1ad30ea2e20b2eb2eb10
bool(true)
85dbff3605239af9f69e7b564f4bb125
int(10)
int(3990)
int(0)
85dbff3605239af9f69e7b564f4bb125
bool(false)
bool(false)
44 md2
41 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824 04130747afca4d79e32e87cf2104f087
string(6) "SHA512"
int(64)
bool(false)
fd5538aabcab06d6c9f6a2bae06401274ea33a3bde6147720dcf3fb5cd375b3b4117323751397430
ValueError: hash_init(): Argument #1 ($algo) must be a cryptographic hashing algorithm if HMAC is requested
ValueError: hash_init(): Argument #3 ($key) must not be empty when HMAC is requested
ValueError: hash_pbkdf2(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm
ValueError: hash_pbkdf2(): Argument #4 ($iterations) must be greater than 0
ValueError: hash_hkdf(): Argument #2 ($key) must not be empty
ValueError: hash_hkdf(): Argument #3 ($length) must be less than or equal to 8160
ValueError: md5_file(): Argument #1 ($filename) must not contain any null bytes
ValueError: Path must not be empty
Error: xxh3: Only one of seed or secret is to be passed for initialization
Error: xxh3: Secret length must be >= 136 bytes, 5 bytes passed
ValueError: mhash_keygen_s2k(): Argument #4 ($length) must be a greater than 0
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Calls from a namespace fall back to the global functions, algorithm names are
/// case-insensitive everywhere, a non-array `$options` raises PHP's `TypeError`, and the
/// functions are reachable through callable strings and `call_user_func()`.
#[test]
fn namespaced_calls_case_insensitive_names_and_callables_match_php() {
    assert_program_output(
        "hash_ext_ns",
        r####"<?php
namespace App\Security;

function fingerprint(string $data, mixed $options): string {
    return \hash("xxh32", $data, false, $options) . ":" . hash("XxH32", $data, false, $options);
}
echo fingerprint("hello", ["seed" => 42]), "\n";
try {
    echo fingerprint("hello", "nope"), "\n";
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
echo hash_pbkdf2("Sha256", "password", "salt", 1000, 16), "\n";
echo bin2hex(hash_hkdf("SHA1", "k", 5)), "\n";
$c = hash_init("Sha256", HASH_HMAC, "k");
hash_update($c, "x");
echo hash_final($c), " ", \hash_hmac("sha256", "x", "k"), "\n";
echo \md5_file(__FILE__) === md5(file_get_contents(__FILE__)) ? "same\n" : "differs\n";
$function = "hash_hkdf";
echo bin2hex($function("sha256", "key material")), "\n";
echo bin2hex(call_user_func("hash_pbkdf2", "sha1", "p", "s", 1, 4, true)), "\n";
var_dump(\defined("MHASH_SHA256"), \defined("HASH_HMAC"), \constant("HASH_HMAC"));
"####,
        r####"4d02c966:4d02c966
hash(): Argument #4 ($options) must be of type array, string given
632c2812e46d4604
5dbbea17f1
c38edc8815c8489f64738978f44008f8596345545f0baa68ef6fcf5c53e57189 c38edc8815c8489f64738978f44008f8596345545f0baa68ef6fcf5c53e57189
same
ebebccd9e2e8cb5b6efd9bc199ac2feedaf1413d400cb3e6af6e8d58860d5a17
843c87e7
bool(true)
bool(true)
int(1)
"####,
    );
}

/// A directory, which PHP opens and then fails to read, raises php-src's read notice:
/// `md5_file()` keeps the digest of the nothing it read and every other function returns
/// `false`, the three-argument `hash_file()` included (its own diagnostic comes from the
/// shared file reader, so it is silenced here). A non-int seed is "ignored" by XXH3 and
/// "the same as 0" elsewhere. `hash_update_file()` and `hash_update_stream()` check
/// their arguments in php-src's order, and a resource that is not a stream context is
/// refused after the file was fed, as php-src does, and a closed handle is still a
/// resource to both. A `file://` URL names a local path unless it carries a remote host.
/// A directory whose options throw reports its notice before the error.
/// The expected text is PHP 8.5's, which names the path in a "Failed to open stream"
/// origin.
#[test]
fn unreadable_paths_and_argument_order_match_php() {
    let prefix = "hash_ext_unreadable";
    let dir = make_test_dir(prefix);
    let bin = compile(&dir, r####"<?php
mkdir("adir");
file_put_contents("data.txt", "hello");
var_dump(md5_file("adir"));
var_dump(sha1_file("adir"));
var_dump(hash_file("md5", "adir", false, []));
var_dump(@hash_file("md5", "adir"));
var_dump(hash_hmac_file("md5", "adir", "k"));
$c = hash_init("md5");
var_dump(hash_update_file($c, "adir"));
echo hash_final($c), "\n";
var_dump(md5_file("file://" . getcwd() . "/adir"));
echo hash("xxh3", "a", false, ["seed" => "7"]), "\n";
echo hash("xxh128", "a", false, ["seed" => 1.5]), "\n";
echo hash("xxh64", "a", false, ["seed" => "7"]), "\n";
$c = hash_init("xxh3", 0, "", ["seed" => true]);
echo hash_file("xxh128", "data.txt", false, ["seed" => null]), "\n";
$live = hash_init("md5");
$done = hash_init("md5");
hash_final($done);
$file = fopen("data.txt", "rb");
$sc = stream_context_create();
try { hash_update_file($done, "a\0b", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($done, "data.txt", "x"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($done, "data.txt", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($live, "data.txt", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($live, "missing.txt", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($live, "adir", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(hash_update_file($live, "data.txt", $sc));
try { hash_update_stream($done, "x"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_stream($done, $sc); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_stream($live, $sc); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($done, ""); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($live, ""); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo hash_final($live), "\n";
fclose($file);
var_dump(md5_file("file://" . getcwd() . "/data.txt"));
var_dump(sha1_file("FILE://" . getcwd() . "/data.txt"));
var_dump(hash_file("md5", "file://" . getcwd() . "/data.txt", false, []));
var_dump(md5_file("file:///no/such/file"));
var_dump(md5_file("file://localhost" . getcwd() . "/data.txt"));
var_dump(sha1_file("FILE://LOCALHOST" . getcwd() . "/data.txt"));
var_dump(md5_file("file://data.txt"));
var_dump(md5_file("file://"));
var_dump(md5_file("file://localhost"));
$c = hash_init("sha1");
$closed = fopen("data.txt", "rb");
fclose($closed);
try { hash_update_stream($c, $closed); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_update_file($c, "data.txt", $closed); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo hash_final($c), "\n";
try { hash_file("xxh3", "adir", false, ["seed" => 1, "secret" => str_repeat("a", 136)]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_file("xxh3", "data.txt", false, ["seed" => 1, "secret" => str_repeat("a", 136)]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
rmdir("adir");
"####, prefix, &[]);
    let stdout = run_binary_in(&dir, &bin);
    let script = format!(" in {}/{prefix}.php on line ", dir.display());
    let normalized = stdout.replace(&script, " in t11.php on line ");
    assert_eq!(
        normalized,
        r####"
Notice: md5_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 4
string(32) "d41d8cd98f00b204e9800998ecf8427e"

Notice: sha1_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 5
bool(false)

Notice: hash_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 6
bool(false)
bool(false)

Notice: hash_hmac_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 8
bool(false)

Notice: hash_update_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 10
bool(false)
d41d8cd98f00b204e9800998ecf8427e

Notice: md5_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 12
string(32) "d41d8cd98f00b204e9800998ecf8427e"

Deprecated: hash(): Passing a seed of a type other than int is deprecated because it is ignored in t11.php on line 13
e6c632b61e964e1f

Deprecated: hash(): Passing a seed of a type other than int is deprecated because it is ignored in t11.php on line 14
a96faf705af16834e6c632b61e964e1f

Deprecated: hash(): Passing a seed of a type other than int is deprecated because it is the same as setting the seed to 0 in t11.php on line 15
d24ec4f1a98c6e5b

Deprecated: hash_init(): Passing a seed of a type other than int is deprecated because it is ignored in t11.php on line 16

Deprecated: hash_file(): Passing a seed of a type other than int is deprecated because it is ignored in t11.php on line 17
b5e9c1ad071b3e7fc779cfaa5e523818
ValueError: hash_update_file(): Argument #2 ($filename) must not contain any null bytes
TypeError: hash_update_file(): Argument #3 ($stream_context) must be of type resource or null, string given
TypeError: hash_update_file(): Argument #1 ($context) must be a valid, non-finalized HashContext
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource

Notice: hash_update_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 28
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
bool(true)
TypeError: hash_update_stream(): Argument #2 ($stream) must be of type resource, string given
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
TypeError: hash_update_file(): Argument #1 ($context) must be a valid, non-finalized HashContext
ValueError: Path must not be empty
23b431acfeb41e15d466d75de822307c
string(32) "5d41402abc4b2a76b9719d911017c592"
string(40) "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"
string(32) "5d41402abc4b2a76b9719d911017c592"

Warning: md5_file(file:///no/such/file): Failed to open stream: No such file or directory in t11.php on line 40
bool(false)
string(32) "5d41402abc4b2a76b9719d911017c592"
string(40) "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"

Warning: md5_file(): Remote host file access not supported, file://data.txt in t11.php on line 43

Warning: md5_file(file://data.txt): Failed to open stream: no suitable wrapper could be found in t11.php on line 43
bool(false)

Notice: md5_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 44
string(32) "d41d8cd98f00b204e9800998ecf8427e"

Warning: md5_file(): Remote host file access not supported, file://localhost in t11.php on line 45

Warning: md5_file(file://localhost): Failed to open stream: no suitable wrapper could be found in t11.php on line 45
bool(false)
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d

Notice: hash_file(): Read of 8192 bytes failed with errno=21 Is a directory in t11.php on line 52
Error: xxh3: Only one of seed or secret is to be passed for initialization
Error: xxh3: Only one of seed or secret is to be passed for initialization
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The same checks inside `eval()`, with the diagnostics routed through a user error
/// handler so their level and text are compared without a source location, plus what
/// only `eval()` implements itself: the `TypeError` for a non-array `$options` and the
/// two- and three-argument `hash_file()`, which reads like the other file functions.
#[test]
fn eval_unreadable_paths_and_argument_order_match_php() {
    let prefix = "hash_ext_eval_unreadable";
    let dir = make_test_dir(prefix);
    let output = compile_raw(&dir, r####"<?php
set_error_handler(function ($level, $message) { echo "[", $level, "] ", $message, "\n"; return true; });
eval('mkdir("adir");
file_put_contents("data.txt", "hello");
var_dump(md5_file("adir"));
var_dump(sha1_file("adir"));
var_dump(hash_file("md5", "adir", false, []));
var_dump(hash_hmac_file("md5", "adir", "k"));
$c = hash_init("md5");
var_dump(hash_update_file($c, "adir"));
echo hash_final($c), "\\n";
var_dump(md5_file("file://" . getcwd() . "/adir"));
echo hash("xxh3", "a", false, ["seed" => "7"]), "\\n";
echo hash("xxh128", "a", false, ["seed" => 1.5]), "\\n";
echo hash("xxh64", "a", false, ["seed" => "7"]), "\\n";
$c = hash_init("xxh3", 0, "", ["seed" => true]);
echo hash_file("xxh128", "data.txt", false, ["seed" => null]), "\\n";
$live = hash_init("md5");
$done = hash_init("md5");
hash_final($done);
$file = fopen("data.txt", "rb");
$sc = stream_context_create();
try { hash_update_file($done, "a\\0b", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_file($done, "data.txt", "x"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_file($done, "data.txt", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_file($live, "data.txt", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_file($live, "missing.txt", $file); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
var_dump(hash_update_file($live, "data.txt", $sc));
try { hash_update_stream($done, "x"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_stream($done, $sc); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_stream($live, $sc); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_file($done, ""); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_file($live, ""); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
echo hash_final($live), "\\n";
fclose($file);
var_dump(md5_file("file://" . getcwd() . "/data.txt"));
var_dump(sha1_file("FILE://" . getcwd() . "/data.txt"));
var_dump(hash_file("md5", "file://" . getcwd() . "/data.txt", false, []));
var_dump(md5_file("file:///no/such/file"));
var_dump(md5_file("file://localhost" . getcwd() . "/data.txt"));
var_dump(sha1_file("FILE://LOCALHOST" . getcwd() . "/data.txt"));
var_dump(md5_file("file://data.txt"));
var_dump(md5_file("file://"));
var_dump(md5_file("file://localhost"));
$c = hash_init("sha1");
$closed = fopen("data.txt", "rb");
fclose($closed);
try { hash_update_stream($c, $closed); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_update_file($c, "data.txt", $closed); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
echo hash_final($c), "\\n";
try { hash_file("xxh3", "data.txt", false, ["seed" => 1, "secret" => str_repeat("a", 136)]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash("md5", "a", false, "nope"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash("nope", "a", false, null); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_file("md5", "data.txt", false, 5); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
try { hash_init("md5", 0, "", "nope"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
var_dump(hash_file("md5", "adir"));
var_dump(hash_file("md5", "missing.txt"));
var_dump(hash_file("md5", "missing.txt", true));
try { hash_file("md5", "a\\0b"); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\\n"; }
echo hash_file("md5", "data.txt"), " ", bin2hex(hash_file("md5", "file://localhost" . getcwd() . "/data.txt", true)), "\\n";
rmdir("adir");
');
"####, prefix, &[]);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    assert_eq!(
        run_binary_in(&dir, &dir.join(prefix)),
        r####"[8] md5_file(): Read of 8192 bytes failed with errno=21 Is a directory
string(32) "d41d8cd98f00b204e9800998ecf8427e"
[8] sha1_file(): Read of 8192 bytes failed with errno=21 Is a directory
bool(false)
[8] hash_file(): Read of 8192 bytes failed with errno=21 Is a directory
bool(false)
[8] hash_hmac_file(): Read of 8192 bytes failed with errno=21 Is a directory
bool(false)
[8] hash_update_file(): Read of 8192 bytes failed with errno=21 Is a directory
bool(false)
d41d8cd98f00b204e9800998ecf8427e
[8] md5_file(): Read of 8192 bytes failed with errno=21 Is a directory
string(32) "d41d8cd98f00b204e9800998ecf8427e"
[8192] hash(): Passing a seed of a type other than int is deprecated because it is ignored
e6c632b61e964e1f
[8192] hash(): Passing a seed of a type other than int is deprecated because it is ignored
a96faf705af16834e6c632b61e964e1f
[8192] hash(): Passing a seed of a type other than int is deprecated because it is the same as setting the seed to 0
d24ec4f1a98c6e5b
[8192] hash_init(): Passing a seed of a type other than int is deprecated because it is ignored
[8192] hash_file(): Passing a seed of a type other than int is deprecated because it is ignored
b5e9c1ad071b3e7fc779cfaa5e523818
ValueError: hash_update_file(): Argument #2 ($filename) must not contain any null bytes
TypeError: hash_update_file(): Argument #3 ($stream_context) must be of type resource or null, string given
TypeError: hash_update_file(): Argument #1 ($context) must be a valid, non-finalized HashContext
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
bool(true)
TypeError: hash_update_stream(): Argument #2 ($stream) must be of type resource, string given
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
TypeError: hash_update_file(): Argument #1 ($context) must be a valid, non-finalized HashContext
ValueError: Path must not be empty
23b431acfeb41e15d466d75de822307c
string(32) "5d41402abc4b2a76b9719d911017c592"
string(40) "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"
string(32) "5d41402abc4b2a76b9719d911017c592"
[2] md5_file(file:///no/such/file): Failed to open stream: No such file or directory
bool(false)
string(32) "5d41402abc4b2a76b9719d911017c592"
string(40) "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d"
[2] md5_file(): Remote host file access not supported, file://data.txt
[2] md5_file(file://data.txt): Failed to open stream: no suitable wrapper could be found
bool(false)
[8] md5_file(): Read of 8192 bytes failed with errno=21 Is a directory
string(32) "d41d8cd98f00b204e9800998ecf8427e"
[2] md5_file(): Remote host file access not supported, file://localhost
[2] md5_file(file://localhost): Failed to open stream: no suitable wrapper could be found
bool(false)
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d
Error: xxh3: Only one of seed or secret is to be passed for initialization
TypeError: hash(): Argument #4 ($options) must be of type array, string given
TypeError: hash(): Argument #4 ($options) must be of type array, null given
TypeError: hash_file(): Argument #4 ($options) must be of type array, int given
TypeError: hash_init(): Argument #4 ($options) must be of type array, string given
[8] hash_file(): Read of 8192 bytes failed with errno=21 Is a directory
bool(false)
[2] hash_file(missing.txt): Failed to open stream: No such file or directory
bool(false)
[2] hash_file(missing.txt): Failed to open stream: No such file or directory
bool(false)
ValueError: hash_file(): Argument #2 ($filename) must not contain any null bytes
5d41402abc4b2a76b9719d911017c592 5d41402abc4b2a76b9719d911017c592
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `eval()` frees a hash context once it produced its digest. A buffered algorithm keeps
/// its whole input in the context, so 300 rounds over a mebibyte through the one-shot
/// `$options` path and through `hash_final()` would hold some 600 MiB if the contexts
/// were kept; the resident size must stay within 100 MiB of where it started.
///
/// Linux only: the program reads its resident size from `/proc/self/status`.
#[cfg(target_os = "linux")]
#[test]
fn eval_frees_finalized_contexts() {
    let prefix = "hash_ext_eval_frees";
    let dir = make_test_dir(prefix);
    let output = compile_raw(&dir, r####"<?php
function resident_kb(): int {
    $status = fopen("/proc/self/status", "rb");
    $text = fread($status, 8192);
    fclose($status);
    $at = strpos($text, "VmRSS:");
    return (int) trim(substr($text, $at + 6, 16));
}
$data = str_repeat("0123456789abcdef", 65536);
eval('echo hash("crc32b", $data, false, []), "\n";');
$before = resident_kb();
for ($i = 0; $i < 300; $i++) {
    eval('
$one = hash("crc32b", $data, false, []);
$c = hash_init("crc32b");
hash_update($c, $data);
$two = hash_final($c);
');
}
$grown = resident_kb() - $before;
echo $one === $two ? "same" : "differs", "\n";
echo $grown < 102400 ? "bounded" : "grew by " . $grown . " kB", "\n";
"####, prefix, &[]);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    assert_eq!(run_binary_in(&dir, &dir.join(prefix)), "06595696\nsame\nbounded\n");
    let _ = fs::remove_dir_all(&dir);
}

/// A directory the process may not read does not open, in PHP or here: every file
/// function warns "Permission denied" and returns `false`, options that would throw are
/// never looked at, and `hash_update_file()` with a refused `$stream_context` leaves the
/// context empty. The compiled half prints PHP 8.5's diagnostics; the `eval()` half
/// silences them and compares the results.
///
/// Skipped when the process can read the directory anyway (root): the open then
/// succeeds and the readable-directory path, covered elsewhere, applies.
#[cfg(unix)]
#[test]
fn unreadable_directories_fail_to_open_like_php() {
    use std::os::unix::fs::PermissionsExt;
    let prefix = "hash_ext_locked";
    let dir = make_test_dir(prefix);
    let locked = dir.join("locked");
    fs::create_dir(&locked).expect("create the locked directory");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o111)).expect("lock the directory");
    if fs::read_dir(&locked).is_ok() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let output = compile_raw(&dir, r####"<?php
file_put_contents("data.txt", "hello");
var_dump(md5_file("locked"));
var_dump(hash_file("xxh3", "locked", false, ["seed" => 1, "secret" => str_repeat("a", 136)]));
$c = hash_init("md5");
var_dump(hash_update_file($c, "locked"));
$f = fopen("data.txt", "rb");
try { hash_update_file($c, "locked", $f); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
fclose($f);
echo hash_final($c), "\n";
eval('
var_dump(@md5_file("locked"));
var_dump(@hash_file("md5", "locked"));
var_dump(@hash_file("xxh3", "locked", false, ["seed" => 1, "secret" => str_repeat("a", 136)]));
$c = hash_init("md5");
var_dump(@hash_update_file($c, "locked"));
$f = fopen("data.txt", "rb");
try { hash_update_file($c, "locked", $f); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
fclose($f);
echo hash_final($c), "\n";
');
"####, prefix, &[]);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    let stdout = run_binary_in(&dir, &dir.join(prefix));
    let script = format!(" in {}/{prefix}.php on line ", dir.display());
    let normalized = stdout.replace(&script, " in t14.php on line ");
    let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
    assert_eq!(
        normalized,
        r####"
Warning: md5_file(locked): Failed to open stream: Permission denied in t14.php on line 3
bool(false)

Warning: hash_file(locked): Failed to open stream: Permission denied in t14.php on line 4
bool(false)

Warning: hash_update_file(locked): Failed to open stream: Permission denied in t14.php on line 6
bool(false)
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
d41d8cd98f00b204e9800998ecf8427e
bool(false)
bool(false)
bool(false)
bool(false)
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
d41d8cd98f00b204e9800998ecf8427e
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// PHP raises the read notice of a directory with the exception already pending when
/// `hash_update_file()` refused its `$stream_context` or the options of `hash_file()`
/// threw, and it cannot run a user error handler then. Here the handler is likewise not
/// run and the notice is displayed (PHP with a handler installed shows nothing: the
/// accepted difference). An ordinary read notice still reaches the handler afterwards,
/// in compiled code and inside `eval()`.
#[test]
fn notices_of_a_throwing_call_skip_the_user_error_handler() {
    let prefix = "hash_ext_throwing";
    let dir = make_test_dir(prefix);
    let output = compile_raw(&dir, r####"<?php
file_put_contents("data.txt", "hello");
mkdir("adir");
set_error_handler(function ($level, $message) { echo "[handler ", $level, "] ", $message, "\n"; return true; });
$c = hash_init("md5");
$f = fopen("data.txt", "rb");
try { hash_update_file($c, "adir", $f); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_file("xxh3", "adir", false, ["seed" => 1, "secret" => str_repeat("a", 136)]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(md5_file("adir"));
fclose($f);
eval('
$c = hash_init("md5");
$f = fopen("data.txt", "rb");
try { hash_update_file($c, "adir", $f); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { hash_file("xxh3", "adir", false, ["seed" => 1, "secret" => str_repeat("a", 136)]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(md5_file("adir"));
fclose($f);
');
rmdir("adir");
"####, prefix, &[]);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    let stdout = run_binary_in(&dir, &dir.join(prefix));
    let count = |needle: &str| stdout.matches(needle).count();
    assert_eq!(count("[handler 8] hash_"), 0, "a throwing call ran the handler:\n{stdout}");
    assert_eq!(
        count("Notice: hash_update_file(): Read of 8192 bytes failed with errno=21 Is a directory"),
        2,
        "{stdout}"
    );
    assert_eq!(
        count("Notice: hash_file(): Read of 8192 bytes failed with errno=21 Is a directory"),
        2,
        "{stdout}"
    );
    assert_eq!(
        count("TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource\n"),
        2,
        "{stdout}"
    );
    assert_eq!(
        count("Error: xxh3: Only one of seed or secret is to be passed for initialization\n"),
        2,
        "{stdout}"
    );
    assert_eq!(
        count("[handler 8] md5_file(): Read of 8192 bytes failed with errno=21 Is a directory\nstring(32) \"d41d8cd98f00b204e9800998ecf8427e\"\n"),
        2,
        "the handler was not restored:\n{stdout}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A local file that does not open reaches a user error handler once, under the name of
/// the function called: the warning of the `fopen()` the prelude opens it with is an
/// implementation detail the handler never sees. `hash_update_file()` with a refused
/// `$stream_context` reports nothing for the failed open, displayed or handled, and
/// leaves the context empty. The origins carry the path because the default profile is
/// PHP 8.5; everything else is PHP 8.6's output.
#[test]
fn failed_opens_reach_the_user_error_handler_once() {
    assert_program_output(
        "hash_ext_open_handler",
        r####"<?php
file_put_contents("data.txt", "hello");
set_error_handler(function ($level, $message) { echo "[handler ", $level, "] ", $message, "\n"; return true; });
var_dump(md5_file("missing.txt"));
var_dump(sha1_file("missing.txt"));
var_dump(hash_hmac_file("md5", "missing.txt", "k"));
var_dump(hash_file("xxh32", "missing.txt", false, ["seed" => 1]));
$c = hash_init("md5");
var_dump(hash_update_file($c, "missing.txt"));
$f = fopen("data.txt", "rb");
try { hash_update_file($c, "missing.txt", $f); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
fclose($f);
echo hash_final($c), "\n";
"####,
        r####"[handler 2] md5_file(missing.txt): Failed to open stream: No such file or directory
bool(false)
[handler 2] sha1_file(missing.txt): Failed to open stream: No such file or directory
bool(false)
[handler 2] hash_hmac_file(missing.txt): Failed to open stream: No such file or directory
bool(false)
[handler 2] hash_file(missing.txt): Failed to open stream: No such file or directory
bool(false)
[handler 2] hash_update_file(missing.txt): Failed to open stream: No such file or directory
bool(false)
TypeError: hash_update_file(): supplied resource is not a valid Stream-Context resource
d41d8cd98f00b204e9800998ecf8427e
"####,
    );
}

/// `hash_update_stream()` reads a userspace-wrapper stream through its `stream_read()`,
/// asking for 8192 bytes at a time (a wrapper that returns exactly what it was asked for
/// yields 8192 bytes, or `$length` of them), reads nothing from a directory handle, which
/// PHP treats as an open stream whose read fails, and refuses a closed one. The compiled
/// half and the `eval()` half print the same lines, which are PHP's.
#[test]
fn hash_update_stream_reads_userspace_wrappers_and_directories() {
    let prefix = "hash_ext_stream_wrapper";
    let dir = make_test_dir(prefix);
    let output = compile_raw(&dir, r####"<?php
class FixedWrapper {
    public $context;
    private int $left = 0;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool { $this->left = substr($path, -4) === "full" ? -1 : 1; return true; }
    public function stream_read(int $count): string {
        if ($this->left === 0) { return ""; }
        if ($this->left === -1) { $this->left = 0; return str_repeat("a", $count); }
        $this->left = 0;
        return "hello";
    }
    public function stream_eof(): bool { return $this->left === 0; }
}
stream_wrapper_register("fixed", "FixedWrapper");
$c = hash_init("md5");
$s = fopen("fixed://short", "r");
var_dump(hash_update_stream($c, $s));
echo hash_final($c), "\n";
$c = hash_init("md5");
$s = fopen("fixed://full", "r");
var_dump(hash_update_stream($c, $s));
echo hash_final($c), "\n";
$c = hash_init("md5");
$s = fopen("fixed://full", "r");
var_dump(hash_update_stream($c, $s, 10));
echo hash_final($c), "\n";
$c = hash_init("md5");
$d = opendir(".");
try { var_dump(hash_update_stream($c, $d)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo hash_final($c), "\n";
closedir($d);
$c = hash_init("md5");
try { var_dump(hash_update_stream($c, $d)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
eval('class EvalFixedWrapper {
    public $context;
    private int $left = 0;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool { $this->left = substr($path, -4) === "full" ? -1 : 1; return true; }
    public function stream_read(int $count): string {
        if ($this->left === 0) { return ""; }
        if ($this->left === -1) { $this->left = 0; return str_repeat("a", $count); }
        $this->left = 0;
        return "hello";
    }
    public function stream_eof(): bool { return $this->left === 0; }
}
stream_wrapper_register("efixed", "EvalFixedWrapper");
$ev_c = hash_init("md5");
$ev_s = fopen("efixed://short", "r");
var_dump(hash_update_stream($ev_c, $ev_s));
echo hash_final($ev_c), "\\n";
$ev_c = hash_init("md5");
$ev_s = fopen("efixed://full", "r");
var_dump(hash_update_stream($ev_c, $ev_s));
echo hash_final($ev_c), "\\n";
$ev_c = hash_init("md5");
$ev_s = fopen("efixed://full", "r");
var_dump(hash_update_stream($ev_c, $ev_s, 10));
echo hash_final($ev_c), "\\n";
$ev_c = hash_init("md5");
$ev_d = opendir(".");
try { var_dump(hash_update_stream($ev_c, $ev_d)); } catch (Throwable $ev_e) { echo get_class($ev_e), ": ", $ev_e->getMessage(), "\\n"; }
echo hash_final($ev_c), "\\n";
closedir($ev_d);
$ev_c = hash_init("md5");
try { var_dump(hash_update_stream($ev_c, $ev_d)); } catch (Throwable $ev_e) { echo get_class($ev_e), ": ", $ev_e->getMessage(), "\\n"; }
');
"####, prefix, &[]);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    let stdout = run_binary_in(&dir, &dir.join(prefix));
    assert_eq!(
        stdout,
        r####"int(5)
5d41402abc4b2a76b9719d911017c592
int(8192)
221994040b14294bdf7fbc128e66633c
int(10)
e09c80c42fda55f9d992e59ca6b3307d
int(0)
d41d8cd98f00b204e9800998ecf8427e
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
int(5)
5d41402abc4b2a76b9719d911017c592
int(8192)
221994040b14294bdf7fbc128e66633c
int(10)
e09c80c42fda55f9d992e59ca6b3307d
int(0)
d41d8cd98f00b204e9800998ecf8427e
TypeError: hash_update_stream(): Argument #2 ($stream) must be an open stream resource
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `hash()` and `hash_file()` called with a spread, whose length is only known at run
/// time: two or three values behave like the plain call (a spread of strings used to be
/// refused at compile time once it was routed to the options helper), four reach
/// `$options`, and one, none or five raise PHP's `ArgumentCountError` under the public
/// name. `$binary` and `$options` of the wrong type are PHP's `TypeError`. The `eval()`
/// half repeats the calls and adds `hash_pbkdf2()`, whose `$options` must be an array
/// even though it is ignored. Output identical to the PHP 8.6 CLI.
#[test]
fn spread_calls_and_argument_counts_match_php() {
    let prefix = "hash_ext_spread";
    let dir = make_test_dir(prefix);
    let output = compile_raw(&dir, r####"<?php
file_put_contents("data.txt", "hello");
function args(): array { return ["md5", "x"]; }
$pair = ["md5", "x"];
try { var_dump(hash(...["md5", "x", false, [], 1])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...[])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", "x", false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", "x"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...args())); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...$pair)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash("xxh32", ...["hello", false, ["seed" => 42]])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["algo" => "md5", "data" => "x"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(bin2hex(hash(...["md5", "x", 1, []]))); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", "x", [], []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", "x", false, "x"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file(...["md5", "data.txt", false, [], 1])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file(...["md5"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file(...["md5", "data.txt"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file(...["md5", "data.txt", false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file(...["md5", "data.txt", false, 5])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
eval('function eargs(): array { return ["md5", "x"]; }
$epair = ["md5", "x"];
try { var_dump(hash(...["md5", "x", false, [], 1])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...["md5"])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...[])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...["md5", "x", false, []])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...["md5", "x"])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...eargs())); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...$epair)); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash("xxh32", ...["hello", false, ["seed" => 42]])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...["algo" => "md5", "data" => "x"])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(bin2hex(hash(...["md5", "x", 1, []]))); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash(...["md5", "x", false, "x"])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_file(...["md5", "data.txt", false, [], 1])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_file(...["md5"])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_file(...["md5", "data.txt"])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_file(...["md5", "data.txt", false, []])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_file(...["md5", "data.txt", false, 5])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_pbkdf2("sha1", "p", "s", 1, 0, false, "x")); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_pbkdf2("crc32", "p", "s", 1, 0, false, "x")); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
try { var_dump(hash_pbkdf2("sha1", "p", "s", 1, 0, false, ["seed" => 1])); } catch (Throwable $ee) { echo get_class($ee), ": ", $ee->getMessage(), "\\n"; }
');
"####, prefix, &[]);
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    let stdout = run_binary_in(&dir, &dir.join(prefix));
    assert_eq!(
        stdout,
        r####"ArgumentCountError: hash() expects at most 4 arguments, 5 given
ArgumentCountError: hash() expects at least 2 arguments, 1 given
ArgumentCountError: hash() expects at least 2 arguments, 0 given
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(8) "4d02c966"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
TypeError: hash(): Argument #3 ($binary) must be of type bool, array given
TypeError: hash(): Argument #4 ($options) must be of type array, string given
ArgumentCountError: hash_file() expects at most 4 arguments, 5 given
ArgumentCountError: hash_file() expects at least 2 arguments, 1 given
string(32) "5d41402abc4b2a76b9719d911017c592"
string(32) "5d41402abc4b2a76b9719d911017c592"
TypeError: hash_file(): Argument #4 ($options) must be of type array, int given
ArgumentCountError: hash() expects at most 4 arguments, 5 given
ArgumentCountError: hash() expects at least 2 arguments, 1 given
ArgumentCountError: hash() expects at least 2 arguments, 0 given
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(8) "4d02c966"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "9dd4e461268c8034f5c8564e155c67a6"
TypeError: hash(): Argument #4 ($options) must be of type array, string given
ArgumentCountError: hash_file() expects at most 4 arguments, 5 given
ArgumentCountError: hash_file() expects at least 2 arguments, 1 given
string(32) "5d41402abc4b2a76b9719d911017c592"
string(32) "5d41402abc4b2a76b9719d911017c592"
TypeError: hash_file(): Argument #4 ($options) must be of type array, int given
TypeError: hash_pbkdf2(): Argument #7 ($options) must be of type array, string given
TypeError: hash_pbkdf2(): Argument #7 ($options) must be of type array, string given
string(40) "843c87e7eda3ee2f64a61c8d1f997842651ddad0"
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The options helpers bind their arguments the way PHP's argument parser does: a named
/// or string-keyed argument for a later parameter does not hide a required one that was
/// left out (`Argument #2 ($data) not passed`, where the helper used to hash its default
/// empty string), an explicit empty string still hashes, and a value of another type for
/// `$algo`, `$data` or `$filename` is coerced, deprecated (null) or refused with PHP's
/// `TypeError` under the public name. Output identical to the PHP 8.6 CLI.
#[test]
fn options_calls_report_missing_and_mistyped_arguments_like_php() {
    let prefix = "hash_ext_binding";
    let dir = make_test_dir(prefix);
    let bin = compile(&dir, r####"<?php
try { var_dump(hash("md5", options: [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(algo: "md5", options: [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["algo" => "md5", "options" => []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(bin2hex(hash(...["algo" => "md5", "binary" => true]))); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(options: [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["options" => []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(data: "x", options: [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file("md5", options: [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash("md5", "x", options: [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash("md5", "", false, [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", new stdClass, false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...[[], "x", false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", 12, false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", 1.5, false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", true, false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...["md5", null, false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(...[null, "x", false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
class S { public function __toString(): string { return "x"; } }
try { var_dump(hash(...["md5", new S, false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash(new stdClass, options: [])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file(...["md5", [], false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { var_dump(hash_file(...["md5", null, false, []])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"####, prefix, &[]);
    let stdout = run_binary_in(&dir, &bin);
    let script = format!(" in {}/{prefix}.php on line ", dir.display());
    let normalized = stdout.replace(&script, " in z1.php on line ");
    assert_eq!(
        normalized,
        r####"ArgumentCountError: hash(): Argument #2 ($data) not passed
ArgumentCountError: hash(): Argument #2 ($data) not passed
ArgumentCountError: hash(): Argument #2 ($data) not passed
ArgumentCountError: hash(): Argument #2 ($data) not passed
ArgumentCountError: hash(): Argument #1 ($algo) not passed
ArgumentCountError: hash(): Argument #1 ($algo) not passed
ArgumentCountError: hash(): Argument #1 ($algo) not passed
ArgumentCountError: hash_file(): Argument #2 ($filename) not passed
string(32) "9dd4e461268c8034f5c8564e155c67a6"
string(32) "d41d8cd98f00b204e9800998ecf8427e"
TypeError: hash(): Argument #2 ($data) must be of type string, stdClass given
TypeError: hash(): Argument #1 ($algo) must be of type string, array given
string(32) "c20ad4d76fe97759aa27a0c99bff6710"
string(32) "6008647277c4454cecd97d33c069f0ca"
string(32) "c4ca4238a0b923820dcc509a6f75849b"

Deprecated: hash(): Passing null to parameter #2 ($data) of type string is deprecated in z1.php on line 17
string(32) "d41d8cd98f00b204e9800998ecf8427e"

Deprecated: hash(): Passing null to parameter #1 ($algo) of type string is deprecated in z1.php on line 18
ValueError: hash(): Argument #1 ($algo) must be a valid hashing algorithm
string(32) "9dd4e461268c8034f5c8564e155c67a6"
ArgumentCountError: hash(): Argument #2 ($data) not passed
TypeError: hash_file(): Argument #2 ($filename) must be of type string, array given

Deprecated: hash_file(): Passing null to parameter #2 ($filename) of type string is deprecated in z1.php on line 23
ValueError: Path must not be empty
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}

/// `hash()` and `hash_file()` stay usable as callables: a callable wrapper holds one
/// operand per parameter the native routine lowers (`$algo`, `$data`, `$binary`), so
/// declaring PHP's fourth parameter in the contract must not hand the backend an operand
/// it has no lowering for. Covers a callable string, a first-class callable (stored,
/// passed and invoked), `call_user_func()` and `call_user_func_array()`, next to a
/// direct call with `$options`. Output identical to the PHP 8.6 CLI.
#[test]
fn hash_and_hash_file_stay_callable() {
    assert_program_output(
        "hash_ext_callables",
        r####"<?php
file_put_contents("data.txt", "hello");
function apply(callable $f, string $algo, string $data): string { return $f($algo, $data); }
echo apply("hash", "md5", "x"), "\n";
echo apply(hash(...), "sha1", "x"), "\n";
$g = hash(...);
echo $g("md5", "x"), "\n";
echo bin2hex($g("crc32b", "x", true)), "\n";
$h = hash_file(...);
echo $h("md5", "data.txt"), "\n";
echo bin2hex($h("crc32b", "data.txt", true)), "\n";
$f = "hash";
echo $f("xxh32", "hello"), "\n";
$k = "hash_file";
echo $k("sha1", "data.txt"), "\n";
echo call_user_func("hash", "md5", "x"), "\n";
echo call_user_func_array("hash", ["md5", "x", false]), "\n";
echo call_user_func("hash_file", "md5", "data.txt"), "\n";
echo hash("xxh32", "hello", false, ["seed" => 42]), "\n";
"####,
        r####"9dd4e461268c8034f5c8564e155c67a6
11f6ad8ec52a2984abaafd7c3b516503785c2072
9dd4e461268c8034f5c8564e155c67a6
8cdc1683
5d41402abc4b2a76b9719d911017c592
3610a686
fb0077f9
aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d
9dd4e461268c8034f5c8564e155c67a6
9dd4e461268c8034f5c8564e155c67a6
5d41402abc4b2a76b9719d911017c592
4d02c966
"####,
    );
}

/// `$options` through a callable is refused at compile time, with a diagnostic that
/// names the public function (PHP accepts the call; docs/php/strings.md states the
/// limit). The native routine takes three arguments and only a direct call is sent to
/// the options helper.
#[test]
fn options_through_a_callable_are_refused_at_compile_time() {
    let cases = [
        (
            r#"<?php var_dump(call_user_func("hash", "xxh32", "hello", false, ["seed" => 42]));"#,
            "hash() takes 2 to 4 arguments (2 or 3 when called through a callable)",
        ),
        (
            r#"<?php var_dump(call_user_func_array("hash", ["xxh32", "hello", false, ["seed" => 42]]));"#,
            "hash() takes 2 to 4 arguments (2 or 3 when called through a callable)",
        ),
        (
            r#"<?php $g = hash(...); var_dump($g("xxh32", "hello", false, ["seed" => 42]));"#,
            "callable $g expects 2 to 3 arguments, got 4",
        ),
        (
            r#"<?php var_dump(call_user_func("hash_file", "md5", "data.txt", false, []));"#,
            "hash_file() takes 2 to 4 arguments (2 or 3 when called through a callable)",
        ),
        (
            r#"<?php $g = hash_file(...); var_dump($g("md5", "data.txt", false, []));"#,
            "callable $g expects 2 to 3 arguments, got 4",
        ),
    ];
    for (index, (source, expected)) in cases.iter().enumerate() {
        let prefix = format!("hash_ext_callable_options_{index}");
        let dir = make_test_dir(&prefix);
        let output = compile_raw(&dir, source, &prefix, &[]);
        let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
        assert!(!output.status.success(), "{source} compiled");
        assert!(
            diagnostics.contains(expected),
            "{source}: expected `{expected}`, got:\n{diagnostics}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

/// Two call shapes that never mention `$options` in a way the call-site test sees.
///
/// A named call (`hash(algo: ..., data: ...)`, `hash("md5", "x", binary: true)`) stays on
/// the native routine, and a named call fills every parameter of the signature it is
/// planned against: declaring `$options` in the contract made it lower four operands.
/// It is planned against the three the enforced arity accepts, which also repairs
/// `str_replace(search: ..., replace: ..., subject: ...)`, whose `$count` is capped the
/// same way. An aliased import (`use function hash as h;`) hides the name, so the
/// prelude is injected for the import and `h(..., $options)` reaches the options helper.
/// Output identical to the PHP 8.6 CLI.
#[test]
fn named_calls_and_aliased_imports_match_php() {
    assert_program_output(
        "hash_ext_named_alias",
        r####"<?php
namespace App;

use function hash as h;
use function hash_file as hf;

file_put_contents("data.txt", "hello");
echo hash(algo: "md5", data: "x"), "\n";
echo hash("md5", data: "x"), "\n";
echo hash(data: "x", algo: "md5"), "\n";
echo bin2hex(hash("md5", "x", binary: true)), "\n";
echo bin2hex(hash(binary: true, data: "x", algo: "crc32b")), "\n";
echo hash_file(algo: "md5", filename: "data.txt"), "\n";
echo bin2hex(hash_file("crc32b", "data.txt", binary: true)), "\n";
echo h("md5", "x"), "\n";
echo h("xxh32", "hello", false, ["seed" => 42]), "\n";
echo h("xxh32", "hello", options: ["seed" => 42]), "\n";
echo h(algo: "sha1", data: "x"), "\n";
echo hf("md5", "data.txt"), "\n";
echo hf("xxh32", "data.txt", false, ["seed" => 42]), "\n";
echo hf("xxh32", "data.txt", options: ["seed" => 42]), "\n";
echo \str_replace(search: "a", replace: "b", subject: "abc"), "\n";
echo \str_pad(string: "a", length: 3, pad_type: STR_PAD_LEFT), "|\n";
"####,
        r####"9dd4e461268c8034f5c8564e155c67a6
9dd4e461268c8034f5c8564e155c67a6
9dd4e461268c8034f5c8564e155c67a6
9dd4e461268c8034f5c8564e155c67a6
8cdc1683
5d41402abc4b2a76b9719d911017c592
3610a686
9dd4e461268c8034f5c8564e155c67a6
4d02c966
4d02c966
11f6ad8ec52a2984abaafd7c3b516503785c2072
5d41402abc4b2a76b9719d911017c592
4d02c966
4d02c966
bbc
  a|
"####,
    );
}

/// `file://` with nothing after the scheme is the filesystem root, the directory PHP's
/// `fopen("file://")` opens, not the working directory. The two only differ when the
/// working directory cannot be read, so the program runs from a directory without read
/// permission: the root still opens and reads as a directory (a notice, then the digest
/// of nothing from `md5_file()` and `false` from `hash_file()`), where the working
/// directory would have failed to open. Compiled and `eval()` halves, output identical
/// to the PHP 8.6 CLI; skipped when the process can read the directory anyway (root).
#[cfg(unix)]
#[test]
fn an_empty_file_url_is_the_filesystem_root() {
    use std::os::unix::fs::PermissionsExt;
    let prefix = "hash_ext_file_root";
    let dir = make_test_dir(prefix);
    let locked = dir.join("locked");
    fs::create_dir(&locked).expect("create the locked directory");
    // `compile_raw`, as every program with an `eval()`: the compiler notes the optional
    // regex support the interpreter was built without.
    let output = compile_raw(
        &dir,
        r####"<?php
var_dump(md5_file("file://"));
var_dump(hash_file("md5", "file://", false, []));
eval('var_dump(@md5_file("file://"));');
"####,
        prefix,
        &[],
    );
    let diagnostics = elephc_diagnostics(&String::from_utf8_lossy(&output.stderr));
    assert!(output.status.success(), "elephc compile failed:\n{diagnostics}");
    let bin = dir.join(prefix);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o111)).expect("lock the directory");
    if fs::read_dir(&locked).is_ok() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }
    let output = Command::new(&bin)
        .current_dir(&locked)
        .output()
        .expect("failed to run compiled binary");
    let _ = fs::set_permissions(&locked, fs::Permissions::from_mode(0o755));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let script = format!(" in {}/{prefix}.php on line ", dir.display());
    assert_eq!(
        stdout.replace(&script, " in root.php on line "),
        r####"
Notice: md5_file(): Read of 8192 bytes failed with errno=21 Is a directory in root.php on line 2
string(32) "d41d8cd98f00b204e9800998ecf8427e"

Notice: hash_file(): Read of 8192 bytes failed with errno=21 Is a directory in root.php on line 3
bool(false)
string(32) "d41d8cd98f00b204e9800998ecf8427e"
"####,
    );
    let _ = fs::remove_dir_all(&dir);
}
