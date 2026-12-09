//! Purpose:
//! Builds user-program runtime metadata as assembly text.
//! This owns class, interface, vtable, enum, static-property, and source-location tables generated from analysis.
//!
//! Called from:
//! - `crate::codegen_support::runtime::data::emit_runtime_data_user()`.
//!
//! Key details:
//! - User data is program-specific and must match class ids, static property slots, and generated call sites.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::codegen_support::data_section::comm_directive;
use crate::codegen_support::platform::Target;
use crate::codegen_support::sentinels::{CANONICAL_SCALAR_PROPERTY_FLAG, JSON_DECLARED_PROPERTY_FLAG, JSON_REFERENCE_PROPERTY_FLAG, SERPROP_FALSE_ONLY_BIT, SERPROP_REFERENCE_PROPERTY_FLAG, SERPROP_MIXED_REFERENCE_PROPERTY_FLAG, NULL_ONLY_PROPERTY_TAG, TAGGED_SCALAR_PROPERTY_TAG};
use crate::codegen_support::source_method_adapters::{self, MethodAbiPlan, MethodKind};
use crate::names::{
    enum_case_symbol, function_variant_active_symbol, interface_method_wrapper_symbol, mangle_fqn,
    method_symbol, php_symbol_key, static_method_symbol, static_property_symbol,
};
use crate::parser::ast::Visibility;
use crate::types::checker::REFLECTION_CLASS_NAMES;
use crate::types::{ClassInfo, EnumInfo, FunctionSig, InterfaceInfo, PhpType};

use super::instanceof::{escaped_ascii, escaped_bytes};
use super::{NOT_SERIALIZABLE_BUILTIN_CLASSES, NOT_SERIALIZABLE_INTL_CLASSES};

/// Emits the startup state of the assertion directives the runtime restores at request start:
/// `_assert_startup_values` (six words, as `_assert_values` holds them) and
/// `_assert_startup_texts` (a pointer and a length per directive, a zero pointer for an
/// `assert.callback` nothing configured). They come from `--ini` / `elephc.toml`, which is why
/// they live in the program's data and not in the shared runtime object.
fn emit_assertion_startup_data(out: &mut String) {
    let values = crate::codegen_support::startup_assertion_values();
    let texts = crate::codegen_support::startup_assertion_texts();
    out.push_str(".globl _assert_startup_values\n_assert_startup_values:\n");
    for value in values {
        out.push_str(&format!("    .quad {value}\n"));
    }
    out.push_str(".globl _assert_startup_texts\n_assert_startup_texts:\n");
    for (index, text) in texts.iter().enumerate() {
        match text {
            Some(text) => out.push_str(&format!(
                "    .quad _assert_startup_text_{index}\n    .quad {}\n",
                text.len()
            )),
            None => out.push_str("    .quad 0\n    .quad 0\n"),
        }
    }
    for (index, text) in texts.iter().enumerate() {
        if let Some(text) = text {
            out.push_str(&format!(
                "_assert_startup_text_{index}:\n    .ascii \"{}\"\n",
                escaped_bytes(text.as_bytes())
            ));
        }
    }
    // The words that follow in the program's data need their alignment back.
    out.push_str(".p2align 3\n");
}

/// Emits the per-class "native SimpleXML storage" flag used by the user stream-wrapper
/// dispatch: php-src assigns the stream context resource before calling `stream_open`, and a
/// SimpleXML object rejects that write with its initialization Error.
fn emit_class_native_xml_table(
    out: &mut String,
    max_class_id: Option<u64>,
    class_name_by_id: &HashMap<u64, &String>,
    classes: &HashMap<String, ClassInfo>,
) {
    out.push_str(".globl _class_native_xml\n_class_native_xml:\n");
    match max_class_id {
        Some(max) => {
            for class_id in 0..=max {
                let native = class_name_by_id.get(&class_id).is_some_and(|name| {
                    crate::types::builtin_classes::has_native_dimensions(name, classes)
                });
                out.push_str(&format!("    .byte {}\n", u8::from(native)));
            }
        }
        None => out.push_str("    .byte 0\n"),
    }
}

/// Returns whether a declared property is compiler storage hidden from PHP enumeration.
fn class_property_is_hidden(class_name: &str, property: &str) -> bool {
    property.starts_with("__elephc_cursor_") ||
    elephc_builtin_contract::lookup_class(class_name)
        .is_some_and(|class| class.property_is_hidden(property))
}


const EVAL_REFLECTION_CLASS_FLAG_FINAL: u64 = 1;
const EVAL_REFLECTION_CLASS_FLAG_ABSTRACT: u64 = 2;
const EVAL_REFLECTION_CLASS_FLAG_INTERFACE: u64 = 4;
const EVAL_REFLECTION_CLASS_FLAG_READONLY: u64 = 32;
const EVAL_REFLECTION_CLASS_FLAG_INSTANTIABLE: u64 = 64;
const EVAL_REFLECTION_CLASS_FLAG_CLONEABLE: u64 = 128;
const EVAL_REFLECTION_CLASS_FLAG_INTERNAL: u64 = 256;
const EVAL_REFLECTION_CLASS_FLAG_ITERABLE: u64 = 1024;
const EVAL_REFLECTION_CLASS_SOURCE_LINE_MASK: u64 = 0x00ff_ffff;
const EVAL_REFLECTION_CLASS_SOURCE_START_SHIFT: u64 = 16;
const EVAL_REFLECTION_CLASS_SOURCE_END_SHIFT: u64 = 40;
const EVAL_REFLECTION_PROPERTY_FLAG_STATIC: u64 = 1;
const EVAL_REFLECTION_PROPERTY_FLAG_PUBLIC: u64 = 2;
const EVAL_REFLECTION_PROPERTY_FLAG_PROTECTED: u64 = 4;
const EVAL_REFLECTION_PROPERTY_FLAG_PRIVATE: u64 = 8;
const EVAL_REFLECTION_PROPERTY_FLAG_FINAL: u64 = 16;
const EVAL_REFLECTION_PROPERTY_FLAG_ABSTRACT: u64 = 32;
const EVAL_REFLECTION_PROPERTY_FLAG_READONLY: u64 = 64;
const EVAL_REFLECTION_PROPERTY_FLAG_HAS_DEFAULT_VALUE: u64 = 256;
const EVAL_REFLECTION_PROPERTY_FLAG_PROMOTED: u64 = 512;
const EVAL_REFLECTION_PROPERTY_FLAG_VIRTUAL: u64 = 1024;
const EVAL_REFLECTION_PROPERTY_FLAG_PROTECTED_SET: u64 = 2048;
const EVAL_REFLECTION_PROPERTY_FLAG_PRIVATE_SET: u64 = 4096;
const EVAL_REFLECTION_METHOD_FLAG_STATIC: u64 = 1;
const EVAL_REFLECTION_METHOD_FLAG_PUBLIC: u64 = 2;
const EVAL_REFLECTION_METHOD_FLAG_PROTECTED: u64 = 4;
const EVAL_REFLECTION_METHOD_FLAG_PRIVATE: u64 = 8;
const EVAL_REFLECTION_METHOD_FLAG_FINAL: u64 = 16;
const EVAL_REFLECTION_METHOD_FLAG_ABSTRACT: u64 = 32;
const EVAL_REFLECTION_METHOD_FLAG_PROPERTY_HOOK: u64 = 32768;
/// Set when the method is declared `function &m()` (or is a `&get` hook), which eval's
/// `ReflectionMethod::returnsReference()` reports. The bit is property-only in the member-flag
/// space, where it means private(set), so a method row can carry it without ambiguity.
const EVAL_REFLECTION_METHOD_FLAG_RETURNS_REFERENCE: u64 = 4096;
const EVAL_REFLECTION_METHOD_SOURCE_LINE_MASK: u64 = 0x00ff_ffff;
const EVAL_REFLECTION_METHOD_SOURCE_START_SHIFT: u64 = 16;
const EVAL_REFLECTION_METHOD_SOURCE_END_SHIFT: u64 = 40;

/// Emit the user-dependent data section — globals, statics, class metadata.
/// This changes per program and cannot be cached.
pub(crate) fn emit_runtime_data_user(
    global_var_names: &HashSet<String>,
    static_vars: &HashMap<(String, String), PhpType>,
    functions: &HashMap<String, FunctionSig>,
    function_variant_groups: &HashSet<String>,
    interfaces: &HashMap<String, InterfaceInfo>,
    interface_names: &[String],
    trait_names: &[String],
    declared_trait_uses: &HashMap<String, Vec<String>>,
    declared_trait_source_lines: &HashMap<String, u32>,
    declared_class_source_files: &HashMap<String, String>,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
    enums: &HashMap<String, EnumInfo>,
    property_initializer_ids: &HashSet<u64>,
    allowed_class_names: Option<&HashSet<String>>,
    emit_eval_reflection_metadata: bool,
    source_path: Option<&str>,
    target: Target,
) -> Result<String, String> {
    let mut out = String::new();

    let mut sorted_globals: Vec<&String> = global_var_names.iter().collect();
    sorted_globals.sort();
    for name in sorted_globals {
        out.push_str(&comm_directive(&format!("_gvar_{}", name), 16, target));
    }

    let mut sorted_statics: Vec<&(String, String)> = static_vars.keys().collect();
    sorted_statics.sort();
    for (func_name, var_name) in sorted_statics {
        out.push_str(&comm_directive(
            &format!("_static_{}_{}", mangle_fqn(func_name), var_name),
            16,
            target,
        ));
        out.push_str(&comm_directive(
            &format!("_static_{}_{}_init", mangle_fqn(func_name), var_name),
            8,
            target,
        ));
    }

    let mut static_property_symbols = HashSet::default();
    for (class_name, class_info) in classes {
        if allowed_class_names.is_some_and(|allowed| !allowed.contains(class_name)) {
            continue;
        }
        for (property_name, _) in &class_info.static_properties {
            let declaring_class = class_info
                .static_property_declaring_classes
                .get(property_name)
                .map(String::as_str)
                .unwrap_or(class_name.as_str());
            static_property_symbols.insert(static_property_symbol(declaring_class, property_name));
        }
    }
    let mut static_property_symbols: Vec<String> = static_property_symbols.into_iter().collect();
    static_property_symbols.sort();
    for symbol in static_property_symbols {
        out.push_str(&comm_directive(&symbol,
            crate::codegen_support::runtime::reference_cells::STATIC_BINDING_BYTES, target));
    }

    let mut sorted_enum_names: Vec<&String> = enums.keys().collect();
    sorted_enum_names.sort();
    for enum_name in &sorted_enum_names {
        let Some(enum_info) = enums.get(*enum_name) else {
            continue;
        };
        for case in &enum_info.cases {
            out.push_str(&comm_directive(
                &enum_case_symbol(*enum_name, &case.name),
                8,
                target,
            ));
        }
    }

    let mut sorted_interfaces: Vec<(&String, &InterfaceInfo)> = interfaces.iter().collect();
    sorted_interfaces.sort_by_key(|(_, interface_info)| interface_info.interface_id);
    let all_class_id_by_name: HashMap<String, u64> = classes
        .iter()
        .map(|(name, class_info)| (name.clone(), class_info.class_id))
        .collect();
    let mut sorted_classes: Vec<(&String, &ClassInfo)> = classes.iter().collect();
    if let Some(allowed_class_names) = allowed_class_names {
        sorted_classes.retain(|(class_name, _)| allowed_class_names.contains(*class_name));
    }
    sorted_classes.sort_by_key(|(_, class_info)| class_info.class_id);
    let class_id_by_name: HashMap<String, u64> = sorted_classes
        .iter()
        .map(|(name, class_info)| ((*name).clone(), class_info.class_id))
        .collect();
    let class_info_by_id: HashMap<u64, &ClassInfo> = sorted_classes
        .iter()
        .map(|(_, class_info)| (class_info.class_id, *class_info))
        .collect();
    let class_name_by_id: HashMap<u64, &String> = sorted_classes
        .iter()
        .map(|(name, class_info)| (class_info.class_id, *name))
        .collect();
    // What PHP code observes, which differs from the compiled name only for an instantiation of
    // a PHPDoc class template (`ClassInfo::php_name`).
    let class_visible_name_by_id: HashMap<u64, &String> = sorted_classes
        .iter()
        .map(|(name, class_info)| (class_info.class_id, class_info.php_name.as_ref().unwrap_or(*name)))
        .collect();
    let max_class_id = sorted_classes.iter().map(|(_, class_info)| class_info.class_id).max();

    out.push_str(".data\n");
    out.push_str(".p2align 3\n");
    emit_callable_function_data(&mut out, functions, function_variant_groups);
    out.push_str(".p2align 3\n");
    super::instanceof::emit_instanceof_target_lookup_data(&mut out, &sorted_interfaces, &sorted_classes);
    emit_class_name_lookup_data(&mut out, max_class_id, &class_visible_name_by_id, &class_name_by_id);
    // The marker interface (`interface id + 1`, `0` for none) a monomorphized PHPDoc template
    // answers `instanceof` for: `$b instanceof $a` across two instantiations tests the class
    // php knows, not the instantiation.
    let marker_by_class_id: HashMap<u64, u64> = sorted_classes
        .iter()
        .filter_map(|(_, class_info)| {
            let written = class_info.php_name.as_deref()?;
            let marker = interfaces.get(written)?;
            Some((class_info.class_id, marker.interface_id + 1))
        })
        .collect();
    out.push_str(".p2align 3\n.globl _class_template_marker_entries\n_class_template_marker_entries:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            out.push_str(&format!(
                "    .quad {}\n",
                marker_by_class_id.get(&class_id).copied().unwrap_or(0)
            ));
        }
    } else {
        out.push_str("    .quad 0\n");
    }
    emit_ffi_dump_name_data(&mut out, classes);
    super::throwable_previous::emit_previous_slots(&mut out, max_class_id, &class_info_by_id);
    emit_class_native_xml_table(&mut out, max_class_id, &class_name_by_id, classes);
    let weak_map_retire = classes.get("WeakMap")
        .filter(|class| class.is_internal)
        .map(|class| source_static_vtable_entry(class, "__elephc_retire", classes))
        .transpose()?.unwrap_or_else(|| "0".to_string());
    out.push_str(&format!(".p2align 3\n.globl _weak_map_key_retire_fn\n_weak_map_key_retire_fn:\n    .quad {weak_map_retire}\n"));
    emit_name_lookup_data(
        &mut out,
        "_interface_names_count",
        "_interface_names",
        "_interface_name",
        interface_names,
    );
    emit_name_lookup_data(
        &mut out,
        "_trait_names_count",
        "_trait_names",
        "_trait_name",
        trait_names,
    );
    let enum_names: Vec<String> = sorted_enum_names.iter().map(|name| (*name).clone()).collect();
    emit_name_lookup_data(
        &mut out,
        "_enum_names_count",
        "_enum_names",
        "_enum_name",
        &enum_names,
    );

    // Per-program class id of the built-in `Fiber` class. The fiber runtime
    // checks this against the receiver's class_id in __rt_object_free_deep so
    // that a Fiber being garbage-collected releases its 256 KB stack instead
    // of leaking it. Defaults to u64::MAX when Fiber is not in scope (which
    // never happens in practice — Fiber is always injected as a built-in).
    let fiber_class_id = all_class_id_by_name
        .get("Fiber")
        .copied()
        .unwrap_or(u64::MAX);
    out.push_str(".globl _fiber_class_id\n_fiber_class_id:\n");
    out.push_str(&format!("    .quad {}\n", fiber_class_id));

    let fiber_error_class_id = all_class_id_by_name
        .get("FiberError")
        .copied()
        .unwrap_or(u64::MAX);
    out.push_str(".globl _fiber_error_class_id\n_fiber_error_class_id:\n");
    out.push_str(&format!("    .quad {}\n", fiber_error_class_id));

    let generator_class_id = all_class_id_by_name
        .get("Generator")
        .copied()
        .unwrap_or(u64::MAX);
    out.push_str(".globl _generator_class_id\n_generator_class_id:\n");
    out.push_str(&format!("    .quad {}\n", generator_class_id));

    for (symbol, class_name) in [
        ("_spl_dll_class_id", "SplDoublyLinkedList"),
        ("_spl_stack_class_id", "SplStack"),
        ("_spl_queue_class_id", "SplQueue"),
        ("_spl_fixed_array_class_id", "SplFixedArray"),
        ("_spl_exception_class_id", "Exception"),
        ("_spl_error_class_id", "Error"),
        ("_spl_logic_exception_class_id", "LogicException"),
        ("_spl_runtime_exception_class_id", "RuntimeException"),
        ("_spl_out_of_range_exception_class_id", "OutOfRangeException"),
        ("_spl_out_of_bounds_exception_class_id", "OutOfBoundsException"),
        ("_spl_invalid_argument_exception_class_id", "InvalidArgumentException"),
        ("_spl_type_error_class_id", "TypeError"),
        ("_error_exception_class_id", "ErrorException"),
        ("_weak_reference_class_id", "WeakReference"),
        ("_weak_map_class_id", "WeakMap"),
        ("_spl_value_error_class_id", "ValueError"),
        ("_spl_arithmetic_error_class_id", "ArithmeticError"),
        ("_spl_reflection_exception_class_id", "ReflectionException"),
        // Emitted for the `intdiv($a, 0)` / `$a % 0` zero-divisor guards, which
        // raise reference PHP's catchable DivisionByZeroError from codegen with
        // no EIR class reference to hang the id off.
        ("_spl_division_by_zero_error_class_id", "DivisionByZeroError"),
        // Emitted for the `new $c(...)` arity refusals. The checker rejects a
        // static `new C()` that passes too few arguments, but `new $c()` names
        // its class in a VALUE, so the refusal has to be raised at run time and
        // has no EIR class reference to hang the id off either.
        ("_spl_argument_count_error_class_id", "ArgumentCountError"),
        // Emitted for the runtime `newInstanceWithoutConstructor()` guard on internal-final
        // classes (the URI surface), whose dynamic class name has no EIR class reference.
        ("_reflection_exception_class_id", "ReflectionException"),
        // Emitted for `__rt_assert`, which raises a failing assertion's AssertionError.
        ("_assertion_error_class_id", "AssertionError"),
    ] {
        let class_id = all_class_id_by_name
            .get(class_name)
            .copied()
            .unwrap_or(u64::MAX);
        out.push_str(&format!(".globl {}\n{}:\n", symbol, symbol));
        out.push_str(&format!("    .quad {}\n", class_id));
    }

    // `__rt_assert` throws a Throwable description: it tells one apart with this interface id.
    let throwable_interface_id = interfaces.get("Throwable").map_or(u64::MAX, |info| info.interface_id);
    out.push_str(".globl _throwable_interface_id\n_throwable_interface_id:\n");
    out.push_str(&format!("    .quad {}\n", throwable_interface_id));
    emit_assertion_startup_data(&mut out);

    out.push_str(".globl _interface_count\n_interface_count:\n");
    out.push_str(&format!("    .quad {}\n", sorted_interfaces.len()));
    out.push_str(".globl _interface_method_ptrs\n_interface_method_ptrs:\n");
    for (_, interface_info) in &sorted_interfaces {
        out.push_str(&format!(
            "    .quad _interface_methods_{}\n",
            interface_info.interface_id
        ));
    }

    out.push_str(".globl _class_interface_ptrs\n_class_interface_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_interfaces_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_interfaces_missing\n");
            }
        }
    }
    emit_interface_ancestor_tables(&mut out, interfaces, &sorted_interfaces);

    // PHP-visible interface metadata. FFI\CData keeps its ArrayAccess/Countable/Iterator
    // interfaces for the compiler's own dispatch, but php-src uses internal handlers there:
    // `instanceof` and reflection must not see them. The full `_class_interfaces` tables above
    // stay authoritative for count/foreach/offset dispatch.
    out.push_str(".globl _class_php_interface_ptrs\n_class_php_interface_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_php_interfaces_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_interfaces_missing\n");
            }
        }
    }

    // Per-class JSON descriptor pointer table — used by __rt_json_encode_object
    // to walk public properties and dispatch JsonSerializable when present.
    out.push_str(".globl _class_json_desc_ptrs\n_class_json_desc_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_json_desc_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_json_desc_missing\n");
            }
        }
    }

    // Per-class var_dump descriptor pointer table — used by
    // `__rt_var_dump_object` to walk EVERY declared property, not just the
    // public subset the JSON descriptor carries, and with PHP's rendered
    // `["p":protected]` key text instead of serialize's NUL-mangled key.
    out.push_str(".globl _class_vd_desc_ptrs\n_class_vd_desc_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_vd_desc_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_vd_desc_missing\n");
            }
        }
    }

    // Per-class print_r / var_export descriptor pointer table — read by
    // `__rt_print_r_object` and by the `__elephc_object_prop_*` prelude helpers.
    // Same rows as `_class_vd_desc_ptrs`, different key spellings.
    out.push_str(".globl _class_prop_desc_ptrs\n_class_prop_desc_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_prop_desc_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_prop_desc_missing\n");
            }
        }
    }

    // Per-class enum tables. `_class_enum_kinds` is 0 for an ordinary class and
    // 1/2/3 for a pure / int-backed / string-backed enum — `print_r` prints
    // `E Enum`, `E Enum:int` and `E Enum:string` respectively, and `var_dump` /
    // `var_export` only need the non-zero test. `_class_enum_name_offsets` is the
    // byte offset of the enum's `name` property slot inside the instance (`-1`
    // for a non-enum), which is where the case name every renderer prints lives.
    // Both are indexed by the same class id as every other per-class table, so an
    // enum instance is recognized from its object header alone.
    out.push_str(".globl _class_enum_kinds\n_class_enum_kinds:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let kind = class_name_by_id
                .get(&class_id)
                .and_then(|class_name| enums.get(*class_name))
                .map(|enum_info| match &enum_info.backing_type {
                    Some(PhpType::Int) => 2u64,
                    Some(PhpType::Str) => 3u64,
                    _ => 1u64,
                })
                .unwrap_or(0);
            out.push_str(&format!("    .quad {}\n", kind));
        }
    }

    out.push_str(".globl _class_enum_name_offsets\n_class_enum_name_offsets:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let offset = match (
                class_name_by_id.get(&class_id),
                class_info_by_id.get(&class_id),
            ) {
                (Some(class_name), Some(class_info)) if enums.contains_key(*class_name) => {
                    enum_case_property_offset(class_info, "name")
                }
                _ => -1,
            };
            out.push_str(&format!("    .quad {}\n", offset));
        }
    }

    // Backed JSON enum values use the checked layout instead of assuming a slot order.
    out.push_str(".globl _class_enum_value_offsets\n_class_enum_value_offsets:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let offset = match (
                class_name_by_id.get(&class_id),
                class_info_by_id.get(&class_id),
            ) {
                (Some(class_name), Some(class_info))
                    if enums.get(*class_name).is_some_and(|info| info.backing_type.is_some()) =>
                {
                    enum_case_property_offset(class_info, "value")
                }
                _ => -1,
            };
            out.push_str(&format!("    .quad {}\n", offset));
        }
    }

    // JsonException's class_id is consulted by __rt_json_throw_error when
    // JSON_THROW_ON_ERROR is set — it allocates an instance of this class
    // and routes it through the normal exception machinery.
    let json_exception_class_id = classes
        .get("JsonException")
        .map(|info| info.class_id as i64)
        .unwrap_or(-1);
    out.push_str(&format!(
        ".globl _json_exception_class_id\n_json_exception_class_id:\n    .quad {}\n",
        json_exception_class_id,
    ));

    // TWO SENTINELS, BECAUSE THEY MEAN OPPOSITE THINGS. `__rt_exception_matches` walks this table
    // from the thrown class upwards, and a slot that is not a parent id ends the walk. Until this
    // distinction existed, one value ended it three ways: a class with no parent (a genuine root,
    // where stopping is the right answer), a hole in the id space, and a class whose PARENT was
    // never emitted. The last two are broken chains, and collapsing them onto the first is how a
    // `catch (Exception $e)` silently fails to match a thrown JsonException — the walk reaches
    // for an ancestor that is not there and reports, in good faith, no match.
    //
    // `-1` still means "root, stop and report no match". `-2` means "the metadata this walk needs
    // was never emitted", and the helper aborts on it. Nothing should ever produce a `-2` walk
    // today: `crate::codegen_support::emitted_classes` seeds the whole throwable hierarchy for
    // exactly this reason. The sentinel is what lets a future gate there fail loudly instead of
    // quietly, which is the precondition for narrowing that seeding at all.
    const CLASS_PARENT_ROOT: i64 = -1;
    const CLASS_PARENT_ABSENT: i64 = -2;
    out.push_str(".globl _class_parent_ids\n_class_parent_ids:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let parent_id = match class_info_by_id.get(&class_id) {
                // A hole in the id space: nothing was emitted under this id at all.
                None => CLASS_PARENT_ABSENT.to_string(),
                Some(class_info) => match class_info.parent.as_ref() {
                    None => CLASS_PARENT_ROOT.to_string(),
                    Some(parent_name) => match class_id_by_name.get(parent_name) {
                        Some(id) => id.to_string(),
                        // The chain is broken: this class has a parent, but it was not emitted.
                        None => CLASS_PARENT_ABSENT.to_string(),
                    },
                },
            };
            out.push_str(&format!("    .quad {}\n", parent_id));
        }
    }

    // One 16-byte row per class id: the byte offset of the per-instance dynamic-property hash
    // when an UNDECLARED name addresses it (`dynamic_property_hash_is_name_addressable`), else 0,
    // then 1 when php reports the creation of such a property as deprecated. A Mixed-receiver
    // write of a literal name reads this row once instead of growing one inline arm per class at
    // every site (`lower_mixed_named_prop_set`). The offset mirrors
    // `lower_inst::objects::allocation_clone::dynamic_property_hash_offset`. `stdClass` keeps 0:
    // its writes stay on the dedicated helper.
    out.push_str(".globl _class_dyn_hash_rows\n_class_dyn_hash_rows:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let (offset, deprecated) =
                match (class_info_by_id.get(&class_id), class_name_by_id.get(&class_id)) {
                    (Some(class_info), Some(class_name))
                        if class_info.dynamic_property_hash_is_name_addressable()
                            && !crate::types::checker::builtin_stdclass::is_stdclass(class_name) =>
                    {
                        (
                            8 + class_info.properties.len() * 16,
                            class_info.dynamic_property_creation_is_deprecated() as usize,
                        )
                    }
                    _ => (0, 0),
                };
            out.push_str(&format!("    .quad {}\n    .quad {}\n", offset, deprecated));
        }
    }

    out.push_str(".globl _class_object_payload_sizes\n_class_object_payload_sizes:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let payload_size =
                match (class_info_by_id.get(&class_id), class_name_by_id.get(&class_id)) {
                    (Some(class_info), Some(class_name)) => {
                        class_object_payload_size(class_name, class_info)
                    }
                    _ => 0,
                };
            out.push_str(&format!("    .quad {}\n", payload_size));
        }
    }

    // Construction metadata is allocation storage, not a declared property or dynamic hash.
    for (symbol, allocation_size) in [("_class_throwable_line_offsets", false), ("_class_object_allocation_sizes", true)] {
        out.push_str(&format!(".globl {symbol}\n{symbol}:\n"));
        if let Some(max_class_id) = max_class_id {
            for class_id in 0..=max_class_id {
                let word = match (class_info_by_id.get(&class_id), class_name_by_id.get(&class_id)) {
                    (Some(class), Some(name)) => {
                        let offset = crate::codegen_support::throwable_layout::ordinary_creation_line_offset(name, classes);
                        if allocation_size {
                            class_object_payload_size(name, class)
                        } else { offset.unwrap_or(0) }
                    }
                    _ => 0,
                };
                out.push_str(&format!("    .quad {word}\n"));
            }
        }
    }

    out.push_str(".globl _class_object_dynamic_prop_flags\n_class_object_dynamic_prop_flags:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let flag = match (class_info_by_id.get(&class_id), class_name_by_id.get(&class_id)) {
                (Some(class_info), Some(class_name)) => {
                    u8::from(class_uses_dynamic_property_tail(class_name, class_info))
                }
                _ => 0,
            };
            out.push_str(&format!("    .quad {}\n", flag));
        }
    }

    // Per-class flag: does an instance slot belong to a private ancestor property that a
    // same-named descendant declaration hides? A scoped `__rt_object_to_hash` projection
    // then keeps the FIRST row it sees under one bare name, because php resolves that
    // name to the scope's own private property, which the layout always places first.
    out.push_str(".globl _class_hidden_private_slot_flags\n_class_hidden_private_slot_flags:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let flag = class_info_by_id.get(&class_id).map_or(0, |class_info| {
                u8::from(
                    (0..class_info.properties.len())
                        .any(|index| class_info.property_slot_is_hidden(index)),
                )
            });
            out.push_str(&format!("    .quad {}\n", flag));
        }
    }

    // Per-class "the dump walkers append the dynamic-property tail" flags, read by
    // `__rt_obj_dump_dyn_props`. A class carries the tail exactly when the flag above is
    // set, EXCEPT when `__debugInfo()` folded into a projection: PHP then prints only the
    // returned array, so the dynamic properties must stay out of the dump as well.
    out.push_str(".globl _class_dump_dyn_prop_flags\n_class_dump_dyn_prop_flags:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let flag = match (class_info_by_id.get(&class_id), class_name_by_id.get(&class_id)) {
                (Some(class_info), Some(class_name)) => u8::from(
                    class_uses_dynamic_property_tail(class_name, class_info)
                        && (var_dump_debug_info_projection(class_info).is_none()
                            || class_contract_dumps_dynamic_first(class_name)),
                ),
                _ => 0,
            };
            out.push_str(&format!("    .quad {}\n", flag));
        }
    }

    // Per-class "render the dynamic-property tail before the projected rows" flags.
    // PHP's GMP debug info duplicates the property table first and appends `num` after it.
    out.push_str(".globl _class_dump_dyn_first\n_class_dump_dyn_first:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let flag = class_name_by_id
                .get(&class_id)
                .is_some_and(|class_name| class_contract_dumps_dynamic_first(class_name));
            out.push_str(&format!("    .quad {}\n", u8::from(flag)));
        }
    }

    out.push_str(".globl _class_reflection_public_cast_flags\n_class_reflection_public_cast_flags:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let flag = class_name_by_id
                .get(&class_id)
                .is_some_and(|class_name| REFLECTION_CLASS_NAMES.contains(&class_name.as_str()));
            out.push_str(&format!("    .quad {}\n", u8::from(flag)));
        }
    }

    out.push_str(".globl _class_gc_desc_count\n_class_gc_desc_count:\n");
    out.push_str(&format!(
        "    .quad {}\n",
        max_class_id.map_or(0, |class_id| class_id + 1)
    ));
    out.push_str(".globl _class_gc_desc_ptrs\n_class_gc_desc_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_gc_desc_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_gc_desc_missing\n");
            }
        }
    }

    out.push_str(".globl _class_vtable_ptrs\n_class_vtable_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_vtable_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_vtable_missing\n");
            }
        }
    }

    out.push_str(".globl _class_source_vtable_ptrs\n_class_source_vtable_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_source_vtable_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_vtable_missing\n");
            }
        }
    }

    // Per-class destructor symbol table — consulted by __rt_call_object_destructor
    // (invoked at the top of __rt_object_free_deep) to run a class's PHP
    // __destruct before its storage is freed. Each entry resolves through the
    // implementing class so an inherited destructor dispatches to the ancestor's
    // emitted method symbol; `0` means the class and its ancestors declare no
    // __destruct, so no destructor call is made.
    out.push_str(".globl _class_destruct_count\n_class_destruct_count:\n");
    out.push_str(&format!(
        "    .quad {}\n",
        max_class_id.map_or(0, |class_id| class_id + 1)
    ));
    out.push_str(".globl _class_destruct_ptrs\n_class_destruct_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        let destruct_key = php_symbol_key("__destruct");
        for class_id in 0..=max_class_id {
            let entry = match class_info_by_id.get(&class_id) {
                Some(_) if all_class_id_by_name.get("Fiber") == Some(&class_id)
                    || all_class_id_by_name.get("Generator") == Some(&class_id) =>
                    "__rt_coroutine_force_close".to_string(),
                Some(class_info) => source_instance_method_entry(
                    class_info,
                    &destruct_key,
                    classes,
                )?,
                None => "0".to_string(),
            };
            out.push_str(&format!("    .quad {}\n", entry));
        }
    }

    // Dense class-id-indexed __toString table for runtime string coercions that
    // cannot know the concrete class during EIR lowering (notably
    // unserialize()'s allowed_classes values).
    out.push_str(".globl _class_tostring_count\n_class_tostring_count:\n");
    out.push_str(&format!(
        "    .quad {}\n",
        max_class_id.map_or(0, |class_id| class_id + 1)
    ));
    out.push_str(".globl _class_tostring_ptrs\n_class_tostring_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        let tostring_key = php_symbol_key("__toString");
        for class_id in 0..=max_class_id {
            let entry = match class_info_by_id.get(&class_id) {
                Some(class_info) => source_instance_method_entry(
                    class_info,
                    &tostring_key,
                    classes,
                )?,
                None => "0".to_string(),
            };
            out.push_str(&format!("    .quad {}\n", entry));
        }
    }

    // Dense class-id-indexed `__debugInfo()` table consulted by the var_dump / print_r object
    // walkers. An entry is filled only for user classes whose `__debugInfo()` the static fold above
    // could not reduce to descriptor rows (see `runtime_debug_info_entry`); `0` keeps the walkers
    // on the descriptor rows, so classes without the method pay one table probe and nothing else.
    out.push_str(".globl _class_debuginfo_ptrs\n_class_debuginfo_ptrs:\n");
    let mut any_runtime_debug_info = false;
    let mut void_debug_info = Vec::new();
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let (entry, returns_nothing) = match class_info_by_id.get(&class_id) {
                Some(class_info) => runtime_debug_info_entry(
                    class_name_by_id
                        .get(&class_id)
                        .map(|name| name.as_str())
                        .unwrap_or(""),
                    class_info,
                    classes,
                )?,
                None => ("0".to_string(), false),
            };
            any_runtime_debug_info |= entry != "0";
            void_debug_info.push(u8::from(returns_nothing));
            out.push_str(&format!("    .quad {}\n", entry));
        }
    }
    // Parallel byte table: 1 when that `__debugInfo()` returns nothing (an untyped body that only
    // throws, or falls off its end). Its result register then holds no value, and the fetch reads
    // it as PHP's null instead.
    out.push_str(".globl _class_debuginfo_void\n_class_debuginfo_void:\n");
    for flag in &void_debug_info {
        out.push_str(&format!("    .byte {}\n", flag));
    }
    out.push_str("    .p2align 3\n");
    // Program-wide fact for `print_r`: when any class computes `__debugInfo()` at run time, an echo
    // `print_r` renders into the capture buffer first (a fatal inside the walk then discards the
    // partial text, like PHP's smart_str). Programs without such a class keep streaming.
    out.push_str(&format!(
        ".globl _debuginfo_any\n_debuginfo_any:\n    .quad {}\n",
        u8::from(any_runtime_debug_info)
    ));

    // Dense class-id-indexed interface-method tables for the runtime helpers that meet an object
    // only as a boxed `Mixed` and so cannot know its class during EIR lowering: `count($m)` reaches
    // `__rt_mixed_count` and `$m[$k]` reaches `__rt_mixed_array_get` (`unset()` of such an offset
    // reaches `__rt_mixed_object_offset_unset`). Both answered for a short
    // hard-coded ladder of RUNTIME-NATIVE SPL classes and returned 0 / null for everything else, so
    // a `Countable`/`ArrayAccess` written in PHP — the synthetic builtins like `ArrayObject`
    // included — was skipped in silence.
    //
    // An entry is filled only when all three hold, and is `0` otherwise so the helper keeps its
    // previous answer:
    //   - the class DECLARES the interface. A class that merely owns a `count` method must keep
    //     PHP's refusal rather than start answering.
    //   - the method resolves through its implementing class, so an inherited one dispatches to the
    //     ancestor's emitted symbol.
    //   - the method's return REPRESENTATION is the one the helper returns. `count` hands back a
    //     bare integer and `offsetGet` an owned `Mixed*`; a method typed otherwise would have its
    //     pointer read as an integer, or its payload read as a cell.
    out.push_str(".globl _class_iface_method_count\n_class_iface_method_count:\n");
    out.push_str(&format!(
        "    .quad {}\n",
        max_class_id.map_or(0, |class_id| class_id + 1)
    ));
    for (table, interface, method, returns) in [
        ("_class_count_ptrs", "Countable", "count", PhpType::Int),
        ("_class_offsetget_ptrs", "ArrayAccess", "offsetGet", PhpType::Mixed),
        ("_class_offsetset_ptrs", "ArrayAccess", "offsetSet", PhpType::Void),
        ("_class_offsetunset_ptrs", "ArrayAccess", "offsetUnset", PhpType::Void),
    ] {
        out.push_str(&format!(".globl {table}\n{table}:\n"));
        if let Some(max_class_id) = max_class_id {
            for class_id in 0..=max_class_id {
                let native = match method {
                    "offsetGet" => Some(elephc_builtin_contract::ObjectDimension::Get),
                    "offsetSet" => Some(elephc_builtin_contract::ObjectDimension::Set),
                    "offsetUnset" => Some(elephc_builtin_contract::ObjectDimension::Unset),
                    _ => None,
                }.and_then(|op| class_name_by_id.get(&class_id).and_then(|name|
                    crate::types::builtin_classes::native_dimension_method(name, op, classes)));
                let method_key = php_symbol_key(native.unwrap_or(method));
                let entry = class_info_by_id
                    .get(&class_id)
                    .filter(|class_info| {
                        (class_info.interfaces.iter().any(|name| name.eq_ignore_ascii_case(interface))
                            || (interface == "ArrayAccess" && class_name_by_id.get(&class_id)
                                .is_some_and(|name| crate::types::builtin_classes::has_native_dimensions(name, classes))))
                            && class_info
                                .methods
                                .get(&method_key)
                                .is_some_and(|sig| {
                                    let ret = sig.return_type.codegen_repr();
                                    ret == returns
                                        || (method == "offsetGet"
                                            && raw_value_return_tag(&ret, sig.by_ref_return) != 0)
                                        || (interface == "Countable"
                                            && method == "count"
                                            && matches!(
                                                ret,
                                                PhpType::Bool
                                                    | PhpType::Float
                                                    | PhpType::Str
                                                    | PhpType::Mixed
                                            ))
                                })
                    })
                    .map(|class_info| {
                        // `count()` hands back a bare integer, but the tentative Countable
                        // contract lets a subclass return any scalar under
                        // `#[ReturnTypeWillChange]`. Route every non-int/bool representation
                        // through the adapter that applies PHP's int coercion.
                        let coerced_count = interface == "Countable"
                            && method == "count"
                            && class_info.methods.get(&method_key).is_some_and(|sig| {
                                matches!(
                                    sig.return_type.codegen_repr(),
                                    PhpType::Float | PhpType::Str | PhpType::Mixed
                                )
                            });
                        if coerced_count {
                            Ok(format!("_count_int_wrap_{}", class_info.class_id))
                        } else {
                            source_instance_method_entry(class_info, &method_key, classes)
                        }
                    })
                    .transpose()?
                    .unwrap_or_else(|| "0".to_string());
                out.push_str(&format!("    .quad {}\n", entry));
            }
        }
    }
    // The raw return shape of each class's `offsetGet()` (runtime value tag + 1; 0 = a boxed
    // Mixed cell), read by `__rt_mixed_array_get` to box a narrowed return. Symfony's
    // `FormView::offsetGet(): self` returns a bare object; it was left out of the table above, so
    // `$view['title']` on a boxed FormView raised "Cannot use object of type FormView as array"
    // and every demo form page died.
    out.push_str(".globl _class_offsetget_ret_tags\n_class_offsetget_ret_tags:\n");
    if let Some(max_class_id) = max_class_id {
        let method_key = php_symbol_key("offsetGet");
        for class_id in 0..=max_class_id {
            let tag = class_info_by_id
                .get(&class_id)
                .filter(|class_info| {
                    class_info
                        .interfaces
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case("ArrayAccess"))
                })
                .and_then(|class_info| class_info.methods.get(&method_key))
                .map(|sig| raw_value_return_tag(&sig.return_type.codegen_repr(), sig.by_ref_return))
                .unwrap_or(0);
            out.push_str(&format!("    .quad {}\n", tag));
        }
    }

    out.push_str(".globl _class_offsetget_forwrite_ptrs\n_class_offsetget_forwrite_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let entry = class_name_by_id.get(&class_id)
                .and_then(|name| crate::types::builtin_classes::spl_storage_write_fetch_owner(name, classes))
                .map(|owner| source_instance_method_entry(owner, "__elephc_fetch_for_write", classes))
                .transpose()?.unwrap_or_else(|| "0".into());
            out.push_str(&format!("    .quad {entry}\n"));
        }
    }

    // Native property projections retain PHP's own interface membership.
    for (table, methods) in [
        ("_class_array_projection_ptrs", &["__elephc_array"][..]),
        ("_class_debug_projection_ptrs", &["__elephc_debug_info", "__elephc_debug_projection"][..]),
    ] {
        out.push_str(&format!(".globl {table}\n{table}:\n"));
        if let Some(max_class_id) = max_class_id {
            for class_id in 0..=max_class_id {
                for method in methods {
                    let key = php_symbol_key(method);
                    let entry = class_name_by_id.get(&class_id)
                        .filter(|name| crate::types::builtin_classes::has_native_dimensions(name, classes))
                        .and_then(|name| classes.get(*name))
                        .filter(|info| info.methods.contains_key(&key))
                        .map(|info| source_instance_method_entry(info, &key, classes))
                        .transpose()?.unwrap_or_else(|| "0".into());
                    out.push_str(&format!("    .quad {entry}\n"));
                }
            }
        }
    }

    // Per-class serialize-magic symbol tables — consulted by __rt_serialize_object
    // and __rt_unser_at_object. Each is a dense class_id-indexed table whose entry
    // resolves through the implementing class (so an inherited magic method
    // dispatches to the ancestor's emitted symbol); `0` means the class and its
    // ancestors declare no such method. `__serialize`/`__sleep` customise how an
    // object is written; `__unserialize`/`__wakeup` customise how it is restored.
    for (table, method) in [
        ("_class_serialize_ptrs", "__serialize"),
        ("_class_unserialize_ptrs", "__unserialize"),
        ("_class_sleep_ptrs", "__sleep"),
        ("_class_wakeup_ptrs", "__wakeup"),
        ("_class_serializable_serialize_ptrs", "serialize"),
        ("_class_serializable_unserialize_ptrs", "unserialize"),
    ] {
        out.push_str(&format!(".globl {table}\n{table}:\n"));
        if let Some(max_class_id) = max_class_id {
            for class_id in 0..=max_class_id {
                let legacy_gmp = class_name_by_id
                    .get(&class_id)
                    .is_some_and(|name| name.eq_ignore_ascii_case("GMP"));
                if table.starts_with("_class_serializable_") {
                    let active = class_info_by_id.get(&class_id).is_some_and(|class| {
                        class.interfaces.iter().any(|name| name.eq_ignore_ascii_case("Serializable"))
                            && (method != "serialize" || !class.methods.contains_key("__serialize"))
                    }) || (legacy_gmp && method == "unserialize");
                    if !active { out.push_str("    .quad 0\n"); continue; }
                }
                let method = if legacy_gmp && method == "unserialize" {
                    "__elephc_legacy_unserialize"
                } else {
                    method
                };
                let method_key = php_symbol_key(method);
                // A class PHP refuses to serialize routes `__serialize` to the throwing helper,
                // so the denial holds wherever the object is found: nested in an array, behind
                // `mixed`, or reached through a subclass that declares its own `__serialize`.
                // The unserialize side refuses by wire name instead (see below), before any
                // object exists.
                let denied = table == "_class_serialize_ptrs"
                    && class_name_by_id
                        .get(&class_id)
                        .is_some_and(|name| class_serialization_denied(name, classes));
                if denied {
                    out.push_str("    .quad __rt_throw_serialization_denied\n");
                    continue;
                }
                let entry = class_info_by_id
                    .get(&class_id)
                    .map(|class_info| source_instance_method_entry(class_info, &method_key, classes))
                    .transpose()?
                    .unwrap_or_else(|| "0".to_string());
                out.push_str(&format!("    .quad {}\n", entry));
            }
        }
    }

    for method in ["serialize", "unserialize"] {
        out.push_str(&format!(".globl _class_serializable_{method}_return_abi\n_class_serializable_{method}_return_abi:\n"));
        if let Some(max_class_id) = max_class_id {
            for class_id in 0..=max_class_id {
                let method_key = if method == "unserialize"
                    && class_name_by_id
                        .get(&class_id)
                        .is_some_and(|name| name.eq_ignore_ascii_case("GMP"))
                {
                    "__elephc_legacy_unserialize"
                } else {
                    method
                };
                let representation = class_info_by_id.get(&class_id)
                    .and_then(|class| class.methods.get(method_key))
                    .map_or(super::SerializableReturnAbi::Null, |signature| super::SerializableReturnAbi::of(&signature.return_type));
                out.push_str(&format!("    .quad {}\n", representation as u8));
            }
        }
    }
    out.push_str(".globl _class_serializable_unserialize_boxed\n_class_serializable_unserialize_boxed:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let method_key = if class_name_by_id
                .get(&class_id)
                .is_some_and(|name| name.eq_ignore_ascii_case("GMP"))
            {
                "__elephc_legacy_unserialize"
            } else {
                "unserialize"
            };
            let boxed = class_info_by_id.get(&class_id)
                .and_then(|class| class.methods.get(method_key))
                .and_then(|signature| signature.params.first())
                .is_some_and(|(_, ty)| matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)));
            out.push_str(&format!("    .quad {}\n", u8::from(boxed)));
        }
    }

    // Dense class-id-indexed internal-operator hooks for runtime helpers that only see a
    // boxed Mixed value: PHP's mixed-array sort pre-scan and comparator, and array_sum's
    // numeric cast. Contract classes opt in by declaring the adapter; `0` keeps the
    // helper's previous answer (refuse the sort, warn and skip the sum) for every class
    // without a reviewed handler.
    out.push_str(".globl _class_compare_ptrs\n_class_compare_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let entry = match class_name_by_id
                .get(&class_id)
                .and_then(|name| elephc_builtin_contract::lookup_class(name))
                .and_then(|contract| contract.operators)
                .and_then(|operators| operators.compare)
            {
                Some(method) => {
                    let method_key = php_symbol_key(method);
                    class_info_by_id
                        .get(&class_id)
                        .and_then(|class_info| class_info.static_method_impl_classes.get(&method_key))
                        .map(|impl_class| static_method_symbol(impl_class, &method_key))
                        .unwrap_or_else(|| "0".to_string())
                }
                None => "0".to_string(),
            };
            out.push_str(&format!("    .quad {}\n", entry));
        }
    }

    out.push_str(".globl _class_to_number_ptrs\n_class_to_number_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let entry = match class_name_by_id
                .get(&class_id)
                .and_then(|name| elephc_builtin_contract::lookup_class(name))
                .and_then(|contract| contract.operators)
                .and_then(|operators| operators.casts)
                .and_then(|casts| casts.to_number)
            {
                Some(method) => {
                    let method_key = php_symbol_key(method);
                    class_info_by_id
                        .get(&class_id)
                        .map(|class_info| source_instance_method_entry(class_info, &method_key, classes))
                        .transpose()?
                        .unwrap_or_else(|| "0".to_string())
                }
                None => "0".to_string(),
            };
            out.push_str(&format!("    .quad {}\n", entry));
        }
    }

    emit_unserialize_refusal_table(&mut out, &sorted_classes, classes);

    // Hydration hooks receive a parsed hash, while PHP array/Mixed parameters use boxed cells.
    out.push_str(".globl _class_unserialize_data_boxed\n_class_unserialize_data_boxed:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let boxed = class_info_by_id.get(&class_id)
                .and_then(|class_info| class_info.methods.get("__unserialize"))
                .and_then(|signature| signature.params.first())
                .is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Mixed);
            out.push_str(&format!("    .quad {}\n", u8::from(boxed)));
        }
    }

    // Only emitted EIR initializers have entries. A class with no defaults can
    // still need a thunk to mark typed slots uninitialized after zeroing.
    out.push_str(".globl _class_propinit_ptrs\n_class_propinit_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            match class_info_by_id.get(&class_id) {
                Some(_) if property_initializer_ids.contains(&class_id) => {
                    out.push_str(&format!("    .quad _class_propinit_{}\n", class_id));
                }
                _ => out.push_str("    .quad 0\n"),
            }
        }
    }

    // Invalid trait defaults use the EIR initializer as a preallocation error thunk.
    out.push_str(".globl _class_initcheck_ptrs\n_class_initcheck_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let invalid = class_info_by_id.get(&class_id)
                .is_some_and(|class| class.deferred_property_default_error.is_some())
                && property_initializer_ids.contains(&class_id);
            if invalid { out.push_str(&format!("    .quad _class_propinit_{}\n", class_id)); }
            else { out.push_str("    .quad 0\n"); }
        }
    }

    // _class_propinit_private_ptrs: like `_class_propinit_ptrs`, for the thunk holding only a class's OWN private
    // defaults. `__rt_new_by_name` runs it for every ancestor of a class flagged in
    // `_class_hidden_private_slot_flags`: that class's own thunk writes `$this-><name>` in its
    // scope and cannot reach a private ancestor slot a same-named declaration hides.
    // The predicate MUST match `ir_lower`'s choice of which private thunks to lower.
    let private_thunk_classes = crate::types::private_property_init_thunk_classes(
        sorted_classes.iter().map(|(name, class_info)| (*name, *class_info)),
    );
    out.push_str(".globl _class_propinit_private_ptrs\n_class_propinit_private_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let needs_thunk = class_name_by_id.get(&class_id).is_some_and(|class_name| {
                private_thunk_classes
                    .contains(&class_name.trim_start_matches('\\').to_ascii_lowercase())
            });
            if needs_thunk {
                out.push_str(&format!("    .quad _class_propinit_private_{}\n", class_id));
            } else {
                out.push_str("    .quad 0\n");
            }
        }
    }

    emit_class_uninitialized_property_marker_tables(&mut out, max_class_id, &class_info_by_id);

    emit_class_owned_reference_property_tables(&mut out, max_class_id, &class_info_by_id);

    // _class_serprop_ptrs: dense class_id-indexed table of serialize property-info
    // tables. Entry = _class_serprop_<id> for an existing class, else
    // _class_serprop_missing. __rt_serialize_object / __rt_unserialize_object index
    // this by class_id to walk an object's properties (PHP-mangled key bytes, byte
    // offset within the object, runtime value tag).
    out.push_str(".globl _class_serprop_ptrs\n_class_serprop_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_serprop_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_serprop_missing\n");
            }
        }
    }

    // Parallel class-id-indexed property declaring-class tables used by
    // get_object_vars() to evaluate protected visibility against each property's
    // declaration scope instead of the runtime object's concrete class.
    out.push_str(".globl _class_serprop_declaring_ptrs\n_class_serprop_declaring_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_serprop_declaring_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_serprop_declaring_missing\n");
            }
        }
    }

    // _class_serpdiag_ptrs: dense class_id-indexed table of serialize-property
    // diagnostic rows. __rt_obj_store_prop indexes this by class_id to find the
    // declared-type suffix and accepted value tags for a hydrated slot.
    out.push_str(".globl _class_serpdiag_ptrs\n_class_serpdiag_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_serpdiag_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_serpdiag_missing\n");
            }
        }
    }

    out.push_str(".globl _class_static_vtable_ptrs\n_class_static_vtable_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_static_vtable_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_static_vtable_missing\n");
            }
        }
    }

    out.push_str(".globl _class_source_static_vtable_ptrs\n_class_source_static_vtable_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!(
                    "    .quad _class_source_static_vtable_{}\n",
                    class_id
                ));
            } else {
                out.push_str("    .quad _class_static_vtable_missing\n");
            }
        }
    }

    out.push_str(".globl _class_callable_method_ptrs\n_class_callable_method_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if class_info_by_id.contains_key(&class_id) {
                out.push_str(&format!("    .quad _class_callable_methods_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_callable_methods_missing\n");
            }
        }
    }

    // One byte per class id: whether the class declares a public `__call`. The
    // `is_callable([$obj, 'name'])` helper consults this when `name` is not a declared
    // public method, because PHP routes such a probe through `__call` when one exists.
    out.push_str(".p2align 3\n");
    out.push_str(".globl _class_has_call\n_class_has_call:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let has_call = class_info_by_id
                .get(&class_id)
                .is_some_and(|class_info| class_has_public_call_method(class_info));
            out.push_str(&format!("    .byte {}\n", u8::from(has_call)));
        }
    }
    out.push_str(".globl _class_has_call_missing\n_class_has_call_missing:\n    .byte 0\n");

    out.push_str(".p2align 3\n");
    out.push_str(".globl _user_wrapper_vtable_ptrs\n_user_wrapper_vtable_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let class_publishes_wrapper_method = class_info_by_id
                .get(&class_id)
                .is_some_and(|class_info| class_has_user_wrapper_method(class_info));
            if class_publishes_wrapper_method {
                out.push_str(&format!("    .quad _user_wrapper_vtable_{}\n", class_id));
            } else {
                out.push_str("    .quad _user_wrapper_vtable_missing\n");
            }
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(".globl _user_wrapper_context_ptrs\n_user_wrapper_context_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let has_setter = class_info_by_id
                .get(&class_id)
                .is_some_and(|class_info| class_has_public_set_method(class_info));
            if has_setter {
                out.push_str(&format!(
                    "    .quad {}\n",
                    crate::names::function_symbol(&format!(
                        "__elephc_user_wrapper_context_{class_id}"
                    ))
                ));
            } else {
                out.push_str("    .quad 0\n");
            }
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(".globl _user_filter_vtable_ptrs\n_user_filter_vtable_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let class_publishes_filter_method = class_info_by_id
                .get(&class_id)
                .is_some_and(|class_info| class_has_user_filter_method(class_info));
            if class_publishes_filter_method {
                out.push_str(&format!("    .quad _user_filter_vtable_{}\n", class_id));
            } else {
                out.push_str("    .quad _user_filter_vtable_missing\n");
            }
        }
    }

    out.push_str(".globl _class_interfaces_missing\n_class_interfaces_missing:\n");
    out.push_str("    .quad 0\n");
    out.push_str(".globl _class_gc_desc_missing\n_class_gc_desc_missing:\n");
    out.push_str("    .byte 0\n");
    // _class_serprop_missing: zero properties (a class with no serialize metadata).
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _class_serprop_missing\n_class_serprop_missing:\n");
    out.push_str("    .quad 0\n"); // property count = 0
    out.push_str(".globl _class_serprop_declaring_missing\n_class_serprop_declaring_missing:\n");
    out.push_str("    .quad -1\n"); // no declaring class for a missing descriptor
    // _class_serpdiag_missing: a defensive accept-all row (no suffix, mask -1, no widen), never
    // indexed because a missing class has no serialize properties and so never reaches the lookup.
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _class_serpdiag_missing\n_class_serpdiag_missing:\n");
    out.push_str("    .quad 0\n"); // no message suffix
    out.push_str("    .quad 0\n"); // zero suffix length
    out.push_str("    .quad -1\n"); // accept every boxed value tag
    out.push_str("    .quad 0\n"); // never widen an int into a float
    // _class_json_desc_missing: zero flags, zero properties, no jsonSerialize.
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _class_json_desc_missing\n_class_json_desc_missing:\n");
    out.push_str("    .quad 0\n"); // flags
    out.push_str("    .quad 0\n"); // jsonSerialize target
    out.push_str("    .quad 0\n"); // public property count
    // _class_vd_desc_missing: zero properties (a class id with no var_dump metadata).
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _class_vd_desc_missing\n_class_vd_desc_missing:\n");
    out.push_str("    .quad 0\n"); // property count = 0
    // _class_prop_desc_missing: zero properties (a class id with no print_r /
    // var_export metadata), so an unknown class renders an empty body instead of
    // reading past the table.
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _class_prop_desc_missing\n_class_prop_desc_missing:\n");
    out.push_str("    .quad 0\n"); // property count = 0
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _class_vtable_missing\n_class_vtable_missing:\n");
    out.push_str("    .quad 0\n");
    out.push_str("    .p2align 3\n");
    out.push_str(
        ".globl _class_static_vtable_missing\n_class_static_vtable_missing:\n",
    );
    out.push_str("    .quad 0\n");
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _class_callable_methods_missing\n_class_callable_methods_missing:\n");
    out.push_str("    .quad 0\n");
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _user_wrapper_vtable_missing\n_user_wrapper_vtable_missing:\n");
    // The method pointers plus the boxed-result mask and cast-result tag, so a class with no
    // wrapper method shares a table the helpers can read to the same extent.
    for _ in 0..USER_WRAPPER_VTABLE_SLOTS + 2 {
        out.push_str("    .quad 0\n");
    }
    out.push_str("    .p2align 3\n");
    out.push_str(".globl _user_filter_vtable_missing\n_user_filter_vtable_missing:\n");
    for _ in 0..USER_FILTER_VTABLE_SLOTS {
        out.push_str("    .quad 0\n");
    }
    out.push_str(".p2align 3\n");
    emit_static_callable_method_data(&mut out, &sorted_classes);
    out.push_str(".p2align 3\n");
    emit_script_source_file_data(&mut out, source_path);
    if emit_eval_reflection_metadata {
        out.push_str(".p2align 3\n");
        emit_eval_reflection_source_file_data(&mut out, source_path);
    }
    out.push_str(".p2align 3\n");
    emit_classes_by_name_table(&mut out, &sorted_classes, classes);
    if emit_eval_reflection_metadata {
        out.push_str(".p2align 3\n");
        emit_eval_reflection_method_lookup_data(&mut out, &sorted_classes, &sorted_interfaces);
        out.push_str(".p2align 3\n");
        emit_eval_reflection_property_lookup_data(&mut out, &sorted_classes);
        out.push_str(".p2align 3\n");
        emit_eval_reflection_class_lookup_data(
            &mut out,
            &sorted_classes,
            &sorted_interfaces,
            declared_trait_source_lines,
            declared_class_source_files,
        );
        out.push_str(".p2align 3\n");
        emit_eval_reflection_class_interface_lookup_data(&mut out, &sorted_classes, interfaces);
        out.push_str(".p2align 3\n");
        emit_eval_reflection_class_trait_lookup_data(
            &mut out,
            &sorted_classes,
            declared_trait_uses,
        );
        out.push_str(".p2align 3\n");
        emit_eval_reflection_class_trait_alias_lookup_data(&mut out, &sorted_classes);
    }

    // -- class-level PHP 8 attribute metadata table --
    // Per-class layout: count followed by (name_ptr, name_len) pairs.
    // Top-level pointer table indexes by class_id.
    out.push_str(".p2align 3\n");
    out.push_str(".globl _class_attribute_count\n_class_attribute_count:\n");
    out.push_str(&format!(
        "    .quad {}\n",
        max_class_id.map_or(0, |class_id| class_id + 1)
    ));
    out.push_str(".globl _class_attribute_ptrs\n_class_attribute_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let has_attrs = class_info_by_id
                .get(&class_id)
                .is_some_and(|info| !info.attribute_names.is_empty());
            if has_attrs {
                out.push_str(&format!("    .quad _class_attributes_{}\n", class_id));
            } else {
                out.push_str("    .quad _class_attributes_missing\n");
            }
        }
    }
    out.push_str(".globl _class_attributes_missing\n_class_attributes_missing:\n");
    out.push_str("    .quad 0\n"); // count = 0

    // Per-class attribute payloads. The per-class table holds 32-byte
    // entries: `(name_ptr, name_len, args_count, args_ptr)`. The args_ptr
    // points to a block of 24-byte tagged-arg entries — one per literal
    // argument captured at parse time. Each entry is laid out as
    // `(tag, lo, hi)` matching the runtime mixed-cell ABI:
    //
    //   tag 0 = int   (lo = i64 value,         hi = 0)
    //   tag 1 = str   (lo = .ascii label addr, hi = byte length)
    //   tag 3 = bool  (lo = 0 or 1,            hi = 0)
    //   tag 8 = null  (lo = 0,                 hi = 0)
    //
    // Unsupported args are represented as absent metadata by
    // `collect_attribute_args`; reflection helpers reject queries that would
    // need those payloads before codegen reaches this table. Float and other
    // mixed-cell payloads are reserved for future iterations.
    if let Some(max_class_id) = max_class_id {
        let mut name_id = 0u64;
        let mut arg_str_id = 0u64;
        let mut args_block_id = 0u64;
        for class_id in 0..=max_class_id {
            let Some(info) = class_info_by_id.get(&class_id) else {
                continue;
            };
            if info.attribute_names.is_empty() {
                continue;
            }
            let mut entries = Vec::with_capacity(info.attribute_names.len());
            for (idx, name) in info.attribute_names.iter().enumerate() {
                let name_label = format!("_attr_name_{}", name_id);
                name_id += 1;
                out.push_str(&format!("{0}:\n", name_label));
                out.push_str(&format!("    .ascii \"{}\"\n", escaped_ascii(name)));

                let empty_fallback = Vec::new();
                let args = info
                    .attribute_args
                    .get(idx)
                    .and_then(Option::as_ref)
                    .unwrap_or(&empty_fallback);
                let args_label = if args.is_empty() {
                    None
                } else {
                    // Intern any string-arg payload first so the per-arg
                    // table can reference it by label, then emit the tagged
                    // (tag, lo, hi) rows in source order.
                    let mut arg_rows = Vec::with_capacity(args.len());
                    for entry in args {
                        match &entry.value {
                            crate::types::AttrArgValue::Str(value) => {
                                let label = format!("_attr_arg_str_{}", arg_str_id);
                                arg_str_id += 1;
                                let bytes = crate::string_bytes::literal_bytes(value);
                                out.push_str(&format!("{0}:\n", label));
                                out.push_str(&format!(
                                    "    .ascii \"{}\"\n",
                                    escaped_bytes(&bytes)
                                ));
                                arg_rows.push((1u64, label, bytes.len() as u64));
                            }
                            crate::types::AttrArgValue::Int(value) => {
                                arg_rows.push((0u64, format!("{}", *value as u64), 0u64));
                            }
                            crate::types::AttrArgValue::Float(bits) => {
                                arg_rows.push((2u64, format!("{}", *bits), 0u64));
                            }
                            crate::types::AttrArgValue::Bool(value) => {
                                arg_rows.push((3u64, format!("{}", *value as u64), 0u64));
                            }
                            crate::types::AttrArgValue::Null => {
                                arg_rows.push((8u64, "0".to_string(), 0u64));
                            }
                            crate::types::AttrArgValue::Array(_)
                            | crate::types::AttrArgValue::ConstRef(..)
                            | crate::types::AttrArgValue::ScopedConst(..) => {
                                // This legacy flat (tag, lo, hi) table cannot
                                // represent a nested array or a deferred symbolic
                                // reference (global/class constant, enum case),
                                // and no runtime routine reads it; emit a null
                                // placeholder. The active EIR path materializes
                                // the real value from class metadata instead.
                                arg_rows.push((8u64, "0".to_string(), 0u64));
                            }
                        }
                    }
                    out.push_str("    .p2align 3\n");
                    let block_label = format!("_attr_args_{}", args_block_id);
                    args_block_id += 1;
                    out.push_str(&format!("{0}:\n", block_label));
                    for (tag, lo, hi) in arg_rows {
                        out.push_str(&format!("    .quad {}\n", tag));
                        out.push_str(&format!("    .quad {}\n", lo));
                        out.push_str(&format!("    .quad {}\n", hi));
                    }
                    Some(block_label)
                };
                entries.push((name_label, name.len(), args.len(), args_label));
            }
            out.push_str("    .p2align 3\n");
            out.push_str(&format!(
                ".globl _class_attributes_{0}\n_class_attributes_{0}:\n",
                class_id
            ));
            out.push_str(&format!("    .quad {}\n", info.attribute_names.len()));
            for (name_label, name_len, args_count, args_label) in entries {
                out.push_str(&format!("    .quad {}\n", name_label));
                out.push_str(&format!("    .quad {}\n", name_len));
                out.push_str(&format!("    .quad {}\n", args_count));
                out.push_str(&format!(
                    "    .quad {}\n",
                    args_label.as_deref().unwrap_or("0")
                ));
            }
        }
    }

    for (_, interface_info) in &sorted_interfaces {
        out.push_str(&format!(
            ".globl _interface_methods_{}\n_interface_methods_{}:\n",
            interface_info.interface_id, interface_info.interface_id
        ));
        out.push_str(&format!("    .quad {}\n", interface_info.method_order.len()));
        for method_name in &interface_info.method_order {
            let slot = interface_info
                .method_slots
                .get(method_name)
                .expect("codegen bug: missing interface method slot");
            out.push_str(&format!("    .quad {}\n", slot));
        }
    }

    for (class_name, class_info) in sorted_classes {
        out.push_str(&format!(".globl _class_interfaces_{}\n_class_interfaces_{}:\n", class_info.class_id, class_info.class_id));
        out.push_str(&format!("    .quad {}\n", class_info.interfaces.len()));
        for interface_name in &class_info.interfaces {
            let interface_info = interfaces
                .get(interface_name)
                .expect("codegen bug: missing interface metadata for class");
            out.push_str(&format!("    .quad {}\n", interface_info.interface_id));
            out.push_str(&format!(
                "    .quad _class_interface_impl_{}_{}\n",
                class_info.class_id, interface_info.interface_id
            ));
        }

        let visible_interfaces: Vec<&String> = class_info
            .interfaces
            .iter()
            .filter(|interface_name| {
                elephc_builtin_contract::interface_is_php_visible(class_name, interface_name)
            })
            .collect();
        out.push_str(&format!(
            ".globl _class_php_interfaces_{}\n_class_php_interfaces_{}:\n",
            class_info.class_id, class_info.class_id
        ));
        out.push_str(&format!("    .quad {}\n", visible_interfaces.len()));
        for interface_name in visible_interfaces {
            let interface_info = interfaces
                .get(interface_name)
                .expect("codegen bug: missing interface metadata for class");
            out.push_str(&format!("    .quad {}\n", interface_info.interface_id));
            out.push_str(&format!(
                "    .quad _class_interface_impl_{}_{}\n",
                class_info.class_id, interface_info.interface_id
            ));
        }

        for interface_name in &class_info.interfaces {
            let interface_info = interfaces
                .get(interface_name)
                .expect("codegen bug: missing interface metadata for class");
            out.push_str(&format!(
                ".globl _class_interface_impl_{}_{}\n_class_interface_impl_{}_{}:\n",
                class_info.class_id, interface_info.interface_id,
                class_info.class_id, interface_info.interface_id
            ));
            if interface_info.method_order.is_empty() {
                out.push_str("    .quad 0\n");
                continue;
            }
            for method_name in &interface_info.method_order {
                if let Some(impl_class) = class_info.method_impl_classes.get(method_name) {
                    let symbol = interface_method_table_symbol(
                        class_info,
                        interface_name,
                        interface_info,
                        method_name,
                        impl_class,
                        classes,
                    )?;
                    out.push_str(&format!("    .quad {}\n", symbol));
                } else {
                    out.push_str("    .quad 0\n");
                }
            }
        }

        // Per-property name strings used by the JSON descriptor below. We
        // emit them as labels before the descriptor so the descriptor
        // table holds plain (ptr, len) pairs.
        // `(json key, slot index, slot type)`: the public properties, or for one of php's own
        // Reflection classes the `name`/`class` it shows (`builtin_reflection_dump_projection`).
        let mut public_props: Vec<(usize, (String, PhpType))> =
            match builtin_reflection_dump_projection(class_info, class_name) {
                Some(projection) => projection
                    .into_iter()
                    .filter_map(|(key, slot)| {
                        let index = class_info.visible_property_index(&slot)?;
                        let slot_ty = class_info.properties.get(index)?.1.clone();
                        Some((index, (key, slot_ty)))
                    })
                    .collect(),
                None => class_info
                    .properties
                    .iter()
                    .enumerate()
                    .filter(|(prop_index, (name, _))| {
                        class_info
                            .visible_property_index(name)
                            .is_some_and(|visible_index| visible_index == *prop_index)
                    })
                    .filter(|(_, (name, _))| {
                        let declaring_class = class_info
                            .property_declaring_classes
                            .get(name)
                            .map(String::as_str)
                            .unwrap_or(class_name);
                        !class_property_is_hidden(declaring_class, name)
                            && class_info
                                .property_visibilities
                                .get(name)
                                .map_or(true, |v| matches!(v, Visibility::Public))
                    })
                    .map(|(index, prop)| (index, prop.clone()))
                    .collect(),
            };
        if enums.contains_key(class_name.as_str()) {
            // PHP exposes enum names before backing values, independently of slot layout.
            public_props.sort_by_key(|(_, (name, _))| name.as_str() != "name");
        }
        for (prop_index, (prop_name, _)) in &public_props {
            out.push_str(&format!(
                ".globl _class_json_pname_{}_{}\n_class_json_pname_{}_{}:\n    .ascii {:?}\n",
                class_info.class_id, prop_index, class_info.class_id, prop_index, prop_name,
            ));
        }
        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_json_desc_{}\n_class_json_desc_{}:\n",
            class_info.class_id, class_info.class_id,
        ));
        let implements_jsonserializable = class_info
            .interfaces
            .iter()
            .any(|i| i == "JsonSerializable");
        // Bits 8..15 carry `jsonSerialize()`'s raw return representation as runtime value tag
        // + 1 (0 = already a boxed Mixed cell). A method declared `: string` hands back a raw
        // string pair, which the encoder read as a box and encoded as `null`: the demo's
        // `Tag::jsonSerialize(): string` rendered `data-tags="[null,null,...]"`.
        let return_tag: u64 = if implements_jsonserializable {
            json_serialize_return_tag(class_info, classes)
        } else {
            0
        };
        let native_projection = crate::types::builtin_classes::has_native_dimensions(class_name, classes);
        let flags: u64 = if implements_jsonserializable || native_projection { 1 | (return_tag << 8) } else { 0 };
        out.push_str(&format!("    .quad {}\n", flags));
        if implements_jsonserializable || native_projection {
            let key = php_symbol_key(if implements_jsonserializable { "jsonSerialize" } else { "__elephc_json" });
            out.push_str(&format!(
                "    .quad {}\n",
                source_instance_method_entry(class_info, &key, classes)?,
            ));
        } else {
            out.push_str("    .quad 0\n");
        }
        out.push_str(&format!("    .quad {}\n", public_props.len()));
        for (prop_index, (prop_name, prop_ty)) in &public_props {
            let tag = if prop_ty.codegen_repr() == PhpType::TaggedScalar {
                TAGGED_SCALAR_PROPERTY_TAG
            } else if property_slot_is_null_only(class_info, *prop_index, prop_name, prop_ty) {
                // A null-only untyped slot holds the null sentinel, which tag 0 printed as an int.
                NULL_ONLY_PROPERTY_TAG
            } else if crate::types::is_nullable_pointer_type(prop_ty) {
                // A `?ptr<T>` slot holds the bare pointer word (null is 0), like a `ptr` slot.
                0
            } else {
                match prop_ty {
                    PhpType::Int => 0,
                    PhpType::Str => 1,
                    PhpType::Float => 2,
                    PhpType::Bool | PhpType::False => 3,
                    PhpType::Array(_) => 4,
                    PhpType::AssocArray { .. } => 5,
                    PhpType::Object(_) => 6,
                    PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_) | PhpType::Iterable => 7,
                    PhpType::Resource(_) => 9,
                    PhpType::TaggedScalar => {
                        unreachable!("a TaggedScalar-repr property took the inline-slot arm above")
                    }
                    PhpType::Callable
                    | PhpType::Pointer(_)
                    | PhpType::Buffer(_)
                    | PhpType::Packed(_)
                    | PhpType::Never
                    | PhpType::Narrow(_)
                    | PhpType::Void => 0,
                }
            };
            let tag = tag | if class_info.property_slot_is_reference(*prop_index, prop_name) {
                JSON_REFERENCE_PROPERTY_FLAG
            } else { 0 };
            let tag = tag | if class_info.property_slot_is_declared(*prop_index, prop_name) {
                JSON_DECLARED_PROPERTY_FLAG
            } else { 0 };
            let tag = tag | canonical_scalar_property_flag(class_info, *prop_index, prop_ty);
            out.push_str(&format!(
                "    .quad _class_json_pname_{}_{}\n",
                class_info.class_id, prop_index,
            ));
            out.push_str(&format!("    .quad {}\n", prop_name.len()));
            out.push_str(&format!("    .quad {}\n", prop_index));
            out.push_str(&format!("    .quad {}\n", tag));
        }

        out.push_str("    .p2align 3\n");
        out.push_str(&format!(".globl _class_gc_desc_{}\n_class_gc_desc_{}:\n", class_info.class_id, class_info.class_id));
        if class_info.properties.is_empty() {
            out.push_str("    .byte 0\n");
        } else {
            out.push_str("    .byte ");
            for (i, (_, prop_ty)) in class_info.properties.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let prop_name = &class_info.properties[i].0;
                let tag = if class_info.property_slot_is_reference(i, prop_name) {
                    if class_info.property_slot_owns_reference(i) { 11 } else { 0 }
                } else if prop_ty.codegen_repr() == PhpType::TaggedScalar {
                    // An inline `{payload, tag}` slot owns no heap reference: reading it as
                    // Mixed (7) handed the integer payload to decref/mark as a cell pointer.
                    0
                } else if crate::types::is_nullable_pointer_type(prop_ty) {
                    // A `?ptr<T>` slot is a bare pointer word that owns nothing; as Mixed (7)
                    // the object's teardown decref'd whatever the address points into.
                    0
                } else {
                    match prop_ty {
                        PhpType::Int => 0,
                        PhpType::Str => 1,
                        PhpType::Float => 2,
                        PhpType::Bool | PhpType::False => 3,
                        PhpType::Array(_) => 4,
                        PhpType::AssocArray { .. } => 5,
                        PhpType::Object(_) => 6,
                        PhpType::Mixed | PhpType::DeclaredCallable => 7,
                        PhpType::Union(_) => 7,
                        PhpType::Iterable => 7,
                        PhpType::Resource(_) => 9,
                        PhpType::TaggedScalar => {
                            unreachable!("a TaggedScalar-repr property took the inline-slot arm above")
                        }
                        PhpType::Callable => 10,
                        PhpType::Pointer(_)
                        | PhpType::Buffer(_)
                        | PhpType::Packed(_)
                        | PhpType::Never
                        | PhpType::Narrow(_)
                        | PhpType::Void => 0,
                    }
                };
                out.push_str(&tag.to_string());
            }
            out.push('\n');
        }

        // Serialize property-info table: one row per declared property in
        // declaration order with the PHP-mangled serialize key bytes, the
        // property's byte offset within the object, and its runtime value tag.
        // __rt_serialize_object / __rt_unserialize_object walk this by class id, and so do
        // get_object_vars(), `(array)` and `foreach` over an object (`__rt_object_to_hash`).
        // One of php's own Reflection classes lists only the public `name`/`class` php shows
        // (`builtin_reflection_dump_projection`), not its private `__*` metadata slots. For any
        // other class the cast walker still hides Reflection's compiler-owned private rows by
        // checking each row's declaring class.
        // Every row carries its physical slot index as its last field, so the diagnostic table
        // below stays parallel to these rows whichever source produced them.
        let mut serprop_rows: Vec<(Vec<u8>, usize, u64, u64, usize)> =
            match builtin_reflection_dump_projection(class_info, class_name) {
                Some(projection) => projection
                    .into_iter()
                    .filter_map(|(key, slot)| {
                        let index = class_info.visible_property_index(&slot)?;
                        Some((
                            key.into_bytes(),
                            class_info.property_slot_offset(index),
                            serialized_property_tag(classes, class_info, class_name, index),
                            class_info.class_id,
                            index,
                        ))
                    })
                    .collect(),
                // Compiler storage (GMP's `__elephc_num`) is excluded, matching
                // `get_object_vars()`, object casts, JSON, and PHP's serialized property table.
                None => (0..class_info.properties.len())
                    .filter(|prop_index| {
                        let name = &class_info.properties[*prop_index].0;
                        let declaring_class = class_info
                            .property_declaring_classes
                            .get(name)
                            .map(String::as_str)
                            .unwrap_or(class_name);
                        !class_property_is_hidden(declaring_class, name)
                            && !is_uri_opaque_handle(class_name, name)
                    })
                    .map(|prop_index| {
                        let (_, declaring_class) =
                            class_info.property_slot_owner(prop_index, class_name);
                        let value_index = prop_index;
                        (
                            mangled_property_slot_name(class_info, class_name, prop_index),
                            class_info.property_slot_offset(value_index),
                            serialized_property_tag(classes, class_info, class_name, value_index),
                            all_class_id_by_name
                                .get(declaring_class)
                                .copied()
                                .unwrap_or(class_info.class_id),
                            prop_index,
                        )
                    })
                    .collect(),
            };
        // php lists an enum's `name` before its `value` in a cast; the rows carry explicit slot
        // offsets, so the order is cosmetic (the var_dump rows get the same hoist).
        if enums.contains_key(class_name.as_str()) {
            if let Some(at) = serprop_rows.iter().position(|row| row.0 == b"name") {
                let row = serprop_rows.remove(at);
                serprop_rows.insert(0, row);
            }
        }
        for (row_index, (mangled, _, _, _, _)) in serprop_rows.iter().enumerate() {
            out.push_str(&format!(
                ".globl _class_serpname_{}_{}\n_class_serpname_{}_{}:\n",
                class_info.class_id, row_index, class_info.class_id, row_index,
            ));
            out.push_str("    .byte ");
            for (i, byte) in mangled.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&byte.to_string());
            }
            out.push('\n');
        }
        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_serprop_{}\n_class_serprop_{}:\n",
            class_info.class_id, class_info.class_id,
        ));
        out.push_str(&format!("    .quad {}\n", serprop_rows.len()));
        for (row_index, (mangled, offset, tag, _, _)) in serprop_rows.iter().enumerate() {
            out.push_str(&format!(
                "    .quad _class_serpname_{}_{}\n",
                class_info.class_id, row_index
            ));
            out.push_str(&format!("    .quad {}\n", mangled.len())); // mangled key byte length
            out.push_str(&format!("    .quad {}\n", offset)); // byte offset within the object
            out.push_str(&format!("    .quad {}\n", tag)); // runtime value tag
        }
        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_serprop_declaring_{}\n_class_serprop_declaring_{}:\n",
            class_info.class_id, class_info.class_id,
        ));
        for (_, _, _, declaring_class_id, _) in &serprop_rows {
            out.push_str(&format!("    .quad {}\n", declaring_class_id));
        }

        // Serialize-property diagnostic table: one row per PHP-visible declared property
        // carrying the static message suffix `__rt_obj_store_prop` appends when a hydrated
        // value does not match the declared property type (" to property C::$p of type T"),
        // and the set of boxed value tags the slot accepts. The runtime store raises PHP's
        // TypeError from this row instead of silently writing the value (#1629). Kept
        // parallel to `_class_serprop_*` so its row index is the same property index.
        let serprop_diag: Vec<(String, u64, u64)> = serprop_rows
            .iter()
            .map(|(_, _, _, _, prop_index)| {
                let (prop_name, prop_ty) = &class_info.properties[*prop_index];
                let prop_name = prop_name.as_str();
                let (metadata, owner_name) = physical_property_slot_metadata(
                    classes, class_info, class_name, *prop_index, prop_name,
                );
                // An undeclared (untyped) slot has no PHP declaration to enforce, and PHP accepts
                // any value there. A program that can unserialize therefore types such a slot
                // Mixed (see `widen_untyped_properties_for_hydration`) and the row accepts every
                // tag. A slot that kept a concrete inferred type belongs to a program the
                // checker's walk did not see unserialize, or to a class the compiler declares:
                // a value its storage cannot hold would be misread, so the row lists the tags
                // that are safe (`untyped_slot_accepted_mask`) and anything else is refused.
                let declared = metadata.property_slot_is_declared(*prop_index, prop_name);
                let declaring_class = metadata
                    .property_declaring_classes
                    .get(prop_name)
                    .map(String::as_str)
                    .unwrap_or(owner_name);
                let type_name = if declared {
                    serprop_type_name(prop_ty)
                } else if matches!(prop_ty, PhpType::Void | PhpType::Never) {
                    "null".to_string()
                } else {
                    match untyped_slot_accepted_mask(prop_ty) {
                        u64::MAX => "mixed".to_string(),
                        _ => serprop_type_name(prop_ty),
                    }
                };
                let suffix = format!(
                    " to property {}::${} of type {}",
                    declaring_class, prop_name, type_name,
                );
                let mask = if declared {
                    serprop_accepted_mask(prop_ty)
                } else {
                    untyped_slot_accepted_mask(prop_ty)
                };
                let widen = u64::from(declared && serprop_widens_int_to_float(prop_ty));
                (suffix, mask, widen)
            })
            .collect();
        for (prop_index, (suffix, _, _)) in serprop_diag.iter().enumerate() {
            out.push_str(&format!(
                ".globl _class_serpsuffix_{}_{}\n_class_serpsuffix_{}_{}:\n    .ascii \"{}\"\n",
                class_info.class_id,
                prop_index,
                class_info.class_id,
                prop_index,
                escaped_ascii(suffix),
            ));
        }
        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_serpdiag_{}\n_class_serpdiag_{}:\n",
            class_info.class_id, class_info.class_id,
        ));
        for (prop_index, (suffix, mask, widen)) in serprop_diag.iter().enumerate() {
            out.push_str(&format!(
                "    .quad _class_serpsuffix_{}_{}\n",
                class_info.class_id, prop_index
            ));
            out.push_str(&format!("    .quad {}\n", suffix.len())); // message-suffix byte length
            out.push_str(&format!("    .quad {}\n", mask)); // accepted boxed value tags
            out.push_str(&format!("    .quad {}\n", widen)); // widen an accepted int into a float
        }

        // var_dump property-info table: one row per RENDERED property, carrying the
        // text PHP renders BETWEEN the `[` and `]` of the key line (`"p"`,
        // `"p":protected`, `"p":"C":private`), the property's byte offset within the
        // object, its runtime value tag, and the declared type name
        // `uninitialized(...)` needs. `__rt_var_dump_object` walks this by class id.
        // Kept separate from `_class_serprop_*` because serialize's key is NUL-mangled
        // and separate from `_class_json_desc_*` because JSON only carries public
        // properties — and, unlike both of those, this table honours `__debugInfo()`
        // (see `var_dump_debug_info_projection`), because `var_dump` is the only PHP
        // renderer that consults `__debugInfo` AND the only elephc renderer that
        // enumerates object properties at all.
        let mut vd_rows = var_dump_descriptor_rows(classes, class_info, class_name);
        vd_rows.retain(|row| !class_property_is_hidden(class_name, &row.plain_key));
        if enums.contains_key(class_name.as_str()) {
            hoist_enum_name_row(&mut vd_rows);
        }
        if matches!(
            class_info.property_declaring_classes.get("string").map(String::as_str),
            Some("Exception" | "Error")
        ) {
            hoist_throwable_string_row(&mut vd_rows);
        }
        for (row_index, row) in vd_rows.iter().enumerate() {
            out.push_str(&format!(
                ".globl _class_vd_pkey_{}_{}\n_class_vd_pkey_{}_{}:\n    .ascii \"{}\"\n",
                class_info.class_id, row_index, class_info.class_id, row_index,
                escaped_ascii(&row.key),
            ));
            out.push_str(&format!(
                ".globl _class_vd_ptype_{}_{}\n_class_vd_ptype_{}_{}:\n    .ascii \"{}\"\n",
                class_info.class_id, row_index, class_info.class_id, row_index,
                escaped_ascii(&row.type_name),
            ));
        }
        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_vd_desc_{}\n_class_vd_desc_{}:\n",
            class_info.class_id, class_info.class_id,
        ));
        out.push_str(&format!("    .quad {}\n", vd_rows.len()));
        for (row_index, row) in vd_rows.iter().enumerate() {
            out.push_str(&format!(
                "    .quad _class_vd_pkey_{}_{}\n",
                class_info.class_id, row_index
            ));
            out.push_str(&format!("    .quad {}\n", row.key.len())); // rendered key byte length
            out.push_str(&format!("    .quad {}\n", row.offset)); // byte offset within the object
            out.push_str(&format!("    .quad {}\n", row.tag)); // runtime value tag
            out.push_str(&format!(
                "    .quad _class_vd_ptype_{}_{}\n",
                class_info.class_id, row_index
            ));
            out.push_str(&format!("    .quad {}\n", row.type_name.len())); // declared type-name byte length
        }

        // print_r / var_export property table: the SAME rows (and therefore the
        // same `__debugInfo()` projection, offsets and value tags) as the
        // var_dump descriptor above, but carrying the two other key spellings PHP
        // uses for the same property — `print_r`'s unquoted `x` / `y:protected` /
        // `z:C:private`, and `var_export`'s bare `x`. Sharing one row list is what
        // keeps the three renderers from ever disagreeing about which properties
        // an object has or where they live.
        for (row_index, row) in vd_rows.iter().enumerate() {
            out.push_str(&format!(
                ".globl _class_prop_pkey_{}_{}\n_class_prop_pkey_{}_{}:\n    .ascii \"{}\"\n",
                class_info.class_id, row_index, class_info.class_id, row_index,
                escaped_ascii(&row.print_r_key),
            ));
            out.push_str(&format!(
                ".globl _class_prop_nkey_{}_{}\n_class_prop_nkey_{}_{}:\n    .ascii \"{}\"\n",
                class_info.class_id, row_index, class_info.class_id, row_index,
                escaped_ascii(&row.plain_key),
            ));
        }
        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_prop_desc_{}\n_class_prop_desc_{}:\n",
            class_info.class_id, class_info.class_id,
        ));
        out.push_str(&format!("    .quad {}\n", vd_rows.len()));
        for (row_index, row) in vd_rows.iter().enumerate() {
            out.push_str(&format!(
                "    .quad _class_prop_pkey_{}_{}\n",
                class_info.class_id, row_index
            ));
            out.push_str(&format!("    .quad {}\n", row.print_r_key.len())); // print_r key byte length
            out.push_str(&format!("    .quad {}\n", row.offset)); // byte offset within the object
            out.push_str(&format!("    .quad {}\n", row.tag)); // runtime value tag
            out.push_str(&format!(
                "    .quad _class_prop_nkey_{}_{}\n",
                class_info.class_id, row_index
            ));
            out.push_str(&format!("    .quad {}\n", row.plain_key.len())); // bare property-name byte length
        }

        out.push_str("    .p2align 3\n");
        out.push_str(&format!(".globl _class_vtable_{}\n_class_vtable_{}:\n", class_info.class_id, class_info.class_id));
        if class_info.vtable_methods.is_empty() {
            out.push_str("    .quad 0\n");
        } else {
            for method_name in &class_info.vtable_methods {
                if let Some(entry) = narrowed_vtable_entry(class_info, method_name, false, classes) {
                    out.push_str(&format!("    .quad {}\n", entry));
                } else if let Some(impl_class) = class_info.method_impl_classes.get(method_name) {
                    out.push_str(&format!("    .quad {}\n", method_symbol(impl_class, method_name)));
                } else {
                    out.push_str("    .quad 0\n");
                }
            }
        }

        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_source_vtable_{0}\n_class_source_vtable_{0}:\n",
            class_info.class_id
        ));
        if class_info.vtable_methods.is_empty() {
            out.push_str("    .quad 0\n");
        } else {
            for method_name in &class_info.vtable_methods {
                out.push_str(&format!(
                    "    .quad {}\n",
                    source_instance_vtable_entry(class_info, method_name, classes)?,
                ));
            }
        }

        out.push_str("    .p2align 3\n");
        out.push_str(&format!(".globl _class_static_vtable_{}\n_class_static_vtable_{}:\n", class_info.class_id, class_info.class_id));
        if class_info.static_vtable_methods.is_empty() {
            out.push_str("    .quad 0\n");
        } else {
            for method_name in &class_info.static_vtable_methods {
                if let Some(impl_class) = class_info.static_method_impl_classes.get(method_name) {
                    out.push_str(&format!("    .quad {}\n", static_method_symbol(impl_class, method_name)));
                } else {
                    out.push_str("    .quad 0\n");
                }
            }
        }

        out.push_str("    .p2align 3\n");
        out.push_str(&format!(
            ".globl _class_source_static_vtable_{0}\n_class_source_static_vtable_{0}:\n",
            class_info.class_id
        ));
        if class_info.static_vtable_methods.is_empty() {
            out.push_str("    .quad 0\n");
        } else {
            for method_name in &class_info.static_vtable_methods {
                out.push_str(&format!(
                    "    .quad {}\n",
                    source_static_vtable_entry(class_info, method_name, classes)?,
                ));
            }
        }

        emit_class_callable_methods(&mut out, class_name, class_info);
        emit_user_wrapper_vtable(&mut out, class_info, classes)?;
        emit_user_filter_vtable(&mut out, class_info, classes)?;
    }

    let stdclass_id = classes
        .get("stdClass")
        .map(|class_info| class_info.class_id as i64)
        .unwrap_or(-1);
    out.push_str(".p2align 3\n");
    out.push_str(".globl _stdclass_class_id\n_stdclass_class_id:\n");
    out.push_str(&format!("    .quad {}\n", stdclass_id));

    Ok(dedup_class_string_data(out))
}

/// Content-addresses the per-class ASCII string blobs the runtime never names directly.
///
/// The var_dump / print_r key strings and the callable method-name strings are pure ASCII
/// payloads referenced only from their own descriptor table (nothing outside this module names
/// them). A monomorphized template and its siblings repeat exactly these bytes, so the
/// duplication grows with the instantiation count. Keep the first definition of each payload,
/// point every reference at the survivor, and drop the rest — the descriptor row that referenced
/// the dropped symbol now points at the identical one, which the runtime already reads by table.
fn dedup_class_string_data(asm: String) -> String {
    /// Symbol prefixes whose definition is a single `.ascii` blob referenced only by its table.
    const FAMILIES: [&str; 6] = [
        "_class_vd_pkey_",
        "_class_vd_ptype_",
        "_class_prop_pkey_",
        "_class_prop_nkey_",
        "_class_callable_method_name_",
        "_class_callable_static_method_name_",
    ];
    let lines: Vec<&str> = asm.split_inclusive('\n').collect();
    // Symbol -> `.ascii` payload line, and dropped symbol -> surviving symbol. `BTreeMap` keeps
    // the rewrite order-independent and the output deterministic.
    let mut canonical: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    let mut alias: std::collections::BTreeMap<&str, &str> = std::collections::BTreeMap::new();
    let mut index = 0;
    while index < lines.len() {
        if let Some(symbol) = global_definition_symbol(lines[index]) {
            if FAMILIES.iter().any(|family| symbol.starts_with(family)) {
                if let Some(payload) = lines.get(index + 2) {
                    if payload.trim_start().starts_with(".ascii ") {
                        match canonical.get(payload) {
                            Some(survivor) => {
                                alias.insert(symbol, survivor);
                            }
                            None => {
                                canonical.insert(payload, symbol);
                            }
                        }
                        index += 3;
                        continue;
                    }
                }
            }
        }
        index += 1;
    }
    if alias.is_empty() {
        return asm;
    }
    // Rewriting is per LINE: an operand names at most a handful of symbols, so a token walk
    // against a hash map costs O(line length) instead of O(alias count) `contains` scans per
    // line. The naive loop is quadratic in the module's symbol count, and a program that pulls
    // the full builtin prelude (every `eval`-using program ships it) interns THOUSANDS of class
    // blobs across tens of thousands of lines — minutes of compile time for one program.
    let alias_map: crate::fast_hash::FastMap<&str, &str> =
        alias.iter().map(|(dropped, survivor)| (*dropped, *survivor)).collect();
    let mut out = String::with_capacity(asm.len());
    let mut index = 0;
    while index < lines.len() {
        if let Some(symbol) = global_definition_symbol(lines[index]) {
            if alias.contains_key(symbol) {
                index += 3; // the `.globl`, the label, and its `.ascii` payload
                continue;
            }
        }
        let line = lines[index];
        // An `.ascii` payload is string DATA, not a symbol operand: a PHP property may
        // legitimately be named like one of these symbols, and rewriting inside the quotes
        // would change the metadata's bytes (and its length) instead of pointing at the
        // shared blob.
        if line.trim_start().starts_with(".ascii") || !line.contains("_class_") {
            out.push_str(line);
        } else {
            out.push_str(&rewrite_symbols_via_map(line, &alias_map));
        }
        index += 1;
    }
    out
}

/// Rewrites every whole-symbol token in `line` that `alias_map` knows, in one pass.
///
/// A token is a maximal run of symbol bytes (ASCII alphanumerics and underscore), the same
/// boundary rule the dedup has always applied; a token that merely CONTAINS an alias key never
/// matches it. The caller keeps this off `.ascii` payload lines.
fn rewrite_symbols_via_map(line: &str, alias_map: &crate::fast_hash::FastMap<&str, &str>) -> String {
    let is_symbol_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        if is_symbol_byte(bytes[cursor]) {
            let start = cursor;
            while cursor < bytes.len() && is_symbol_byte(bytes[cursor]) {
                cursor += 1;
            }
            let token = &line[start..cursor];
            match alias_map.get(token) {
                Some(survivor) => out.push_str(survivor),
                None => out.push_str(token),
            }
        } else {
            let char_len = line[cursor..].chars().next().map_or(1, |c| c.len_utf8());
            out.push_str(&line[cursor..cursor + char_len]);
            cursor += char_len;
        }
    }
    out
}

/// Returns the symbol a `.globl <symbol>` line names, or `None` for any other line.
fn global_definition_symbol(line: &str) -> Option<&str> {
    line.strip_prefix(".globl ").map(str::trim_end)
}

/// Emits a dense class-id to class-name lookup table for runtime `get_class()`.
///
/// The names are the ones PHP code observes (`ClassInfo::php_name` for an instantiation of a
/// PHPDoc template). Each `_class_name_entries` row is two words: `(name_ptr, name_len)`. Missing
/// class ids point at `_class_name_missing` with length zero so runtime lookups
/// can fail to an empty string without branching into undefined labels.
///
/// `_class_identity_name_entries` has the same shape over the COMPILED names, which `new static`
/// resolves back to a class (`crate::ir::LATE_STATIC_IDENTITY_CLASS`). A row whose compiled name
/// is also its visible name shares the `_class_name_<id>` bytes.
fn emit_class_name_lookup_data(
    out: &mut String,
    max_class_id: Option<u64>,
    class_name_by_id: &HashMap<u64, &String>,
    compiled_name_by_id: &HashMap<u64, &String>,
) {
    let renamed = |class_id: &u64| {
        compiled_name_by_id
            .get(class_id)
            .filter(|compiled| class_name_by_id.get(class_id) != Some(*compiled))
    };
    out.push_str(".p2align 3\n");
    out.push_str(".globl _class_name_count\n_class_name_count:\n");
    out.push_str(&format!(
        "    .quad {}\n",
        max_class_id.map_or(0, |class_id| class_id + 1)
    ));
    out.push_str(".globl _class_name_entries\n_class_name_entries:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if let Some(class_name) = class_name_by_id.get(&class_id) {
                out.push_str(&format!("    .quad _class_name_{}\n", class_id));
                // The PHP byte length, not the Rust one. A class name may hold a non-ASCII byte
                // (`symfony/cache` declares `class \xA9`), carried here in the private-use marker
                // form, and `str::len()` would report the marker's three UTF-8 bytes for one.
                out.push_str(&format!(
                    "    .quad {}\n",
                    crate::string_bytes::literal_byte_len(class_name)
                ));
            } else {
                out.push_str("    .quad _class_name_missing\n");
                out.push_str("    .quad 0\n");
            }
        }
    }
    out.push_str(".globl _class_identity_name_entries\n_class_identity_name_entries:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            if let Some(compiled) = renamed(&class_id) {
                out.push_str(&format!("    .quad _class_identity_name_{}\n", class_id));
                out.push_str(&format!("    .quad {}\n", compiled.len()));
            } else if let Some(class_name) = class_name_by_id.get(&class_id) {
                out.push_str(&format!("    .quad _class_name_{}\n", class_id));
                out.push_str(&format!("    .quad {}\n", class_name.len()));
            } else {
                out.push_str("    .quad _class_name_missing\n");
                out.push_str("    .quad 0\n");
            }
        }
    }
    out.push_str(".globl _class_name_missing\n_class_name_missing:\n");
    out.push_str("    .byte 0\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let Some(class_name) = class_name_by_id.get(&class_id) else {
                continue;
            };
            out.push_str(&format!(
                ".globl _class_name_{0}\n_class_name_{0}:\n",
                class_id
            ));
            // `escaped_bytes` over the decoded PHP bytes, for the reason the length above gives.
            let class_name_bytes = crate::string_bytes::literal_bytes(class_name);
            out.push_str(&format!(
                "    .ascii \"{}\"\n",
                super::instanceof::escaped_bytes(&class_name_bytes)
            ));
            if let Some(compiled) = renamed(&class_id) {
                out.push_str(&format!(
                    ".globl _class_identity_name_{0}\n_class_identity_name_{0}:\n",
                    class_id
                ));
                let compiled_bytes = crate::string_bytes::literal_bytes(compiled);
                out.push_str(&format!(
                    "    .ascii \"{}\"\n",
                    super::instanceof::escaped_bytes(&compiled_bytes)
                ));
            }
        }
    }
    out.push_str("    .p2align 3\n");
}

/// Emits the two globals the var_dump header uses to display `FFI\CData` as
/// `FFI\CData:<C type>`: the CData class id and the byte offset of its hidden
/// `__elephc_type_name` string slot. A program without FFI gets `(-1, 0)`, so the
/// header's compare can never match a real class id.
fn emit_ffi_dump_name_data(out: &mut String, classes: &HashMap<String, ClassInfo>) {
    emit_one_ffi_dump_name(out, classes, "FFI\\CData", "_ffi_cdata");
    emit_one_ffi_dump_name(out, classes, "FFI\\CType", "_ffi_ctype");
}

fn emit_one_ffi_dump_name(
    out: &mut String,
    classes: &HashMap<String, ClassInfo>,
    class_name: &str,
    symbol_prefix: &str,
) {
    let mut class_id: i64 = -1;
    let mut offset: u64 = 0;
    if let Some((_, info)) = classes
        .iter()
        .find(|(name, _)| name.trim_start_matches('\\').eq_ignore_ascii_case(class_name))
    {
        class_id = info.class_id as i64;
        if let Some(index) = info
            .properties
            .iter()
            .position(|(name, _)| name == "__elephc_type_name")
        {
            offset = (8 + index * 16) as u64;
        }
    }
    out.push_str(&format!(".globl {symbol_prefix}_class_id\n{symbol_prefix}_class_id:\n"));
    out.push_str(&format!("    .quad {}\n", class_id));
    out.push_str(&format!(
        ".globl {symbol_prefix}_type_name_offset\n{symbol_prefix}_type_name_offset:\n"
    ));
    out.push_str(&format!("    .quad {}\n", offset));
}

/// Emits a compact `(name_ptr, name_len)` table for runtime class-like name probes.
fn emit_name_lookup_data(
    out: &mut String,
    count_symbol: &str,
    table_symbol: &str,
    label_prefix: &str,
    names: &[String],
) {
    let mut sorted_names: Vec<&String> = names.iter().collect();
    sorted_names.sort();
    for (idx, name) in sorted_names.iter().enumerate() {
        out.push_str(&format!(
            "{0}_{1}:\n    .ascii \"{2}\"\n",
            label_prefix,
            idx,
            escaped_ascii(name)
        ));
    }
    out.push_str(".p2align 3\n");
    out.push_str(&format!(".globl {0}\n{0}:\n", count_symbol));
    out.push_str(&format!("    .quad {}\n", sorted_names.len()));
    out.push_str(&format!(".globl {0}\n{0}:\n", table_symbol));
    for (idx, name) in sorted_names.iter().enumerate() {
        out.push_str(&format!("    .quad {}_{}\n", label_prefix, idx));
        out.push_str(&format!("    .quad {}\n", name.len()));
    }
}

/// Emits the compiled script's canonical path, read by `Throwable::getFile()` and by the
/// ` in <file>:<line>` suffix of `__rt_report_uncaught_exception`.
///
/// Emitted UNCONDITIONALLY, unlike [`emit_eval_reflection_source_file_data`], because an
/// uncaught exception can end any program whether or not it uses eval. The bytes are the same
/// canonicalized string `crate::magic_constants::file_pass` bakes for `__FILE__`, so a program
/// that mentions `__FILE__` already carries them; a length of zero means the module had no source
/// path (a synthesized or in-memory module) and the readers fall back to omitting the location
/// rather than printing an empty filename.
fn emit_script_source_file_data(out: &mut String, source_path: Option<&str>) {
    let source_path = source_path.unwrap_or("");
    out.push_str(".globl _script_source_file\n_script_source_file:\n");
    out.push_str(&format!("    .ascii \"{}\"\n", escaped_ascii(source_path)));
    out.push_str(".p2align 3\n");
    out.push_str(".globl _script_source_file_len\n_script_source_file_len:\n");
    out.push_str(&format!("    .quad {}\n", source_path.len()));
}

/// Emits the source filename used by eval Reflection source-location hooks.
fn emit_eval_reflection_source_file_data(out: &mut String, source_path: Option<&str>) {
    let source_path = source_path.unwrap_or("");
    out.push_str(".globl _eval_reflection_source_file\n_eval_reflection_source_file:\n");
    out.push_str(&format!("    .ascii \"{}\"\n", escaped_ascii(source_path)));
    out.push_str(".p2align 3\n");
    out.push_str(".globl _eval_reflection_source_file_len\n_eval_reflection_source_file_len:\n");
    out.push_str(&format!("    .quad {}\n", source_path.len()));
}

/// Emits AOT method flag rows consumed by eval ReflectionMethod metadata probes.
fn emit_eval_reflection_method_lookup_data(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
    sorted_interfaces: &[(&String, &InterfaceInfo)],
) {
    let mut entries = Vec::new();
    let class_infos = sorted_classes
        .iter()
        .map(|(name, info)| (name.as_str(), *info))
        .collect::<HashMap<_, _>>();
    let interface_infos = sorted_interfaces
        .iter()
        .map(|(name, info)| (name.as_str(), *info))
        .collect::<HashMap<_, _>>();
    let mut index = 0usize;
    for (class_name, class_info) in sorted_classes {
        // php's declaration order, static methods included: an eval-side `getMethods()` lists
        // them as php does, and a static method needs its own flags and declaring class.
        for (method_name, is_static) in php_reflection_method_order(class_name, class_info, &class_infos) {
            let declaring_class = if is_static {
                eval_reflection_static_method_declaring_class(class_name, class_info, method_name)
            } else {
                eval_reflection_instance_method_declaring_class(class_name, class_info, method_name)
            };
            let declaring_info = class_infos.get(declaring_class).copied().unwrap_or(class_info);
            let hook_flag = if !is_static && declaring_info.is_property_hook_method(method_name) {
                EVAL_REFLECTION_METHOD_FLAG_PROPERTY_HOOK
            } else { 0 };
            let flags = eval_reflection_method_flags_with_source_lines(
                if is_static {
                    eval_reflection_static_method_flags(class_info, method_name)
                } else {
                    eval_reflection_instance_method_flags(class_info, method_name) | hook_flag
                },
                declaring_info,
                method_name,
                is_static,
            );
            let declared_name = eval_reflection_declared_method_name(
                &class_infos,
                &interface_infos,
                &[declaring_class, class_name],
                method_name,
            );
            push_eval_reflection_method_lookup_row(
                out,
                &mut entries,
                &mut index,
                class_name,
                &declared_name,
                flags,
                declaring_class,
            );
        }

        // A private method is not inherited, so a descendant of a class with a private
        // constructor has no `__construct` key of its own and the loop above emitted no row
        // for it. PHP still reports one through `ReflectionClass::getConstructor()`, on the
        // DECLARING class, so eval-side reflection needs the row too (issue #869). The row is
        // keyed by the descendant and carries the OWNER as its declaring class and flags.
        //
        // This table backs ReflectionMethod lookups only. `method_exists()` and
        // `get_class_methods()` answer from `class_method`/`class_method_names`, which are
        // untouched here — so they keep reporting `false`/empty for such a descendant, exactly
        // as PHP does.
        let constructor_key = php_symbol_key("__construct");
        if !class_info.methods.contains_key(&constructor_key) {
            if let Some((owner_name, owner_info)) =
                eval_reflection_constructor_owner(&class_infos, class_name)
            {
                let declaring_class = eval_reflection_instance_method_declaring_class(
                    owner_name,
                    owner_info,
                    &constructor_key,
                );
                let flags = eval_reflection_method_flags_with_source_lines(
                    eval_reflection_instance_method_flags(owner_info, &constructor_key),
                    owner_info,
                    &constructor_key,
                    false,
                );
                push_eval_reflection_method_lookup_row(
                    out,
                    &mut entries,
                    &mut index,
                    class_name,
                    &constructor_key,
                    flags,
                    declaring_class,
                );
            }
        }
    }

    for (interface_name, interface_info) in sorted_interfaces {
        let mut methods = interface_info.methods.keys().collect::<Vec<_>>();
        methods.sort();
        for method_name in methods {
            let declaring_interface = eval_reflection_interface_method_declaring_interface(
                interface_name,
                interface_info,
                method_name,
            );
            let declared_name = eval_reflection_declared_method_name(
                &class_infos,
                &interface_infos,
                &[declaring_interface, interface_name],
                method_name,
            );
            push_eval_reflection_method_lookup_row(
                out,
                &mut entries,
                &mut index,
                interface_name,
                &declared_name,
                eval_reflection_interface_method_flags(
                    false,
                    interface_info.methods.get(method_name.as_str()),
                ),
                declaring_interface,
            );
        }

        let mut static_methods = interface_info.static_methods.keys().collect::<Vec<_>>();
        static_methods.sort();
        for method_name in static_methods {
            let declaring_interface = eval_reflection_interface_static_method_declaring_interface(
                interface_name,
                interface_info,
                method_name,
            );
            let declared_name = eval_reflection_declared_method_name(
                &class_infos,
                &interface_infos,
                &[declaring_interface, interface_name],
                method_name,
            );
            push_eval_reflection_method_lookup_row(
                out,
                &mut entries,
                &mut index,
                interface_name,
                &declared_name,
                eval_reflection_interface_method_flags(
                    true,
                    interface_info.static_methods.get(method_name.as_str()),
                ),
                declaring_interface,
            );
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(".globl _eval_reflection_method_count\n_eval_reflection_method_count:\n");
    out.push_str(&format!("    .quad {}\n", entries.len()));
    out.push_str(".globl _eval_reflection_methods\n_eval_reflection_methods:\n");
    for (class_label, class_len, method_label, method_len, flags, declaring_label, declaring_len) in
        entries
    {
        out.push_str(&format!("    .quad {}\n", class_label));
        out.push_str(&format!("    .quad {}\n", class_len));
        out.push_str(&format!("    .quad {}\n", method_label));
        out.push_str(&format!("    .quad {}\n", method_len));
        out.push_str(&format!("    .quad {}\n", flags));
        out.push_str(&format!("    .quad {}\n", declaring_label));
        out.push_str(&format!("    .quad {}\n", declaring_len));
    }
}

/// The method's DECLARED spelling for one eval-visible AOT row, or the key when none is known.
///
/// Every reader of this table compares with `__rt_strcasecmp`, so storing the declaration
/// rather than the lowercase key changes nothing about which row a lookup finds — it only
/// changes what eval REPORTS. Without it, `get_class_methods()` and `ReflectionMethod::
/// getName()` inside `eval()` answered `match` for a method declared `Match`, disagreeing with
/// the same program's AOT reflection as well as with PHP (issue #571).
///
/// `method_decls` already holds the source declarations, flattened trait methods included, so
/// the declaring class-like is consulted first and the reflected one second: an inherited
/// method takes its spelling from where it was written. A compiler-injected class-like has no
/// user source, and keeps the key.
fn eval_reflection_declared_method_name(
    class_infos: &HashMap<&str, &ClassInfo>,
    interface_infos: &HashMap<&str, &InterfaceInfo>,
    owners: &[&str],
    method_key: &str,
) -> String {
    owners
        .iter()
        .find_map(|owner| {
            let owner = owner.trim_start_matches('\\');
            let declarations = class_infos
                .get(owner)
                .map(|info| info.method_decls.as_slice())
                .or_else(|| {
                    interface_infos
                        .get(owner)
                        .map(|info| info.method_decls.as_slice())
                })?;
            declarations
                .iter()
                .find(|method| php_symbol_key(&method.name) == method_key)
                .map(|method| method.name.clone())
        })
        .or_else(|| {
            // A method with no declaration (an enum's `tryFrom`) keeps php's spelling here.
            owners.iter().find_map(|owner| {
                class_infos
                    .get(owner.trim_start_matches('\\'))?
                    .reflection_methods
                    .iter()
                    .find(|name| php_symbol_key(name) == method_key)
                    .cloned()
            })
        })
        .unwrap_or_else(|| method_key.to_string())
}

/// Adds one eval ReflectionMethod lookup row and its backing string labels.
fn push_eval_reflection_method_lookup_row(
    out: &mut String,
    entries: &mut Vec<(String, usize, String, usize, u64, String, usize)>,
    index: &mut usize,
    class_name: &str,
    method_name: &str,
    flags: u64,
    declaring_class: &str,
) {
    let class_label = format!("_eval_reflection_method_class_{}", *index);
    let method_label = format!("_eval_reflection_method_name_{}", *index);
    let declaring_label = format!("_eval_reflection_method_declaring_class_{}", *index);
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        class_label,
        escaped_ascii(class_name)
    ));
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        method_label,
        escaped_ascii(method_name)
    ));
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        declaring_label,
        escaped_ascii(declaring_class)
    ));
    entries.push((
        class_label,
        class_name.len(),
        method_label,
        method_name.len(),
        flags,
        declaring_label,
        declaring_class.len(),
    ));
    *index += 1;
}

/// Adds source start/end line bits to an AOT ReflectionMethod flag word when available.
fn eval_reflection_method_flags_with_source_lines(
    flags: u64,
    class_info: &ClassInfo,
    method_name: &str,
    is_static: bool,
) -> u64 {
    let Some(method) = class_info
        .method_decls
        .iter()
        .find(|method| method.is_static == is_static && php_symbol_key(&method.name) == method_name)
    else {
        return flags;
    };
    let start_line = u64::from(method.span.line);
    if start_line == 0 || start_line > EVAL_REFLECTION_METHOD_SOURCE_LINE_MASK {
        return flags;
    }
    // The parser widens a method's span to its closing brace; a synthesized method has a point
    // span, and then the start line is the best end there is.
    let end_line = u64::from(method.span.end_line);
    let end_line = if end_line < start_line || end_line > EVAL_REFLECTION_METHOD_SOURCE_LINE_MASK {
        start_line
    } else {
        end_line
    };
    flags
        | (start_line << EVAL_REFLECTION_METHOD_SOURCE_START_SHIFT)
        | (end_line << EVAL_REFLECTION_METHOD_SOURCE_END_SHIFT)
}

/// Returns the class name that declares one visible instance method.
/// Lists a class's visible methods in the order php's `ReflectionClass::getMethods()` does.
///
/// php walks the method table: the class's own methods in DECLARATION order, instance and static
/// mixed, then each ancestor's in turn. The signature maps are hashed, and the rows used to be
/// sorted by name, so `getMethods()` came out alphabetical -- symfony's `debug:router` lists
/// routes in the order the attribute loader meets the controller's methods, and that order was
/// wrong. A method whose declaring class is not on the parent chain (a trait's) comes last,
/// by name, so the table stays stable.
fn php_reflection_method_order<'a>(
    class_name: &'a str,
    class_info: &'a ClassInfo,
    class_infos: &HashMap<&str, &'a ClassInfo>,
) -> Vec<(&'a String, bool)> {
    let mut chain: Vec<(&str, &ClassInfo)> = vec![(class_name, class_info)];
    while let Some(parent) = chain.last().and_then(|(_, info)| info.parent.as_deref()) {
        let parent = parent.trim_start_matches('\\');
        if chain.len() > 256 || chain.iter().any(|(name, _)| name.eq_ignore_ascii_case(parent)) {
            break;
        }
        let Some((&name, &info)) = class_infos.get_key_value(parent) else {
            break;
        };
        chain.push((name, info));
    }
    let mut members: Vec<(&'a String, bool, usize, u32, u32)> = Vec::new();
    for (method_name, is_static) in class_info
        .methods
        .keys()
        .map(|name| (name, false))
        .chain(class_info.static_methods.keys().map(|name| (name, true)))
    {
        let declaring = if is_static {
            eval_reflection_static_method_declaring_class(class_name, class_info, method_name)
        } else {
            eval_reflection_instance_method_declaring_class(class_name, class_info, method_name)
        };
        let rank = chain
            .iter()
            .position(|(name, _)| name.eq_ignore_ascii_case(declaring))
            .unwrap_or(chain.len());
        let (line, col) = chain
            .get(rank)
            .and_then(|(_, info)| {
                info.method_decls
                    .iter()
                    .find(|method| method.name.eq_ignore_ascii_case(method_name))
            })
            .map_or((u32::MAX, u32::MAX), |method| (method.span.line, method.span.col));
        members.push((method_name, is_static, rank, line, col));
    }
    // `reflection_methods` is php's order; the declaring-class rank and source position only
    // order what it does not list.
    let listed: HashMap<String, usize> = class_info
        .reflection_methods
        .iter()
        .enumerate()
        .map(|(position, name)| (crate::names::php_symbol_key(name), position))
        .collect();
    members.sort_by_cached_key(|member| {
        (
            listed.get(member.0.as_str()).copied().unwrap_or(usize::MAX),
            member.2,
            member.3,
            member.4,
            member.0.clone(),
        )
    });
    members
        .into_iter()
        .map(|(name, is_static, ..)| (name, is_static))
        .collect()
}

/// Walks to the class whose `__construct` PHP runs when `class_name` is instantiated.
///
/// The same rule as [`crate::types::constructor_owner`], over the borrowed map this emitter
/// already builds: reproducing the walk here avoids cloning every `ClassInfo` into the owned
/// map that function takes. A cycle in the parent chain terminates the walk rather than
/// hanging the emitter.
fn eval_reflection_constructor_owner<'a>(
    class_infos: &HashMap<&'a str, &'a ClassInfo>,
    class_name: &'a str,
) -> Option<(&'a str, &'a ClassInfo)> {
    let mut current = Some(class_name);
    let mut seen = crate::fast_hash::FastSet::default();
    while let Some(name) = current {
        if !seen.insert(name) {
            return None;
        }
        let (owner_name, info) = class_infos.get_key_value(name)?;
        if info.methods.contains_key("__construct") {
            return Some((owner_name, info));
        }
        current = info.parent.as_deref();
    }
    None
}

/// Returns the class name that declares one visible instance method.
///
/// Reads the declaring-class map AOT reflection reads, before the implementing class: the two
/// differ where a compiler-injected body keeps an inherited final method's declarer, as
/// `PDOException::getCode()` keeps `Exception`.
fn eval_reflection_instance_method_declaring_class<'a>(
    reflected_class: &'a str,
    class_info: &'a ClassInfo,
    method_name: &str,
) -> &'a str {
    class_info
        .method_declaring_classes
        .get(method_name)
        .or_else(|| class_info.method_impl_classes.get(method_name))
        .map(String::as_str)
        .unwrap_or(reflected_class)
}

/// Returns the class name that declares one visible static method, reading the same
/// declaring-class map as AOT reflection before the implementing class.
fn eval_reflection_static_method_declaring_class<'a>(
    reflected_class: &'a str,
    class_info: &'a ClassInfo,
    method_name: &str,
) -> &'a str {
    class_info
        .static_method_declaring_classes
        .get(method_name)
        .or_else(|| class_info.static_method_impl_classes.get(method_name))
        .map(String::as_str)
        .unwrap_or(reflected_class)
}

/// Returns the interface name that declares one visible instance method.
fn eval_reflection_interface_method_declaring_interface<'a>(
    reflected_interface: &'a str,
    interface_info: &'a InterfaceInfo,
    method_name: &str,
) -> &'a str {
    interface_info
        .method_declaring_interfaces
        .get(method_name)
        .map(String::as_str)
        .unwrap_or(reflected_interface)
}

/// Returns the interface name that declares one visible static method.
fn eval_reflection_interface_static_method_declaring_interface<'a>(
    reflected_interface: &'a str,
    interface_info: &'a InterfaceInfo,
    method_name: &str,
) -> &'a str {
    interface_info
        .static_method_declaring_interfaces
        .get(method_name)
        .map(String::as_str)
        .unwrap_or(reflected_interface)
}

/// Returns eval ReflectionMethod bitflags for one instance method entry.
///
/// The ABSTRACT bit reads `abstract_methods`, not whether `method_impl_classes` still names an
/// emitted symbol: codegen's `runtime_class_infos()` trims `method_impl_classes` down to methods
/// with a live EIR/intrinsic-wrapper symbol so vtable emission never references a dead-code-
/// eliminated label, and a native class's method is routinely unreachable from AOT-compiled code
/// when only eval-owned code calls it (that is exactly how a native exception's `getMessage()`
/// looks to a program whose only compiled entry point is a bootstrap file). `abstract_methods` is
/// never trimmed, so it stays a faithful "declared abstract in PHP" signal independent of this
/// build's reachability.
fn eval_reflection_instance_method_flags(class_info: &ClassInfo, method_name: &str) -> u64 {
    let visibility = class_info
        .method_visibilities
        .get(method_name)
        .unwrap_or(&Visibility::Public);
    let mut flags = eval_reflection_method_visibility_flags(visibility);
    if class_info.final_methods.contains(method_name) {
        flags |= EVAL_REFLECTION_METHOD_FLAG_FINAL;
    }
    if class_info.abstract_methods.contains(method_name) {
        flags |= EVAL_REFLECTION_METHOD_FLAG_ABSTRACT;
    }
    if class_info.methods.get(method_name).is_some_and(|sig| sig.by_ref_return) {
        flags |= EVAL_REFLECTION_METHOD_FLAG_RETURNS_REFERENCE;
    }
    flags
}

/// Returns eval ReflectionMethod bitflags for one static method entry.
///
/// See `eval_reflection_instance_method_flags` for why the ABSTRACT bit reads
/// `abstract_static_methods` rather than `static_method_impl_classes`.
fn eval_reflection_static_method_flags(class_info: &ClassInfo, method_name: &str) -> u64 {
    let visibility = class_info
        .static_method_visibilities
        .get(method_name)
        .unwrap_or(&Visibility::Public);
    let mut flags =
        EVAL_REFLECTION_METHOD_FLAG_STATIC | eval_reflection_method_visibility_flags(visibility);
    if class_info.final_static_methods.contains(method_name) {
        flags |= EVAL_REFLECTION_METHOD_FLAG_FINAL;
    }
    if class_info.abstract_static_methods.contains(method_name) {
        flags |= EVAL_REFLECTION_METHOD_FLAG_ABSTRACT;
    }
    if class_info.static_methods.get(method_name).is_some_and(|sig| sig.by_ref_return) {
        flags |= EVAL_REFLECTION_METHOD_FLAG_RETURNS_REFERENCE;
    }
    flags
}

/// Returns eval ReflectionMethod bitflags for one interface method entry.
fn eval_reflection_interface_method_flags(is_static: bool, signature: Option<&FunctionSig>) -> u64 {
    let mut flags = EVAL_REFLECTION_METHOD_FLAG_PUBLIC | EVAL_REFLECTION_METHOD_FLAG_ABSTRACT;
    if is_static {
        flags |= EVAL_REFLECTION_METHOD_FLAG_STATIC;
    }
    if signature.is_some_and(|sig| sig.by_ref_return) {
        flags |= EVAL_REFLECTION_METHOD_FLAG_RETURNS_REFERENCE;
    }
    flags
}

/// Converts method visibility metadata into eval ReflectionMethod flag bits.
fn eval_reflection_method_visibility_flags(visibility: &Visibility) -> u64 {
    match visibility {
        Visibility::Public => EVAL_REFLECTION_METHOD_FLAG_PUBLIC,
        Visibility::Protected => EVAL_REFLECTION_METHOD_FLAG_PROTECTED,
        Visibility::Private => EVAL_REFLECTION_METHOD_FLAG_PRIVATE,
    }
}

/// Emits AOT property flag rows consumed by eval ReflectionProperty metadata probes.
fn emit_eval_reflection_property_lookup_data(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
) {
    let mut entries = Vec::new();
    let mut index = 0usize;
    for (class_name, class_info) in sorted_classes {
        // One row per property php's reflection sees on the class, in its order: an ancestor's
        // private property is not one, so `new ReflectionProperty(Child::class, 'parentPrivate')`
        // finds no row and raises, and `getProperties()` lists the class's own first. An instance
        // name can own two slots when the class shadows an ancestor's private property; the
        // visible one is the class's own, the last.
        for property_name in &class_info.reflection_properties {
            let instance_slot = class_info
                .properties
                .iter()
                .rposition(|(name, _)| name == property_name);
            let (flags, declaring_class) = if let Some(slot) = instance_slot {
                (
                    eval_reflection_instance_property_flags(class_info, slot, property_name),
                    eval_reflection_instance_property_declaring_class(
                        class_name,
                        class_info,
                        property_name,
                    ),
                )
            } else if let Some(slot) = class_info
                .static_properties
                .iter()
                .position(|(name, _)| name == property_name)
            {
                (
                    eval_reflection_static_property_flags(class_info, slot, property_name),
                    eval_reflection_static_property_declaring_class(
                        class_name,
                        class_info,
                        property_name,
                    ),
                )
            } else {
                continue;
            };
            if class_property_is_hidden(declaring_class, property_name) {
                continue;
            }
            let class_label = format!("_eval_reflection_property_class_{}", index);
            let property_label = format!("_eval_reflection_property_name_{}", index);
            let declaring_label = format!("_eval_reflection_property_declaring_class_{}", index);
            out.push_str(&format!(
                ".globl {0}\n{0}:\n    .ascii \"{1}\"\n",
                class_label,
                escaped_ascii(class_name)
            ));
            out.push_str(&format!(
                ".globl {0}\n{0}:\n    .ascii \"{1}\"\n",
                property_label,
                escaped_ascii(property_name)
            ));
            out.push_str(&format!(
                ".globl {0}\n{0}:\n    .ascii \"{1}\"\n",
                declaring_label,
                escaped_ascii(declaring_class)
            ));
            entries.push((
                class_label,
                class_name.len(),
                property_label,
                property_name.len(),
                flags,
                declaring_label,
                declaring_class.len(),
            ));
            index += 1;
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(".globl _eval_reflection_property_count\n_eval_reflection_property_count:\n");
    out.push_str(&format!("    .quad {}\n", entries.len()));
    out.push_str(".globl _eval_reflection_properties\n_eval_reflection_properties:\n");
    for (class_label, class_len, property_label, property_len, flags, declaring_label, declaring_len) in
        entries
    {
        out.push_str(&format!("    .quad {}\n", class_label));
        out.push_str(&format!("    .quad {}\n", class_len));
        out.push_str(&format!("    .quad {}\n", property_label));
        out.push_str(&format!("    .quad {}\n", property_len));
        out.push_str(&format!("    .quad {}\n", flags));
        out.push_str(&format!("    .quad {}\n", declaring_label));
        out.push_str(&format!("    .quad {}\n", declaring_len));
    }
}

/// Returns the class name that declares one visible instance property.
fn eval_reflection_instance_property_declaring_class<'a>(
    reflected_class: &'a str,
    class_info: &'a ClassInfo,
    property_name: &str,
) -> &'a str {
    class_info
        .property_declaring_classes
        .get(property_name)
        .map(String::as_str)
        .unwrap_or(reflected_class)
}

/// Returns the class name that declares one visible static property.
fn eval_reflection_static_property_declaring_class<'a>(
    reflected_class: &'a str,
    class_info: &'a ClassInfo,
    property_name: &str,
) -> &'a str {
    class_info
        .static_property_declaring_classes
        .get(property_name)
        .map(String::as_str)
        .unwrap_or(reflected_class)
}

/// Emits AOT class rows consumed by eval ReflectionClass metadata probes.
///
/// Each row stores the canonical name, class flags, an optional doc comment, and an optional
/// declaration file. The shared row keeps eval bridge lookups keyed identically.
fn emit_eval_reflection_class_lookup_data(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
    sorted_interfaces: &[(&String, &InterfaceInfo)],
    declared_trait_source_lines: &HashMap<String, u32>,
    declared_class_source_files: &HashMap<String, String>,
) {
    let mut entries = Vec::new();
    let mut index = 0usize;
    let parents: HashMap<String, Option<&str>> = sorted_classes
        .iter()
        .map(|&(name, info)| {
            (
                php_symbol_key(name.trim_start_matches('\\')),
                info.parent.as_deref(),
            )
        })
        .collect();
    for (class_name, class_info) in sorted_classes {
        let flags = eval_reflection_class_flags(class_name, class_info, &parents);
        let source_file = declared_class_source_file(declared_class_source_files, class_name);
        if flags == 0 && source_file.is_none() {
            continue;
        }
        let class_label = format!("_eval_reflection_class_name_{}", index);
        out.push_str(&format!(
            "{0}:\n    .ascii \"{1}\"\n",
            class_label,
            escaped_ascii(class_name)
        ));
        let doc_comment = class_info.doc_comment.as_deref();
        let doc_label = doc_comment.map(|_| format!("_eval_reflection_class_doc_{}", index));
        if let (Some(doc_label), Some(doc_comment)) = (&doc_label, doc_comment) {
            out.push_str(&format!(
                "{0}:\n    .ascii \"{1}\"\n",
                doc_label,
                escaped_ascii(doc_comment)
            ));
        }
        let source_file_label = source_file.map(|_| format!("_eval_reflection_class_file_{}", index));
        if let (Some(source_file_label), Some(source_file)) = (&source_file_label, source_file) {
            out.push_str(&format!(
                "{0}:\n    .ascii \"{1}\"\n",
                source_file_label,
                escaped_ascii(source_file)
            ));
        }
        entries.push((
            class_label,
            class_name.len(),
            flags,
            doc_label,
            doc_comment.map_or(0, str::len),
            source_file_label,
            source_file.map_or(0, str::len),
        ));
        index += 1;
    }
    for (interface_name, interface_info) in sorted_interfaces {
        let flags = eval_reflection_interface_flags(interface_info);
        let source_file = declared_class_source_file(declared_class_source_files, interface_name);
        if flags == 0 && source_file.is_none() {
            continue;
        }
        let class_label = format!("_eval_reflection_class_name_{}", index);
        out.push_str(&format!(
            "{0}:\n    .ascii \"{1}\"\n",
            class_label,
            escaped_ascii(interface_name)
        ));
        let doc_comment = interface_info.doc_comment.as_deref();
        let doc_label = doc_comment.map(|_| format!("_eval_reflection_class_doc_{}", index));
        if let (Some(doc_label), Some(doc_comment)) = (&doc_label, doc_comment) {
            out.push_str(&format!(
                "{0}:\n    .ascii \"{1}\"\n",
                doc_label,
                escaped_ascii(doc_comment)
            ));
        }
        let source_file_label = source_file.map(|_| format!("_eval_reflection_class_file_{}", index));
        if let (Some(source_file_label), Some(source_file)) = (&source_file_label, source_file) {
            out.push_str(&format!(
                "{0}:\n    .ascii \"{1}\"\n",
                source_file_label,
                escaped_ascii(source_file)
            ));
        }
        entries.push((
            class_label,
            interface_name.len(),
            flags,
            doc_label,
            doc_comment.map_or(0, str::len),
            source_file_label,
            source_file.map_or(0, str::len),
        ));
        index += 1;
    }
    let mut sorted_trait_lines = declared_trait_source_lines.iter().collect::<Vec<_>>();
    sorted_trait_lines
        .sort_by(|(left_name, _), (right_name, _)| left_name.cmp(right_name));
    for (trait_name, line) in sorted_trait_lines {
        let flags = eval_reflection_trait_flags(*line);
        let source_file = declared_class_source_file(declared_class_source_files, trait_name);
        if flags == 0 && source_file.is_none() {
            continue;
        }
        let class_label = format!("_eval_reflection_class_name_{}", index);
        out.push_str(&format!(
            "{0}:\n    .ascii \"{1}\"\n",
            class_label,
            escaped_ascii(trait_name)
        ));
        let source_file_label = source_file.map(|_| format!("_eval_reflection_class_file_{}", index));
        if let (Some(source_file_label), Some(source_file)) = (&source_file_label, source_file) {
            out.push_str(&format!(
                "{0}:\n    .ascii \"{1}\"\n",
                source_file_label,
                escaped_ascii(source_file)
            ));
        }
        entries.push((
            class_label,
            trait_name.len(),
            flags,
            None,
            0,
            source_file_label,
            source_file.map_or(0, str::len),
        ));
        index += 1;
    }

    out.push_str(".p2align 3\n");
    out.push_str(".globl _eval_reflection_class_count\n_eval_reflection_class_count:\n");
    out.push_str(&format!("    .quad {}\n", entries.len()));
    out.push_str(".globl _eval_reflection_classes\n_eval_reflection_classes:\n");
    for (class_label, class_len, flags, doc_label, doc_len, source_file_label, source_file_len) in entries {
        out.push_str(&format!("    .quad {}\n", class_label));
        out.push_str(&format!("    .quad {}\n", class_len));
        out.push_str(&format!("    .quad {}\n", flags));
        out.push_str(&format!("    .quad {}\n", doc_label.unwrap_or_else(|| "0".to_string())));
        out.push_str(&format!("    .quad {}\n", doc_len));
        out.push_str(&format!("    .quad {}\n", source_file_label.unwrap_or_else(|| "0".to_string())));
        out.push_str(&format!("    .quad {}\n", source_file_len));
    }
}

/// Finds one declaration source path with PHP's case-insensitive class-name rules.
fn declared_class_source_file<'a>(
    source_files: &'a HashMap<String, String>,
    class_name: &str,
) -> Option<&'a str> {
    let class_name = class_name.trim_start_matches('\\');
    source_files
        .get(&php_symbol_key(class_name))
        .map(String::as_str)
        .or_else(|| {
            source_files
                .iter()
                .find(|(candidate, _)| {
                    candidate
                        .trim_start_matches('\\')
                        .eq_ignore_ascii_case(class_name)
                })
                .map(|(_, source_file)| source_file.as_str())
        })
}

/// Returns eval ReflectionClass flag bits retained for one generated/AOT class.
fn eval_reflection_class_flags(
    class_name: &str,
    class_info: &ClassInfo,
    parents: &HashMap<String, Option<&str>>,
) -> u64 {
    let mut flags = 0;
    if class_info.is_final {
        flags |= EVAL_REFLECTION_CLASS_FLAG_FINAL;
    }
    if class_info.is_abstract {
        flags |= EVAL_REFLECTION_CLASS_FLAG_ABSTRACT;
    }
    if class_info.is_readonly_class {
        flags |= EVAL_REFLECTION_CLASS_FLAG_READONLY;
    }
    // php's `isInstantiable()`: a class you can write `new` in front of. Abstract classes are out,
    // and so is a class whose constructor is not public -- a singleton with a private constructor
    // is a shape Symfony's container uses. The flag word carried neither, so every generated class
    // answered `false`.
    if eval_reflection_class_is_instantiable(class_info) {
        flags |= EVAL_REFLECTION_CLASS_FLAG_INSTANTIABLE;
    }
    // The run-time `new ReflectionClass($name)` reads these two predicates from this word too, and
    // it carried neither: every compiled class answered `isCloneable()` false (so DeepClone never
    // cloned its prototype and built objects through a path that returned null) and
    // `isIterable()` false for every Iterator.
    if eval_reflection_class_is_cloneable(class_name, class_info, parents) {
        flags |= EVAL_REFLECTION_CLASS_FLAG_CLONEABLE;
    }
    if !class_info.is_abstract
        && class_info
            .interfaces
            .iter()
            .any(|name| name == "Iterator" || name == "IteratorAggregate")
    {
        flags |= EVAL_REFLECTION_CLASS_FLAG_ITERABLE;
    }
    // A class the compiler INJECTED -- ArrayObject and its family -- is internal in php's sense:
    // it has no source of its own, which is exactly what the dummy declaration span says. Without
    // the bit the reflection fallback reads "not internal" and answers `isUserDefined()` true for
    // a builtin, because it derives that answer from this one.
    if class_info.declaration_span == crate::span::Span::dummy() {
        flags |= EVAL_REFLECTION_CLASS_FLAG_INTERNAL;
    }
    flags |= eval_reflection_source_line_flags(
        class_info.declaration_span.line,
        class_info.declaration_span.end_line,
    );
    flags
}

/// Whether a parent chain, starting at `parent`, reaches `Exception` or `Error`.
///
/// `parents` maps every generated class key to its parent name; the walk is bounded by the
/// number of classes so a cyclic table cannot spin.
fn descends_from_throwable_base<'a>(
    mut parent: Option<&'a str>,
    parents: &HashMap<String, Option<&'a str>>,
) -> bool {
    for _ in 0..=parents.len() {
        let Some(name) = parent else {
            return false;
        };
        let key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
        if matches!(key.as_str(), "exception" | "error") {
            return true;
        }
        parent = parents.get(&key).copied().flatten();
    }
    false
}

/// Returns php's `ReflectionClass::isCloneable()` for one generated class.
///
/// A concrete class is cloneable unless it declares a non-public `__clone`. The classes whose
/// storage the runtime manages -- throwables, generators, fibers, reflection objects -- are not,
/// in php as in elephc (their `clone` is refused). `parents` maps every generated class to its
/// parent, to walk a throwable's chain.
fn eval_reflection_class_is_cloneable(
    class_name: &str,
    class_info: &ClassInfo,
    parents: &HashMap<String, Option<&str>>,
) -> bool {
    if class_info.is_abstract {
        return false;
    }
    let key = crate::names::php_symbol_key(class_name.trim_start_matches('\\'));
    let runtime_managed = matches!(
        key.as_str(),
        "throwable" | "error" | "exception" | "generator" | "fiber" | "closure"
    ) || (class_info.is_internal && key.starts_with("reflection"))
        // Every throwable, however deep below Exception or Error: a user class's interface list
        // does not carry the Throwable it inherits, so the parent chain is walked.
        || class_info.interfaces.iter().any(|interface| {
            crate::names::php_symbol_key(interface.trim_start_matches('\\')) == "throwable"
        })
        || descends_from_throwable_base(class_info.parent.as_deref(), parents);
    if runtime_managed {
        return false;
    }
    let clone = crate::names::php_symbol_key("__clone");
    match class_info.method_visibilities.get(&clone) {
        Some(Visibility::Public) | None => true,
        Some(_) => false,
    }
}

/// Returns php's `ReflectionClass::isInstantiable()` for one generated class.
fn eval_reflection_class_is_instantiable(class_info: &ClassInfo) -> bool {
    if class_info.is_abstract {
        return false;
    }
    let constructor = crate::names::php_symbol_key("__construct");
    match class_info.method_visibilities.get(&constructor) {
        Some(Visibility::Public) | None => true,
        Some(_) => false,
    }
}

/// Returns eval ReflectionClass source-location bits retained for one generated/AOT interface.
fn eval_reflection_interface_flags(interface_info: &InterfaceInfo) -> u64 {
    EVAL_REFLECTION_CLASS_FLAG_INTERFACE
        | eval_reflection_source_line_flags(
            interface_info.declaration_span.line,
            interface_info.declaration_span.end_line,
        )
}

/// Returns eval ReflectionClass source-location bits retained for one generated/AOT trait.
fn eval_reflection_trait_flags(line: u32) -> u64 {
    eval_reflection_source_line_flags(line, line)
}

/// Encodes declaration line metadata into high ReflectionClass flag bits.
///
/// The declaration's START and END lines are different numbers -- php's `getEndLine()` is the line
/// the closing brace sits on -- and packing the start into both slots made every generated class
/// report a one-line body.
fn eval_reflection_source_line_flags(line: u32, end_line: u32) -> u64 {
    let start_line = u64::from(line);
    if start_line == 0 || start_line > EVAL_REFLECTION_CLASS_SOURCE_LINE_MASK {
        return 0;
    }
    let end_line = u64::from(end_line.max(line));
    let end_line = if end_line > EVAL_REFLECTION_CLASS_SOURCE_LINE_MASK {
        start_line
    } else {
        end_line
    };
    (start_line << EVAL_REFLECTION_CLASS_SOURCE_START_SHIFT)
        | (end_line << EVAL_REFLECTION_CLASS_SOURCE_END_SHIFT)
}

/// Emits class-like/interface-name rows consumed by eval ReflectionClass metadata probes.
fn emit_eval_reflection_class_interface_lookup_data(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
    interfaces: &HashMap<String, InterfaceInfo>,
) {
    let mut entries = Vec::new();
    let mut index = 0usize;
    for (class_name, class_info) in sorted_classes {
        for interface_name in &class_info.interfaces {
            if !elephc_builtin_contract::interface_is_php_visible(class_name, interface_name) {
                continue;
            }
            push_eval_reflection_class_interface_row(
                out,
                &mut entries,
                &mut index,
                class_name,
                interface_name,
            );
        }
    }

    let mut sorted_interfaces: Vec<&String> = interfaces.keys().collect();
    sorted_interfaces.sort();
    for interface_name in sorted_interfaces {
        for parent_name in eval_reflection_interface_parent_names(interface_name, interfaces) {
            push_eval_reflection_class_interface_row(
                out,
                &mut entries,
                &mut index,
                interface_name,
                &parent_name,
            );
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(
        ".globl _eval_reflection_class_interface_count\n_eval_reflection_class_interface_count:\n",
    );
    out.push_str(&format!("    .quad {}\n", entries.len()));
    out.push_str(".globl _eval_reflection_class_interfaces\n_eval_reflection_class_interfaces:\n");
    for (class_label, class_len, interface_label, interface_len) in entries {
        out.push_str(&format!("    .quad {}\n", class_label));
        out.push_str(&format!("    .quad {}\n", class_len));
        out.push_str(&format!("    .quad {}\n", interface_label));
        out.push_str(&format!("    .quad {}\n", interface_len));
    }
}

/// Adds one class-like/interface-name row and its backing string labels.
fn push_eval_reflection_class_interface_row(
    out: &mut String,
    entries: &mut Vec<(String, usize, String, usize)>,
    index: &mut usize,
    class_name: &str,
    interface_name: &str,
) {
    let class_label = format!("_eval_reflection_class_interface_class_{}", *index);
    let interface_label = format!("_eval_reflection_class_interface_name_{}", *index);
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        class_label,
        escaped_ascii(class_name)
    ));
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        interface_label,
        escaped_ascii(interface_name)
    ));
    entries.push((
        class_label,
        class_name.len(),
        interface_label,
        interface_name.len(),
    ));
    *index += 1;
}

/// Emits class-like/trait-name rows consumed by eval `class_uses()` metadata probes.
fn emit_eval_reflection_class_trait_lookup_data(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
    declared_trait_uses: &HashMap<String, Vec<String>>,
) {
    let mut entries = Vec::new();
    let mut index = 0usize;
    for (class_name, class_info) in sorted_classes {
        for trait_name in &class_info.used_traits {
            push_eval_reflection_class_trait_row(
                out,
                &mut entries,
                &mut index,
                class_name,
                trait_name,
            );
        }
    }

    let mut sorted_traits: Vec<&String> = declared_trait_uses.keys().collect();
    sorted_traits.sort();
    for trait_name in sorted_traits {
        if let Some(used_traits) = declared_trait_uses.get(trait_name) {
            for used_trait in used_traits {
                push_eval_reflection_class_trait_row(
                    out,
                    &mut entries,
                    &mut index,
                    trait_name,
                    used_trait,
                );
            }
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(".globl _eval_reflection_class_trait_count\n_eval_reflection_class_trait_count:\n");
    out.push_str(&format!("    .quad {}\n", entries.len()));
    out.push_str(".globl _eval_reflection_class_traits\n_eval_reflection_class_traits:\n");
    for (class_label, class_len, trait_label, trait_len) in entries {
        out.push_str(&format!("    .quad {}\n", class_label));
        out.push_str(&format!("    .quad {}\n", class_len));
        out.push_str(&format!("    .quad {}\n", trait_label));
        out.push_str(&format!("    .quad {}\n", trait_len));
    }
}

/// Adds one class-like/trait-name row and its backing string labels.
fn push_eval_reflection_class_trait_row(
    out: &mut String,
    entries: &mut Vec<(String, usize, String, usize)>,
    index: &mut usize,
    class_name: &str,
    trait_name: &str,
) {
    let class_label = format!("_eval_reflection_class_trait_class_{}", *index);
    let trait_label = format!("_eval_reflection_class_trait_name_{}", *index);
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        class_label,
        escaped_ascii(class_name)
    ));
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        trait_label,
        escaped_ascii(trait_name)
    ));
    entries.push((class_label, class_name.len(), trait_label, trait_name.len()));
    *index += 1;
}

/// Emits class/alias and class/source rows consumed by eval `getTraitAliases()`.
fn emit_eval_reflection_class_trait_alias_lookup_data(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
) {
    let mut alias_entries = Vec::new();
    let mut source_entries = Vec::new();
    let mut index = 0usize;
    for (class_name, class_info) in sorted_classes {
        for (alias, source) in &class_info.trait_aliases {
            push_eval_reflection_class_trait_alias_row(
                out,
                &mut alias_entries,
                &mut source_entries,
                &mut index,
                class_name,
                alias,
                source,
            );
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(
        ".globl _eval_reflection_class_trait_alias_count\n_eval_reflection_class_trait_alias_count:\n",
    );
    out.push_str(&format!("    .quad {}\n", alias_entries.len()));
    out.push_str(".globl _eval_reflection_class_trait_aliases\n_eval_reflection_class_trait_aliases:\n");
    for (class_label, class_len, alias_label, alias_len) in alias_entries {
        out.push_str(&format!("    .quad {}\n", class_label));
        out.push_str(&format!("    .quad {}\n", class_len));
        out.push_str(&format!("    .quad {}\n", alias_label));
        out.push_str(&format!("    .quad {}\n", alias_len));
    }
    out.push_str(
        ".globl _eval_reflection_class_trait_alias_sources\n_eval_reflection_class_trait_alias_sources:\n",
    );
    for (class_label, class_len, source_label, source_len) in source_entries {
        out.push_str(&format!("    .quad {}\n", class_label));
        out.push_str(&format!("    .quad {}\n", class_len));
        out.push_str(&format!("    .quad {}\n", source_label));
        out.push_str(&format!("    .quad {}\n", source_len));
    }
}

/// Adds one class/trait-alias row and its backing string labels.
fn push_eval_reflection_class_trait_alias_row(
    out: &mut String,
    alias_entries: &mut Vec<(String, usize, String, usize)>,
    source_entries: &mut Vec<(String, usize, String, usize)>,
    index: &mut usize,
    class_name: &str,
    alias: &str,
    source: &str,
) {
    let class_label = format!("_eval_reflection_class_trait_alias_class_{}", *index);
    let alias_label = format!("_eval_reflection_class_trait_alias_name_{}", *index);
    let source_label = format!("_eval_reflection_class_trait_alias_source_{}", *index);
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        class_label,
        escaped_ascii(class_name)
    ));
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        alias_label,
        escaped_ascii(alias)
    ));
    out.push_str(&format!(
        "{0}:\n    .ascii \"{1}\"\n",
        source_label,
        escaped_ascii(source)
    ));
    alias_entries.push((class_label.clone(), class_name.len(), alias_label, alias.len()));
    source_entries.push((class_label, class_name.len(), source_label, source.len()));
    *index += 1;
}

/// Emits `_interface_ancestor_ptrs`, indexed by interface id, each entry pointing at that
/// interface's `[count, ancestor_id...]` list (every interface it extends, transitively).
///
/// `__rt_class_name_is_a` answers `is_a('Child', 'Base', true)` for two interface NAMES through it:
/// the class-side matcher walks only a class's parents and implemented interfaces, so Symfony's
/// `CheckTypeDeclarationsPass` found its DI `ContainerInterface` incompatible with PSR's.
fn emit_interface_ancestor_tables(
    out: &mut String,
    interfaces: &HashMap<String, InterfaceInfo>,
    sorted_interfaces: &[(&String, &InterfaceInfo)],
) {
    out.push_str(".globl _interface_ancestor_ptrs\n_interface_ancestor_ptrs:\n");
    let Some(max_id) = sorted_interfaces.iter().map(|(_, info)| info.interface_id).max() else {
        return;
    };
    let by_id: HashMap<u64, &String> =
        sorted_interfaces.iter().map(|(name, info)| (info.interface_id, *name)).collect();
    for id in 0..=max_id {
        if by_id.contains_key(&id) {
            out.push_str(&format!("    .quad _interface_ancestors_{id}\n"));
        } else {
            out.push_str("    .quad _class_interfaces_missing\n");
        }
    }
    for (name, info) in sorted_interfaces {
        out.push_str(&format!("_interface_ancestors_{}:\n", info.interface_id));
        let ids: Vec<u64> = eval_reflection_interface_parent_names(name, interfaces)
            .iter()
            .filter_map(|parent| eval_reflection_interface_entry(parent, interfaces))
            .map(|(_, parent)| parent.interface_id)
            .collect();
        out.push_str(&format!("    .quad {}\n", ids.len()));
        for id in ids {
            out.push_str(&format!("    .quad {id}\n"));
        }
    }
}

/// Returns direct and inherited parent interface names for one generated interface.
fn eval_reflection_interface_parent_names(
    interface_name: &str,
    interfaces: &HashMap<String, InterfaceInfo>,
) -> Vec<String> {
    let mut names = Vec::new();
    collect_eval_reflection_interface_parent_names(interface_name, interfaces, &mut names);
    names
}

/// Recursively appends interface parents without duplicating case-insensitive names.
fn collect_eval_reflection_interface_parent_names(
    interface_name: &str,
    interfaces: &HashMap<String, InterfaceInfo>,
    names: &mut Vec<String>,
) {
    let Some((_, interface_info)) = eval_reflection_interface_entry(interface_name, interfaces)
    else {
        return;
    };
    for parent in &interface_info.parents {
        let parent_name = eval_reflection_interface_entry(parent, interfaces)
            .map(|(name, _)| name.to_string())
            .unwrap_or_else(|| parent.clone());
        if names
            .iter()
            .any(|name| php_symbol_key(name) == php_symbol_key(&parent_name))
        {
            continue;
        }
        names.push(parent_name.clone());
        collect_eval_reflection_interface_parent_names(&parent_name, interfaces, names);
    }
}

/// Returns the canonical generated interface entry for a possibly case-varied name.
fn eval_reflection_interface_entry<'a>(
    interface_name: &str,
    interfaces: &'a HashMap<String, InterfaceInfo>,
) -> Option<(&'a str, &'a InterfaceInfo)> {
    if let Some((name, info)) = interfaces.get_key_value(interface_name) {
        return Some((name.as_str(), info));
    }
    interfaces
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(interface_name))
        .map(|(name, info)| (name.as_str(), info))
}

/// Returns eval ReflectionProperty bitflags for one instance property slot.
fn eval_reflection_instance_property_flags(
    class_info: &ClassInfo,
    slot: usize,
    property_name: &str,
) -> u64 {
    let visibility = class_info
        .property_visibilities
        .get(property_name)
        .unwrap_or(&Visibility::Public);
    let mut flags = eval_reflection_visibility_flags(visibility);
    if class_info.final_properties.contains(property_name) {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_FINAL;
    }
    if class_info.abstract_properties.contains(property_name) {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_ABSTRACT;
    }
    if class_info.readonly_properties.contains(property_name) {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_READONLY;
    }
    if class_info.promoted_properties.contains(property_name) {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_PROMOTED;
    }
    if class_info.property_is_virtual(property_name) {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_VIRTUAL;
    }
    match class_info.property_set_visibilities.get(property_name) {
        Some(Visibility::Protected) => flags |= EVAL_REFLECTION_PROPERTY_FLAG_PROTECTED_SET,
        Some(Visibility::Private) => flags |= EVAL_REFLECTION_PROPERTY_FLAG_PRIVATE_SET,
        Some(Visibility::Public) | None => {}
    }
    if class_info.defaults.get(slot).is_some_and(Option::is_some) {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_HAS_DEFAULT_VALUE;
    }
    flags
}

/// Returns eval ReflectionProperty bitflags for one static property slot.
fn eval_reflection_static_property_flags(
    class_info: &ClassInfo,
    slot: usize,
    property_name: &str,
) -> u64 {
    let visibility = class_info
        .static_property_visibilities
        .get(property_name)
        .unwrap_or(&Visibility::Public);
    let mut flags =
        EVAL_REFLECTION_PROPERTY_FLAG_STATIC | eval_reflection_visibility_flags(visibility);
    if class_info.final_static_properties.contains(property_name) {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_FINAL;
    }
    if class_info
        .static_defaults
        .get(slot)
        .is_some_and(Option::is_some)
    {
        flags |= EVAL_REFLECTION_PROPERTY_FLAG_HAS_DEFAULT_VALUE;
    }
    flags
}

/// Converts a property visibility into eval ReflectionProperty bitflags.
fn eval_reflection_visibility_flags(visibility: &Visibility) -> u64 {
    match visibility {
        Visibility::Public => EVAL_REFLECTION_PROPERTY_FLAG_PUBLIC,
        Visibility::Protected => EVAL_REFLECTION_PROPERTY_FLAG_PROTECTED,
        Visibility::Private => EVAL_REFLECTION_PROPERTY_FLAG_PRIVATE,
    }
}

/// Emits the callable-function name table and pointer table for user-defined functions.
/// Each function name is emitted as an ASCII label; the pointer table references
/// either the active variant symbol for polymorphic functions or zero.
fn emit_callable_function_data(
    out: &mut String,
    functions: &HashMap<String, FunctionSig>,
    function_variant_groups: &HashSet<String>,
) {
    let mut sorted_functions: Vec<&String> = functions.keys().collect();
    sorted_functions.sort();
    for (idx, name) in sorted_functions.iter().enumerate() {
        out.push_str(&format!(
            ".globl _callable_user_fn_name_{0}\n_callable_user_fn_name_{0}:\n    .ascii \"{1}\"\n",
            idx,
            escaped_ascii(name)
        ));
    }
    out.push_str(".p2align 3\n");
    out.push_str(".globl _callable_user_function_count\n_callable_user_function_count:\n");
    out.push_str(&format!("    .quad {}\n", sorted_functions.len()));
    out.push_str(".globl _callable_user_function_table\n_callable_user_function_table:\n");
    for (idx, name) in sorted_functions.iter().enumerate() {
        out.push_str(&format!("    .quad _callable_user_fn_name_{}\n", idx));
        out.push_str(&format!("    .quad {}\n", name.len()));
        if function_variant_groups.contains(name.as_str()) {
            out.push_str(&format!(
                "    .quad {}\n",
                function_variant_active_symbol(name)
            ));
        } else {
            out.push_str("    .quad 0\n");
        }
    }
}

/// Emits the `_classes_by_name` lookup table used by `__rt_new_by_name`
/// for `new $variable()` dynamic instantiation (Phase 10 user-wrapper
/// dispatch). Each registered class contributes a 32-byte entry:
///
///   [0..8)   name_ptr   — pointer to the class-name ASCII bytes
///   [8..16)  name_len   — count of name bytes
///   [16..24) class_id   — runtime class id (matches the static
///                         `class_info.class_id` stamped by
///                         `__rt_heap_alloc` callers)
///   [24..32) obj_size: class id, properties, optional dynamic hash and
///                         (a Throwable's creation line is its `line` slot)
///
/// The accompanying `_classes_by_name_count` symbol holds the entry count
/// so the runtime helper can bound its linear scan.
///
/// A class that owns its PHP-visible name (`ClassInfo::owns_php_name`) contributes a second
/// entry under that name, after every compiled name, so `new $name()` and `unserialize()` find
/// the instantiation of a PHPDoc template that `Box` stands for.
fn emit_classes_by_name_table(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
    _classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) {
    let php_name_owners: Vec<(&String, &ClassInfo, &String)> = sorted_classes
        .iter()
        .filter(|(_, class_info)| class_info.owns_php_name)
        .filter_map(|(class_name, class_info)| {
            class_info.php_name.as_ref().map(|php_name| (*class_name, *class_info, php_name))
        })
        .collect();
    // A `class_alias` name is the original class itself: its row carries the original's id and
    // payload size, so a name only a run-time string spells reaches the same class.
    let mut class_aliases: Vec<(usize, String, &ClassInfo, &String)> = Vec::new();
    for (alias, original) in crate::class_alias_table::all() {
        let taken = sorted_classes.iter().any(|(name, _)| name.eq_ignore_ascii_case(&alias))
            || php_name_owners.iter().any(|(_, _, seen)| seen.eq_ignore_ascii_case(&alias))
            || class_aliases.iter().any(|(_, seen, _, _)| seen.eq_ignore_ascii_case(&alias));
        let target = sorted_classes.iter().find(|(name, _)| name.eq_ignore_ascii_case(&original));
        if let (false, Some((class_name, class_info))) = (taken, target) {
            class_aliases.push((class_aliases.len(), alias, class_info, class_name));
        }
    }
    for (index, alias, _, _) in &class_aliases {
        out.push_str(&format!(
            ".globl _class_by_name_alias_{0}\n_class_by_name_alias_{0}:\n    .ascii \"{1}\"\n",
            index,
            escaped_ascii(alias)
        ));
    }
    for (class_name, class_info) in sorted_classes {
        out.push_str(&format!(
            ".globl _class_by_name_str_{0}\n_class_by_name_str_{0}:\n    .ascii \"{1}\"\n",
            class_info.class_id,
            escaped_ascii(class_name)
        ));
    }
    for (_, class_info, php_name) in &php_name_owners {
        out.push_str(&format!(
            ".globl _class_by_php_name_str_{0}\n_class_by_php_name_str_{0}:\n    .ascii \"{1}\"\n",
            class_info.class_id,
            escaped_ascii(php_name)
        ));
    }
    out.push_str(".p2align 3\n");
    out.push_str(".globl _classes_by_name_count\n_classes_by_name_count:\n");
    out.push_str(&format!(
        "    .quad {}\n",
        sorted_classes.len() + php_name_owners.len() + class_aliases.len()
    ));
    out.push_str(".globl _classes_by_name\n_classes_by_name:\n");
    let object_size = |class_name: &str, class_info: &ClassInfo| {
        class_by_name_allocation_size(class_name, class_info)
            + usize::from(crate::codegen_support::throwable_layout::ordinary_creation_line_offset(class_name, _classes).is_some()) * 8
    };
    for (class_name, class_info) in sorted_classes {
        out.push_str(&format!(
            "    .quad _class_by_name_str_{}\n",
            class_info.class_id
        ));
        out.push_str(&format!("    .quad {}\n", class_name.len()));
        out.push_str(&format!("    .quad {}\n", class_info.class_id));
        out.push_str(&format!("    .quad {}\n", object_size(class_name, class_info)));
    }
    for (class_name, class_info, php_name) in &php_name_owners {
        out.push_str(&format!(
            "    .quad _class_by_php_name_str_{}\n",
            class_info.class_id
        ));
        out.push_str(&format!("    .quad {}\n", php_name.len()));
        out.push_str(&format!("    .quad {}\n", class_info.class_id));
        out.push_str(&format!("    .quad {}\n", object_size(class_name, class_info)));
    }
    for (index, alias, class_info, class_name) in &class_aliases {
        out.push_str(&format!("    .quad _class_by_name_alias_{index}\n"));
        out.push_str(&format!("    .quad {}\n", alias.len()));
        out.push_str(&format!("    .quad {}\n", class_info.class_id));
        out.push_str(&format!("    .quad {}\n", object_size(class_name, class_info)));
    }
}

/// Returns the PHP object payload bytes required by one class layout.
/// Bytes `__rt_new_by_name` allocates (and zeroes) for one class.
///
/// `Fiber` and `Generator` are fiber-shaped: `__rt_object_free_deep` releases their coroutine
/// stack, transfer value, start arguments and yielded key/value at fixed offsets up to
/// `FIBER_OBJECT_SIZE`, however the object was made -- and skips the property walk, so the
/// declared-property size (`_class_object_payload_sizes`) stays what it is. Allocated by name at
/// that declared size -- every interpreter-created generator is -- the object was a few bytes
/// long, and freeing it read and zeroed the blocks after it: some unrelated live value lost its
/// storage, and which one depended on heap layout alone. Zeroed at full size, each of those
/// releases is the no-op it is on a coroutine that never started.
fn class_by_name_allocation_size(class_name: &str, class_info: &ClassInfo) -> usize {
    let declared = class_object_payload_size(class_name, class_info);
    if class_name.eq_ignore_ascii_case("Fiber") || class_name.eq_ignore_ascii_case("Generator") {
        declared.max(crate::codegen_support::runtime::FIBER_OBJECT_SIZE as usize)
    } else {
        declared
    }
}

/// Returns the bytes `__rt_new_by_name` allocates (and zeroes) for one class layout.
///
/// Delegates to the single shared size authority so `_class_object_payload_sizes` (read by
/// `__rt_object_free_deep`) can never disagree with the allocation sites again.
fn class_object_payload_size(class_name: &str, class_info: &ClassInfo) -> usize {
    crate::types::object_payload_size(class_name, class_info)
}

/// Emits dense per-class metadata for typed property slots that must begin uninitialized.
/// `__rt_new_by_name` consumes these physical offsets after zeroing a dynamically selected
/// class layout, preserving the marker used by direct EIR object allocation and `isset()`.
fn emit_class_uninitialized_property_marker_tables(
    out: &mut String,
    max_class_id: Option<u64>,
    class_info_by_id: &HashMap<u64, &ClassInfo>,
) {
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let Some(class_info) = class_info_by_id.get(&class_id) else {
                continue;
            };
            let offsets = class_uninitialized_property_marker_offsets(class_info);
            if offsets.is_empty() {
                continue;
            }
            out.push_str(&format!(
                ".globl _class_uninit_prop_offsets_{0}\n_class_uninit_prop_offsets_{0}:\n",
                class_id
            ));
            for offset in offsets {
                out.push_str(&format!("    .quad {}\n", offset));
            }
        }
    }

    out.push_str(".globl _class_uninit_prop_counts\n_class_uninit_prop_counts:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let count = class_info_by_id
                .get(&class_id)
                .map(|class_info| class_uninitialized_property_marker_offsets(class_info).len())
                .unwrap_or(0);
            out.push_str(&format!("    .quad {}\n", count));
        }
    }

    out.push_str(".globl _class_uninit_prop_offset_ptrs\n_class_uninit_prop_offset_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let has_offsets = class_info_by_id
                .get(&class_id)
                .is_some_and(|class_info| !class_uninitialized_property_marker_offsets(class_info).is_empty());
            if has_offsets {
                out.push_str(&format!("    .quad _class_uninit_prop_offsets_{}\n", class_id));
            } else {
                out.push_str("    .quad 0\n");
            }
        }
    }
}

/// Emits dense per-class metadata for OBJECT-OWNED REFERENCE property slots.
///
/// Such a slot does not hold a value: it holds a pointer to a managed reference cell the object owns,
/// because somewhere in the program a reference was taken to the property (`$r = &$this->prop`,
/// or a by-reference return). Every read and every write of that property therefore dereferences
/// the slot — including the `$this->prop = <default>` statements in `_class_propinit_<id>`.
///
/// The direct EIR allocator (`emit_object_allocation`) allocates one cell per such slot right
/// after zeroing the layout. `__rt_new_by_name` allocates from a class id chosen at RUN time and
/// so cannot see that list at its call sites; without this table it left the slot at the zero the
/// layout wipe put there, and the very first property-default store dereferenced null — a SIGSEGV
/// inside the property-init thunk, with no PHP-level diagnostic. These offsets let the by-name
/// allocator reproduce the direct allocator's observable state exactly, the same way
/// `_class_uninit_prop_offsets_*` does for typed-uninitialized slots.
///
/// Each row is three words: the slot offset, the payload descriptor tag and a flag for a declared,
/// default-less slot whose cell starts with the uninitialized sentinel. The rows come from
/// `ClassInfo::owned_reference_property_slots`, the same source the direct allocator uses, and the
/// cell is built by `__rt_reference_cell_new` just as there.
fn emit_class_owned_reference_property_tables(
    out: &mut String,
    max_class_id: Option<u64>,
    class_info_by_id: &HashMap<u64, &ClassInfo>,
) {
    let mut guard_rows = String::new();
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let Some(class_info) = class_info_by_id.get(&class_id) else {
                continue;
            };
            let offsets = class_owned_reference_property_offsets(class_info);
            if offsets.is_empty() {
                continue;
            }
            out.push_str(&format!(
                ".globl _class_ref_prop_offsets_{0}\n_class_ref_prop_offsets_{0}:\n",
                class_id
            ));
            for (row, (offset, tag, starts_uninitialized, guard)) in offsets.into_iter().enumerate() {
                // The last three words carry a typed property's reference guard: the diagnostic
                // suffix pointer and length, and the acceptance code (0 = an ordinary cell).
                let (suffix_symbol, suffix_len, code) = match &guard {
                    Some((suffix, code)) => {
                        let symbol = format!("_class_ref_prop_guard_{}_{}", class_id, row);
                        let escaped = suffix.replace('\\', "\\\\").replace('"', "\\\"");
                        guard_rows.push_str(&format!("{symbol}:\n    .ascii \"{escaped}\"\n"));
                        (symbol, suffix.len(), *code)
                    }
                    None => ("0".to_string(), 0, 0),
                };
                out.push_str(&format!(
                    "    .quad {}, {}, {}, {}, {}, {}\n",
                    offset, tag, starts_uninitialized as u8, suffix_symbol, suffix_len, code
                ));
            }
        }
    }

    out.push_str(&guard_rows);
    out.push_str("    .balign 8\n"); // the byte strings above must not misalign the quad tables that follow
    out.push_str(".globl _class_ref_prop_counts\n_class_ref_prop_counts:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let count = class_info_by_id
                .get(&class_id)
                .map(|class_info| class_owned_reference_property_offsets(class_info).len())
                .unwrap_or(0);
            out.push_str(&format!("    .quad {}\n", count));
        }
    }

    out.push_str(".globl _class_ref_prop_offset_ptrs\n_class_ref_prop_offset_ptrs:\n");
    if let Some(max_class_id) = max_class_id {
        for class_id in 0..=max_class_id {
            let has_offsets = class_info_by_id.get(&class_id).is_some_and(|class_info| {
                !class_owned_reference_property_offsets(class_info).is_empty()
            });
            if has_offsets {
                out.push_str(&format!("    .quad _class_ref_prop_offsets_{}\n", class_id));
            } else {
                out.push_str("    .quad 0\n");
            }
        }
    }
}

/// Returns `(slot offset, descriptor tag, starts uninitialized)` for the object-owned reference
/// properties of one class layout, exactly what the direct allocator hands `__rt_reference_cell_new`.
fn class_owned_reference_property_offsets(
    class_info: &ClassInfo,
) -> Vec<(usize, i64, bool, Option<crate::types::PropertyReferenceGuard>)> {
    class_info
        .owned_reference_property_slots()
        .into_iter()
        .map(|(offset, php_type, starts_uninitialized, guard)| {
            (
                offset,
                crate::codegen_support::runtime::reference_cells::payload_tag(&php_type),
                starts_uninitialized,
                guard,
            )
        })
        .collect()
}

/// Returns high-word offsets for property slots that require the typed-uninitialized marker.
/// Dynamic construction begins from a zeroed object, so these offsets make its observable state
/// identical to the direct object allocator before property-default initialization runs.
fn class_uninitialized_property_marker_offsets(class_info: &ClassInfo) -> Vec<usize> {
    class_info.uninitialized_property_marker_offsets()
}

/// Returns whether this class layout stores a dynamic-property hash tail.
fn class_uses_dynamic_property_tail(class_name: &str, class_info: &ClassInfo) -> bool {
    class_name == "stdClass" || class_info.has_property_hash_storage()
}

/// Returns whether this class's reviewed contract renders dynamic properties before
/// a foldable `__debugInfo()` projection.
fn class_contract_dumps_dynamic_first(class_name: &str) -> bool {
    elephc_builtin_contract::lookup_class(class_name)
        .is_some_and(|contract| contract.dump_dynamic_properties_first)
}

/// The number of fixed-slot stream-wrapper methods recorded per class in
/// `_user_wrapper_vtable_<class_id>`. Slot order matches the runtime fopen
/// dispatch (Phase 10): 0 stream_open, 1 stream_close, 2 stream_read,
/// 3 stream_write, 4 stream_eof, 5 stream_tell, 6 stream_seek, 7 stream_flush,
/// 8 stream_stat (fd-based `fstat()` on an open wrapper stream), 9 url_stat
/// (path-based `file_exists()`/`is_file()`/`filesize()` on a `scheme://` URL).
/// G1 reserves the full PHP `StreamWrapper` surface so slot indices stay stable
/// as the dispatch is filled in: 10 stream_cast, 11 stream_lock (`flock()`),
/// 12 stream_truncate (`ftruncate()`), 13 stream_set_option, 14 stream_metadata,
/// 15 unlink, 16 rename, 17 mkdir, 18 rmdir, 19 dir_opendir, 20 dir_readdir,
/// 21 dir_closedir, 22 dir_rewinddir. Slots whose dispatch is not yet wired are
/// still emitted (zero when the class does not declare the method); the runtime
/// only reaches a slot when the corresponding builtin routes to it.
/// Each slot is either a method-symbol pointer (when the class declares the
/// method publicly) or zero. Stat helpers normalize declared arrays and boxed
/// Mixed results. Two metadata words follow the method slots: the existing
/// boxed-result mask and stream_cast's declared result representation.
pub(crate) const USER_WRAPPER_VTABLE_SLOTS: usize = 23;

/// Byte offset of the boxed-result mask that follows the method pointers in every
/// `_user_wrapper_vtable_<class_id>`. Single authority for the layout: the emitter
/// writes the quad at this position and the runtime helpers read it from here.
pub(crate) const USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET: usize = USER_WRAPPER_VTABLE_SLOTS * 8;

/// Byte offset of stream_cast's erased result representation after the existing mask.
pub(crate) const USER_WRAPPER_VTABLE_CAST_RESULT_OFFSET: usize = (USER_WRAPPER_VTABLE_SLOTS + 1) * 8;

/// Describes stream_cast's native return registers without confusing integer and resource values.
fn user_wrapper_cast_result_tag(class_info: &ClassInfo) -> u64 {
    let Some(sig) = class_info.methods.get("stream_cast") else { return 8; };
    match sig.return_type.codegen_repr() {
        PhpType::Str => 1,
        PhpType::Float => 2,
        PhpType::Bool | PhpType::False => 3,
        PhpType::Array(_) => 4,
        PhpType::AssocArray { .. } => 5,
        PhpType::Object(_) => 6,
        PhpType::Mixed | PhpType::Union(_) | PhpType::Iterable => 7,
        PhpType::Void | PhpType::Never => 8,
        PhpType::Resource(_) => 9,
        PhpType::Callable => 10,
        _ => 0,
    }
}

/// The number of fixed-slot stream-filter methods recorded per class in
/// `_user_filter_vtable_<class_id>` (Phase 10 tier 3). Slot order:
/// 0 filter, 1 onCreate, 2 onClose. Slot 3 is a non-method "arity" flag:
/// 0 = elephc-simplified `filter(string $data): string`, 1 = PHP-canonical
/// `filter($in, $out, &$consumed, $closing): int` with bucket brigades.
/// Slot 4 is a non-method byte offset for `php_user_filter::$params`, or zero
/// when the class has no statically declared params property.
/// Slot 5 is a bitmask of boxed Mixed parameter representations for brigade calls.
/// The flag is read by the runtime dispatcher to choose which code path
/// to invoke. Adding the flag inline in the vtable lets the dispatcher
/// branch with a single load + cmp.
pub(crate) const USER_FILTER_VTABLE_SLOTS: usize = 6;

/// Returns true when a method key belongs to the fixed-ABI stream-wrapper
/// vtable surface dispatched by the runtime with raw arguments.
pub(crate) fn is_user_wrapper_contract_method(method_key: &str) -> bool {
    USER_WRAPPER_METHOD_NAMES.contains(&method_key)
}

/// Returns php's `streamWrapper` prototype type for an UNDECLARED contract-method parameter.
///
/// The runtime dispatches these methods with raw fixed-ABI arguments (a path as its pointer and
/// length, an option word as a plain integer), and the interpreter coerces its arguments to the
/// published signature. An undeclared parameter therefore has to publish the prototype's type:
/// left at the checker's `int` seed, `include 'mem://...'` handed `stream_open()` the path coerced
/// to `0`, and a compiled `fopen()` handed it the path pointer as an integer. `stream_metadata()`'s
/// `$value` is any value: the runtime hands it over boxed, so it publishes `mixed` -- left at the
/// `int` seed, psysh's `\count($values)` was refused at compile time.
pub(crate) fn user_wrapper_contract_param_type(method_key: &str, index: usize) -> Option<PhpType> {
    let types: &[PhpType] = match method_key {
        "stream_open" => &[PhpType::Str, PhpType::Str, PhpType::Int, PhpType::Str],
        "stream_read" | "stream_lock" | "stream_truncate" | "stream_cast" => &[PhpType::Int],
        "stream_write" => &[PhpType::Str],
        "stream_seek" => &[PhpType::Int, PhpType::Int],
        "stream_set_option" => &[PhpType::Int, PhpType::Int, PhpType::Int],
        "url_stat" | "rmdir" | "dir_opendir" => &[PhpType::Str, PhpType::Int],
        "stream_metadata" => &[PhpType::Str, PhpType::Int, PhpType::Mixed],
        "unlink" => &[PhpType::Str],
        "rename" => &[PhpType::Str, PhpType::Str],
        "mkdir" => &[PhpType::Str, PhpType::Int, PhpType::Int],
        _ => &[],
    };
    types.get(index).cloned()
}

/// Returns true when a method key belongs to the fixed-ABI user-filter
/// vtable surface dispatched by the runtime with raw arguments.
pub(crate) fn is_user_filter_contract_method(method_key: &str) -> bool {
    USER_FILTER_METHOD_NAMES.contains(&method_key)
}

const USER_FILTER_METHOD_NAMES: [&str; 3] = [
    "filter",
    "oncreate",
    "onclose",
];

/// Vtable slots whose runtime helper reads the method's result as a RAW STRING PAIR
/// (pointer + length in the string-result registers) rather than as a boxed Mixed.
///
/// A wrapper method is called through its own ABI, and that ABI follows its return
/// type: `: string` returns the pair, while the union the PHP manual declares —
/// `stream_read(): string|false`, `dir_readdir(): string|false` — has codegen
/// representation `Mixed` and returns a single boxed pointer instead. The helper read
/// the pair registers either way, so the manual's signature yielded the right length
/// and the wrong bytes, silently. `user_wrapper_boxed_result_mask` records which slots
/// need the conversion so the helper can do it.
///
/// The stat slots are deliberately absent: they already expect a boxed Mixed (see the
/// note on `USER_WRAPPER_VTABLE_SLOTS`), so a union return is the shape they want.
const USER_WRAPPER_STRING_RESULT_SLOTS: [usize; 2] = [2, 20];

/// Slots whose helper reads a raw integer or boolean out of the result register.
///
/// These need the same treatment as the string slots for the opposite reason: real
/// wrapper code does NOT annotate `stream_tell(): int`, so the undeclared form —
/// which returns a boxed cell — is the common one, and reading that register as a
/// raw integer answered a pointer.
///
/// `dir_closedir` and `dir_rewinddir` are absent because nothing reads their result;
/// `stream_stat`/`url_stat` already expect a boxed Mixed and `stream_cast` normalizes
/// both shapes itself, so converting any of those would break a correct result.
const USER_WRAPPER_SCALAR_RESULT_SLOTS: [usize; 13] =
    [0, 3, 4, 5, 6, 7, 11, 12, 15, 16, 17, 18, 19];


/// Returns the bitmask stored after the method pointers, where bit `i` marks a slot
/// whose method returns a boxed Mixed although its helper expects the raw string pair.
///
/// The mask is APPENDED to the vtable rather than kept in a table of its own: every
/// existing slot offset stays where it is, no second dense per-class-id pointer table
/// is emitted, and a helper that does not care never loads it.
fn user_wrapper_boxed_result_mask(class_info: &ClassInfo) -> u64 {
    let mut mask = 0u64;
    let slots = USER_WRAPPER_STRING_RESULT_SLOTS
        .iter()
        .chain(USER_WRAPPER_SCALAR_RESULT_SLOTS.iter())
        .copied();
    for slot in slots {
        let method_name = USER_WRAPPER_METHOD_NAMES[slot];
        let returns_boxed = class_info
            .methods
            .get(method_name)
            .is_some_and(|sig| matches!(sig.return_type.codegen_repr(), PhpType::Mixed));
        if returns_boxed {
            mask |= 1 << slot;
        }
    }
    mask
}

const USER_WRAPPER_METHOD_NAMES: [&str; USER_WRAPPER_VTABLE_SLOTS] = [
    "stream_open",
    "stream_close",
    "stream_read",
    "stream_write",
    "stream_eof",
    "stream_tell",
    "stream_seek",
    "stream_flush",
    "stream_stat",
    "url_stat",
    "stream_cast",
    "stream_lock",
    "stream_truncate",
    "stream_set_option",
    "stream_metadata",
    "unlink",
    "rename",
    "mkdir",
    "rmdir",
    "dir_opendir",
    "dir_readdir",
    "dir_closedir",
    "dir_rewinddir",
];

/// Returns true when the class declares a PUBLIC `__set` (the engine's wrapper-context
/// property write reaches it before `stream_open`).
fn class_has_public_set_method(class_info: &ClassInfo) -> bool {
    class_info.methods.keys().any(|method| {
        php_symbol_key(method) == "__set"
            && class_info
                .method_visibilities
                .get(method)
                .is_some_and(|visibility| matches!(visibility, Visibility::Public))
    })
}

/// Returns true when the class declares a PUBLIC `__call` (PHP's dynamic-call fallback).
fn class_has_public_call_method(class_info: &ClassInfo) -> bool {
    class_info.methods.keys().any(|method| {
        php_symbol_key(method) == "__call"
            && class_info
                .method_visibilities
                .get(method)
                .is_some_and(|visibility| matches!(visibility, Visibility::Public))
    })
}

/// Returns true when a class publishes at least one of the eight
/// stream-wrapper methods publicly — i.e. when it is plausibly a stream
/// wrapper. Classes that miss this filter share `_user_wrapper_vtable_missing`
/// (all zeros) instead of emitting their own all-zero table.
fn class_has_user_wrapper_method(class_info: &ClassInfo) -> bool {
    USER_WRAPPER_METHOD_NAMES.iter().any(|method_name| {
        let is_public = class_info
            .method_visibilities
            .get(*method_name)
            .is_some_and(|visibility| matches!(visibility, Visibility::Public));
        let has_impl = class_info.method_impl_classes.contains_key(*method_name);
        is_public && has_impl
    })
}

/// Returns true when a class publishes at least one of the three
/// stream-filter methods publicly (filter / onCreate / onClose). Classes
/// that miss this filter share `_user_filter_vtable_missing` instead of
/// emitting their own all-zero table.
fn class_has_user_filter_method(class_info: &ClassInfo) -> bool {
    USER_FILTER_METHOD_NAMES.iter().any(|method_name| {
        let is_public = class_info
            .method_visibilities
            .get(*method_name)
            .is_some_and(|visibility| matches!(visibility, Visibility::Public));
        let has_impl = class_info.method_impl_classes.contains_key(*method_name);
        is_public && has_impl
    })
}

/// Emits runtime metadata for user filter vtable.
fn emit_user_filter_vtable(
    out: &mut String,
    class_info: &ClassInfo,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<(), String> {
    if !class_has_user_filter_method(class_info) {
        return Ok(());
    }
    out.push_str("    .p2align 3\n");
    out.push_str(&format!(
        ".globl _user_filter_vtable_{0}\n_user_filter_vtable_{0}:\n",
        class_info.class_id
    ));
    for method_name in &USER_FILTER_METHOD_NAMES {
        let is_public = class_info
            .method_visibilities
            .get(*method_name)
            .is_some_and(|visibility| matches!(visibility, Visibility::Public));
        if is_public && class_info.method_impl_classes.contains_key(*method_name) {
            out.push_str(&format!(
                "    .quad {}\n",
                source_instance_method_entry(class_info, method_name, classes)?
            ));
        } else {
            out.push_str("    .quad 0\n");
        }
    }
    // -- slot 3: filter()-arity flag (0 = 1-arg string contract, 1 = 4-arg brigade)
    // The arity is detected by counting the visible parameters of filter() when
    // it lives on this class. 4 params → PHP-canonical
    // filter($in, $out, &$consumed, $closing): int. Anything else → 1-arg.
    let brigade_arity = class_info
        .methods
        .get("filter")
        .map(source_method_adapters::source_visible_signature)
        .transpose()?
        .map(|sig| sig.params.len() == 4)
        .unwrap_or(false);
    out.push_str(&format!("    .quad {}\n", if brigade_arity { 1 } else { 0 }));
    let params_offset = class_info
        .property_offsets
        .get("params")
        .copied()
        .unwrap_or(0);
    out.push_str(&format!("    .quad {}\n", params_offset));
    // Slot 5 describes referent representations; consumed remains an address in both ABIs.
    let boxed_params = class_info.methods.get("filter")
        .map(source_method_adapters::source_visible_signature).transpose()?
        .map(|sig| sig.params.iter().take(4).enumerate().fold(0u32, |mask, (index, (_, ty))| {
            if matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
                mask | (1 << index)
            } else { mask }
        })).unwrap_or(0);
    out.push_str(&format!("    .quad {boxed_params}\n"));

    Ok(())
}

/// Emits runtime metadata for user wrapper vtable.
fn emit_user_wrapper_vtable(
    out: &mut String,
    class_info: &ClassInfo,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<(), String> {
    if !class_has_user_wrapper_method(class_info) {
        return Ok(());
    }
    out.push_str("    .p2align 3\n");
    out.push_str(&format!(
        ".globl _user_wrapper_vtable_{0}\n_user_wrapper_vtable_{0}:\n",
        class_info.class_id
    ));
    for method_name in &USER_WRAPPER_METHOD_NAMES {
        let is_public = class_info
            .method_visibilities
            .get(*method_name)
            .is_some_and(|visibility| matches!(visibility, Visibility::Public));
        if is_public && class_info.method_impl_classes.contains_key(*method_name) {
            out.push_str(&format!(
                "    .quad {}\n",
                source_instance_method_entry(class_info, method_name, classes)?
            ));
        } else {
            out.push_str("    .quad 0\n");
        }
    }
    // Preserve the mask offset and append the cast-result ABI tag after it.
    out.push_str(&format!(
        "    .quad {}\n",
        user_wrapper_boxed_result_mask(class_info)
    ));
    out.push_str(&format!("    .quad {}\n", user_wrapper_cast_result_tag(class_info)));
    Ok(())
}

/// Emits the per-class callable-method name table and count for __invoke support.
/// Only public instance methods are included. Each method name is emitted as an
/// ASCII label; the table is indexed by class_id at runtime.
fn emit_class_callable_methods(out: &mut String, class_name: &str, class_info: &ClassInfo) {
    let mut public_methods: Vec<&String> = class_info
        .methods
        .keys()
        .filter(|method_name| {
            class_info
                .method_visibilities
                .get(*method_name)
                .is_some_and(|visibility| matches!(visibility, Visibility::Public))
                && elephc_builtin_contract::lookup_class(class_name)
                    .is_none_or(|class| class.method_is_php_visible(method_name))
        })
        .collect();
    public_methods.sort();
    for method_name in &public_methods {
        out.push_str(&format!(
            ".globl _class_callable_method_name_{0}_{1}\n_class_callable_method_name_{0}_{1}:\n    .ascii \"{2}\"\n",
            class_info.class_id,
            mangle_fqn(method_name),
            escaped_ascii(method_name)
        ));
    }
    out.push_str(".p2align 3\n");
    out.push_str(&format!(
        ".globl _class_callable_methods_{0}\n_class_callable_methods_{0}:\n",
        class_info.class_id
    ));
    out.push_str(&format!("    .quad {}\n", public_methods.len()));
    for method_name in public_methods {
        out.push_str(&format!(
            "    .quad _class_callable_method_name_{}_{}\n",
            class_info.class_id,
            mangle_fqn(method_name)
        ));
        out.push_str(&format!("    .quad {}\n", method_name.len()));
    }
}

/// Emits the static-callable method table for ReflectionMethod support on static methods.
/// For each class with public static methods, emits class-name and method-name labels,
/// then builds an entries table of (class_name_ptr, class_name_len, method_name_ptr, method_name_len).
///
/// A class that owns its PHP-visible name (`ClassInfo::owns_php_name`) also lists its methods
/// under that name, so `is_callable([$name, 'm'])` holds for the written name of a PHPDoc
/// template.
fn emit_static_callable_method_data(out: &mut String, sorted_classes: &[(&String, &ClassInfo)]) {
    let mut entries = Vec::new();
    let mut aliases = Vec::new();
    for (class_name, class_info) in sorted_classes {
        let mut public_static_methods: Vec<&String> = class_info
            .static_methods
            .keys()
            .filter(|method_name| {
                class_info
                    .static_method_visibilities
                    .get(*method_name)
                    .is_some_and(|visibility| matches!(visibility, Visibility::Public))
            })
            .collect();
        public_static_methods.sort();
        if public_static_methods.is_empty() {
            continue;
        }

        out.push_str(&format!(
            ".globl _class_callable_static_class_name_{0}\n_class_callable_static_class_name_{0}:\n    .ascii \"{1}\"\n",
            class_info.class_id,
            escaped_ascii(class_name)
        ));
        for method_name in public_static_methods {
            out.push_str(&format!(
                ".globl _class_callable_static_method_name_{0}_{1}\n_class_callable_static_method_name_{0}_{1}:\n    .ascii \"{2}\"\n",
                class_info.class_id,
                mangle_fqn(method_name),
                escaped_ascii(method_name)
            ));
            entries.push((class_info.class_id, class_name.as_str(), method_name.as_str()));
            if let Some(php_name) = class_info.php_name.as_ref().filter(|_| class_info.owns_php_name) {
                aliases.push((class_info.class_id, php_name.as_str(), method_name.as_str()));
            }
        }
        if let Some(php_name) = class_info.php_name.as_ref().filter(|_| class_info.owns_php_name) {
            out.push_str(&format!(
                ".globl _class_callable_static_php_name_{0}\n_class_callable_static_php_name_{0}:\n    .ascii \"{1}\"\n",
                class_info.class_id,
                escaped_ascii(php_name)
            ));
        }
    }

    out.push_str(".p2align 3\n");
    out.push_str(".globl _class_callable_static_method_count\n_class_callable_static_method_count:\n");
    out.push_str(&format!("    .quad {}\n", entries.len() + aliases.len()));
    out.push_str(".globl _class_callable_static_method_table\n_class_callable_static_method_table:\n");
    let rows = entries
        .into_iter()
        .map(|(class_id, class_name, method_name)| ("class_name", class_id, class_name, method_name))
        .chain(aliases.into_iter().map(|(class_id, php_name, method_name)| {
            ("php_name", class_id, php_name, method_name)
        }));
    for (label_kind, class_id, class_name, method_name) in rows {
        out.push_str(&format!(
            "    .quad _class_callable_static_{}_{}\n",
            label_kind, class_id
        ));
        out.push_str(&format!("    .quad {}\n", class_name.len()));
        out.push_str(&format!(
            "    .quad _class_callable_static_method_name_{}_{}\n",
            class_id,
            mangle_fqn(method_name)
        ));
        out.push_str(&format!("    .quad {}\n", method_name.len()));
    }
}

/// Returns the symbol name to use for an interface method table entry.
/// Returns a wrapper symbol when the interface declares a Mixed return type but the
/// implementing class uses a narrower type (the wrapper bridges the type mismatch).
fn interface_method_table_symbol(
    class_info: &ClassInfo,
    interface_name: &str,
    interface_info: &InterfaceInfo,
    method_name: &str,
    impl_class: &str,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<String, String> {
    let interface_sig = interface_info
        .methods
        .get(method_name)
        .ok_or_else(|| format!("missing interface signature for {method_name}"))?;
    let actual_sig = classes
        .get(impl_class)
        .and_then(|class_info| class_info.methods.get(method_name))
        .ok_or_else(|| format!("missing implementation signature for {impl_class}::{method_name}"))?;
    let abi_plan = source_method_adapters::plan_method_abi(interface_sig, actual_sig)
        .map_err(|error| format!(
            "{error}: {interface_name}::{method_name} implemented by {impl_class}::{method_name}; caller {:?} -> {:?}, physical {:?} -> {:?}",
            interface_sig.params, interface_sig.return_type,
            actual_sig.params, actual_sig.return_type,
        ))?;
    if abi_plan == MethodAbiPlan::OptionalDefaults {
        return Ok(crate::names::function_symbol(&interface_method_wrapper_symbol(
            class_info.class_id, interface_info.interface_id, method_name,
        )));
    }
    if interface_method_needs_return_wrapper(interface_info, method_name, impl_class, classes)
        || abi_plan != MethodAbiPlan::Direct
    {
        Ok(interface_method_wrapper_symbol(
            class_info.class_id,
            interface_info.interface_id,
            method_name,
        ))
    } else {
        Ok(method_symbol(impl_class, method_name))
    }
}

/// Returns whether PHP forbids serializing and unserializing instances of a class: one of the
/// builtin classes php-src marks `ZEND_ACC_NOT_SERIALIZABLE` that elephc registers
/// ([`NOT_SERIALIZABLE_BUILTIN_CLASSES`]: the Reflection family, `Generator`, `Fiber`, the
/// `SplFileInfo` family, `Phar`, `PharData`, the PDO, curl, gd and XML handles, ...), or any class
/// that extends one of them.
///
/// A listed name counts only when elephc itself declares that class (`ClassInfo::is_internal`).
/// The curl and PDO driver classes come from a prelude injected only for programs that use them,
/// so a program that does not may declare its own `CurlHandle` or `Pdo\Sqlite`, and that class
/// serializes like any user class. The same holds for a user class named after a PHP internal
/// elephc does not model at all (`ReflectionReference`, `ReflectionType`), which the list never names. The
/// list names every refused class itself too, because elephc registers some of them without
/// their PHP parents (`Phar` and `PharData` do not extend `SplFileInfo` here).
///
/// The comparison is exact-case on purpose: class names and `parent` links here are the
/// resolver's canonical spellings (declared case), so `extends reflectionclass` arrives as
/// `ReflectionClass`. A class registered without name resolution must use PHP's spelling.
fn class_serialization_denied(class_name: &str, classes: &crate::fast_hash::FastMap<String, ClassInfo>) -> bool {
    let mut current = class_name.trim_start_matches('\\');
    for _ in 0..=classes.len() {
        let Some(info) = classes.get(current) else {
            return false;
        };
        if info.is_internal && (NOT_SERIALIZABLE_BUILTIN_CLASSES.contains(&current)
            || NOT_SERIALIZABLE_INTL_CLASSES.contains(&current)
            || elephc_builtin_contract::lookup_class(current).is_some_and(|class| class.not_serializable)) {
            return true;
        }
        let Some(parent) = info.parent.as_deref() else {
            return false;
        };
        current = parent.trim_start_matches('\\');
    }
    false
}

/// Emits `_unser_refused_class_count` and `_unser_refused_classes`: the class names
/// `unserialize()` refuses in this program, as `(name_ptr, name_len)` rows that the unserialize
/// preflight scans before the decoder allocates anything.
///
/// A name is refused when the class the program would hydrate under it is denied
/// ([`class_serialization_denied`]: a builtin PHP marks not serializable, or a subclass of one),
/// or when no class the program declares answers to it and it names such a builtin. The wire
/// alone decides which class `unserialize()` meets, so PHP refuses `O:15:"ReflectionClass":0:{}`
/// whether or not the script mentions the class. A class the program declares itself under a
/// builtin's name (a `CurlHandle` in a program without ext/curl) hydrates normally, so its name is
/// left out. Each row carries the declared spelling, which is what the message prints.
fn emit_unserialize_refusal_table(
    out: &mut String,
    sorted_classes: &[(&String, &ClassInfo)],
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) {
    let declared: HashSet<String> = sorted_classes
        .iter()
        .map(|(name, _)| php_symbol_key(name.trim_start_matches('\\')))
        .collect();
    let names: Vec<&str> = sorted_classes
        .iter()
        .filter(|(name, _)| class_serialization_denied(name, classes))
        .map(|(name, _)| name.trim_start_matches('\\'))
        .chain(
            NOT_SERIALIZABLE_BUILTIN_CLASSES
                .iter()
                .chain(NOT_SERIALIZABLE_INTL_CLASSES.iter())
                .copied()
                .filter(|name| !declared.contains(&php_symbol_key(name))),
        )
        .collect();
    for (index, name) in names.iter().enumerate() {
        out.push_str(&format!(
            "_unser_refused_class_name_{index}:\n    .ascii \"{}\"\n",
            escaped_ascii(name)
        ));
    }
    out.push_str(".p2align 3\n");
    out.push_str(".globl _unser_refused_class_count\n_unser_refused_class_count:\n");
    out.push_str(&format!("    .quad {}\n", names.len()));
    out.push_str(".globl _unser_refused_classes\n_unser_refused_classes:\n");
    for (index, name) in names.iter().enumerate() {
        out.push_str(&format!("    .quad _unser_refused_class_name_{index}\n"));
        out.push_str(&format!("    .quad {}\n", name.len()));
    }
}

/// Resolves one source-ABI instance entry through its physical implementing class.
/// The raw return representation of a class's `jsonSerialize()` as runtime value tag + 1, or 0
/// when the method already returns a boxed Mixed cell (`mixed`, unions, untyped).
fn json_serialize_return_tag(
    class_info: &ClassInfo,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> u64 {
    let key = php_symbol_key("jsonSerialize");
    let sig = class_info
        .method_impl_classes
        .get(&key)
        .and_then(|impl_class| classes.get(impl_class.as_str()))
        .and_then(|impl_info| impl_info.methods.get(&key))
        .or_else(|| class_info.methods.get(&key));
    let Some(sig) = sig else {
        return 0;
    };
    raw_value_return_tag(&sig.return_type.codegen_repr(), sig.by_ref_return)
}

/// A method's raw return representation as runtime value tag + 1, for runtime helpers that box
/// it after an indirect call; 0 when the method already returns a boxed Mixed cell (or returns by
/// reference, a shape no helper boxes).
fn raw_value_return_tag(repr: &PhpType, by_ref_return: bool) -> u64 {
    if by_ref_return {
        return 0;
    }
    match repr {
        PhpType::Int => 1,
        PhpType::Str => 2,
        PhpType::Float => 3,
        PhpType::Bool | PhpType::False => 4,
        PhpType::Array(_) => 5,
        PhpType::AssocArray { .. } => 6,
        PhpType::Object(_) => 7,
        _ => 0,
    }
}

fn source_instance_method_entry(
    class_info: &ClassInfo,
    method_name: &str,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<String, String> {
    let Some(impl_class) = class_info.method_impl_classes.get(method_name) else {
        return Ok("0".to_string());
    };
    let Some(physical) = physical_instance_method_signature(
        class_info,
        impl_class,
        method_name,
        classes,
    )? else {
        return Ok(method_symbol(impl_class, method_name));
    };
    source_method_adapters::source_method_entry_symbol(
        impl_class,
        method_name,
        physical,
        MethodKind::Instance,
    )
}

/// Returns whether `class_info` wraps a hosted extension object: every such wrapper, and
/// every subclass of one, implements the prelude's marker interface.
fn is_hosted_extension_class(class_info: &ClassInfo) -> bool {
    class_info.interfaces.iter().any(|interface| {
        interface.trim_start_matches('\\').eq_ignore_ascii_case(crate::php_ext::prelude::OBJECT_INTERFACE)
    })
}

/// Returns whether a class is PHP's dynamic `FFI\CData` surface.
///
/// `FFI\CData` is compiler-internal (the prelude declares it), but its fields, array length,
/// union members, and pointee type are known only at run time. Unlike the synthetic SPL
/// containers, whose debug bodies build keys the walkers cannot decode, its `__debugInfo()`
/// returns ordinary PHP values, so the run-time fetch is the only correct path.
fn is_ffi_cdata_class(class_name: &str) -> bool {
    class_name.trim_start_matches('\\').eq_ignore_ascii_case("FFI\\CData")
}

/// Returns the `_class_debuginfo_ptrs` entry for a class: the `__debugInfo()` symbol the
/// var_dump / print_r walkers call at run time, or `"0"` when they should keep walking the
/// descriptor rows.
///
/// WHY A RUN-TIME CALL. PHP dumps whatever array `__debugInfo()` returns, so a body that
/// COMPUTES its entries (`'n' => count($this->items)`) cannot be reduced to descriptor rows by
/// `var_dump_debug_info_projection`. Those classes get a real call instead; a body the fold
/// already handles keeps its static rows and costs nothing at run time.
///
/// An entry is emitted only when ALL hold, otherwise `"0"`:
/// - neither the class nor the class implementing the method is compiler-internal: the SPL
///   containers' synthetic `__debugInfo()` bodies build NUL-mangled keys the walkers do not
///   decode, and they must keep their descriptor presentation. A hosted extension's wrapper
///   is internal too (a prelude declares it) but is let through: its protected
///   `DEBUG_INFO_METHOD` returns the engine object's debug table, which is what PHP dumps for
///   that object;
/// - the static fold does not apply (the fold wins where it can: no call, no allocation);
/// - the method's return REPRESENTATION is an indexed array, a hash or a boxed `Mixed`, the
///   shapes `__rt_obj_debuginfo_fetch` classifies. A statically scalar/string return keeps the
///   declared-property fallback instead of reading a payload it cannot interpret (PHP would
///   raise `__debuginfo() must return an array` there).
fn runtime_debug_info_entry(
    class_name: &str,
    class_info: &ClassInfo,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<(String, bool), String> {
    let none = Ok(("0".to_string(), false));
    let hosted = is_hosted_extension_class(class_info);
    // A hosted wrapper dumps through its protected engine-table method, not a user-callable
    // `__debugInfo()` (PHP's internal classes have none), unless a program subclass declares its
    // own `__debugInfo()`, which PHP then calls.
    let own_debug_info = class_info
        .method_impl_classes
        .get(&php_symbol_key("__debugInfo"))
        .is_some_and(|owner| classes.get(owner).is_some_and(|info| !info.is_internal));
    let key = php_symbol_key(if hosted && !own_debug_info {
        crate::php_ext::prelude::DEBUG_INFO_METHOD
    } else {
        "__debugInfo"
    });
    // DateTime/DateTimeImmutable's synthetic projection is declared on a compiler-internal
    // class, whose helper methods never enter `method_impl_classes` (only constructor and
    // interface slots do). The method body is inherited by user subclasses, so resolve the
    // nearest date ancestor directly; a subclass declaring its own `__debugInfo()` keeps the
    // normal user-method path below.
    if let Some(owner) = datetime_debug_info_owner(class_name, classes) {
        return Ok((method_symbol(&owner, &key), false));
    }
    if (class_info.is_internal && !hosted && !is_ffi_cdata_class(class_name))
        || var_dump_debug_info_projection(class_info).is_some()
    {
        return none;
    }
    let Some(impl_class) = class_info.method_impl_classes.get(&key) else {
        return none;
    };
    if classes.get(impl_class).map_or(true, |owner| {
        owner.is_internal
            && !is_hosted_extension_class(owner)
            && !is_intl_runtime_debug_info_class(impl_class)
            && !is_ffi_cdata_class(impl_class)
    }) {
        return none;
    }
    let Some(return_type) = class_info.methods.get(&key).map(|sig| sig.return_type.codegen_repr()) else {
        return none;
    };
    // An array result is walked; a method inferred `void`/`never` (an untyped body that only
    // throws) still runs, so its exception reaches PHP's `Warning: Uncaught` report.
    let returns_nothing = matches!(return_type, PhpType::Void | PhpType::Never);
    if !returns_nothing
        && !matches!(return_type, PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed)
    {
        return none;
    }
    Ok((source_instance_method_entry(class_info, &key, classes)?, returns_nothing))
}

/// Returns the date class whose synthetic `__debugInfo()` a class walks, or `None` when the
/// class is not a date object or declares its own override.
///
/// DateTime and DateTimeImmutable own the only projection the compiler declares; a subclass
/// that does not override `__debugInfo()` inherits it, and calling the ancestor's symbol with
/// the subclass receiver preserves it. A subclass override is a real user method and takes the
/// ordinary `method_impl_classes` path instead.
fn datetime_debug_info_owner(
    class_name: &str,
    classes: &HashMap<String, ClassInfo>,
) -> Option<String> {
    let key = php_symbol_key("__debugInfo");
    let mut current = class_name.trim_start_matches('\\');
    for _ in 0..=classes.len() {
        let info = classes.get(current)?;
        if info
            .method_decls
            .iter()
            .any(|method| php_symbol_key(&method.name) == key)
        {
            return is_datetime_runtime_debug_info_class(current).then(|| current.to_string());
        }
        current = info.parent.as_deref()?.trim_start_matches('\\');
    }
    None
}

/// DateTime and DateTimeImmutable's synthetic `__debugInfo` is a plain PHP projection, safe for
/// the runtime walk; like IntlTimeZone it has no NUL-mangled keys. User subclasses inherit it,
/// and the body preserves their own properties before appending the three date fields.
fn is_datetime_runtime_debug_info_class(name: &str) -> bool {
    matches!(
        php_symbol_key(name).as_str(),
        "datetime" | "datetimeimmutable"
    )
}

/// IntlTimeZone's synthetic `__debugInfo` is a plain PHP projection, safe for the runtime
/// walk; unlike the SPL containers it has no NUL-mangled keys. User subclasses inherit it.
fn is_intl_runtime_debug_info_class(name: &str) -> bool {
    matches!(
        php_symbol_key(name).as_str(),
        "intltimezone" | "intlcalendar" | "intlgregoriancalendar"
    )
}

/// Selects the source vtable entry without adapting a physical source-variadic slot.
///
/// A plain source variadic already has the same entry ABI. If it also carries hidden argc,
/// physical call sites use the original vtable, while injected fixed overrides are rejected.
fn source_instance_vtable_entry(
    class_info: &ClassInfo,
    method_name: &str,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<String, String> {
    if let Some(entry) = narrowed_vtable_entry(class_info, method_name, true, classes) {
        return Ok(entry);
    }
    let Some(impl_class) = class_info.method_impl_classes.get(method_name) else {
        return Ok("0".to_string());
    };
    let Some(physical) = physical_instance_method_signature(
        class_info,
        impl_class,
        method_name,
        classes,
    )? else {
        return Ok(method_symbol(impl_class, method_name));
    };
    source_method_adapters::source_vtable_entry_symbol(
        impl_class,
        method_name,
        physical,
        MethodKind::Instance,
    )
}

/// Returns the adapter entry of a slot retired by a widening override, or `None` for a method.
///
/// The adapter is the EIR function `crate::ir_lower::function::lower_narrowed_vtable_adapters`
/// built for the implementing class; an abstract implementation leaves the slot null, exactly
/// like the method's own slot. `source_abi` selects the source-visible vtable's entry, which
/// differs only when the retired signature carries generated `func_args` slots.
fn narrowed_vtable_entry(
    class_info: &ClassInfo,
    slot_key: &str,
    source_abi: bool,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Option<String> {
    let slot = class_info.narrowed_vtable_slots.get(slot_key)?;
    let caller = class_info.narrowed_slot_signature(slot_key, classes)?;
    let Some(owner) = class_info.method_impl_classes.get(&slot.method) else {
        return Some("0".to_string());
    };
    let source_abi = source_abi && source_method_adapters::uses_physical_func_args_abi(caller);
    let adapter = crate::names::narrowed_vtable_adapter_name(owner, slot_key, source_abi);
    Some(crate::names::function_symbol(&adapter))
}

/// Static counterpart of `source_instance_vtable_entry`.
fn source_static_vtable_entry(
    class_info: &ClassInfo,
    method_name: &str,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<String, String> {
    let Some(impl_class) = class_info.static_method_impl_classes.get(method_name) else {
        return Ok("0".to_string());
    };
    let Some(physical) = physical_static_method_signature(
        class_info,
        impl_class,
        method_name,
        classes,
    )? else {
        return Ok(static_method_symbol(impl_class, method_name));
    };
    source_method_adapters::source_vtable_entry_symbol(
        impl_class,
        method_name,
        physical,
        MethodKind::Static,
    )
}

/// Finds the physical instance signature on the class that emits the method body.
fn physical_instance_method_signature<'a>(
    class_info: &'a ClassInfo,
    impl_class: &str,
    method_name: &str,
    classes: &'a crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<Option<&'a FunctionSig>, String> {
    physical_method_signature(
        class_info,
        impl_class,
        method_name,
        classes,
        |info| &info.methods,
        "method",
    )
}

/// Finds the physical static signature on the class that emits the method body.
fn physical_static_method_signature<'a>(
    class_info: &'a ClassInfo,
    impl_class: &str,
    method_name: &str,
    classes: &'a crate::fast_hash::FastMap<String, ClassInfo>,
) -> Result<Option<&'a FunctionSig>, String> {
    physical_method_signature(
        class_info,
        impl_class,
        method_name,
        classes,
        |info| &info.static_methods,
        "static method",
    )
}

/// Resolves inherited physical signatures without requiring filtered runtime-native classes.
fn physical_method_signature<'a>(
    class_info: &'a ClassInfo,
    impl_class: &str,
    method_name: &str,
    classes: &'a crate::fast_hash::FastMap<String, ClassInfo>,
    methods: impl Fn(&'a ClassInfo) -> &'a crate::fast_hash::FastMap<String, FunctionSig>,
    kind: &str,
) -> Result<Option<&'a FunctionSig>, String> {
    if let Some(impl_info) = classes.get(impl_class) {
        if let Some(signature) = methods(impl_info).get(method_name) {
            return Ok(Some(signature));
        }
        if impl_info.declaration_span != crate::span::Span::dummy() {
            return Err(format!(
                "missing physical {kind} signature for {impl_class}::{method_name}"
            ));
        }
    }
    Ok(methods(class_info).get(method_name))
}

/// Returns true when an interface method requires a return-type wrapper at call sites.
/// A wrapper is needed when the interface declares a Mixed return type but the
/// implementing class uses a narrower type — without the wrapper, a Mixed would be
/// written where a typed value is expected.
fn interface_method_needs_return_wrapper(
    interface_info: &InterfaceInfo,
    method_name: &str,
    impl_class: &str,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> bool {
    let Some(interface_sig) = interface_info.methods.get(method_name) else {
        return false;
    };
    let Some(actual_sig) = classes
        .get(impl_class)
        .and_then(|class_info| class_info.methods.get(method_name))
    else {
        return false;
    };

    matches!(interface_sig.return_type.codegen_repr(), PhpType::Mixed)
        && !actual_sig.by_ref_return
        && !matches!(actual_sig.return_type.codegen_repr(), PhpType::Mixed)
}

/// Returns one property slot's PHP-mangled `serialize()` key bytes: `name` for a
/// public property, `\0*\0name` for protected, and `\0DeclaringClass\0name` for
/// private (matching the keys the PHP interpreter emits inside `O:...{...}`). A
/// private ancestor slot hidden by a same-named child property keeps its own key.
fn mangled_property_slot_name(class_info: &ClassInfo, class_name: &str, index: usize) -> Vec<u8> {
    let prop_name = class_info.properties[index].0.as_str();
    match class_info.property_slot_owner(index, class_name) {
        (Visibility::Protected, _) => {
            let mut out = vec![0u8, b'*', 0u8];
            out.extend_from_slice(prop_name.as_bytes());
            out
        }
        (Visibility::Private, declaring) => {
            let mut out = vec![0u8];
            out.extend_from_slice(declaring.as_bytes());
            out.push(0u8);
            out.extend_from_slice(prop_name.as_bytes());
            out
        }
        (Visibility::Public, _) => prop_name.as_bytes().to_vec(),
    }
}

/// Renders the text PHP's `var_dump` places BETWEEN the `[` and `]` of a
/// property key line.
///
/// PHP annotates the key with the property's visibility: `"p"` for public,
/// `"p":protected`, and `"p":"C":private` where `C` is the DECLARING class (a
/// private property inherited into a subclass keeps the parent's name). The
/// declaring class comes from `ClassInfo::property_slot_owner`, the same source
/// serialize's NUL-mangling uses, so the two renderings can never disagree.
/// One rendered row of a `_class_vd_desc_*` table: everything
/// `__rt_var_dump_object` needs to print a single `["key"]=> value` pair.
///
/// A row is NOT necessarily a declared property — when the class declares a
/// foldable `__debugInfo()`, rows come from that projection instead (different
/// key text, different order, possibly fewer rows), but each row still points at
/// a real property slot so the walker reads a real value.
struct VarDumpRow {
    /// Text PHP renders between the `[` and `]`, quotes included.
    key: String,
    /// Text PHP's `print_r` renders between the `[` and `]`: the same visibility
    /// annotation as `key` but WITHOUT the double quotes (`x`, `y:protected`,
    /// `z:C:private`). Consumed by `__rt_print_r_object`.
    print_r_key: String,
    /// Bare property name, which `var_export` prints with no visibility suffix
    /// at all. Consumed by `__elephc_object_prop_name`.
    plain_key: String,
    /// Byte offset of the backing property within the object.
    offset: usize,
    /// Runtime value tag of the backing property.
    tag: u64,
    /// Declared type name `uninitialized(...)` prints.
    type_name: String,
}

/// Builds the `var_dump` rows for a class: the `__debugInfo()` projection when the
/// class declares a foldable one, otherwise every declared property in layout order.
fn var_dump_descriptor_rows(
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
    class_info: &ClassInfo,
    class_name: &str,
) -> Vec<VarDumpRow> {
    // The builtin Reflection projection names the private backing slot on purpose (`name` is read
    // from `__name`); only a USER `__debugInfo()` that reads one is refused below.
    let builtin_projection = builtin_reflection_dump_projection(class_info, class_name);
    let from_builtin = builtin_projection.is_some();
    let projection = builtin_projection.or_else(|| var_dump_debug_info_projection(class_info));
    if let Some(projection) = projection {
        return projection
            .into_iter()
            .filter_map(|(key, prop_name)| {
                let layout_index = class_info.visible_property_index(&prop_name)?;
                let (_, prop_ty) = class_info.properties.get(layout_index)?;
                let (metadata, owner_name) = physical_property_slot_metadata(
                    classes, class_info, class_name, layout_index, &prop_name,
                );
                // Resolve the physical slot before filtering: a user property can shadow an
                // inherited Reflection backing name without exposing the backing slot itself.
                if !from_builtin && is_reflection_backing_slot(metadata, owner_name, &prop_name) {
                    return None;
                }
                Some(VarDumpRow {
                    key: format!("\"{}\"", key),
                    // Projection keys are array keys and carry no property visibility.
                    print_r_key: key.clone(),
                    plain_key: key,
                    offset: metadata
                        .property_offsets
                        .get(&prop_name)
                        .copied()
                        .unwrap_or(8 + layout_index * 16),
                    tag: prop_value_tag(metadata, &prop_name, prop_ty, layout_index),
                    type_name: var_dump_property_type_name(prop_ty),
                })
            })
            .collect();
    }
    class_info
        .properties
        .iter()
        .enumerate()
        .filter(|(_, (prop_name, _))| !is_uri_opaque_handle(class_name, prop_name))
        .filter_map(|(layout_index, (prop_name, prop_ty))| {
            let (metadata, owner_name) = physical_property_slot_metadata(
                classes, class_info, class_name, layout_index, prop_name,
            );
            // `__elephc_*` slots are compiler storage for synthetic internal classes (an ICU
            // bridge handle, a break-iterator cursor). PHP's internal objects keep that state
            // in C and never render it. A USER class may legitimately declare its own property
            // with one of those names, so hide the row only when its DECLARING class is
            // compiler-owned (or the shared builtin contract lists it as hidden).
            if prop_name.starts_with("__elephc_")
                && (classes.get(owner_name).is_some_and(|owner| owner.is_internal)
                    || class_property_is_hidden(owner_name, prop_name))
            {
                return None;
            }
            if is_reflection_backing_slot(metadata, owner_name, prop_name) {
                return None;
            }
            Some(VarDumpRow {
                key: var_dump_property_slot_key(class_info, class_name, layout_index),
                print_r_key: print_r_property_slot_key(class_info, class_name, layout_index),
                plain_key: prop_name.clone(),
                offset: metadata
                    .property_offsets
                    .get(prop_name)
                    .copied()
                    .unwrap_or(8 + layout_index * 16),
                tag: prop_value_tag(metadata, prop_name, prop_ty, layout_index),
                type_name: var_dump_property_type_name(prop_ty),
            })
        })
        .collect()
}

/// Returns whether `declaring_class::$prop_name` is the URI prelude's opaque native handle slot.
///
/// PHP's internal `Uri\Rfc3986\Uri` and `Uri\WhatWg\Url` expose no properties. The prelude
/// keeps the bridge handle in this private slot, so every property walker omits it while the
/// prelude itself can still read and write it. The check is gated on the DECLARING class:
/// a user class may legitimately declare its own property with that name.
pub(crate) fn is_uri_opaque_handle(declaring_class: &str, prop_name: &str) -> bool {
    uri_opaque_handle_name(declaring_class, prop_name)
}

/// Returns whether `property_exists()` must deny a property that php's surface does not have:
/// a cursor slot, a builtin class's hidden backing slot, or the URI classes' opaque handle.
///
/// The static class-string probe and the member registry the run-time probe reads share it.
pub(crate) fn property_hidden_from_property_exists(class_name: &str, prop_name: &str) -> bool {
    prop_name.starts_with("__elephc_cursor_")
        || elephc_builtin_contract::lookup_class(class_name)
            .is_some_and(|class| class.property_is_hidden(prop_name))
        || uri_opaque_handle_name(class_name, prop_name)
}

fn uri_opaque_handle_name(declaring_class: &str, prop_name: &str) -> bool {
    prop_name == "__elephc_uri_handle"
        && matches!(
            php_symbol_key(declaring_class.trim_start_matches('\\')).as_str(),
            "uri\\rfc3986\\uri" | "uri\\whatwg\\url"
        )
}

/// Returns whether `prop_name` is one of the compiler-only private backing slots elephc
/// declares on PHP's builtin Reflection classes (`__name`, `__attrs`, `__position`, ...).
///
/// WHY THESE MUST BE HIDDEN. PHP's Reflection classes expose no private properties: each
/// `__`-prefixed slot is compiler storage that backs an accessor (`getName()` reads
/// `__name`). Every object renderer that walks the full declared-property list must
/// therefore omit them. This is the renderer-side counterpart of the cast-path filter
/// `_class_reflection_public_cast_flags` in `runtime/objects/object_vars.rs`, which applies
/// the same public-only policy to every builtin Reflection owner. `var_dump`, `print_r` and
/// `var_export` all read the rows filtered here, so the object views stay in agreement.
///
/// WHY THE DECLARING CLASS. A user class may legitimately declare its own private
/// `__`-prefixed property, and PHP's `var_dump` shows it. The skip is therefore gated on
/// the property's DECLARING class — the same source `var_dump_property_slot_key` uses for the
/// `:private` annotation — rather than the instance class, so an instance of a user
/// subclass of a Reflection class still hides the slots it inherits. `class_name` is only
/// the fallback when the declaring class is unknown.
///
/// A hosted extension object's wrapper keeps the engine handle in a protected property
/// too; PHP's object has no such property, so no renderer shows it.
fn is_reflection_backing_slot(class_info: &ClassInfo, class_name: &str, prop_name: &str) -> bool {
    if prop_name == crate::php_ext::prelude::HANDLE_PROPERTY && is_hosted_extension_class(class_info) {
        return true;
    }
    if is_uri_opaque_handle(class_name, prop_name) {
        return true;
    }
    if !prop_name.starts_with("__")
        || !matches!(
            class_info.property_visibilities.get(prop_name),
            Some(Visibility::Private)
        )
    {
        return false;
    }
    let declaring_class = class_info
        .property_declaring_classes
        .get(prop_name)
        .map(String::as_str)
        .unwrap_or(class_name);
    class_property_is_hidden(declaring_class, prop_name)
        || REFLECTION_CLASS_NAMES.contains(&declaring_class)
}

/// Resolves by-name metadata on the nearest ancestor where this physical slot is visible.
///
/// Shadowing a private property appends a slot but replaces the name-keyed maps. Walking the
/// ancestry for a hidden index recovers its original owner, visibility and byte offset for
/// renderers and serialization alike, without applying a `__debugInfo()` projection.
fn physical_property_slot_metadata<'a>(
    classes: &'a crate::fast_hash::FastMap<String, ClassInfo>,
    class_info: &'a ClassInfo,
    class_name: &'a str,
    layout_index: usize,
    property: &str,
) -> (&'a ClassInfo, &'a str) {
    let mut metadata = class_info;
    let mut owner_name = class_name;
    loop {
        if metadata.visible_property_index(property) == Some(layout_index) {
            return (metadata, owner_name);
        }
        let Some(parent) = metadata.parent.as_deref() else {
            return (class_info, class_name);
        };
        let Some(parent_info) = classes.get(parent) else {
            return (class_info, class_name);
        };
        metadata = parent_info;
        owner_name = parent;
    }
}

/// The properties php shows for one of its own Reflection classes, as `(key, backing slot)`.
///
/// php's reflectors expose only `name` (and `class` on a member reflector); elephc's carry
/// their metadata in private `__*` slots, which every dump printed -- 43 of them for a
/// `ReflectionClass`. The projection is the same row list a foldable `__debugInfo()` produces.
/// Only the compiler-injected class gets it: a user subclass keeps its declared properties.
fn builtin_reflection_dump_projection(
    class_info: &ClassInfo,
    class_name: &str,
) -> Option<Vec<(String, String)>> {
    if class_info.declaration_span != crate::span::Span::dummy() {
        return None;
    }
    let keys: &[(&str, &str)] = match class_name {
        "ReflectionClass" | "ReflectionObject" | "ReflectionEnum" | "ReflectionFunction"
        | "ReflectionParameter" | "ReflectionAttribute" => &[("name", "name")],
        "ReflectionMethod" | "ReflectionProperty" | "ReflectionClassConstant"
        | "ReflectionEnumUnitCase" | "ReflectionEnumBackedCase" => {
            &[("name", "name"), ("class", "class")]
        }
        "ReflectionNamedType" | "ReflectionUnionType" | "ReflectionIntersectionType"
        | "ReflectionType" | "ReflectionReference" => &[],
        _ => return None,
    };
    Some(
        keys.iter()
            .filter(|(_, slot)| class_info.visible_property(slot).is_some())
            .map(|(key, slot)| (key.to_string(), slot.to_string()))
            .collect(),
    )
}

/// Folds a class's `__debugInfo()` into the `(array key, property name)` pairs
/// `var_dump` should print, or `None` when the method is absent or its body is not
/// a shape this compiler can resolve statically.
///
/// WHY STATICALLY. PHP calls `__debugInfo()` at dump time and prints the returned
/// array in place of the declared properties. elephc's `var_dump` object walker is
/// hand-written assembly driven entirely by `_class_vd_desc_*`, so honouring
/// `__debugInfo` dynamically would mean emitting a PHP method call, an array walk,
/// and the matching refcount handling inside that walker on every architecture.
/// The overwhelmingly common body — PHP's own `HashContext::__debugInfo()` included
/// — is a pure projection of properties, which the descriptor can express exactly:
/// a row already names a key and points at a property slot, so a projection is just
/// a different row list. That keeps the change to this table and costs no assembly.
///
/// SUPPORTED SHAPE (must match completely, else `None`):
/// `public function __debugInfo() { return ['k1' => $this->p1, 'k2' => $this->p2]; }`
/// — a single `return` of an associative array literal whose every key is a string
/// literal and whose every value is `$this-><declared property>`. `return [];` is
/// supported and yields zero rows. Reordering and renaming come free.
///
/// DELIBERATELY UNSUPPORTED, and why `None` means "fall back" rather than "error":
/// bodies that compute values (`'n' => count($this->items)`), read another object,
/// use non-string or NUL-mangled keys (the synthetic SPL container bodies do), or
/// span several statements cannot be reduced to a property slot. Before this
/// function existed elephc ignored `__debugInfo()` for every class, so falling back
/// to the declared-property list preserves that behaviour exactly and turns no
/// currently-compiling program into an error. For USER classes that fallback is no
/// longer the end of the road: `runtime_debug_info_entry` registers those methods in
/// `_class_debuginfo_ptrs` and the walkers call them at run time. The fold remains the
/// fast path for projections, and the only path for compiler-internal classes.
fn var_dump_debug_info_projection(class_info: &ClassInfo) -> Option<Vec<(String, String)>> {
    use crate::parser::ast::{ExprKind, StmtKind};

    let method = class_info
        .method_decls
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case("__debugInfo"))?;
    if method.is_static || !method.has_body {
        return None;
    }
    let [only_stmt] = method.body.as_slice() else {
        return None;
    };
    let StmtKind::Return(Some(returned)) = &only_stmt.kind else {
        return None;
    };
    let pairs = match &returned.kind {
        ExprKind::ArrayLiteralAssoc(pairs) => pairs,
        // `return [];` parses as a positional literal; an empty one is a valid
        // (and exact) zero-row projection. A non-empty positional literal has
        // integer keys pointing at non-property values, so it is not foldable.
        ExprKind::ArrayLiteral(items) if items.is_empty() => return Some(Vec::new()),
        _ => return None,
    };

    let mut projection = Vec::with_capacity(pairs.len());
    for (key_expr, value_expr) in pairs {
        let ExprKind::StringLiteral(key) = &key_expr.kind else {
            return None;
        };
        // A NUL byte marks php-src's visibility mangling, which this projection
        // does not reproduce; leave such classes on the declared-property path.
        if key.contains('\0') {
            return None;
        }
        let ExprKind::PropertyAccess { object, property } = &value_expr.kind else {
            return None;
        };
        // `$this` normally parses to `ExprKind::This`; the `Variable("this")`
        // spelling is accepted too because synthetic method bodies build it that way.
        let reads_this = match &object.kind {
            ExprKind::This => true,
            ExprKind::Variable(receiver) => receiver == "this",
            _ => false,
        };
        if !reads_this {
            return None;
        }
        if !class_info
            .properties
            .iter()
            .any(|(name, _)| name == property)
        {
            return None;
        }
        projection.push((key.clone(), property.clone()));
    }
    Some(projection)
}

/// Renders the text PHP prints between the `[` and `]` of a declared property's
/// `var_dump` key line, including its visibility suffix.
fn var_dump_property_slot_key(class_info: &ClassInfo, class_name: &str, index: usize) -> String {
    let prop_name = class_info.properties[index].0.as_str();
    match class_info.property_slot_owner(index, class_name) {
        (Visibility::Protected, _) => format!("\"{}\":protected", prop_name),
        (Visibility::Private, declaring) => {
            format!("\"{}\":\"{}\":private", prop_name, declaring)
        }
        (Visibility::Public, _) => format!("\"{}\"", prop_name),
    }
}

/// Moves an enum's `name` row to the front of its rendered property list.
///
/// PHP prints a backed enum case as `[name] => Hearts` then `[value] => H`
/// (`print_r`), and `var_export` follows the same order. elephc lays a backed
/// enum's storage out with `value` first, so the two disagree unless the DISPLAY
/// order is fixed here. Rows carry an explicit byte offset, so reordering them is
/// purely cosmetic — every row still points at the same slot. Applied only to
/// enum classes, and a no-op when `name` is already first or absent.
fn hoist_enum_name_row(rows: &mut Vec<VarDumpRow>) {
    if let Some(index) = rows.iter().position(|row| row.plain_key == "name") {
        let row = rows.remove(index);
        rows.insert(0, row);
    }
}

/// Moves a Throwable's private `string` row to follow `message`, where php lists it.
///
/// php declares `message`, `string`, `code`, `file`, `line`, `trace`, `previous`; elephc's payload
/// keeps `string` after `code`, and every payload offset is wired by that layout. Rows carry an
/// explicit byte offset, so reordering them only changes the order `var_dump` and `print_r` print.
fn hoist_throwable_string_row(rows: &mut Vec<VarDumpRow>) {
    let (Some(message), Some(string)) = (
        rows.iter().position(|row| row.plain_key == "message"),
        rows.iter().position(|row| row.plain_key == "string"),
    ) else {
        return;
    };
    if string > message + 1 {
        let row = rows.remove(string);
        rows.insert(message + 1, row);
    }
}

/// Returns the checked byte offset of an enum's name or backing value, or `-1`.
/// The fallback matches the ordinary property descriptor layout when no offset is recorded.
fn enum_case_property_offset(class_info: &ClassInfo, property_name: &str) -> i64 {
    class_info
        .properties
        .iter()
        .enumerate()
        .find(|(_, (prop_name, _))| prop_name == property_name)
        .map(|(layout_index, (prop_name, _))| {
            class_info
                .property_offsets
                .get(prop_name)
                .copied()
                .unwrap_or(8 + layout_index * 16) as i64
        })
        .unwrap_or(-1)
}

/// Renders the text PHP prints between the `[` and `]` of a declared property's
/// `print_r` key line.
///
/// `print_r` annotates visibility like `var_dump` does but WITHOUT quoting either
/// the property name or the declaring class: `x`, `y:protected`, `z:C:private`
/// (verified against PHP 8.4). The declaring class comes from the same
/// `ClassInfo::property_slot_owner` `var_dump_property_slot_key` reads, so the two
/// renderings can never name a different class for one property.
fn print_r_property_slot_key(class_info: &ClassInfo, class_name: &str, index: usize) -> String {
    let prop_name = class_info.properties[index].0.as_str();
    match class_info.property_slot_owner(index, class_name) {
        (Visibility::Protected, _) => format!("{}:protected", prop_name),
        (Visibility::Private, declaring) => format!("{}:{}:private", prop_name, declaring),
        (Visibility::Public, _) => prop_name.to_string(),
    }
}

/// Renders the declared type name PHP prints inside `uninitialized(...)` for a
/// typed property read before its first write.
///
/// PHP prints the type's REFLECTION spelling, not the source text: `int|null`,
/// `?int` and `null|int` all render `?int` (verified against PHP 8.4). A union of
/// exactly one type plus `null` is therefore rendered `?<type>`, which is the whole
/// nullable family — `?int`, `?string`, `?Foo`. Wider unions keep the `mixed`
/// fallback: PHP reorders their members by its own canonical ranking
/// (`int|string` prints `string|int`), and nothing in `ClassInfo` records that
/// ranking. A property can only be uninitialized when it is typed and
/// default-less, and the walker's `uninitialized(...)` line is the only consumer.
fn var_dump_property_type_name(prop_ty: &PhpType) -> String {
    if let PhpType::Union(members) = prop_ty {
        let mut non_null = members.iter().filter(|m| !matches!(m, PhpType::Void));
        if let (Some(only), None) = (non_null.next(), non_null.next()) {
            if members.iter().any(|m| matches!(m, PhpType::Void)) {
                return format!("?{}", var_dump_property_type_name(only));
            }
        }
    }
    match prop_ty {
        PhpType::Int => "int".to_string(),
        PhpType::Float => "float".to_string(),
        PhpType::Str => "string".to_string(),
        PhpType::Bool => "bool".to_string(),
        PhpType::False => "false".to_string(),
        PhpType::Array(_) | PhpType::AssocArray { .. } => "array".to_string(),
        PhpType::Iterable => "iterable".to_string(),
        PhpType::Callable | PhpType::DeclaredCallable => "callable".to_string(),
        PhpType::Object(class_name) if !class_name.is_empty() => class_name.clone(),
        PhpType::Object(_) => "object".to_string(),
        _ => "mixed".to_string(),
    }
}

/// Renders the declared property type text PHP prints in a hydration `TypeError`
/// (`Cannot assign <value> to property C::$p of type <T>`).
///
/// Unlike `var_dump_property_type_name`, which collapses unions to `mixed`, this keeps
/// the nullable scalar spelling PHP uses (`?int`) and joins wider unions with `|`, so the
/// message matches reference PHP for the shapes a typed property can declare.
fn serprop_type_name(prop_ty: &PhpType) -> String {
    match prop_ty {
        PhpType::Union(members) => {
            let mut ranked: Vec<(u8, String)> = Vec::new();
            let mut nullable = false;
            for member in members {
                match member {
                    PhpType::Void | PhpType::Never => nullable = true,
                    // PHP renders `iterable` as its constituent types.
                    PhpType::Iterable => {
                        ranked.push((0, "Traversable".to_string()));
                        ranked.push((2, "array".to_string()));
                    }
                    other => ranked.push((serprop_type_rank(other), serprop_type_name(other))),
                }
            }
            // Deduplicate by rendered name, keeping the first occurrence.
            let mut seen = crate::fast_hash::FastSet::default();
            ranked.retain(|(_, name)| seen.insert(name.clone()));
            // PHP canonicalizes union member order regardless of declaration order.
            ranked.sort_by_key(|(rank, _)| *rank);
            if nullable && ranked.len() == 1 {
                return format!("?{}", ranked[0].1);
            }
            let mut parts: Vec<String> = ranked.into_iter().map(|(_, name)| name).collect();
            if nullable {
                parts.push("null".to_string());
            }
            parts.join("|")
        }
        PhpType::Int => "int".to_string(),
        PhpType::Float => "float".to_string(),
        PhpType::Str => "string".to_string(),
        PhpType::Bool => "bool".to_string(),
        PhpType::False => "false".to_string(),
        PhpType::Array(_) | PhpType::AssocArray { .. } => "array".to_string(),
        PhpType::Iterable => "Traversable|array".to_string(),
        PhpType::Callable | PhpType::DeclaredCallable => "callable".to_string(),
        PhpType::Object(class_name) if !class_name.is_empty() => class_name.clone(),
        PhpType::Object(_) => "object".to_string(),
        PhpType::TaggedScalar => "?int".to_string(),
        _ => "mixed".to_string(),
    }
}

/// Returns PHP's canonical union-member rank for a declared type.
///
/// php-src prints union members in a fixed order (classes in declaration order, then array,
/// string, int, float, bool, false) rather than the source order, so the message text matches
/// reference PHP. `null` is appended last by the caller.
fn serprop_type_rank(prop_ty: &PhpType) -> u8 {
    match prop_ty {
        // Named classes keep declaration order and print before the generic `object` type.
        PhpType::Object(class_name) if !class_name.is_empty() => 0,
        PhpType::Object(_) => 1,
        PhpType::Array(_) | PhpType::AssocArray { .. } => 2,
        PhpType::Str => 3,
        PhpType::Int => 4,
        PhpType::Float => 5,
        PhpType::Bool => 6,
        PhpType::False => 7,
        _ => 8,
    }
}

/// Returns the set of decoder boxed-value tags a hydrated property slot accepts.
///
/// The bits use the runtime value tags (`0` int, `1` string, `2` float, `3` bool,
/// `4` indexed array, `5` hash, `6` object, `8` null). `int` also satisfies a `float`
/// slot (PHP's only widening on hydration), an array slot accepts both array shapes,
/// and a nullable member admits tag `8`. An untyped property is declared `Void` but
/// stored boxed, so it (like `mixed`) accepts every tag; a `Void` that is a UNION member
/// is the null type and admits only tag `8`.
fn serprop_accepted_mask(prop_ty: &PhpType) -> u64 {
    // An untyped property is declared `Void` but stored boxed and accepts any value,
    // exactly like `mixed`. A `Void` inside a union is the null member instead, so only
    // the standalone forms short-circuit here.
    if matches!(prop_ty, PhpType::Void | PhpType::Mixed) {
        return u64::MAX;
    }
    let mut mask: u64 = 0;
    let members: Vec<&PhpType> = match prop_ty {
        PhpType::Union(members) => members.iter().collect(),
        other => vec![other],
    };
    for member in members {
        match member {
            PhpType::Int => mask |= 1 << 0,
            PhpType::Float => mask |= (1 << 2) | (1 << 0),
            PhpType::Str => mask |= 1 << 1,
            PhpType::Bool => mask |= 1 << 3,
            // A `false` member is a distinct declared type whenever `Bool` is absent
            // (`int|false`, `false`, `?false`). `true` and `false` share boxed tag 3, so
            // `False` sets the false-only bit instead of tag bit 3; the runtime then requires a
            // zero payload, so `b:1;` is rejected while `b:0;` is stored.
            PhpType::False => mask |= SERPROP_FALSE_ONLY_BIT,
            PhpType::Array(_) | PhpType::AssocArray { .. } => mask |= (1 << 4) | (1 << 5),
            PhpType::Object(_) => mask |= 1 << 6,
            PhpType::Void | PhpType::Never => mask |= 1 << 8,
            PhpType::TaggedScalar => mask |= (1 << 0) | (1 << 8),
            PhpType::Iterable => mask |= (1 << 4) | (1 << 5) | (1 << 6),
            PhpType::Callable => mask |= 1 << 10,
            // `mixed`, an untyped property's standalone `Void`, and every
            // internal/unsupported shape accept any decoded value: the slot's runtime
            // representation is boxed, so no payload can be misread.
            _ => return u64::MAX,
        }
    }
    if mask == 0 {
        u64::MAX
    } else {
        mask
    }
}

/// Returns the set of decoder boxed-value tags a hydrated UNTYPED property slot can hold safely.
///
/// The bits are the runtime value tags (`0` int, `1` string, `2` float, `3` bool, `4` indexed
/// array, `5` hash, `6` object, `8` null, `10` callable). A slot the checker typed `Mixed` (every
/// untyped instance property of a program that can unserialize), a boxed union, and the inline
/// `?int` pair take any tag: the box is stored as is, or (`?int`) a non-int becomes null. The
/// concrete storage types hold only their own representation, with no int-to-float coercion:
///
/// | slot storage          | safe tags                 | why |
/// |-----------------------|---------------------------|-----|
/// | `int`                 | 0                         | the payload word is the value; null has no representation (the null sentinel is a legal int) |
/// | `float`               | 2                         | an int's bits would be read as a double |
/// | `bool`                | 3                         | |
/// | `string`              | 1                         | the payload is a pointer and a length |
/// | `array<mixed>`        | 5                         | the parsed hash is rebuilt as a boxed-element list; other elements would be misread |
/// | `array<T>`, `T` raw   | none                      | the rebuilt list holds boxed elements, the slot's readers expect raw `T` |
/// | assoc array of mixed  | 5                         | the parsed hash is stored as is |
/// | assoc array, raw      | none                      | same as the raw list |
/// | object                | 6, 8                      | the null pointer is the object slot's null (the class is not checked, as for declared object slots) |
/// | null-only (`Void`)    | 8                         | the slot owns nothing; a parsed null is dropped |
/// | callable              | none                      | a parsed value is never a callable descriptor |
fn untyped_slot_accepted_mask(prop_ty: &PhpType) -> u64 {
    let is_boxed = |ty: &PhpType| ty.codegen_repr() == PhpType::Mixed;
    match prop_ty.codegen_repr() {
        PhpType::Int => 1 << 0,
        PhpType::Str => 1 << 1,
        PhpType::Float => 1 << 2,
        PhpType::Bool | PhpType::False => 1 << 3,
        PhpType::Array(element) if is_boxed(&element) => 1 << 5,
        PhpType::AssocArray { value, .. } if is_boxed(&value) => 1 << 5,
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Callable => 0,
        PhpType::Object(_) => (1 << 6) | (1 << 8),
        PhpType::Void | PhpType::Never => 1 << 8,
        // Mixed, boxed unions, the inline `?int` pair and every internal shape.
        _ => u64::MAX,
    }
}

/// Returns whether a hydrated `int` for this declared type must become a PHP `float`.
///
/// PHP coerces an `int` into a `float` member on hydration whenever the type has a `float`
/// member and no `int` member (`float`, `?float`, `float|string`, `bool|float`), but keeps the
/// `int` when the type also declares `int` (`int|float`), so the accepted-tag mask alone cannot
/// distinguish the two shapes.
fn serprop_widens_int_to_float(prop_ty: &PhpType) -> bool {
    let members: Vec<&PhpType> = match prop_ty {
        PhpType::Union(members) => members.iter().collect(),
        other => vec![other],
    };
    let mut has_float = false;
    let mut has_int = false;
    for member in members {
        match member {
            PhpType::Float => has_float = true,
            PhpType::Int => has_int = true,
            _ => {}
        }
    }
    has_float && !has_int
}

/// Maps a declared property's static type to the runtime value tag consumed by
/// `__rt_serialize_value` when serializing that property's 16-byte object slot.
/// Reference indirection is an independent descriptor flag; the payload retains its logical tag.
/// Untyped/nullable properties use boxed `Mixed` cells (tag 7), except `int|null`, whose
/// inline `{payload, tag}` pair gets `TAGGED_SCALAR_PROPERTY_TAG`. A `Closure`
/// property holds its callable descriptor directly (tag 10), never a Mixed box.
fn prop_value_tag(class_info: &ClassInfo, prop_name: &str, prop_ty: &PhpType, index: usize) -> u64 {
    // A Throwable's `trace` slot is declared `Mixed` but holds a raw array pointer; describe it
    // as the array it is (see `is_raw_throwable_trace_slot`).
    if is_raw_throwable_trace_slot(
        prop_name,
        prop_ty,
        class_info
            .property_offsets
            .get(prop_name)
            .copied()
            .unwrap_or(usize::MAX),
    ) {
        return 4;
    }
    property_row_payload_tag(class_info, index, prop_name, prop_ty)
        | if class_info.property_slot_is_reference(index, prop_name) { SERPROP_REFERENCE_PROPERTY_FLAG } else { 0 }
        | canonical_scalar_property_flag(class_info, index, prop_ty)
}

/// Whether this descriptor row describes a Throwable's `trace` slot.
///
/// PHP declares it `array`, but elephc declares it `Mixed` (stores publish a boxed cell in some
/// paths) while `__rt_throwable_capture_trace` writes a RAW array pointer there. Describing the
/// row as a boxed Mixed cell made every reader treat the array header as a cell: `(array)$e`
/// reported the trace as an integer and VarDumper's `Caster::castObject` faulted on a non-empty
/// trace. The slot is always an indexed frame list, so the array tag is the readable shape; the
/// release side already special-cases the same slot (`PropertySlot::release_type`).
fn is_raw_throwable_trace_slot(prop_name: &str, prop_ty: &PhpType, offset: usize) -> bool {
    prop_name == "trace"
        && offset == crate::codegen_support::throwable_layout::TRACE_OFFSET
        && prop_ty.codegen_repr() == PhpType::Mixed
}

/// Returns the runtime value tag of one physical property slot.
///
/// A hidden private ancestor slot shares its name with the visible slot, so its
/// by-reference flag comes from the slot itself rather than the name-keyed set.
fn prop_slot_value_tag(class_info: &ClassInfo, index: usize) -> u64 {
    let (prop_name, prop_ty) = &class_info.properties[index];
    prop_value_tag(class_info, prop_name, prop_ty, index)
}

/// Returns the tag of one `serialize()` property-table row: the slot's value tag plus the
/// Mixed-reference flag for an owned, unrestricted Mixed reference slot.
fn serialized_property_tag(
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
    class_info: &ClassInfo,
    class_name: &str,
    index: usize,
) -> u64 {
    let (prop_name, prop_ty) = &class_info.properties[index];
    let (metadata, _) = physical_property_slot_metadata(classes, class_info, class_name, index, prop_name);
    let mixed_reference = if *prop_ty == PhpType::Mixed
        && class_info.property_slot_owns_reference(index)
        && !metadata.is_internal
        && !metadata.readonly_properties.contains(prop_name)
        && !metadata.property_set_visibilities.contains_key(prop_name)
        && metadata.property_hooks.get(prop_name).is_none_or(|hooks| !hooks.any())
    {
        SERPROP_MIXED_REFERENCE_PROPERTY_FLAG
    } else {
        0
    };
    prop_slot_value_tag(class_info, index) | mixed_reference
}

/// Marks only owned scalar cells, so renderer probes never inspect a borrowed slot's header.
fn canonical_scalar_property_flag(class: &ClassInfo, index: usize, ty: &PhpType) -> u64 {
    if class.property_slot_owns_reference(index)
        && matches!(ty.codegen_repr(), PhpType::Int | PhpType::Bool | PhpType::False
            | PhpType::Float | PhpType::Str | PhpType::TaggedScalar)
    {
        CANONICAL_SCALAR_PROPERTY_FLAG
    } else { 0 }
}

/// Returns whether a property slot is the null-only storage of an untyped property.
///
/// The checker leaves an untyped property at `Void` when no write in the program gives it a
/// non-null value, and its propinit stores the in-band null sentinel. Such a slot owns nothing
/// and cannot hold any other value, so every descriptor must call it PHP null
/// ([`NULL_ONLY_PROPERTY_TAG`]) instead of an int or a boxed Mixed cell. A by-reference slot is
/// excluded: its low word is a cell pointer, not the sentinel.
fn property_slot_is_null_only(class: &ClassInfo, index: usize, name: &str, ty: &PhpType) -> bool {
    matches!(ty, PhpType::Void | PhpType::Never) && !class.property_slot_is_reference(index, name)
}

/// Returns the payload tag a `_class_serprop_*` / var_dump / print_r row carries for a property.
///
/// A null-only slot is runtime tag 8 so the walkers render it as null without reading the
/// word; every other slot keeps the tag [`serialized_property_payload_tag`] derives from its
/// storage type.
fn property_row_payload_tag(class: &ClassInfo, index: usize, name: &str, ty: &PhpType) -> u64 {
    if property_slot_is_null_only(class, index, name, ty) {
        NULL_ONLY_PROPERTY_TAG
    } else {
        serialized_property_payload_tag(ty)
    }
}

/// Returns the logical serialization tag of a property's native payload after following its cell.
fn serialized_property_payload_tag(prop_ty: &PhpType) -> u64 {

    if prop_ty.codegen_repr() == PhpType::TaggedScalar {
        return TAGGED_SCALAR_PROPERTY_TAG;
    }
    // A `?ptr<T>` slot holds the bare pointer word, serialized like a `ptr` slot.
    if crate::types::is_nullable_pointer_type(prop_ty) {
        return 0;
    }
    match prop_ty {
        PhpType::Int => 0,
        PhpType::Str => 1,
        PhpType::Float => 2,
        PhpType::Bool | PhpType::False => 3,
        PhpType::Array(_) => 4,
        PhpType::AssocArray { .. } => 5,
        PhpType::Object(_) => 6,
        PhpType::Callable => 10,
        _ => 7,
    }
}

#[cfg(test)]
mod untyped_slot_mask_tests {
    use crate::types::PhpType;

    use super::untyped_slot_accepted_mask;

    /// Concrete storage types accept only their own tag: no int into a float slot, no null into
    /// a scalar, string or array slot, and no array into a slot whose elements are raw.
    #[test]
    fn concrete_slots_accept_only_their_own_representation() {
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Int), 1 << 0);
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Str), 1 << 1);
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Float), 1 << 2);
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Bool), 1 << 3);
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Void), 1 << 8);
        assert_eq!(
            untyped_slot_accepted_mask(&PhpType::Object("C".into())),
            (1 << 6) | (1 << 8)
        );
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Array(Box::new(PhpType::Int))), 0);
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Array(Box::new(PhpType::Str))), 0);
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Array(Box::new(PhpType::Mixed))), 1 << 5);
        assert_eq!(
            untyped_slot_accepted_mask(&PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Int),
            }),
            0
        );
        assert_eq!(
            untyped_slot_accepted_mask(&PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            }),
            1 << 5
        );
    }

    /// A boxed Mixed cell, a boxed union and the inline `?int` pair keep accepting every tag.
    #[test]
    fn boxed_and_tagged_slots_accept_every_tag() {
        assert_eq!(untyped_slot_accepted_mask(&PhpType::Mixed), u64::MAX);
        assert_eq!(
            untyped_slot_accepted_mask(&PhpType::Union(vec![PhpType::Void, PhpType::Int])),
            u64::MAX
        );
        assert_eq!(
            untyped_slot_accepted_mask(&PhpType::Union(vec![PhpType::Void, PhpType::Str])),
            u64::MAX
        );
    }
}

#[cfg(test)]
mod boxed_result_mask_tests {
    use crate::types::{FunctionSig, PhpType};

    use super::{
        user_wrapper_boxed_result_mask, USER_WRAPPER_SCALAR_RESULT_SLOTS,
        USER_WRAPPER_STRING_RESULT_SLOTS,
    };

    /// Builds a signature carrying only the return type, which is all the mask reads.
    fn returning(return_type: PhpType) -> FunctionSig {
        FunctionSig { decl_line: 0,
            params: Vec::new(),
            param_type_exprs: Vec::new(),
            param_attributes: Vec::new(),
            defaults: Vec::new(),
            return_type,
            declared_return: true,
            by_ref_return: false,
            ref_params: Vec::new(),
            declared_params: Vec::new(),
            variadic: None,
            deprecation: None,
            is_generator: false,
        }
    }

    /// Builds a class info whose named methods carry the given return types.
    fn class_with(methods: &[(&str, PhpType)]) -> crate::types::ClassInfo {
        let mut class_info = super::tests::empty_class_info(1, "stream_open");
        class_info.methods = crate::fast_hash::FastMap::default();
        for (name, return_type) in methods {
            class_info
                .methods
                .insert((*name).to_string(), returning(return_type.clone()));
        }
        class_info
    }

    /// The mask marks exactly the slots whose method returns the boxed representation.
    ///
    /// Both directions matter and the second is the one that bites: a mask that was always
    /// set would satisfy every union test while breaking every wrapper declared `: string`,
    /// which is how all the older tests and examples are written.
    #[test]
    fn the_mask_marks_a_union_return_and_leaves_a_string_return_alone() {
        let union = PhpType::Union(vec![PhpType::Str, PhpType::False]);
        assert_eq!(
            user_wrapper_boxed_result_mask(&class_with(&[("stream_read", union.clone())])),
            1 << 2,
            "a `string|false` stream_read must select the boxed conversion"
        );
        assert_eq!(
            user_wrapper_boxed_result_mask(&class_with(&[("dir_readdir", union.clone())])),
            1 << 20,
            "a `string|false` dir_readdir must select the boxed conversion"
        );
        assert_eq!(
            user_wrapper_boxed_result_mask(&class_with(&[
                ("stream_read", PhpType::Str),
                ("dir_readdir", PhpType::Str),
            ])),
            0,
            "`: string` methods return the raw pair and must not be converted"
        );
        assert_eq!(
            user_wrapper_boxed_result_mask(&class_with(&[])),
            0,
            "a class implementing neither slot marks nothing"
        );
    }

    /// Only slots whose helper reads a raw string pair may appear in the mask.
    ///
    /// The stat slots already expect a boxed Mixed and `stream_cast` normalizes both shapes
    /// itself, so adding either here would convert a result that is already correct.
    #[test]
    fn only_the_string_pair_slots_are_convertible() {
        assert_eq!(USER_WRAPPER_STRING_RESULT_SLOTS, [2, 20]);
        for slot in USER_WRAPPER_STRING_RESULT_SLOTS {
            assert!(
                matches!(super::USER_WRAPPER_METHOD_NAMES[slot], "stream_read" | "dir_readdir"),
                "slot {slot} is not one of the string-pair methods"
            );
        }
    }

    /// The scalar slot numbers are anchored to method NAMES, not left as bare integers.
    ///
    /// They are a second authority: the runtime helpers test the mask bit for their own
    /// `VTABLE_SLOT_*` constant, so a slot list that drifts from the vtable order would
    /// convert one method's result on another method's bit — a silent miscompile rather
    /// than a build failure. Anchoring to the name makes any reordering fail here.
    #[test]
    fn every_scalar_slot_names_the_method_whose_helper_reads_a_raw_scalar() {
        const EXPECTED: [(usize, &str); 13] = [
            (0, "stream_open"),
            (3, "stream_write"),
            (4, "stream_eof"),
            (5, "stream_tell"),
            (6, "stream_seek"),
            (7, "stream_flush"),
            (11, "stream_lock"),
            (12, "stream_truncate"),
            (15, "unlink"),
            (16, "rename"),
            (17, "mkdir"),
            (18, "rmdir"),
            (19, "dir_opendir"),
        ];
        assert_eq!(
            USER_WRAPPER_SCALAR_RESULT_SLOTS.len(),
            EXPECTED.len(),
            "a slot was added or removed without updating this guard"
        );
        for (slot, name) in EXPECTED {
            assert!(
                USER_WRAPPER_SCALAR_RESULT_SLOTS.contains(&slot),
                "{name} (slot {slot}) is missing from the scalar-result mask"
            );
            assert_eq!(
                super::USER_WRAPPER_METHOD_NAMES[slot],
                name,
                "slot {slot} no longer holds {name}: the vtable order moved under the mask"
            );
        }
        for slot in USER_WRAPPER_SCALAR_RESULT_SLOTS {
            assert!(
                !USER_WRAPPER_STRING_RESULT_SLOTS.contains(&slot),
                "slot {slot} cannot be both a string-pair and a scalar result"
            );
        }
        // Reached through `__rt_user_wrapper_path_op`, whose vtable slot is a runtime
        // argument rather than a constant: the helper selects the mask bit with a
        // variable shift, so all four must be marked or one of them silently keeps
        // reading a boxed cell as a boolean.
        for slot in [15, 16, 17, 18] {
            assert!(
                USER_WRAPPER_SCALAR_RESULT_SLOTS.contains(&slot),
                "path-op slot {slot} must also be marked as a scalar result"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

    use crate::codegen_support::platform::{Arch, Platform, Target};

    use crate::types::{ClassInfo, FunctionSig, PhpType};

    use super::{
        emit_eval_reflection_class_lookup_data, emit_runtime_data_user,
        source_instance_method_entry, source_instance_vtable_entry,
        source_static_vtable_entry, NOT_SERIALIZABLE_BUILTIN_CLASSES,
        NOT_SERIALIZABLE_INTL_CLASSES,
    };
    use super::{dedup_class_string_data, rewrite_symbols_via_map};

    /// Builds a direct physical method signature for source-entry lookup tests.
    fn direct_method_signature() -> FunctionSig {
        FunctionSig { decl_line: 0,
            params: Vec::new(),
            param_type_exprs: Vec::new(),
            param_attributes: Vec::new(),
            defaults: Vec::new(),
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: Vec::new(),
            declared_params: Vec::new(),
            variadic: None,
            deprecation: None,
            is_generator: false,
        }
    }

    /// Inherited source entries read the signature from the class that owns the body.
    #[test]
    fn inherited_source_entries_use_the_implementing_class_signature() {
        let mut parent = empty_class_info(1, "run");
        parent
            .method_impl_classes
            .insert("run".to_string(), "Parent".to_string());
        parent
            .methods
            .insert("run".to_string(), direct_method_signature());
        parent
            .static_method_impl_classes
            .insert("build".to_string(), "Parent".to_string());
        parent
            .static_methods
            .insert("build".to_string(), direct_method_signature());

        let mut child = empty_class_info(2, "run");
        child
            .method_impl_classes
            .insert("run".to_string(), "Parent".to_string());
        child
            .static_method_impl_classes
            .insert("build".to_string(), "Parent".to_string());
        let classes = crate::fast_hash::FastMap::from_iter([
            ("Parent".to_string(), parent),
            ("Child".to_string(), child.clone()),
        ]);

        assert_eq!(
            source_instance_method_entry(&child, "run", &classes).unwrap(),
            "_method_Parent_run"
        );
        assert_eq!(
            source_instance_vtable_entry(&child, "run", &classes).unwrap(),
            "_method_Parent_run"
        );
        assert_eq!(
            source_static_vtable_entry(&child, "build", &classes).unwrap(),
            "_static_Parent_build"
        );
    }

    /// Static abstractness comes from declarations even after concrete bodies are trimmed.
    #[test]
    fn test_eval_static_abstract_flags_survive_emission_trimming_on_all_targets() {
        let mut info = empty_class_info(1, "unused");
        info.is_abstract = true;
        for method in ["make", "required"] {
            info.static_methods.insert(method.to_string(), direct_method_signature());
            info.static_method_declaring_classes
                .insert(method.to_string(), "StaticMetadata".to_string());
        }
        info.abstract_static_methods.insert("required".to_string());
        info.static_method_impl_classes
            .insert("make".to_string(), "StaticMetadata".to_string());
        assert_eq!(
            info.static_method_impl_classes.remove("make").as_deref(),
            Some("StaticMetadata"),
        );
        let classes = crate::fast_hash::FastMap::from_iter([("StaticMetadata".to_string(), info)]);
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let asm = emit_runtime_data_user(
                &HashSet::default(), &HashMap::default(), &HashMap::default(), &HashSet::default(),
                &HashMap::default(), &[], &[], &HashMap::default(), &HashMap::default(),
                &HashMap::default(), &classes, &HashMap::default(), &HashSet::default(), None, true, None,
                Target::parse(name).expect("supported target"),
            )
            .unwrap();
            let methods = asm.split("_eval_reflection_methods:\n").nth(1).unwrap();
            assert_eq!(methods.lines().nth(4).unwrap().trim(), ".quad 3", "{name}: concrete static");
            assert_eq!(methods.lines().nth(11).unwrap().trim(), ".quad 35", "{name}: declared abstract static");
        }
    }

    /// All supported targets retain hook lookup rows while marking only virtual storage and real accessors.
    #[test]
    fn test_eval_hook_metadata_flags_on_every_supported_target() {
        let mut info = empty_class_info(1, "__propget_virtual");
        let signature = crate::types::FunctionSig { decl_line: 0,
            params: Vec::new(), param_type_exprs: Vec::new(), param_attributes: Vec::new(),
            defaults: Vec::new(), return_type: PhpType::Int, declared_return: true,
            by_ref_return: false, ref_params: Vec::new(), declared_params: Vec::new(),
            variadic: None, deprecation: None,
            is_generator: false,
        };
        for (index, (name, hooked, backed)) in [
            ("virtual", true, false), ("backed", true, true), ("plain", false, true),
        ].into_iter().enumerate() {
            info.properties.push((name.to_string(), PhpType::Int));
            info.property_offsets.insert(name.to_string(), 16 + index * 8);
            info.defaults.push(None);
            let mut hooks = crate::parser::ast::PropertyHooks::none();
            hooks.get = hooked;
            hooks.uses_backing_slot = backed;
            info.property_hooks.insert(name.to_string(), hooks);
            let method = format!("__propget_{name}");
            info.methods.insert(method.clone(), signature.clone());
            info.method_declaring_classes.insert(method.clone(), "HookMetadata".to_string());
            info.method_impl_classes.insert(method, "HookMetadata".to_string());
        }
        let classes = crate::fast_hash::FastMap::from_iter([("HookMetadata".to_string(), info)]);
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let asm = emit_runtime_data_user(
                &HashSet::default(), &HashMap::default(), &HashMap::default(), &HashSet::default(),
                &HashMap::default(), &[], &[], &HashMap::default(), &HashMap::default(),
                &HashMap::default(), &classes, &HashMap::default(), &HashSet::default(), None, true, None, target,
            )
            .unwrap();
            let properties = asm.split("_eval_reflection_properties:\n").nth(1).unwrap();
            let flags = properties.lines().take(21).collect::<Vec<_>>();
            assert_eq!(flags[4].trim(), ".quad 1026", "{name}: virtual property");
            assert_eq!(flags[11].trim(), ".quad 2", "{name}: backed hook");
            assert_eq!(flags[18].trim(), ".quad 2", "{name}: ordinary property");
            let methods = asm.split("_eval_reflection_methods:\n").nth(1).unwrap();
            let flags = methods.lines().take(21).collect::<Vec<_>>();
            assert_eq!(flags[4].trim(), ".quad 32770", "{name}: backed getter row");
            assert_eq!(flags[11].trim(), ".quad 2", "{name}: prefix-like user method");
            assert_eq!(flags[18].trim(), ".quad 32770", "{name}: virtual getter row");
        }
    }

    /// The initializer pointer table follows emitted EIR symbols even for default-less typed slots.
    #[test]
    fn property_initializer_table_uses_emitted_symbols_on_all_targets() {
        let classes = crate::fast_hash::FastMap::from_iter([("TypedOnly".to_string(), empty_class_info(1, "run"))]);
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for emitted in [HashSet::default(), HashSet::from_iter([1])] {
                let asm = emit_runtime_data_user(
                    &HashSet::default(), &HashMap::default(), &HashMap::default(), &HashSet::default(),
                    &HashMap::default(), &[], &[], &HashMap::default(), &HashMap::default(),
                    &HashMap::default(), &classes, &HashMap::default(), &emitted, None, false, None, Target::parse(name).unwrap(),
                )
                .unwrap();
                let expected = if emitted.is_empty() { ".quad 0" } else { ".quad _class_propinit_1" };
                let table = asm.split("_class_propinit_ptrs:\n").nth(1).unwrap();
                assert_eq!(table.lines().nth(1).unwrap().trim(), expected, "{name}");
            }
        }
    }

    /// Provides the Empty class info helper used by the user module.
    pub(super) fn empty_class_info(class_id: u64, method_name: &str) -> ClassInfo {
        let mut method_impl_classes = crate::fast_hash::FastMap::default();
        method_impl_classes.insert(method_name.to_string(), "Exception".to_string());

        let mut vtable_slots = HashMap::default();
        vtable_slots.insert(method_name.to_string(), 0);

        ClassInfo {
            class_id,
            declaration_span: crate::span::Span::dummy(),
            doc_comment: None,
            written_name: None,
            is_internal: false,
            php_name: None,
            owns_php_name: false,
            parent: None,
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            allow_dynamic_properties: false,
            eval_property_storage: false,
            clone_override_property_storage: false,
            scope_dynamic_property_storage: false,
            constants: HashMap::default(),
            constant_order: Vec::new(),
    constant_deprecations: HashMap::default(),
    property_initialization_order: Vec::new(),
    trait_collision_defaults: Vec::new(),
    constant_types: HashMap::default(),
    constant_visibilities: HashMap::default(),
    final_constants: HashSet::default(),
            attribute_names: Vec::new(),
            attribute_args: Vec::new(),
            method_attribute_names: HashMap::default(),
            method_attribute_args: HashMap::default(),
            property_attribute_names: HashMap::default(),
            property_attribute_args: HashMap::default(),
            constant_attribute_names: HashMap::default(),
            constant_attribute_args: HashMap::default(),
            used_traits: Vec::new(),
            trait_aliases: Vec::new(),
            properties: Vec::new(),
            property_offsets: HashMap::default(),
            property_declaring_classes: HashMap::default(),
            defaults: Vec::new(),
            deferred_property_default_error: None,
            property_visibilities: HashMap::default(),
            property_set_visibilities: HashMap::default(),
            declared_properties: HashSet::default(),
            property_declared_slots: Vec::new(),
            final_properties: HashSet::default(),
            readonly_properties: HashSet::default(),
            lazily_unset_properties: HashSet::default(),
            backed_hooked_properties: HashSet::default(),
            reference_properties: HashSet::default(),
            owned_reference_properties: HashSet::default(),
            owned_reference_property_slots: HashSet::default(),
            promoted_properties: HashSet::default(),
            property_reference_slots: Vec::new(),
            property_slot_declaring_classes: Vec::new(),
            property_owned_reference_slots: Vec::new(),
            abstract_properties: HashSet::default(),
            abstract_property_hooks: HashMap::default(),
            reflection_properties: Vec::new(),
            reflection_methods: Vec::new(),
            property_hooks: HashMap::default(),
            static_properties: Vec::new(),
            static_defaults: Vec::new(),
            static_property_declaring_classes: HashMap::default(),
            static_property_visibilities: HashMap::default(),
            declared_static_properties: HashSet::default(),
            boxed_static_declared_types: HashMap::default(),
            boxed_property_declared_types: HashMap::default(),
            final_static_properties: HashSet::default(),
            method_decls: Vec::new(),
            methods: crate::fast_hash::FastMap::default(),
            static_methods: crate::fast_hash::FastMap::default(),
            late_static_method_returns: HashMap::default(),
            late_static_static_method_returns: HashMap::default(),
            callable_method_return_sigs: HashMap::default(),
            callable_array_method_return_sigs: HashMap::default(),
            method_visibilities: crate::fast_hash::FastMap::default(),
            final_methods: HashSet::default(),
            method_declaring_classes: crate::fast_hash::FastMap::default(),
            method_impl_classes,
            abstract_methods: HashSet::default(),
            vtable_methods: vec![method_name.to_string()],
            vtable_slots,
            narrowed_vtable_slots: HashMap::default(),
            static_method_visibilities: crate::fast_hash::FastMap::default(),
            final_static_methods: HashSet::default(),
            static_method_declaring_classes: crate::fast_hash::FastMap::default(),
            static_method_impl_classes: crate::fast_hash::FastMap::default(),
            abstract_static_methods: HashSet::default(),
            static_vtable_methods: Vec::new(),
            static_vtable_slots: HashMap::default(),
            declared_interfaces: Vec::new(),
            interfaces: Vec::new(),
            constructor_param_to_prop: Vec::new(),
        }
    }

    /// Verifies that emit runtime data user can filter built in classes.
    #[test]
    fn test_emit_runtime_data_user_can_filter_built_in_classes() {
        let mut classes = crate::fast_hash::FastMap::default();
        classes.insert(
            "Exception".to_string(),
            empty_class_info(0, "__construct"),
        );
        classes.insert(
            "UserVisible".to_string(),
            empty_class_info(1, "run"),
        );

        let mut allowed_class_names = HashSet::default();
        allowed_class_names.insert("UserVisible".to_string());

        let asm = emit_runtime_data_user(
            &HashSet::default(),
            &HashMap::default(),
            &HashMap::default(),
            &HashSet::default(),
            &HashMap::default(),
            &[],
            &[],
            &HashMap::default(),
            &HashMap::default(),
            &HashMap::default(),
            &classes,
            &HashMap::default(),
            &HashSet::default(),
            Some(&allowed_class_names),
            false,
            None,
            Target::new(Platform::MacOS, Arch::AArch64),
        )
        .unwrap();

        assert!(asm.contains("_class_vtable_1"));
        assert!(asm.contains("_method_Exception_run"));
        assert!(!asm.contains("_class_vtable_0"));
        assert!(!asm.contains("_method_Exception__construct"));
    }

    /// Verifies that emit runtime data user keeps dense class tables when ids start at one.
    ///
    /// The fixture declares ids 1..3 and leaves 0 empty, so it also pins the two parent-id
    /// sentinels apart: slot 0 is a HOLE and gets `-2` ("no metadata was emitted here", which
    /// makes `__rt_exception_matches` abort), while 1..3 are genuine roots and get `-1` ("stop
    /// walking and report no match"). Before they were distinguished, all four read `-1` and a
    /// broken ancestor chain was indistinguishable from a class that simply had no parent.
    #[test]
    fn test_emit_runtime_data_user_keeps_dense_class_tables_when_ids_start_at_one() {
        let mut classes = crate::fast_hash::FastMap::default();
        classes.insert("Animal".to_string(), empty_class_info(1, "label"));
        classes.insert("Dog".to_string(), empty_class_info(2, "label"));
        classes.insert("Cat".to_string(), empty_class_info(3, "label"));

        let asm = emit_runtime_data_user(
            &HashSet::default(),
            &HashMap::default(),
            &HashMap::default(),
            &HashSet::default(),
            &HashMap::default(),
            &[],
            &[],
            &HashMap::default(),
            &HashMap::default(),
            &HashMap::default(),
            &classes,
            &HashMap::default(),
            &HashSet::default(),
            None,
            false,
            None,
            Target::new(Platform::MacOS, Arch::AArch64),
        )
        .unwrap();

        assert!(asm.contains("_class_gc_desc_count:\n    .quad 4\n"));
        assert!(asm.contains("_class_parent_ids:\n    .quad -2\n    .quad -1\n    .quad -1\n    .quad -1\n"));
        assert!(asm.contains("_class_vtable_ptrs:\n    .quad _class_vtable_missing\n    .quad _class_vtable_1\n    .quad _class_vtable_2\n    .quad _class_vtable_3\n"));
        assert!(asm.contains("_class_static_vtable_ptrs:\n    .quad _class_static_vtable_missing\n    .quad _class_static_vtable_1\n    .quad _class_static_vtable_2\n    .quad _class_static_vtable_3\n"));
    }

    /// Verifies that callable properties carry the descriptor tag required for
    /// capture-aware release during object destruction.
    #[test]
    fn test_emit_runtime_data_user_tags_callable_properties_for_gc() {
        let mut class_info = empty_class_info(1, "run");
        class_info
            .properties
            .push(("callback".to_string(), PhpType::Callable));
        class_info
            .property_offsets
            .insert("callback".to_string(), 8);

        let mut classes = crate::fast_hash::FastMap::default();
        classes.insert("CallableOwner".to_string(), class_info);

        let asm = emit_runtime_data_user(
            &HashSet::default(),
            &HashMap::default(),
            &HashMap::default(),
            &HashSet::default(),
            &HashMap::default(),
            &[],
            &[],
            &HashMap::default(),
            &HashMap::default(),
            &HashMap::default(),
            &classes,
            &HashMap::default(),
            &HashSet::default(),
            None,
            false,
            None,
            Target::new(Platform::MacOS, Arch::AArch64),
        )
        .unwrap();

        assert!(asm.contains("_class_gc_desc_1:\n    .byte 10\n"));
    }

    /// Reflection lookup rows retain the source file for the AOT class they name.
    #[test]
    fn eval_reflection_class_rows_include_declaration_source_files() {
        let class_name = "ReflectionSourceTarget".to_string();
        let class_info = empty_class_info(1, "run");
        let sorted_classes = [(&class_name, &class_info)];
        let source_files = HashMap::from_iter([(
            "reflectionsourcetarget".to_string(),
            "/project/src/ReflectionSourceTarget.php".to_string(),
        )]);
        let mut asm = String::new();

        emit_eval_reflection_class_lookup_data(
            &mut asm,
            &sorted_classes,
            &[],
            &HashMap::default(),
            &source_files,
        );

        assert!(asm.contains(
            "_eval_reflection_class_file_0:\n    .ascii \"/project/src/ReflectionSourceTarget.php\"\n"
        ));
        assert!(asm.contains("    .quad _eval_reflection_class_file_0\n    .quad 39\n"));
    }

    /// Every name the serializers refuse is a catalogued builtin class spelled as PHP declares it,
    /// so a user class that merely shares the name of a PHP internal elephc does not model
    /// (`ReflectionReference`) is never refused.
    #[test]
    fn test_refused_classes_are_catalogued_builtins() {
        for name in NOT_SERIALIZABLE_BUILTIN_CLASSES {
            let contract = elephc_builtin_contract::lookup_class(name)
                .unwrap_or_else(|| panic!("{name} is refused but not a catalogued builtin class"));
            assert_eq!(contract.name, *name, "{name} must use the catalogue's PHP spelling");
        }
    }

    /// Only elephc's own declaration of a listed builtin is refused. A builtin and a user subclass
    /// of it refuse both directions; a program's own `CurlHandle` (no curl prelude) keeps its
    /// hooks and stays out of the unserialize refusal table, while every listed builtin the
    /// program does not declare stays in it, once, with its backslashes escaped.
    #[test]
    fn test_refusals_skip_user_classes_named_like_builtins() {
        let mut builtin = empty_class_info(1, "run");
        builtin.is_internal = true;
        let mut subclass = empty_class_info(2, "run");
        subclass.parent = Some("ReflectionClass".to_string());
        let classes = crate::fast_hash::FastMap::from_iter([
            ("ReflectionClass".to_string(), builtin),
            ("Mine".to_string(), subclass),
            ("CurlHandle".to_string(), empty_class_info(3, "run")),
        ]);

        let asm = emit_runtime_data_user(
            &HashSet::default(),
            &HashMap::default(),
            &HashMap::default(),
            &HashSet::default(),
            &HashMap::default(),
            &[],
            &[],
            &HashMap::default(),
            &HashMap::default(),
            &HashMap::default(),
            &classes,
            &HashMap::default(),
            &HashSet::default(),
            None,
            false,
            None,
            Target::new(Platform::Linux, Arch::X86_64),
        )
        .unwrap();

        assert!(asm.contains(
            "_class_serialize_ptrs:\n    .quad 0\n    .quad __rt_throw_serialization_denied\n    \
             .quad __rt_throw_serialization_denied\n    .quad 0\n"
        ));
        assert!(!asm.contains("__rt_throw_unserialization_denied"));
        let lines: Vec<&str> = asm.lines().collect();
        let refused: Vec<&str> = lines
            .windows(2)
            .filter(|pair| pair[0].starts_with("_unser_refused_class_name_"))
            .map(|pair| pair[1].trim().trim_start_matches(".ascii \"").trim_end_matches('"'))
            .collect();
        for name in ["ReflectionClass", "Mine", "GdImage", "Closure", "Pdo\\\\Sqlite"] {
            assert_eq!(refused.iter().filter(|row| **row == name).count(), 1, "{name}: {refused:?}");
        }
        assert!(!refused.contains(&"CurlHandle"), "{refused:?}");
        assert!(refused.contains(&"NumberFormatter"), "{refused:?}");
        assert_eq!(
            refused.len(),
            NOT_SERIALIZABLE_BUILTIN_CLASSES.len() + NOT_SERIALIZABLE_INTL_CLASSES.len()
        );
        assert!(asm.contains(&format!("_unser_refused_class_count:\n    .quad {}\n", refused.len())));
        assert!(asm.contains("_unser_refused_classes:\n    .quad _unser_refused_class_name_0\n    .quad 15\n"));
    }

    /// Two classes with the same key payload share one definition, and both tables point at it.
    #[test]
    fn dedup_merges_identical_string_blobs() {
        let asm = "\
.globl _class_vd_pkey_1_0
_class_vd_pkey_1_0:
    .ascii \"value\"
.globl _class_vd_pkey_2_0
_class_vd_pkey_2_0:
    .ascii \"value\"
.globl _class_vd_desc_1
_class_vd_desc_1:
    .quad _class_vd_pkey_1_0
.globl _class_vd_desc_2
_class_vd_desc_2:
    .quad _class_vd_pkey_2_0
";
        let out = dedup_class_string_data(asm.to_string());
        assert_eq!(out.matches(".ascii \"value\"").count(), 1);
        assert!(!out.contains("_class_vd_pkey_2_0"), "{out}");
        assert!(
            out.contains("_class_vd_desc_2:\n    .quad _class_vd_pkey_1_0\n"),
            "{out}"
        );
    }

    /// Distinct payloads are both kept: only an identical blob is dropped.
    #[test]
    fn dedup_keeps_distinct_payloads() {
        let asm = "\
.globl _class_prop_pkey_1_0
_class_prop_pkey_1_0:
    .ascii \"value\"
.globl _class_prop_pkey_2_0
_class_prop_pkey_2_0:
    .ascii \"other\"
.globl _class_prop_desc_2
_class_prop_desc_2:
    .quad _class_prop_pkey_2_0
";
        let out = dedup_class_string_data(asm.to_string());
        assert!(out.contains("_class_prop_pkey_2_0:"), "{out}");
        assert_eq!(out.matches(".ascii ").count(), 2);
        assert!(out.contains("_class_prop_desc_2:\n    .quad _class_prop_pkey_2_0\n"));
    }

    /// A symbol outside the interning families is left alone, definition and references alike.
    #[test]
    fn dedup_leaves_unrelated_symbols() {
        let asm = "\
.globl _class_other_x
_class_other_x:
    .ascii \"value\"
.globl _class_vd_pkey_1_0
_class_vd_pkey_1_0:
    .ascii \"value\"
";
        let out = dedup_class_string_data(asm.to_string());
        assert!(out.contains("_class_other_x:"), "{out}");
    }

    /// A rewrite touches only the exact symbol token, never a longer symbol that contains it.
    #[test]
    fn replace_symbol_respects_boundaries() {
        let mut map = crate::fast_hash::FastMap::default();
        map.insert("_a_1_0", "SURVIVOR");
        assert_eq!(
            rewrite_symbols_via_map("_a_1_0 _a_1_00", &map),
            "SURVIVOR _a_1_00"
        );
        assert_eq!(
            rewrite_symbols_via_map(".quad _a_1_0\n", &map),
            ".quad SURVIVOR\n"
        );
    }

    /// A dropped symbol is never rewritten INSIDE an `.ascii` payload: the payload is string data,
    /// and a PHP property may legitimately be named like one of these symbols. Rewriting inside
    /// the quotes would change the metadata's bytes (and its length) instead of pointing at the
    /// shared blob.
    #[test]
    fn dedup_never_rewrites_inside_ascii_payloads() {
        let asm = "\
.globl _class_vd_pkey_1_0
_class_vd_pkey_1_0:
    .ascii \"value\"
.globl _class_vd_pkey_2_0
_class_vd_pkey_2_0:
    .ascii \"value\"
.globl _class_vd_desc_2
_class_vd_desc_2:
    .quad _class_vd_pkey_2_0
.globl _class_prop_pkey_9_0
_class_prop_pkey_9_0:
    .ascii \"_class_vd_pkey_2_0\"
";
        let out = dedup_class_string_data(asm.to_string());
        assert!(
            out.contains(".ascii \"_class_vd_pkey_2_0\""),
            "the payload's bytes must stay: {out}"
        );
        assert!(
            out.contains(".quad _class_vd_pkey_1_0"),
            "the operand must still point at the survivor: {out}"
        );
        assert!(!out.contains(".quad _class_vd_pkey_2_0"), "{out}");
    }
}
