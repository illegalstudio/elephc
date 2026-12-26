//! Purpose:
//! Array walk, merge, set operations, slice, and splice entry points.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays`.
//!
//! Key details:
//! - Preserves callback ABI, target parity, array storage, and ownership contracts.

use super::*;
use crate::codegen::lower_inst::receiver_place::ReceiverPlace;

/// Lowers `array_walk()` through the callback-driven runtime helper.
pub(crate) fn lower_array_walk(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_walk", 2)?;
    let array = expect_operand(inst, 0)?;
    let callback = expect_operand(inst, 1)?;
    let source_ty = ctx.value_php_type(array)?.codegen_repr();
    if !matches!(
        source_ty,
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Iterable
    ) {
        // FFI objects expose no PHP-visible properties, so php silently walks nothing.
        // Other objects keep the ordinary unsupported-type diagnostic.
        let ffi_object = matches!(
            &source_ty,
            PhpType::Object(name)
                if name.trim_start_matches('\\').eq_ignore_ascii_case("FFI")
                    || name.trim_start_matches('\\').eq_ignore_ascii_case("FFI\\CData")
        );
        if ffi_object {
            return super::type_validation::store_true_builtin_result(ctx, inst);
        }
    }
    if super::boxed_walk::lower_boxed_array_walk(
        ctx,
        inst,
        array,
        callback,
        "array_walk",
        false,
    )? {
        return Ok(());
    }
    let elem_ty = eight_byte_callback_array_element_type(ctx.value_php_type(array)?, "array_walk")?;
    let passes_key = array_walk_passes_key(ctx, callback)?;
    let walk_helper = if passes_key {
        "__rt_array_walk_keyed"
    } else {
        "__rt_array_walk"
    };
    let mut visible = vec![elem_ty.clone()];
    if passes_key {
        visible.push(PhpType::Int);
    }
    match ctx.value_php_type(callback)?.codegen_repr() {
        PhpType::Callable => {
            lower_descriptor_callback_runtime(
                ctx,
                callback,
                visible,
                PhpType::Void,
                |ctx, wrapper_label, env_bytes| {
                    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
                    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
                    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
                    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, wrapper_label);
                    ctx.load_value_to_reg(array, array_arg_reg)?;
                    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
                    abi::emit_call_label(ctx.emitter, walk_helper);
                    Ok(())
                },
            )?;
            store_true_builtin_result(ctx, inst)?;
            return Ok(());
        }
        PhpType::Str => {
            lower_runtime_string_descriptor_callback(
                ctx,
                callback,
                Some(&PhpType::Array(Box::new(elem_ty.clone()))),
                visible,
                PhpType::Void,
                super::super::super::instruction_strict_php_profile(inst),
                "array_walk",
                |ctx, wrapper_label, env_bytes| {
                    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
                    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
                    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
                    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, wrapper_label);
                    ctx.load_value_to_reg(array, array_arg_reg)?;
                    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
                    abi::emit_call_label(ctx.emitter, walk_helper);
                    Ok(())
                },
            )?;
            store_true_builtin_result(ctx, inst)?;
            return Ok(());
        }
        _ if callable_array_method_is_open(ctx, callback, "array_walk callback")? => {
            lower_callable_array_callback_runtime(
                ctx,
                callback,
                visible,
                PhpType::Void,
                "array_walk",
                |ctx, wrapper_label, env_bytes| {
                    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
                    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
                    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
                    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, wrapper_label);
                    ctx.load_value_to_reg(array, array_arg_reg)?;
                    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
                    abi::emit_call_label(ctx.emitter, walk_helper);
                    Ok(())
                },
            )?;
            store_true_builtin_result(ctx, inst)?;
            return Ok(());
        }
        _ => {}
    }
    let callback_binding = static_sort_callback_binding(
        ctx,
        callback,
        "array_walk callback",
        Some(visible.as_slice()),
    )?;
    let env_bytes = reserve_static_callback_env(ctx, callback_binding.env_source)?;
    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &callback_binding.label);
    ctx.load_value_to_reg(array, array_arg_reg)?;
    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
    abi::emit_call_label(ctx.emitter, walk_helper);
    if env_bytes != 0 {
        abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
    }
    store_true_builtin_result(ctx, inst)
}

/// Reports whether this `array_walk` callback declares a parameter for the key.
///
/// A callback whose signature is not visible here still receives the key. The invoker ignores
/// an extra argument, while a one-parameter method wrapper cannot: its capture environment
/// occupies the register the key would use.
fn array_walk_passes_key(ctx: &FunctionContext<'_>, callback: ValueId) -> Result<bool> {
    let recovered = match super::static_callable_array_callback_name(
        ctx,
        callback,
        "array_walk callback",
    )? {
        Some(callback) => Some(callback),
        None => match super::static_callback_name_operand(ctx, callback, "array_walk callback") {
            Ok(callback) => Some(callback),
            Err(_) => None,
        },
    };
    let Some(callback) = recovered else {
        return Ok(true);
    };
    if super::callback_method_is_open(ctx, &callback)? {
        return Ok(true);
    }
    if let Some(callee) = ctx.callable_function_by_name(&callback.name) {
        return Ok(
            callee.params.iter().any(|param| param.variadic)
                || callee.signature.as_ref().is_some_and(|sig| sig.variadic.is_some())
                || callee.params.len() >= 2
        );
    }
    let Some((label, method)) = callback.name.rsplit_once("::") else {
        return Ok(true);
    };
    let class_name = if label.trim_start_matches('\\') == "object" {
        let Some(receiver) = callback.receiver else {
            return Ok(true);
        };
        let PhpType::Object(class_name) = ctx.value_php_type(receiver)?.codegen_repr() else {
            return Ok(true);
        };
        class_name
    } else {
        label.trim_start_matches('\\').to_string()
    };
    let Some(info) = ctx.module.class_infos.get(class_name.trim_start_matches('\\')) else {
        return Ok(true);
    };
    let key = crate::names::php_symbol_key(method);
    let Some(sig) = info.methods.get(&key).or_else(|| info.static_methods.get(&key)) else {
        return Ok(true);
    };
    // A variadic method collects the key; its source ABI has no fixed parameter list to count.
    if sig.variadic.is_some() {
        return Ok(true);
    }
    let source = crate::codegen_support::source_method_adapters::source_visible_signature(sig)
        .map_err(CodegenIrError::unsupported)?;
    Ok(source.params.len() >= 2)
}

/// Merges boxed PHP arrays through layout dispatch, retaining the concrete indexed fast path.
pub(crate) fn lower_array_merge(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_merge", 2)?;
    let first = expect_operand(inst, 0)?;
    let second = expect_operand(inst, 1)?;
    let first_ty = ctx.value_php_type(first)?.codegen_repr();
    let second_ty = ctx.value_php_type(second)?.codegen_repr();
    if matches!(
        first_ty,
        PhpType::Mixed | PhpType::Union(_) | PhpType::AssocArray { .. }
    ) || matches!(
        second_ty,
        PhpType::Mixed | PhpType::Union(_) | PhpType::AssocArray { .. }
    ) {
        return super::boxed_merge::lower_boxed_array_merge(ctx, inst, first, second);
    }
    let elem_ty = compatible_eight_byte_indexed_array_element_type(
        ctx.value_php_type(first)?,
        ctx.value_php_type(second)?,
        "array_merge",
    )?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(first, "x0")?;
            ctx.load_value_to_reg(second, "x1")?;
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(first, "rdi")?;
            ctx.load_value_to_reg(second, "rsi")?;
        }
    }
    abi::emit_call_label(ctx.emitter, array_merge_runtime_helper(&elem_ty));
    // The helper allocates its result through the shared constructor, which leaves the
    // value_type lane empty. Unstamped, every reader treats the merged slots as raw words:
    // merging two heterogeneous arrays produced the right COUNT and printed ADDRESSES.
    crate::codegen::emit_array_value_type_stamp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        &elem_ty,
    );
    store_if_result(ctx, inst)
}

/// Lowers `array_diff()` for two compatible indexed arrays with pointer-sized payload slots.
pub(crate) fn lower_array_diff(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    // PHP preserves the first operand's keys; use the key-preserving hash set operation with
    // the helper's diff mode.
    super::misc_dispatch::lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_diff",
        "__rt_array_intersect_hash",
        Some(1),
    )
}

/// Lowers `array_intersect()`.
///
/// Associative first operands preserve their string and sparse integer keys, so they use the
/// hash helper rather than the indexed slot walker. Indexed operands keep the pointer-slot
/// helpers (including the boxed-Mixed dispatch).
pub(crate) fn lower_array_intersect(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    // PHP preserves the first operand's keys, including sparse integer keys from a packed
    // source. Convert both operands to hashes and use the key-preserving helper.
    super::misc_dispatch::lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_intersect",
        "__rt_array_intersect_hash",
        Some(0),
    )
}

/// Lowers `array_diff_key()`, converting an indexed operand to a hash keyed `0..n-1` so an indexed
/// first argument keeps its surviving keys.
pub(crate) fn lower_array_diff_key(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::misc_dispatch::lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_diff_key",
        "__rt_array_diff_key",
        None,
    )
}

/// Lowers `array_intersect_key()`, converting an indexed operand to a hash keyed `0..n-1` so an
/// indexed first argument keeps its surviving keys.
pub(crate) fn lower_array_intersect_key(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::misc_dispatch::lower_two_hash_arg_builtin(
        ctx,
        inst,
        "array_intersect_key",
        "__rt_array_intersect_key",
        None,
    )
}

/// Lowers `array_slice()` for indexed arrays with pointer-sized payload slots.
///
/// PHP's `bool $preserve_keys = false` renumbers the selected window from zero; a literal `true`
/// keeps the source integer keys instead. A dense indexed array cannot hold a window that does not
/// start at key 0, so the key-preserving form lowers to `__rt_array_slice_to_hash`, which builds an
/// owned hash. For concrete storage the checker guarantees the flag is a literal (it decides the
/// result's static shape), so a non-literal operand can only mean the checker and the backend
/// disagree. A boxed source is dispatched first: its result is the boxed PHP array whatever the
/// flag says, so it reads the flag at runtime (see `lower_mixed_array_slice`).
pub(crate) fn lower_array_slice(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "array_slice", 2, 4)?;
    let array = expect_operand(inst, 0)?;
    if matches!(
        ctx.value_php_type(array)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_mixed_array_slice(ctx, inst);
    }
    let preserve_keys = slice_like_preserve_keys(ctx, inst, "array_slice")?;
    if matches!(
        ctx.value_php_type(array)?.codegen_repr(),
        PhpType::AssocArray { .. }
    ) {
        return lower_hash_slice(ctx, inst, array, preserve_keys);
    }
    if preserve_keys {
        return lower_array_slice_preserve_keys(ctx, inst, array);
    }
    let offset = expect_operand(inst, 1)?;
    let length = slice_like_length_operand(inst)?;
    let source_elem_ty = array_slice_source_element_type(ctx.value_php_type(array)?)?;
    let result_elem_ty =
        result_array_element_type("array_slice", &inst.result_php_type.codegen_repr())?;
    require_array_slice_result_type(&source_elem_ty, &result_elem_ty)?;
    lower_array_slice_call(ctx, array, offset, length, &source_elem_ty)?;
    normalize_indexed_array_result(ctx, "array_slice", &source_elem_ty, &result_elem_ty)?;
    store_if_result(ctx, inst)
}

/// Lowers `array_slice()` over an ASSOCIATIVE receiver, in either `preserve_keys` mode.
///
/// `$offset`/`$length` count positions in insertion order, so the window cannot be addressed by
/// key and `__rt_hash_slice` walks the source instead. One helper serves both modes because they
/// differ by a single per-entry decision: php-src renumbers INTEGER keys when `preserve_keys` is
/// false and leaves string keys alone either way, so the result's key type is the source's in
/// both modes — which is exactly what the checker records.
///
/// Both modes were an explicit `unsupported` diagnostic until issue #683, one from this
/// function's key-preserving sibling and one from `array_slice_source_element_type`.
fn lower_hash_slice(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    preserve_keys: bool,
) -> Result<()> {
    let PhpType::AssocArray { .. } = inst.result_php_type.codegen_repr() else {
        return Err(CodegenIrError::unsupported(format!(
            "array_slice of an associative array into result PHP type {:?}",
            inst.result_php_type
        )));
    };
    let offset = expect_operand(inst, 1)?;
    let length = slice_like_length_operand(inst)?;
    lower_slice_like_args(ctx, array, offset, length, "array_slice")?;
    // The window arguments occupy the first four registers; the mode flag rides in the fifth.
    match ctx.emitter.target.arch {
        Arch::AArch64 => abi::emit_load_int_immediate(
            ctx.emitter,
            "x4",
            i64::from(preserve_keys),
        ),
        Arch::X86_64 => abi::emit_load_int_immediate(
            ctx.emitter,
            "r8",
            i64::from(preserve_keys),
        ),
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_slice");
    store_if_result(ctx, inst)
}

/// Lowers `array_slice()` for an indexed or hash array stored inside a boxed Mixed cell.
///
/// A boxed result (the PHP array type the checker, the fallback, and the callable wrapper give a
/// boxed source) receives whichever storage the slice built, boxed by its runtime heap kind. An
/// `array<mixed>` result only comes from a checked list type whose operand EIR still boxes, such
/// as a call-site-specialized untyped parameter; a hash payload there stays a hash-backed array,
/// which boxing recognizes by its heap kind.
///
/// `$preserve_keys` is read at runtime. The callable wrapper forwards whatever its caller passed,
/// and `call_user_func_array($f, $args)` hides that argument from the checker, so the flag is
/// staged on the temporary stack before the payload dispatch and both payload shapes honor it: a
/// hash hands it to `__rt_hash_slice`, and a list keeps its keys through
/// `__rt_array_slice_to_hash`. That hash can only be carried by a boxed result, so a flag that may
/// be set is refused for any other result type.
pub(super) fn lower_mixed_array_slice(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let offset = expect_operand(inst, 1)?;
    let length = slice_like_length_operand(inst)?;
    let preserve_keys = inst.operands.get(3).copied();
    let result_ty = inst.result_php_type.codegen_repr();
    let boxed_result = matches!(result_ty, PhpType::Mixed | PhpType::Union(_));
    let result_elem_ty = if boxed_result {
        PhpType::Mixed
    } else {
        result_array_element_type("array_slice", &result_ty)?
    };
    // The mixed helper unboxes each sliced element into the requested result layout
    // (`normalize_indexed_array_result`), so a boxed source can feed any typed indexed
    // result. `result_array_element_type` still rejects a result shape the backend cannot
    // represent before any code is emitted.
    let keys_may_be_kept = slice_preserve_keys_may_be_set(ctx, preserve_keys)?;
    if keys_may_be_kept && !boxed_result {
        return Err(CodegenIrError::unsupported(format!(
            "array_slice preserve_keys of a boxed source into result PHP type {:?}",
            inst.result_php_type
        )));
    }
    stage_slice_preserve_keys_flag(ctx, preserve_keys)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_mixed_array_slice_aarch64(
            ctx,
            array,
            offset,
            length,
            &result_elem_ty,
            keys_may_be_kept,
        )?,
        Arch::X86_64 => lower_mixed_array_slice_x86_64(
            ctx,
            array,
            offset,
            length,
            &result_elem_ty,
            keys_may_be_kept,
        )?,
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    if boxed_result {
        emit_box_current_owned_value_as_mixed(
            ctx.emitter,
            &PhpType::Array(Box::new(PhpType::Mixed)),
        );
    }
    store_if_result(ctx, inst)
}

/// Lowers `array_splice()` by mutating an indexed source array and returning removed elements.
///
/// PHP's optional `$replacement` is written into the gap the removal opened, which can make the
/// source array longer than it was. `__rt_array_splice_insert*` grows the payload for that, and a
/// growth relocates the array, so the by-reference receiver is written back a second time after
/// the insertion rather than only after the copy-on-write split.
pub(crate) fn lower_array_splice(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "array_splice", 2, 4)?;
    let array = expect_operand(inst, 0)?;
    if matches!(
        ctx.value_php_type(array)?.codegen_repr(),
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return lower_mixed_array_splice(ctx, inst);
    }
    let offset = expect_operand(inst, 1)?;
    let length = inst.operands.get(2).copied();
    let elem_ty = array_pop_element_type(ctx.value_php_type(array)?)?;
    let replacement =
        SpliceReplacement::resolve(ctx, inst.operands.get(3).copied(), &elem_ty)?;
    let receiver_ty = ctx.value_php_type(array)?;
    let receiver = ReceiverPlace::resolve(ctx, array)?;
    // A reference-cell load borrows the stored array. Keep a separate helper owner so the
    // consuming COW split and the subsequent store-back each retire their own reference.
    let unique = receiver.prepare_ref_cell_consuming_split(ctx, array)?;
    ensure_unique_array_pop_source(ctx, array)?;
    receiver.store_back(ctx, array, &receiver_ty)?;
    if let Some(label) = unique {
        ctx.emitter.label(&label);
    }
    lower_array_splice_call(ctx, array, offset, length, &elem_ty)?;
    emit_splice_replacement_insert(ctx, array, receiver, &receiver_ty, &replacement, &elem_ty)?;
    normalize_array_splice_result(ctx, &elem_ty, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}

/// Lowers `array_splice()` for an indexed array stored inside a boxed Mixed cell.
pub(super) fn lower_mixed_array_splice(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let array = expect_operand(inst, 0)?;
    let offset = expect_operand(inst, 1)?;
    let length = inst.operands.get(2).copied();
    let replacement =
        SpliceReplacement::resolve(ctx, inst.operands.get(3).copied(), &PhpType::Mixed)?;
    super::boxed_mutation::prepare_boxed_array_receiver(ctx, array, "array_splice")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            lower_mixed_array_splice_aarch64(ctx, array, offset, length, &replacement)?
        }
        Arch::X86_64 => {
            lower_mixed_array_splice_x86_64(ctx, array, offset, length, &replacement)?
        }
    }
    normalize_array_splice_result(ctx, &PhpType::Mixed, &inst.result_php_type.codegen_repr())?;
    store_if_result(ctx, inst)
}
