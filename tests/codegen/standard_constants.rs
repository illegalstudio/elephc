//! Purpose:
//! End-to-end test for the platform-independent `ext/standard` constants added with the
//! standard-extension work (`ASSERT_*`, `CONNECTION_*`, `CREDITS_*`, `DNS_*`, `EXTR_*`,
//! `INFO_*`, `INI_*`, `LOG_*`, `STREAM_CRYPTO_*` and a few single names).
//!
//! Called from:
//! - `cargo test --test codegen_tests_data standard_constants` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from the PHP 8.5.10 reference binary.

use crate::support::*;

/// Verifies every added constant against PHP's value, in compiled code and inside `eval()`,
/// and that `GLOB_AVAILABLE_FLAGS` is the union of the `GLOB_*` flags elephc defines.
#[test]
fn test_standard_value_constants_match_php() {
    let out = compile_and_run(
        r#"<?php
echo ASSERT_ACTIVE, " ", ASSERT_BAIL, " ", ASSERT_CALLBACK, " ", ASSERT_EXCEPTION, " ", ASSERT_WARNING, " ", CONNECTION_ABORTED, "\n";
echo CONNECTION_NORMAL, " ", CONNECTION_TIMEOUT, " ", CREDITS_ALL, " ", CREDITS_DOCS, " ", CREDITS_FULLPAGE, " ", CREDITS_GENERAL, "\n";
echo CREDITS_GROUP, " ", CREDITS_MODULES, " ", CREDITS_QA, " ", CREDITS_SAPI, " ", DNS_A, " ", DNS_A6, "\n";
echo DNS_AAAA, " ", DNS_ALL, " ", DNS_ANY, " ", DNS_CAA, " ", DNS_CNAME, " ", DNS_HINFO, "\n";
echo DNS_MX, " ", DNS_NAPTR, " ", DNS_NS, " ", DNS_PTR, " ", DNS_SOA, " ", DNS_SRV, "\n";
echo DNS_TXT, " ", ENT_DISALLOWED, " ", EXTR_IF_EXISTS, " ", EXTR_OVERWRITE, " ", EXTR_PREFIX_ALL, " ", EXTR_PREFIX_IF_EXISTS, "\n";
echo EXTR_PREFIX_INVALID, " ", EXTR_PREFIX_SAME, " ", EXTR_REFS, " ", EXTR_SKIP, " ", FILE_BINARY, " ", FILE_TEXT, "\n";
echo GLOB_AVAILABLE_FLAGS, " ", HTML_ENTITIES, " ", HTML_SPECIALCHARS, " ", IMAGETYPE_HEIF, " ", IMAGETYPE_JPEG2000, " ", IMAGETYPE_SVG, "\n";
echo INFO_ALL, " ", INFO_CONFIGURATION, " ", INFO_CREDITS, " ", INFO_ENVIRONMENT, " ", INFO_GENERAL, " ", INFO_LICENSE, "\n";
echo INFO_MODULES, " ", INFO_VARIABLES, " ", INI_ALL, " ", INI_PERDIR, " ", INI_SCANNER_NORMAL, " ", INI_SCANNER_RAW, "\n";
echo INI_SCANNER_TYPED, " ", INI_SYSTEM, " ", INI_USER, " ", LOG_ALERT, " ", LOG_AUTH, " ", LOG_AUTHPRIV, "\n";
echo LOG_CONS, " ", LOG_CRIT, " ", LOG_CRON, " ", LOG_DAEMON, " ", LOG_DEBUG, " ", LOG_EMERG, "\n";
echo LOG_ERR, " ", LOG_INFO, " ", LOG_KERN, " ", LOG_LOCAL0, " ", LOG_LOCAL1, " ", LOG_LOCAL2, "\n";
echo LOG_LOCAL3, " ", LOG_LOCAL4, " ", LOG_LOCAL5, " ", LOG_LOCAL6, " ", LOG_LOCAL7, " ", LOG_LPR, "\n";
echo LOG_MAIL, " ", LOG_NDELAY, " ", LOG_NEWS, " ", LOG_NOTICE, " ", LOG_NOWAIT, " ", LOG_ODELAY, "\n";
echo LOG_PERROR, " ", LOG_PID, " ", LOG_SYSLOG, " ", LOG_USER, " ", LOG_UUCP, " ", LOG_WARNING, "\n";
echo PATH_SEPARATOR, " ", PHP_QUERY_RFC1738, " ", PHP_QUERY_RFC3986, " ", SCANDIR_SORT_ASCENDING, " ", SCANDIR_SORT_DESCENDING, " ", SCANDIR_SORT_NONE, "\n";
echo STREAM_CRYPTO_METHOD_SSLv23_CLIENT, " ", STREAM_CRYPTO_METHOD_SSLv23_SERVER, " ", STREAM_CRYPTO_METHOD_SSLv2_CLIENT, " ", STREAM_CRYPTO_METHOD_SSLv2_SERVER, " ", STREAM_CRYPTO_METHOD_SSLv3_CLIENT, " ", STREAM_CRYPTO_METHOD_SSLv3_SERVER, "\n";
echo STREAM_CRYPTO_METHOD_TLSv1_0_CLIENT, " ", STREAM_CRYPTO_METHOD_TLSv1_0_SERVER, " ", STREAM_CRYPTO_METHOD_TLSv1_1_CLIENT, " ", STREAM_CRYPTO_METHOD_TLSv1_1_SERVER, " ", STREAM_CRYPTO_METHOD_TLSv1_2_CLIENT, " ", STREAM_CRYPTO_METHOD_TLSv1_2_SERVER, "\n";
echo STREAM_CRYPTO_METHOD_TLSv1_3_CLIENT, " ", STREAM_CRYPTO_METHOD_TLSv1_3_SERVER, " ", STREAM_CRYPTO_PROTO_SSLv3, " ", STREAM_CRYPTO_PROTO_TLSv1_0, " ", STREAM_CRYPTO_PROTO_TLSv1_1, " ", STREAM_CRYPTO_PROTO_TLSv1_2, "\n";
echo STREAM_CRYPTO_PROTO_TLSv1_3, "\n";
var_dump(defined('LOG_PID'), constant('INI_ALL'), GLOB_AVAILABLE_FLAGS === (GLOB_BRACE | GLOB_MARK | GLOB_NOSORT | GLOB_NOCHECK | GLOB_NOESCAPE | GLOB_ERR | GLOB_ONLYDIR));
var_dump(eval('return [LOG_PERROR, DNS_ALL, STREAM_CRYPTO_METHOD_TLSv1_3_CLIENT, PATH_SEPARATOR, EXTR_REFS];'));
"#,
    );
    assert_eq!(
        out,
        "1 3 2 5 4 1\n0 2 4294967295 16 32 2\n1 8 64 4 1 16777216\n134217728 251721779 268435456 8192 16 4096\n16384 67108864 2 2048 32 33554432\n32768 128 6 0 3 5\n4 2 256 1 0 0\n1073746108 1 0 20 9 21\n4294967295 4 2 16 1 64\n8 32 7 2 0 1\n2 4 1 1 32 80\n2 2 72 24 7 0\n3 6 0 128 136 144\n152 160 168 176 184 48\n16 8 56 5 16 4\n32 1 40 8 64 4\n: 1 2 0 1 2\n57 120 3 2 5 4\n9 8 17 16 33 32\n65 64 4 8 16 32\n64\nbool(true)\nint(7)\nbool(true)\narray(5) {\n  [0]=>\n  int(32)\n  [1]=>\n  int(251721779)\n  [2]=>\n  int(65)\n  [3]=>\n  string(1) \":\"\n  [4]=>\n  int(256)\n}\n"
    );
}

/// Verifies the two `ext/standard` constants whose value comes from the target's C headers,
/// in compiled code and inside `eval()`.
#[test]
fn test_standard_target_dependent_constants() {
    let out = compile_and_run(
        r#"<?php
echo CHAR_MAX, " ", STREAM_PF_INET6, " ", eval('return CHAR_MAX . " " . STREAM_PF_INET6;'), "\n";
"#,
    );
    let char_max = if cfg!(all(target_os = "linux", target_arch = "aarch64")) { 255 } else { 127 };
    let inet6 = if cfg!(target_os = "linux") { 10 } else { 30 };
    assert_eq!(out, format!("{char_max} {inet6} {char_max} {inet6}\n"));
}

/// Verifies the deprecated `ASSERT_*`, `FILE_BINARY` and `FILE_TEXT` constants raise PHP's
/// `E_DEPRECATED` when read in compiled code, through `constant()` and inside `eval()`.
#[test]
fn test_deprecated_standard_constants_raise_e_deprecated() {
    let out = compile_and_run(
        r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
$values = [FILE_BINARY, FILE_TEXT, ASSERT_ACTIVE, ASSERT_BAIL, ASSERT_CALLBACK, ASSERT_EXCEPTION, ASSERT_WARNING];
echo implode(",", $values), "\n";
echo constant("FILE_TEXT"), "\n";
$code = 'return ASSERT_WARNING;';
echo eval($code), "\n";
"#,
    );
    let file = |name: &str| format!("[Constant {name} is deprecated since 8.1, as the constant has no effect]\n");
    let assert = |name: &str| {
        format!("[Constant {name} is deprecated since 8.3, as assert_options() is deprecated]\n")
    };
    let expected = [
        file("FILE_BINARY"),
        file("FILE_TEXT"),
        assert("ASSERT_ACTIVE"),
        assert("ASSERT_BAIL"),
        assert("ASSERT_CALLBACK"),
        assert("ASSERT_EXCEPTION"),
        assert("ASSERT_WARNING"),
        "0,0,1,3,2,5,4\n".to_string(),
        file("FILE_TEXT"),
        "0\n".to_string(),
        assert("ASSERT_WARNING"),
        "4\n".to_string(),
    ]
    .concat();
    assert_eq!(out, expected);
}
