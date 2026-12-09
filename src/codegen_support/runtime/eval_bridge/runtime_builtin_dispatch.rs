//! Purpose:
//! Emits the versioned C-ABI dispatcher for shared boxed-cell builtin helpers.
//!
//! Called from:
//! - The eval bridge runtime facade for every supported target.
//!
//! Key details:
//! - Input argument cells are borrowed; successful result cells transfer ownership
//!   through `result_out` to Magician.
//! - Unknown IDs and unsupported arities fail closed without invoking a helper.
//! - The incoming eval context survives helper calls in x23/r15 for protected callbacks.

use elephc_builtin_contract::{RuntimeBuiltinId, RuntimeBuiltinStatus};

use super::*;

/// Emits the AArch64 implementation of `__elephc_runtime_builtin_call_v1`.
pub(super) fn emit_aarch64_runtime_builtin_dispatch(emitter: &mut Emitter, features: RuntimeFeatures) {
    label_c_global(emitter, "__elephc_runtime_builtin_call_v1");
    emitter.instruction("sub sp, sp, #64");                                     // allocate an ABI-aligned dispatcher frame
    emitter.instruction("stp x19, x20, [sp]");                                  // preserve callee-saved ID and argument registers
    emitter.instruction("stp x21, x22, [sp, #16]");                             // preserve count and result-out registers
    emitter.instruction("str x23, [sp, #32]");                                  // preserve the callee-saved register retaining the eval context
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish a stable dispatcher frame pointer
    emitter.instruction("mov x19, x0");                                         // retain the typed runtime builtin ID
    emitter.instruction("mov x20, x1");                                         // retain the borrowed argument-pointer array
    emitter.instruction("mov x21, x2");                                         // retain the boxed argument count
    emitter.instruction("mov x22, x4");                                         // retain the caller-owned result-out slot
    emitter.instruction("mov x23, x3");                                         // retain the active eval context for protected argument callbacks
    emitter.instruction("cbz x22, __elephc_runtime_builtin_v1_fatal");          // reject a missing result ownership slot
    emitter.instruction("str xzr, [x22]");                                      // clear result-out before any fallible dispatch
    emitter.instruction("cbz x21, __elephc_runtime_builtin_v1_dispatch");       // zero-arity calls need no argument array
    emitter.instruction("cbz x20, __elephc_runtime_builtin_v1_fatal");          // non-empty calls require a readable pointer array
    emitter.label("__elephc_runtime_builtin_v1_dispatch");

    for (id, label) in runtime_dispatch_labels().into_iter()
        .filter(|(id, _)| !id.is_mbstring() || features.mbstring || features.eval_bridge) {
        emitter.instruction(&format!("cmp x19, #{}", id.as_u32()));             // compare the retained builtin ID with this arm's contract value
        emitter.instruction(&format!("b.eq {label}"));                          // dispatch to the matching builtin arm
    }
    emitter.instruction("b __elephc_runtime_builtin_v1_unsupported");           // unknown IDs fail closed

    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Boolval, "boolval", "__elephc_eval_value_cast_bool");
    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Floatval, "floatval", "__elephc_eval_value_cast_float");
    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Intval, "intval", "__elephc_eval_value_cast_int");
    emit_tokenizer_location_case(emitter, Arch::AArch64);
    emit_aarch64_is_array_case(emitter);
    emit_aarch64_bool_predicate_case(emitter, RuntimeBuiltinId::IsNull, "is_null", "__elephc_eval_value_is_null");
    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Abs, "abs", "__elephc_eval_value_abs");
    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Ceil, "ceil", "__elephc_eval_value_ceil");
    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Floor, "floor", "__elephc_eval_value_floor");
    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Sqrt, "sqrt", "__elephc_eval_value_sqrt");
    emit_aarch64_binary_case(emitter, RuntimeBuiltinId::Fdiv, "fdiv", "__elephc_eval_value_fdiv");
    emit_aarch64_binary_case(emitter, RuntimeBuiltinId::Fmod, "fmod", "__elephc_eval_value_fmod");
    emit_aarch64_binary_case(emitter, RuntimeBuiltinId::Pow, "pow", "__elephc_eval_value_pow");
    emit_aarch64_round_case(emitter);
    emit_aarch64_unary_case(emitter, RuntimeBuiltinId::Strrev, "strrev", "__elephc_eval_value_strrev");
    emit_aarch64_binary_case(emitter, RuntimeBuiltinId::ArrayKeyExists, "array_key_exists", "__elephc_eval_value_array_key_exists");
    emit_aarch64_zero_arg_boxed_int_case(emitter, RuntimeBuiltinId::ObGetLevel, "ob_get_level", "__elephc_eval_ob_level");
    emit_aarch64_ob_length_case(emitter);
    emit_aarch64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObClean, "ob_clean");
    emit_aarch64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObFlush, "ob_flush");
    emit_aarch64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObEndClean, "ob_end_clean");
    emit_aarch64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObEndFlush, "ob_end_flush");
    super::serialization::emit_cases(emitter);
    super::memory::emit_cases(emitter);

    if features.mbstring || features.eval_bridge {
        super::mbstring::emit_aarch64_mbstring(emitter, features.mbregex);
    }
    emit_aarch64_headers_sent_case(emitter);
    emit_aarch64_headers_list_case(emitter);
    emit_aarch64_header_remove_case(emitter);
    emit_aarch64_header_case(emitter);
    emit_aarch64_http_response_code_case(emitter);

    emitter.label("__elephc_runtime_builtin_v1_result");
    emitter.instruction("cbz x0, __elephc_runtime_builtin_v1_fatal");           // null helper results report runtime failure
    emitter.instruction("str x0, [x22]");                                       // transfer the fresh boxed result to the caller
    emitter.instruction(&format!("mov w0, #{}", RuntimeBuiltinStatus::Success as i32)); // report Success through the versioned status contract
    emitter.instruction("b __elephc_runtime_builtin_v1_done");                  // return success after ownership transfer
    emitter.label("__elephc_runtime_builtin_v1_fatal");
    emitter.instruction(&format!("mov w0, #{}", RuntimeBuiltinStatus::RuntimeFatal as i32)); // report RuntimeFatal; result-out stays null
    emitter.instruction("b __elephc_runtime_builtin_v1_done");                  // return failure with a null result slot
    emitter.label("__elephc_runtime_builtin_v1_unsupported");
    emitter.instruction(&format!("mov w0, #{}", RuntimeBuiltinStatus::Unsupported as i32)); // report Unsupported for unknown IDs and arities
    emitter.label("__elephc_runtime_builtin_v1_done");
    emitter.instruction("ldp x19, x20, [sp]");                                  // restore callee-saved ID and arguments
    emitter.instruction("ldp x21, x22, [sp, #16]");                             // restore callee-saved count and result slot
    emitter.instruction("ldr x23, [sp, #32]");                                  // restore the caller's context register on every status path
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the dispatcher frame
    emitter.instruction("ret");                                                 // return the version-one runtime status
}

/// Emits the x86_64 implementation of `__elephc_runtime_builtin_call_v1`.
pub(super) fn emit_x86_64_runtime_builtin_dispatch(emitter: &mut Emitter, features: RuntimeFeatures) {
    label_c_global(emitter, "__elephc_runtime_builtin_call_v1");
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable dispatcher frame
    emitter.instruction("push rbx");                                            // preserve the typed runtime builtin ID
    emitter.instruction("push r12");                                            // preserve the borrowed argument-pointer array
    emitter.instruction("push r13");                                            // preserve the boxed argument count
    emitter.instruction("push r14");                                            // preserve the caller-owned result-out slot and call alignment
    emitter.instruction("push r15");                                            // preserve the register retaining the incoming eval context
    emitter.instruction("sub rsp, 8");                                          // maintain SysV alignment after saving five working registers
    emitter.instruction("mov ebx, edi");                                        // retain the typed runtime builtin ID
    emitter.instruction("mov r12, rsi");                                        // retain the borrowed argument-pointer array
    emitter.instruction("mov r13, rdx");                                        // retain the boxed argument count
    emitter.instruction("mov r14, r8");                                         // retain the caller-owned result-out slot
    emitter.instruction("mov r15, rcx");                                        // retain the active eval context for protected argument callbacks
    emitter.instruction("test r14, r14");                                       // validate the result ownership slot
    emitter.instruction("jz __elephc_runtime_builtin_v1_fatal_x86");            // reject a missing result-out pointer
    emitter.instruction("mov QWORD PTR [r14], 0");                              // clear result-out before fallible dispatch
    emitter.instruction("test r13, r13");                                       // zero-arity calls need no argument array
    emitter.instruction("jz __elephc_runtime_builtin_v1_dispatch_x86");         // proceed directly for zero-argument helpers
    emitter.instruction("test r12, r12");                                       // non-empty calls require a readable pointer array
    emitter.instruction("jz __elephc_runtime_builtin_v1_fatal_x86");            // fail closed for a missing argument array
    emitter.label("__elephc_runtime_builtin_v1_dispatch_x86");

    for (id, label) in runtime_dispatch_labels().into_iter()
        .filter(|(id, _)| !id.is_mbstring() || features.mbstring || features.eval_bridge) {
        emitter.instruction(&format!("cmp ebx, {}", id.as_u32()));              // compare the retained builtin ID with this arm's contract value
        emitter.instruction(&format!("je {label}_x86"));                        // dispatch to the matching builtin arm
    }
    emitter.instruction("jmp __elephc_runtime_builtin_v1_unsupported_x86");     // unknown IDs fail closed

    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Boolval, "boolval", "__elephc_eval_value_cast_bool");
    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Floatval, "floatval", "__elephc_eval_value_cast_float");
    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Intval, "intval", "__elephc_eval_value_cast_int");
    emit_tokenizer_location_case(emitter, Arch::X86_64);
    emit_x86_64_is_array_case(emitter);
    emit_x86_64_bool_predicate_case(emitter, RuntimeBuiltinId::IsNull, "is_null", "__elephc_eval_value_is_null");
    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Abs, "abs", "__elephc_eval_value_abs");
    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Ceil, "ceil", "__elephc_eval_value_ceil");
    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Floor, "floor", "__elephc_eval_value_floor");
    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Sqrt, "sqrt", "__elephc_eval_value_sqrt");
    emit_x86_64_binary_case(emitter, RuntimeBuiltinId::Fdiv, "fdiv", "__elephc_eval_value_fdiv");
    emit_x86_64_binary_case(emitter, RuntimeBuiltinId::Fmod, "fmod", "__elephc_eval_value_fmod");
    emit_x86_64_binary_case(emitter, RuntimeBuiltinId::Pow, "pow", "__elephc_eval_value_pow");
    emit_x86_64_round_case(emitter);
    emit_x86_64_unary_case(emitter, RuntimeBuiltinId::Strrev, "strrev", "__elephc_eval_value_strrev");
    emit_x86_64_binary_case(emitter, RuntimeBuiltinId::ArrayKeyExists, "array_key_exists", "__elephc_eval_value_array_key_exists");
    emit_x86_64_zero_arg_boxed_int_case(emitter, RuntimeBuiltinId::ObGetLevel, "ob_get_level", "__elephc_eval_ob_level");
    emit_x86_64_ob_length_case(emitter);
    emit_x86_64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObClean, "ob_clean");
    emit_x86_64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObFlush, "ob_flush");
    emit_x86_64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObEndClean, "ob_end_clean");
    emit_x86_64_zero_arg_boxed_bool_case(emitter, RuntimeBuiltinId::ObEndFlush, "ob_end_flush");
    super::serialization::emit_cases(emitter);
    super::memory::emit_cases(emitter);

    if features.mbstring || features.eval_bridge {
        super::mbstring::emit_x86_64_mbstring(emitter, features.mbregex);
    }
    emit_x86_64_headers_sent_case(emitter);
    emit_x86_64_headers_list_case(emitter);
    emit_x86_64_header_remove_case(emitter);
    emit_x86_64_header_case(emitter);
    emit_x86_64_http_response_code_case(emitter);

    emitter.label("__elephc_runtime_builtin_v1_result_x86");
    emitter.instruction("test rax, rax");                                       // null helper results report runtime failure
    emitter.instruction("jz __elephc_runtime_builtin_v1_fatal_x86");            // keep result-out null on failure
    emitter.instruction("mov QWORD PTR [r14], rax");                            // transfer the fresh boxed result to the caller
    emitter.instruction(&format!("mov eax, {}", RuntimeBuiltinStatus::Success as i32)); // report Success through the versioned status contract
    emitter.instruction("jmp __elephc_runtime_builtin_v1_done_x86");            // return success after ownership transfer
    emitter.label("__elephc_runtime_builtin_v1_fatal_x86");
    emitter.instruction(&format!("mov eax, {}", RuntimeBuiltinStatus::RuntimeFatal as i32)); // report RuntimeFatal; result-out stays null
    emitter.instruction("jmp __elephc_runtime_builtin_v1_done_x86");            // return failure with a null result slot
    emitter.label("__elephc_runtime_builtin_v1_unsupported_x86");
    emitter.instruction(&format!("mov eax, {}", RuntimeBuiltinStatus::Unsupported as i32)); // report Unsupported for unknown IDs and arities
    emitter.label("__elephc_runtime_builtin_v1_done_x86");
    emitter.instruction("add rsp, 8");                                          // discard dispatcher alignment padding on every status path
    emitter.instruction("pop r15");                                             // restore the caller's context register after helper completion
    emitter.instruction("pop r14");                                             // restore the caller-owned result-out register
    emitter.instruction("pop r13");                                             // restore the boxed argument count register
    emitter.instruction("pop r12");                                             // restore the borrowed argument-array register
    emitter.instruction("pop rbx");                                             // restore the typed runtime builtin ID register
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the version-one runtime status
}

/// Returns stable branch labels for every version-one runtime builtin ID.
fn runtime_dispatch_labels() -> Vec<(RuntimeBuiltinId, String)> {
    let labels = [
        (RuntimeBuiltinId::TokenizerErrorLocation, "__elephc_runtime_builtin_v1_tokenizer_location"),
        (RuntimeBuiltinId::Boolval, "__elephc_runtime_builtin_v1_boolval"),
        (RuntimeBuiltinId::Floatval, "__elephc_runtime_builtin_v1_floatval"),
        (RuntimeBuiltinId::Intval, "__elephc_runtime_builtin_v1_intval"),
        (RuntimeBuiltinId::IsArray, "__elephc_runtime_builtin_v1_is_array"),
        (RuntimeBuiltinId::IsNull, "__elephc_runtime_builtin_v1_is_null"),
        (RuntimeBuiltinId::Abs, "__elephc_runtime_builtin_v1_abs"),
        (RuntimeBuiltinId::Ceil, "__elephc_runtime_builtin_v1_ceil"),
        (RuntimeBuiltinId::Floor, "__elephc_runtime_builtin_v1_floor"),
        (RuntimeBuiltinId::Sqrt, "__elephc_runtime_builtin_v1_sqrt"),
        (RuntimeBuiltinId::Fdiv, "__elephc_runtime_builtin_v1_fdiv"),
        (RuntimeBuiltinId::Fmod, "__elephc_runtime_builtin_v1_fmod"),
        (RuntimeBuiltinId::Pow, "__elephc_runtime_builtin_v1_pow"),
        (RuntimeBuiltinId::Round, "__elephc_runtime_builtin_v1_round"),
        (RuntimeBuiltinId::Strrev, "__elephc_runtime_builtin_v1_strrev"),
        (RuntimeBuiltinId::ArrayKeyExists, "__elephc_runtime_builtin_v1_array_key_exists"),
        (RuntimeBuiltinId::ObGetLevel, "__elephc_runtime_builtin_v1_ob_get_level"),
        (RuntimeBuiltinId::ObGetLength, "__elephc_runtime_builtin_v1_ob_get_length"),
        (RuntimeBuiltinId::ObClean, "__elephc_runtime_builtin_v1_ob_clean"),
        (RuntimeBuiltinId::ObFlush, "__elephc_runtime_builtin_v1_ob_flush"),
        (RuntimeBuiltinId::ObEndClean, "__elephc_runtime_builtin_v1_ob_end_clean"),
        (RuntimeBuiltinId::ObEndFlush, "__elephc_runtime_builtin_v1_ob_end_flush"),
        (RuntimeBuiltinId::Serialize, "__elephc_runtime_builtin_v1_serialize"),
        (RuntimeBuiltinId::Unserialize, "__elephc_runtime_builtin_v1_unserialize"),
        (RuntimeBuiltinId::HeadersSent, "__elephc_runtime_builtin_v1_headers_sent"),
        (RuntimeBuiltinId::HeadersList, "__elephc_runtime_builtin_v1_headers_list"),
        (RuntimeBuiltinId::HeaderRemove, "__elephc_runtime_builtin_v1_header_remove"),
        (RuntimeBuiltinId::Header, "__elephc_runtime_builtin_v1_header"),
        (RuntimeBuiltinId::HttpResponseCode, "__elephc_runtime_builtin_v1_http_response_code"),
    ];
    let mut labels: Vec<_> = labels.into_iter().map(|(id, label)| (id, label.to_owned())).collect();
    labels.extend(super::memory::OPERATIONS.iter().map(|(id, name)|
        (*id, format!("__elephc_runtime_builtin_v1_{name}"))));
    labels.extend(crate::builtins::registry::eval_runtime_builtin_ids().filter(|id| id.is_mbstring()).map(|id|
        (id, format!("__elephc_runtime_builtin_v1_mbstring_{}", id.as_u32()))));
    for &(runtime_id, _) in &labels {
        let binding = crate::builtins::registry::lookup_runtime_builtin(runtime_id);
        assert_eq!(
            binding.spec.id(),
            runtime_id.builtin_id(),
            "boxed runtime ID must join to its canonical AOT contract"
        );
    }
    labels
}

/// Adapts borrowed object/integer cells to the shared scanned-source location setter.
fn emit_tokenizer_location_case(emitter: &mut Emitter, arch: Arch) {
    match arch {
        Arch::AArch64 => {
            // -- validate the boxed receiver and source-line arguments --
            emitter.label("__elephc_runtime_builtin_v1_tokenizer_location");
            emitter.instruction("cmp x21, #2");                                 // require the receiver and source line cells
            emitter.instruction("b.ne __elephc_runtime_builtin_v1_unsupported"); // reject unsupported arities before reading cells
            emitter.instruction("ldp x0, x1, [x20]");                           // borrow the receiver and integer cells
            emitter.instruction("ldr x9, [x0]");                                // inspect the receiver tag before dereferencing its payload
            emitter.instruction("cmp x9, #6");                                  // the location setter accepts object cells only
            emitter.instruction("b.ne __elephc_runtime_builtin_v1_fatal");      // reject malformed internal calls
            emitter.instruction("ldr x9, [x1]");                                // inspect the source line tag
            emitter.instruction("cbnz x9, __elephc_runtime_builtin_v1_fatal");  // zero is the integer tag
            // -- stamp borrowed native metadata and box the plain result --
            emitter.instruction("ldr x0, [x0, #8]");                            // extract the borrowed object payload
            emitter.instruction("ldr x1, [x1, #8]");                            // extract the integer source line
            abi::emit_call_label(emitter, "__rt_tokenizer_error_location");
            emitter.bl_c("__elephc_eval_value_int");
            emitter.instruction("b __elephc_runtime_builtin_v1_result");        // transfer a fresh boxed integer result
        }
        Arch::X86_64 => {
            // -- validate the boxed receiver and source-line arguments --
            emitter.label("__elephc_runtime_builtin_v1_tokenizer_location_x86");
            emitter.instruction("cmp r13, 2");                                  // require the receiver and source line cells
            emitter.instruction("jne __elephc_runtime_builtin_v1_unsupported_x86"); // reject unsupported arities before reading cells
            emitter.instruction("mov rax, QWORD PTR [r12]");                    // borrow the receiver cell
            emitter.instruction("mov rcx, QWORD PTR [r12 + 8]");                // borrow the source line cell
            emitter.instruction("cmp QWORD PTR [rax], 6");                      // accept object receivers only
            emitter.instruction("jne __elephc_runtime_builtin_v1_fatal_x86");   // reject malformed internal calls
            emitter.instruction("cmp QWORD PTR [rcx], 0");                      // zero is the integer tag
            emitter.instruction("jne __elephc_runtime_builtin_v1_fatal_x86");   // preserve the setter's raw integer contract
            // -- stamp borrowed native metadata and box the plain result --
            emitter.instruction("mov rax, QWORD PTR [rax + 8]");                // extract the borrowed object payload
            emitter.instruction("mov rcx, QWORD PTR [rcx + 8]");                // extract the integer source line
            abi::emit_call_label(emitter, "__rt_tokenizer_error_location");
            emitter.instruction("mov rdi, rax");                                // adapt the plain line to the C integer boxing ABI
            emitter.bl_c("__elephc_eval_value_int");
            emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");  // transfer a fresh boxed integer result
        }
    }
}

/// Emits one AArch64 unary boxed-result dispatch arm.
fn emit_aarch64_unary_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}"));
    emitter.instruction("cmp x21, #1");                                         // require one boxed argument
    emitter.instruction("b.ne __elephc_runtime_builtin_v1_unsupported");        // preserve fallback for unsupported arity
    emitter.instruction("ldr x0, [x20]");                                       // load the borrowed boxed argument
    emitter.bl_c(symbol);
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // validate and transfer the boxed result
}

/// Emits one AArch64 binary boxed-result dispatch arm.
fn emit_aarch64_binary_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}"));
    emitter.instruction("cmp x21, #2");                                         // require two boxed arguments
    emitter.instruction("b.ne __elephc_runtime_builtin_v1_unsupported");        // preserve fallback for unsupported arity
    emitter.instruction("ldp x0, x1, [x20]");                                   // load borrowed boxed arguments in PHP order
    emitter.bl_c(symbol);
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // validate and transfer the boxed result
}

/// Emits the AArch64 `is_array` tag predicate arm.
fn emit_aarch64_is_array_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_is_array");
    emitter.instruction("cmp x21, #1");                                         // require one boxed argument
    emitter.instruction("b.ne __elephc_runtime_builtin_v1_unsupported");        // reject unsupported arity
    emitter.instruction("ldr x0, [x20]");                                       // load the borrowed boxed value
    emitter.bl_c("__elephc_eval_value_type_tag");
    emitter.instruction("cmp x0, #4");                                          // tag 4 is an indexed PHP array
    emitter.instruction("b.eq __elephc_runtime_builtin_v1_is_array_true");      // accept indexed arrays
    emitter.instruction("cmp x0, #5");                                          // tag 5 is an associative PHP array
    emitter.instruction("cset x0, eq");                                         // return false unless the tag is associative
    emitter.instruction("b __elephc_runtime_builtin_v1_is_array_box");          // box the predicate result
    emitter.label("__elephc_runtime_builtin_v1_is_array_true");
    emitter.instruction("mov x0, #1");                                          // report true for indexed arrays
    emitter.label("__elephc_runtime_builtin_v1_is_array_box");
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed boolean result
}

/// Emits one AArch64 raw-boolean predicate arm and boxes its result.
fn emit_aarch64_bool_predicate_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}"));
    emitter.instruction("cmp x21, #1");                                         // require one boxed argument
    emitter.instruction("b.ne __elephc_runtime_builtin_v1_unsupported");        // reject unsupported arity
    emitter.instruction("ldr x0, [x20]");                                       // load the borrowed boxed value
    emitter.bl_c(symbol);
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed boolean result
}

/// Emits the AArch64 optional-precision `round` dispatch arm.
fn emit_aarch64_round_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_round");
    emitter.instruction("cmp x21, #1");                                         // select the default-precision form
    emitter.instruction("b.eq __elephc_runtime_builtin_v1_round_one");          // omit the precision cell
    emitter.instruction("cmp x21, #2");                                         // otherwise require an explicit precision cell
    emitter.instruction("b.ne __elephc_runtime_builtin_v1_unsupported");        // reject unsupported arity
    emitter.instruction("ldp x0, x1, [x20]");                                   // load value and precision cells
    emitter.instruction("mov x2, #1");                                          // mark the precision cell present
    emitter.instruction("b __elephc_runtime_builtin_v1_round_call");            // share the runtime wrapper call
    emitter.label("__elephc_runtime_builtin_v1_round_one");
    emitter.instruction("ldr x0, [x20]");                                       // load the value cell
    emitter.instruction("mov x1, xzr");                                         // no precision pointer is present
    emitter.instruction("mov x2, xzr");                                         // mark the optional precision absent
    emitter.label("__elephc_runtime_builtin_v1_round_call");
    emitter.bl_c("__elephc_eval_value_round");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed numeric result
}

/// Emits one AArch64 zero-argument integer result arm.
fn emit_aarch64_zero_arg_boxed_int_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}"));
    emitter.instruction("cbnz x21, __elephc_runtime_builtin_v1_unsupported");   // require zero PHP arguments
    emitter.bl_c(symbol);
    emitter.bl_c("__elephc_eval_value_int");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed integer result
}

/// Emits the AArch64 length-or-false `ob_get_length` result arm.
fn emit_aarch64_ob_length_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_ob_get_length");
    emitter.instruction("cbnz x21, __elephc_runtime_builtin_v1_unsupported");   // require zero PHP arguments
    emitter.bl_c("__elephc_eval_ob_length");
    emitter.instruction("tbnz x0, #63, __elephc_runtime_builtin_v1_ob_length_false"); // negative sentinel means no active buffer
    emitter.bl_c("__elephc_eval_value_int");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed length
    emitter.label("__elephc_runtime_builtin_v1_ob_length_false");
    emitter.instruction("mov x0, #0");                                          // materialize raw false for the boolean boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer boxed PHP false
}

/// Emits a zero-argument output arm whose PHP callbacks stay inside a native exception boundary.
fn emit_aarch64_zero_arg_boxed_bool_case(
    emitter: &mut Emitter,
    id: RuntimeBuiltinId,
    label: &str,
) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}"));
    emitter.instruction("cbnz x21, __elephc_runtime_builtin_v1_unsupported");   // require zero PHP arguments before native output
    super::output::emit_boxed_builtin(emitter, id);
}

/// Emits one x86_64 unary boxed-result dispatch arm.
fn emit_x86_64_unary_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}_x86"));
    emitter.instruction("cmp r13, 1");                                          // require one boxed argument
    emitter.instruction("jne __elephc_runtime_builtin_v1_unsupported_x86");     // preserve fallback for unsupported arity
    emitter.instruction("mov rdi, QWORD PTR [r12]");                            // load the borrowed boxed argument
    emitter.bl_c(symbol);
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // validate and transfer the boxed result
}

/// Emits one x86_64 binary boxed-result dispatch arm.
fn emit_x86_64_binary_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}_x86"));
    emitter.instruction("cmp r13, 2");                                          // require two boxed arguments
    emitter.instruction("jne __elephc_runtime_builtin_v1_unsupported_x86");     // preserve fallback for unsupported arity
    emitter.instruction("mov rdi, QWORD PTR [r12]");                            // load the first borrowed boxed argument
    emitter.instruction("mov rsi, QWORD PTR [r12 + 8]");                        // load the second borrowed boxed argument
    emitter.bl_c(symbol);
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // validate and transfer the boxed result
}

/// Emits the x86_64 `is_array` tag predicate arm.
fn emit_x86_64_is_array_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_is_array_x86");
    emitter.instruction("cmp r13, 1");                                          // require one boxed argument
    emitter.instruction("jne __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.instruction("mov rdi, QWORD PTR [r12]");                            // load the borrowed boxed value
    emitter.bl_c("__elephc_eval_value_type_tag");
    emitter.instruction("cmp rax, 4");                                          // tag 4 is an indexed PHP array
    emitter.instruction("je __elephc_runtime_builtin_v1_is_array_true_x86");    // accept indexed arrays
    emitter.instruction("cmp rax, 5");                                          // tag 5 is an associative PHP array
    emitter.instruction("sete dil");                                            // set the low result byte for associative arrays
    emitter.instruction("movzx edi, dil");                                      // widen the raw boolean C argument
    emitter.instruction("jmp __elephc_runtime_builtin_v1_is_array_box_x86");    // box the predicate result
    emitter.label("__elephc_runtime_builtin_v1_is_array_true_x86");
    emitter.instruction("mov edi, 1");                                          // report true for indexed arrays
    emitter.label("__elephc_runtime_builtin_v1_is_array_box_x86");
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed boolean result
}

/// Emits one x86_64 raw-boolean predicate arm and boxes its result.
fn emit_x86_64_bool_predicate_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}_x86"));
    emitter.instruction("cmp r13, 1");                                          // require one boxed argument
    emitter.instruction("jne __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.instruction("mov rdi, QWORD PTR [r12]");                            // load the borrowed boxed value
    emitter.bl_c(symbol);
    emitter.instruction("mov rdi, rax");                                        // pass the raw predicate to the bool boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed boolean result
}

/// Emits the x86_64 optional-precision `round` dispatch arm.
fn emit_x86_64_round_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_round_x86");
    emitter.instruction("cmp r13, 1");                                          // select the default-precision form
    emitter.instruction("je __elephc_runtime_builtin_v1_round_one_x86");        // omit the precision cell
    emitter.instruction("cmp r13, 2");                                          // otherwise require an explicit precision cell
    emitter.instruction("jne __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.instruction("mov rdi, QWORD PTR [r12]");                            // load the value cell
    emitter.instruction("mov rsi, QWORD PTR [r12 + 8]");                        // load the precision cell
    emitter.instruction("mov edx, 1");                                          // mark the precision cell present
    emitter.instruction("jmp __elephc_runtime_builtin_v1_round_call_x86");      // share the runtime wrapper call
    emitter.label("__elephc_runtime_builtin_v1_round_one_x86");
    emitter.instruction("mov rdi, QWORD PTR [r12]");                            // load the value cell
    emitter.instruction("xor esi, esi");                                        // no precision pointer is present
    emitter.instruction("xor edx, edx");                                        // mark the optional precision absent
    emitter.label("__elephc_runtime_builtin_v1_round_call_x86");
    emitter.bl_c("__elephc_eval_value_round");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed numeric result
}

/// Emits one x86_64 zero-argument integer result arm.
fn emit_x86_64_zero_arg_boxed_int_case(emitter: &mut Emitter, _id: RuntimeBuiltinId, label: &str, symbol: &str) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}_x86"));
    emitter.instruction("test r13, r13");                                       // require zero PHP arguments
    emitter.instruction("jnz __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.bl_c(symbol);
    emitter.instruction("mov rdi, rax");                                        // pass the raw integer to the boxer
    emitter.bl_c("__elephc_eval_value_int");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed integer result
}

/// Emits the x86_64 length-or-false `ob_get_length` result arm.
fn emit_x86_64_ob_length_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_ob_get_length_x86");
    emitter.instruction("test r13, r13");                                       // require zero PHP arguments
    emitter.instruction("jnz __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.bl_c("__elephc_eval_ob_length");
    emitter.instruction("test rax, rax");                                       // negative sentinel means no active buffer
    emitter.instruction("js __elephc_runtime_builtin_v1_ob_length_false_x86");  // select boxed PHP false
    emitter.instruction("mov rdi, rax");                                        // pass the byte length to the integer boxer
    emitter.bl_c("__elephc_eval_value_int");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed length
    emitter.label("__elephc_runtime_builtin_v1_ob_length_false_x86");
    emitter.instruction("xor edi, edi");                                        // materialize raw false for the boolean boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer boxed PHP false
}

/// Emits a zero-argument output arm whose PHP callbacks stay inside a native exception boundary.
fn emit_x86_64_zero_arg_boxed_bool_case(
    emitter: &mut Emitter,
    id: RuntimeBuiltinId,
    label: &str,
) {
    emitter.label(&format!("__elephc_runtime_builtin_v1_{label}_x86"));
    emitter.instruction("test r13, r13");                                       // validate the shared PHP arity
    emitter.instruction("jnz __elephc_runtime_builtin_v1_unsupported_x86");     // reject extra arguments before native output
    super::output::emit_boxed_builtin(emitter, id);
}

/// Emits the AArch64 `headers_sent` dispatch arm.
///
/// `__rt_headers_sent` is an INTERNAL runtime label, not one of the `__elephc_eval_*` C-ABI
/// wrappers the other zero-argument arms call, so it is reached with a plain branch-and-link.
/// It answers the process flag in the integer result register, which the bool boxer then takes.
fn emit_aarch64_headers_sent_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_headers_sent");
    emitter.instruction("cbnz x21, __elephc_runtime_builtin_v1_unsupported");   // require zero PHP arguments
    emitter.instruction("bl __rt_headers_sent");                                // read the generated-runtime headers-sent flag
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed boolean result
}

/// Emits the x86_64 `headers_sent` dispatch arm.
fn emit_x86_64_headers_sent_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_headers_sent_x86");
    emitter.instruction("test r13, r13");                                       // require zero PHP arguments
    emitter.instruction("jnz __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.instruction("call __rt_headers_sent");                              // read the generated-runtime headers-sent flag
    emitter.instruction("mov rdi, rax");                                        // pass the raw flag to the bool boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed boolean result
}

/// Emits the AArch64 `headers_list` dispatch arm.
///
/// `__rt_headers_list` hands back a fresh string array the arm owns, so it is boxed WITHOUT a
/// retain: `__rt_mixed_from_value` would retain it and leave the helper's own reference behind.
fn emit_aarch64_headers_list_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_headers_list");
    emitter.instruction("cbnz x21, __elephc_runtime_builtin_v1_unsupported");   // require zero PHP arguments
    emitter.instruction("bl __rt_headers_list");                                // build the owned list of pending header lines
    emitter.instruction("mov x1, x0");                                          // the owned array becomes the box payload
    emitter.instruction("mov x0, #4");                                          // runtime tag 4 = indexed array
    emitter.instruction("mov x2, xzr");                                         // indexed arrays do not use the high payload word
    emitter.instruction("bl __rt_mixed_box_raw");                               // adopt the array into a fresh Mixed cell without a retain
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed array result
}

/// Emits the x86_64 `headers_list` dispatch arm.
fn emit_x86_64_headers_list_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_headers_list_x86");
    emitter.instruction("test r13, r13");                                       // require zero PHP arguments
    emitter.instruction("jnz __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.instruction("call __rt_headers_list");                              // build the owned list of pending header lines
    emitter.instruction("mov rdi, rax");                                        // the owned array becomes the box payload
    emitter.instruction("mov eax, 4");                                          // runtime tag 4 = indexed array
    emitter.instruction("xor esi, esi");                                        // indexed arrays do not use the high payload word
    emitter.instruction("call __rt_mixed_box_raw");                             // adopt the array into a fresh Mixed cell without a retain
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed array result
}

/// Emits the AArch64 `header_remove` dispatch arm.
///
/// No argument, or a `null` one, clears every pending header (`__rt_header_remove` with a negative
/// length); any other argument is converted to its string and removes the headers of that name.
fn emit_aarch64_header_remove_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_header_remove");
    emitter.instruction("cmp x21, #1");                                         // accept zero or one PHP argument
    emitter.instruction("b.hi __elephc_runtime_builtin_v1_unsupported");        // reject more than one argument
    emitter.instruction("b.ne __elephc_runtime_builtin_v1_header_remove_all");  // no argument clears every header
    emitter.instruction("ldr x0, [x20]");                                       // load the borrowed boxed name cell
    emitter.instruction("bl __rt_mixed_unbox");                                 // expose the concrete tag of the name
    emitter.instruction("cmp x0, #8");                                          // runtime tag 8 = null
    emitter.instruction("b.eq __elephc_runtime_builtin_v1_header_remove_all");  // header_remove(null) clears every header too
    emitter.instruction("cmp x0, #1");                                          // runtime tag 1 = string
    emitter.instruction("b.ne __elephc_runtime_builtin_v1_header_remove_cast"); // any other name is cast to its string form
    emitter.instruction("mov x0, x1");                                          // pass the borrowed name pointer to the bridge helper
    emitter.instruction("mov x1, x2");                                          // pass the borrowed name length to the bridge helper
    emitter.instruction("b __elephc_runtime_builtin_v1_header_remove_call");    // a string name needs no owned copy
    emitter.label("__elephc_runtime_builtin_v1_header_remove_cast");
    emitter.instruction("ldr x0, [x20]");                                       // reload the borrowed boxed name cell
    emitter.instruction("bl __rt_mixed_cast_string");                           // x1/x2 = the name as a PHP string
    emitter.instruction("mov x0, x1");                                          // pass the name pointer to the bridge helper
    emitter.instruction("mov x1, x2");                                          // pass the name length to the bridge helper
    emitter.instruction("b __elephc_runtime_builtin_v1_header_remove_call");    // remove the headers of that name
    emitter.label("__elephc_runtime_builtin_v1_header_remove_all");
    emitter.instruction("mov x0, xzr");                                         // no name pointer
    emitter.instruction("mov x1, #-1");                                         // a negative length asks the bridge to clear every header
    emitter.label("__elephc_runtime_builtin_v1_header_remove_call");
    emitter.instruction("bl __rt_header_remove");                               // edit the pending header list the compiled side sends
    emitter.bl_c("__elephc_eval_value_null");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed void result
}

/// Emits the x86_64 `header_remove` dispatch arm.
fn emit_x86_64_header_remove_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_header_remove_x86");
    emitter.instruction("cmp r13, 1");                                          // accept zero or one PHP argument
    emitter.instruction("ja __elephc_runtime_builtin_v1_unsupported_x86");      // reject more than one argument
    emitter.instruction("jne __elephc_runtime_builtin_v1_header_remove_all_x86"); // no argument clears every header
    emitter.instruction("mov rax, QWORD PTR [r12]");                            // load the borrowed boxed name cell
    emitter.instruction("call __rt_mixed_unbox");                               // expose the concrete tag of the name
    emitter.instruction("cmp rax, 8");                                          // runtime tag 8 = null
    emitter.instruction("je __elephc_runtime_builtin_v1_header_remove_all_x86"); // header_remove(null) clears every header too
    emitter.instruction("cmp rax, 1");                                          // runtime tag 1 = string
    emitter.instruction("jne __elephc_runtime_builtin_v1_header_remove_cast_x86"); // any other name is cast to its string form
    emitter.instruction("mov rsi, rdx");                                        // pass the borrowed name length to the bridge helper
    emitter.instruction("jmp __elephc_runtime_builtin_v1_header_remove_call_x86"); // a string name needs no owned copy (rdi already holds its pointer)
    emitter.label("__elephc_runtime_builtin_v1_header_remove_cast_x86");
    emitter.instruction("mov rax, QWORD PTR [r12]");                            // reload the borrowed boxed name cell
    emitter.instruction("call __rt_mixed_cast_string");                         // rax/rdx = the name as a PHP string
    emitter.instruction("mov rdi, rax");                                        // pass the name pointer to the bridge helper
    emitter.instruction("mov rsi, rdx");                                        // pass the name length to the bridge helper
    emitter.instruction("jmp __elephc_runtime_builtin_v1_header_remove_call_x86"); // remove the headers of that name
    emitter.label("__elephc_runtime_builtin_v1_header_remove_all_x86");
    emitter.instruction("xor edi, edi");                                        // no name pointer
    emitter.instruction("mov rsi, -1");                                         // a negative length asks the bridge to clear every header
    emitter.label("__elephc_runtime_builtin_v1_header_remove_call_x86");
    emitter.instruction("call __rt_header_remove");                             // edit the pending header list the compiled side sends
    emitter.bl_c("__elephc_eval_value_null");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed void result
}

/// Emits the AArch64 `header` dispatch arm.
///
/// The line is cast to its string, `$replace` (default true) and `$response_code` (default 0) to
/// integers, and `__rt_header` takes the same four values a compiled call passes. It is the one
/// implementation: its refusal after output raises php's warning through the runtime's
/// diagnostic path whoever called.
fn emit_aarch64_header_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_header");
    emitter.instruction("cbz x21, __elephc_runtime_builtin_v1_unsupported");    // require at least the header line
    emitter.instruction("cmp x21, #3");                                         // accept at most line, replace and response code
    emitter.instruction("b.hi __elephc_runtime_builtin_v1_unsupported");        // reject unsupported arity
    emitter.instruction("sub sp, sp, #32");                                     // scratch slots for the two staged integers and the owned line copy
    emitter.instruction("mov x9, #1");                                          // $replace defaults to true
    emitter.instruction("str x9, [sp]");                                        // stage the default replace flag
    emitter.instruction("str xzr, [sp, #8]");                                   // stage the default response code
    emitter.instruction("cmp x21, #2");                                         // was $replace supplied?
    emitter.instruction("b.lo __elephc_runtime_builtin_v1_header_code");        // no: keep the default
    emitter.instruction("ldr x0, [x20, #8]");                                   // load the borrowed boxed replace flag
    emitter.instruction("bl __rt_mixed_cast_int");                              // x0 = the flag as an integer
    emitter.instruction("str x0, [sp]");                                        // stage the replace flag
    emitter.label("__elephc_runtime_builtin_v1_header_code");
    emitter.instruction("cmp x21, #3");                                         // was $response_code supplied?
    emitter.instruction("b.lo __elephc_runtime_builtin_v1_header_line");        // no: keep the default
    emitter.instruction("ldr x0, [x20, #16]");                                  // load the borrowed boxed response code
    emitter.instruction("bl __rt_mixed_cast_int");                              // x0 = the code as an integer
    emitter.instruction("str x0, [sp, #8]");                                    // stage the response code
    emitter.label("__elephc_runtime_builtin_v1_header_line");
    emitter.instruction("ldr x0, [x20]");                                       // reload the borrowed boxed header line
    emitter.instruction("bl __rt_mixed_cast_string");                           // x1/x2 = the line as a PHP string (a string cell hands back an owned copy)
    emitter.instruction("str x1, [sp, #16]");                                   // keep the copy to release once the head took its own bytes
    emitter.instruction("mov x0, x1");                                          // line pointer as the first bridge argument
    emitter.instruction("mov x1, x2");                                          // line length as the second
    emitter.instruction("ldp x2, x3, [sp]");                                    // staged replace flag and response code
    emitter.instruction("bl __rt_header");                                      // edit the response head, or warn when output froze it
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the line copy
    emitter.instruction("add sp, sp, #32");                                     // release the scratch slots
    emitter.instruction("bl __rt_heap_free");                                   // release it (a no-op for scratch-buffer text)
    emitter.bl_c("__elephc_eval_value_null");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed void result
}

/// Emits the x86_64 `header` dispatch arm.
fn emit_x86_64_header_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_header_x86");
    emitter.instruction("test r13, r13");                                       // require at least the header line
    emitter.instruction("jz __elephc_runtime_builtin_v1_unsupported_x86");      // reject an empty call
    emitter.instruction("cmp r13, 3");                                          // accept at most line, replace and response code
    emitter.instruction("ja __elephc_runtime_builtin_v1_unsupported_x86");      // reject unsupported arity
    emitter.instruction("sub rsp, 32");                                         // scratch slots for the two staged integers and the owned line copy (keeps alignment)
    emitter.instruction("mov QWORD PTR [rsp], 1");                              // $replace defaults to true
    emitter.instruction("mov QWORD PTR [rsp + 8], 0");                          // the response code defaults to 0
    emitter.instruction("cmp r13, 2");                                          // was $replace supplied?
    emitter.instruction("jb __elephc_runtime_builtin_v1_header_code_x86");      // no: keep the default
    emitter.instruction("mov rax, QWORD PTR [r12 + 8]");                        // load the borrowed boxed replace flag
    emitter.instruction("call __rt_mixed_cast_int");                            // rax = the flag as an integer
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // stage the replace flag
    emitter.label("__elephc_runtime_builtin_v1_header_code_x86");
    emitter.instruction("cmp r13, 3");                                          // was $response_code supplied?
    emitter.instruction("jb __elephc_runtime_builtin_v1_header_line_x86");      // no: keep the default
    emitter.instruction("mov rax, QWORD PTR [r12 + 16]");                       // load the borrowed boxed response code
    emitter.instruction("call __rt_mixed_cast_int");                            // rax = the code as an integer
    emitter.instruction("mov QWORD PTR [rsp + 8], rax");                        // stage the response code
    emitter.label("__elephc_runtime_builtin_v1_header_line_x86");
    emitter.instruction("mov rax, QWORD PTR [r12]");                            // reload the borrowed boxed header line
    emitter.instruction("call __rt_mixed_cast_string");                         // rax/rdx = the line as a PHP string (a string cell hands back an owned copy)
    emitter.instruction("mov QWORD PTR [rsp + 16], rax");                       // keep the copy to release once the head took its own bytes
    emitter.instruction("mov rdi, rax");                                        // line pointer as the first bridge argument
    emitter.instruction("mov rsi, rdx");                                        // line length as the second
    emitter.instruction("mov rdx, QWORD PTR [rsp]");                            // staged replace flag
    emitter.instruction("mov rcx, QWORD PTR [rsp + 8]");                        // staged response code
    emitter.instruction("call __rt_header");                                    // edit the response head, or warn when output froze it
    emitter.instruction("mov rax, QWORD PTR [rsp + 16]");                       // reload the line copy
    emitter.instruction("add rsp, 32");                                         // release the scratch slots
    emitter.instruction("call __rt_heap_free");                                 // release it (a no-op for scratch-buffer text)
    emitter.bl_c("__elephc_eval_value_null");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed void result
}

/// Emits the AArch64 `http_response_code` dispatch arm: no argument reads the status, one sets it.
fn emit_aarch64_http_response_code_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_http_response_code");
    emitter.instruction("cmp x21, #1");                                         // accept zero or one PHP argument
    emitter.instruction("b.hi __elephc_runtime_builtin_v1_unsupported");        // reject more than one argument
    emitter.instruction("mov x0, xzr");                                         // no argument reads the current status
    emitter.instruction("cbz x21, __elephc_runtime_builtin_v1_http_response_code_call"); // zero arguments skip the cast
    emitter.instruction("ldr x0, [x20]");                                       // load the borrowed boxed status code
    emitter.instruction("bl __rt_mixed_cast_int");                              // x0 = the code as an integer
    emitter.label("__elephc_runtime_builtin_v1_http_response_code_call");
    emitter.instruction("bl __rt_http_response_code");                          // x0 = previous status, -1 false, -2 true
    emitter.instruction("cmn x0, #1");                                          // the false sentinel (refused set, CLI read)
    emitter.instruction("b.eq __elephc_runtime_builtin_v1_http_response_code_false"); // box PHP false
    emitter.instruction("cmn x0, #2");                                          // the true sentinel (CLI set)
    emitter.instruction("b.eq __elephc_runtime_builtin_v1_http_response_code_true"); // box PHP true
    emitter.bl_c("__elephc_eval_value_int");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer the boxed integer result
    emitter.label("__elephc_runtime_builtin_v1_http_response_code_false");
    emitter.instruction("mov x0, #0");                                          // raw false for the boolean boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer boxed PHP false
    emitter.label("__elephc_runtime_builtin_v1_http_response_code_true");
    emitter.instruction("mov x0, #1");                                          // raw true for the boolean boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("b __elephc_runtime_builtin_v1_result");                // transfer boxed PHP true
}

/// Emits the x86_64 `http_response_code` dispatch arm.
fn emit_x86_64_http_response_code_case(emitter: &mut Emitter) {
    emitter.label("__elephc_runtime_builtin_v1_http_response_code_x86");
    emitter.instruction("cmp r13, 1");                                          // accept zero or one PHP argument
    emitter.instruction("ja __elephc_runtime_builtin_v1_unsupported_x86");      // reject more than one argument
    emitter.instruction("xor edi, edi");                                        // no argument reads the current status
    emitter.instruction("test r13, r13");                                       // was a status code supplied?
    emitter.instruction("jz __elephc_runtime_builtin_v1_http_response_code_call_x86"); // no: skip the cast
    emitter.instruction("mov rax, QWORD PTR [r12]");                            // load the borrowed boxed status code
    emitter.instruction("call __rt_mixed_cast_int");                            // rax = the code as an integer
    emitter.instruction("mov rdi, rax");                                        // the code as the runtime routine's argument
    emitter.label("__elephc_runtime_builtin_v1_http_response_code_call_x86");
    emitter.instruction("call __rt_http_response_code");                        // rax = previous status, -1 false, -2 true
    emitter.instruction("cmp rax, -1");                                         // the false sentinel (refused set, CLI read)
    emitter.instruction("je __elephc_runtime_builtin_v1_http_response_code_false_x86"); // box PHP false
    emitter.instruction("cmp rax, -2");                                         // the true sentinel (CLI set)
    emitter.instruction("je __elephc_runtime_builtin_v1_http_response_code_true_x86"); // box PHP true
    emitter.instruction("mov rdi, rax");                                        // pass the raw status to the integer boxer
    emitter.bl_c("__elephc_eval_value_int");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed integer result
    emitter.label("__elephc_runtime_builtin_v1_http_response_code_false_x86");
    emitter.instruction("xor edi, edi");                                        // raw false for the boolean boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer boxed PHP false
    emitter.label("__elephc_runtime_builtin_v1_http_response_code_true_x86");
    emitter.instruction("mov edi, 1");                                          // raw true for the boolean boxer
    emitter.bl_c("__elephc_eval_value_bool");
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer boxed PHP true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Arch, Platform, Target};

    /// Emits the version-one runtime dispatcher for one target.
    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        match target.arch {
            Arch::AArch64 => emit_aarch64_runtime_builtin_dispatch(&mut emitter, RuntimeFeatures::all()),
            Arch::X86_64 => emit_x86_64_runtime_builtin_dispatch(&mut emitter, RuntimeFeatures::all()),
        }
        emitter.output()
    }

    /// Verifies both target backends export the versioned typed dispatcher and fail closed.
    #[test]
    fn runtime_builtin_dispatch_is_emitted_for_all_supported_architectures() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::parse("ios-arm64").unwrap(),
            Target::parse("ios-sim-arm64").unwrap(),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            let symbol = target.extern_symbol("__elephc_runtime_builtin_call_v1");
            assert!(asm.contains(&format!("{symbol}:")), "{target:?}:\n{asm}");
            assert!(asm.contains("runtime_builtin_v1_unsupported"), "{target:?}:\n{asm}");
        }
    }

    /// Routes registered capture IDs through the V4 host on every supported target.
    #[test]
    fn runtime_builtin_dispatch_routes_capture_references() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let asm = emit_for(Target::parse(name).unwrap());
            for id in [RuntimeBuiltinId::MbEreg, RuntimeBuiltinId::MbEregi] {
                assert!(asm.contains(&format!("__elephc_runtime_builtin_v1_mbstring_{}", id.as_u32())),
                    "{name}: registered capture binding must have a boxed dispatch route");
            }
            assert!(asm.contains(&format!("__elephc_runtime_builtin_v1_mbstring_{}", RuntimeBuiltinId::MbEregMatch.as_u32())));
            assert!(asm.contains("__rt_mbstring_capture_invoke"), "{name}");
        }
    }

    /// Assembles capture dispatch with and without its native provider on all supported targets.
    #[test]
    #[ignore = "requires clang with ELF AArch64/x86_64 and Apple AArch64 assembler support"]
    fn runtime_builtin_dispatch_assembles_mbstring_capture_targets() {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("mbstring-eval-capture-{}-{nonce}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        for (name, triple) in [
            ("linux-x86_64", "x86_64-linux-gnu"), ("linux-aarch64", "aarch64-linux-gnu"),
            ("macos-aarch64", "arm64-apple-macos11"), ("ios-arm64", "arm64-apple-ios13"),
            ("ios-sim-arm64", "arm64-apple-ios13-simulator"),
        ] {
            for mbregex in [false, true] {
                let target = Target::parse(name).unwrap();
                let mut emitter = Emitter::new(target);
                if target.arch == Arch::X86_64 { emitter.raw(".intel_syntax noprefix"); }
                emitter.raw(".text");
                let features = RuntimeFeatures { mbregex, ..RuntimeFeatures::all() };
                match target.arch {
                    Arch::AArch64 => emit_aarch64_runtime_builtin_dispatch(&mut emitter, features),
                    Arch::X86_64 => emit_x86_64_runtime_builtin_dispatch(&mut emitter, features),
                }
                let assembly = emitter.output();
                assert_eq!(assembly.contains("__rt_mbstring_capture_invoke"), mbregex, "{name}");
                let input = directory.join(format!("{name}-{mbregex}.s"));
                std::fs::write(&input, assembly).unwrap();
                let output = std::process::Command::new("clang").args(["-target", triple, "-c"]).arg(&input)
                    .arg("-o").arg(input.with_extension("o")).output().expect("clang is required for this explicit target check");
                assert!(output.status.success(), "{name}, mbregex={mbregex}: {}", String::from_utf8_lossy(&output.stderr));
            }
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Verifies representative types, math, strings, arrays, and I/O IDs have dispatch arms.
    #[test]
    fn runtime_builtin_dispatch_covers_each_migrated_family() {
        let asm = emit_for(Target::new(Platform::Linux, Arch::X86_64));
        for label in [
            "runtime_builtin_v1_boolval_x86",
            "runtime_builtin_v1_abs_x86",
            "runtime_builtin_v1_strrev_x86",
            "runtime_builtin_v1_array_key_exists_x86",
            "runtime_builtin_v1_ob_get_level_x86",
            "runtime_builtin_v1_headers_list_x86",
            "runtime_builtin_v1_header_remove_x86",
        ] {
            assert!(asm.contains(label), "missing {label}:\n{asm}");
        }
    }

    /// Verifies the generated runtime preserves PHP's false sentinel for
    /// `ob_get_length()` when no output buffer is active on both architectures.
    #[test]
    fn ob_get_length_boxes_false_without_an_active_buffer() {
        for (target, label, exit_branch, zero_instruction) in [
            (
                Target::new(Platform::Linux, Arch::AArch64),
                "__elephc_runtime_builtin_v1_ob_length_false:\n",
                "b __elephc_runtime_builtin_v1_result",
                "mov x0, #0",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "__elephc_runtime_builtin_v1_ob_length_false_x86:\n",
                "jmp __elephc_runtime_builtin_v1_result_x86",
                "xor edi, edi",
            ),
        ] {
            let asm = emit_for(target);
            let false_arm = asm
                .split(label)
                .nth(1)
                .unwrap_or_else(|| panic!("missing false arm for {target:?}:\n{asm}"))
                .split_once(exit_branch)
                .expect("false arm must exit through the shared result branch")
                .0;
            let bool_boxer = target.extern_symbol("__elephc_eval_value_bool");
            let null_boxer = target.extern_symbol("__elephc_eval_value_null");
            assert!(
                false_arm.contains(zero_instruction),
                "false arm must materialize zero for {target:?}:\n{false_arm}"
            );
            assert!(
                false_arm.contains(&bool_boxer),
                "false arm must use the boolean boxer for {target:?}:\n{false_arm}"
            );
            assert!(
                !false_arm.contains(&null_boxer),
                "false arm must not use the null boxer for {target:?}:\n{false_arm}"
            );
        }
    }
}
