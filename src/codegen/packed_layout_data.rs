//! Purpose:
//! Emits one layout table per packed class, so a record reached through a Mixed (a buffer held
//! by an untyped property, a `mixed` local) can resolve a field by name at run time.
//!
//! Called from:
//! - `crate::codegen::generate` (the user data section of the module).
//!
//! Key details:
//! - The table for class `C` is `_packed_layout_<mangled C>`: the class name (pointer, length),
//!   then five-word entries
//!   `{name ptr, name length, offset, kind, nested layout}` ended by a zero name pointer.
//! - `kind` is the element-shape code of `mixed_buffer_access` (1 int-like, 2 float, 3 bool,
//!   4..=10 the narrow widths) plus 11 for an embedded record, whose layout is the last word.
//! - A boxed `buffer<C>` carries the address of this table in its hi word (see
//!   `crate::codegen_support::value_boxing::packed_layout_symbol`).

use crate::codegen_support::packed_layout_symbol;
use crate::ir::Module;
use crate::types::{PhpType, ScalarWidth};

/// Field-kind code of an embedded packed record.
const EMBEDDED_RECORD_KIND: u64 = 11;

fn field_kind(width: Option<ScalarWidth>, ty: &PhpType) -> u64 {
    if let Some(width) = width {
        return match width {
            ScalarWidth::I8 => 4,
            ScalarWidth::U8 => 5,
            ScalarWidth::I16 => 6,
            ScalarWidth::U16 => 7,
            ScalarWidth::I32 => 8,
            ScalarWidth::U32 => 9,
            ScalarWidth::F32 => 10,
        };
    }
    match ty {
        PhpType::Float => 2,
        PhpType::Bool => 3,
        PhpType::Packed(_) => EMBEDDED_RECORD_KIND,
        _ => 1,
    }
}

/// Renders the layout tables of every packed class of the module.
pub(crate) fn emit_packed_layout_data(module: &Module) -> String {
    let mut out = String::new();
    let mut names: Vec<&String> = module.packed_class_infos.keys().collect();
    names.sort();
    for name in names {
        let info = &module.packed_class_infos[name];
        let symbol = packed_layout_symbol(name);
        for (index, field) in info.fields.iter().enumerate() {
            out.push_str(&format!(
                "{symbol}_n{index}:\n    .ascii {:?}\n",
                field.name
            ));
        }
        out.push_str(&format!("{symbol}_class:\n    .ascii {:?}\n", name));
        out.push_str(&format!(".balign 8\n.globl {symbol}\n{symbol}:\n    .quad {symbol}_class\n    .quad {}\n", name.len()));
        for (index, field) in info.fields.iter().enumerate() {
            let kind = field_kind(field.width, &field.php_type);
            let nested = match &field.php_type {
                PhpType::Packed(inner) if field.width.is_none() => packed_layout_symbol(inner),
                _ => "0".to_string(),
            };
            out.push_str(&format!(
                "    .quad {symbol}_n{index}\n    .quad {}\n    .quad {}\n    .quad {kind}\n    .quad {nested}\n",
                field.name.len(),
                field.offset,
            ));
        }
        out.push_str("    .quad 0\n    .quad 0\n    .quad 0\n    .quad 0\n    .quad 0\n");
    }
    out
}
