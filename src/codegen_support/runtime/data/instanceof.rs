//! Purpose:
//! Formats class/interface metadata used by runtime instanceof and exception matching helpers.
//! This keeps emitted parent-id and interface table layout coupled to object runtime checks.
//!
//! Called from:
//! - `crate::codegen_support::runtime::data::user` while formatting user class metadata.
//!
//! Key details:
//! - Table shape must match __rt_dynamic_instanceof and __rt_exception_matches exactly.

use crate::types::{ClassInfo, InterfaceInfo};

/// Emits the global `instanceof` target lookup table used by `__rt_dynamic_instanceof`
/// at runtime. Each entry contains a pointer to a name string, its length, the class/interface
/// id, and a flag indicating whether the entry is a class (0) or interface (1).
///
/// The table is sorted by `sorted_classes` followed by `sorted_interfaces` so that linear scans
/// produce deterministic results. Entries appear in pairs: first the plain name, then the
/// name prefixed with a backslash (the "absolute" form used for namespace-qualified lookups).
pub(super) fn emit_instanceof_target_lookup_data(
    out: &mut String,
    sorted_interfaces: &[(&String, &InterfaceInfo)],
    sorted_classes: &[(&String, &ClassInfo)],
) {
    // A `class_alias()` name is another name of its original, so the runtime lookup finds the
    // ORIGINAL's id and kind under the alias spelling (`new $name`, `is_a($o, $name)`,
    // `$o instanceof $name` with `$name = 'Alias'`).
    let alias_entries = alias_target_entries(sorted_interfaces, sorted_classes);
    let entry_count = (sorted_classes.len() + sorted_interfaces.len() + alias_entries.len()) * 2;
    out.push_str(".globl _instanceof_target_count\n_instanceof_target_count:\n");
    out.push_str(&format!("    .quad {}\n", entry_count));
    out.push_str(".globl _instanceof_target_entries\n_instanceof_target_entries:\n");
    for (class_name, class_info) in sorted_classes {
        out.push_str(&format!("    .quad _instanceof_name_class_{}\n", class_info.class_id));
        out.push_str(&format!("    .quad {}\n", class_name.len()));
        out.push_str(&format!("    .quad {}\n", class_info.class_id));
        out.push_str("    .quad 0\n");
        out.push_str(&format!(
            "    .quad _instanceof_name_class_abs_{}\n",
            class_info.class_id
        ));
        out.push_str(&format!("    .quad {}\n", class_name.len() + 1));
        out.push_str(&format!("    .quad {}\n", class_info.class_id));
        out.push_str("    .quad 0\n");
    }
    for (interface_name, interface_info) in sorted_interfaces {
        out.push_str(&format!(
            "    .quad _instanceof_name_interface_{}\n",
            interface_info.interface_id
        ));
        out.push_str(&format!("    .quad {}\n", interface_name.len()));
        out.push_str(&format!("    .quad {}\n", interface_info.interface_id));
        out.push_str("    .quad 1\n");
        out.push_str(&format!(
            "    .quad _instanceof_name_interface_abs_{}\n",
            interface_info.interface_id
        ));
        out.push_str(&format!("    .quad {}\n", interface_name.len() + 1));
        out.push_str(&format!("    .quad {}\n", interface_info.interface_id));
        out.push_str("    .quad 1\n");
    }
    for (index, (alias, id, kind)) in alias_entries.iter().enumerate() {
        out.push_str(&format!("    .quad _instanceof_name_alias_{}\n", index));
        out.push_str(&format!("    .quad {}\n", alias.len()));
        out.push_str(&format!("    .quad {}\n", id));
        out.push_str(&format!("    .quad {}\n", kind));
        out.push_str(&format!("    .quad _instanceof_name_alias_abs_{}\n", index));
        out.push_str(&format!("    .quad {}\n", alias.len() + 1));
        out.push_str(&format!("    .quad {}\n", id));
        out.push_str(&format!("    .quad {}\n", kind));
    }
    for (index, (alias, _, _)) in alias_entries.iter().enumerate() {
        out.push_str(&format!("_instanceof_name_alias_{}:\n", index));
        out.push_str(&format!("    .ascii \"{}\"\n", escaped_ascii(alias)));
        out.push_str(&format!("_instanceof_name_alias_abs_{}:\n", index));
        out.push_str(&format!(
            "    .ascii \"{}\"\n",
            escaped_ascii(&format!("\\{}", alias))
        ));
    }
    for (class_name, class_info) in sorted_classes {
        out.push_str(&format!(
            ".globl _instanceof_name_class_{}\n_instanceof_name_class_{}:\n",
            class_info.class_id, class_info.class_id
        ));
        out.push_str(&format!("    .ascii \"{}\"\n", escaped_ascii(class_name)));
        out.push_str(&format!(
            ".globl _instanceof_name_class_abs_{}\n_instanceof_name_class_abs_{}:\n",
            class_info.class_id, class_info.class_id
        ));
        out.push_str(&format!(
            "    .ascii \"{}\"\n",
            escaped_ascii(&format!("\\{}", class_name))
        ));
    }
    for (interface_name, interface_info) in sorted_interfaces {
        out.push_str(&format!(
            ".globl _instanceof_name_interface_{}\n_instanceof_name_interface_{}:\n",
            interface_info.interface_id, interface_info.interface_id
        ));
        out.push_str(&format!("    .ascii \"{}\"\n", escaped_ascii(interface_name)));
        out.push_str(&format!(
            ".globl _instanceof_name_interface_abs_{}\n_instanceof_name_interface_abs_{}:\n",
            interface_info.interface_id, interface_info.interface_id
        ));
        out.push_str(&format!(
            "    .ascii \"{}\"\n",
            escaped_ascii(&format!("\\{}", interface_name))
        ));
    }
    out.push_str("    .p2align 3\n");
}

/// The `(alias spelling, target id, target kind)` of every `class_alias()` name whose original
/// class (kind 0) or interface (kind 1) is part of the program.
fn alias_target_entries(
    sorted_interfaces: &[(&String, &InterfaceInfo)],
    sorted_classes: &[(&String, &ClassInfo)],
) -> Vec<(String, u64, u8)> {
    use crate::names::php_symbol_key;
    let mut entries = Vec::new();
    for (alias, _) in crate::class_aliases::all() {
        let Some(original) = crate::class_aliases::resolve(&alias) else {
            continue;
        };
        let key = php_symbol_key(&original);
        if let Some((_, info)) = sorted_classes
            .iter()
            .find(|(name, _)| php_symbol_key(name.trim_start_matches('\\')) == key)
        {
            entries.push((alias, info.class_id, 0));
        } else if let Some((_, info)) = sorted_interfaces
            .iter()
            .find(|(name, _)| php_symbol_key(name.trim_start_matches('\\')) == key)
        {
            entries.push((alias, info.interface_id, 1));
        }
    }
    entries
}

/// Converts a string to an assembly-friendly ASCII escape sequence, delegating to `escaped_bytes`.
/// Handles newlines (`\n`), tabs (`\t`), backslashes (`\\`), double quotes (`\"`), and any byte
/// outside the printable ASCII range (32–126) by encoding it as a 3-digit octal escape (`\NNN`).
pub(super) fn escaped_ascii(value: &str) -> String {
    escaped_bytes(value.as_bytes())
}

/// Converts a byte slice into an ASCII escape sequence string for use in `.ascii` directives.
/// Printable ASCII (0x20–0x7e) is emitted as-is; special bytes are replaced with:
/// - `\n` for newline
/// - `\t` for tab
/// - `\\` for backslash
/// - `\"` for double quote
/// - `\NNN` (3-digit octal) for any other byte, including null and high bytes
pub(crate) fn escaped_bytes(bytes: &[u8]) -> String {
    let mut escaped = String::new();
    for &byte in bytes {
        match byte {
            b'\n' => escaped.push_str("\\n"),
            b'\t' => escaped.push_str("\\t"),
            b'\\' => escaped.push_str("\\\\"),
            b'"' => escaped.push_str("\\\""),
            0x20..=0x7e => escaped.push(byte as char),
            _ => escaped.push_str(&format!("\\{:03o}", byte)),
        }
    }
    escaped
}
