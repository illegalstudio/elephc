//! Purpose:
//! Lowers ArrayAccess and typed runtime fallback dispatch.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;

/// Lowers high-level runtime fallback casts that Phase 04 can identify by type.
pub(super) fn lower_runtime_call(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if let Some(Immediate::RuntimeCall(target)) = inst.immediate {
        return runtime_calls::lower(ctx, inst, target);
    }
    if inst.operands.len() == 3 && matches!(inst.immediate, Some(Immediate::Data(_))) {
        return lower_property_array_runtime_set(ctx, inst);
    }
    if inst.operands.len() == 1
        && matches!(inst.immediate, Some(Immediate::NominalObject { .. }))
    {
        if let Some(()) = lower_generic_object_nominal_guard(ctx, inst)? {
            return Ok(());
        }
    }
    if inst.operands.len() == 1
        && matches!(
            inst.immediate,
            Some(Immediate::TypeName(_) | Immediate::ParameterType { .. })
        )
    {
        return lower_gradual_union_param_guard(ctx, inst);
    }
    if let Some(()) = try_lower_callable_array_runtime_get(ctx, inst)? {
        return Ok(());
    }
    if let Some(()) = try_lower_array_access_runtime_call(ctx, inst)? {
        return Ok(());
    }
    if inst.operands.len() == 3 {
        if inst.result_php_type.codegen_repr() != PhpType::Void {
            return lower_mixed_array_runtime_get(ctx, inst, false, false);
        }
        return lower_mixed_array_runtime_set(ctx, inst);
    }
    if inst.operands.len() == 2 {
        return lower_binary_runtime_call(ctx, inst);
    }
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::unsupported(format!(
            "runtime_call with {} operands returning PHP type {:?}",
            inst.operands.len(),
            inst.result_php_type
        )));
    }
    let value = expect_operand(inst, 0)?;
    let source_ty = ctx.value_php_type(value)?.codegen_repr();
    if let (PhpType::Object(class_name), PhpType::Str) =
        (&source_ty, inst.result_php_type.codegen_repr())
    {
        let normalized = class_name.trim_start_matches('\\');
        if !object_class_has_tostring(ctx, normalized) {
            emit_value_dynamic_object_to_string(ctx, value)?;
            return store_if_result(ctx, inst);
        }
        emit_object_tostring_call(ctx, value, normalized)?;
        return store_if_result(ctx, inst);
    }
    if source_ty == PhpType::Str && inst.result_php_type.codegen_repr() == PhpType::Callable {
        let result_reg = abi::int_result_reg(ctx.emitter).to_string();
        callables::emit_runtime_string_descriptor_value(
            ctx,
            value,
            &result_reg,
            "callable return",
            crate::strict_php::is_enabled(),
        )?;
        return store_if_result(ctx, inst);
    }
    if matches!(source_ty, PhpType::Array(_))
        && inst.result_php_type.codegen_repr() == PhpType::Callable
    {
        callables::emit_runtime_callable_array_descriptor_value(ctx, value, "callable return")?;
        return store_if_result(ctx, inst);
    }
    if matches!(&source_ty, PhpType::Array(elem) if elem.codegen_repr() == PhpType::Mixed)
        && matches!(
            inst.result_php_type.codegen_repr(),
            PhpType::AssocArray { value, .. } if value.codegen_repr() == PhpType::Mixed
        )
    {
        ctx.load_value_to_result(value)?;
        if ctx.emitter.target.arch == Arch::X86_64 {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the indexed mixed array to the hash conversion helper
        }
        abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
        return store_if_result(ctx, inst);
    }
    if matches!(source_ty, PhpType::AssocArray { .. })
        && matches!(inst.result_php_type.codegen_repr(), PhpType::Array(_))
    {
        // PHP's `array` return boundary accepts both packed and hash-backed storage. Keep the
        // associative pointer and its keys intact; array consumers dispatch on the runtime
        // storage-kind metadata when a statically indexed value is hash-backed.
        ctx.load_value_to_result(value)?;
        return store_if_result(ctx, inst);
    }
    if inst.result_php_type.codegen_repr() == PhpType::Iterable
        && matches!(
            source_ty,
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_) | PhpType::Iterable
        )
    {
        ctx.load_value_to_result(value)?;
        return store_if_result(ctx, inst);
    }
    if source_ty == PhpType::Iterable
        && matches!(
            inst.result_php_type.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        )
    {
        emit_iterable_to_array_contract(ctx, value)?;
        // The EIR result of this conversion is OWNED, and the pointer that reached it is the
        // property's own. Handing it over without a reference let the caller's release free an
        // array the object still points at: `ChainLoader` then read a dead block, and its
        // `is_array($this->loaders)` disagreed with `get_debug_type()` on the same value.
        abi::emit_incref_if_refcounted(ctx.emitter, &inst.result_php_type.codegen_repr());
        return store_if_result(ctx, inst);
    }
    if inst.result_php_type.codegen_repr() == PhpType::TaggedScalar {
        ctx.load_value_to_result(value)?;
        coerce_loaded_value_to_tagged_scalar(ctx, &source_ty)?;
        return store_if_result(ctx, inst);
    }
    if source_ty == PhpType::TaggedScalar
        && inst.result_php_type.codegen_repr() == PhpType::Int
    {
        ctx.load_value_to_result(value)?;
        let null_label = ctx.next_label("nullable_int_param_null");
        let accepted_label = ctx.next_label("nullable_int_param_accepted");
        crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(
            ctx.emitter,
            &null_label,
        );
        abi::emit_jump(ctx.emitter, &accepted_label);
        ctx.emitter.label(&null_label);
        exceptions::emit_type_error(ctx, "Argument must be of type int, null given");
        ctx.emitter.label(&accepted_label);
        return store_if_result(ctx, inst);
    }
    if matches!(source_ty, PhpType::Mixed | PhpType::Union(_)) {
        let result_ty = inst.result_php_type.codegen_repr();
        load_value_to_first_int_arg(ctx, value)?;
        match result_ty {
            PhpType::Str => abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_string"),
            PhpType::Float => abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float"),
            PhpType::Int => abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int"),
            PhpType::Bool => abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool"),
            PhpType::Array(elem) if elem.codegen_repr() == PhpType::Mixed => {
                lower_mixed_to_mixed_indexed_array(ctx)?;
            }
            PhpType::AssocArray { value, .. } if value.codegen_repr() == PhpType::Mixed => {
                lower_mixed_to_mixed_assoc_array(ctx)?;
            }
            // `Never` elements are the EMPTY-array contract: the type names no element storage,
            // so there is nothing to narrow and the plain unbox is exact. A borrowed `?array`
            // parameter cell reaching `??` lands here — `$r = $a ?? ["x", "y"]` — and its payload
            // keeps whatever slots the caller's array already had.
            //
            // Tested through `codegen_repr`, which is where `Never` becomes `Void`. The ELEMENT
            // is still the declared one here: `codegen_repr` on the array above does not recurse
            // into it.
            PhpType::Array(ref elem) if matches!(elem.codegen_repr(), PhpType::Void) => {
                emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
            }
            PhpType::AssocArray { ref value, .. }
                if matches!(value.codegen_repr(), PhpType::Void) =>
            {
                emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
            }
            // A pointer element contract converts boxed slots instead of refusing them: a null or
            // integer cell is exactly what a `?ptr<T>` word encodes, so `ReflectionProperty::
            // setValue()` or any Mixed array bound to `array<ptr<T>|null>` keeps working.
            // `__rt_array_to_pointer_words` consumes the owned unbox and returns the owner.
            PhpType::Array(ref elem) if matches!(elem.codegen_repr(), PhpType::Pointer(_)) => {
                emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
                if ctx.emitter.target.arch == Arch::X86_64 {
                    ctx.emitter.instruction("mov rdi, rax");                    // pass the owned array to the pointer-word conversion
                }
                abi::emit_call_label(ctx.emitter, "__rt_array_to_pointer_words");
            }
            // A TYPED element contract is met by unboxing only when the payload's slots are
            // already raw, and whether they are is a RUNTIME property — the array's own
            // value_type tag — not something the types here can decide.
            //
            // Both shapes reach this arm with identical IR. `array_pop` on an
            // `array<array<int>>` boxes a real `array<int>` whose slots are raw, so unboxing is
            // exact and `function f(array $a): array { return array_pop($a); }` must compile.
            // `array_map` used to box an array whose slots were themselves boxed cells, and the
            // first element read under an `array<int>` contract then yielded the CELL POINTER —
            // `echo c([1,2,3])[0]` printed a pointer where php prints 1.
            //
            // So the check is emitted rather than decided: unbox, then read the tag, and fatal
            // only when the payload really does carry boxed slots. A static refusal was tried
            // first and rejected correct programs; a silent unbox printed pointers. This is the
            // one answer that does neither.
            PhpType::Array(_) => {
                emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
                emit_boxed_element_slots_fatal_guard(ctx);
            }
            // The associative form keeps the plain unbox: its value_type lives in the hash
            // header rather than the indexed-array kind word, and no builtin has been measured
            // handing a boxed-value hash to a typed-value contract. Adding the guard here would
            // mean reading a header this function has no test for.
            PhpType::AssocArray { .. } => {
                emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
            }
            PhpType::Callable | PhpType::Iterable | PhpType::Object(_) => {
                emit_unbox_mixed_to_owned_refcounted_result(ctx, &result_ty);
                if let Some(tag) = concrete_element_value_tag(&result_ty) {
                    let list = matches!(result_ty, PhpType::Array(_));
                    emit_unbox_container_values(ctx, tag, list);
                }
            }
            other => {
                return Err(CodegenIrError::unsupported(format!(
                    "runtime_call from PHP type {:?} to PHP type {:?}",
                    source_ty, other
                )))
            }
        }
        return store_if_result(ctx, inst);
    }
    Err(CodegenIrError::unsupported(format!(
        "runtime_call from PHP type {:?} to PHP type {:?}",
        source_ty, inst.result_php_type
    )))
}

/// Returns the runtime value tag of a typed array's elements when a boxed-Mixed element cell
/// must be unboxed before the destination reads it, or `None` when the destination reads Mixed
/// cells itself (or keeps a representation that cannot be rewritten in place).
fn concrete_element_value_tag(result_ty: &PhpType) -> Option<i64> {
    let element = match result_ty {
        PhpType::Array(element) => element.codegen_repr(),
        PhpType::AssocArray { value, .. } => value.codegen_repr(),
        _ => return None,
    };
    match element {
        PhpType::Int => Some(0),
        PhpType::Float => Some(2),
        PhpType::Bool => Some(3),
        PhpType::Array(_) => Some(4),
        PhpType::AssocArray { .. } => Some(5),
        PhpType::Object(_) => Some(6),
        _ => None,
    }
}

/// Unboxes the element cells of the container in the result register into the concrete
/// representation `tag` names.
///
/// A Mixed value can carry an array whose elements are Mixed cells while the checker proved a
/// concrete element type: `array_map()` over an untyped `array` property keeps a Mixed result slot
/// and widens every entry, and a caller typed `array<Foo>` then read each cell pointer as the
/// object itself. `__rt_array_unbox_values` leaves already-concrete containers untouched.
///
/// The same `array_map()` preserves its source keys, so its result is hash storage even for a
/// list source; a list destination iterates packed slots, and `foreach` over the typed result
/// read hash entries as slots. A `list` destination therefore also gets a list-shaped hash back
/// in packed storage -- the same PHP value.
fn emit_unbox_container_values(ctx: &mut FunctionContext<'_>, tag: i64, list: bool) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x1", tag);
            abi::emit_load_int_immediate(ctx.emitter, "x2", i64::from(list));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the unboxed container to the narrowing helper
            abi::emit_load_int_immediate(ctx.emitter, "rsi", tag);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", i64::from(list));
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_unbox_values");
}

/// Narrows an `iterable` value to the `array` half of that hint, or throws php's `TypeError`.
///
/// `iterable` is `array|Traversable` and keeps one representation for both: a raw heap pointer
/// whose kind tag says which it is. An `array` destination accepts only the first half, so the
/// pointer passes through when the tag says indexed array or hash and raises the error php raises
/// otherwise -- it does not guess. `twig/twig`'s `ChainLoader::getLoaders(): array` returns
/// `private iterable $loaders` after converting it with `iterator_to_array()`, so the tag is an
/// array every time the guard above it did its job, and the throw stands where php's would.
fn emit_iterable_to_array_contract(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    let done = ctx.next_label("iterable_to_array_done");
    let array_like = ctx.next_label("iterable_to_array_ok");
    let not_array = ctx.next_label("iterable_to_array_throw");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.load_value_to_reg(value, "x0")?;
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // a null container has no kind tag and passes through
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp x0, #2");                              // heap kind 2 is an indexed array
            ctx.emitter.instruction(&format!("b.eq {}", array_like));
            ctx.emitter.instruction("cmp x0, #3");                              // heap kind 3 is a hash
            ctx.emitter.instruction(&format!("b.ne {}", not_array));
            ctx.emitter.label(&array_like);
            abi::emit_pop_reg(ctx.emitter, "x0");                               // restore the container pointer as the result
            ctx.emitter.instruction(&format!("b {}", done));
            ctx.emitter.label(&not_array);
            abi::emit_pop_reg(ctx.emitter, "x0");                               // keep the stack balanced before the throw
        }
        Arch::X86_64 => {
            ctx.load_value_to_reg(value, "rax")?;
            ctx.emitter.instruction("test rax, rax");                           // a null container has no kind tag and passes through
            ctx.emitter.instruction(&format!("je {}", done));
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
            ctx.emitter.instruction("cmp rax, 2");                              // heap kind 2 is an indexed array
            ctx.emitter.instruction(&format!("je {}", array_like));
            ctx.emitter.instruction("cmp rax, 3");                              // heap kind 3 is a hash
            ctx.emitter.instruction(&format!("jne {}", not_array));
            ctx.emitter.label(&array_like);
            abi::emit_pop_reg(ctx.emitter, "rax");                              // restore the container pointer as the result
            ctx.emitter.instruction(&format!("jmp {}", done));
            ctx.emitter.label(&not_array);
            abi::emit_pop_reg(ctx.emitter, "rax");                              // keep the stack balanced before the throw
        }
    }
    exceptions::emit_type_error(
        ctx,
        "Return value must be of type array, Traversable returned",
    );
    ctx.emitter.label(&done);
    Ok(())
}

/// Lowers an indexed read from a callable proven array-shaped by control flow. Callable arrays
/// use a compact descriptor at runtime, so index zero reconstructs the object/class receiver and
/// index one reconstructs the method-name string as boxed Mixed values.
fn try_lower_callable_array_runtime_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<Option<()>> {
    if inst.result.is_none() || inst.operands.len() != 3 {
        return Ok(None);
    }
    let receiver = inst.operands[0];
    if ctx.value_php_type(receiver)?.codegen_repr() != PhpType::Callable {
        return Ok(None);
    }
    let index = inst.operands[1];
    if ctx.value_php_type(index)?.codegen_repr() != PhpType::Int {
        return Err(CodegenIrError::unsupported(
            "callable array access with non-integer index",
        ));
    }

    let descriptor_reg = abi::nested_call_reg(ctx.emitter);
    let index_reg = abi::secondary_scratch_reg(ctx.emitter);
    ctx.load_value_to_result(receiver)?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    ctx.load_value_to_result(index)?;
    ctx.emitter.instruction(&format!(
        "mov {}, {}",
        index_reg,
        abi::int_result_reg(ctx.emitter)
    ));
    abi::emit_pop_reg(ctx.emitter, descriptor_reg);

    let receiver_label = ctx.next_label("callable_array_receiver");
    let method_label = ctx.next_label("callable_array_method");
    let static_receiver_label = ctx.next_label("callable_array_static_receiver");
    let object_receiver_label = ctx.next_label("callable_array_object_receiver");
    let null_label = ctx.next_label("callable_array_missing_index");
    let done_label = ctx.next_label("callable_array_index_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {}, #0", index_reg));
            ctx.emitter.instruction(&format!("b.eq {}", receiver_label));
            ctx.emitter.instruction(&format!("cmp {}, #1", index_reg));
            ctx.emitter.instruction(&format!("b.eq {}", method_label));
            ctx.emitter.instruction(&format!("b {}", null_label));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {}, 0", index_reg));
            ctx.emitter.instruction(&format!("je {}", receiver_label));
            ctx.emitter.instruction(&format!("cmp {}, 1", index_reg));
            ctx.emitter.instruction(&format!("je {}", method_label));
            ctx.emitter.instruction(&format!("jmp {}", null_label));
        }
    }

    ctx.emitter.label(&receiver_label);
    let invocation_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(
        ctx.emitter,
        invocation_reg,
        descriptor_reg,
        callable_descriptor::CALLABLE_DESC_INVOCATION_OFFSET,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr {}, [{}]", index_reg, invocation_reg));
            ctx.emitter.instruction(&format!(
                "cmp {}, #{}",
                index_reg,
                callable_descriptor::CallableDescriptorShape::InstanceMethod as u64
            ));
            ctx.emitter
                .instruction(&format!("b.eq {}", object_receiver_label));
            ctx.emitter.instruction(&format!(
                "cmp {}, #{}",
                index_reg,
                callable_descriptor::CallableDescriptorShape::StaticMethod as u64
            ));
            ctx.emitter
                .instruction(&format!("b.eq {}", static_receiver_label));
            ctx.emitter.instruction(&format!("b {}", null_label));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov {}, QWORD PTR [{}]", index_reg, invocation_reg));
            ctx.emitter.instruction(&format!(
                "cmp {}, {}",
                index_reg,
                callable_descriptor::CallableDescriptorShape::InstanceMethod as u64
            ));
            ctx.emitter
                .instruction(&format!("je {}", object_receiver_label));
            ctx.emitter.instruction(&format!(
                "cmp {}, {}",
                index_reg,
                callable_descriptor::CallableDescriptorShape::StaticMethod as u64
            ));
            ctx.emitter
                .instruction(&format!("je {}", static_receiver_label));
            ctx.emitter.instruction(&format!("jmp {}", null_label));
        }
    }

    ctx.emitter.label(&object_receiver_label);
    abi::emit_load_from_address(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        descriptor_reg,
        callable_descriptor::CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET,
    );
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Object(String::new()));
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&static_receiver_label);
    emit_callable_invocation_string(ctx, invocation_reg, 8);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&method_label);
    abi::emit_load_from_address(
        ctx.emitter,
        invocation_reg,
        descriptor_reg,
        callable_descriptor::CALLABLE_DESC_INVOCATION_OFFSET,
    );
    emit_callable_invocation_string(ctx, invocation_reg, 24);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Void);
    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)?;
    Ok(Some(()))
}

/// Loads one pointer/length string pair from a callable invocation metadata record.
fn emit_callable_invocation_string(
    ctx: &mut FunctionContext<'_>,
    invocation_reg: &str,
    offset: usize,
) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_load_from_address(ctx.emitter, ptr_reg, invocation_reg, offset);
    abi::emit_load_from_address(ctx.emitter, len_reg, invocation_reg, offset + 8);
}

/// Validates a boxed argument's active runtime tag against its declared union parameter.
fn lower_gradual_union_param_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let (type_name, strict_types) = match inst.immediate {
        Some(Immediate::TypeName(type_name)) => (type_name, true),
        Some(Immediate::ParameterType { name, strict_types }) => (name, strict_types),
        _ => {
            return Err(CodegenIrError::invalid_module(
                "gradual union parameter guard is missing its declared type name",
            ));
        }
    };
    let declared_name = ctx
        .module
        .data
        .strings
        .get(type_name.as_raw() as usize)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("type-name data", type_name.as_raw()))?;
    let accepted_tags = gradual_union_param_tags(&inst.result_php_type, strict_types).ok_or_else(|| {
        CodegenIrError::invalid_module(format!(
            "unsupported gradual union parameter guard for PHP type {:?}",
            inst.result_php_type
        ))
    })?;
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let accepted_label = ctx.next_label("gradual_union_param_accepted");
    let wrong_tag_label = ctx.next_label("gradual_union_param_wrong_tag");
    for tag in accepted_tags {
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp x0, #{}", tag));          // compare the active Mixed tag with one declared union member
                ctx.emitter.instruction(&format!("b.eq {}", accepted_label));   // accept the original boxed value when this member matches
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp rax, {}", tag));          // compare the active Mixed tag with one declared union member
                ctx.emitter.instruction(&format!("je {}", accepted_label));     // accept the original boxed value when this member matches
            }
        }
    }
    abi::emit_jump(ctx.emitter, &wrong_tag_label);
    super::builtins::arrays::union_type_guard::emit_mixed_wrong_tag_type_error_dispatch(
        ctx,
        &wrong_tag_label,
        &|given| {
            // A return guard carries its whole message prefix ("f(): Return value must be of
            // type array, ") instead of a bare type name.
            if declared_name.contains("(): Return value must be of type ") {
                format!("{}{} returned", declared_name, given)
            } else {
                format!("Argument must be of type {}, {} given", declared_name, given)
            }
        },
    );
    ctx.emitter.label(&accepted_label);
    ctx.load_value_to_result(value)?;                                          // keep the caller's original boxed union representation
    store_if_result(ctx, inst)
}

/// Returns the stable Mixed tags accepted by a scalar/null/array union parameter.
fn gradual_union_param_tags(ty: &PhpType, strict_types: bool) -> Option<Vec<i64>> {
    let PhpType::Union(members) = ty else {
        return None;
    };
    if !strict_types
        && members.len() == 2
        && members.iter().any(|member| matches!(member, PhpType::Str))
        && members.iter().any(|member| matches!(member, PhpType::Void))
    {
        // In coercive mode PHP accepts scalar values and Stringable objects for ?string.
        // Resources and arrays remain a TypeError; the subsequent Mixed string cast handles
        // accepted runtime forms and preserves null on its own branch.
        return Some(vec![0, 1, 2, 3, 6, 8]);
    }
    let mut tags = Vec::new();
    for member in members {
        let member_tags: &[i64] = match member {
            PhpType::Int => &[0],
            PhpType::Str => &[1],
            PhpType::Float => &[2],
            PhpType::Bool => &[3],
            PhpType::Array(_) | PhpType::AssocArray { .. } => &[4, 5],
            PhpType::Void => &[8],
            _ => return None,
        };
        for tag in member_tags {
            if !tags.contains(tag) {
                tags.push(*tag);
            }
        }
    }
    Some(tags)
}

/// The other instantiations of the template a `Name<Args>` boundary names.
///
/// php has no generics: its boundary is the bare class, which every instance passes whatever
/// arguments the program gave it. The checker already judged the arguments, so the run-time guard
/// erases them and accepts any instantiation of the same template.
fn erased_instantiation_targets(ctx: &FunctionContext<'_>, target_name: &str) -> Vec<(u64, i64)> {
    let Some((template, _)) = target_name.split_once('<') else {
        return Vec::new();
    };
    let template = template.trim_start_matches('\\');
    let mut targets: Vec<(u64, i64)> = ctx
        .module
        .class_infos
        .keys()
        .filter(|name| {
            !name.eq_ignore_ascii_case(target_name.trim_start_matches('\\'))
                && name
                    .split_once('<')
                    .is_some_and(|(other, _)| other.trim_start_matches('\\').eq_ignore_ascii_case(template))
        })
        .filter_map(|name| objects::classify_named_target(ctx, name))
        .collect();
    targets.sort_unstable();
    targets
}

/// Guards an object payload against a named class or interface boundary.
fn lower_generic_object_nominal_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<Option<()>> {
    let value = expect_operand(inst, 0)?;
    let source_ty = ctx.value_php_type(value)?.codegen_repr();
    if !matches!(source_ty, PhpType::Object(_) | PhpType::Mixed | PhpType::Union(_)) {
        return Ok(None);
    }
    let Some(Immediate::NominalObject { target, boundary }) = inst.immediate else {
        return Ok(None);
    };
    let target_name = ctx
        .module
        .data
        .class_names
        .get(target.as_raw() as usize)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("class data", target.as_raw()))?;
    if let PhpType::Object(source_name) = &source_ty {
        if php_symbol_key(source_name) == php_symbol_key(&target_name) {
            ctx.load_value_to_result(value)?;
            store_nominal_object_result(ctx, inst, &source_ty)?;
            return Ok(Some(()));
        }
    }
    let target_metadata = objects::classify_named_target(ctx, &target_name);
    if matches!(source_ty, PhpType::Mixed | PhpType::Union(_)) {
        return lower_gradual_object_nominal_guard(
            ctx,
            inst,
            value,
            &target_name,
            target_metadata,
            boundary,
        )
        .map(Some);
    }
    let message = nominal_object_type_error_message(boundary, &target_name, false, "object");
    let source_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let accepted = ctx.next_label("generic_object_boundary_accepted");
    // An object an interpreter context created carries the generic wrapper as its native header,
    // so the matcher below sees `stdClass` and refuses it for every interface or class it
    // implements. The bridge's ownership table answers first, exactly as the gradual boundary and
    // `instanceof` already do: `$this->tags = new ArrayCollection()` in a compiled entity died
    // with "Cannot assign object to property of type Collection" when `ArrayCollection` was a
    // class left to the runtime autoloader. The bridge also knows targets the compiled program
    // has no metadata for, so the unresolved-target refusal below comes after it.
    if ctx.module.required_runtime_features.eval_bridge && !ctx.module.no_interpreter {
        let eval_matched = ctx.next_label("generic_object_boundary_eval_matched");
        let eval_definite_no = ctx.next_label("generic_object_boundary_eval_definite_no");
        let native_fallback = ctx.next_label("generic_object_boundary_native_fallback");
        super::builtins::emit_eval_object_is_a_named_fallback(
            ctx,
            value,
            &target_name,
            &eval_matched,
            &native_fallback,
            &eval_definite_no,
        )?;
        ctx.emitter.label(&eval_matched);
        ctx.load_value_to_reg(value, source_reg)?;
        abi::emit_push_reg(ctx.emitter, source_reg);
        abi::emit_jump(ctx.emitter, &accepted);
        ctx.emitter.label(&eval_definite_no);
        exceptions::emit_type_error(ctx, &message);
        ctx.emitter.label(&native_fallback);
    }
    if let Some((target_id, target_kind)) = target_metadata {
        ctx.load_value_to_reg(value, source_reg)?;
        abi::emit_push_reg(ctx.emitter, source_reg);
        objects::emit_match_call(ctx, target_id, target_kind, "__rt_exception_matches");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbnz x0, {}", accepted));     // accept a runtime object matching the nominal return contract
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // test the nominal object matcher result
                ctx.emitter.instruction(&format!("jne {}", accepted));          // accept a runtime object matching the nominal return contract
            }
        }
        for (other_id, other_kind) in erased_instantiation_targets(ctx, &target_name) {
            ctx.load_value_to_reg(value, source_reg)?;
            objects::emit_match_call(ctx, other_id, other_kind, "__rt_exception_matches");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cbnz x0, {}", accepted));     // another instantiation of the same template: php sees the same class
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("test rax, rax");                   // test the erased-instantiation matcher result
                    ctx.emitter.instruction(&format!("jne {}", accepted));      // another instantiation of the same template: php sees the same class
                }
            }
        }
        abi::emit_pop_reg(ctx.emitter, source_reg);
    }
    // An unresolved nominal declaration can name an optional runtime type that is not part of the
    // compiled program. The exact-name case was accepted above, and the bridge was asked; any
    // other statically known object cannot be proven compatible without inventing hierarchy
    // metadata.
    exceptions::emit_type_error(ctx, &message);
    ctx.emitter.label(&accepted);
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    store_nominal_object_result(ctx, inst, &source_ty)?;
    Ok(Some(()))
}

/// Boxes a raw nominal object when the boundary result uses the Mixed representation, then stores
/// the value in the instruction result slot.
fn store_nominal_object_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    source_ty: &PhpType,
) -> Result<()> {
    if matches!(inst.result_php_type.codegen_repr(), PhpType::Mixed)
        && matches!(source_ty.codegen_repr(), PhpType::Object(_))
    {
        emit_box_current_value_as_mixed(ctx.emitter, source_ty);
    } else if matches!(source_ty.codegen_repr(), PhpType::Object(_))
        && matches!(inst.result_php_type.codegen_repr(), PhpType::Object(_))
    {
        // The nominal guard forwards a borrowed local-object payload, while its EIR result is
        // declared owned and may be consumed by a property store, argument boundary, or return.
        // Materialize that owner before the caller transfers or releases the result.
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_call_label(ctx.emitter, "__rt_incref");
        abi::emit_pop_reg(ctx.emitter, result_reg);
    }
    store_if_result(ctx, inst)
}

/// Validates a boxed gradual return against a nullable or non-null named object declaration.
fn lower_gradual_object_nominal_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: ValueId,
    target_name: &str,
    target_metadata: Option<(u64, i64)>,
    boundary: NominalObjectBoundary,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let object_label = ctx.next_label("gradual_object_boundary_object");
    let wrong_tag_label = ctx.next_label("gradual_object_boundary_wrong_tag");
    let accepted_label = ctx.next_label("gradual_object_boundary_accepted");
    let accepts_null = match &*inst.result_php_type {
        PhpType::Union(members) => members
            .iter()
            .any(|member| matches!(member, PhpType::Void | PhpType::Never)),
        PhpType::Void | PhpType::Never => true,
        _ => false,
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #6");                              // runtime tag 6 = object
            ctx.emitter.instruction(&format!("b.eq {}", object_label));
            if accepts_null {
                ctx.emitter.instruction("cmp x0, #8");                          // runtime tag 8 = null
                ctx.emitter.instruction(&format!("b.eq {}", accepted_label));
            }
            ctx.emitter.instruction(&format!("b {}", wrong_tag_label));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 6");                              // runtime tag 6 = object
            ctx.emitter.instruction(&format!("je {}", object_label));
            if accepts_null {
                ctx.emitter.instruction("cmp rax, 8");                          // runtime tag 8 = null
                ctx.emitter.instruction(&format!("je {}", accepted_label));
            }
            ctx.emitter.instruction(&format!("jmp {}", wrong_tag_label));
        }
    }
    super::builtins::arrays::union_type_guard::emit_mixed_wrong_tag_type_error_dispatch(
        ctx,
        &wrong_tag_label,
        &|given| nominal_object_type_error_message(boundary, target_name, accepts_null, given),
    );

    ctx.emitter.label(&object_label);
    let definite_no_label = ctx.next_label("gradual_object_boundary_eval_definite_no");
    if ctx.module.required_runtime_features.eval_bridge && !ctx.module.no_interpreter {
        let native_fallback_label = ctx.next_label("gradual_object_boundary_native_fallback");
        super::builtins::emit_eval_object_is_a_named_fallback(
            ctx,
            value,
            target_name,
            &accepted_label,
            &native_fallback_label,
            &definite_no_label,
        )?;
        ctx.emitter.label(&native_fallback_label);
        // The bridge call clobbered every caller-saved register, the unboxed payload with them:
        // reload and unbox the cell again so the native matcher reads the object, not whatever
        // the bridge left in the payload register. An interpreted object the bridge said is not
        // a `target` (an `EInner` handed to a property inferred as `Inner`) used to fall through
        // here with garbage in the register and fault in `__rt_exception_matches`; it is now
        // matched by its class id like any object and rejected with a TypeError.
        ctx.load_value_to_result(value)?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    }
    if let Some((target_id, target_kind)) = target_metadata {
        match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.emitter.instruction("mov x0, x1"),             // pass the unboxed object payload to the nominal matcher
            Arch::X86_64 => {}                                                   // the unboxed object payload is already in rdi
        }
        objects::emit_match_call(ctx, target_id, target_kind, "__rt_exception_matches");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbnz x0, {}", accepted_label)); // accept an object matching the declared class or interface
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // test the nominal object matcher result
                ctx.emitter.instruction(&format!("jne {}", accepted_label));    // accept an object matching the declared class or interface
            }
        }
        for (other_id, other_kind) in erased_instantiation_targets(ctx, target_name) {
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            if ctx.emitter.target.arch == Arch::AArch64 {
                ctx.emitter.instruction("mov x0, x1");                          // pass the unboxed object payload to the erased-instantiation matcher
            }
            objects::emit_match_call(ctx, other_id, other_kind, "__rt_exception_matches");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cbnz x0, {}", accepted_label)); // another instantiation of the same template: php sees the same class
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("test rax, rax");                   // test the erased-instantiation matcher result
                    ctx.emitter.instruction(&format!("jne {}", accepted_label)); // another instantiation of the same template: php sees the same class
                }
            }
        }
    }
    ctx.emitter.label(&definite_no_label);
    let message = nominal_object_type_error_message(
        boundary,
        target_name,
        accepts_null,
        "object",
    );
    exceptions::emit_type_error(ctx, &message);

    ctx.emitter.label(&accepted_label);
    ctx.load_value_to_result(value)?;                                          // reload the original boxed object-or-null source after matcher calls
    if matches!(inst.result_php_type.codegen_repr(), PhpType::Object(_)) {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        let payload_reg = mixed_unbox_low_payload_reg(ctx);
        let result_reg = abi::int_result_reg(ctx.emitter);
        // The retain helper consumes the value register, not the first C argument register.
        // Retaining the tag instead frees the object when the source Mixed box is released.
        if payload_reg != result_reg {
            abi::emit_reg_move(ctx.emitter, result_reg, payload_reg);
        }
        abi::emit_push_reg(ctx.emitter, result_reg);
        abi::emit_call_label(ctx.emitter, "__rt_incref");
        abi::emit_pop_reg(ctx.emitter, result_reg);
    }
    store_if_result(ctx, inst)
}

/// Formats the PHP-facing type error for a nominal object parameter, property, or return guard.
fn nominal_object_type_error_message(
    boundary: NominalObjectBoundary,
    target_name: &str,
    accepts_null: bool,
    given: &str,
) -> String {
    let declared_name = if accepts_null {
        format!("{}|null", target_name)
    } else {
        target_name.to_string()
    };
    match boundary {
        NominalObjectBoundary::Parameter => {
            format!("Argument must be of type {}, {} given", declared_name, given)
        }
        NominalObjectBoundary::Property => {
            format!("Cannot assign {} to property of type {}", given, declared_name)
        }
        NominalObjectBoundary::Return => {
            format!("Return value must be of type {}, {} returned", declared_name, given)
        }
    }
}

/// Lowers generic EIR runtime calls that represent PHP `ArrayAccess` object indexing.
///
/// Subscript reads carry a trailing warn-on-missing flag that only the boxed-`Mixed`
/// runtime reader consumes, so operand count alone no longer separates a read from
/// `offsetSet`. Reads are identified structurally instead: subscript writes lower
/// through `emit_void` and carry no result value, while reads always produce one.
/// The flag operand is stripped before dispatch so `offsetGet` keeps its
/// single-argument PHP signature.
pub(super) fn try_lower_array_access_runtime_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<Option<()>> {
    let Some(receiver) = inst.operands.first().copied() else {
        return Ok(None);
    };
    let receiver_ty = ctx.raw_value_php_type(receiver)?;
    let Some(dispatch) = array_access_runtime_dispatch(ctx, &receiver_ty) else {
        return Ok(None);
    };
    // A result value marks a subscript read: `$obj[$k] = v` and `$obj[] = v` lower
    // through `emit_void`. Keying off the result PHP type instead would misread a
    // read whose declared `offsetGet` return type has no runtime representation.
    let is_read = inst.result.is_some();
    let method_name = match inst.operands.len() {
        2 if is_read => "offsetGet",
        2 => "append",
        3 if is_read => "offsetGet",
        3 => "offsetSet",
        _ => return Ok(None),
    };
    // Drop the read's warn-on-missing operand before argument materialization:
    // `offsetGet($offset)` takes one argument, and the shared method-call
    // lowerers resolve arity straight from `inst.operands`.
    let read_without_warning_flag;
    let inst = if is_read && inst.operands.len() == 3 {
        read_without_warning_flag = Instruction {
            operands: inst.operands[..2].to_vec().into(),
            ..inst.clone()
        };
        &read_without_warning_flag
    } else {
        inst
    };
    match dispatch {
        ArrayAccessRuntimeDispatch::Concrete(class_name) => {
            let native_operation = match method_name {
                "offsetGet" => Some(elephc_builtin_contract::ObjectDimension::Get),
                "offsetSet" => Some(elephc_builtin_contract::ObjectDimension::Set),
                "append" => Some(elephc_builtin_contract::ObjectDimension::Append),
                _ => None,
            };
            let native_method = native_operation.and_then(|op|
                crate::types::builtin_classes::native_dimension_method(&class_name, op, &ctx.module.class_infos));
            let concrete_method =
                if let Some(method) = native_method { method }
                else if method_name == "append" && is_spl_doubly_linked_list_family(&class_name) {
                    "push"
                } else {
                    method_name
                };
            if let Some(intrinsic) = runtime_backed_instance_intrinsic(&class_name, concrete_method)
            {
                lower_instance_runtime_intrinsic(
                    ctx,
                    inst,
                    &class_name,
                    concrete_method,
                    intrinsic,
                )?;
            } else {
                lower_runtime_object_method_call(ctx, inst, &class_name, concrete_method)?;
            }
        }
        ArrayAccessRuntimeDispatch::Interface {
            boxed_receiver: false,
        } => {
            lower_interface_method_call(ctx, inst, "ArrayAccess", method_name)?;
        }
        ArrayAccessRuntimeDispatch::Interface {
            boxed_receiver: true,
        } => {
            lower_boxed_array_access_interface_call(ctx, inst, method_name)?;
        }
    }
    Ok(Some(()))
}

/// Returns true when a concrete class uses the SPL doubly-linked-list append helper.
pub(super) fn is_spl_doubly_linked_list_family(class_name: &str) -> bool {
    matches!(class_name, "SplDoublyLinkedList" | "SplStack" | "SplQueue")
}

/// Selects the ArrayAccess runtime dispatch strategy for a receiver type.
pub(super) fn array_access_runtime_dispatch(
    ctx: &FunctionContext<'_>,
    receiver_ty: &PhpType,
) -> Option<ArrayAccessRuntimeDispatch> {
    match receiver_ty {
        PhpType::Object(class_name) => {
            let normalized = class_name.trim_start_matches('\\');
            if interface_satisfies_interface(ctx, normalized, "ArrayAccess") {
                return Some(ArrayAccessRuntimeDispatch::Interface {
                    boxed_receiver: false,
                });
            }
            if class_implements_interface(ctx, normalized, "ArrayAccess")
                || crate::types::builtin_classes::has_native_dimensions(normalized, &ctx.module.class_infos) {
                return Some(ArrayAccessRuntimeDispatch::Concrete(normalized.to_string()));
            }
            None
        }
        PhpType::Union(members) if union_satisfies_array_access(ctx, members) => {
            Some(ArrayAccessRuntimeDispatch::Interface {
                boxed_receiver: true,
            })
        }
        _ => None,
    }
}

/// Returns true when all non-null union arms are ArrayAccess-compatible objects.
pub(super) fn union_satisfies_array_access(ctx: &FunctionContext<'_>, members: &[PhpType]) -> bool {
    let mut saw_object = false;
    for member in members {
        match member {
            PhpType::Void | PhpType::Never => {}
            PhpType::Object(class_name) => {
                if !object_name_satisfies_interface(ctx, class_name, "ArrayAccess") {
                    return false;
                }
                saw_object = true;
            }
            _ => return false,
        }
    }
    saw_object
}

/// Returns true when a class or interface name satisfies the requested interface.
pub(super) fn object_name_satisfies_interface(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    interface_name: &str,
) -> bool {
    let normalized = class_name.trim_start_matches('\\');
    interface_satisfies_interface(ctx, normalized, interface_name)
        || class_implements_interface(ctx, normalized, interface_name)
}

/// Lowers ArrayAccess on a boxed union receiver through runtime interface metadata.
pub(super) fn lower_boxed_array_access_interface_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    method_name: &str,
) -> Result<()> {
    let (interface_name, method_key, callee_sig) =
        resolve_interface_call_signature(ctx, "ArrayAccess", method_name, inst.operands.len())?;
    let receiver = expect_operand(inst, 0)?;
    let receiver_ty = PhpType::Object(interface_name.clone());
    let mut param_types = Vec::with_capacity(callee_sig.params.len() + 1);
    param_types.push(receiver_ty.clone());
    param_types.extend(callee_sig.params.iter().map(|(_, ty)| ty.codegen_repr()));
    let mut ref_params = Vec::with_capacity(callee_sig.ref_params.len() + 1);
    ref_params.push(false);
    ref_params.extend(callee_sig.ref_params.iter().copied());

    ctx.load_value_to_result(receiver)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let receiver_reg = abi::nested_call_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, mixed_unbox_low_payload_reg(ctx));
    abi::emit_pop_reg(ctx.emitter, receiver_reg);
    let call_args = materialize_method_call_args_with_receiver_reg_and_refs(
        ctx,
        receiver_reg,
        &receiver_ty,
        &inst.operands,
        &param_types,
        &ref_params,
        crate::codegen::lower_inst::RefArgCellLifetime::CallOnly,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    // A write to an object that is not ArrayAccess is php's "Cannot use object of type X as
    // array" Error; the other methods keep the silent zero answer.
    let miss = if method_name == "offsetSet" {
        iterators::InterfaceDispatchMiss::ObjectNotArray
    } else {
        iterators::InterfaceDispatchMiss::ZeroResult
    };
    let return_ty = iterators::emit_interface_dispatch_call_with_miss(
        ctx,
        &interface_name,
        &method_key,
        None,
        miss,
    )?;
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    store_compiled_call_result(ctx, inst, &return_ty, callee_sig.by_ref_return)?;
    // Interface implementations use ordinary PHP parameter shadows, not argument-owner transfer.
    emit_call_arg_temp_cleanups(ctx, &call_args, None)?;
    emit_ref_arg_writebacks_guarding_result(ctx, &call_args, inst.result, false)
}

/// Emits the concrete method body backing a PHP object runtime fallback.
pub(in crate::codegen) fn lower_runtime_object_method_call(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    class_name: &str,
    method_name: &str,
) -> Result<()> {
    let target = resolve_method_call_target(ctx, class_name, method_name, inst.operands.len())?;
    let mut param_types = Vec::with_capacity(target.params.len() + 1);
    param_types.push(PhpType::Object(class_name.to_string()));
    param_types.extend(target.params.iter().map(|param| param.codegen_repr()));
    let mut ref_params = Vec::with_capacity(target.ref_params.len() + 1);
    ref_params.push(false);
    ref_params.extend(target.ref_params.iter().copied());
    let call_args = materialize_direct_call_args_with_refs_and_options(
        ctx,
        &inst.operands,
        &param_types,
        &ref_params,
        true,
        crate::codegen::lower_inst::RefArgCellLifetime::CallOnly,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    // The receiver's class is only its DECLARED type: the object is often a subclass that
    // overrides the method, and when the declared class is abstract (`abstract class T implements
    // \Stringable` with no `__toString` of its own) there is no body under its name at all, so a
    // direct call to it did not even link. Late-bound methods go through the vtable (honouring the
    // source-ABI table when the target needs it), exactly as an ordinary `$o->m()` does.
    super::method_resolution::emit_resolved_method_call(ctx, &target)?;
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    store_runtime_object_call_result(ctx, inst, &target.return_ty)?;
    // The concrete PHP method owns any Mixed parameter that can flow into its return value.
    emit_call_arg_temp_cleanups(ctx, &call_args, None)?;
    emit_ref_arg_writebacks_guarding_result(ctx, &call_args, inst.result, false)
}

/// Stores an object fallback call result, casting boxed Mixed values when the access type is known.
pub(super) fn store_runtime_object_call_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    return_ty: &PhpType,
) -> Result<()> {
    if return_ty.codegen_repr() != PhpType::Mixed {
        return store_compiled_call_result(ctx, inst, return_ty, false);
    }
    let Some(result) = inst.result else {
        return Ok(());
    };
    let result_ty = ctx.value_php_type(result)?.codegen_repr();
    if matches!(result_ty, PhpType::Mixed | PhpType::Union(_)) {
        ctx.store_result_value(result)?;
        return Ok(());
    }
    cast_loaded_mixed_pointer_to_result(ctx, &result_ty)?;
    ctx.store_result_value(result)
}

/// Returns true when a class implements an interface, following parent classes if needed.
pub(super) fn class_implements_interface(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    interface_name: &str,
) -> bool {
    let interface_key = php_symbol_key(interface_name.trim_start_matches('\\'));
    // The receiver can be an interface that inherits the contract: a method returning Symfony's
    // `ConstraintViolationListInterface`, which extends `Countable`.
    if ctx.module.interface_infos.contains_key(class_name.trim_start_matches('\\')) {
        return interface_satisfies_interface(ctx, class_name.trim_start_matches('\\'), interface_name);
    }
    let mut current = Some(class_name.trim_start_matches('\\'));
    while let Some(candidate) = current {
        // The XML prelude's SimpleXMLElement implements these interfaces in source, but a
        // prelude class's interface list is not copied into every EIR class-info clone. The
        // class name is internal and cannot be redeclared, so answer before the info lookup.
        if candidate.trim_start_matches('\\').eq_ignore_ascii_case("SimpleXMLElement")
            && matches!(interface_key.as_str(), "countable" | "recursiveiterator" | "stringable")
        {
            return true;
        }
        let Some(info) = ctx.module.class_infos.get(candidate) else {
            return false;
        };
        if info.interfaces.iter().any(|interface| {
            let interface = interface.trim_start_matches('\\');
            php_symbol_key(interface) == interface_key
                || interface_satisfies_interface(ctx, interface, interface_name)
        }) {
            return true;
        }
        current = info.parent.as_deref();
    }
    false
}

/// Returns true when an interface is or extends the requested ancestor.
pub(super) fn interface_satisfies_interface(
    ctx: &FunctionContext<'_>,
    interface_name: &str,
    ancestor_name: &str,
) -> bool {
    if php_symbol_key(interface_name.trim_start_matches('\\'))
        == php_symbol_key(ancestor_name.trim_start_matches('\\'))
    {
        return true;
    }
    let Some(interface_info) = ctx
        .module
        .interface_infos
        .get(interface_name.trim_start_matches('\\'))
    else {
        return false;
    };
    interface_info.parents.iter().any(|parent| {
        let parent = parent.trim_start_matches('\\');
        php_symbol_key(parent) == php_symbol_key(ancestor_name.trim_start_matches('\\'))
            || interface_satisfies_interface(ctx, parent, ancestor_name)
    })
}

/// Converts an untyped boxed Mixed payload into indexed-array storage with Mixed slots.
///
/// A boxed array a skipping integer key promoted at run time (`__rt_mixed_array_set`) is a
/// kind-3 hash: it is already the `array<mixed>` representation a promoted indexed array has
/// (per-entry tagged values), so it is kept as is instead of being walked as packed slots.
///
/// The unboxed payload is BORROWED: the Mixed cell keeps its own reference to the array.
/// `__rt_array_to_mixed` consumes one owner through `__rt_array_ensure_unique`, so the payload is
/// retained first. Without that, the conversion of a shared array stole the cell's reference and
/// the cell's later release freed an array the caller still held (issue #1790, php bug #67633).
/// Every path, including the kept promoted hash, then returns an owned reference.
pub(super) fn lower_mixed_to_mixed_indexed_array(ctx: &mut FunctionContext<'_>) -> Result<()> {
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let mixed_array_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let keep_hash = ctx.next_label("mixed_to_indexed_keep_hash");
    let done = ctx.next_label("mixed_to_indexed_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the unboxed indexed-array payload to the Mixed conversion helper
            abi::emit_incref_if_refcounted(ctx.emitter, &mixed_array_ty);       // give the conversion its own owner before it consumes one
            ctx.emitter.instruction("ldr x1, [x0, #-8]");                       // load indexed-array metadata before Mixed-slot conversion
            ctx.emitter.instruction("and x9, x1, #0xff");                       // isolate the runtime storage kind
            ctx.emitter.instruction("cmp x9, #3");                              // kind 3 = a hash promoted by a skipping key
            ctx.emitter.instruction(&format!("b.eq {keep_hash}"));              // a promoted hash already holds tagged values
            ctx.emitter.instruction("lsr x1, x1, #8");                          // move the runtime value_type tag into the low bits
            ctx.emitter.instruction("and x1, x1, #0x7f");                       // isolate the indexed-array value_type tag
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // move the unboxed indexed-array payload into the incref argument register
            abi::emit_incref_if_refcounted(ctx.emitter, &mixed_array_ty);       // give the conversion its own owner before it consumes one
            ctx.emitter.instruction("mov rdi, rax");                            // pass the retained indexed-array payload to the conversion helper
            ctx.emitter.instruction("mov rsi, QWORD PTR [rdi - 8]");            // load indexed-array metadata before Mixed-slot conversion
            ctx.emitter.instruction("mov r10, rsi");                            // copy the header to test the storage kind
            ctx.emitter.instruction("and r10, 0xff");                           // isolate the runtime storage kind
            ctx.emitter.instruction("cmp r10, 3");                              // kind 3 = a hash promoted by a skipping key
            ctx.emitter.instruction(&format!("je {keep_hash}"));                // a promoted hash already holds tagged values
            ctx.emitter.instruction("shr rsi, 8");                              // move the runtime value_type tag into the low bits
            ctx.emitter.instruction("and rsi, 0x7f");                           // isolate the indexed-array value_type tag
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_to_mixed");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&keep_hash);
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rax, rdi");                                // the promoted hash is the result payload
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Converts an untyped boxed Mixed payload into associative-array storage with Mixed values.
///
/// Same ownership rule as [`lower_mixed_to_mixed_indexed_array`]: `__rt_hash_to_mixed` consumes an
/// owner through `__rt_hash_ensure_unique`, so the borrowed unboxed hash is retained first or the
/// conversion decrements the Mixed cell's reference and the cell's release double-frees the
/// caller's array (issue #1790).
pub(super) fn lower_mixed_to_mixed_assoc_array(ctx: &mut FunctionContext<'_>) -> Result<()> {
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let mixed_hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(PhpType::Mixed),
    };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the unboxed associative-array payload to the Mixed conversion helper
            abi::emit_incref_if_refcounted(ctx.emitter, &mixed_hash_ty);        // give the conversion its own owner before it consumes one
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rax, rdi");                            // move the unboxed associative-array payload into the incref argument register
            abi::emit_incref_if_refcounted(ctx.emitter, &mixed_hash_ty);        // give the conversion its own owner before it consumes one
            ctx.emitter.instruction("mov rdi, rax");                            // pass the retained associative-array payload to the conversion helper
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_to_mixed");
    Ok(())
}

/// Fatals when the just-unboxed indexed array carries BOXED element slots.
///
/// The result register holds the container the cell wrapped. Its packed kind word records the
/// value_type the slots actually have, so one load answers the question the types could not:
/// tag 7 means every slot is a boxed Mixed cell, and reading one under a typed element contract
/// would hand the caller a cell POINTER as the element.
///
/// This runs only where a `Mixed` value meets a typed element contract, which is rare — a
/// builtin whose checker type and EIR result slot disagree. Everything else took an earlier arm.
/// The cost is a load, a shift, a mask and a not-taken branch.
fn emit_boxed_element_slots_fatal_guard(ctx: &mut FunctionContext<'_>) {
    let ok = ctx.next_label("unbox_slots_raw");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0, #-8]");                       // load the unboxed array's packed kind word
            ctx.emitter.instruction("lsr x9, x9, #8");                          // shift the runtime value_type tag into the low bits
            ctx.emitter.instruction("and x9, x9, #0x7f");                       // isolate the value_type, dropping the COW bit
            ctx.emitter.instruction("cmp x9, #7");                              // 7 = every slot is a boxed Mixed cell
            ctx.emitter.instruction(&format!("b.ne {}", ok));                   // raw slots: the typed contract is exact
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, QWORD PTR [rax - 8]");            // load the unboxed array's packed kind word
            ctx.emitter.instruction("shr r10, 8");                              // shift the runtime value_type tag into the low bits
            ctx.emitter.instruction("and r10, 0x7f");                           // isolate the value_type, dropping the COW bit
            ctx.emitter.instruction("cmp r10, 7");                              // 7 = every slot is a boxed Mixed cell
            ctx.emitter.instruction(&format!("jne {}", ok));                    // raw slots: the typed contract is exact
        }
    }
    emit_boxed_element_slots_fatal(ctx);
    ctx.emitter.label(&ok);
}

/// Writes the boxed-slot fatal to stderr and exits.
fn emit_boxed_element_slots_fatal(ctx: &mut FunctionContext<'_>) {
    super::objects::emit_fatal_message(
        ctx,
        b"Fatal error: an array with boxed element slots reached a typed element contract; \
the value's declared element type does not describe its storage\n",
    );
}
