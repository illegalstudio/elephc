//! Purpose:
//! Lowers static and runtime PHP type predicates, including iterable and countable checks.
//!
//! Called from:
//! - `super` EIR type-predicate and runtime-function dispatch.
//!
//! Key details:
//! - Uses boxed Mixed tags and interface metadata consistently across supported targets.

use super::*;
use crate::codegen_support::callable_descriptor;

/// Lowers the reusable EIR PHP type predicate through target-aware value inspection.
pub(crate) fn lower_type_predicate(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let Some(Immediate::TypePredicate(predicate)) = inst.immediate else {
        return Err(CodegenIrError::unsupported(
            "type_predicate requires a typed predicate immediate",
        ));
    };
    match predicate {
        PhpTypePredicate::Array => lower_is_array(ctx, inst),
        PhpTypePredicate::Bool => {
            lower_static_type_predicate(ctx, inst, "type_predicate", PhpType::Bool)
        }
        PhpTypePredicate::Countable => lower_is_countable(ctx, inst),
        PhpTypePredicate::Float => {
            lower_static_type_predicate(ctx, inst, "type_predicate", PhpType::Float)
        }
        PhpTypePredicate::Int => {
            lower_static_type_predicate(ctx, inst, "type_predicate", PhpType::Int)
        }
        PhpTypePredicate::Iterable => lower_is_iterable(ctx, inst),
        PhpTypePredicate::Object => lower_is_object(ctx, inst),
        PhpTypePredicate::Resource => types::lower_is_resource(ctx, inst),
        PhpTypePredicate::Scalar => lower_is_scalar(ctx, inst),
        PhpTypePredicate::String => {
            lower_static_type_predicate(ctx, inst, "type_predicate", PhpType::Str)
        }
    }
}

/// Lowers a static PHP type predicate for concrete non-Mixed values.
pub(crate) fn lower_static_type_predicate(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    expected: PhpType,
) -> Result<()> {
    ensure_arg_count(inst, name, 1)?;
    let value = expect_operand(inst, 0)?;
    let ty = ctx.value_php_type(value)?;
    if ty == PhpType::TaggedScalar {
        if expected == PhpType::Int {
            emit_tagged_scalar_int_predicate(ctx, value)?;
        } else {
            emit_static_bool(ctx, false);
        }
        return store_if_result(ctx, inst);
    }
    if matches!(ty, PhpType::Mixed | PhpType::Union(_)) {
        if let Some(tag) = mixed_type_predicate_tag(&expected) {
            predicates::emit_mixed_tag_eq(ctx, value, tag)?;
        } else {
            emit_static_bool(ctx, false);
        }
        return store_if_result(ctx, inst);
    }
    emit_static_bool(ctx, ty == expected);
    store_if_result(ctx, inst)
}

/// Emits `is_int()` for a tagged scalar by checking that its tag is not null.
pub(in crate::codegen::lower_inst) fn emit_tagged_scalar_int_predicate(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let cmp_inst = format!(
                "cmp x1, #{}",
                crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
            );
            ctx.emitter.instruction(&cmp_inst);                                 // does the tagged scalar carry the runtime null tag?
            ctx.emitter.instruction("cset x0, ne");                             // materialize true when the tagged scalar holds an integer
        }
        Arch::X86_64 => {
            let cmp_inst = format!(
                "cmp rdx, {}",
                crate::codegen::sentinels::TAGGED_SCALAR_TAG_NULL
            );
            ctx.emitter.instruction(&cmp_inst);                                 // does the tagged scalar carry the runtime null tag?
            ctx.emitter.instruction("setne al");                                // materialize true when the tagged scalar holds an integer
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean byte into the integer result register
        }
    }
    Ok(())
}

/// Lowers `is_iterable()` for concrete values and boxed Mixed payloads.
pub(crate) fn lower_is_iterable(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "is_iterable", 1)?;
    let value = expect_operand(inst, 0)?;
    let ty = ctx.value_php_type(value)?;
    let result = match ty {
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => true,
        PhpType::Object(name) => object_type_is_php_iterable(ctx, &name),
        PhpType::Int
        | PhpType::Float
        | PhpType::Str
        | PhpType::Bool
        | PhpType::False
        | PhpType::Void
        | PhpType::Never
        | PhpType::Callable
        | PhpType::Pointer(_)
        | PhpType::Buffer(_)
        | PhpType::Packed(_)
        | PhpType::Resource(_)
        | PhpType::Narrow(_)
        | PhpType::TaggedScalar => false,
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_) => {
            emit_mixed_is_iterable(ctx, value)?;
            return store_if_result(ctx, inst);
        }
    };
    emit_static_bool(ctx, result);
    store_if_result(ctx, inst)
}

/// Returns whether a statically known class satisfies PHP's `is_iterable()` surface.
fn object_type_is_php_iterable(ctx: &FunctionContext<'_>, type_name: &str) -> bool {
    object_type_implements_iterable(ctx, type_name)
        && elephc_builtin_contract::interface_is_php_visible(type_name, "Traversable")
}

/// Emits runtime `is_iterable()` checks for a boxed Mixed or Union value.
pub(in crate::codegen::lower_inst) fn emit_mixed_is_iterable(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let true_case = ctx.next_label("is_iterable_mixed_true");
    let object_case = ctx.next_label("is_iterable_mixed_object");
    let done = ctx.next_label("is_iterable_mixed_done");
    let ty = ctx.load_value_to_result(value)?;
    if !matches!(ty, PhpType::Mixed | PhpType::Union(_)) {
        return Err(CodegenIrError::unsupported(format!(
            "is_iterable Mixed check for PHP type {:?}",
            ty
        )));
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox_lenient");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #4");                              // check for a boxed indexed-array payload
            ctx.emitter.instruction(&format!("b.eq {}", true_case));            // indexed arrays satisfy is_iterable
            ctx.emitter.instruction("cmp x0, #5");                              // check for a boxed associative-array payload
            ctx.emitter.instruction(&format!("b.eq {}", true_case));            // associative arrays satisfy is_iterable
            ctx.emitter.instruction("cmp x0, #6");                              // check for a boxed object payload
            ctx.emitter.instruction(&format!("b.eq {}", object_case));          // objects need a Traversable interface check
            ctx.emitter.instruction("mov x0, #0");                              // all other Mixed payloads are not iterable
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the truthy result path
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 4");                              // check for a boxed indexed-array payload
            ctx.emitter.instruction(&format!("je {}", true_case));              // indexed arrays satisfy is_iterable
            ctx.emitter.instruction("cmp rax, 5");                              // check for a boxed associative-array payload
            ctx.emitter.instruction(&format!("je {}", true_case));              // associative arrays satisfy is_iterable
            ctx.emitter.instruction("cmp rax, 6");                              // check for a boxed object payload
            ctx.emitter.instruction(&format!("je {}", object_case));            // objects need a Traversable interface check
            ctx.emitter.instruction("mov rax, 0");                              // all other Mixed payloads are not iterable
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the truthy result path
        }
    }
    ctx.emitter.label(&object_case);
    if ctx.module.required_runtime_features.eval_bridge {
        // An object an eval context built wraps the generic native header, so the compiled
        // Traversable matcher only ever sees `stdClass`; `instanceof` asks the bridge's identity
        // table for exactly this reason. Twig's compiled `ensureTraversable()` answered `[]` for
        // every interpreted Doctrine collection, and each `{% for tag in post.tags %}` was empty.
        let native_miss = ctx.next_label("is_iterable_mixed_native_miss");
        let not_iterable = ctx.next_label("is_iterable_mixed_not_iterable");
        emit_runtime_object_iterable_check(ctx, &true_case, &native_miss);
        ctx.emitter.label(&native_miss);
        super::emit_eval_object_is_a_named_fallback(
            ctx,
            value,
            "Traversable",
            &true_case,
            &not_iterable,
            &not_iterable,
        )?;
        ctx.emitter.label(&not_iterable);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        abi::emit_jump(ctx.emitter, &done);
    } else {
        emit_runtime_object_iterable_check(ctx, &true_case, &done);
    }
    ctx.emitter.label(&true_case);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits the object half of runtime `is_iterable()` by checking Traversable interfaces.
pub(in crate::codegen::lower_inst) fn emit_runtime_object_iterable_check(
    ctx: &mut FunctionContext<'_>,
    true_case: &str,
    done: &str,
) {
    let object_true = ctx.next_label("is_iterable_object_true");
    let interface_ids = traversable_interface_ids(ctx);
    if interface_ids.is_empty() {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
        abi::emit_jump(ctx.emitter, done);
        return;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x1, [sp, #-16]!");                     // preserve the unboxed object pointer across Traversable checks
            for interface_id in interface_ids {
                emit_saved_object_interface_check(ctx, interface_id, &object_true);
            }
            ctx.emitter.instruction("add sp, sp, #16");                         // discard the saved object pointer after failed checks
            ctx.emitter.instruction("mov x0, #0");                              // non-Traversable objects are not iterable
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the truthy result path
            ctx.emitter.label(&object_true);
            ctx.emitter.instruction("add sp, sp, #16");                         // discard the saved object pointer before returning true
            ctx.emitter.instruction(&format!("b {}", true_case));               // continue through the shared truthy result path
        }
        Arch::X86_64 => {
            abi::emit_push_reg(ctx.emitter, "rdi");
            for interface_id in interface_ids {
                emit_saved_object_interface_check(ctx, interface_id, &object_true);
            }
            abi::emit_pop_reg(ctx.emitter, "r10");
            ctx.emitter.instruction("xor eax, eax");                            // non-Traversable objects are not iterable
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the truthy result path
            ctx.emitter.label(&object_true);
            abi::emit_pop_reg(ctx.emitter, "r10");
            ctx.emitter.instruction(&format!("jmp {}", true_case));             // continue through the shared truthy result path
        }
    }
}

/// Emits one interface matcher call for a saved object pointer.
pub(in crate::codegen::lower_inst) fn emit_saved_object_interface_check(
    ctx: &mut FunctionContext<'_>,
    interface_id: u64,
    true_case: &str,
) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [sp]");                            // reload the object pointer as matcher argument 1
            abi::emit_load_int_immediate(ctx.emitter, "x1", interface_id as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x2", 1);
            abi::emit_call_label(ctx.emitter, "__rt_exception_matches"); // check whether the object implements the Traversable interface
            ctx.emitter.instruction("cmp x0, #0");                              // test whether the runtime matcher succeeded
            ctx.emitter.instruction(&format!("b.ne {}", true_case));            // a matching interface makes the object iterable
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                // reload the object pointer as matcher argument 1
            abi::emit_load_int_immediate(ctx.emitter, "rsi", interface_id as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", 1);
            abi::emit_call_label(ctx.emitter, "__rt_exception_matches"); // check whether the object implements the Traversable interface
            ctx.emitter.instruction("test rax, rax");                           // test whether the runtime matcher succeeded
            ctx.emitter.instruction(&format!("jne {}", true_case));             // a matching interface makes the object iterable
        }
    }
}

/// Returns runtime interface IDs for the interfaces that make an object iterable.
pub(in crate::codegen::lower_inst) fn traversable_interface_ids(ctx: &FunctionContext<'_>) -> Vec<u64> {
    ["Iterator", "IteratorAggregate"]
        .into_iter()
        .filter_map(|name| {
            ctx.module
                .interface_infos
                .get(name)
                .map(|info| info.interface_id)
        })
        .collect()
}

/// Returns whether a statically known class or interface satisfies `is_iterable()`.
pub(in crate::codegen::lower_inst) fn object_type_implements_iterable(ctx: &FunctionContext<'_>, type_name: &str) -> bool {
    let normalized = normalized_type_name(type_name);
    if let Some(class_info) = ctx.module.class_infos.get(normalized) {
        return class_info.interfaces.iter().any(|interface_name| {
            is_traversable_interface_name(interface_name)
                || interface_extends_traversable(ctx, interface_name)
        });
    }
    if ctx.module.interface_infos.contains_key(normalized) {
        return is_traversable_interface_name(normalized)
            || interface_extends_traversable(ctx, normalized);
    }
    false
}

/// Returns whether an interface name is one of PHP's Traversable contracts.
pub(in crate::codegen::lower_inst) fn is_traversable_interface_name(interface_name: &str) -> bool {
    let key = php_symbol_key(normalized_type_name(interface_name));
    key == php_symbol_key("Iterator") || key == php_symbol_key("IteratorAggregate")
}

/// Returns whether an interface extends Iterator or IteratorAggregate.
pub(in crate::codegen::lower_inst) fn interface_extends_traversable(ctx: &FunctionContext<'_>, interface_name: &str) -> bool {
    let mut stack = vec![normalized_type_name(interface_name).to_string()];
    while let Some(current) = stack.pop() {
        if is_traversable_interface_name(&current) {
            return true;
        }
        if let Some(interface_info) = ctx.module.interface_infos.get(&current) {
            stack.extend(
                interface_info
                    .parents
                    .iter()
                    .map(|parent| normalized_type_name(parent).to_string()),
            );
        }
    }
    false
}

/// Normalizes a PHP class or interface name for metadata lookups.
pub(in crate::codegen::lower_inst) fn normalized_type_name(type_name: &str) -> &str {
    type_name.trim_start_matches('\\')
}

/// Lowers `is_countable()`: true for arrays and for objects whose class implements `Countable`.
///
/// A statically typed object answers `true` at compile time only when its declared class or
/// interface already implements `Countable`; otherwise the runtime class is checked, because a
/// subclass (or a class behind an interface type) may still implement it. Boxed values test
/// their runtime tag, and `iterable` values their heap kind, before the same object check.
pub(crate) fn lower_is_countable(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "is_countable", 1)?;
    let value = expect_operand(inst, 0)?;
    match ctx.value_php_type(value)? {
        PhpType::Array(_) | PhpType::AssocArray { .. } => emit_static_bool(ctx, true),
        PhpType::Object(name) if object_name_satisfies_interface(ctx, &name, "Countable") => {
            emit_static_bool(ctx, true)
        }
        PhpType::Object(_) => {
            ctx.load_value_to_reg(value, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
            emit_object_countable_check(ctx);
            emit_eval_countable_fallback(ctx, value)?;
        }
        PhpType::Mixed | PhpType::Union(_) => emit_mixed_is_countable(ctx, value)?,
        PhpType::Iterable => emit_iterable_is_countable(ctx, value)?,
        _ => emit_static_bool(ctx, false),
    }
    store_if_result(ctx, inst)
}

/// Emits the runtime `Countable` check for an object pointer in the first integer argument
/// register, leaving PHP's boolean answer in the integer result register.
///
/// A module that knows no `Countable` interface has no class that implements it, so the answer
/// is a constant `false` there.
fn emit_object_countable_check(ctx: &mut FunctionContext<'_>) {
    let Some(countable_id) = ctx
        .module
        .interface_infos
        .get("Countable")
        .map(|info| info.interface_id)
    else {
        emit_static_bool(ctx, false);
        return;
    };
    let target = ctx.emitter.target;
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(target, 1),
        countable_id as i64,
    );
    // Use the compiler-internal interface table: FFI\CData hides Countable from PHP-visible
    // `class_implements()` while count() and is_countable() still use its internal handler.
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x0, [x0]");                            // load the object's runtime class id
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, QWORD PTR [rdi]");                // load the object's runtime class id
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_class_implements_interface");  // test the internal interface table for Countable
}

/// Emits runtime `is_countable()` for a boxed Mixed or Union value.
///
/// Boxed indexed and associative arrays (tags 4 and 5) are countable; a boxed object (tag 6)
/// is countable when its class implements `Countable`; every other payload is not.
fn emit_mixed_is_countable(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let array_case = ctx.next_label("is_countable_mixed_array");
    let object_case = ctx.next_label("is_countable_mixed_object");
    let done = ctx.next_label("is_countable_mixed_done");
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #4");                              // check for a boxed indexed-array payload
            ctx.emitter.instruction(&format!("b.eq {}", array_case));           // indexed arrays are countable
            ctx.emitter.instruction("cmp x0, #5");                              // check for a boxed associative-array payload
            ctx.emitter.instruction(&format!("b.eq {}", array_case));           // associative arrays are countable
            ctx.emitter.instruction("cmp x0, #6");                              // check for a boxed object payload
            ctx.emitter.instruction(&format!("b.eq {}", object_case));          // objects need a Countable interface check
            ctx.emitter.instruction("mov x0, #0");                              // every other boxed payload is not countable
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the array and object result paths
            ctx.emitter.label(&object_case);
            ctx.emitter.instruction("mov x0, x1");                              // pass the unboxed object pointer to the interface matcher
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 4");                              // check for a boxed indexed-array payload
            ctx.emitter.instruction(&format!("je {}", array_case));             // indexed arrays are countable
            ctx.emitter.instruction("cmp rax, 5");                              // check for a boxed associative-array payload
            ctx.emitter.instruction(&format!("je {}", array_case));             // associative arrays are countable
            ctx.emitter.instruction("cmp rax, 6");                              // check for a boxed object payload
            ctx.emitter.instruction(&format!("je {}", object_case));            // objects need a Countable interface check
            ctx.emitter.instruction("xor eax, eax");                            // every other boxed payload is not countable
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the array and object result paths
            ctx.emitter.label(&object_case);
        }
    }
    emit_object_countable_check(ctx);
    emit_eval_countable_fallback(ctx, value)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&array_case);
    emit_static_bool(ctx, true);
    ctx.emitter.label(&done);
    Ok(())
}

/// Asks the eval bridge about an object the native `Countable` matcher refused.
///
/// An object an eval context built wraps the generic native header, so the native matcher only
/// sees `stdClass` and answers false for a `Countable` the interpreter declared (a Doctrine
/// `PersistentCollection` behind Twig's `|length`). The native answer is in the integer result
/// register on entry; a miss is re-asked of the bridge's identity table, as `instanceof` does.
/// The integer result register holds PHP's boolean answer on exit.
fn emit_eval_countable_fallback(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    if !ctx.module.required_runtime_features.eval_bridge {
        return Ok(());
    }
    let matched = ctx.next_label("is_countable_eval_matched");
    let not_countable = ctx.next_label("is_countable_eval_not_countable");
    let done = ctx.next_label("is_countable_eval_done");
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &matched);
    super::emit_eval_object_is_a_named_fallback(
        ctx,
        value,
        "Countable",
        &matched,
        &not_countable,
        &not_countable,
    )?;
    ctx.emitter.label(&not_countable);
    emit_static_bool(ctx, false);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&matched);
    emit_static_bool(ctx, true);
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits runtime `is_countable()` for an `iterable` value, whose raw heap pointer is either an
/// indexed array, an associative array, or a `Traversable` object.
fn emit_iterable_is_countable(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let array_case = ctx.next_label("is_countable_iterable_array");
    let object_case = ctx.next_label("is_countable_iterable_object");
    let done = ctx.next_label("is_countable_iterable_done");
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #2");                              // heap kind 2 identifies indexed arrays
            ctx.emitter.instruction(&format!("b.eq {}", array_case));           // indexed arrays are countable
            ctx.emitter.instruction("cmp x0, #3");                              // heap kind 3 identifies associative arrays
            ctx.emitter.instruction(&format!("b.eq {}", array_case));           // associative arrays are countable
            ctx.emitter.instruction("cmp x0, #4");                              // heap kind 4 identifies object payloads
            ctx.emitter.instruction(&format!("b.eq {}", object_case));          // objects need a Countable interface check
            ctx.emitter.instruction("mov x0, #0");                              // any other heap kind is not countable
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the array and object result paths
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 2");                              // heap kind 2 identifies indexed arrays
            ctx.emitter.instruction(&format!("je {}", array_case));             // indexed arrays are countable
            ctx.emitter.instruction("cmp rax, 3");                              // heap kind 3 identifies associative arrays
            ctx.emitter.instruction(&format!("je {}", array_case));             // associative arrays are countable
            ctx.emitter.instruction("cmp rax, 4");                              // heap kind 4 identifies object payloads
            ctx.emitter.instruction(&format!("je {}", object_case));            // objects need a Countable interface check
            ctx.emitter.instruction("xor eax, eax");                            // any other heap kind is not countable
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the array and object result paths
        }
    }
    ctx.emitter.label(&object_case);
    ctx.load_value_to_reg(value, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    emit_object_countable_check(ctx);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&array_case);
    emit_static_bool(ctx, true);
    ctx.emitter.label(&done);
    Ok(())
}

/// Lowers `is_array()`: true for statically-known arrays/hashes, or a boxed Mixed/Union value
/// whose runtime tag is an indexed (4) or associative (5) array. An `iterable`-typed value holds
/// either shape or a Traversable object, so it is decided at RUN TIME from its heap kind.
pub(crate) fn lower_is_array(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "is_array", 1)?;
    let value = expect_operand(inst, 0)?;
    match ctx.value_php_type(value)? {
        PhpType::Array(_) | PhpType::AssocArray { .. } => emit_static_bool(ctx, true),
        PhpType::Callable => emit_callable_array_predicate(ctx, value)?,
        PhpType::Mixed | PhpType::Union(_) => {
            emit_mixed_array_predicate(ctx, value)?;
        }
        PhpType::Iterable => emit_iterable_heap_kind_predicate(ctx, value, IterableKind::Array)?,
        _ => emit_static_bool(ctx, false),
    }
    store_if_result(ctx, inst)
}

/// Which side of `iterable`'s `array|Traversable` an `is_*` predicate is asking about.
#[derive(Clone, Copy)]
enum IterableKind {
    /// PHP `array`: heap kind 2 (indexed) or 3 (hash).
    Array,
    /// A `Traversable` instance: heap kind 4.
    Object,
}

/// Answers an `is_array`/`is_object` predicate for a value whose static type is `iterable`.
///
/// `iterable` is `array|Traversable`, and unlike `Mixed` it is NOT a boxed cell carrying a tag:
/// `PhpType::Iterable` is a raw heap pointer whose concrete shape is read from the uniform heap
/// header (`crate::types::model` — "type-erased pointer (array|Traversable)"). The predicate
/// therefore has to ask the heap, which is what `__rt_heap_kind` is for; it is the same probe
/// `codegen_support::value_boxing::emit_box_iterable_as_mixed` uses to give an iterable a Mixed
/// tag, and it maps kinds the same way — 2 indexed array, 3 hash, 4 object.
///
/// Answering statically instead was measured wrong on the commonest shape there is: a promoted
/// constructor property `private iterable $items = []` holding a plain array reported
/// `is_array=false` while `get_debug_type` on the same value said `array`, so a `!is_array($x)`
/// guard took the branch PHP never takes. `count()` on the same value has always dispatched on
/// the heap kind (`builtins::count_empty::lower_iterable_count`), which is why the two disagreed.
fn emit_iterable_heap_kind_predicate(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    kind: IterableKind,
) -> Result<()> {
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    match (ctx.emitter.target.arch, kind) {
        // Kinds 2 and 3 are the two array shapes, so one unsigned range test covers both.
        (Arch::AArch64, IterableKind::Array) => {
            ctx.emitter.instruction("sub x0, x0, #2");                          // rebase the indexed/hash heap kinds onto 0 and 1
            ctx.emitter.instruction("cmp x0, #1");                              // is the rebased heap kind still inside the array pair?
            ctx.emitter.instruction("cset x0, ls");                             // materialize true for an indexed array or a hash
        }
        (Arch::AArch64, IterableKind::Object) => {
            ctx.emitter.instruction("cmp x0, #4");                              // heap kind 4 is an object instance
            ctx.emitter.instruction("cset x0, eq");                             // materialize true only for a Traversable instance
        }
        (Arch::X86_64, IterableKind::Array) => {
            ctx.emitter.instruction("sub rax, 2");                              // rebase the indexed/hash heap kinds onto 0 and 1
            ctx.emitter.instruction("cmp rax, 1");                              // is the rebased heap kind still inside the array pair?
            ctx.emitter.instruction("setbe al");                                // materialize true for an indexed array or a hash
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean byte into the integer result register
        }
        (Arch::X86_64, IterableKind::Object) => {
            ctx.emitter.instruction("cmp rax, 4");                              // heap kind 4 is an object instance
            ctx.emitter.instruction("sete al");                                 // materialize true only for a Traversable instance
            ctx.emitter.instruction("movzx rax, al");                           // widen the boolean byte into the integer result register
        }
    }
    Ok(())
}

/// Checks boxed gradual values for indexed/hash arrays or a callable descriptor explicitly marked
/// as originating from PHP callable-array syntax.
fn emit_mixed_array_predicate(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let true_label = ctx.next_label("is_array_mixed_true");
    let callable_label = ctx.next_label("is_array_mixed_callable");
    let done_label = ctx.next_label("is_array_mixed_done");
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox_lenient");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #4");                              // indexed array runtime tag
            ctx.emitter.instruction(&format!("b.eq {}", true_label));
            ctx.emitter.instruction("cmp x0, #5");                              // associative array runtime tag
            ctx.emitter.instruction(&format!("b.eq {}", true_label));
            ctx.emitter.instruction("cmp x0, #10");                             // callable descriptor runtime tag
            ctx.emitter.instruction(&format!("b.eq {}", callable_label));
            ctx.emitter.instruction("mov x0, #0");                              // all other gradual values are not arrays
            ctx.emitter.instruction(&format!("b {}", done_label));
            ctx.emitter.label(&callable_label);
            ctx.emitter.instruction("ldr x9, [x1]");                            // load the callable descriptor source-shape kind
            ctx.emitter.instruction(&format!(
                "cmp x9, #{}",
                callable_descriptor::CALLABLE_DESC_KIND_ARRAY
            ));
            ctx.emitter.instruction("cset x0, eq");
            ctx.emitter.instruction(&format!("b {}", done_label));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 4");                              // indexed array runtime tag
            ctx.emitter.instruction(&format!("je {}", true_label));
            ctx.emitter.instruction("cmp rax, 5");                              // associative array runtime tag
            ctx.emitter.instruction(&format!("je {}", true_label));
            ctx.emitter.instruction("cmp rax, 10");                             // callable descriptor runtime tag
            ctx.emitter.instruction(&format!("je {}", callable_label));
            ctx.emitter.instruction("xor eax, eax");                            // all other gradual values are not arrays
            ctx.emitter.instruction(&format!("jmp {}", done_label));
            ctx.emitter.label(&callable_label);
            ctx.emitter.instruction("cmp QWORD PTR [rdi], 5");                  // compare the descriptor source-shape kind
            ctx.emitter.instruction("sete al");
            ctx.emitter.instruction("movzx rax, al");
            ctx.emitter.instruction(&format!("jmp {}", done_label));
        }
    }
    ctx.emitter.label(&true_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Checks whether a compact callable descriptor originated from PHP's two-element callable-array
/// syntax rather than a closure, function string, or first-class callable.
fn emit_callable_array_predicate(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    ctx.load_value_to_result(value)?;
    let descriptor_reg = abi::int_result_reg(ctx.emitter);
    let kind_reg = abi::secondary_scratch_reg(ctx.emitter);
    // A `callable` slot can hold php null (an untyped parameter specialized to `callable` that
    // one call site passes null); its payload is the null sentinel, never a descriptor.
    let null_label = ctx.next_label("is_array_callable_null");
    let done_label = ctx.next_label("is_array_callable_done");
    crate::codegen_support::sentinels::emit_branch_if_null_container(
        ctx.emitter,
        descriptor_reg,
        kind_reg,
        &null_label,
    );
    abi::emit_load_from_address(ctx.emitter, kind_reg, descriptor_reg, 0);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!(
                "cmp {}, #{}",
                kind_reg,
                callable_descriptor::CALLABLE_DESC_KIND_ARRAY
            ));
            ctx.emitter.instruction("cset x0, eq");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!(
                "cmp {}, {}",
                kind_reg,
                callable_descriptor::CALLABLE_DESC_KIND_ARRAY
            ));
            ctx.emitter.instruction("sete al");
            ctx.emitter.instruction("movzx rax, al");
        }
    }
    abi::emit_jump(ctx.emitter, &done_label);
    ctx.emitter.label(&null_label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Lowers `is_object()`: true for statically-known objects and closures, or boxed values whose
/// runtime tag is an object (6) or callable descriptor (10). An `iterable` is the other half of
/// the same run-time question `is_array` asks — see [`emit_iterable_heap_kind_predicate`].
/// Lowers `is_object()`: true for objects and Closures, including boxed runtime tags 6 and 10.
/// A callable descriptor without an object handle (an implicit string or array callable) is no
/// object.
pub(crate) fn lower_is_object(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "is_object", 1)?;
    let value = expect_operand(inst, 0)?;
    match ctx.value_php_type(value)? {
        // An object-typed word is not always a live object: a missed array read answers PHP's
        // null-container sentinel while the checker keeps the element's `Object` type. The
        // null-container check keeps `is_object()` false there and lets nullable method
        // receivers fatal before their arguments run.
        PhpType::Object(_) => {
            predicates::emit_object_truthiness(ctx, value)?;
        }
        // A callable descriptor is an object only when it is a Closure; an implicit string or
        // array callable (`'strlen'` passed as a `callable`) has no object handle.
        ty @ PhpType::Callable => predicates::emit_closure_identity(ctx, value, &ty, true)?,
        ty @ (PhpType::Mixed | PhpType::Union(_))
            if matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) =>
        {
            predicates::emit_closure_identity(ctx, value, &ty, true)?;
        }
        PhpType::Mixed | PhpType::Union(_) => {
            predicates::emit_mixed_tag_membership(ctx, value, &[6, 10])?;
        }
        PhpType::Iterable => emit_iterable_heap_kind_predicate(ctx, value, IterableKind::Object)?,
        _ => emit_static_bool(ctx, false),
    }
    store_if_result(ctx, inst)
}

/// Lowers `is_scalar()`: true for int/float/string/bool, a non-null tagged scalar, or a boxed
/// Mixed/Union value whose runtime tag is int (0), string (1), float (2), or bool (3). Null,
/// arrays, objects, and resources are not scalars, matching PHP.
pub(crate) fn lower_is_scalar(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "is_scalar", 1)?;
    let value = expect_operand(inst, 0)?;
    match ctx.value_php_type(value)? {
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False => {
            emit_static_bool(ctx, true)
        }
        PhpType::TaggedScalar => emit_tagged_scalar_int_predicate(ctx, value)?,
        PhpType::Mixed | PhpType::Union(_) => {
            predicates::emit_mixed_tag_membership(ctx, value, &[0, 1, 2, 3])?;
        }
        _ => emit_static_bool(ctx, false),
    }
    store_if_result(ctx, inst)
}

/// Returns the runtime Mixed tag used by a supported type predicate.
pub(in crate::codegen::lower_inst) fn mixed_type_predicate_tag(expected: &PhpType) -> Option<u8> {
    match expected {
        PhpType::Int => Some(0),
        PhpType::Str => Some(1),
        PhpType::Float => Some(2),
        PhpType::Bool | PhpType::False => Some(3),
        _ => None,
    }
}
