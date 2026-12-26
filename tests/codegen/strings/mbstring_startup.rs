//! Purpose:
//! Verifies public startup INI overrides through native mbstring and opaque eval.
//!
//! Called from:
//! - The string codegen test module through the real compiler CLI.
//!
//! Key details:
//! - PCRE2 comes from a managed test project and does not enable eval preg_* support.
//! - Tests cover settings, duplicate overrides, MIME diagnostics, and dependency selection.

use crate::support::*;
use std::process::Command;

/// Delivers complete unsupported mail-encoding warnings before transport in AOT and eval.
#[test]
fn test_mbstring_send_mail_warning_handlers() {
    let body = r#"
function show_mail_warning(int $level, string $message): bool {
    echo $level, ":", $message, "\n";
    return true;
}
set_error_handler("show_mail_warning");
echo mb_send_mail("a@example.test", "S", str_repeat("body", 32768), [
    "Content-Type" => "text/plain; charset=X-NOPE",
    "Content-Transfer-Encoding" => "X-NOPE"
]) ? "sent\n" : "failed\n";
restore_error_handler();
"#;
    let expected = "2:mb_send_mail(): Unsupported charset \"X-NOPE\" - will be regarded as ascii\n\
2:mb_send_mail(): Unsupported transfer encoding \"X-NOPE\" - will be regarded as 8bit\n\
sent\n";
    // Drain stdin before exiting, including messages larger than the transport pipe buffer.
    let settings = ["sendmail_path=/bin/cat"];
    assert_eq!(run(&format!("<?php {body}"), &settings, None).0, expected);
    assert_eq!(run("<?php eval((string)getenv('MB_STARTUP_CODE'));", &settings, Some(body)).0, expected);
}

/// Uses public INI wrappers to mutate shared mbstring/Core state and restore configured defaults.
#[test]
fn test_mbstring_public_ini_mutation_and_restore() {
    let source = r#"<?php
function exercise_ini(): void {
    echo ini_get("mbstring.language"), ":";
    echo ini_set("mbstring.language", "Japanese"), ":", mb_language(), ":", ini_get("mbstring.language"), "\n";
    ini_restore("mbstring.language");
    echo ini_get("mbstring.language"), ":", mb_language(), "\n";
    echo ini_get("display_errors"), ":", ini_set("display_errors", false), ":";
    echo strlen((string)ini_get("display_errors")), ":";
    ini_restore("display_errors");
    echo ini_get("display_errors"), ":", ini_set("max_input_vars", 5) === false, "\n";
    echo ini_get("mbstring.unknown") === false, ":", ini_set("mbstring.unknown", "x") === false, "\n";
}
exercise_ini();
"#;
    assert_eq!(run(source, &[], None).0, "neutral:neutral:Japanese:Japanese\nneutral:neutral\n1:1:0:1:1\n1:1\n");
}

/// Enumerates exact extension filters and merges shared rows with existing opcache values in key order.
#[test]
fn test_mbstring_public_ini_enumeration() {
    let source = r#"<?php
function exercise_ini(): void {
    ini_set("mbstring.language", "Japanese");
    $plain = (array)ini_get_all("mbstring", false);
    $details = (array)ini_get_all("mbstring");
    $language = (array)$details["mbstring.language"];
    echo $plain["mbstring.language"], ":", $language["global_value"], ":";
    echo $language["local_value"], ":", $language["access"], "\n";
    $core = (array)ini_get_all("core", false);
    echo $core["max_input_vars"], ":", $core["arg_separator.input"], "\n";
    $all = (array)ini_get_all(null, false);
    $previous = "";
    $ordered = true;
    foreach (array_keys($all) as $key) {
        if (strcmp($previous, (string)$key) > 0) { $ordered = false; }
        $previous = (string)$key;
    }
    echo $ordered, ":", $all["mbstring.language"], ":", $all["max_input_vars"], ":", $all["opcache.enable"], "\n";
    echo $core === $all, ":", $core["mbstring.language"], ":", $core["opcache.enable"], "\n";
    ini_restore("mbstring.language");
}
exercise_ini();
"#;
    assert_eq!(run(source, &[], None).0, "Japanese:neutral:Japanese:7\n1000:&\n1:Japanese:1000:1\n1:Japanese:1\n");
}

const STATE: &str = r#"
echo mb_internal_encoding(), ":", mb_http_output(), ":", mb_http_input("L"), ":";
echo mb_language(), ":", mb_substitute_character(), ":", mb_get_info("strict_detection"), ":";
$order = mb_detect_order();
if (is_array($order)) { echo implode(",", $order); }
echo "\n";
"#;

/// Lets opaque eval use injected public INI functions and restore the compiled startup value.
#[test]
fn test_mbstring_public_ini_native_and_eval() {
    let source = r#"<?php
echo ini_get("mbstring.language"), ":";
echo function_exists("ini_set"), function_exists("ini_restore"), function_exists("ini_get_all"), ":";
$source = (string)getenv("MB_STARTUP_CODE");
eval($source);
echo ini_get("mbstring.language"), ":", mb_language();
"#;
    let eval = r#"
echo ini_set("mbstring.language", "neutral"), ":", mb_language(), ":";
$rows = ini_get_all("mbstring", false);
echo $rows["mbstring.language"], ":";
ini_restore("mbstring.language");
"#;
    assert_eq!(run(source, &["mbstring.language=Japanese"], Some(eval)).0,
        "Japanese:111:Japanese:neutral:neutral:Japanese:Japanese");
}

/// Demonstrates configured character-versus-byte counting with the shipped startup example.
#[test]
fn test_mbstring_startup_example() {
    let source = include_str!("../../../examples/mbstring-config/main.php");
    for (settings, encoding, count) in [(vec![], "UTF-8", 4),
        (vec!["default_charset=8bit"], "8bit", 5)] {
        let output = run(source, &settings, None);
        assert_eq!(output.0, format!("Configured encoding: {encoding}\nLabel length: {count}\nConfigured language: neutral\nTemporary language: Japanese\nRestored language: neutral\n"));
    }
}

/// Shares CLI-configured state and subsequent native mutations with an opaque eval invocation.
#[test]
fn test_mbstring_startup_native_and_eval_settings() {
    let source = format!("<?php function show_startup(): void {{ {STATE} }} show_startup(); mb_internal_encoding('ASCII'); $startup_source = (string)getenv('MB_STARTUP_CODE'); eval($startup_source);");
    let eval = STATE.split("$order =").next().unwrap().to_owned()
        + "echo mb_detect_encoding('abc'), \"\\n\"; echo function_exists('preg_match') ? 'unexpected regex' : 'no preg';";
    let output = run(&source, &["default_charset=SJIS", "internal_encoding=8bit", "input_encoding=UTF-8",
        "mbstring.language=Japanese", "mbstring.language=neutral", "mbstring.detect_order=UTF-8,ASCII",
        "mbstring.substitute_character=none", "mbstring.strict_detection=1"],
        Some(&eval));
    assert_eq!(output.0, "8bit:SJIS:UTF-8:neutral:none:On:UTF-8,ASCII\nASCII:SJIS:UTF-8:neutral:none:On:UTF-8\nno preg");
    assert!(!output.1.contains("Warning:"), "{}", output.1);
}

/// Resolves empty core overrides through the configured charset and applies the final duplicate value.
#[test]
fn test_mbstring_startup_core_fallback() {
    let output = run("<?php echo mb_internal_encoding(), ':', mb_http_output(), ':', mb_http_input('L');",
        &["default_charset=ASCII", "default_charset=8bit", "internal_encoding=SJIS", "internal_encoding="], None);
    assert_eq!(output.0, "8bit:8bit:8bit");
}

/// Routes raw Core parser settings through executable startup validation before PHP entry.
#[test]
fn test_mbstring_startup_core_query_validation() {
    let output = run("<?php echo mb_strlen('abc');", &["max_input_vars=3cats",
        "max_input_nesting_level=-1", "arg_separator.input=", "display_errors=stderr"], None);
    assert_eq!(output.0, "3");
    let warning = "Warning: Invalid \"max_input_vars\" setting. Invalid quantity \"3cats\": unknown multiplier \"s\", interpreting as \"3\" for backwards compatibility\n";
    assert_eq!(output.1.matches(warning).count(), 1, "{}", output.1);
}

/// Validates the real MIME provider and preserves defaults after a rejected startup pattern.
#[test]
fn test_mbstring_startup_mime_configuration() {
    for (pattern, expected, warning) in [
        ("(?<=^application/)json", "(?<=^application/)json", false),
        ("[", r"^(text/|application/xhtml\+xml)", true),
    ] {
        let output = run("<?php echo mb_get_info('http_output_conv_mimetypes');",
            &[&format!("mbstring.http_output_conv_mimetypes={pattern}")], None);
        // php renders a startup diagnostic as a display copy on the output surface.
        let diagnostic = "Warning: PHP Startup: [ (offset=1): missing terminating ] for character class\n";
        let rendered = if warning { format!("{diagnostic}{expected}") } else { expected.to_string() };
        assert_eq!(output.0, rendered);
        assert_eq!(output.1.matches("PHP Startup").count(), 0, "{}", output.1);
    }
}

/// Keeps optional dependencies out of unrelated programs and ignores unknown mbstring directives.
#[test]
fn test_mbstring_startup_link_scope() {
    for (source, setting) in [
        ("<?php echo strlen('abc');", "mbstring.language=Japanese"),
        ("<?php echo mb_strlen('abc');", "mbstring.unknown=1"),
    ] {
        let directory = make_cli_test_dir("mbstring_startup_scope");
        let php = directory.join("main.php");
        fs::write(&php, source).unwrap();
        let output = elephc_cli_command(&directory).args(["--ini", setting])
            .arg(&php).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let executed = Command::new(php.with_extension("")).output().unwrap();
        assert!(executed.status.success());
        assert_eq!(executed.stdout, b"3");
    }
}

/// Releases temporary probe arguments while retaining a caller-owned function name for later reads.
#[test]
fn test_mbstring_startup_eval_capability_argument_ownership() {
    let calls = r#"
    echo function_exists("mb_strlen") ? "yes:" : "wrong:";
    echo function_exists($name) ? "yes:" : "wrong:";
    echo function_exists("missing_name") ? "wrong:" : "no:";
"#;
    let eval = " $name = \"mb_strlen\"; ".to_owned() + &calls.repeat(8) + "echo $name;";
    let output = run("<?php $source = (string)getenv('MB_STARTUP_CODE'); eval($source);",
        &["default_charset=8bit"], Some(&eval));
    assert_eq!(output.0, "yes:yes:no:".repeat(8) + "mb_strlen");
}

/// Compiles with managed PCRE2, runs the binary, and requires balanced native heap ownership.
fn run(source: &str, settings: &[&str], eval: Option<&str>) -> (String, String) {
    let directory = make_cli_test_dir("mbstring_startup");
    let php = directory.join("main.php");
    fs::write(&php, source).unwrap();
    let mut compiler = elephc_cli_command_with_managed_pcre2(&directory);
    for setting in settings { compiler.args(["--ini", setting]); }
    let output = compiler.arg("--heap-debug").arg(&php).output().unwrap();
    assert!(output.status.success(), "{}: {}", directory.display(), String::from_utf8_lossy(&output.stderr));
    let mut binary = Command::new(php.with_extension(""));
    if let Some(source) = eval { binary.env("MB_STARTUP_CODE", source); }
    let output = binary.output().unwrap();
    let stdout = normalize_display_stdout(String::from_utf8(output.stdout).unwrap());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(output.status.success(), "{}: {stdout}\n{stderr}", directory.display());
    assert!(stderr.contains("HEAP DEBUG: leak summary: clean"), "{}: {stdout}\n{stderr}", directory.display());
    (stdout, stderr)
}

/// Verifies `ini_set('display_errors', …)` moves the sink the diagnostic writer reads,
/// not only the recorded Core INI value.
#[test]
fn test_ini_set_display_errors_controls_later_warnings() {
    let out = compile_and_run(
        r#"<?php
ini_set("display_errors", "0");
trigger_error("hidden", E_USER_WARNING);
echo "suppressed|";
ini_set("display_errors", "1");
ob_start();
trigger_error("shown", E_USER_WARNING);
echo str_contains((string) ob_get_clean(), "Warning: shown") ? "displayed|" : "missing|";
ini_set("display_errors", "stderr");
ob_start();
trigger_error("stream", E_USER_WARNING);
echo strlen((string) ob_get_clean()), "|";
ini_set("display_errors", "off");
trigger_error("hidden-again", E_USER_WARNING);
echo "done";
"#,
    );
    assert_eq!(out, "suppressed|displayed|0|done");
}

/// Rewrites php-src's `tests/basic/encoding.phpt`: the four Core encodings read, change, and
/// keep PHP's unset values, and the response defaults refuse a value that would split a header.
#[test]
fn test_core_encoding_directives() {
    let body = r#"
function show(): void {
    foreach (["default_charset", "input_encoding", "internal_encoding", "output_encoding"] as $name) {
        echo $name, "=", json_encode(ini_get($name)), ";";
    }
    echo "\n";
}
show();
var_dump(ini_set("default_charset", "ISO-8859-1"));
show();
var_dump(ini_set("input_encoding", "EUC-JP"), ini_set("internal_encoding", "EUC-JP"), ini_set("output_encoding", "EUC-JP"));
show();
ini_restore("default_charset");
var_dump(ini_get("default_charset"), ini_set("default_charset", "a\nb"), ini_set("default_mimetype", "a\0b"));
var_dump(ini_get("default_mimetype"), ini_set("output_buffering", "1"), ini_set("expose_php", "0"));
ini_restore("internal_encoding");
$core = ini_get_all("core");
echo json_encode([$core["internal_encoding"], $core["default_mimetype"], $core["expose_php"], $core["output_buffering"]]), "\n";
"#;
    let expected = "default_charset=\"UTF-8\";input_encoding=\"\";internal_encoding=\"\";output_encoding=\"\";\n\
string(5) \"UTF-8\"\n\
default_charset=\"ISO-8859-1\";input_encoding=\"\";internal_encoding=\"\";output_encoding=\"\";\n\
string(0) \"\"\nstring(0) \"\"\nstring(0) \"\"\n\
default_charset=\"ISO-8859-1\";input_encoding=\"EUC-JP\";internal_encoding=\"EUC-JP\";output_encoding=\"EUC-JP\";\n\
string(5) \"UTF-8\"\nbool(false)\nbool(false)\n\
string(9) \"text/html\"\nbool(false)\nbool(false)\n\
[{\"global_value\":null,\"local_value\":null,\"access\":7},\
{\"global_value\":\"text\\/html\",\"local_value\":\"text\\/html\",\"access\":7},\
{\"global_value\":\"1\",\"local_value\":\"1\",\"access\":4},\
{\"global_value\":\"0\",\"local_value\":\"0\",\"access\":6}]\n";
    assert_eq!(run(&format!("<?php {body}"), &[], None).0, expected);
    // Naming the functions is what makes them reachable from code known only at run time.
    let eval = "<?php foreach (['ini_get', 'ini_set', 'ini_restore', 'ini_get_all'] as $name) {
    if (!function_exists($name)) { echo $name; } }
eval((string)getenv('MB_STARTUP_CODE'));";
    assert_eq!(run(eval, &[], Some(body)).0, expected);
}

/// Rewrites php-src's `ext/mbstring/tests/ini_encoding.phpt`, `ini_encoding2.phpt`, and
/// `php_gr_jp_16242.phpt`: mbstring follows the Core encodings at startup and at run time.
#[test]
fn test_mbstring_follows_core_encoding_directives() {
    let source = r#"<?php
error_reporting(E_ALL & ~E_DEPRECATED);
$names = ["default_charset", "internal_encoding", "input_encoding", "output_encoding",
    "mbstring.internal_encoding", "mbstring.http_input", "mbstring.http_output"];
function show(array $names): void {
    foreach ($names as $name) { echo ini_get((string)$name), ","; }
    echo mb_internal_encoding(), ",", mb_http_output(), "\n";
}
show($names);
foreach ($names as $name) { echo ini_set((string)$name, "UTF-8"), ","; }
echo "\n";
show($names);
"#;
    let updated = "UTF-8,UTF-8,UTF-8,UTF-8,UTF-8,UTF-8,UTF-8,UTF-8,UTF-8\n";
    let first = ["default_charset=Shift_JIS", "internal_encoding=", "input_encoding=", "output_encoding=",
        "mbstring.internal_encoding=Shift_JIS", "mbstring.http_input=Shift_JIS", "mbstring.http_output=Shift_JIS"];
    let second = ["default_charset=", "internal_encoding=EUC-JP", "input_encoding=", "output_encoding=",
        "mbstring.internal_encoding=", "mbstring.http_input=", "mbstring.http_output="];
    // The startup deprecations of the mbstring directives come first; php-src's tests mask them.
    let output = |settings: &[&str]| -> String {
        run(source, settings, None).0.split_inclusive('\n').filter(|line| !line.starts_with("Deprecated: ")).collect()
    };
    assert_eq!(output(&first), format!(
        "Shift_JIS,,,,Shift_JIS,Shift_JIS,Shift_JIS,SJIS,SJIS\nShift_JIS,,,,Shift_JIS,Shift_JIS,Shift_JIS,\n{updated}"));
    assert_eq!(output(&second), format!(",EUC-JP,,,,,,EUC-JP,UTF-8\n,EUC-JP,,,,,,\n{updated}"));
    let source = "<?php var_dump(ini_get('mbstring.language'), ini_get('internal_encoding'), mb_internal_encoding());";
    assert_eq!(run(source, &["mbstring.language=Japanese", "internal_encoding=UTF-8"], None).0,
        "string(8) \"Japanese\"\nstring(5) \"UTF-8\"\nstring(5) \"UTF-8\"\n");
}

/// Rewrites php-src's `ext/mbstring/tests/internal_encoding.phpt`: an explicit mbstring encoding
/// hides the Core one until it is unset again.
#[test]
fn test_mbstring_picks_up_internal_encoding_changes() {
    let source = r#"<?php
error_reporting(E_ALL & ~E_DEPRECATED);
function show(): void { echo mb_internal_encoding(), ":", mb_strlen("\xc3\xb6"), "\n"; }
show();
ini_set("mbstring.internal_encoding", "utf-8"); show();
ini_set("internal_encoding", "iso-8859-2"); show();
ini_set("mbstring.internal_encoding", ""); show();
mb_internal_encoding("utf-8"); show();
ini_set("internal_encoding", "iso-8859-3"); show();
ini_set("mbstring.internal_encoding", ""); show();
"#;
    assert_eq!(run(source, &["internal_encoding=iso-8859-1"], None).0,
        "ISO-8859-1:2\nUTF-8:1\nUTF-8:1\nISO-8859-2:2\nUTF-8:1\nUTF-8:1\nISO-8859-3:2\n");
}

/// `output_buffering` opens the script with one buffer, sized above 1, as `php -d` does;
/// `tests/output/bug60322.phpt` empties it and then finds none.
#[test]
fn test_output_buffering_directive_opens_a_buffer() {
    let source = "<?php $size = ob_get_status()['chunk_size'] ?? -1; $level = ob_get_level(); ob_start();
while (ob_get_level() > 0) { ob_end_clean(); } var_dump(ob_get_clean()); echo $level, ':', $size, ':', ini_get('output_buffering');";
    for (setting, expected) in [("0", "0:-1:0"), ("Off", "0:-1:Off"), ("1", "1:0:1"), ("On", "1:0:On"),
        ("128", "1:128:128"), ("4K", "1:4096:4K")] {
        let setting = format!("output_buffering={setting}");
        assert_eq!(run(source, &[&setting], None).0, format!("bool(false)\n{expected}"), "{setting}");
    }
}
