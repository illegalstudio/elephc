//! Purpose:
//! Pins shared runtime property dispatch across lexical scopes and supported target ABIs.
//!
//! Called from:
//! - AST-to-EIR emitter CI for all five supported targets.
//!
//! Key details:
//! - Repeated dynamic names share a helper while class-private scope and probe modes stay distinct.


/// Lowers `source` for `target` and returns the user assembly.
fn property_read_assembly(source: &str, target: &str) -> String {
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), crate::codegen::platform::Target::parse(target).unwrap());
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap()
}

/// Entry labels of the shared runtime-name read helpers: one body per scope group and fetch mode.
fn read_helper_entries(assembly: &str) -> Vec<String> {
    assembly.lines()
        .filter(|line| line.ends_with(':') && line.contains("dyn_prop_get") && !line.contains("mixed_dyn_prop_get_")
            && !line.starts_with("L_") && !line.starts_with('.') && !line.contains("__"))
        .map(|line| line.trim_end_matches(':').to_string())
        .collect()
}

/// Text of the function labelled `symbol` up to the next global directive.
fn body_of<'a>(assembly: &'a str, symbol: &str) -> &'a str {
    assembly.split_once(&format!("{symbol}:\n")).unwrap().1.split(".globl").next().unwrap()
}

/// Global reads, class reads and probes call the shared scope-grouped helpers, never an inline ladder.
fn verify_shared_property_read_scopes(target: &str) {
    let source = r#"<?php
class SharedPropertyScope {
    private mixed $secret = "kept";
    protected mixed $guarded = "guarded";
    public mixed $open = "open";
    public function one(mixed $object, string $name): mixed { return $object->{$name}; }
    public function two(mixed $object, string $name): mixed { return $object->{$name}; }
    public function probeOne(mixed $object, string $name): mixed { return $object->{$name} ?? null; }
    public function probeTwo(mixed $object, string $name): mixed { return $object->{$name} ?? null; }
}
class SharedPropertyEmpty { public string $value; }
function sharedGlobalReadOne(mixed $object, string $name): mixed { return $object->{$name}; }
function sharedGlobalReadTwo(mixed $object, string $name): mixed { return $object->{$name}; }
function sharedGlobalProbeOne(mixed $object, string $name): mixed { return $object->{$name} ?? null; }
function sharedGlobalProbeTwo(mixed $object, string $name): mixed { return $object->{$name} ?? null; }
$object = new SharedPropertyScope();
$object->one($object, "secret"); $object->two($object, "secret");
$object->probeOne($object, "guarded"); $object->probeTwo($object, "secret");
sharedGlobalReadOne($object, "secret"); sharedGlobalReadTwo($object, "open");
sharedGlobalProbeOne($object, "secret"); sharedGlobalProbeTwo($object, "guarded");
try { sharedGlobalReadOne(new SharedPropertyEmpty(), "value"); } catch (Error $error) {}
"#;
    let assembly = property_read_assembly(source, target);
    assert!(!assembly.contains("_eir_shared_property_read_"), "{target}: no per-class read body remains");
    for name in ["sharedGlobalReadOne", "sharedGlobalReadTwo", "sharedGlobalProbeOne", "sharedGlobalProbeTwo"] {
        let body = body_of(&assembly, &crate::names::function_symbol(name));
        assert!(body.contains("dyn_prop_get"), "{target}: {name} must call the shared helper");
        assert!(!body.contains("mixed_dyn_prop_get_"), "{target}: {name} must not repeat the inline ladder");
    }
    for name in ["one", "two", "probeone", "probetwo"] {
        let body = body_of(&assembly, &crate::names::method_symbol("SharedPropertyScope", name));
        assert!(body.contains("dyn_prop_get"), "{target}: {name} must call the scope's shared helper");
        assert!(!body.contains("mixed_dyn_prop_get_"), "{target}: {name} must not repeat the inline ladder");
    }
    // One global body per fetch mode plus one thin body per mode for the scope that sees private
    // members: bodies follow scope groups, not callers.
    let entries = read_helper_entries(&assembly);
    assert_eq!(entries.len(), 4, "{target}: {entries:?}");
    assert_eq!(entries.iter().filter(|entry| entry.contains("dyn_prop_get_own_")).count(), 2, "{target}: {entries:?}");
    // Both `read` methods of the private-seeing scope call the very same helper body, and so do both
    // probes: the helper follows the scope group, not the caller.
    let callee = |name: &str| {
        let body = body_of(&assembly, &crate::names::method_symbol("SharedPropertyScope", name));
        body.lines().filter(|line| line.contains("dyn_prop_get_own_")).map(|line| line.trim().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(callee("one"), callee("two"), "{target}: reads share one scoped helper");
    assert_eq!(callee("probeone"), callee("probetwo"), "{target}: probes share one scoped helper");
    assert!(!callee("one").is_empty() && !callee("probeone").is_empty(), "{target}: scoped calls exist");
}

supported_target_cases!(shared_property_read_scopes, verify_shared_property_read_scopes);

/// Scope classes that resolve alike share their helper bodies: twenty unrelated scopes cost no more
/// helper bodies than one.
fn verify_read_helpers_follow_scope_groups(target: &str) {
    let build = |classes: usize| {
        let mut source = String::from("<?php\nclass Target { public mixed $v = 1; }\n");
        for index in 0..classes {
            source.push_str(&format!("class Scope{index} {{ public function a(mixed $o, string $n): mixed {{ return $o->{{$n}}; }}\n\
                public function b(mixed $o, string $n): mixed {{ return $o->{{$n}} ?? null; }} }}\n"));
        }
        for index in 0..classes {
            source.push_str(&format!("(new Scope{index}())->a(new Target(), \"v\"); (new Scope{index}())->b(new Target(), \"v\");\n"));
        }
        source
    };
    let one = read_helper_entries(&property_read_assembly(&build(1), target)).len();
    let many_assembly = property_read_assembly(&build(20), target);
    let many = read_helper_entries(&many_assembly).len();
    assert_eq!(one, many, "{target}: helper bodies must not grow with the number of scope classes");
    assert!(!many_assembly.contains("_eir_shared_property_read_"), "{target}");
}

supported_target_cases!(read_helpers_follow_scope_groups, verify_read_helpers_follow_scope_groups);

/// An inline initialization guard enters the runtime unwinder with normal call alignment.
fn verify_inline_property_error_uses_runtime_call_entry(target: &str) {
    let source = r#"<?php
class InlinePropertyErrorTarget { public string $value; }
function readInlinePropertyError(InlinePropertyErrorTarget $object): string { return $object->value; }
try { readInlinePropertyError(new InlinePropertyErrorTarget()); } catch (Error $error) {}
"#;
    let target = crate::codegen::platform::Target::parse(target).unwrap();
    let module = super::lower_source_at_for_target(source, std::path::Path::new("main.php"),
        std::path::Path::new("."), target);
    let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    let label = crate::names::function_symbol("readInlinePropertyError");
    let body = assembly.split_once(&format!("{label}:\n")).unwrap().1.split(".globl").next().unwrap();
    let (call, jump) = if target.arch == crate::codegen::platform::Arch::X86_64 {
        ("call __rt_throw_current", "jmp __rt_throw_current")
    } else { ("bl __rt_throw_current", "b __rt_throw_current") };
    // The merged backend enters the runtime through its shared static-throw helper, still by a
    // call; a direct `__rt_throw_current` call is the other accepted shape.
    let shared = if target.arch == crate::codegen::platform::Arch::X86_64 {
        "call _eir_shared_static_throw"
    } else { "bl _eir_shared_static_throw" };
    assert!(body.contains(call) || body.contains(shared), "{target:?}: the guard must enter the runtime as a call");
    assert!(!body.contains(jump), "{target:?}: an inline jump omits the runtime entry's return-address convention");
}

supported_target_cases!(inline_property_error_uses_runtime_call_entry, verify_inline_property_error_uses_runtime_call_entry);
