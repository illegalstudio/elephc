//! Purpose:
//! Verifies target-aware guards in specialized mbstring count lowering.
//!
//! Called from:
//! - The AST-to-EIR integration unit suite.
//!
//! Key details:
//! - Every supported target emits the live request guard and count failure branch.
//! - A UTF-8 check answered by the native validator leaves the bridge runtime disabled.
//! - UTF-8 case mapping answered by the native case helpers leaves it disabled too, but
//!   only while nothing else in the program needs the bridge.

/// Emits managed parameter and property capture references on every supported target.
#[test]
fn mbstring_managed_capture_references_codegen_on_all_supported_targets() {
    let source = r#"<?php
function capture(mixed &$matches): bool { return mb_ereg('a', 'a', $matches); }
function run(mixed $matches): void { capture($matches); }
class CaptureBox { public mixed $value = null; }
run(null);
$box = new CaptureBox();
$alias =& $box->value;
mb_ereg('a', 'a', $alias);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(name).unwrap(),
        );
        crate::ir_passes::optimize_module(&mut module);
        crate::ir::validate_module(&module).expect("managed capture IR must remain valid");
        crate::codegen::generate_user_asm_from_ir(&module, false, true)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Length-only regex specialization keeps state and invalid-result guards on every target.
#[test]
fn mb_fast_semantics_count_guards_cover_all_targets() {
    let source = r#"<?php
$s = $argc > 0 ? "a@b" : "";
echo count(mb_split("@", $s));
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        crate::ir_passes::optimize_module(&mut module);
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(asm.contains("elephc_mbstring_regex_ascii_defaults_v1"), "{target}: live state guard");
        assert!(asm.contains("mb_split_count_array"), "{target}: false-result count guard");
    }
}

/// Leaves the bridge runtime out when every mbstring call is a native UTF-8 validation.
#[test]
fn native_utf8_check_encoding_leaves_mbstring_runtime_disabled() {
    for source in [
        "<?php function valid(string $text): bool { return mb_check_encoding($text, 'UTF-8'); } var_dump(valid('Caffè'));",
        "<?php var_dump(mb_check_encoding('Caffè', 'utf8'));",
        "<?php $check = Closure::fromCallable(function (): void { var_dump(mb_check_encoding('Caffè', 'UTF-8')); }); $check();",
    ] {
        let features = super::lower_source(source).required_runtime_features;
        assert!(!features.mbstring && !features.eval_bridge, "{source}: {features:?}");
    }
    for source in [
        "<?php function valid(mixed $value): bool { return mb_check_encoding($value, 'UTF-8'); } var_dump(valid(['a']));",
        "<?php function valid(?string $text): bool { return mb_check_encoding($text, 'UTF-8'); } var_dump(valid(null));",
        "<?php function valid(string $text, string $encoding): bool { return mb_check_encoding($text, $encoding); } var_dump(valid('a', 'UTF-8'));",
        "<?php var_dump(mb_check_encoding('a', 'ISO-8859-1'));",
        "<?php var_dump(mb_check_encoding('a'));",
        "<?php $check = mb_check_encoding(...); var_dump($check('a', 'UTF-8'));",
        "<?php var_dump(mb_check_encoding('a', 'UTF-8'), mb_strlen('a'));",
    ] {
        assert!(super::lower_source(source).required_runtime_features.mbstring, "{source}");
    }
}

/// Emits the native UTF-8 check without any bridge reference on every supported target.
#[test]
fn native_utf8_check_encoding_links_no_bridge_on_any_target() {
    let source = "<?php function valid(string $text): bool { return mb_check_encoding($text, 'UTF-8'); }\n\
        var_dump(valid($argc > 5 ? 'x' : \"\\xC3\\x28\"));";
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let parsed = crate::codegen::platform::Target::parse(target).unwrap();
        let mut module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."), parsed,
        );
        crate::ir_passes::optimize_module(&mut module);
        assert!(!module.required_runtime_features.mbstring, "{target}: bridge runtime enabled");
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(asm.contains("_rt_mb_strlen_utf8"), "{target}: native validator call");
        assert!(!asm.contains("rt_mbstring") && !asm.contains("elephc_mbstring"),
            "{target}: user code references the mbstring runtime");
        let runtime = crate::codegen::generate_runtime_with_features(8 << 20, parsed, module.required_runtime_features);
        assert!(runtime.contains("_rt_mb_strlen_utf8"), "{target}: runtime lacks the validator");
        assert!(!runtime.contains("elephc_mbstring_"), "{target}: runtime references the bridge");
    }
}

/// Leaves the bridge runtime out when every mbstring call is a native UTF-8 case mapping,
/// and brings it back for any shape or companion call the native helpers cannot answer.
#[test]
fn native_utf8_case_calls_leave_mbstring_runtime_disabled() {
    for source in [
        "<?php function run(): void { printf(\"%d\\n\", mb_stripos('Café ölçü', 'ÇÜ') === 7 ? 1 : 0); } run();",
        "<?php function low(string $text): string { return mb_strtolower($text); } echo low('ÇÜ');",
        "<?php function up(string $text): string { return mb_strtoupper($text, 'utf8'); } echo up('çü');",
        "<?php function title(string $text): string { return mb_convert_case($text, MB_CASE_TITLE, null); } echo title('çü');",
        "<?php function last(string $h, string $n, int $o): int|false { return mb_strripos($h, $n, $o, 'UTF-8'); } var_dump(last('aÄä', 'ä', 1));",
        "<?php function at(string $h, string $n): int { return (int) mb_stripos($h, $n); } echo at('aÄ', 'ä');",
        "<?php var_dump(mb_check_encoding('Caffè', 'UTF-8'), mb_strtolower('ÇÜ'));",
    ] {
        let features = super::lower_source(source).required_runtime_features;
        assert!(features.mb_case, "{source}: {features:?}");
        assert!(!features.mbstring && !features.eval_bridge, "{source}: {features:?}");
    }
    for source in [
        "<?php echo mb_strtolower('ÇÜ', 'ISO-8859-1');",
        "<?php function low(string $text, string $encoding): string { return mb_strtolower($text, $encoding); } echo low('a', 'UTF-8');",
        "<?php function low(?string $text): string { return mb_strtolower($text); } echo low(null);",
        "<?php function conv(string $text, int $mode): string { return mb_convert_case($text, $mode); } echo conv('a', 0);",
        "<?php function at(string $h, string $n, ?int $o): int|false { return mb_stripos($h, $n, $o); } var_dump(at('a', 'a', 0));",
        "<?php $low = mb_strtolower(...); echo $low('ÇÜ');",
        "<?php echo implode(',', array_map('mb_strtoupper', ['é']));",
        "<?php echo mb_strtolower('ÇÜ'), mb_strlen('a');",
        "<?php mb_internal_encoding('ISO-8859-1'); echo mb_strtolower('A');",
        "<?php ini_set('mbstring.substitute_character', 'none'); echo mb_strtolower('A');",
    ] {
        let features = super::lower_source(source).required_runtime_features;
        assert!(features.mbstring, "{source}: {features:?}");
        assert!(!features.mb_case, "{source}: native case helpers beside the bridge");
    }
}

/// Emits native case mapping without any bridge reference on every supported target, and
/// emits the helpers and their Unicode tables only for programs that use them.
#[test]
fn native_utf8_case_calls_link_no_bridge_on_any_target() {
    let source = "<?php function run(string $text): void {\n\
        echo mb_strtoupper($text), mb_strtolower($text), mb_convert_case($text, MB_CASE_FOLD);\n\
        var_dump(mb_stripos($text, 'ÇÜ', 1), mb_strripos($text, 'ÇÜ'), (int) mb_stripos($text, 'é'));\n\
        }\nrun($argc > 5 ? 'x' : 'Café ölçü');";
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let parsed = crate::codegen::platform::Target::parse(target).unwrap();
        let mut module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."), parsed,
        );
        crate::ir_passes::optimize_module(&mut module);
        let features = module.required_runtime_features;
        assert!(features.mb_case && !features.mbstring, "{target}: {features:?}");
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(asm.contains("_rt_mb_case_utf8"), "{target}: native case conversion call");
        assert!(asm.contains("_rt_mb_stripos_utf8"), "{target}: native case-insensitive search call");
        assert!(!asm.contains("rt_mbstring") && !asm.contains("elephc_mbstring"),
            "{target}: user code references the mbstring runtime");
        let runtime = crate::codegen::generate_runtime_with_features(8 << 20, parsed, features);
        for symbol in ["_rt_mb_case_utf8:", "_rt_mb_stripos_utf8:", "_mb_case_fold:", "_mb_case_ignorable:"] {
            assert!(runtime.contains(symbol), "{target}: runtime lacks {symbol}");
        }
        assert!(!runtime.contains("elephc_mbstring_"), "{target}: runtime references the bridge");
        let plain = crate::codegen::generate_runtime_with_features(
            8 << 20, parsed, crate::codegen::RuntimeFeatures { mb_case: false, ..features },
        );
        assert!(!plain.contains("_rt_mb_case_utf8:") && !plain.contains("_mb_case_fold:"),
            "{target}: a program without case mapping pays for the helpers");
    }
}
