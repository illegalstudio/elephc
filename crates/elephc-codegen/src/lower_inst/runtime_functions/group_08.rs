//! Purpose:
//! Dispatches one bounded group of typed builtin runtime targets.
//!
//! Called from:
//! - `super::lower()` while lowering typed EIR runtime calls.
//!
//! Key details:
//! - Dispatch is by enum identity, never by PHP function-name strings.
//! - Extracted bodies remain thin calls into target-aware backend emitters.

use crate::context::FunctionContext;
use crate::Result;
use elephc_ir::{RuntimeFnId, Instruction};

/// Lowers a target owned by bounded dispatch group 08, or returns `None`.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::TokenizerErrorLocation => Some(
            crate::lower_inst::builtins::tokenizer::lower_error_location(ctx, inst)
        ),
        RuntimeFnId::Sqrt => Some({
            crate::lower_inst::builtins::math::lower_sqrt(ctx, inst)
        }),
        RuntimeFnId::SqrtAddInt => Some({
            crate::lower_inst::builtins::math::lower_sqrt_add_int(ctx, inst)
        }),
        RuntimeFnId::SqrtSumRange => Some({
            crate::lower_inst::builtins::math::lower_sqrt_sum_range(ctx, inst)
        }),
        RuntimeFnId::Tan => Some({
            crate::lower_inst::builtins::math::lower_unary_libm(ctx, inst, "tan")
        }),
        RuntimeFnId::Tanh => Some({
            crate::lower_inst::builtins::math::lower_unary_libm(ctx, inst, "tanh")
        }),
        RuntimeFnId::ElephcCloneOverrideReferenceGuard => Some({
            crate::lower_inst::builtins::clone_with::overrides::lower_reference_override_guard(ctx, inst)
        }),
        RuntimeFnId::ElephcObjectIsEnum => Some({
            crate::lower_inst::builtins::object_props::lower_object_is_enum(ctx, inst)
        }),
        RuntimeFnId::ElephcObjectPropCount => Some({
            crate::lower_inst::builtins::object_props::lower_object_prop_count(ctx, inst)
        }),
        RuntimeFnId::ElephcObjectPropName => Some({
            crate::lower_inst::builtins::object_props::lower_object_prop_name(ctx, inst)
        }),
        RuntimeFnId::ElephcObjectPropValue => Some({
            crate::lower_inst::builtins::object_props::lower_object_prop_value(ctx, inst)
        }),
        RuntimeFnId::ElephcOpcacheRtBlacklistEntry => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_blacklist_entry(
                ctx, inst,
            )
        }),
        RuntimeFnId::ElephcOpcacheRtScriptField => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_script_field(
                ctx, inst,
            )
        }),
        RuntimeFnId::ElephcOpcacheRtScriptPath => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_script_path(
                ctx, inst,
            )
        }),
        RuntimeFnId::ElephcOpcacheRtIsCached => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_path_call(
                ctx, inst, "__elephc_opcache_rt_is_cached",
            )
        }),
        RuntimeFnId::ElephcOpcacheRtDiscard => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_path_call(
                ctx, inst, "__elephc_opcache_rt_discard",
            )
        }),
        RuntimeFnId::ElephcOpcacheRtSoftInvalidate => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_path_call(
                ctx, inst, "__elephc_opcache_rt_soft_invalidate",
            )
        }),
        RuntimeFnId::ElephcOpcacheRtInFileCache => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_path_call(
                ctx, inst, "__elephc_opcache_rt_in_file_cache",
            )
        }),
        RuntimeFnId::ElephcOpcacheRtCompile => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_path_call(
                ctx, inst, "__elephc_opcache_rt_compile",
            )
        }),
        RuntimeFnId::ElephcOpcacheRtReset => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_reset(ctx, inst)
        }),
        RuntimeFnId::ElephcOpcacheRtStat => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_stat(ctx, inst)
        }),
        RuntimeFnId::ElephcOpcacheRtSwap => Some({
            crate::lower_inst::builtins::opcache_runtime::lower_opcache_rt_swap(ctx, inst)
        }),
        RuntimeFnId::ElephcReflectionClassBuild => Some({
            crate::lower_inst::builtins::reflection_class_build::lower_reflection_class_build(ctx, inst)
        }),
        RuntimeFnId::ElephcEvalReflectionClassBuild => Some({
            crate::lower_inst::builtins::reflection_class_build::lower_eval_reflection_class_build(ctx, inst)
        }),
        RuntimeFnId::ElephcPtrIsNull => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_is_null(ctx, inst)
        }),
        RuntimeFnId::ElephcPtrReadString => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_read_string(ctx, inst)
        }),
        RuntimeFnId::ElephcPtrWriteString => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_write_string(ctx, inst)
        }),
        RuntimeFnId::BufferFree => Some({
            crate::lower_inst::builtins::buffers::lower_buffer_free(ctx, inst)
        }),
        RuntimeFnId::BufferLen => Some({
            crate::lower_inst::builtins::buffers::lower_buffer_len(ctx, inst)
        }),
        RuntimeFnId::BufferPtr => Some({
            crate::lower_inst::builtins::buffers::lower_buffer_ptr(ctx, inst)
        }),
        RuntimeFnId::Ptr => Some({
            crate::lower_inst::builtins::pointers::lower_ptr(ctx, inst)
        }),
        RuntimeFnId::PtrGet | RuntimeFnId::ElephcPtrGet => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_get(ctx, inst)
        }),
        RuntimeFnId::PtrIsNull => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_is_null(ctx, inst)
        }),
        RuntimeFnId::PtrNull => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_null(ctx, inst)
        }),
        RuntimeFnId::PtrOffset => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_offset(ctx, inst)
        }),
        RuntimeFnId::PtrRead16 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_read16(ctx, inst)
        }),
        RuntimeFnId::PtrRead32 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_read32(ctx, inst)
        }),
        RuntimeFnId::PtrRead8 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_read8(ctx, inst)
        }),
        RuntimeFnId::PtrReadF32 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_read_f32(ctx, inst)
        }),
        RuntimeFnId::PtrReadF64 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_read_f64(ctx, inst)
        }),
        RuntimeFnId::PtrReadString => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_read_string(ctx, inst)
        }),
        RuntimeFnId::PtrSet => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_set(ctx, inst)
        }),
        RuntimeFnId::PtrSizeof => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_sizeof(ctx, inst)
        }),
        RuntimeFnId::PtrWrite16 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_write16(ctx, inst)
        }),
        RuntimeFnId::PtrWrite32 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_write32(ctx, inst)
        }),
        RuntimeFnId::PtrWrite8 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_write8(ctx, inst)
        }),
        RuntimeFnId::PtrWriteF32 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_write_f32(ctx, inst)
        }),
        RuntimeFnId::PtrWriteF64 => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_write_f64(ctx, inst)
        }),
        RuntimeFnId::PtrWriteString => Some({
            crate::lower_inst::builtins::pointers::lower_ptr_write_string(ctx, inst)
        }),
        RuntimeFnId::ZvalFree | RuntimeFnId::ElephcZvalFree => Some({
            crate::lower_inst::builtins::pointers::lower_zval_free(ctx, inst)
        }),
        RuntimeFnId::ZvalPack | RuntimeFnId::ElephcZvalPack => Some({
            crate::lower_inst::builtins::pointers::lower_zval_pack(ctx, inst)
        }),
        RuntimeFnId::ZvalType => Some({
            crate::lower_inst::builtins::pointers::lower_zval_type(ctx, inst)
        }),
        RuntimeFnId::ZvalUnpack | RuntimeFnId::ElephcZvalUnpack => Some({
            crate::lower_inst::builtins::pointers::lower_zval_unpack(ctx, inst)
        }),
        RuntimeFnId::IteratorApply => Some({
            crate::lower_inst::builtins::spl::lower_iterator_apply(ctx, inst)
        }),
        RuntimeFnId::IteratorCount => Some({
            crate::lower_inst::builtins::spl::lower_iterator_count(ctx, inst)
        }),
        RuntimeFnId::IteratorToArray => Some({
            crate::lower_inst::builtins::spl::lower_iterator_to_array(ctx, inst)
        }),
        RuntimeFnId::SplAutoload => Some({
            crate::lower_inst::builtins::spl::lower_spl_autoload_void(
                    ctx,
                    inst,
                    "spl_autoload",
                )
        }),
        RuntimeFnId::SplAutoloadCall => Some({
            crate::lower_inst::builtins::spl::lower_spl_autoload_void(
                    ctx,
                    inst,
                    "spl_autoload_call",
                )
        }),
        RuntimeFnId::SplAutoloadExtensions => Some({
            crate::lower_inst::builtins::spl::lower_spl_autoload_extensions(ctx, inst)
        }),
        RuntimeFnId::SplAutoloadFunctions => Some({
            crate::lower_inst::builtins::spl::lower_spl_autoload_functions(ctx, inst)
        }),
        RuntimeFnId::SplAutoloadRegister => Some({
            crate::lower_inst::builtins::spl::lower_spl_autoload_bool(
                    ctx,
                    inst,
                    "spl_autoload_register",
                )
        }),
        _ => None,
    }
}
