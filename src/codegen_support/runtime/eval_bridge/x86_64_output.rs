//! Purpose:
//! Emits x86_64 output-buffer, string-byte, and lifetime wrappers.
//!
//! Called from:
//! - The eval bridge runtime facade and sibling bridge emitters.
//!
//! Key details:
//! - Output state and final-object ownership remain shared with native code.
//! - String-byte views borrow string payloads while Rust copies them, avoiding allocating casts.

use super::*;

/// Emits x86_64 output-buffer, string-byte, and lifetime wrappers.
pub(super) fn emit_x86_64_output(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_echo");
    emitter.instruction("mov rax, rdi");                                        // move the C boxed value argument into mixed echo input
    emitter.instruction("jmp __rt_mixed_write_stdout");                         // echo one boxed mixed value and return to Rust

    // -- output-buffering (ob_*) bridge: expose the runtime buffer stack to the
    //    eval interpreter so static and eval'd code share one ob state. --
    label_c_global(emitter, "__elephc_eval_ob_start");
    emitter.instruction("jmp __rt_ob_start");                                   // push a new output buffer; returns 1/0 in rax

    label_c_global(emitter, "__elephc_eval_ob_level");
    emitter.instruction("jmp __rt_ob_level");                                   // return the buffer-stack depth in rax

    label_c_global(emitter, "__elephc_eval_ob_length");
    emitter.instruction("jmp __rt_ob_length");                                  // return the top buffer length (or -1) in rax

    label_c_global(emitter, "__elephc_eval_ob_clean");
    emitter.instruction("jmp __rt_ob_clean");                                   // truncate the top buffer; returns 1/0 in rax

    label_c_global(emitter, "__elephc_eval_ob_flush");
    emitter.instruction("jmp __rt_ob_flush");                                   // flush the top buffer to the parent sink; returns 1/0 in rax

    label_c_global(emitter, "__elephc_eval_ob_end");
    emitter.instruction("test rdi, rdi");                                       // a zero flush flag discards instead of flushing
    emitter.instruction("jz __elephc_eval_ob_end_clean_path_x86");              // route the discard variant to end_clean
    emitter.instruction("jmp __rt_ob_end_flush");                               // flush, pop, and free the top buffer
    emitter.label("__elephc_eval_ob_end_clean_path_x86");
    emitter.instruction("jmp __rt_ob_end_clean");                               // discard, pop, and free the top buffer

    label_c_global(emitter, "__elephc_eval_ob_contents");
    crate::codegen::abi::emit_symbol_address(emitter, "r9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current buffer-stack depth
    emitter.instruction("test r10, r10");                                       // is any buffer active?
    emitter.instruction("jz __elephc_eval_ob_contents_none_x86");               // no active buffer — report failure to Rust
    emitter.instruction("sub r10, 1");                                          // top slot index = depth - 1
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_ptrs");       // materialize the buffer-pointer slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + r10*8]");                    // load the top buffer base pointer
    emitter.instruction("mov QWORD PTR [rdi], rax");                            // store the buffer pointer through the caller's out_ptr
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_lens");       // materialize the used-bytes slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + r10*8]");                    // load the top buffer's used byte count
    emitter.instruction("mov QWORD PTR [rsi], rax");                            // store the byte count through the caller's out_len
    emitter.instruction("mov eax, 1");                                          // report success to Rust
    emitter.instruction("ret");                                                 // return to Rust (bytes are copied immediately)
    emitter.label("__elephc_eval_ob_contents_none_x86");
    emitter.instruction("xor eax, eax");                                        // report "no active buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_stats");
    crate::codegen::abi::emit_symbol_address(emitter, "r9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current buffer-stack depth
    emitter.instruction("cmp rdi, r10");                                        // is the requested slot index within the stack?
    emitter.instruction("jae __elephc_eval_ob_stats_none_x86");                 // out-of-range (or negative) index — report failure
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_lens");       // materialize the used-bytes slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                    // load the slot's used byte count
    emitter.instruction("mov QWORD PTR [rsi], rax");                            // store it through the caller's out_used
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_caps");       // materialize the capacity slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                    // load the slot's capacity
    emitter.instruction("mov QWORD PTR [rdx], rax");                            // store it through the caller's out_size
    emitter.instruction("mov eax, 1");                                          // report success to Rust
    emitter.instruction("ret");                                                 // return to Rust
    emitter.label("__elephc_eval_ob_stats_none_x86");
    emitter.instruction("xor eax, eax");                                        // report "no such buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_implicit_flush");
    crate::codegen::abi::emit_symbol_address(emitter, "r9", "_ob_implicit_flush"); // materialize the stored implicit-flush flag address
    emitter.instruction("mov QWORD PTR [r9], rdi");                             // store the (inert) implicit-flush flag
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_start_ex");
    emitter.instruction("test rdi, rdi");                                       // a zero has-handler flag selects the default handler
    emitter.instruction("jz __elephc_eval_ob_start_ex_default_x86");            // route the default-handler variant
    crate::codegen::abi::emit_symbol_address(emitter, "rdi", "__rt_ob_eval_trampoline"); // eval handlers invoke through the installed magician hook
    emitter.instruction("jmp __rt_ob_start_ex");                                // start the buffer (env/chunk/flags/name already aligned)
    emitter.label("__elephc_eval_ob_start_ex_default_x86");
    emitter.instruction("xor esi, esi");                                        // default handlers carry no env word
    emitter.instruction("jmp __rt_ob_start_ex");                                // start the buffer with the default handler

    label_c_global(emitter, "__elephc_eval_install_ob_handler_hook");
    crate::codegen::abi::emit_symbol_address(emitter, "r9", "_elephc_eval_ob_handler_fn"); // materialize the eval handler hook slot
    emitter.instruction("mov QWORD PTR [r9], rdi");                             // install the magician ob-handler callback
    crate::codegen::abi::emit_symbol_address(emitter, "r9", "_elephc_eval_ob_release_fn"); // locate the buffer-retirement callback slot
    emitter.instruction("mov QWORD PTR [r9], rsi");                             // install callback-owner retirement alongside invocation support
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_get_clean_pop");
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the wrapper frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve slots for the out-pointer storage addresses
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the caller's out_ptr storage address
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the caller's out_len storage address
    emitter.instruction("call __rt_ob_get_clean_pop");                          // gate, run the handler, pop → raw pair (or null)
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the out_ptr storage address
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the out_len storage address
    emitter.instruction("test rax, rax");                                       // did the composite helper return contents?
    emitter.instruction("jz __elephc_eval_ob_get_clean_none_x86");              // refused — report failure to Rust
    emitter.instruction("mov QWORD PTR [r9], rax");                             // store the owned raw-contents pointer for Rust
    emitter.instruction("mov QWORD PTR [r10], rdx");                            // store the raw-contents length for Rust
    emitter.instruction("mov eax, 1");                                          // report success to Rust
    emitter.instruction("jmp __elephc_eval_ob_get_clean_done_x86");             // finish
    emitter.label("__elephc_eval_ob_get_clean_none_x86");
    emitter.instruction("xor eax, eax");                                        // report refusal to Rust
    emitter.label("__elephc_eval_ob_get_clean_done_x86");
    emitter.instruction("add rsp, 16");                                         // release the out-pointer slots
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the success flag

    label_c_global(emitter, "__elephc_eval_ob_get_flush_pop");
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the wrapper frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve slots for the out-pointer storage addresses
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the caller's out_ptr storage address
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the caller's out_len storage address
    emitter.instruction("call __rt_ob_get_flush_pop");                          // gate, run the handler, flush, pop → raw pair (or null)
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the out_ptr storage address
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the out_len storage address
    emitter.instruction("test rax, rax");                                       // did the composite helper return contents?
    emitter.instruction("jz __elephc_eval_ob_get_flush_none_x86");              // refused — report failure to Rust
    emitter.instruction("mov QWORD PTR [r9], rax");                             // store the owned raw-contents pointer for Rust
    emitter.instruction("mov QWORD PTR [r10], rdx");                            // store the raw-contents length for Rust
    emitter.instruction("mov eax, 1");                                          // report success to Rust
    emitter.instruction("jmp __elephc_eval_ob_get_flush_done_x86");             // finish
    emitter.label("__elephc_eval_ob_get_flush_none_x86");
    emitter.instruction("xor eax, eax");                                        // report refusal to Rust
    emitter.label("__elephc_eval_ob_get_flush_done_x86");
    emitter.instruction("add rsp, 16");                                         // release the out-pointer slots
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the success flag

    label_c_global(emitter, "__elephc_eval_ob_release_string");
    emitter.instruction("mov rax, rdi");                                        // move the owned string into the runtime release register
    emitter.instruction("jmp __rt_decref_any");                                 // release one bridge-returned owned string

    label_c_global(emitter, "__elephc_eval_ob_slot_meta");
    crate::codegen::abi::emit_symbol_address(emitter, "r9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current buffer-stack depth
    emitter.instruction("cmp rdi, r10");                                        // is the requested slot index within the stack?
    emitter.instruction("jae __elephc_eval_ob_slot_meta_none_x86");             // out-of-range index — report failure
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_chunk_sizes"); // materialize the chunk-size slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                    // load the slot's chunk size
    emitter.instruction("mov QWORD PTR [rsi], rax");                            // store it through the caller's out_chunk
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_flags");      // materialize the flags slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                    // load the slot's stored flags word
    emitter.instruction("mov QWORD PTR [rdx], rax");                            // store it through the caller's out_flags
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_handler_stubs"); // materialize the handler-stub slot array
    emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                    // load the slot's handler stub
    emitter.instruction("test rax, rax");                                       // is a user handler installed?
    emitter.instruction("setnz al");                                            // bit 0 = user-handler flag
    emitter.instruction("movzx rax, al");                                       // zero-extend the packed bits
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_started");    // materialize the started-flag slot array
    emitter.instruction("mov r10, QWORD PTR [r11 + rdi*8]");                    // load the slot's started flag
    emitter.instruction("test r10, r10");                                       // has the handler run at least once?
    emitter.instruction("jz __elephc_eval_ob_slot_meta_store_x86");             // an unstarted handler keeps bit 1 clear
    emitter.instruction("or rax, 2");                                           // bit 1 = started flag
    emitter.label("__elephc_eval_ob_slot_meta_store_x86");
    emitter.instruction("mov QWORD PTR [rcx], rax");                            // store the packed user/started bits
    emitter.instruction("mov eax, 1");                                          // report success to Rust
    emitter.instruction("ret");                                                 // return to Rust
    emitter.label("__elephc_eval_ob_slot_meta_none_x86");
    emitter.instruction("xor eax, eax");                                        // report "no such buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_slot_name");
    crate::codegen::abi::emit_symbol_address(emitter, "r9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the current buffer-stack depth
    emitter.instruction("cmp rdi, r10");                                        // is the requested slot index within the stack?
    emitter.instruction("jae __elephc_eval_ob_slot_name_none_x86");             // out-of-range index — report failure
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_name_ptrs");  // materialize the handler-name pointer array
    emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                    // load the slot's display-name pointer
    emitter.instruction("mov QWORD PTR [rsi], rax");                            // store it through the caller's out_ptr
    crate::codegen::abi::emit_symbol_address(emitter, "r11", "_ob_name_lens");  // materialize the handler-name length array
    emitter.instruction("mov rax, QWORD PTR [r11 + rdi*8]");                    // load the slot's display-name length
    emitter.instruction("mov QWORD PTR [rdx], rax");                            // store it through the caller's out_len
    emitter.instruction("mov eax, 1");                                          // report success to Rust (bytes copied immediately)
    emitter.instruction("ret");                                                 // return to Rust
    emitter.label("__elephc_eval_ob_slot_name_none_x86");
    emitter.instruction("xor eax, eax");                                        // report "no such buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_value_string_bytes");
    emitter.instruction("push rbp");                                            // preserve the Rust caller frame pointer across string casting
    emitter.instruction("mov rbp, rsp");                                        // establish a stable wrapper frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve slots for output pointers and the borrowed source cell
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // save the caller's out_ptr storage address
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the caller's out_len storage address
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // preserve the source cell for non-string conversion
    emitter.instruction("mov rax, rdi");                                        // move the boxed eval value into mixed_cast_string input
    emitter.instruction("call __rt_mixed_unbox");                               // inspect the final tag and borrow any existing string payload
    emitter.instruction("cmp rax, 1");                                          // string payloads are already stable while Rust copies their bytes
    emitter.instruction("jne __elephc_eval_value_string_bytes_convert");        // non-string scalar casts use borrowed formatting storage
    emitter.instruction("mov rax, rdi");                                        // return the existing string pointer without allocating a copy
    // mixed_unbox already returns the string length in rdx; rsi still holds out_ptr.
    emitter.instruction("jmp __elephc_eval_value_string_bytes_store");          // skip the allocating string cast for existing strings
    emitter.label("__elephc_eval_value_string_bytes_convert");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // restore the original non-string cell for conversion
    emitter.instruction("call __rt_mixed_cast_string");                         // cast the boxed eval value to a PHP string pair
    emitter.label("__elephc_eval_value_string_bytes_store");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the optional out_ptr storage address
    emitter.instruction("test r10, r10");                                       // did the caller request the string pointer?
    emitter.instruction("jz __elephc_eval_value_string_bytes_len");             // skip pointer storage when the caller passed null
    emitter.instruction("mov QWORD PTR [r10], rax");                            // store the string pointer for Rust to copy immediately
    emitter.label("__elephc_eval_value_string_bytes_len");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the optional out_len storage address
    emitter.instruction("test r10, r10");                                       // did the caller request the string length?
    emitter.instruction("jz __elephc_eval_value_string_bytes_done");            // skip length storage when the caller passed null
    emitter.instruction("mov QWORD PTR [r10], rdx");                            // store the string byte length for Rust
    emitter.label("__elephc_eval_value_string_bytes_done");
    emitter.instruction("mov rax, 1");                                          // report successful string conversion to Rust
    emitter.instruction("add rsp, 32");                                         // release the string-bytes wrapper slots
    emitter.instruction("pop rbp");                                             // restore the Rust caller frame pointer
    emitter.instruction("ret");                                                 // return the success flag to Rust

    label_c_global(emitter, "__elephc_eval_value_truthy");
    emitter.instruction("mov rax, rdi");                                        // move the C boxed value argument into mixed truthiness input
    emitter.instruction("jmp __rt_mixed_cast_bool");                            // cast one boxed mixed value to PHP truthiness for eval

    label_c_global(emitter, "__elephc_eval_value_retain");
    emitter.instruction("mov rax, rdi");                                        // move the C boxed Mixed argument into the internal retain register
    emitter.instruction("jmp __rt_incref");                                     // retain one eval-owned boxed Mixed cell

    label_c_global(emitter, "__elephc_eval_pcntl_aot_signal_handler");
    abi::emit_symbol_address(emitter, "r10", "__rt_pcntl_handler_value");
    emitter.instruction("mov rax, QWORD PTR [r10 + rdi*8]");                    // load the AOT table's original boxed PHP handler
    emitter.instruction("test rax, rax");                                       // untouched entries have no handler owner
    emitter.instruction("jz __elephc_eval_pcntl_aot_signal_handler_none_x86");  // return null for an empty table entry
    emitter.instruction("jmp __rt_incref");                                     // give eval an independent owner of the handler value
    emitter.label("__elephc_eval_pcntl_aot_signal_handler_none_x86");
    emitter.instruction("ret");                                                 // return the null pointer already held in rax

    label_c_global(emitter, "__elephc_eval_value_final_object_identity");
    emitter.instruction("mov rax, rdi");                                        // inspect the C boxed Mixed argument without changing refcounts
    emitter.instruction("test rax, rax");                                       // null handles cannot release an object
    emitter.instruction("jz __elephc_eval_value_final_object_none_x86");        // report no final object for null handles
    emitter.label("__elephc_eval_value_final_object_loop_x86");
    emitter.instruction("mov r10d, DWORD PTR [rax - 12]");                      // load the current Mixed wrapper refcount
    emitter.instruction("cmp r10d, 1");                                         // only the last Mixed owner can free the wrapped payload
    emitter.instruction("jne __elephc_eval_value_final_object_none_x86");       // non-final wrapper releases cannot run destructors yet
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the current Mixed runtime tag
    emitter.instruction("cmp r10, 7");                                          // tag 7 means the payload is another boxed Mixed
    emitter.instruction("jne __elephc_eval_value_final_object_check_object_x86"); // concrete payloads can be tested for object ownership
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // follow the nested Mixed payload pointer
    emitter.instruction("test rax, rax");                                       // null nested payloads cannot release an object
    emitter.instruction("jnz __elephc_eval_value_final_object_loop_x86");       // continue while nested Mixed payloads are present
    emitter.instruction("jmp __elephc_eval_value_final_object_none_x86");       // return zero for null nested payloads
    emitter.label("__elephc_eval_value_final_object_check_object_x86");
    emitter.instruction("cmp r10, 6");                                          // tag 6 means the concrete payload is a PHP object
    emitter.instruction("jne __elephc_eval_value_final_object_none_x86");       // non-object releases have no dynamic destructor
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // load the object payload pointer from the Mixed cell
    emit_branch_if_null_container(
        emitter,
        "r10",
        "r11",
        "__elephc_eval_value_final_object_none_x86",
    );
    emitter.instruction("mov r11d, DWORD PTR [r10 - 12]");                      // load the object refcount that the Mixed release will decrement
    emitter.instruction("cmp r11d, 1");                                         // only the final object owner can run the destructor
    emitter.instruction("jne __elephc_eval_value_final_object_none_x86");       // defer destructor execution until object refcount is final
    emitter.instruction("mov rax, r10");                                        // return the object identity pointer to Rust
    emitter.instruction("ret");                                                 // finish the final-object query
    emitter.label("__elephc_eval_value_final_object_none_x86");
    emitter.instruction("xor eax, eax");                                        // report that no dynamic destructor should run
    emitter.instruction("ret");                                                 // return zero to Rust

    label_c_global(emitter, "__elephc_eval_warning");
    emitter.instruction("jmp __rt_diag_warning");                               // emit or suppress one eval runtime warning

    // `__elephc_eval_warning_at(ptr, len, line)`: the tokenizer prelude reports the line inside
    // the SCANNED source, so this publishes it for the diagnostic and restores the interpreter's
    // line afterwards.
    label_c_global(emitter, "__elephc_eval_warning_at");
    emitter.instruction("sub rsp, 40");                                         // reserve the saved line/file slots and align the nested call
    emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                        // keep the requested warning line
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_diagnostic_line", 0);
    emitter.instruction("mov QWORD PTR [rsp], r10");                            // remember the interpreter's line across the handler
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_diagnostic_file", 0);
    emitter.instruction("mov QWORD PTR [rsp + 16], r10");                       // remember the interpreter's file pointer
    abi::emit_load_symbol_to_reg(emitter, "r10", "_php_diagnostic_file_len", 0);
    emitter.instruction("mov QWORD PTR [rsp + 24], r10");                       // remember the interpreter's file length
    emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                        // reload the requested warning line
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_diagnostic_line", 0);
    emitter.instruction("xor eax, eax");                                        // clear the file pointer: token_get_all names no file
    abi::emit_store_reg_to_symbol(emitter, "rax", "_php_diagnostic_file", 0);
    abi::emit_store_reg_to_symbol(emitter, "rax", "_php_diagnostic_file_len", 0);
    emitter.instruction("call __rt_diag_warning");                              // SysV rdi/rsi already match the warning dispatcher
    emitter.instruction("mov r10, QWORD PTR [rsp]");                            // recover the interpreter's line
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_diagnostic_line", 0);
    emitter.instruction("mov r10, QWORD PTR [rsp + 16]");                       // recover the interpreter's file pointer
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_diagnostic_file", 0);
    emitter.instruction("mov r10, QWORD PTR [rsp + 24]");                       // recover the interpreter's file length
    abi::emit_store_reg_to_symbol(emitter, "r10", "_php_diagnostic_file_len", 0);
    emitter.instruction("add rsp, 40");                                         // drop the saved slots
    emitter.instruction("ret");                                                 // return to the Rust interpreter

    // `__elephc_eval_throwable_set_site(cell, site_id, line)`: stamps a Throwable the interpreter
    // just allocated with its eval site, so `getFile()`/`getLine()` and the uncaught report name
    // `FILE(N) : eval()'d code`. Non-object cells and non-Throwable objects are left untouched.
    label_c_global(emitter, "__elephc_eval_throwable_set_site");
    emitter.instruction("test rdi, rdi");                                       // a null cell has no object to stamp
    emitter.instruction("jz __elephc_eval_set_site_done");                      // nothing to do for a missing cell
    emitter.instruction("cmp QWORD PTR [rdi], 6");                              // only object cells carry a Throwable payload
    emitter.instruction("jne __elephc_eval_set_site_done");                     // leave every other value untouched
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // unbox the object pointer
    emitter.instruction("test rdi, rdi");                                       // a hollow object cell has nothing to stamp
    emitter.instruction("jz __elephc_eval_set_site_done");                      // nothing to do for a missing object
    emitter.instruction("shl rsi, 32");                                         // move the site id above the 32-bit line
    emitter.instruction("or rsi, rdx");                                         // merge the line inside the evaluated source
    emitter.instruction("bts rsi, 62");                                         // mark the word as an eval-site location
    emitter.instruction("movzx r9, BYTE PTR [rdi - 8]");                        // inspect the physical heap kind
    emitter.instruction("mov r10, 32");                                         // compact Throwables reserve the fixed creation-line word
    emitter.instruction("cmp r9, 6");                                           // kind six is the compact Throwable payload
    emitter.instruction("je __elephc_eval_set_site_store");                     // keep the compact storage layout
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // ordinary objects carry a runtime class id
    abi::emit_symbol_address(emitter, "r10", "_class_throwable_line_offsets");
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // resolve the private line word after PHP properties
    emitter.instruction("test r10, r10");                                       // non-Throwable objects have no location storage
    emitter.instruction("jz __elephc_eval_set_site_done");                      // leave unrelated objects untouched
    emitter.label("__elephc_eval_set_site_store");
    emitter.instruction("mov QWORD PTR [rdi + r10], rsi");                      // stamp the creation location without touching PHP values
    emitter.label("__elephc_eval_set_site_done");
    emitter.instruction("ret");                                                 // return to the Rust interpreter

    // `__elephc_eval_frame_reader(record, options, index)`: frame reader of the interpreter's
    // `eval()` pseudo-frame, linked into the activation chain while a fragment runs. A negative
    // index builds the `debug_backtrace()` element; otherwise it prints `#N FILE(LINE): eval()`.
    // The record keeps the call-site word of the `eval()` at `[48]`.
    label_c_global(emitter, "__elephc_eval_frame_reader");
    emitter.instruction("push rbp");                                            // preserve the walker's frame pointer and align the stack
    emitter.instruction("mov rbp, rsp");                                        // establish the reader frame
    emitter.instruction("sub rsp, 64");                                         // reserve the reader locals
    emitter.instruction("mov rax, QWORD PTR [rdi + 48]");                       // load the eval() call-site word published by the interpreter
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // keep it across the helper calls
    emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                        // keep the output index or the materialize selector
    emitter.instruction("test rdx, rdx");                                       // a negative index selects debug_backtrace() materialization
    emitter.instruction("js __elephc_eval_frame_materialize");                  // build the frame hash instead of printing
    abi::emit_symbol_address(emitter, "rdi", "_uncaught_exc_hash");
    emitter.instruction("mov esi, 1");                                          // "#"
    emitter.instruction("call __rt_stdout_write");                              // write the frame prefix
    emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                        // the zero-based frame index
    emitter.instruction("call __rt_itoa");                                      // returns pointer in rax and length in rdx
    emitter.instruction("mov rdi, rax");                                        // the write funnel takes the digits pointer in rdi
    emitter.instruction("mov rsi, rdx");                                        // and their length in rsi
    emitter.instruction("call __rt_stdout_write");                              // write the frame index
    abi::emit_symbol_address(emitter, "rdi", "_uncaught_exc_space");
    emitter.instruction("mov esi, 1");                                          // " "
    emitter.instruction("call __rt_stdout_write");                              // write the separator
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // the eval() call-site word
    abi::emit_symbol_address(emitter, "rsi", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "rdx", "_script_source_file_len", 0);
    emitter.instruction("call __rt_trace_write_site");                          // write `FILE(LINE` of the eval() call
    abi::emit_symbol_address(emitter, "rdi", "_uncaught_exc_close");
    emitter.instruction("mov esi, 3");                                          // "): "
    emitter.instruction("call __rt_stdout_write");                              // close the location
    abi::emit_symbol_address(emitter, "rdi", "_eval_frame_text");
    emitter.instruction("mov esi, 7");                                          // "eval()\n"
    emitter.instruction("call __rt_stdout_write");                              // write the call and end the frame line
    emitter.instruction("xor eax, eax");                                        // print mode returns no frame value
    emitter.instruction("jmp __elephc_eval_frame_done");                        // share the epilogue
    emitter.label("__elephc_eval_frame_materialize");
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // the eval() call-site word
    abi::emit_symbol_address(emitter, "rsi", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "rdx", "_script_source_file_len", 0);
    emitter.instruction("call __rt_trace_decode_site");                         // resolve the effective file and plain line
    emitter.instruction("mov QWORD PTR [rsp + 24], rax");                       // keep the plain line
    emitter.instruction("mov QWORD PTR [rsp + 32], rsi");                       // keep the file pointer
    emitter.instruction("mov QWORD PTR [rsp + 40], rdx");                       // keep the file length
    emitter.instruction("mov edi, 4");                                          // capacity for file, line and function
    emitter.instruction("mov esi, 7");                                          // boxed Mixed values
    emitter.instruction("call __rt_hash_new");                                  // allocate the frame hash
    emitter.instruction("mov QWORD PTR [rsp + 16], rax");                       // keep the hash across the inserts
    emitter.instruction("mov rdi, QWORD PTR [rsp + 32]");                       // the file pointer
    emitter.instruction("mov rsi, QWORD PTR [rsp + 40]");                       // the file length
    emitter.instruction("mov eax, 1");                                          // runtime tag 1 = string
    emitter.instruction("call __rt_mixed_from_value");                          // persist and box the file name
    emitter.instruction("mov rcx, rax");                                        // pass the boxed value
    emitter.instruction("xor r8d, r8d");                                        // string keys have no high payload word
    emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                       // the frame hash
    abi::emit_symbol_address(emitter, "rsi", "_eval_frame_text");
    emitter.instruction("add rsi, 7");                                          // the `file` key
    emitter.instruction("mov edx, 4");                                          // its length
    emitter.instruction("mov r9d, 7");                                          // boxed Mixed value tag
    emitter.instruction("call __rt_hash_set");                                  // insert `file`
    emitter.instruction("mov QWORD PTR [rsp + 16], rax");                       // the hash may have moved
    emitter.instruction("mov rdi, QWORD PTR [rsp + 24]");                       // the plain line
    emitter.instruction("xor esi, esi");                                        // integers use only the low word
    emitter.instruction("xor eax, eax");                                        // runtime tag 0 = int
    emitter.instruction("call __rt_mixed_from_value");                          // box the line
    emitter.instruction("mov rcx, rax");                                        // pass the boxed value
    emitter.instruction("xor r8d, r8d");                                        // string keys have no high payload word
    emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                       // the frame hash
    abi::emit_symbol_address(emitter, "rsi", "_eval_frame_text");
    emitter.instruction("add rsi, 11");                                         // the `line` key
    emitter.instruction("mov edx, 4");                                          // its length
    emitter.instruction("mov r9d, 7");                                          // boxed Mixed value tag
    emitter.instruction("call __rt_hash_set");                                  // insert `line`
    emitter.instruction("mov QWORD PTR [rsp + 16], rax");                       // the hash may have moved
    abi::emit_symbol_address(emitter, "rdi", "_eval_frame_text");
    emitter.instruction("mov esi, 4");                                          // "eval"
    emitter.instruction("mov eax, 1");                                          // runtime tag 1 = string
    emitter.instruction("call __rt_mixed_from_value");                          // box the function name
    emitter.instruction("mov rcx, rax");                                        // pass the boxed value
    emitter.instruction("xor r8d, r8d");                                        // string keys have no high payload word
    emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                       // the frame hash
    abi::emit_symbol_address(emitter, "rsi", "_eval_frame_text");
    emitter.instruction("add rsi, 15");                                         // the `function` key
    emitter.instruction("mov edx, 8");                                          // its length
    emitter.instruction("mov r9d, 7");                                          // boxed Mixed value tag
    emitter.instruction("call __rt_hash_set");                                  // insert `function`
    crate::codegen_support::emit_box_current_owned_value_as_mixed(
        emitter,
        &crate::types::PhpType::AssocArray {
            key: Box::new(crate::types::PhpType::Str),
            value: Box::new(crate::types::PhpType::Mixed),
        },
    );
    emitter.label("__elephc_eval_frame_done");
    emitter.instruction("leave");                                               // release the reader frame
    emitter.instruction("ret");                                                 // return the frame value to the walker

    label_c_global(emitter, "__elephc_eval_fatal");
    emitter.instruction("mov rdx, rsi");                                        // move fatal length into the stderr write-length register
    emitter.instruction("mov rsi, rdi");                                        // move fatal pointer into the stderr write-buffer register
    emitter.instruction("mov edi, 2");                                          // select stderr for the unsuppressible fatal diagnostic
    emitter.instruction("mov eax, 1");                                          // select Linux write for the fatal diagnostic
    emitter.instruction("syscall");                                             // write the unsuppressible fatal diagnostic
    abi::emit_exit(emitter, UNCAUGHT_EXIT_STATUS);

    label_c_global(emitter, "__elephc_eval_set_pcntl_dispatching");
    abi::emit_symbol_address(emitter, "r9", "__rt_pcntl_dispatching");
    // -- paired eval entry/exit preserves a guard already owned by an AOT dispatch --
    emitter.instruction("test rdi, rdi");                                       // distinguish eval dispatch entry from its paired exit
    emitter.instruction("jz __elephc_eval_pcntl_dispatch_leave");               // inactive releases only the eval-owned level
    emitter.instruction("add QWORD PTR [r9], 1");                               // acquire one eval dispatch level
    emitter.instruction("ret");                                                 // return with the enclosing guard still owned
    emitter.label("__elephc_eval_pcntl_dispatch_leave");
    emitter.instruction("cmp QWORD PTR [r9], 0");                               // tolerate a defensive release without underflow
    emitter.instruction("je __elephc_eval_pcntl_dispatch_done");                // an absent guard needs no release
    emitter.instruction("sub QWORD PTR [r9], 1");                               // keep any enclosing AOT dispatch level active
    emitter.label("__elephc_eval_pcntl_dispatch_done");
    emitter.instruction("ret");                                                 // return to the Rust interpreter
    label_c_global(emitter, "__elephc_eval_warning_raw");
    emitter.instruction("push rbp");                                            // align the stack and keep the Rust caller's frame pointer
    emitter.instruction("call __rt_diag_write");                                // do not redispatch already-filtered trigger_error output
    emitter.instruction("call __rt_log_flush");                                 // end the collected diagnostic for log_errors
    emitter.instruction("pop rbp");                                             // restore the Rust caller's frame pointer
    emitter.instruction("ret");                                                 // return to the Rust interpreter
    label_c_global(emitter, "__elephc_eval_record_last_error");
    emitter.instruction("jmp __rt_last_error_record");                          // record eval's default-path error with the same six C arguments

}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// The x86_64 warning-at wrapper keeps the SysV rdi/rsi warning arguments intact.
    #[test]
    fn warning_at_keeps_sysv_warning_arguments() {
        let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
        emitter.raw(".intel_syntax noprefix");
        emitter.raw(".text");
        emit_x86_64_output(&mut emitter);
        let assembly = emitter.output();
        let start = assembly.find("__elephc_eval_warning_at:").expect("warning-at wrapper");
        let end = assembly[start..].find("__elephc_eval_fatal:").expect("fatal wrapper") + start;
        let body = &assembly[start..end];
        assert!(body.contains("call __rt_diag_warning"), "{body}");
        assert!(body.contains("_php_diagnostic_file"), "{body}");
        assert!(body.contains("_php_diagnostic_file_len"), "{body}");
        assert!(!body.contains("mov rdx, rsi"), "{body}");
        assert!(!body.contains("mov rsi, rdi"), "{body}");
    }
}
