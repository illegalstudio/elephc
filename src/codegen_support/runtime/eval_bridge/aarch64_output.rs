//! Purpose:
//! Emits AArch64 output-buffer, string-byte, and lifetime wrappers.
//!
//! Called from:
//! - The eval bridge runtime facade and sibling bridge emitters.
//!
//! Key details:
//! - Output state and final-object ownership remain shared with native code.
//! - String-byte views borrow string payloads while Rust copies them, avoiding allocating casts.

use super::*;

/// Emits AArch64 output-buffer, string-byte, and lifetime wrappers.
pub(super) fn emit_aarch64_output(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_echo");
    emitter.instruction("b __rt_mixed_write_stdout");                           // echo one boxed mixed value and return to Rust

    // -- output-buffering (ob_*) bridge: expose the runtime buffer stack to the
    //    eval interpreter so static and eval'd code share one ob state. --
    label_c_global(emitter, "__elephc_eval_ob_start");
    emitter.instruction("b __rt_ob_start");                                     // push a new output buffer; returns 1/0 in x0

    label_c_global(emitter, "__elephc_eval_ob_level");
    emitter.instruction("b __rt_ob_level");                                     // return the buffer-stack depth in x0

    label_c_global(emitter, "__elephc_eval_ob_length");
    emitter.instruction("b __rt_ob_length");                                    // return the top buffer length (or -1) in x0

    label_c_global(emitter, "__elephc_eval_ob_clean");
    emitter.instruction("b __rt_ob_clean");                                     // truncate the top buffer; returns 1/0 in x0

    label_c_global(emitter, "__elephc_eval_ob_flush");
    emitter.instruction("b __rt_ob_flush");                                     // flush the top buffer to the parent sink; returns 1/0 in x0

    label_c_global(emitter, "__elephc_eval_ob_end");
    emitter.instruction("cbz x0, __elephc_eval_ob_end_clean_path");             // a zero flush flag discards instead of flushing
    emitter.instruction("b __rt_ob_end_flush");                                 // flush, pop, and free the top buffer
    emitter.label("__elephc_eval_ob_end_clean_path");
    emitter.instruction("b __rt_ob_end_clean");                                 // discard, pop, and free the top buffer

    label_c_global(emitter, "__elephc_eval_ob_contents");
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("ldr x10, [x9]");                                       // load the current buffer-stack depth
    emitter.instruction("cbz x10, __elephc_eval_ob_contents_none");             // no active buffer — report failure to Rust
    emitter.instruction("sub x10, x10, #1");                                    // top slot index = depth - 1
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_ptrs");       // materialize the buffer-pointer slot array
    emitter.instruction("ldr x12, [x11, x10, lsl #3]");                         // load the top buffer base pointer
    emitter.instruction("str x12, [x0]");                                       // store the buffer pointer through the caller's out_ptr
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_lens");       // materialize the used-bytes slot array
    emitter.instruction("ldr x12, [x11, x10, lsl #3]");                         // load the top buffer's used byte count
    emitter.instruction("str x12, [x1]");                                       // store the byte count through the caller's out_len
    emitter.instruction("mov x0, #1");                                          // report success to Rust
    emitter.instruction("ret");                                                 // return to Rust (bytes are copied immediately)
    emitter.label("__elephc_eval_ob_contents_none");
    emitter.instruction("mov x0, #0");                                          // report "no active buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_stats");
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("ldr x10, [x9]");                                       // load the current buffer-stack depth
    emitter.instruction("cmp x0, x10");                                         // is the requested slot index within the stack?
    emitter.instruction("b.hs __elephc_eval_ob_stats_none");                    // out-of-range (or negative) index — report failure
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_lens");       // materialize the used-bytes slot array
    emitter.instruction("ldr x12, [x11, x0, lsl #3]");                          // load the slot's used byte count
    emitter.instruction("str x12, [x1]");                                       // store it through the caller's out_used
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_caps");       // materialize the capacity slot array
    emitter.instruction("ldr x12, [x11, x0, lsl #3]");                          // load the slot's capacity
    emitter.instruction("str x12, [x2]");                                       // store it through the caller's out_size
    emitter.instruction("mov x0, #1");                                          // report success to Rust
    emitter.instruction("ret");                                                 // return to Rust
    emitter.label("__elephc_eval_ob_stats_none");
    emitter.instruction("mov x0, #0");                                          // report "no such buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_implicit_flush");
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_ob_implicit_flush"); // materialize the stored implicit-flush flag address
    emitter.instruction("str x0, [x9]");                                        // store the (inert) implicit-flush flag
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_start_ex");
    emitter.instruction("cbz x0, __elephc_eval_ob_start_ex_default");           // a zero has-handler flag selects the default handler
    crate::codegen::abi::emit_symbol_address(emitter, "x0", "__rt_ob_eval_trampoline"); // eval handlers invoke through the installed magician hook
    emitter.instruction("b __rt_ob_start_ex");                                  // start the buffer (env/chunk/flags/name already aligned)
    emitter.label("__elephc_eval_ob_start_ex_default");
    emitter.instruction("mov x1, #0");                                          // default handlers carry no env word
    emitter.instruction("b __rt_ob_start_ex");                                  // start the buffer with the default handler

    label_c_global(emitter, "__elephc_eval_install_ob_handler_hook");
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_elephc_eval_ob_handler_fn"); // materialize the eval handler hook slot
    emitter.instruction("str x0, [x9]");                                        // install the magician ob-handler callback
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_elephc_eval_ob_release_fn"); // locate the independent buffer-retirement callback
    emitter.instruction("str x1, [x9]");                                        // install callback-owner retirement with invocation support
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_get_clean_pop");
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // save frame pointer and return address plus out-pointer slots
    emitter.instruction("mov x29, sp");                                         // establish the wrapper frame pointer
    emitter.instruction("stp x0, x1, [sp, #16]");                               // save the caller's out_ptr/out_len storage addresses
    emitter.instruction("bl __rt_ob_get_clean_pop");                            // gate, run the handler, pop → raw pair (or null)
    emitter.instruction("ldp x9, x10, [sp, #16]");                              // reload the out-pointer storage addresses
    emitter.instruction("cbz x1, __elephc_eval_ob_get_clean_none");             // refused — report failure to Rust
    emitter.instruction("str x1, [x9]");                                        // store the owned raw-contents pointer for Rust
    emitter.instruction("str x2, [x10]");                                       // store the raw-contents length for Rust
    emitter.instruction("mov x0, #1");                                          // report success to Rust
    emitter.instruction("b __elephc_eval_ob_get_clean_done");                   // finish
    emitter.label("__elephc_eval_ob_get_clean_none");
    emitter.instruction("mov x0, #0");                                          // report refusal to Rust
    emitter.label("__elephc_eval_ob_get_clean_done");
    emitter.instruction("ldp x29, x30, [sp], #32");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return the success flag

    label_c_global(emitter, "__elephc_eval_ob_get_flush_pop");
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // save frame pointer and return address plus out-pointer slots
    emitter.instruction("mov x29, sp");                                         // establish the wrapper frame pointer
    emitter.instruction("stp x0, x1, [sp, #16]");                               // save the caller's out_ptr/out_len storage addresses
    emitter.instruction("bl __rt_ob_get_flush_pop");                            // gate, run the handler, flush, pop → raw pair (or null)
    emitter.instruction("ldp x9, x10, [sp, #16]");                              // reload the out-pointer storage addresses
    emitter.instruction("cbz x1, __elephc_eval_ob_get_flush_none");             // refused — report failure to Rust
    emitter.instruction("str x1, [x9]");                                        // store the owned raw-contents pointer for Rust
    emitter.instruction("str x2, [x10]");                                       // store the raw-contents length for Rust
    emitter.instruction("mov x0, #1");                                          // report success to Rust
    emitter.instruction("b __elephc_eval_ob_get_flush_done");                   // finish
    emitter.label("__elephc_eval_ob_get_flush_none");
    emitter.instruction("mov x0, #0");                                          // report refusal to Rust
    emitter.label("__elephc_eval_ob_get_flush_done");
    emitter.instruction("ldp x29, x30, [sp], #32");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return the success flag

    label_c_global(emitter, "__elephc_eval_ob_release_string");
    emitter.instruction("b __rt_decref_any");                                   // release one bridge-returned owned string

    label_c_global(emitter, "__elephc_eval_ob_slot_meta");
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("ldr x10, [x9]");                                       // load the current buffer-stack depth
    emitter.instruction("cmp x0, x10");                                         // is the requested slot index within the stack?
    emitter.instruction("b.hs __elephc_eval_ob_slot_meta_none");                // out-of-range index — report failure
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_chunk_sizes"); // materialize the chunk-size slot array
    emitter.instruction("ldr x12, [x11, x0, lsl #3]");                          // load the slot's chunk size
    emitter.instruction("str x12, [x1]");                                       // store it through the caller's out_chunk
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_flags");      // materialize the flags slot array
    emitter.instruction("ldr x12, [x11, x0, lsl #3]");                          // load the slot's stored flags word
    emitter.instruction("str x12, [x2]");                                       // store it through the caller's out_flags
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_handler_stubs"); // materialize the handler-stub slot array
    emitter.instruction("ldr x12, [x11, x0, lsl #3]");                          // load the slot's handler stub
    emitter.instruction("cmp x12, #0");                                         // is a user handler installed?
    emitter.instruction("cset x12, ne");                                        // bit 0 = user-handler flag
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_started");    // materialize the started-flag slot array
    emitter.instruction("ldr x13, [x11, x0, lsl #3]");                          // load the slot's started flag
    emitter.instruction("cmp x13, #0");                                         // has the handler run at least once?
    emitter.instruction("cset x13, ne");                                        // normalize the started flag to 0/1
    emitter.instruction("orr x12, x12, x13, lsl #1");                           // bit 1 = started flag
    emitter.instruction("str x12, [x3]");                                       // store the packed user/started bits
    emitter.instruction("mov x0, #1");                                          // report success to Rust
    emitter.instruction("ret");                                                 // return to Rust
    emitter.label("__elephc_eval_ob_slot_meta_none");
    emitter.instruction("mov x0, #0");                                          // report "no such buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_ob_slot_name");
    crate::codegen::abi::emit_symbol_address(emitter, "x9", "_ob_level");       // materialize the address of the buffer-stack depth
    emitter.instruction("ldr x10, [x9]");                                       // load the current buffer-stack depth
    emitter.instruction("cmp x0, x10");                                         // is the requested slot index within the stack?
    emitter.instruction("b.hs __elephc_eval_ob_slot_name_none");                // out-of-range index — report failure
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_name_ptrs");  // materialize the handler-name pointer array
    emitter.instruction("ldr x12, [x11, x0, lsl #3]");                          // load the slot's display-name pointer
    emitter.instruction("str x12, [x1]");                                       // store it through the caller's out_ptr
    crate::codegen::abi::emit_symbol_address(emitter, "x11", "_ob_name_lens");  // materialize the handler-name length array
    emitter.instruction("ldr x12, [x11, x0, lsl #3]");                          // load the slot's display-name length
    emitter.instruction("str x12, [x2]");                                       // store it through the caller's out_len
    emitter.instruction("mov x0, #1");                                          // report success to Rust (bytes copied immediately)
    emitter.instruction("ret");                                                 // return to Rust
    emitter.label("__elephc_eval_ob_slot_name_none");
    emitter.instruction("mov x0, #0");                                          // report "no such buffer" to Rust
    emitter.instruction("ret");                                                 // return to Rust

    label_c_global(emitter, "__elephc_eval_value_string_bytes");
    emitter.instruction("sub sp, sp, #48");                                     // allocate a wrapper frame for output pointers
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address across string casting
    emitter.instruction("add x29, sp, #32");                                    // establish a stable wrapper frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // save the caller's out_ptr storage address
    emitter.instruction("str x2, [sp, #8]");                                    // save the caller's out_len storage address
    emitter.instruction("str x0, [sp, #16]");                                   // preserve the source cell for non-string conversion
    emitter.instruction("bl __rt_mixed_unbox");                                 // inspect the final tag and borrow any existing string payload
    emitter.instruction("cmp x0, #1");                                          // string payloads are already stable while Rust copies their bytes
    emitter.instruction("b.eq __elephc_eval_value_string_bytes_store");         // skip the allocating string cast for existing strings
    emitter.instruction("ldr x0, [sp, #16]");                                   // restore non-string input for the borrowed scalar formatting path
    emitter.instruction("bl __rt_mixed_cast_string");                           // cast the boxed eval value to a PHP string pair
    emitter.label("__elephc_eval_value_string_bytes_store");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the optional out_ptr storage address
    emitter.instruction("cbz x9, __elephc_eval_value_string_bytes_len");        // skip pointer storage when the caller passed null
    emitter.instruction("str x1, [x9]");                                        // store the string pointer for Rust to copy immediately
    emitter.label("__elephc_eval_value_string_bytes_len");
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the optional out_len storage address
    emitter.instruction("cbz x10, __elephc_eval_value_string_bytes_done");      // skip length storage when the caller passed null
    emitter.instruction("str x2, [x10]");                                       // store the string byte length for Rust
    emitter.label("__elephc_eval_value_string_bytes_done");
    emitter.instruction("mov x0, #1");                                          // report successful string conversion to Rust
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the string-bytes wrapper frame
    emitter.instruction("ret");                                                 // return the success flag to Rust

    label_c_global(emitter, "__elephc_eval_value_truthy");
    emitter.instruction("b __rt_mixed_cast_bool");                              // cast one boxed mixed value to PHP truthiness for eval

    label_c_global(emitter, "__elephc_eval_value_retain");
    emitter.instruction("b __rt_incref");                                       // retain one eval-owned boxed Mixed cell

    label_c_global(emitter, "__elephc_eval_pcntl_aot_signal_handler");
    abi::emit_symbol_address(emitter, "x9", "__rt_pcntl_handler_value");
    emitter.instruction("ldr x0, [x9, x0, lsl #3]");                            // load the AOT table's original boxed PHP handler
    emitter.instruction("cbz x0, __elephc_eval_pcntl_aot_signal_handler_none"); // untouched entries have no handler owner
    emitter.instruction("b __rt_incref");                                       // give eval an independent owner of the handler value
    emitter.label("__elephc_eval_pcntl_aot_signal_handler_none");
    emitter.instruction("ret");                                                 // return null for an empty AOT table entry

    label_c_global(emitter, "__elephc_eval_value_final_object_identity");
    emitter.instruction("cbz x0, __elephc_eval_value_final_object_none");       // null handles cannot release an object
    emitter.label("__elephc_eval_value_final_object_loop");
    emitter.instruction("ldr w9, [x0, #-12]");                                  // load the current Mixed wrapper refcount
    emitter.instruction("cmp w9, #1");                                          // only the last Mixed owner can free the wrapped payload
    emitter.instruction("b.ne __elephc_eval_value_final_object_none");          // non-final wrapper releases cannot run destructors yet
    emitter.instruction("ldr x9, [x0]");                                        // load the current Mixed runtime tag
    emitter.instruction("cmp x9, #7");                                          // tag 7 means the payload is another boxed Mixed
    emitter.instruction("b.ne __elephc_eval_value_final_object_check_object");  // concrete payloads can be tested for object ownership
    emitter.instruction("ldr x0, [x0, #8]");                                    // follow the nested Mixed payload pointer
    emitter.instruction("cbnz x0, __elephc_eval_value_final_object_loop");      // continue while nested Mixed payloads are present
    emitter.instruction("b __elephc_eval_value_final_object_none");             // null nested payloads cannot release an object
    emitter.label("__elephc_eval_value_final_object_check_object");
    emitter.instruction("cmp x9, #6");                                          // tag 6 means the concrete payload is a PHP object
    emitter.instruction("b.ne __elephc_eval_value_final_object_none");          // non-object releases have no dynamic destructor
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the object payload pointer from the Mixed cell
    emit_branch_if_null_container(
        emitter,
        "x9",
        "x10",
        "__elephc_eval_value_final_object_none",
    );
    emitter.instruction("ldr w10, [x9, #-12]");                                 // load the object refcount that the Mixed release will decrement
    emitter.instruction("cmp w10, #1");                                         // only the final object owner can run the destructor
    emitter.instruction("csel x0, x9, xzr, eq");                                // return object identity only for the final release
    emitter.instruction("ret");                                                 // return the candidate object identity to Rust
    emitter.label("__elephc_eval_value_final_object_none");
    emitter.instruction("mov x0, xzr");                                         // report that no dynamic destructor should run
    emitter.instruction("ret");                                                 // return zero to Rust

    label_c_global(emitter, "__elephc_eval_warning");
    emitter.instruction("mov x2, x1");                                          // move warning length into the runtime diagnostic length register
    emitter.instruction("mov x1, x0");                                          // move warning pointer into the runtime diagnostic buffer register
    emitter.instruction("b __rt_diag_warning");                                 // emit or suppress one eval runtime warning

    // `__elephc_eval_warning_at(ptr, len, line)`: the tokenizer prelude reports the line inside
    // the SCANNED source, so this publishes it for the diagnostic and restores the interpreter's
    // line afterwards.
    label_c_global(emitter, "__elephc_eval_warning_at");
    emitter.instruction("sub sp, sp, #64");                                     // reserve the saved line/file/return-address slots
    emitter.instruction("str x30, [sp, #32]");                                  // preserve the Rust caller's return address across the diagnostic
    emitter.instruction("str x2, [sp, #8]");                                    // keep the requested warning line
    abi::emit_load_symbol_to_reg(emitter, "x9", "_php_diagnostic_line", 0);
    emitter.instruction("str x9, [sp, #0]");                                    // remember the interpreter's line across the handler
    abi::emit_load_symbol_to_reg(emitter, "x9", "_php_diagnostic_file", 0);
    emitter.instruction("str x9, [sp, #16]");                                   // remember the interpreter's file pointer
    abi::emit_load_symbol_to_reg(emitter, "x9", "_php_diagnostic_file_len", 0);
    emitter.instruction("str x9, [sp, #24]");                                   // remember the interpreter's file length
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the requested warning line
    abi::emit_store_reg_to_symbol(emitter, "x10", "_php_diagnostic_line", 0);
    emitter.instruction("mov x9, xzr");                                         // clear the file pointer: token_get_all names no file
    abi::emit_store_reg_to_symbol(emitter, "x9", "_php_diagnostic_file", 0);
    abi::emit_store_reg_to_symbol(emitter, "x9", "_php_diagnostic_file_len", 0);
    emitter.instruction("mov x2, x1");                                          // move warning length into the runtime diagnostic length register
    emitter.instruction("mov x1, x0");                                          // move warning pointer into the runtime diagnostic buffer register
    emitter.instruction("bl __rt_diag_warning");                                // emit or suppress one eval runtime warning
    emitter.instruction("ldr x10, [sp, #0]");                                   // recover the interpreter's line
    abi::emit_store_reg_to_symbol(emitter, "x10", "_php_diagnostic_line", 0);
    emitter.instruction("ldr x9, [sp, #16]");                                   // recover the interpreter's file pointer
    abi::emit_store_reg_to_symbol(emitter, "x9", "_php_diagnostic_file", 0);
    emitter.instruction("ldr x9, [sp, #24]");                                   // recover the interpreter's file length
    abi::emit_store_reg_to_symbol(emitter, "x9", "_php_diagnostic_file_len", 0);
    emitter.instruction("ldr x30, [sp, #32]");                                  // recover the Rust caller's return address
    emitter.instruction("add sp, sp, #64");                                     // drop the saved slots
    emitter.instruction("ret");                                                 // return to the Rust interpreter

    // `__elephc_eval_throwable_set_site(cell, site_id, line)`: stamps a Throwable the interpreter
    // just allocated with its eval site, so `getFile()`/`getLine()` and the uncaught report name
    // `FILE(N) : eval()'d code`. Non-object cells and non-Throwable objects are left untouched.
    label_c_global(emitter, "__elephc_eval_throwable_set_site");
    emitter.instruction("cbz x0, __elephc_eval_set_site_done");                 // a null cell has no object to stamp
    emitter.instruction("ldr x9, [x0]");                                        // read the boxed Mixed runtime tag
    emitter.instruction("cmp x9, #6");                                          // only object cells carry a Throwable payload
    emitter.instruction("b.ne __elephc_eval_set_site_done");                    // leave every other value untouched
    emitter.instruction("ldr x0, [x0, #8]");                                    // unbox the object pointer
    emitter.instruction("cbz x0, __elephc_eval_set_site_done");                 // a hollow object cell has nothing to stamp
    emitter.instruction("lsl x1, x1, #32");                                     // move the site id above the 32-bit line
    emitter.instruction("orr x1, x1, x2");                                      // merge the line inside the evaluated source
    emitter.instruction(&format!("orr x1, x1, #{}", crate::codegen_support::sentinels::THROWABLE_EVAL_SITE_FLAG)); // mark the word as an eval-site location
    emitter.instruction("ldurb w9, [x0, #-8]");                                 // inspect the physical heap kind
    emitter.instruction("mov x10, #32");                                        // compact Throwables reserve the fixed creation-line word
    emitter.instruction("cmp w9, #6");                                          // kind six is the compact Throwable payload
    emitter.instruction("b.eq __elephc_eval_set_site_store");                   // keep the compact storage layout
    emitter.instruction("ldr x9, [x0]");                                        // ordinary objects carry a runtime class id
    abi::emit_symbol_address(emitter, "x10", "_class_throwable_line_offsets");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // resolve the private line word after PHP properties
    emitter.instruction("cbz x10, __elephc_eval_set_site_done");                // non-Throwable objects have no location storage
    emitter.label("__elephc_eval_set_site_store");
    emitter.instruction("str x1, [x0, x10]");                                   // stamp the creation location without touching PHP values
    emitter.label("__elephc_eval_set_site_done");
    emitter.instruction("ret");                                                 // return to the Rust interpreter

    // `__elephc_eval_frame_reader(record, options, index)`: frame reader of the interpreter's
    // `eval()` pseudo-frame, linked into the activation chain while a fragment runs. A negative
    // index builds the `debug_backtrace()` element; otherwise it prints `#N FILE(LINE): eval()`.
    // The record keeps the call-site word of the `eval()` at `[48]`.
    label_c_global(emitter, "__elephc_eval_frame_reader");
    emitter.instruction("sub sp, sp, #64");                                     // reserve locals and the saved frame linkage
    emitter.instruction("stp x29, x30, [sp, #48]");                             // preserve the walker's frame and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the reader frame
    emitter.instruction("ldr x9, [x0, #48]");                                   // load the eval() call-site word published by the interpreter
    emitter.instruction("str x9, [sp]");                                        // keep it across the helper calls
    emitter.instruction("str x2, [sp, #8]");                                    // keep the output index or the materialize selector
    emitter.instruction("cmp x2, #0");                                          // a negative index selects debug_backtrace() materialization
    emitter.instruction("b.lt __elephc_eval_frame_materialize");                // build the frame hash instead of printing
    abi::emit_symbol_address(emitter, "x0", "_uncaught_exc_hash");
    emitter.instruction("mov x1, #1");                                          // "#"
    emitter.instruction("bl __rt_stdout_write");                                // write the frame prefix
    emitter.instruction("ldr x0, [sp, #8]");                                    // the zero-based frame index
    emitter.instruction("bl __rt_itoa");                                        // returns pointer in x1 and length in x2
    emitter.instruction("mov x0, x1");                                          // the write funnel takes the digits pointer in x0
    emitter.instruction("mov x1, x2");                                          // and their length in x1
    emitter.instruction("bl __rt_stdout_write");                                // write the frame index
    abi::emit_symbol_address(emitter, "x0", "_uncaught_exc_space");
    emitter.instruction("mov x1, #1");                                          // " "
    emitter.instruction("bl __rt_stdout_write");                                // write the separator
    emitter.instruction("ldr x0, [sp]");                                        // the eval() call-site word
    abi::emit_symbol_address(emitter, "x1", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "x2", "_script_source_file_len", 0);
    emitter.instruction("bl __rt_trace_write_site");                            // write `FILE(LINE` of the eval() call
    abi::emit_symbol_address(emitter, "x0", "_uncaught_exc_close");
    emitter.instruction("mov x1, #3");                                          // "): "
    emitter.instruction("bl __rt_stdout_write");                                // close the location
    abi::emit_symbol_address(emitter, "x0", "_eval_frame_text");
    emitter.instruction("mov x1, #7");                                          // "eval()\n"
    emitter.instruction("bl __rt_stdout_write");                                // write the call and end the frame line
    emitter.instruction("mov x0, xzr");                                         // print mode returns no frame value
    emitter.instruction("b __elephc_eval_frame_done");                          // share the epilogue
    emitter.label("__elephc_eval_frame_materialize");
    emitter.instruction("ldr x0, [sp]");                                        // the eval() call-site word
    abi::emit_symbol_address(emitter, "x1", "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, "x2", "_script_source_file_len", 0);
    emitter.instruction("bl __rt_trace_decode_site");                           // resolve the effective file and plain line
    emitter.instruction("str x0, [sp, #24]");                                   // keep the plain line
    emitter.instruction("str x1, [sp, #32]");                                   // keep the file pointer
    emitter.instruction("str x2, [sp, #40]");                                   // keep the file length
    emitter.instruction("mov x0, #4");                                          // capacity for file, line and function
    emitter.instruction("mov x1, #7");                                          // boxed Mixed values
    emitter.instruction("bl __rt_hash_new");                                    // allocate the frame hash
    emitter.instruction("str x0, [sp, #16]");                                   // keep the hash across the inserts
    emitter.instruction("ldr x1, [sp, #32]");                                   // the file pointer
    emitter.instruction("ldr x2, [sp, #40]");                                   // the file length
    emitter.instruction("mov x0, #1");                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the file name
    emitter.instruction("mov x3, x0");                                          // pass the boxed value
    emitter.instruction("mov x4, xzr");                                         // string keys have no high payload word
    emitter.instruction("ldr x0, [sp, #16]");                                   // the frame hash
    abi::emit_symbol_address(emitter, "x1", "_eval_frame_text");
    emitter.instruction("add x1, x1, #7");                                      // the `file` key
    emitter.instruction("mov x2, #4");                                          // its length
    emitter.instruction("mov x5, #7");                                          // boxed Mixed value tag
    emitter.instruction("bl __rt_hash_set");                                    // insert `file`
    emitter.instruction("str x0, [sp, #16]");                                   // the hash may have moved
    emitter.instruction("ldr x1, [sp, #24]");                                   // the plain line
    emitter.instruction("mov x2, xzr");                                         // integers use only the low word
    emitter.instruction("mov x0, #0");                                          // runtime tag 0 = int
    emitter.instruction("bl __rt_mixed_from_value");                            // box the line
    emitter.instruction("mov x3, x0");                                          // pass the boxed value
    emitter.instruction("mov x4, xzr");                                         // string keys have no high payload word
    emitter.instruction("ldr x0, [sp, #16]");                                   // the frame hash
    abi::emit_symbol_address(emitter, "x1", "_eval_frame_text");
    emitter.instruction("add x1, x1, #11");                                     // the `line` key
    emitter.instruction("mov x2, #4");                                          // its length
    emitter.instruction("mov x5, #7");                                          // boxed Mixed value tag
    emitter.instruction("bl __rt_hash_set");                                    // insert `line`
    emitter.instruction("str x0, [sp, #16]");                                   // the hash may have moved
    abi::emit_symbol_address(emitter, "x1", "_eval_frame_text");
    emitter.instruction("mov x2, #4");                                          // "eval"
    emitter.instruction("mov x0, #1");                                          // runtime tag 1 = string
    emitter.instruction("bl __rt_mixed_from_value");                            // box the function name
    emitter.instruction("mov x3, x0");                                          // pass the boxed value
    emitter.instruction("mov x4, xzr");                                         // string keys have no high payload word
    emitter.instruction("ldr x0, [sp, #16]");                                   // the frame hash
    abi::emit_symbol_address(emitter, "x1", "_eval_frame_text");
    emitter.instruction("add x1, x1, #15");                                     // the `function` key
    emitter.instruction("mov x2, #8");                                          // its length
    emitter.instruction("mov x5, #7");                                          // boxed Mixed value tag
    emitter.instruction("bl __rt_hash_set");                                    // insert `function`
    crate::codegen_support::emit_box_current_owned_value_as_mixed(
        emitter,
        &crate::types::PhpType::AssocArray {
            key: Box::new(crate::types::PhpType::Str),
            value: Box::new(crate::types::PhpType::Mixed),
        },
    );
    emitter.label("__elephc_eval_frame_done");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore the walker's frame and return address
    emitter.instruction("add sp, sp, #64");                                     // release the reader frame
    emitter.instruction("ret");                                                 // return the frame value to the walker

    label_c_global(emitter, "__elephc_eval_fatal");
    emitter.instruction("mov x2, x1");                                          // move fatal length into the stderr write-length register
    emitter.instruction("mov x1, x0");                                          // move fatal pointer into the stderr write-buffer register
    emitter.instruction("mov x0, #2");                                          // select stderr for the unsuppressible fatal diagnostic
    emitter.syscall(4);
    abi::emit_exit(emitter, UNCAUGHT_EXIT_STATUS);

    label_c_global(emitter, "__elephc_eval_set_pcntl_dispatching");
    abi::emit_symbol_address(emitter, "x9", "__rt_pcntl_dispatching");
    // -- paired eval entry/exit preserves a guard already owned by an AOT dispatch --
    emitter.instruction("ldr x10, [x9]");                                       // retain the enclosing AOT or eval dispatch level
    emitter.instruction("cbz x0, __elephc_eval_pcntl_dispatch_leave");          // inactive releases only the eval-owned level
    emitter.instruction("add x10, x10, #1");                                    // acquire one eval dispatch level
    emitter.instruction("b __elephc_eval_pcntl_dispatch_store");                // share publication with the paired release
    emitter.label("__elephc_eval_pcntl_dispatch_leave");
    emitter.instruction("cbz x10, __elephc_eval_pcntl_dispatch_done");          // tolerate a defensive release without underflow
    emitter.instruction("sub x10, x10, #1");                                    // keep any enclosing AOT dispatch level active
    emitter.label("__elephc_eval_pcntl_dispatch_store");
    emitter.instruction("str x10, [x9]");                                       // publish the combined Fiber and reentrancy guard
    emitter.label("__elephc_eval_pcntl_dispatch_done");
    emitter.instruction("ret");                                                 // return to the Rust interpreter
    label_c_global(emitter, "__elephc_eval_warning_raw");
    emitter.instruction("mov x2, x1");                                          // adapt the already-filtered warning length to the writer ABI
    emitter.instruction("mov x1, x0");                                          // adapt the already-filtered warning pointer to the writer ABI
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // keep the Rust caller's frame pointer and return address
    emitter.instruction("bl __rt_diag_write");                                  // do not redispatch trigger_error default output
    emitter.instruction("bl __rt_log_flush");                                   // end the collected diagnostic for log_errors
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the Rust caller's frame pointer and return address
    emitter.instruction("ret");                                                 // return to the Rust interpreter
    label_c_global(emitter, "__elephc_eval_record_last_error");
    emitter.instruction("b __rt_last_error_record");                            // record eval's default-path error with the same six C arguments

}
