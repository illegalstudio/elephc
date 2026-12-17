//! Purpose:
//! Registers, at program start, the typed-reference guard of every declared scalar/array static
//! property, so a write through a reference to a typed static slot is judged like php judges a
//! write through a reference held by a typed property.
//!
//! Called from:
//! - `crate::codegen::block_emit::emit_static_property_initializers()`.
//!
//! Key details:
//! - A static slot is raw `.comm` storage with no managed header, so unlike an instance
//!   property's typed reference cell it cannot carry its constraint; the constraint lives in a
//!   table keyed by slot address that `__rt_property_reference_store_guard` scans.
//! - An entry is 48 bytes laid out like the metadata of a typed-property cell: slot address,
//!   a spare word, diagnostic suffix pointer, suffix length, acceptance code, a spare word.
//!   The runtime guard then shares one acceptance dispatch and one TypeError tail.
//! - Only programs that take a static slot's address as a reference register the table
//!   (`Module::typed_static_reference_guards`); every other program leaves the runtime header
//!   zero and its guard probes return immediately.
//! - Every supported target goes through the `abi` symbol helpers.

use crate::codegen::context::FunctionContext;
use crate::codegen_support::abi;
use crate::codegen_support::data_section::DataWord;
use crate::names::static_property_symbol;
use crate::types::param_binding::property_ref_type_code;

/// Words in one guard entry (48 bytes, the runtime guard's scan stride).
const ENTRY_WORDS: usize = 6;

/// Emits the guard table for the module's declared typed statics and stores its address and
/// entry count into the runtime header (`_typed_static_guards`).
///
/// Does nothing unless the module aliases a static slot by reference.
pub(super) fn register(ctx: &mut FunctionContext<'_>) {
    if !ctx.module.typed_static_reference_guards {
        return;
    }
    // Only classes whose storage is emitted can be named: the initializers walk the same set.
    let mut referenced = super::runtime_referenced_class_names(ctx.module);
    if ctx.module.required_runtime_features.eval_bridge {
        referenced.extend(ctx.module.class_infos.keys().cloned());
    }
    let mut classes: Vec<&String> = ctx
        .module
        .class_infos
        .keys()
        .filter(|name| referenced.contains(*name))
        .collect();
    classes.sort();
    let mut entries: Vec<(String, String, u8)> = Vec::new();
    for class_name in classes {
        let info = &ctx.module.class_infos[class_name];
        for (property, php_type) in &info.static_properties {
            if !info.declared_static_properties.contains(property) {
                continue;
            }
            let declaring = info
                .static_property_declaring_classes
                .get(property)
                .map(String::as_str)
                .unwrap_or(class_name.as_str());
            // An inherited slot is the declaring class's own symbol: one entry per slot.
            if declaring != class_name.as_str() {
                continue;
            }
            // A slot stored boxed keeps its declaration in `boxed_static_declared_types`.
            let php_type = info.boxed_static_declared_types.get(property).unwrap_or(php_type);
            let Some(code) = property_ref_type_code(php_type) else {
                continue;
            };
            let suffix = format!(
                " to reference held by property {}::${} of type {}",
                declaring.trim_start_matches('\\'),
                property,
                crate::types::diagnostic_names::php_type_name(php_type),
            );
            entries.push((static_property_symbol(declaring, property), suffix, code));
        }
    }
    if entries.is_empty() {
        return;
    }
    let mut words = Vec::with_capacity(entries.len() * ENTRY_WORDS);
    for (symbol, suffix, code) in &entries {
        let (label, length) = ctx.data.add_string(suffix.as_bytes());
        words.extend([
            DataWord::Symbol(symbol.clone()),
            DataWord::U64(0),
            DataWord::Symbol(label),
            DataWord::U64(length as u64),
            DataWord::U64(u64::from(*code)),
            DataWord::U64(0),
        ]);
    }
    let table = ctx.data.add_words(words);
    ctx.emitter.comment("register the typed-static reference guards");
    let value = abi::int_result_reg(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, value, &table);
    abi::emit_store_reg_to_symbol(ctx.emitter, value, "_typed_static_guards", 0);
    abi::emit_load_int_immediate(ctx.emitter, value, entries.len() as i64);
    abi::emit_store_reg_to_symbol(ctx.emitter, value, "_typed_static_guards", 8);
}
