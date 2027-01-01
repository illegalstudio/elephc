//! Purpose:
//! Emits the helpers the object printers, casts and encoders use to display an object of a
//! class declared by `eval()`, which compiled metadata only knows as a `stdClass` carrier.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `super`.
//!
//! Key details:
//! - `__rt_eval_object_view(object, kind, scope_class_id)` asks Magician for one view
//!   (0 class name, 1 `var_dump()` rows, 2 array cast, 3 `get_object_vars()`, 4 serialized
//!   entries, 5 JSON value, 6 `print_r()` rows, 7 enum `var_dump()` line, 8 `print_r()` header,
//!   9 enum `serialize()` record). It returns an owned boxed cell, or 0 for every other object.
//! - Without the eval bridge the helper only returns 0, so its callers need no flag.
//! - A hook may run PHP code: the pending concat-buffer prefix and the JSON encoder state
//!   are preserved around the call, and a Throwable is raised after they are restored.

use crate::codegen_support::runtime::exceptions::guards;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Encoder words a nested `json_encode()` inside a hook would overwrite.
const JSON_STATE: [&str; 6] = [
    "_json_last_error",
    "_json_active_flags",
    "_json_active_depth",
    "_json_indent_depth",
    "_json_depth_limit",
    "_json_active_object",
];

/// Emits every eval object view helper for the active target.
pub(crate) fn emit_eval_object_view(emitter: &mut Emitter, eval_bridge: bool) {
    emitter.blank();
    emitter.comment("--- runtime: eval_object_view ---");
    emitter.label_global("__rt_eval_object_view");
    match (emitter.target.arch, eval_bridge) {
        (Arch::AArch64, true) => emit_view_aarch64(emitter),
        (Arch::X86_64, true) => emit_view_x86_64(emitter),
        _ => {
            abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
            abi::emit_return(emitter);
        }
    }
    emit_adapters(emitter);
    emit_view_row_helpers(emitter);
}

/// Emits the two helpers `var_dump()` needs for marked view rows: `__rt_vd_view_key(label)`
/// writes a key line with the label's own quotes, and `__rt_vd_view_begin(projection, table)`
/// marks the walk and returns the header count, which skips properties without a value.
fn emit_view_row_helpers(emitter: &mut Emitter) {
    emitter.label_global("__rt_vd_view_key");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #48");                             // hold the label and linkage
            emitter.instruction("stp x29, x30, [sp, #32]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #32");                            // establish the frame
            emitter.instruction("stp x1, x2, [sp]");                            // save the label
            emitter.instruction("bl __rt_vd_pad");                              // indent the key line
            abi::emit_symbol_address(emitter, "x1", "_vd_str_key_open");
            emitter.instruction("mov x2, #1");                                  // write the bracket alone
            emitter.instruction("bl __rt_vd_write");                            // open the key
            emitter.instruction("ldp x1, x2, [sp]");                            // reload the label
            emitter.instruction("bl __rt_vd_write");                            // write the label with its own quotes
            abi::emit_symbol_address(emitter, "x1", "_vd_str_key_close");
            emitter.instruction("add x1, x1, #1");                              // skip the closing quote
            emitter.instruction("mov x2, #4");                                  // length of the bracket, arrow and newline
            emitter.instruction("bl __rt_vd_write");                            // close the key
            emitter.instruction("ldp x29, x30, [sp, #32]");                     // restore the linkage
            emitter.instruction("add sp, sp, #48");                             // release the frame
            emitter.instruction("ret");                                         // return to the walker

            emitter.label_global("__rt_vd_view_begin");
            emitter.instruction("sub sp, sp, #64");                             // hold the table, cursor, count and linkage
            emitter.instruction("stp x29, x30, [sp, #48]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #48");                            // establish the frame
            emitter.instruction("str x1, [sp]");                                // save the table
            abi::emit_symbol_address(emitter, "x9", "__rt_eval_debug_projection");
            emitter.instruction("cmp x0, x9");                                  // do the rows come from an eval() class?
            emitter.instruction("cset x9, eq");                                 // only those are marked
            abi::emit_store_reg_to_symbol(emitter, "x9", "_vd_view_rows", 0);
            emitter.instruction("str x9, [sp, #24]");                           // remember it for the count
            emitter.instruction("mov x0, x1");                                  // pass the table
            emitter.instruction("bl __rt_hash_count");                          // x0 = number of rows
            emitter.instruction("str x0, [sp, #16]");                           // start from every row
            emitter.instruction("ldr x9, [sp, #24]");                           // is this an eval() view?
            emitter.instruction("cbz x9, __rt_vd_view_begin_done");             // ordinary tables count every row
            emitter.instruction("str xzr, [sp, #8]");                           // start at the first row
            emitter.label("__rt_vd_view_count");
            emitter.instruction("ldr x0, [sp]");                                // reload the table
            emitter.instruction("ldr x1, [sp, #8]");                            // reload the cursor
            emitter.instruction("bl __rt_hash_iter_next");                      // fetch the next key
            emitter.instruction("cmn x0, #1");                                  // is the walk over?
            emitter.instruction("b.eq __rt_vd_view_begin_done");                // every row was inspected
            emitter.instruction("str x0, [sp, #8]");                            // save the cursor
            emitter.instruction("cmp x2, #2");                                  // only string keys carry a marker
            emitter.instruction("b.lt __rt_vd_view_count");                     // keep looking
            emitter.instruction("ldrh w9, [x1]");                               // load the first two key bytes
            emitter.instruction("cmp w9, #512");                                // is it a property without a value?
            emitter.instruction("b.ne __rt_vd_view_count");                     // keep looking
            emitter.instruction("ldr x9, [sp, #16]");                           // reload the count
            emitter.instruction("sub x9, x9, #1");                              // PHP does not count such a property
            emitter.instruction("str x9, [sp, #16]");                           // keep the count
            emitter.instruction("b __rt_vd_view_count");                        // keep looking
            emitter.label("__rt_vd_view_begin_done");
            emitter.instruction("ldr x0, [sp, #16]");                           // return the header count
            emitter.instruction("ldp x29, x30, [sp, #48]");                     // restore the linkage
            emitter.instruction("add sp, sp, #64");                             // release the frame
            emitter.instruction("ret");                                         // return to the renderer
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the frame
            emitter.instruction("sub rsp, 16");                                 // hold the label
            emitter.instruction("mov QWORD PTR [rsp], rdi");                    // save the label pointer
            emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                // save the label length
            emitter.instruction("call __rt_vd_pad");                            // indent the key line
            abi::emit_symbol_address(emitter, "rsi", "_vd_str_key_open");
            emitter.instruction("mov edx, 1");                                  // write the bracket alone
            emitter.instruction("call __rt_vd_write");                          // open the key
            emitter.instruction("mov rsi, QWORD PTR [rsp]");                    // reload the label pointer
            emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                // reload the label length
            emitter.instruction("call __rt_vd_write");                          // write the label with its own quotes
            abi::emit_symbol_address(emitter, "rsi", "_vd_str_key_close");
            emitter.instruction("add rsi, 1");                                  // skip the closing quote
            emitter.instruction("mov edx, 4");                                  // length of the bracket, arrow and newline
            emitter.instruction("call __rt_vd_write");                          // close the key
            emitter.instruction("leave");                                       // release the frame
            emitter.instruction("ret");                                         // return to the walker

            emitter.label_global("__rt_vd_view_begin");
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the frame
            emitter.instruction("sub rsp, 32");                                 // hold the table, cursor, count and flag
            emitter.instruction("mov QWORD PTR [rsp], rsi");                    // save the table
            abi::emit_symbol_address(emitter, "rax", "__rt_eval_debug_projection");
            emitter.instruction("cmp rdi, rax");                                // do the rows come from an eval() class?
            emitter.instruction("sete al");                                     // only those are marked
            emitter.instruction("movzx eax, al");                               // widen the flag
            emitter.instruction("mov QWORD PTR [rsp + 24], rax");               // remember it for the count
            abi::emit_store_reg_to_symbol(emitter, "rax", "_vd_view_rows", 0);
            emitter.instruction("mov rdi, QWORD PTR [rsp]");                    // pass the table
            emitter.instruction("call __rt_hash_count");                        // rax = number of rows
            emitter.instruction("mov QWORD PTR [rsp + 16], rax");               // start from every row
            emitter.instruction("cmp QWORD PTR [rsp + 24], 0");                 // is this an eval() view?
            emitter.instruction("je __rt_vd_view_begin_done");                  // ordinary tables count every row
            emitter.instruction("mov QWORD PTR [rsp + 8], 0");                  // start at the first row
            emitter.label("__rt_vd_view_count");
            emitter.instruction("mov rdi, QWORD PTR [rsp]");                    // reload the table
            emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                // reload the cursor
            emitter.instruction("call __rt_hash_iter_next");                    // fetch the next key
            emitter.instruction("cmp rax, -1");                                 // is the walk over?
            emitter.instruction("je __rt_vd_view_begin_done");                  // every row was inspected
            emitter.instruction("mov QWORD PTR [rsp + 8], rax");                // save the cursor
            emitter.instruction("cmp rdx, 2");                                  // only string keys carry a marker
            emitter.instruction("jl __rt_vd_view_count");                       // keep looking
            emitter.instruction("cmp WORD PTR [rdi], 512");                     // is it a property without a value?
            emitter.instruction("jne __rt_vd_view_count");                      // keep looking
            emitter.instruction("dec QWORD PTR [rsp + 16]");                    // PHP does not count such a property
            emitter.instruction("jmp __rt_vd_view_count");                      // keep looking
            emitter.label("__rt_vd_view_begin_done");
            emitter.instruction("mov rax, QWORD PTR [rsp + 16]");               // return the header count
            emitter.instruction("leave");                                       // release the frame
            emitter.instruction("ret");                                         // return to the renderer
        }
    }
}

/// AArch64 body: `x0` = object, `x1` = kind, `x2` = scope class id.
fn emit_view_aarch64(emitter: &mut Emitter) {
    emitter.instruction("cbz x0, __rt_eval_object_view_none");                  // a null receiver has no view
    emitter.instruction("sub sp, sp, #144");                                    // reserve arguments, result record and preserved state
    emitter.instruction("stp x29, x30, [sp, #128]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #128");                                   // establish the frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the object
    emitter.instruction("str x1, [sp, #8]");                                    // save the view kind
    emitter.instruction("str x2, [sp, #16]");                                   // save the scope class id
    for (index, symbol) in JSON_STATE.iter().enumerate() {
        abi::emit_load_symbol_to_reg(emitter, "x9", symbol, 0);
        abi::emit_store_to_sp(emitter, "x9", 72 + index * 8);
    }
    // -- keep the bytes an enclosing encoder has already written --
    abi::emit_load_symbol_to_reg(emitter, "x2", "_concat_off", 0);
    emitter.instruction("str x2, [sp, #48]");                                   // remember the prefix length
    emitter.instruction("str xzr, [sp, #56]");                                  // no prefix copy yet
    emitter.instruction("cbz x2, __rt_eval_object_view_invoke");                // nothing to preserve
    abi::emit_symbol_address(emitter, "x1", "_concat_buf");
    emitter.instruction("bl __rt_str_persist");                                 // copy the prefix to the heap
    emitter.instruction("str x1, [sp, #56]");                                   // keep the copy
    emitter.label("__rt_eval_object_view_invoke");
    emitter.instruction("mov x2, #0");                                          // global scope has no class name
    emitter.instruction("mov x3, #0");                                          // and therefore no name length
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the scope class id
    emitter.instruction("cmp x9, #0");                                          // a negative id is global scope
    emitter.instruction("b.lt __rt_eval_object_view_call");                     // pass the empty scope
    abi::emit_symbol_address(emitter, "x10", "_class_name_entries");
    emitter.instruction("add x10, x10, x9, lsl #4");                            // each class name entry is a pointer and a length
    emitter.instruction("ldr x2, [x10]");                                       // load the scope class name
    emitter.instruction("ldr x3, [x10, #8]");                                   // load its length
    emitter.label("__rt_eval_object_view_call");
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass the object
    emitter.instruction("ldr x1, [sp, #8]");                                    // pass the view kind
    emitter.instruction("add x4, sp, #24");                                     // pass the result record
    let bridge = emitter.target.extern_symbol("__elephc_eval_object_view_v1");
    abi::emit_call_label(emitter, &bridge);
    emitter.instruction("str x0, [sp, #64]");                                   // keep the status across the restores
    emitter.instruction("ldr x10, [sp, #48]");                                  // reload the prefix length
    abi::emit_store_reg_to_symbol(emitter, "x10", "_concat_off", 0);
    emitter.instruction("ldr x11, [sp, #56]");                                  // reload the prefix copy
    emitter.instruction("cbz x11, __rt_eval_object_view_state");                // there was no prefix
    abi::emit_symbol_address(emitter, "x12", "_concat_buf");
    emitter.instruction("mov x13, #0");                                         // start at the first byte
    emitter.label("__rt_eval_object_view_restore");
    emitter.instruction("cmp x13, x10");                                        // every byte restored?
    emitter.instruction("b.hs __rt_eval_object_view_restored");                 // release the copy
    emitter.instruction("ldrb w14, [x11, x13]");                                // load a preserved byte
    emitter.instruction("strb w14, [x12, x13]");                                // put it back
    emitter.instruction("add x13, x13, #1");                                    // advance
    emitter.instruction("b __rt_eval_object_view_restore");                     // continue copying
    emitter.label("__rt_eval_object_view_restored");
    emitter.instruction("mov x0, x11");                                         // pass the prefix copy
    emitter.instruction("bl __rt_heap_free_safe");                              // release it
    emitter.label("__rt_eval_object_view_state");
    for (index, symbol) in JSON_STATE.iter().enumerate() {
        abi::emit_load_temporary_stack_slot(emitter, "x9", 72 + index * 8);
        abi::emit_store_reg_to_symbol(emitter, "x9", symbol, 0);
    }
    emitter.instruction("ldr x9, [sp, #64]");                                   // reload the bridge status
    emitter.instruction("mov x0, #0");                                          // other objects have no view
    emitter.instruction("cmp x9, #1");                                          // did the bridge return a value?
    emitter.instruction("b.lt __rt_eval_object_view_done");                     // not an eval object
    emitter.instruction("b.ne __rt_eval_object_view_throw");                    // a hook raised a Throwable
    emitter.instruction("ldr x0, [sp, #32]");                                   // return the owned view
    emitter.instruction("b __rt_eval_object_view_done");                        // leave the frame
    emitter.label("__rt_eval_object_view_throw");
    emitter.instruction("ldr x0, [sp, #40]");                                   // pass the owned Throwable box
    emitter.instruction("ldp x29, x30, [sp, #128]");                            // restore the caller linkage
    emitter.instruction("add sp, sp, #144");                                    // release the frame before unwinding
    emitter.instruction("b __rt_destructor_throw_mixed");                       // raise it in the calling code
    emitter.label("__rt_eval_object_view_done");
    emitter.instruction("ldp x29, x30, [sp, #128]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #144");                                    // release the frame
    emitter.instruction("ret");                                                 // return the view
    emitter.label("__rt_eval_object_view_none");
    emitter.instruction("ret");                                                 // x0 is already zero
}

/// x86_64 body: `rdi` = object, `rsi` = kind, `rdx` = scope class id.
fn emit_view_x86_64(emitter: &mut Emitter) {
    emitter.instruction("xor eax, eax");                                        // a null receiver has no view
    emitter.instruction("test rdi, rdi");                                       // is there a receiver?
    emitter.instruction("jz __rt_eval_object_view_none");                       // nothing to ask about
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("and rsp, -16");                                        // align for Rust whatever the calling walker left
    emitter.instruction("sub rsp, 144");                                        // reserve arguments, result record and preserved state
    emitter.instruction("mov QWORD PTR [rsp + 0], rdi");                        // save the object
    emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                        // save the view kind
    emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                       // save the scope class id
    for (index, symbol) in JSON_STATE.iter().enumerate() {
        abi::emit_load_symbol_to_reg(emitter, "rax", symbol, 0);
        abi::emit_store_to_sp(emitter, "rax", 72 + index * 8);
    }
    // -- keep the bytes an enclosing encoder has already written --
    abi::emit_load_symbol_to_reg(emitter, "rdx", "_concat_off", 0);
    emitter.instruction("mov QWORD PTR [rsp + 48], rdx");                       // remember the prefix length
    emitter.instruction("mov QWORD PTR [rsp + 56], 0");                         // no prefix copy yet
    emitter.instruction("test rdx, rdx");                                       // is there a prefix?
    emitter.instruction("jz __rt_eval_object_view_invoke");                     // nothing to preserve
    abi::emit_symbol_address(emitter, "rax", "_concat_buf");
    emitter.instruction("call __rt_str_persist");                               // copy the prefix to the heap
    emitter.instruction("mov QWORD PTR [rsp + 56], rax");                       // keep the copy
    emitter.label("__rt_eval_object_view_invoke");
    emitter.instruction("xor edx, edx");                                        // global scope has no class name
    emitter.instruction("xor ecx, ecx");                                        // and therefore no name length
    emitter.instruction("mov rax, QWORD PTR [rsp + 16]");                       // reload the scope class id
    emitter.instruction("test rax, rax");                                       // a negative id is global scope
    emitter.instruction("js __rt_eval_object_view_call");                       // pass the empty scope
    abi::emit_symbol_address(emitter, "r10", "_class_name_entries");
    emitter.instruction("shl rax, 4");                                          // each class name entry is a pointer and a length
    emitter.instruction("mov rdx, QWORD PTR [r10 + rax]");                      // load the scope class name
    emitter.instruction("mov rcx, QWORD PTR [r10 + rax + 8]");                  // load its length
    emitter.label("__rt_eval_object_view_call");
    emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                        // pass the object
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                        // pass the view kind
    emitter.instruction("lea r8, [rsp + 24]");                                  // pass the result record
    let bridge = emitter.target.extern_symbol("__elephc_eval_object_view_v1");
    abi::emit_call_label(emitter, &bridge);
    emitter.instruction("movsxd rax, eax");                                     // widen the C status
    emitter.instruction("mov QWORD PTR [rsp + 64], rax");                       // keep the status across the restores
    emitter.instruction("mov r10, QWORD PTR [rsp + 48]");                       // reload the prefix length
    abi::emit_store_reg_to_symbol(emitter, "r10", "_concat_off", 0);
    emitter.instruction("mov r11, QWORD PTR [rsp + 56]");                       // reload the prefix copy
    emitter.instruction("test r11, r11");                                       // was there a prefix?
    emitter.instruction("jz __rt_eval_object_view_state");                      // there was none
    abi::emit_symbol_address(emitter, "r8", "_concat_buf");
    emitter.instruction("xor ecx, ecx");                                        // start at the first byte
    emitter.label("__rt_eval_object_view_restore");
    emitter.instruction("cmp rcx, r10");                                        // every byte restored?
    emitter.instruction("jae __rt_eval_object_view_restored");                  // release the copy
    emitter.instruction("mov al, BYTE PTR [r11 + rcx]");                        // load a preserved byte
    emitter.instruction("mov BYTE PTR [r8 + rcx], al");                         // put it back
    emitter.instruction("inc rcx");                                             // advance
    emitter.instruction("jmp __rt_eval_object_view_restore");                   // continue copying
    emitter.label("__rt_eval_object_view_restored");
    emitter.instruction("mov rax, r11");                                        // pass the prefix copy
    emitter.instruction("call __rt_heap_free_safe");                            // release it
    emitter.label("__rt_eval_object_view_state");
    for (index, symbol) in JSON_STATE.iter().enumerate() {
        abi::emit_load_temporary_stack_slot(emitter, "rax", 72 + index * 8);
        abi::emit_store_reg_to_symbol(emitter, "rax", symbol, 0);
    }
    emitter.instruction("mov rcx, QWORD PTR [rsp + 64]");                       // reload the bridge status
    emitter.instruction("xor eax, eax");                                        // other objects have no view
    emitter.instruction("cmp rcx, 1");                                          // did the bridge return a value?
    emitter.instruction("jl __rt_eval_object_view_done");                       // not an eval object
    emitter.instruction("jne __rt_eval_object_view_throw");                     // a hook raised a Throwable
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // return the owned view
    emitter.instruction("jmp __rt_eval_object_view_done");                      // leave the frame
    emitter.label("__rt_eval_object_view_throw");
    emitter.instruction("mov rax, QWORD PTR [rsp + 40]");                       // pass the owned Throwable box
    emitter.instruction("leave");                                               // release the frame before unwinding
    emitter.instruction("jmp __rt_destructor_throw_mixed");                     // raise it in the calling code
    emitter.label("__rt_eval_object_view_done");
    emitter.instruction("leave");                                               // release the frame
    emitter.label("__rt_eval_object_view_none");
    emitter.instruction("ret");                                                 // return the view
}

/// Emits the adapters that consume a view.
///
/// - `__rt_eval_view_hash(cell)`: the array inside a view, with its own owner; releases `cell`.
/// - `__rt_eval_var_dump_hook(object)` / `__rt_eval_print_r_hook(object)` with
///   `__rt_eval_debug_projection(object, cell)`: the pairs the native debug renderer calls; the
///   projection leaves `cell` to the renderer.
/// - `__rt_eval_json_value(cell)`: encodes a JSON view and releases it.
fn emit_adapters(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    let first = abi::int_arg_reg_name(emitter.target, 0);

    // -- write an eval() enum case's whole var_dump() line, reporting whether it did --
    emitter.label_global("__rt_eval_var_dump_enum");
    abi::emit_frame_prologue(emitter, 32);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), 7);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), -1);
    abi::emit_call_label(emitter, "__rt_eval_object_view");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_eval_var_dump_enum_done");
    abi::store_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_vd_pad");
    abi::load_at_offset(emitter, result, 8);
    if arm {
        emitter.instruction("ldr x1, [x0, #8]");                                // load the line pointer
        emitter.instruction("ldr x2, [x0, #16]");                               // load the line length
    } else {
        emitter.instruction("mov rsi, QWORD PTR [rax + 8]");                    // load the line pointer
        emitter.instruction("mov rdx, QWORD PTR [rax + 16]");                   // load the line length
    }
    abi::emit_call_label(emitter, "__rt_vd_write");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::emit_load_int_immediate(emitter, result, 1);
    emitter.label("__rt_eval_var_dump_enum_done");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);

    emitter.label_global("__rt_eval_view_hash");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    if arm {
        emitter.instruction("mov x0, x1");                                      // select the array payload
    } else {
        emitter.instruction("mov rax, rdi");                                    // select the array payload
    }
    abi::store_at_offset(emitter, result, 16);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, result, 16);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);

    for (label, kind) in [("__rt_eval_var_dump_hook", 1), ("__rt_eval_print_r_hook", 6)] {
        emitter.label_global(label);
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), kind);
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), -1);
        abi::emit_jump(emitter, "__rt_eval_object_view");
    }

    emitter.label_global("__rt_eval_debug_projection");
    abi::emit_frame_prologue(emitter, 32);
    abi::emit_reg_move(emitter, result, abi::int_arg_reg_name(emitter.target, 1));
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    if arm {
        emitter.instruction("mov x0, x1");                                      // select the array payload
    } else {
        emitter.instruction("mov rax, rdi");                                    // select the array payload
    }
    abi::store_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);

    emitter.label_global("__rt_eval_json_value");
    abi::emit_frame_prologue(emitter, 80);
    abi::store_at_offset(emitter, result, 8);
    // -- the view must not leak when JSON_THROW_ON_ERROR unwinds the encoder --
    guards::guard(emitter, 0, 64);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_reg_move(emitter, first, result);
    abi::emit_call_label(emitter, "__rt_json_encode_mixed");
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::store_at_offset(emitter, pointer, 16);
    abi::store_at_offset(emitter, length, 24);
    guards::unguard(emitter, 0, 64);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, pointer, 16);
    abi::load_at_offset(emitter, length, 24);
    abi::emit_frame_restore(emitter, 80);
    abi::emit_return(emitter);
}
