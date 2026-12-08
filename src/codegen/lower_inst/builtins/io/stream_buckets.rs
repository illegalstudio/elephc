//! Purpose:
//! Stream bucket construction and brigade mutation.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Raises php's catchable `TypeError` for a brigade argument that cannot be a brigade.
///
/// php's `$brigade` is a resource; elephc's own brigades are `stdClass` objects handed to the
/// filter callback, so an OBJECT argument is accepted (php's own object case is unreachable
/// here) and every scalar is rejected with php's exact wording. Only statically known types
/// reach this: a `Mixed` argument keeps the existing runtime tag probe.
fn emit_brigade_type_error_with(ctx: &mut FunctionContext<'_>, function_name: &str, given: &str) {
    let message = format!(
        "{}(): Argument #1 ($brigade) must be of type resource, {given} given",
        function_name
    );
    super::super::exceptions::emit_type_error(ctx, &message);
}

/// Rejects a brigade argument that is statically known to be a non-brigade value.
///
/// `Int` is special: an untyped `$in`/`$out` parameter is typed Int by the checker while the
/// dispatcher hands it the brigade OBJECT, so only a runtime heap/kind guard separates a real
/// brigade from a scalar literal. Every other scalar type is known at compile time and names
/// itself the way php does; objects, resources and `Mixed` keep the existing probes.
fn emit_brigade_argument_check(
    ctx: &mut FunctionContext<'_>,
    function_name: &str,
    brigade_ty: &PhpType,
    arm_reg: &str,
    x86_reg: &str,
) {
    match brigade_ty.codegen_repr() {
        PhpType::Str => emit_brigade_type_error_with(ctx, function_name, "string"),
        PhpType::Float => emit_brigade_type_error_with(ctx, function_name, "float"),
        PhpType::Void => emit_brigade_type_error_with(ctx, function_name, "null"),
        PhpType::Array(_) => emit_brigade_type_error_with(ctx, function_name, "array"),
        PhpType::Bool => {
            let is_false = ctx.next_label("sbb_false");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cbz {arm_reg}, {is_false}")); // false payload
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("test {x86_reg}, {x86_reg}")); // test the flag or mask
                    ctx.emitter.instruction(&format!("jz {is_false}"));         // branch to {is_false}
                }
            }
            emit_brigade_type_error_with(ctx, function_name, "true");
            ctx.emitter.label(&is_false);
            emit_brigade_type_error_with(ctx, function_name, "false");
        }
        PhpType::Int => {
            let bad = emit_brigade_pointer_guard(ctx, arm_reg, x86_reg);
            let ok = ctx.next_label("sbb_brigade_ok");
            abi::emit_jump(ctx.emitter, &ok);                                   // a real brigade skips the error
            ctx.emitter.label(&bad);
            emit_brigade_type_error_with(ctx, function_name, "int");
            ctx.emitter.label(&ok);
        }
        _ => {}
    }
}

/// Branches to the returned label unless `reg` holds a live managed OBJECT pointer.
///
/// The brigade argument cannot be type-checked statically: an untyped `$in`/`$out` parameter is
/// typed Int by the checker while the dispatcher hands it the brigade OBJECT, so a compile-time
/// resource check rejected every real filter. The value itself still separates the two — a real
/// brigade is a heap object (kind 6), and a scalar literal is not even inside the heap window —
/// so the guard checks both before anything dereferences it.
fn emit_brigade_pointer_guard(
    ctx: &mut FunctionContext<'_>,
    arm_reg: &str,
    x86_reg: &str,
) -> String {
    let bad = ctx.next_label("sbb_bad_brigade");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            let _ = x86_reg;
            abi::emit_symbol_address(ctx.emitter, "x9", "_heap_buf");
            ctx.emitter.instruction(&format!("cmp {arm_reg}, x9"));             // below the managed heap: a scalar, not an object
            ctx.emitter.instruction(&format!("b.lo {bad}"));                    // branch to {bad}
            abi::emit_symbol_address(ctx.emitter, "x9", "_heap_off");
            ctx.emitter.instruction("ldr x9, [x9]");                            // current bump extent
            abi::emit_symbol_address(ctx.emitter, "x10", "_heap_buf");
            ctx.emitter.instruction("add x9, x10, x9");                         // live heap end
            ctx.emitter.instruction(&format!("cmp {arm_reg}, x9"));             // at or past the end: not a live object
            ctx.emitter.instruction(&format!("b.hs {bad}"));                    // branch to {bad}
            ctx.emitter.instruction(&format!("ldrb w9, [{arm_reg}, #-8]"));     // the heap kind byte
            ctx.emitter.instruction("cmp w9, #4");                              // 4 = stdClass brigade
            ctx.emitter.instruction(&format!("b.eq {bad}_ok"));                 // branch to {bad}_ok
            ctx.emitter.instruction("cmp w9, #6");                              // 6 = declared-class instance
            ctx.emitter.instruction(&format!("b.ne {bad}"));                    // branch to {bad}
            ctx.emitter.label(&format!("{bad}_ok"));
        }
        Arch::X86_64 => {
            let _ = arm_reg;
            abi::emit_symbol_address(ctx.emitter, "r9", "_heap_buf");
            ctx.emitter.instruction(&format!("cmp {x86_reg}, r9"));             // below the managed heap: a scalar
            ctx.emitter.instruction(&format!("jb {bad}"));                      // branch to {bad}
            abi::emit_symbol_address(ctx.emitter, "r9", "_heap_off");
            ctx.emitter.instruction("mov r9, QWORD PTR [r9]");                  // move the value
            abi::emit_symbol_address(ctx.emitter, "r10", "_heap_buf");
            ctx.emitter.instruction("add r9, r10");                             // live heap end
            ctx.emitter.instruction(&format!("cmp {x86_reg}, r9"));             // compare against the expected value
            ctx.emitter.instruction(&format!("jae {bad}"));                     // branch to {bad}
            ctx.emitter.instruction(&format!("movzx r9d, BYTE PTR [{x86_reg} - 8]")); // the heap kind byte
            ctx.emitter.instruction("cmp r9d, 4");                              // 4 = stdClass brigade
            ctx.emitter.instruction(&format!("je {bad}_ok"));                   // branch to {bad}_ok
            ctx.emitter.instruction("cmp r9d, 6");                              // 6 = declared-class instance
            ctx.emitter.instruction(&format!("jne {bad}"));                     // branch to {bad}
            ctx.emitter.label(&format!("{bad}_ok"));
        }
    }
    bad
}

/// Lowers `stream_bucket_new(stream, data)` into a stdClass-backed bucket object.
pub(crate) fn lower_stream_bucket_new(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_bucket_new", 2)?;
    let stream = expect_operand(inst, 0)?;
    let data_value = expect_operand(inst, 1)?;
    // php's `$stream` parameter is a real resource: `stream_bucket_new(null, "x")` raises a
    // catchable TypeError. The old lowering loaded the value and never looked at it, so a null
    // reached the bucket builder and dereferenced address zero.
    load_stream_fd_to_result(ctx, stream, "stream_bucket_new")?;
    load_string_to_result(ctx, data_value, "stream_bucket_new buffer")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_stream_bucket_new_aarch64(ctx),
        Arch::X86_64 => lower_stream_bucket_new_x86_64(ctx),
    }
    store_if_result(ctx, inst)
}

/// Lowers `stream_bucket_make_writeable(brigade)` by popping the brigade head.
pub(crate) fn lower_stream_bucket_make_writeable(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_bucket_make_writeable", 1)?;
    let brigade = expect_operand(inst, 0)?;
    let arg_ty = ctx.load_value_to_result(brigade)?;
    let arg_is_mixed = matches!(arg_ty, PhpType::Mixed | PhpType::Union(_));
    if !arg_is_mixed {
        emit_brigade_argument_check(
            ctx,
            "stream_bucket_make_writeable",
            &arg_ty,
            "x0",
            "rax",
        );
    }
    let (buckets_sym, buckets_len) = ctx.data.add_string(b"_buckets");
    let return_null = ctx.next_label("sbmw_null");
    let done = ctx.next_label("sbmw_done");
    let release_null = ctx.next_label("sbmw_release_getter_null");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            if arg_is_mixed {
                ctx.emitter.instruction(&format!("cbz x0, {}", return_null));   // null Mixed means there is no brigade object
                ctx.emitter.instruction("ldr x9, [x0]");                        // load the Mixed runtime tag
                ctx.emitter.instruction("cmp x9, #6");                          // tag 6 identifies object values
                ctx.emitter.instruction(&format!("b.ne {}", return_null));      // non-object brigades are empty
                ctx.emitter.instruction("ldr x0, [x0, #8]");                    // unbox the stdClass object pointer
            }
            ctx.emitter.instruction(&format!("cbz x0, {}", return_null));       // missing brigade object returns null
            abi::emit_symbol_address(ctx.emitter, "x1", &buckets_sym);
            ctx.emitter.instruction(&format!("mov x2, #{}", buckets_len));      // pass the `_buckets` property-name length
            abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
            abi::emit_push_reg(ctx.emitter, "x0");
            ctx.emitter.instruction(&format!("cbz x0, {}", release_null));      // missing `_buckets` property returns null
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the property Mixed tag
            ctx.emitter.instruction("cmp x9, #4");                              // tag 4 identifies indexed arrays
            ctx.emitter.instruction(&format!("b.ne {}", release_null));         // non-array `_buckets` is treated as empty
            ctx.emitter.instruction("ldr x9, [x0, #8]");                        // unbox the indexed-array pointer
            ctx.emitter.instruction(&format!("cbz x9, {}", release_null));      // null array payload returns null
            ctx.emitter.instruction("ldr x10, [x9]");                           // load the indexed-array length
            ctx.emitter.instruction(&format!("cbz x10, {}", release_null));     // an empty brigade returns null
            ctx.emitter.instruction("mov x0, x9");                              // pass the array pointer to array_shift
            abi::emit_call_label(ctx.emitter, "__rt_array_shift");
            // -- preserve the transferred bucket while retiring the property getter --
            abi::emit_push_reg(ctx.emitter, "x0");
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
            abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the null-result path
            ctx.emitter.label(&release_null);
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
            ctx.emitter.label(&return_null);
            emit_null_mixed(ctx);
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            if arg_is_mixed {
                ctx.emitter.instruction("test rax, rax");                       // null Mixed means there is no brigade object
                ctx.emitter.instruction(&format!("jz {}", return_null));        // branch to the PHP null result
                ctx.emitter.instruction("mov r10, QWORD PTR [rax]");            // load the Mixed runtime tag
                ctx.emitter.instruction("cmp r10, 6");                          // tag 6 identifies object values
                ctx.emitter.instruction(&format!("jne {}", return_null));       // non-object brigades are empty
                ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");        // unbox the stdClass object pointer
            }
            ctx.emitter.instruction("test rax, rax");                           // missing brigade object returns null
            ctx.emitter.instruction(&format!("jz {}", return_null));            // branch to the PHP null result
            ctx.emitter.instruction("mov rdi, rax");                            // pass the brigade object to stdClass lookup
            abi::emit_symbol_address(ctx.emitter, "rsi", &buckets_sym);
            ctx.emitter.instruction(&format!("mov rdx, {}", buckets_len));      // pass the `_buckets` property-name length
            abi::emit_call_label(ctx.emitter, "__rt_stdclass_get");
            abi::emit_push_reg(ctx.emitter, "rax");
            ctx.emitter.instruction("test rax, rax");                           // missing `_buckets` property returns null
            ctx.emitter.instruction(&format!("jz {}", release_null));           // branch to the PHP null result
            ctx.emitter.instruction("mov r10, QWORD PTR [rax]");                // load the property Mixed tag
            ctx.emitter.instruction("cmp r10, 4");                              // tag 4 identifies indexed arrays
            ctx.emitter.instruction(&format!("jne {}", release_null));          // non-array `_buckets` is treated as empty
            ctx.emitter.instruction("mov r10, QWORD PTR [rax + 8]");            // unbox the indexed-array pointer
            ctx.emitter.instruction("test r10, r10");                           // null array payload returns null
            ctx.emitter.instruction(&format!("jz {}", release_null));           // branch to the PHP null result
            ctx.emitter.instruction("mov r11, QWORD PTR [r10]");                // load the indexed-array length
            ctx.emitter.instruction("test r11, r11");                           // an empty brigade returns null
            ctx.emitter.instruction(&format!("jz {}", release_null));           // branch to the PHP null result
            ctx.emitter.instruction("mov rdi, r10");                            // pass the array pointer to array_shift
            abi::emit_call_label(ctx.emitter, "__rt_array_shift");
            // -- preserve the transferred bucket while retiring the property getter --
            abi::emit_push_reg(ctx.emitter, "rax");
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 16);
            abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
            abi::emit_pop_reg(ctx.emitter, "rax");
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the null-result path
            ctx.emitter.label(&release_null);
            abi::emit_pop_reg(ctx.emitter, "rax");
            abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
            ctx.emitter.label(&return_null);
            emit_null_mixed(ctx);
            ctx.emitter.label(&done);
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `stream_bucket_append()` by adding the bucket at the brigade tail.
pub(crate) fn lower_stream_bucket_append(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_stream_bucket_insert(ctx, inst, false)
}

/// Lowers `stream_bucket_prepend()` by adding the bucket at the brigade head.
pub(crate) fn lower_stream_bucket_prepend(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_stream_bucket_insert(ctx, inst, true)
}

/// Lowers append/prepend insertion over a brigade object's `_buckets` array.
pub(super) fn lower_stream_bucket_insert(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    prepend: bool,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_bucket_append/prepend", 2)?;
    let brigade = expect_operand(inst, 0)?;
    let bucket = expect_operand(inst, 1)?;
    let brigade_ty = ctx.load_value_to_result(brigade)?;
    let brigade_is_mixed = matches!(brigade_ty, PhpType::Mixed | PhpType::Union(_));
    if !brigade_is_mixed {
        let name = if prepend { "stream_bucket_prepend" } else { "stream_bucket_append" };
        emit_brigade_argument_check(ctx, name, &brigade_ty, "x0", "rax");
    }
    let (buckets_sym, buckets_len) = ctx.data.add_string(b"_buckets");
    let done = ctx.next_label("sba_done");
    let init = ctx.next_label("sba_init");
    let existing = ctx.next_label("sba_existing");
    match ctx.emitter.target.arch {
        Arch::AArch64 => lower_stream_bucket_insert_aarch64(
            ctx,
            bucket,
            brigade_is_mixed,
            prepend,
            &buckets_sym,
            buckets_len,
            &done,
            &init,
            &existing,
        )?,
        Arch::X86_64 => lower_stream_bucket_insert_x86_64(
            ctx,
            bucket,
            brigade_is_mixed,
            prepend,
            &buckets_sym,
            buckets_len,
            &done,
            &init,
            &existing,
        )?,
    }
    store_if_result(ctx, inst)
}

/// The prefixes php-src resolves to a non-local wrapper. `data:` carries no slashes
/// because the RFC 2397 wrapper is registered for the bare scheme too.
const NON_LOCAL_PATH_PREFIXES: [&str; 5] = ["http://", "https://", "ftp://", "ftps://", "data:"];

/// Answers `stream_is_local()` for a path whose bytes are known at compile time.
///
/// Kept beside the runtime classifier in `stream_is_local.rs`, which applies the same
/// rule to a path that only exists at run time; the two must agree.
fn const_path_is_local(path: &str) -> bool {
    let bytes = path.as_bytes();
    !NON_LOCAL_PATH_PREFIXES.iter().any(|prefix| {
        // Compare BYTES, not a `&str` prefix: slicing a UTF-8 string at a byte length can
        // land inside a code point and panic the compiler on a perfectly valid filename
        // such as "ééé". Only ASCII scheme prefixes matter here.
        bytes.len() >= prefix.len() && bytes[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
    })
}

/// Lowers `stream_is_local(stream_or_path)`, which accepts a stream resource or a path.
pub(crate) fn lower_stream_is_local(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_is_local", 1)?;
    let stream = expect_operand(inst, 0)?;
    // If the arg is a string literal, check the scheme prefix at compile time.
    if let Some(path) = optional_const_string_operand(ctx, stream)? {
        emit_bool_result(ctx, const_path_is_local(&path));
        return store_if_result(ctx, inst);
    }
    // A path that only exists at run time — an array element, a loop variable — goes to the
    // runtime classifier, which applies the same rule to the bytes.
    if matches!(ctx.value_php_type(stream)?, PhpType::Str) {
        load_string_to_result(ctx, stream, "stream_is_local path")?;
        abi::emit_call_label(ctx.emitter, "__rt_stream_is_local_path");
        return store_if_result(ctx, inst);
    }
    // For a resource argument, consume the URL identity frozen into its StreamState.
    load_open_stream_handle_to_result(ctx, stream, "stream_is_local")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_call_label(ctx.emitter, "__rt_stream_state");
            ctx.emitter.instruction(&format!(
                "ldr x9, [x0, #{}]", STREAM_OWNERSHIP_FLAGS_OFFSET
            ));                                                                 // load instance-local stream flags
            ctx.emitter.instruction(&format!(
                "tst x9, #{}", STREAM_STATE_FLAG_IS_URL
            ));                                                                 // does this stream instance use a URL wrapper?
            ctx.emitter.instruction("cset x0, eq");                             // URL streams are non-local; all other streams are local
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the opaque stream handle to the state resolver
            abi::emit_call_label(ctx.emitter, "__rt_stream_state");
            ctx.emitter.instruction(&format!(
                "mov rax, QWORD PTR [rax + {}]", STREAM_OWNERSHIP_FLAGS_OFFSET
            ));                                                                 // load instance-local stream flags
            ctx.emitter.instruction(&format!(
                "test rax, {}", STREAM_STATE_FLAG_IS_URL
            ));                                                                 // does this stream instance use a URL wrapper?
            ctx.emitter.instruction("sete al");                                 // URL streams are non-local; all other streams are local
            ctx.emitter.instruction("movzx eax, al");                           // normalize the predicate to the PHP boolean ABI
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers `stream_supports_lock(stream)` as true after resource unboxing.
pub(crate) fn lower_stream_supports_lock(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_supports_lock", 1)?;
    let stream = expect_operand(inst, 0)?;
    // Not every stream locks: php-src answers from the stream's ops, and the memory and
    // output wrappers carry no lock option. Answering a blanket true told a caller that
    // `flock()` on `php://memory` would serialise anything.
    load_open_stream_handle_to_result(ctx, stream, "stream_supports_lock")?;
    if ctx.emitter.target.arch == Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the opaque stream handle
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_supports_lock");
    store_if_result(ctx, inst)
}

