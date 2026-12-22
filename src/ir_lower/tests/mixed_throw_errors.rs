//! Purpose:
//! Assembly regressions for distinct PHP Error paths when a boxed Mixed throw is invalid.
//!
//! Called from:
//! - AST-to-EIR unit tests through `crate::ir_lower::tests`.
//!
//! Key details:
//! - Both invalid branches release their owned box before allocating the catchable Error.
//! - Each supported target has a separate test to bound per-test assembly-generation work.

/// Compiles both deferred throw forms and checks their target-aware error and cleanup paths.
fn assert_mixed_throw_error_assembly(target: &str) {
    let source = r#"<?php
eval('$scalar = 42; $plain_object = new stdClass();');
try { throw $scalar; } catch (Error $error) { echo $error->getMessage(); }
try { $unused = true ? throw $plain_object : null; } catch (Error $error) { echo $error->getMessage(); }
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    assert!(assembly.contains("Cannot throw objects that do not implement Throwable"), "{target}");
    let main = assembly.split_once("@fn name={main} symbol=").expect("main assembly region").1;
    let asm = main.split_once("@endfn name={main}").expect("main assembly end").0;
    for marker in [
        "release a non-object thrown box before raising Error",
        "release a non-Throwable object box before raising Error",
    ] {
        let paths: Vec<_> = asm.split(marker).skip(1).collect();
        assert_eq!(paths.len(), 2, "{target}: both throw forms need {marker}");
        for path in paths {
            let release = path.find("__rt_decref_mixed").expect("release invalid operand box");
            let raise = path.find("__rt_throw_static").expect("raise through the static throw routine");
            assert!(release < raise, "{target}: cleanup precedes Error creation");
            assert_eq!(
                descriptor_class_word(&assembly, &path[release..raise]),
                ".quad _spl_error_class_id",
                "{target}: allocate PHP Error, not TypeError"
            );
        }
    }
}

/// Returns the class-id word of the last descriptor whose address `site` loads, read from the
/// data record that `assembly` emits under that `_data_N` label.
fn descriptor_class_word<'a>(assembly: &'a str, site: &str) -> &'a str {
    let start = site.rfind("_data_").expect("the throw site loads a descriptor");
    let label: String = site[start..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let record = assembly.split_once(&format!("\n{label}:\n")).expect("emitted descriptor record").1;
    record.lines().next().expect("descriptor class-id word").trim()
}

/// macOS ARM64 emits distinct, owned Error branches for invalid Mixed throws.
#[test]
fn mixed_throw_error_macos_assembly() {
    assert_mixed_throw_error_assembly("macos-aarch64");
}

/// iOS device ARM64 keeps the same deferred throw validation and cleanup.
#[test]
fn mixed_throw_error_ios_device_assembly() {
    assert_mixed_throw_error_assembly("ios-arm64");
}

/// iOS Simulator ARM64 keeps the same deferred throw validation and cleanup.
#[test]
fn mixed_throw_error_ios_simulator_assembly() {
    assert_mixed_throw_error_assembly("ios-sim-arm64");
}

/// Linux ARM64 emits both distinct PHP Error diagnostics.
#[test]
fn mixed_throw_error_linux_arm64_assembly() {
    assert_mixed_throw_error_assembly("linux-aarch64");
}

/// Linux x86_64 follows the same Error and boxed-operand cleanup contract.
#[test]
fn mixed_throw_error_linux_x86_64_assembly() {
    assert_mixed_throw_error_assembly("linux-x86_64");
}
