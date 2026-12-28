//! Purpose:
//! Lowers constant definition, gettype, PHP version, and extension metadata builtins.
//!
//! Called from:
//! - `super` runtime-function dispatch.
//!
//! Key details:
//! - Keeps compile-profile and linked-extension decisions at codegen time, where the effective bridge set is complete.

use super::*;

/// Lowers `define("NAME", value)` with the duplicate-name runtime guard.
///
/// A top-level `const NAME = value;` lowers to the same call, so both spellings share one
/// guard: whichever runs second warns and keeps the first value. A constant PHP itself defines
/// (`NAN`, `PHP_EOL`, `E_ALL`) is already defined before the program starts, so redefining it
/// always warns and returns false.
pub(crate) fn lower_define(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "define", 2)?;
    let name_value = expect_operand(inst, 0)?;
    let value = expect_operand(inst, 1)?;
    let constant_name = const_string_operand(ctx, name_value)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    // Compiler-injected prelude surfaces (Intl, locale) declare their catalog constants as
    // `const` statements, which lower to this same define() call. Those declarations are not
    // user redefinitions — PHP registers the extension's constants before any user code runs —
    // so the duplicate guards stay silent for synthetic spans while keeping first-wins.
    let synthetic = inst.span.is_some_and(|span| {
        span.line == 0 || span.line >= crate::span::SYNTHETIC_LINE_BASE
    });
    if !synthetic
        && !constant_name.starts_with('\\')
        && crate::types::predefined_constants::is_predefined_under_profile(
            &constant_name,
            crate::codegen_support::compile_php_version(),
        )
    {
        emit_duplicate_define_warning(ctx, &constant_name);
        abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
        return store_if_result(ctx, inst);
    }
    let flag_symbol = ctx.data.add_request_local_word(define_seen_symbol(&constant_name));
    let global_symbol = ir_global_symbol(&crate::names::constant_storage_name(&constant_name));
    let value_ty = ctx.value_php_type(value)?;
    ctx.data
        .add_comm(global_symbol.clone(), value_ty.codegen_repr().stack_size().max(8));

    let first_label = ctx.next_label("define_first");
    let done_label = ctx.next_label("define_done");
    abi::emit_load_symbol_to_reg(ctx.emitter, result_reg, &flag_symbol, 0);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &first_label);
    if !synthetic {
        emit_duplicate_define_warning(ctx, &constant_name);
    }
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 0);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&first_label);
    ctx.load_value_to_result(value)?;
    // Only runtime-arbitrated (conditional) names read the slot through the flag-tag
    // dispatch, and only those slots must own their payload: the call frame releases its
    // operand owner after the call, so without a retain a temporary array, object or string
    // drops its last owner there and the slot keeps a dangling pointer that later
    // allocations reuse. Unconditional slots keep the historical borrow semantics (their
    // fetches re-evaluate prescanned initializers or read while the owner is in scope), which
    // also keeps heap-debug leak summaries clean. Constants live until shutdown, so the
    // retained reference is never released early.
    let arbitrated = ctx
        .module
        .conditional_constant_names
        .contains(&elephc_builtin_contract::constant_definition_key(&constant_name));
    if arbitrated {
        if value_ty.codegen_repr() == PhpType::Str {
            // Persist into an independent block: the post-call release frees the operand's
            // original storage, and a slot pointing at it would read reused memory.
            abi::emit_call_label(ctx.emitter, "__rt_str_persist");
        } else {
            abi::emit_incref_if_refcounted(ctx.emitter, &value_ty);
        }
    }
    abi::emit_store_result_to_symbol(ctx.emitter, &global_symbol, &value_ty, false);
    // The flag carries the stored value's type tag, not a bare 1: every reader so far only
    // tested zero vs nonzero (the duplicate guard, defined() probes, eval fetches), and
    // conditional-constant fetches dispatch on the tag to reload the slot with the type the
    // winning declaration actually stored. The tag goes through a scratch register so the
    // define() call still returns bool(true) — PHP's define() answers true on success,
    // whatever the stored value's type.
    let tag_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(
        ctx.emitter,
        tag_reg,
        crate::codegen_support::define_flag::constant_storage_tag(&value_ty),
    );
    abi::emit_store_reg_to_symbol(ctx.emitter, tag_reg, &flag_symbol, 0);
    abi::emit_load_int_immediate(ctx.emitter, result_reg, 1);

    ctx.emitter.label(&done_label);
    store_if_result(ctx, inst)
}

/// Emits the PHP warning for redefining the constant `name`, from `define()` or `const`.
pub(in crate::codegen::lower_inst) fn emit_duplicate_define_warning(ctx: &mut FunctionContext<'_>, name: &str) {
    let message = duplicate_constant_warning(name);
    let (label, len) = ctx.data.add_string(message.as_bytes());
    let (pointer, length) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    abi::emit_symbol_address(ctx.emitter, pointer, &label);
    abi::emit_load_int_immediate(ctx.emitter, length, len as i64);
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
}

/// Returns PHP's warning line for redefining the constant `name`. PHP 8.5 adds that it will
/// become an error in PHP 9; earlier profiles print the bare sentence. The namespace part of a
/// namespaced name prints lowercased, as PHP stores it (`app\X`); the constant's own name keeps
/// its case.
pub(crate) fn duplicate_constant_warning(name: &str) -> String {
    let suffix = if crate::codegen_support::compile_php_version().version_id() >= 80500 {
        ", this will be an error in PHP 9"
    } else {
        ""
    };
    let shown = elephc_builtin_contract::constant_definition_key(name);
    format!("Warning: Constant {shown} already defined{suffix}\n")
}

/// Lowers `gettype(value)` for statically concrete PHP types.
pub(crate) fn lower_gettype(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "gettype", 1)?;
    let value = expect_operand(inst, 0)?;
    let ty = ctx.raw_value_php_type(value)?;
    // Dispatch on the codegen representation: a nullable-int union stores an
    // inline tagged scalar, not a boxed Mixed cell, so unboxing it would read
    // a non-pointer payload as a heap cell and crash.
    if matches!(ty.codegen_repr(), PhpType::TaggedScalar) {
        emit_tagged_scalar_gettype(ctx, value)?;
        return store_if_result(ctx, inst);
    }
    if crate::types::is_nullable_pointer_type(&ty) {
        emit_nullable_pointer_gettype(ctx, value)?;
        return store_if_result(ctx, inst);
    }
    if matches!(ty, PhpType::Mixed | PhpType::Union(_)) {
        emit_mixed_gettype(ctx, value)?;
        return store_if_result(ctx, inst);
    }
    if ty == PhpType::Callable {
        // An implicit callable is the string or array it came from; a Closure or an invokable
        // object is an object.
        let string_case = ctx.next_label("gettype_callable_string");
        let array_case = ctx.next_label("gettype_callable_array");
        let null_case = ctx.next_label("gettype_callable_null");
        let done = ctx.next_label("gettype_callable_done");
        let result = abi::int_result_reg(ctx.emitter);
        ctx.load_value_to_reg(value, result)?;
        // A missed read leaves null in the slot, not a descriptor.
        crate::codegen_support::callable_descriptor::emit_branch_if_missing_descriptor(
            ctx.emitter, result, &null_case,
        );
        crate::codegen_support::callable_descriptor::emit_branch_on_descriptor_origin(
            ctx.emitter, result, &string_case, &array_case,
        );
        emit_type_name_result(ctx, b"object");
        abi::emit_jump(ctx.emitter, &done);
        emit_mixed_gettype_case(ctx, &string_case, b"string", &done);
        emit_mixed_gettype_case(ctx, &array_case, b"array", &done);
        emit_mixed_gettype_case(ctx, &null_case, b"NULL", &done);
        ctx.emitter.label(&done);
        return store_if_result(ctx, inst);
    }
    if matches!(ty, PhpType::Resource(_)) {
        // A closed resource keeps its semantic type but carries the negative `-id` sentinel;
        // PHP's gettype() names that state instead of pretending it is still live.
        let live = ctx.next_label("gettype_resource_live");
        let done = ctx.next_label("gettype_resource_done");
        ctx.load_value_to_result(value)?;
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cmp x0, #0");                          // is the live resource id still positive?
                ctx.emitter.instruction(&format!("b.ge {live}"));               // a negative payload is the closed sentinel
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("test rax, rax");                       // is the live resource id still positive?
                ctx.emitter.instruction(&format!("jns {live}"));                // a negative payload is the closed sentinel
            }
        }
        emit_type_name_result(ctx, b"resource (closed)");
        abi::emit_jump(ctx.emitter, &done);
        ctx.emitter.label(&live);
        emit_type_name_result(ctx, b"resource");
        ctx.emitter.label(&done);
        return store_if_result(ctx, inst);
    }
    let Some(type_name) = static_gettype_name(&ty) else {
        return Err(CodegenIrError::unsupported(format!(
            "gettype for PHP type {:?}",
            ty
        )));
    };
    emit_type_name_result(ctx, type_name);
    store_if_result(ctx, inst)
}

/// Emits `gettype()` for a `?ptr<T>` word: `NULL` for 0, `integer` otherwise.
///
/// A direct call boxes the `?ptr<T>` argument into `mixed` first, where a live address is an
/// integer; this unboxed path (a dynamic callable) answers the same.
fn emit_nullable_pointer_gettype(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let null_case = ctx.next_label("gettype_nullable_pointer_null");
    let done = ctx.next_label("gettype_nullable_pointer_done");
    ctx.load_value_to_result(value)?;
    abi::emit_branch_if_int_result_zero(ctx.emitter, &null_case);
    emit_type_name_result(ctx, b"integer");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&null_case);
    emit_type_name_result(ctx, b"NULL");
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits `gettype()` for an inline tagged scalar by dispatching on its tag word.
pub(in crate::codegen::lower_inst) fn emit_tagged_scalar_gettype(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let null_case = ctx.next_label("gettype_tagged_null");
    let done = ctx.next_label("gettype_tagged_done");
    ctx.load_value_to_result(value)?;
    crate::codegen::sentinels::emit_branch_if_tagged_scalar_null(ctx.emitter, &null_case);
    emit_type_name_result(ctx, b"integer");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&null_case);
    emit_type_name_result(ctx, b"NULL");
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits `gettype()` for a boxed Mixed or Union payload by dispatching on runtime tags.
pub(in crate::codegen::lower_inst) fn emit_mixed_gettype(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let integer_case = ctx.next_label("gettype_mixed_integer");
    let double_case = ctx.next_label("gettype_mixed_double");
    let string_case = ctx.next_label("gettype_mixed_string");
    let boolean_case = ctx.next_label("gettype_mixed_boolean");
    let null_case = ctx.next_label("gettype_mixed_null");
    let array_case = ctx.next_label("gettype_mixed_array");
    let object_case = ctx.next_label("gettype_mixed_object");
    let resource_case = ctx.next_label("gettype_mixed_resource");
    let done = ctx.next_label("gettype_mixed_done");
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    emit_branch_on_gettype_mixed_tag(ctx, 0, &integer_case);
    emit_branch_on_gettype_mixed_tag(ctx, 1, &string_case);
    emit_branch_on_gettype_mixed_tag(ctx, 2, &double_case);
    emit_branch_on_gettype_mixed_tag(ctx, 3, &boolean_case);
    emit_branch_on_gettype_mixed_tag(ctx, 4, &array_case);
    emit_branch_on_gettype_mixed_tag(ctx, 5, &array_case);
    let callable_case = ctx.next_label("gettype_mixed_callable");
    emit_branch_on_gettype_mixed_tag(ctx, 6, &object_case);
    emit_branch_on_gettype_mixed_tag(ctx, 10, &callable_case);
    emit_branch_on_gettype_mixed_tag(ctx, 9, &resource_case);
    abi::emit_jump(ctx.emitter, &null_case);

    emit_mixed_gettype_case(ctx, &integer_case, b"integer", &done);
    emit_mixed_gettype_case(ctx, &double_case, b"double", &done);
    emit_mixed_gettype_case(ctx, &string_case, b"string", &done);
    emit_mixed_gettype_case(ctx, &boolean_case, b"boolean", &done);
    emit_mixed_gettype_case(ctx, &null_case, b"NULL", &done);
    emit_mixed_gettype_case(ctx, &array_case, b"array", &done);
    emit_mixed_gettype_case(ctx, &object_case, b"object", &done);
    let closed_resource = ctx.next_label("gettype_mixed_closed_resource");
    ctx.emitter.label(&resource_case);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("tbnz x1, #63, {closed_resource}")), // a negative payload preserves the id of a closed resource
        Arch::X86_64 => {
            ctx.emitter.instruction("test rdi, rdi");                           // inspect the signed native resource payload
            ctx.emitter.instruction(&format!("js {closed_resource}"));          // a negative payload belongs to a closed resource
        }
    }
    emit_type_name_result(ctx, b"resource");
    abi::emit_jump(ctx.emitter, &done);
    emit_mixed_gettype_case(ctx, &closed_resource, b"resource (closed)", &done);
    // -- a callable descriptor: an implicit callable is the string or array it came from --
    ctx.emitter.label(&callable_case);
    let payload = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    };
    // A missed read boxed into the Mixed leaves no descriptor behind the tag.
    crate::codegen_support::callable_descriptor::emit_branch_if_missing_descriptor(
        ctx.emitter, payload, &null_case,
    );
    crate::codegen_support::callable_descriptor::emit_branch_on_descriptor_origin(
        ctx.emitter, payload, &string_case, &array_case,
    );
    abi::emit_jump(ctx.emitter, &object_case);
    ctx.emitter.label(&done);
    Ok(())
}

/// Branches to a `gettype()` case when the unboxed Mixed runtime tag matches.
pub(in crate::codegen::lower_inst) fn emit_branch_on_gettype_mixed_tag(ctx: &mut FunctionContext<'_>, tag: u8, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x0, #{}", tag));              // compare the unboxed Mixed tag against this gettype() case
            ctx.emitter.instruction(&format!("b.eq {}", label));                // branch to the matching gettype() type-name case
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {}", tag));              // compare the unboxed Mixed tag against this gettype() case
            ctx.emitter.instruction(&format!("je {}", label));                  // branch to the matching gettype() type-name case
        }
    }
}

/// Selects one static PHP type-name string and rejoins the `gettype()` dispatch.
pub(in crate::codegen::lower_inst) fn emit_mixed_gettype_case(ctx: &mut FunctionContext<'_>, label: &str, type_name: &[u8], done: &str) {
    ctx.emitter.label(label);
    emit_type_name_result(ctx, type_name);
    abi::emit_jump(ctx.emitter, done);
}

/// Returns PHP's `gettype()` spelling for concrete statically known types.
pub(in crate::codegen::lower_inst) fn static_gettype_name(ty: &PhpType) -> Option<&'static [u8]> {
    match ty {
        PhpType::Int => Some(b"integer".as_slice()),
        PhpType::Float => Some(b"double".as_slice()),
        PhpType::Str => Some(b"string".as_slice()),
        PhpType::Bool | PhpType::False => Some(b"boolean".as_slice()),
        PhpType::Void | PhpType::Never => Some(b"NULL".as_slice()),
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => {
            Some(b"array".as_slice())
        }
        PhpType::Callable => Some(b"object".as_slice()),
        PhpType::Object(_) => Some(b"object".as_slice()),
        PhpType::Pointer(_) => Some(b"pointer".as_slice()),
        PhpType::Buffer(_) => Some(b"buffer".as_slice()),
        // A packed value is a record address (a buffer element or nested record), which the
        // checker types `ptr<T>`, so it names itself like a pointer.
        PhpType::Packed(_) => Some(b"pointer".as_slice()),
        PhpType::Resource(_) => Some(b"resource".as_slice()),
        PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_) | PhpType::TaggedScalar | PhpType::Narrow(_) => None,
    }
}

/// Emits a static PHP type-name string into the target string result registers.
pub(in crate::codegen::lower_inst) fn emit_type_name_result(ctx: &mut FunctionContext<'_>, type_name: &[u8]) {
    let (label, len) = ctx.data.add_string(type_name);
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
}

/// Emits the reported PHP version string into the string result registers.
///
/// The value is `crate::web_prelude::PhpVersion::version_string()` for the compilation's
/// `--php-version` profile — the PHP LANGUAGE version elephc targets, never elephc's own
/// package version. Reference PHP 8.5.6 reports `8.5.6` here; elephc reports `8.5.0`, the
/// same deliberate `.0` divergence `opcache_get_configuration()['version']['version']` already
/// makes (see `PhpVersion::version_string` for the rule).
pub(in crate::codegen::lower_inst) fn emit_reported_php_version(ctx: &mut FunctionContext<'_>) {
    let version = crate::codegen::compile_php_version().version_string();
    let (label, len) = ctx.data.add_string(version.as_bytes());
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
}

/// Lowers `phpversion()` and `phpversion($extension)`.
///
/// - `phpversion()` folds to a static string (result type `Str`).
/// - `phpversion($extension)` folds to `string|false`, which the backend represents as a
///   boxed `Mixed` cell (result type `Mixed`, matching the builtin's `eir_result_type`). A
///   loaded extension yields the SAME version string as `phpversion()` — reference PHP reports
///   the interpreter's own version for every bundled extension (verified on 8.5.6: `Core`,
///   `json`, `pcre`, `Zend OPcache`, … all report `8.5.6`), and every extension elephc reports
///   as loaded is a bundled-equivalent, so there is no per-extension version to track. An
///   unknown extension yields `false`.
///
/// MEMBERSHIP IS `extension_loaded()`'s, EXACTLY: both the literal fold and the dynamic
/// membership test go through [`extension_is_loaded`] / [`dynamic_extension_loaded_candidates`],
/// so `phpversion($e) !== false` and `extension_loaded($e)` cannot disagree — including for the
/// bridges linked into this particular compilation.
///
/// WHY THE DECISION LIVES HERE AND NOT IN THE CHECKER: the effective extension set is
/// core ∪ `crate::codegen::linked_extensions()`, and the linked set is only complete after type
/// checking (it includes bridges auto-detected from `check_result.required_libraries`). A
/// checker-side or EIR-side fold would therefore see a SMALLER set than this one and could
/// answer `false` where codegen answers a string. Typing the whole one-argument arity as
/// `string|false` keeps the single decision point here, where the set is truthful.
pub(crate) fn lower_phpversion(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "phpversion", 0, 1)?;
    let Some(value) = inst.operands.first().copied() else {
        emit_reported_php_version(ctx);
        return store_if_result(ctx, inst);
    };
    if let Some(extension_name) = maybe_const_string_operand(ctx, value)? {
        if extension_is_loaded(&extension_name) {
            emit_reported_php_version(ctx);
            crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
        } else {
            emit_static_bool(ctx, false);
            crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
        }
    } else {
        lower_dynamic_phpversion(ctx, value)?;
    }
    store_if_result(ctx, inst)
}

/// Lowers a dynamic (non-literal) `phpversion($name)` over the effective extension set.
///
/// Same shape as [`lower_dynamic_extension_loaded`] — the runtime string is materialized into
/// one 16-byte temporary stack slot and compared against every baked candidate with
/// `__rt_strcasecmp`, matching PHP's case-insensitive extension-name lookup (verified on
/// reference 8.5.6: `phpversion('core')` and `phpversion('Core')` both return the version).
/// Only the *answer* differs: a match yields the boxed version string, a miss yields boxed
/// `false`.
///
/// The temporary slot must be released on BOTH exits, and the boxing happens after the
/// branches rejoin only for the matched arm, because the two arms box different tags. Each arm
/// therefore boxes its own value and jumps to the shared release.
pub(in crate::codegen::lower_inst) fn lower_dynamic_phpversion(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    if ctx.value_php_type(value)?.codegen_repr() != PhpType::Str {
        return Err(CodegenIrError::unsupported(
            "phpversion with non-string dynamic extension name",
        ));
    }
    let candidates = dynamic_extension_loaded_candidates();
    if candidates.is_empty() {
        emit_static_bool(ctx, false);
        crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
        return Ok(());
    }

    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    let matched_label = ctx.next_label("phpversion_dynamic_match");
    let done_label = ctx.next_label("phpversion_dynamic_done");
    for candidate in &candidates {
        emit_branch_if_saved_string_matches_ci(ctx, candidate.as_bytes(), &matched_label);
    }
    emit_static_bool(ctx, false);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&matched_label);
    emit_reported_php_version(ctx);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);

    ctx.emitter.label(&done_label);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Lowers `defined("NAME")` for compile-time string constant names.
///
/// Direct calls usually fold in EIR. This path still answers `Class::CONST`
/// names from module class/interface/enum metadata so registry and other
/// const-string `defined()` calls match PHP existence and visibility checks.
pub(crate) fn lower_defined(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "defined", 1)?;
    let value = expect_operand(inst, 0)?;
    let constant_name = const_string_operand(ctx, value)?;
    emit_static_bool(ctx, literal_constant_is_defined(ctx, &constant_name));
    store_if_result(ctx, inst)
}

/// Returns true when a const-string `defined()` name exists as a global or class-like constant.
fn literal_constant_is_defined(ctx: &FunctionContext<'_>, constant_name: &str) -> bool {
    ctx.has_global_name(constant_name)
        || crate::intl::is_intl_constant(constant_name)
        || crate::types::class_like_constant_is_defined(
            &ctx.module.class_infos,
            &ctx.module.interface_infos,
            &ctx.module.enum_infos,
            constant_name,
            ctx.defined_class_scope(),
        )
}

/// Compile-time-known set of "loaded" PHP extensions for `extension_loaded()` and the regular
/// (non-Zend) list returned by `get_loaded_extensions(false)`.
///
/// KEEP IN SYNC with `crates/elephc-magician/src/interpreter/builtins/network_env/extension_loaded.rs`.
/// This is only the always-present core set. Extensions this compilation actually provides
/// (e.g. `hash`, `openssl` from linked bridges, and the injected PHP surfaces `PDO` / `mysqli`
/// riding the shared `elephc_pdo` archive) are added on top per-compilation via
/// `crate::codegen::linked_extensions()` — see [`extension_is_loaded`] and
/// `lower_get_loaded_extensions`. Magician mirrors this set but always adds `bcmath`, which it
/// implements directly; AOT adds `bcmath` only when `elephc_bcmath` is linked. Other bridge-linked
/// extensions and injected surfaces such as `PDO` and `mysqli` remain absent in eval because it
/// has no AOT link manifest (documented divergence: `extension_loaded('PDO')` and
/// `extension_loaded('mysqli')` are `false` in eval).
pub(crate) use crate::codegen_support::CORE_LOADED_EXTENSIONS;

/// Compile-time-known set of loaded Zend extensions returned by `get_loaded_extensions(true)`.
///
/// Elephc ships the OPcache Zend extension but no Xdebug, so this list holds only "Zend OPcache".
/// KEEP IN SYNC with `crates/elephc-magician/src/interpreter/builtins/network_env/get_loaded_extensions.rs`.
pub(crate) const ZEND_LOADED_EXTENSIONS: &[&str] = &["Zend OPcache"];

/// Returns true when `name` matches an always-present core extension OR an extension
/// this compilation actually provides (`crate::codegen::linked_extensions()`),
/// compared case-insensitively.
///
/// Mirrors PHP's case-insensitive extension-name comparison: only the canonical names match
/// (e.g. "opcache" is not an alias for "Zend OPcache"). The linked set is populated by the
/// pipeline before codegen from the bridges this program links (e.g. `hash` when a program
/// uses `hash()`) plus the injected PHP surfaces (`PDO` under `--with-pdo` or detected PDO
/// usage, `mysqli` for the mysqli surface — both ride the same `elephc_pdo` archive, so the
/// archive alone identifies neither), so a bridge-free program reports only the core set.
pub(in crate::codegen::lower_inst) fn extension_is_loaded(name: &str) -> bool {
    CORE_LOADED_EXTENSIONS
        .iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(name))
        || crate::codegen::linked_extensions()
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

/// Lowers `extension_loaded($extension)` over the effective extension set.
///
/// A literal name const-folds to a static boolean (no runtime cost). A dynamic name is lowered
/// to a case-insensitive membership test against the same effective set (core ∪ linked bridges),
/// which is baked into the binary at compile time — see [`lower_dynamic_extension_loaded`].
pub(crate) fn lower_extension_loaded(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "extension_loaded", 1)?;
    let value = expect_operand(inst, 0)?;
    if let Some(extension_name) = maybe_const_string_operand(ctx, value)? {
        emit_static_bool(ctx, extension_is_loaded(&extension_name));
    } else {
        lower_dynamic_extension_loaded(ctx, value)?;
    }
    store_if_result(ctx, inst)
}

/// Lowers a dynamic (non-literal) `extension_loaded($name)` membership test.
///
/// The extension set is fully known at compile time (core ∪ the bridges this program links), so
/// only the *name* is dynamic. The runtime string is materialized into one 16-byte temporary
/// stack slot (pointer + length) and compared against every baked candidate with
/// `__rt_strcasecmp`, matching PHP's case-insensitive extension-name lookup
/// (`extension_loaded('JSON') === extension_loaded('json')`).
///
/// The temporary slot is read back from SP before each comparison rather than being kept in a
/// register, because `__rt_strcasecmp` receives its arguments in caller-saved registers. The slot
/// itself survives every call: `__rt_strcasecmp` is a leaf helper that never touches SP.
pub(in crate::codegen::lower_inst) fn lower_dynamic_extension_loaded(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    if ctx.value_php_type(value)?.codegen_repr() != PhpType::Str {
        return Err(CodegenIrError::unsupported(
            "extension_loaded with non-string dynamic name",
        ));
    }
    let candidates = dynamic_extension_loaded_candidates();
    if candidates.is_empty() {
        emit_static_bool(ctx, false);
        return Ok(());
    }

    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    let matched_label = ctx.next_label("extension_loaded_dynamic_match");
    let done_label = ctx.next_label("extension_loaded_dynamic_done");
    for candidate in &candidates {
        emit_branch_if_saved_string_matches_ci(ctx, candidate.as_bytes(), &matched_label);
    }
    emit_static_bool(ctx, false);
    abi::emit_jump(ctx.emitter, &done_label);

    ctx.emitter.label(&matched_label);
    emit_static_bool(ctx, true);

    ctx.emitter.label(&done_label);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Returns the effective extension set a dynamic `extension_loaded()` test compares against.
///
/// This is exactly the set [`extension_is_loaded`] folds against for a literal name: the
/// always-present core extensions plus the canonical names of the bridges actually linked into
/// this compilation, de-duplicated case-insensitively so a bridge that shadows a core name is not
/// compared twice.
pub(in crate::codegen::lower_inst) fn dynamic_extension_loaded_candidates() -> Vec<String> {
    let mut candidates: Vec<String> = CORE_LOADED_EXTENSIONS
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    for extension in crate::codegen::linked_extensions() {
        if !candidates
            .iter()
            .any(|candidate| candidate.eq_ignore_ascii_case(&extension))
        {
            candidates.push(extension);
        }
    }
    candidates
}
