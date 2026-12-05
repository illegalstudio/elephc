//! Purpose:
//! PHP 8.6 argument-validation checks that live in injected preludes.
//!
//! Called from:
//! - `cargo test --test codegen_tests php86_argument_validation`.
//!
//! Key details:
//! - The checks are compile-profile gated inside the prelude builders, so these fixtures
//!   compile with `--php-version=8.6`.
//! - The SimpleXML case needs the managed libxml2 package and is skipped when it is absent.

use elephc::php_version::PhpVersion;

use crate::support::*;

/// `setlocale()` rejects an array `$locales` followed by extra args and NUL locale names.
#[test]
fn test_setlocale_php86_argument_validation() {
    let out = compile_and_run_with_php_version(
        r#"<?php
try { setlocale(LC_ALL, ['C'], 'extra'); } catch (Throwable $error) { echo get_class($error), ':', $error->getMessage(), "\n"; }
try { setlocale(LC_ALL, "C\0"); } catch (Throwable $error) { echo get_class($error), ':', $error->getMessage(), "\n"; }
"#,
        PhpVersion::Php86,
    );
    assert_eq!(
        out,
        "ArgumentCountError:setlocale() expects exactly 2 arguments when argument #2 ($locales) is an array\n\
ValueError:setlocale(): Argument #2 ($locales) must not contain any null bytes\n"
    );
}

/// `SimpleXMLElement::__construct()` rejects NUL bytes in the XML data.
#[test]
fn test_simplexml_construct_rejects_nul_php86() {
    if skip_without_xml_native("test_simplexml_construct_rejects_nul_php86") {
        return;
    }
    let out = compile_and_run_with_php_version(
        r#"<?php
try { new SimpleXMLElement("a\0"); } catch (Throwable $error) { echo get_class($error), ':', $error->getMessage(), "\n"; }
"#,
        PhpVersion::Php86,
    );
    assert_eq!(
        out,
        "ValueError:SimpleXMLElement::__construct(): Argument #1 ($data) must not contain any null bytes\n"
    );
}

/// `parse_str()` rejects a NUL byte in `$string` on the 8.6 profile.
#[test]
fn test_parse_str_rejects_nul_php86() {
    let out = compile_and_run_with_php_version(
        r#"<?php
try {
    parse_str("a\0b", $result);
    echo "parsed\n";
} catch (\Throwable $error) {
    echo get_class($error), ':', $error->getMessage(), "\n";
}
"#,
        PhpVersion::Php86,
    );
    assert_eq!(
        out,
        "ValueError:parse_str(): Argument #1 ($string) must not contain any null bytes\n"
    );
}

/// `simplexml_load_string()` rejects NUL bytes in `$data` on the 8.6 profile.
#[test]
fn test_simplexml_load_string_rejects_nul_php86() {
    if skip_without_xml_native("test_simplexml_load_string_rejects_nul_php86") {
        return;
    }
    let out = compile_and_run_with_php_version(
        r#"<?php
try { simplexml_load_string("a\0b"); } catch (Throwable $error) { echo get_class($error), ':', $error->getMessage(), "\n"; }
"#,
        PhpVersion::Php86,
    );
    assert_eq!(
        out,
        "ValueError:simplexml_load_string(): Argument #1 ($data) must not contain any null bytes\n"
    );
}

/// `array_change_key_case()` validates `$case` on the 8.6 profile.
#[test]
fn test_array_change_key_case_rejects_invalid_case_php86() {
    let out = compile_and_run_with_php_version(
        r#"<?php
try {
    array_change_key_case(["A" => 1], 5);
} catch (\Throwable $error) {
    echo get_class($error), ':', $error->getMessage(), "\n";
}
"#,
        PhpVersion::Php86,
    );
    assert_eq!(
        out,
        "ValueError:array_change_key_case(): Argument #2 ($case) must be either CASE_LOWER or CASE_UPPER\n"
    );
}

/// PHP 8.5 treats any non-zero `$case` as `CASE_UPPER`.
#[test]
fn test_array_change_key_case_keeps_php85_case_truthiness() {
    let out = compile_and_run_with_php_version(
        r#"<?php
var_dump(array_change_key_case(["A" => 1], 5));
"#,
        PhpVersion::Php85,
    );
    assert!(out.contains("[\"A\"]=>"), "{out}");
}

/// PHP 8.6 validates the SOAP `classmap` option on clients and servers.
#[test]
fn test_soap_classmap_validation_php86() {
    let out = compile_and_run_with_php_version(
        r#"<?php
try {
    new SoapClient(null, ["location" => "http://127.0.0.1:1/soap", "uri" => "urn:x", "classmap" => "bad"]);
} catch (\Throwable $error) {
    echo get_class($error), ':', $error->getMessage(), "\n";
}
try {
    new SoapClient(null, ["location" => "http://127.0.0.1:1/soap", "uri" => "urn:x", "classmap" => ["Person" => "P", 0 => "Q"]]);
} catch (\Throwable $error) {
    echo get_class($error), ':', $error->getMessage(), "\n";
}
try {
    new SoapServer(null, ["classmap" => ["Person" => "P", 0 => "Q"]]);
} catch (\Throwable $error) {
    echo get_class($error), ':', $error->getMessage(), "\n";
}
"#,
        PhpVersion::Php86,
    );
    assert_eq!(
        out,
        "TypeError:SoapClient::__construct(): Argument #2 ($options) \"classmap\" option must be of type array, string given\n\
         ValueError:SoapClient::__construct(): Argument #2 ($options) \"classmap\" option must be an associative array\n\
         ValueError:SoapServer::__construct(): Argument #2 ($options) \"classmap\" option must be an associative array\n"
    );
    let out85 = compile_and_run_with_php_version(
        r#"<?php
$client = new SoapClient(null, ["location" => "http://127.0.0.1:1/soap", "uri" => "urn:x", "classmap" => "bad"]);
echo "ok\n";
"#,
        PhpVersion::Php85,
    );
    assert_eq!(out85, "ok\n");
}

/// PHP 8.6 keeps `define()`'s deprecated, ignored `$case_insensitive` argument callable.
///
/// The 8.6 signature exposes the parameter, so the call planner materializes its `false` default
/// as a third operand even for the ordinary two-argument call. Lowering used to reject that
/// operand with "define expected 2 args, got 3".
#[test]
fn test_define_accepts_deprecated_case_insensitive_argument_php86() {
    let out = compile_and_run_with_php_version(
        r#"<?php
define("ELEPHC_DEFINE_86", 1);
define("ELEPHC_DEFINE_86_THIRD", 2, false);
echo ELEPHC_DEFINE_86, "|", ELEPHC_DEFINE_86_THIRD;
"#,
        PhpVersion::Php86,
    );
    assert_eq!(out, "1|2");
}
