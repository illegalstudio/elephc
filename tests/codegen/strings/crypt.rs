//! Purpose:
//! End-to-end tests for ext/standard's `crypt()` and the `CRYPT_*` constants against PHP 8.5.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/strings.rs`.
//!
//! Key details:
//! - `crypt()` runs php-src's own hashes in the crypto bridge, never the platform's `crypt()`,
//!   so every target must print the same hashes PHP does. The bridge's unit tests cover the
//!   edge cases of each family; these fixtures cover the call paths.
//! - Costs and round counts stay small so the fixtures run quickly.

use crate::support::*;

/// Each hash family answers as PHP 8.5, as do the failure strings, NUL truncation and the
/// constants, through a namespaced and an upper-case call.
#[test]
fn test_crypt_matches_php_for_every_hash_family() {
    let out = compile_and_run(r#"<?php
namespace App;
echo crypt("rasmuslerdorf", "rl"), "\n";
echo \CRYPT("rasmuslerdorf", "_J9..rasm"), "\n";
echo crypt(str_repeat("abcdefghij", 13), "_J9..rasm"), "\n";
echo crypt("rasmuslerdorf", '$1$rasmuslerdorf$'), "\n";
echo crypt("p\xe4ss\xffw\x80rd", '$2a$05$usesomesillystringforsalt$'), "\n";
echo crypt("p\xe4ss\xffw\x80rd", '$2x$05$usesomesillystringforsalt$'), "\n";
echo crypt("password", '$2y$04$usesomesillystringforsale'), "\n";
echo crypt("rasmuslerdorf", '$5$rounds=5000$usesomesillystringforsalt$'), "\n";
echo crypt("rasmuslerdorf", '$6$rounds=1000$salt$'), "\n";
echo crypt("rasmuslerdorf", '$5$rounds=999$salt$'), " ", crypt("password", "*0"), " ", crypt("password", "*1"), " ",
    crypt("password", '$2y$03$usesomesillystringforsalt$'), " ", crypt("password", "a"), " ", crypt("password", '$3$abc'), "\n";
echo crypt("ab\0cd", "xy") === crypt("ab", "xy") ? "nul" : "no", "\n";
echo CRYPT_SALT_LENGTH, " ", CRYPT_STD_DES + CRYPT_EXT_DES + CRYPT_MD5 + CRYPT_BLOWFISH + CRYPT_SHA256 + CRYPT_SHA512, "\n";
"#);
    assert_eq!(
        out,
        "rl.3StKT.4T8M\n\
_J9..rasmBYk8r9AiWNc\n\
_J9..rasmSARurcrZ4FM\n\
$1$rasmusle$rISCgZzpwk3UhDidwXvin0\n\
$2a$05$usesomesillystringforelaTxpyvPiPTPZJwZZbvQHjhLZJMe/o.\n\
$2x$05$usesomesillystringforea7Pxc.6UYDOQ/gpdmKTTO9LCNRAsKaW\n\
$2y$04$usesomesillystringfore7hnbRJHxXVLeakoG8K30oukPsA.ztMG\n\
$5$rounds=5000$usesomesillystri$KqJWpanXZHKq2BOB43TSaYhEWsQ1Lr5QNyPCDH/Tp.6\n\
$6$rounds=1000$salt$3NI7zOKTbg.xiwC6wXiTbgdAyro6QfyB/4NFdQMCKmrObvKRclutnRHjtTWnvmQM66/B8x9RivvtIEU0KMFsF/\n\
*0 *1 *0 *0 *0 *0\n\
nul\n\
123 6\n"
    );
}

/// `crypt()` verifies its own hashes, is reachable through `call_user_func()`, a first-class
/// callable, a run-time name and `eval()`, and binds scalars by PHP's weak `string` rules.
#[test]
fn test_crypt_calls_like_php() {
    let out = compile_and_run(r#"<?php
$hash = crypt("secret", '$2y$05$abcdefghijklmnopqrstuv');
var_dump(hash_equals($hash, crypt("secret", $hash)), hash_equals($hash, crypt("wrong", $hash)));
echo call_user_func('crypt', "x", "ab"), "\n";
$f = crypt(...);
echo $f("x", '$1$ab$'), "\n";
$name = $argc > 5 ? 'strlen' : 'crypt';
echo $name("x", '$5$ab$'), "\n";
echo crypt(12345, 99), " ", crypt(true, "ab"), " ", crypt(1.5, "ab"), "\n";
echo eval('return crypt("rasmuslerdorf", "rl") . " " . CRYPT_SALT_LENGTH;'), "\n";
"#);
    assert_eq!(
        out,
        "bool(true)\n\
bool(false)\n\
abiQ6Ep3EYTHc\n\
$1$ab$e2KlfqG5YBMTjSz7XF.Eu1\n\
$5$ab$5ydlOaPxAq0VpamGFK.BZgHF7HlR0erJsH.F7VB19f0\n\
99yhDEfSpK0CY abGQP10890Qs2 abmDhSzqI9OKQ\n\
rl.3StKT.4T8M 123\n"
    );
}

/// A program that links Magician for `eval()` resolves the crypto bridge through it: a call by
/// run-time name must hash like PHP rather than answer the unlinked-bridge failure string.
#[test]
fn test_crypt_by_name_hashes_beside_eval() {
    let out = compile_and_run(r#"<?php
eval('class ElephcCryptEvalProbe {}');
$name = $argc > 0 ? "crypt" : "strlen";
echo $name("rasmuslerdorf", "rl"), "\n";
"#);
    assert_eq!(out, "rl.3StKT.4T8M\n");
}

/// A program that never names `crypt()` still links without the crypto bridge when it lowers
/// an open-name callable selector, as `ini_set()` does to validate `assert.callback`: the
/// selector's `crypt` wrapper must not name the bridge's entry point.
#[test]
fn test_crypt_wrapper_links_without_the_crypto_bridge() {
    let out = compile_and_run(r##"<?php
var_dump(ini_set("highlight.string", "#123456"));
echo ini_get("highlight.string"), "\n";
"##);
    assert_eq!(out, "string(7) \"#DD0000\"\n#123456\n");
}

/// Hashing in a loop, results kept and dropped, leaves a balanced heap.
#[test]
fn test_crypt_leaves_a_clean_heap() {
    let out = compile_and_run_with_gc_stats(r#"<?php
for ($i = 0; $i < 32; $i++) {
    $hash = crypt("p$i", '$1$salt$');
    $again = crypt($hash, "ab");
}
echo strlen($hash), " ", strlen($again);
"#);
    assert!(out.success, "program failed: {}", out.stderr);
    let (allocs, frees) = parse_gc_stats(&out.stderr);
    assert_eq!(allocs, frees, "expected clean heap, got: {}", out.stderr);
    assert_eq!(out.stdout, "30 13");
}
