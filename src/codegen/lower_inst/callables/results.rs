//! Purpose:
//! Converts owned Mixed call results into the caller's concrete ABI.
//!
//! Called from:
//! - `super::store_descriptor_invoker_result()` after descriptor invocation.
//! - Eval method adapters that receive the same owned boxed result contract.
//!
//! Key details:
//! - Mixed results transfer their box; concrete results consume it after conversion.
//! - Converted scalars and detached heap payloads survive the box release.

use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::{abi, emit::Emitter};
use crate::ir::Ownership;
use crate::types::PhpType;

/// Converts an owned result box and retires it unless the caller retains the Mixed representation.
pub(in crate::codegen::lower_inst) fn emit_unbox_owned_descriptor_result(
    emitter: &mut Emitter,
    ty: &PhpType,
    ownership: Ownership,
) -> Result<()> {
    if *ty == PhpType::Str && ownership != Ownership::Owned {
        return Err(CodegenIrError::invalid_module(format!(
            "concrete descriptor string result must own its detached buffer, got {ownership:?}",
        )));
    }
    if matches!(ty, PhpType::Object(_)) {
        emit_detach_owned_mixed_heap_result(emitter, ty);
        return Ok(());
    }
    let cast = match ty {
        PhpType::Mixed | PhpType::Union(_) => return Ok(()),
        PhpType::Void | PhpType::Never => {
            elephc_memoir::values::mixed_transfer::emit_discard_owned_box(emitter);
            let result = abi::int_result_reg(emitter);
            elephc_memoir::values::scalar_storage::emit_load_null_sentinel(emitter, result);
            return Ok(());
        }
        // A pointer or buffer handle is one raw word boxed as an integer (a `?ptr<T>` null as
        // PHP null), so the integer cast recovers the word, 0 for null: `buffer_ptr(...)` or
        // `ptr_null(...)` forwarded through a `callable` parameter answers its address this way.
        PhpType::Int | PhpType::Pointer(_) | PhpType::Buffer(_) => "__rt_mixed_cast_int",
        PhpType::Bool => "__rt_mixed_cast_bool",
        PhpType::Float => "__rt_mixed_cast_float",
        PhpType::Str => "__rt_mixed_cast_string",
        PhpType::TaggedScalar => "__rt_mixed_unbox",
        PhpType::Array(_) | PhpType::AssocArray { .. }
        | PhpType::Callable | PhpType::Iterable => {
            emit_detach_owned_mixed_heap_result(emitter, ty);
            return Ok(());
        }
        other => return Err(CodegenIrError::unsupported(format!(
            "descriptor invoker result for PHP type {:?}", other,
        ))),
    };
    use elephc_memoir::values::mixed_transfer::ResultShape;
    let result = abi::int_result_reg(emitter);
    let shape = match ty {
        PhpType::Str => ResultShape::String,
        PhpType::Float => ResultShape::Float,
        PhpType::TaggedScalar => ResultShape::Pair(
            result,
            crate::codegen_support::sentinels::tagged_scalar_tag_reg(emitter),
        ),
        _ => ResultShape::Word,
    };
    elephc_memoir::values::mixed_transfer::emit_convert_owned_box(
        emitter,
        shape,
        |emitter| {
            let result = abi::int_result_reg(emitter);
            abi::emit_reg_move(emitter, abi::int_arg_reg_name(emitter.target, 0), result);
            abi::emit_call_label(emitter, cast);
            if *ty == PhpType::Str {
                abi::emit_own_borrowed_string_return(emitter);
            }
            if *ty == PhpType::TaggedScalar {
                elephc_memoir::values::mixed_unbox::emit_inline_tagged_scalar_result(emitter);
            }
        },
    );
    Ok(())
}

/// Transfers the low payload out of an owned Mixed box, retaining refcounted values.
///
/// `Array(Mixed)` may use indexed or promoted hash storage at runtime. Both shapes expose their
/// container pointer in the low Mixed payload word, and the generic retain preserves either kind.
pub(in crate::codegen::lower_inst) fn emit_detach_owned_mixed_heap_result(emitter: &mut Emitter, ty: &PhpType) {
    debug_assert!(ty.is_refcounted() || matches!(ty, PhpType::Callable));
    elephc_memoir::values::mixed_transfer::emit_detach_owned_refcounted_payload(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// All concrete scalar shapes release one source box after casting on every supported target.
    #[test]
    fn concrete_descriptor_results_consume_one_box_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for (ty, cast) in [
                (PhpType::Int, "__rt_mixed_cast_int"),
                (PhpType::Bool, "__rt_mixed_cast_bool"),
                (PhpType::Float, "__rt_mixed_cast_float"),
                (PhpType::Str, "__rt_mixed_cast_string"),
                (PhpType::TaggedScalar, "__rt_mixed_unbox"),
            ] {
                let mut emitter = Emitter::new(target);
                let ownership = if ty == PhpType::Str {
                    Ownership::Owned
                } else {
                    Ownership::for_php_type(&ty)
                };
                emit_unbox_owned_descriptor_result(&mut emitter, &ty, ownership).unwrap();
                let asm = emitter.output();
                assert_eq!(asm.matches("__rt_decref_mixed").count(), 1, "{name}: {ty:?}");
                assert!(asm.find(cast).unwrap() < asm.find("__rt_decref_mixed").unwrap(), "{name}: {ty:?}");
            }
            let mut emitter = Emitter::new(target);
            emit_unbox_owned_descriptor_result(
                &mut emitter,
                &PhpType::Mixed,
                Ownership::Owned,
            )
            .unwrap();
            assert!(emitter.output().is_empty(), "{name}");
            let mut emitter = Emitter::new(target);
            emit_unbox_owned_descriptor_result(
                &mut emitter,
                &PhpType::Void,
                Ownership::NonHeap,
            )
            .unwrap();
            assert_eq!(emitter.output().matches("__rt_decref_mixed").count(), 1, "{name}");

            let object_ty = PhpType::Object("GMP".to_string());
            let mut emitter = Emitter::new(target);
            emit_unbox_owned_descriptor_result(&mut emitter, &object_ty, Ownership::Owned).unwrap();
            let asm = emitter.output();
            assert_eq!(asm.matches("__rt_mixed_unbox").count(), 1, "{name}");
            assert_eq!(asm.matches("__rt_incref").count(), 1, "{name}");
            assert_eq!(asm.matches("__rt_decref_mixed").count(), 1, "{name}");
            assert!(
                asm.find("__rt_mixed_unbox").unwrap() < asm.find("__rt_incref").unwrap(),
                "{name}",
            );
            assert!(
                asm.find("__rt_incref").unwrap() < asm.find("__rt_decref_mixed").unwrap(),
                "{name}",
            );
            let preserved_retain = if name == "linux-x86_64" {
                "mov rax, rdi\n    sub rsp, 16\n    mov QWORD PTR [rsp], rax\n    call __rt_incref\n    mov rax, QWORD PTR [rsp]\n    add rsp, 16"
            } else {
                "mov x0, x1\n    str x0, [sp, #-16]!\n    bl __rt_incref\n    ldr x0, [sp], #16"
            };
            assert!(asm.contains(preserved_retain), "{name}: {asm}");
        }
    }

    /// A concrete descriptor string must carry the owner produced by its Mixed cast.
    #[test]
    fn concrete_string_descriptor_results_fail_closed_without_owned_metadata() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let error = emit_unbox_owned_descriptor_result(
                &mut emitter,
                &PhpType::Str,
                Ownership::MaybeOwned,
            )
            .unwrap_err();
            assert!(error.to_string().contains("must own its detached buffer"), "{name}: {error}");
            assert!(emitter.output().is_empty(), "{name}");
        }
    }

    /// Mixed-element array results retain their payload before consuming the descriptor box.
    #[test]
    fn mixed_array_descriptor_results_transfer_container_ownership_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_unbox_owned_descriptor_result(
                &mut emitter,
                &PhpType::Array(Box::new(PhpType::Mixed)),
                Ownership::Owned,
            )
            .unwrap();
            let asm = emitter.output();
            assert_eq!(asm.matches("__rt_mixed_unbox").count(), 1, "{name}");
            assert_eq!(asm.matches("__rt_incref").count(), 1, "{name}");
            assert_eq!(asm.matches("__rt_decref_mixed").count(), 1, "{name}");
            assert!(
                asm.find("__rt_mixed_unbox").unwrap() < asm.find("__rt_incref").unwrap(),
                "{name}",
            );
            assert!(
                asm.find("__rt_incref").unwrap() < asm.find("__rt_decref_mixed").unwrap(),
                "{name}",
            );
        }
    }

    /// Typed containers and callable payloads acquire their owner before the source box is freed.
    #[test]
    fn concrete_heap_descriptor_results_consume_their_box_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for ty in [
                PhpType::Array(Box::new(PhpType::Int)),
                PhpType::AssocArray { key: Box::new(PhpType::Str), value: Box::new(PhpType::Int) },
                PhpType::Callable, PhpType::Iterable,
            ] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_unbox_owned_descriptor_result(&mut emitter, &ty, Ownership::Owned).unwrap();
                let assembly = emitter.output();
                assert_eq!(assembly.matches("__rt_decref_mixed").count(), 1, "{name}: {ty:?}");
                assert!(assembly.find("__rt_mixed_unbox").unwrap()
                    < assembly.find("__rt_decref_mixed").unwrap(), "{name}: {ty:?}");
            }
        }
    }
}
