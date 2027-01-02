//! Purpose:
//! Emits one adapter per hooked property, which reads it through its getter and boxes the result.
//!
//! Called from:
//! - Module emission, before user bodies.
//!
//! Key details:
//! - `_class_hook_rows_*` in the user data names the adapters; a runtime helper that walks an
//!   object calls one with the object in the first argument register and owns the Mixed result.
//! - `crate::ir_lower::program::runtime_features` interned the getter names.

use super::{block_emit, data_section::DataSection, emit::Emitter, shared_state::SharedCodegenState, Result};
use crate::ir::{Builder, DataId, Function, FunctionParam, Immediate, IrHeapKind, IrType, LocalKind,
    Module, Op, Ownership, Terminator};
use crate::names::{hook_read_symbol, php_symbol_key, property_hook_get_method};
use crate::types::PhpType;

/// Builds the function that calls `getter` on a borrowed object and returns an owned Mixed cell.
fn adapter(class_name: &str, getter: DataId, return_type: &PhpType, label: &str) -> Function {
    let mixed = IrType::Heap(IrHeapKind::Mixed);
    let object_type = PhpType::Object(class_name.to_string());
    let object_ir = IrType::Heap(IrHeapKind::Object);
    let mut function = Function::new(label.to_string(), mixed, PhpType::Mixed);
    function.flags.is_synthetic = true;
    function.lexical_class = Some(class_name.to_string());
    function.params.push(FunctionParam {
        name: "object".to_string(),
        ir_type: object_ir,
        php_type: object_type.clone(),
        by_ref: false,
        variadic: false,
    });
    let slot = function.add_local(
        Some("object".to_string()), object_ir, object_type.clone(), LocalKind::BorrowedTemp,
    );
    function.no_epilogue_cleanup_slots.insert(slot);
    let mut builder = Builder::new(&mut function);
    let entry = builder.create_named_block("entry", Vec::new());
    builder.set_entry(entry);
    builder.position_at_end(entry);
    let object = builder.emit_load_local(slot, object_ir, object_type);
    builder.set_value_ownership(object, Ownership::Borrowed);
    let result_type = return_type.codegen_repr();
    let result_ir_type = match result_type {
        PhpType::Void | PhpType::Never => IrType::I64,
        _ => IrType::from_php(&result_type),
    };
    let site = Some(crate::span::Span::dummy());
    let heap = result_type.is_refcounted() || matches!(result_type, PhpType::Str | PhpType::Mixed | PhpType::Union(_));
    let value = builder
        .emit_with_effects(
            Op::MethodCall,
            vec![object],
            Some(Immediate::Data(getter)),
            result_ir_type,
            result_type.clone(),
            if heap { Ownership::Owned } else { Ownership::NonHeap },
            Op::MethodCall.default_effects(),
            site,
        )
        .expect("a getter produces a value");
    let boxed = if matches!(result_type, PhpType::Mixed | PhpType::Union(_)) {
        value
    } else {
        let boxed = builder
            .emit_with_effects(
                Op::MixedBox,
                vec![value],
                None,
                mixed,
                PhpType::Mixed,
                Ownership::Owned,
                Op::MixedBox.default_effects(),
                site,
            )
            .expect("boxing produces a value");
        if heap {
            builder.emit_with_effects(
                Op::Release,
                vec![value],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
                Op::Release.default_effects(),
                site,
            );
        }
        boxed
    };
    builder.terminate(Terminator::Return { value: Some(boxed) });
    function
}

/// Emits the adapters of every class that can be instantiated.
pub(super) fn emit(
    module: &Module,
    emitter: &mut Emitter,
    data: &mut DataSection,
    shared: &mut SharedCodegenState,
) -> Result<()> {
    if !module.required_runtime_features.property_hooks {
        return Ok(());
    }
    let mut classes: Vec<_> = module.class_infos.iter().collect();
    classes.sort_by_key(|(_, info)| info.class_id);
    for (name, info) in classes {
        let mut hooked: Vec<&String> = info
            .property_hooks
            .keys()
            .filter(|property| info.property_reads_through_getter(property))
            .collect();
        hooked.sort();
        for property in hooked {
            let getter = property_hook_get_method(property);
            let Some(index) = module.data.strings.iter().position(|text| *text == getter) else {
                continue;
            };
            let return_type = info.methods[&php_symbol_key(&getter)].return_type.clone();
            let label = hook_read_symbol(info.class_id, property);
            let function = adapter(name, DataId::from_raw(index as u32), &return_type, &label);
            crate::ir::validate_function(&function).map_err(|error| {
                super::CodegenIrError::invalid_module(format!("hook read adapter: {error:?}"))
            })?;
            emitter.comment(&format!("hook read adapter: {name}::${property}"));
            block_emit::emit_synthetic_function_with_label(
                module, &function, &label, emitter, data, shared, false,
            )?;
        }
    }
    Ok(())
}
