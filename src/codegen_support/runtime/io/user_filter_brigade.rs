//! Purpose:
//! Emits `__rt_user_filter_brigade_invoke`, the runtime entry point that
//! drives the PHP-canonical 4-arg `filter($in, $out, &$consumed,
//! $closing): int` contract on top of bucket brigades.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` (registered via
//!   `crate::codegen_support::runtime::io::user_filter_brigade::emit_*`).
//! - `__rt_apply_user_stream_filter` when the dispatched user filter's
//!   class metadata says vtable slot 3 (arity flag) is 1.
//!
//! Key details:
//! - Seeds an input brigade stdClass with one bucket holding the
//!   incoming stream bytes (matches what PHP's stream layer does for a
//!   single-segment read). The bucket carries `data` (string) and
//!   `datalen` (int) public properties, just like `stream_bucket_new`.
//! - Allocates a fresh output brigade and passes both to the user
//!   method as Mixed-boxed objects. The user method calls
//!   `stream_bucket_make_writeable($in)` to pop the input bucket and
//!   `stream_bucket_append($out, $bucket)` to enqueue results.
//! - After return, walks `$out->_buckets`, concatenates each bucket's
//!   `data` string into the staging buffer (`_stream_filter_buf`, growing to a
//!   heap block past 64 KiB), and returns the buffer/length to the caller in
//!   the standard string-result pair.
//! - `&$consumed` is a plain int address. Whatever the method leaves there is
//!   published in `_user_filter_last_consumed`, which `fwrite()` reports on a
//!   filtered stream (a filter that never assigns it answers 0). `$closing` is
//!   passed as a plain int: an untyped parameter is typed Int, so a boxed cell
//!   would arrive as its address. It is 1 for `stream_filter_remove()`'s closing
//!   flush and for the `fflush()`/`rewind()` write-chain flush.
//! - The method's `int` return value (PSFS_PASS_ON / FEED_ME /
//!   ERR_FATAL) is observed to decide the result:
//!   - `PSFS_PASS_ON` (2): walk `$out->_buckets` and concatenate the
//!     `data` strings into `_stream_filter_buf`.
//!   - `PSFS_FEED_ME` (1): return NOTHING. The filter has taken the input and has
//!     no output yet; `__rt_fread`'s buffered wrapper re-reads and dispatches again.
//!   - `PSFS_ERR_FATAL` (0): return an empty result to signal a fatal
//!     filter error to the caller.

use crate::codegen_support::{
    abi, emit::Emitter, platform::Arch, sentinels::emit_branch_if_null_container,
};

/// `__rt_user_filter_brigade_invoke`: dispatch a single 4-arg PHP filter
/// invocation through bucket brigades.
///
/// Input:  AArch64 x0=$this (obj), x1=buf_ptr, x2=buf_len, x3=method_ptr.
///         x86_64  rdi=$this (obj), rsi=buf_ptr, rdx=buf_len, rcx=method_ptr.
/// Output: AArch64 x1=result_ptr, x2=result_len (string-result pair).
///         x86_64  rax=result_ptr, rdx=result_len.
pub fn emit_user_filter_brigade_invoke(emitter: &mut Emitter) {
    emit_user_filter_brigade_call_protected(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_user_filter_brigade_invoke_linux_x86_64(emitter);
        return;
    }
    emit_user_filter_brigade_invoke_aarch64(emitter);
}

/// Emits the exception-contained wrapper that invokes one `filter()` method.
///
/// Input: one pointer to a request record. AArch64: `x0`; x86_64: `rdi`. The record holds the
/// method pointer, `$this`, the four call operands, and a result slot:
/// `[0]=method, [8]=$this, [16]=$in, [24]=$out, [32]=&$consumed, [40]=$closing, [48]=result`.
/// Returns 0 when the method returned, or 2 when it threw; the throwable stays pending in the
/// shared exception engine, and the dispatcher releases its own owners before rethrowing.
fn emit_user_filter_brigade_call_protected(emitter: &mut Emitter) {
    crate::codegen_support::runtime::exceptions::emit_protected(
        emitter,
        "__rt_user_filter_brigade_call_protected",
        user_filter_brigade_call_body,
    );
}

/// Reloads the retained request record inside the protected frame and calls the filter method.
fn user_filter_brigade_call_body(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("mov r11, QWORD PTR [rsp + 224]");                  // the request record retained by the protected frame
        emitter.instruction("mov r9, QWORD PTR [r11]");                         // method pointer
        emitter.instruction("mov rdi, QWORD PTR [r11 + 8]");                    // $this
        emitter.instruction("mov rsi, QWORD PTR [r11 + 16]");                   // $in
        emitter.instruction("mov rdx, QWORD PTR [r11 + 24]");                   // $out
        emitter.instruction("mov rcx, QWORD PTR [r11 + 32]");                   // &$consumed
        emitter.instruction("mov r8, QWORD PTR [r11 + 40]");                    // $closing
        emitter.instruction("call r9");                                         // invoke filter()
        emitter.instruction("mov r11, QWORD PTR [rsp + 224]");                  // reload the request after the call
        emitter.instruction("mov QWORD PTR [r11 + 48], rax");                   // retain the PSFS result for the dispatcher
    } else {
        emitter.instruction("ldr x9, [sp, #224]");                              // the request record retained by the protected frame
        emitter.instruction("ldr x10, [x9]");                                   // method pointer
        emitter.instruction("ldr x0, [x9, #8]");                                // $this
        emitter.instruction("ldr x1, [x9, #16]");                               // $in
        emitter.instruction("ldr x2, [x9, #24]");                               // $out
        emitter.instruction("ldr x3, [x9, #32]");                               // &$consumed
        emitter.instruction("ldr x4, [x9, #40]");                               // $closing
        emitter.instruction("blr x10");                                         // invoke filter()
        emitter.instruction("ldr x9, [sp, #224]");                              // reload the request after the call
        emitter.instruction("str x0, [x9, #48]");                               // retain the PSFS result for the dispatcher
    }
}

/// Publishes the stream the chain named into `$this->stream`, for one `filter()` call.
///
/// Reads `_user_filter_current_stream`, which the chain applier sets around the dispatch, and
/// stores a boxed resource at the offset the class's user-filter vtable records in slot 6. Does
/// nothing when either is absent: a class that declares no `stream` property, and a dispatch that
/// did not come from a chain node, both leave the property alone.
fn emit_user_filter_stream_seed_aarch64(emitter: &mut Emitter) {
    abi::emit_symbol_address(emitter, "x9", "_user_filter_current_stream");
    emitter.instruction("ldr x9, [x9]");                                        // the stream this call filters
    emitter.instruction("cbz x9, __rt_ufbi_no_stream");                         // not a chain dispatch: nothing to publish
    emitter.instruction("ldr x0, [sp, #0]");                                    // $this
    emitter.instruction("ldr x10, [x0]");                                       // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "x11", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // per-class user-filter vtable
    emitter.instruction("cbz x11, __rt_ufbi_no_stream");                        // branch when the value is zero
    emitter.instruction("ldr x11, [x11, #48]");                                 // slot 6 = the `stream` property offset
    emitter.instruction("cbz x11, __rt_ufbi_no_stream");                        // the class declares no such property
    emitter.instruction("str x11, [sp, #96]");                                  // the offset outlives the boxing call
    emitter.instruction("mov x0, #9");                                          // runtime tag 9 = resource
    emitter.instruction("mov x1, x9");                                          // payload = the opaque stream handle
    emitter.instruction("mov x2, #1");                                          // registry-owned resource marker
    emitter.instruction("bl __rt_mixed_from_value");                            // x0 = the boxed resource
    emitter.instruction("str x0, [sp, #104]");                                  // keep the seed cell across the default release
    emitter.instruction("ldr x11, [sp, #96]");                                  // the property offset
    emitter.instruction("ldr x10, [sp, #0]");                                   // $this
    emitter.instruction("ldr x9, [x10, x11]");                                  // the property's previous owner (usually the default null cell)
    emitter.instruction("cbz x9, __rt_ufbi_stream_store");                      // a zeroed slot owns nothing
    emitter.instruction("mov x0, x9");                                          // move the value
    emitter.instruction("bl __rt_decref_mixed");                                // publishing the seed must retire the default value
    emitter.instruction("ldr x11, [sp, #96]");                                  // restore the offset clobbered by the release
    emitter.instruction("ldr x10, [sp, #0]");                                   // and $this
    emitter.label("__rt_ufbi_stream_store");
    emitter.instruction("ldr x0, [sp, #104]");                                  // the boxed resource
    emitter.instruction("str x0, [x10, x11]");                                  // publish it for the call
    emitter.label("__rt_ufbi_no_stream");
}

/// Takes `$this->stream` away again, which is what php does when `filter()` returns.
fn emit_user_filter_stream_clear_aarch64(emitter: &mut Emitter, label_suffix: &str) {
    let no_clear = format!("__rt_ufbi_no_clear{label_suffix}");
    abi::emit_symbol_address(emitter, "x9", "_user_filter_current_stream");
    emitter.instruction("ldr x9, [x9]");                                        // load the field
    emitter.instruction(&format!("cbz x9, {no_clear}"));                        // nothing was published
    emitter.instruction("ldr x0, [sp, #0]");                                    // $this
    emitter.instruction("ldr x10, [x0]");                                       // class_id
    abi::emit_symbol_address(emitter, "x11", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // load the field
    emitter.instruction(&format!("cbz x11, {no_clear}"));                       // branch when the value is zero
    emitter.instruction("ldr x11, [x11, #48]");                                 // slot 6 = the `stream` property offset
    emitter.instruction(&format!("cbz x11, {no_clear}"));                       // branch when the value is zero
    emitter.instruction("ldr x9, [x0, x11]");                                   // the boxed resource this call published
    emitter.instruction("str xzr, [x0, x11]");                                  // php answers NULL outside the call
    emitter.instruction(&format!("cbz x9, {no_clear}"));                        // the method itself cleared it
    emitter.instruction("mov x0, x9");                                          // release the seed cell and its registry reference
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label(&no_clear);
}

/// The x86_64 mirror of `emit_user_filter_stream_seed_aarch64`.
fn emit_user_filter_stream_seed_x86_64(emitter: &mut Emitter) {
    abi::emit_symbol_address(emitter, "r10", "_user_filter_current_stream");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // the stream this call filters
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_no_stream_x86");                          // not a chain dispatch: nothing to publish
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // $this
    emitter.instruction("mov r9, QWORD PTR [rax]");                             // class_id at the head of the obj
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + r9*8]");                     // per-class user-filter vtable
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_no_stream_x86");                          // branch to __rt_ufbi_no_stream_x86
    emitter.instruction("mov r11, QWORD PTR [r11 + 48]");                       // slot 6 = the `stream` property offset
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_no_stream_x86");                          // the class declares no such property
    emitter.instruction("mov QWORD PTR [rbp - 104], r11");                      // the offset outlives the boxing call
    emitter.instruction("mov rdi, 9");                                          // runtime tag 9 = resource
    emitter.instruction("mov rsi, r10");                                        // payload = the opaque stream handle
    emitter.instruction("mov rdx, 1");                                          // registry-owned resource marker
    emitter.instruction("call __rt_mixed_from_value");                          // rax = the boxed resource
    emitter.instruction("mov QWORD PTR [rbp - 112], rax");                      // keep the seed cell across the default release
    emitter.instruction("mov r11, QWORD PTR [rbp - 104]");                      // the property offset
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // $this
    emitter.instruction("mov r10, QWORD PTR [r9 + r11]");                       // the property's previous owner (usually the default null cell)
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_stream_store_x86");                       // a zeroed slot owns nothing
    emitter.instruction("mov rax, r10");                                        // `__rt_decref_mixed` takes the cell in rax
    emitter.instruction("call __rt_decref_mixed");                              // publishing the seed must retire the default value
    emitter.instruction("mov r11, QWORD PTR [rbp - 104]");                      // restore the offset clobbered by the release
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // and $this
    emitter.label("__rt_ufbi_stream_store_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 112]");                      // the boxed resource
    emitter.instruction("mov QWORD PTR [r9 + r11], rax");                       // publish it for the call
    emitter.label("__rt_ufbi_no_stream_x86");
}

/// The x86_64 mirror of `emit_user_filter_stream_clear_aarch64`.
fn emit_user_filter_stream_clear_x86_64(emitter: &mut Emitter, label_suffix: &str) {
    let no_clear = format!("__rt_ufbi_no_clear_x86{label_suffix}");
    abi::emit_symbol_address(emitter, "r10", "_user_filter_current_stream");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // move the value
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction(&format!("jz {no_clear}"));                             // nothing was published
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // $this
    emitter.instruction("mov rax, QWORD PTR [r9]");                             // class_id
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");
    emitter.instruction("mov r11, QWORD PTR [r11 + rax*8]");                    // move the value
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction(&format!("jz {no_clear}"));                             // branch to {no_clear}
    emitter.instruction("mov r11, QWORD PTR [r11 + 48]");                       // slot 6 = the `stream` property offset
    emitter.instruction("test r11, r11");                                       // test the flag or mask
    emitter.instruction(&format!("jz {no_clear}"));                             // branch to {no_clear}
    emitter.instruction("mov r10, QWORD PTR [r9 + r11]");                       // the boxed resource this call published
    emitter.instruction("mov QWORD PTR [r9 + r11], 0");                         // php answers NULL outside the call
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction(&format!("jz {no_clear}"));                             // the method itself cleared it
    emitter.instruction("mov rax, r10");                                        // `__rt_decref_mixed` takes the cell in rax on SysV
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label(&no_clear);
}

/// Emits the user filter brigade invoke aarch64 stream runtime helper.
fn emit_user_filter_brigade_invoke_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: user_filter_brigade_invoke ---");
    emitter.label_global("__rt_user_filter_brigade_invoke");

    // Stack frame (128 bytes):
    //   [sp, #0]   = $this obj
    //   [sp, #8]   = original buf_ptr
    //   [sp, #16]  = original buf_len
    //   [sp, #24]  = method ptr
    //   [sp, #32]  = in_brigade obj
    //   [sp, #40]  = out_brigade obj
    //   [sp, #48]  = consumed Mixed (int=0)
    //   [sp, #56]  = closing  int (0 or 1)
    //   [sp, #64]  = bucket obj (transient during setup)
    //   [sp, #72]  = mixed_bucket cell ptr (transient)
    //   [sp, #80]  = mixed_buckets_array cell ptr (transient)
    //   [sp, #144] = saved x29
    //   [sp, #152] = saved x30
    //   [sp, #160] = saved x19 (bucket bytes / copy scratch)
    //   [sp, #168] = saved x25 (copy index)
    //   [sp, #176] = saved x26 (copy length)
    //
    // The walk-state spills below reach byte 119, so the saved pair lives above them: the old
    // `stp x29, x30, [sp, #112]` shared its first slot with `stp x12, x13, [sp, #104]` and with
    // the result-pair store in cleanup, which restored the CALLER's frame pointer from a string
    // cursor after every filtered read. x19/x25/x26 are callee-saved, and the copy loop below
    // clobbered the caller's loop counters with the filtered string length without saving them.
    //   [sp, #184] = dispatch status (0 normal return, 1 pending throwable)
    //   [sp, #192] = dispatch request: method, $this, $in, $out, &$consumed, $closing, result
    emitter.instruction("sub sp, sp, #256");                                    // allocate the brigade-invoke local frame
    emitter.instruction("stp x29, x30, [sp, #144]");                            // save frame pointer and return address
    emitter.instruction("str x19, [sp, #160]");                                 // preserve the caller's x19
    emitter.instruction("str x25, [sp, #168]");                                 // preserve the caller's x25
    emitter.instruction("str x26, [sp, #176]");                                 // preserve the caller's x26
    emitter.instruction("add x29, sp, #144");                                   // establish a stable frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save $this
    emitter.instruction("str x1, [sp, #8]");                                    // save buf_ptr
    emitter.instruction("str x2, [sp, #16]");                                   // save buf_len
    emitter.instruction("str x3, [sp, #24]");                                   // save method_ptr

    // -- Create the input brigade stdClass --
    abi::emit_call_label(emitter, "__rt_stdclass_new");                         // x0 = in_brigade obj
    emitter.instruction("str x0, [sp, #32]");                                   // save in_brigade

    // -- Create one bucket stdClass --
    abi::emit_call_label(emitter, "__rt_stdclass_new");                         // x0 = bucket obj
    emitter.instruction("str x0, [sp, #64]");                                   // save bucket

    // bucket->data = Mixed(string from original input).
    emitter.instruction("ldr x1, [sp, #8]");                                    // buf_ptr → payload lo
    emitter.instruction("ldr x2, [sp, #16]");                                   // buf_len → payload hi
    emitter.instruction("mov x0, #1");                                          // tag = 1 (string)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = mixed(string)
    emitter.instruction("mov x3, x0");                                          // value → 4th stdclass_set arg
    emitter.instruction("ldr x0, [sp, #64]");                                   // bucket obj
    abi::emit_symbol_address(emitter, "x1", "_brigade_data_key");
    emitter.instruction("mov x2, #4");                                          // prepare AArch64 call argument
    abi::emit_call_label(emitter, "__rt_stdclass_set");

    // bucket->datalen = Mixed(int buf_len).
    emitter.instruction("ldr x1, [sp, #16]");                                   // buf_len → int payload
    emitter.instruction("mov x2, #0");                                          // prepare AArch64 call argument
    emitter.instruction("mov x0, #0");                                          // tag = 0 (int)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov x3, x0");                                          // prepare AArch64 call argument
    emitter.instruction("ldr x0, [sp, #64]");                                   // bucket obj
    abi::emit_symbol_address(emitter, "x1", "_brigade_datalen_key");
    emitter.instruction("mov x2, #7");                                          // prepare AArch64 call argument
    abi::emit_call_label(emitter, "__rt_stdclass_set");

    // -- Box the bucket as Mixed(obj) --
    emitter.instruction("ldr x1, [sp, #64]");                                   // bucket obj → payload lo
    emitter.instruction("mov x2, #0");                                          // prepare AArch64 call argument
    emitter.instruction("mov x0, #6");                                          // tag = 6 (object)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = mixed(bucket)
    emitter.instruction("str x0, [sp, #72]");                                   // save mixed_bucket
    emitter.instruction("ldr x0, [sp, #64]");                                   // the bucket's creation reference
    abi::emit_call_label(emitter, "__rt_decref_any");                          // the Mixed cell now owns the object

    // -- Allocate a 1-slot indexed array with Mixed payload type and push the bucket --
    emitter.instruction("mov x0, #4");                                          // capacity 4 (min stride for new arrays)
    emitter.instruction("mov x1, #8");                                          // 8-byte slots (Mixed pointer)
    abi::emit_call_label(emitter, "__rt_array_new");                            // x0 = empty array
    // Stamp value_type = 7 (boxed Mixed) on the packed kind word.
    emitter.instruction("ldr x10, [x0, #-8]");                                  // load runtime value
    emitter.instruction("mov x12, #0x80ff");                                    // preserve low byte + COW bit
    emitter.instruction("and x10, x10, x12");                                   // mask runtime value
    emitter.instruction("mov x11, #7");                                         // value_type = boxed Mixed
    emitter.instruction("lsl x11, x11, #8");                                    // shift runtime value
    emitter.instruction("orr x10, x10, x11");                                   // combine runtime bit flags
    emitter.instruction("str x10, [x0, #-8]");                                  // store runtime value
    // Push the boxed bucket onto the array.
    // php's closing dispatch delivers an EMPTY BRIGADE, not one empty bucket. elephc pushed a
    // bucket whatever the input length, so `while ($b = stream_bucket_make_writeable($in))` ran a
    // second time over an empty `$b->data` — a filter that MUTATES its buckets applied twice, and
    // `$b->data = $b->data . "|"` over "abc" answered "abc||" where php answers "abc|". A filter
    // that only forwards its buckets cannot see the difference, which is why nothing caught it.
    emitter.instruction("ldr x9, [sp, #16]");                                   // the input length
    emitter.instruction("cbz x9, __rt_ufbi_no_input_bucket");                   // no input: the bucket cell is unused
    emitter.instruction("ldr x1, [sp, #72]");                                   // mixed_bucket
    abi::emit_call_label(emitter, "__rt_array_push_int");                       // x0 = updated array, owns the cell
    emitter.instruction("b __rt_ufbi_empty_brigade");                           // skip the unused-cell release
    emitter.label("__rt_ufbi_no_input_bucket");
    emitter.instruction("str x0, [sp, #96]");                                   // keep the empty array across the release
    emitter.instruction("ldr x0, [sp, #72]");                                   // the unused mixed_bucket cell
    abi::emit_call_label(emitter, "__rt_decref_any");                          // release it and the bucket it owns
    emitter.instruction("ldr x0, [sp, #96]");                                   // restore the empty array for boxing
    emitter.label("__rt_ufbi_empty_brigade");
    // Box the array as Mixed(indexed-array). `mixed_from_value` RETAINS a container it boxes,
    // so the array's own creation reference has to be released afterwards; otherwise clearing
    // the brigade's `_buckets` only drops the box's reference and the whole bucket graph stays
    // alive (measured: one 72-byte array, one stdClass bucket and its data cells per dispatch).
    emitter.instruction("str x0, [sp, #96]");                                   // keep the array creation reference
    emitter.instruction("mov x1, x0");                                          // prepare AArch64 call argument
    emitter.instruction("mov x2, #0");                                          // prepare AArch64 call argument
    emitter.instruction("mov x0, #4");                                          // tag = 4 (indexed array)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = mixed(_buckets array)
    emitter.instruction("str x0, [sp, #80]");                                   // save mixed_buckets_array
    emitter.instruction("ldr x0, [sp, #96]");                                   // the array's creation reference
    abi::emit_call_label(emitter, "__rt_decref_any");                          // the box retained its own reference
    emitter.instruction("ldr x0, [sp, #80]");                                   // restore the boxed cell for the property store

    // -- in_brigade->_buckets = mixed_buckets_array --
    emitter.instruction("mov x3, x0");                                          // prepare AArch64 call argument
    emitter.instruction("ldr x0, [sp, #32]");                                   // in_brigade
    abi::emit_symbol_address(emitter, "x1", "_brigade_buckets_key");
    emitter.instruction("mov x2, #8");                                          // prepare AArch64 call argument
    abi::emit_call_label(emitter, "__rt_stdclass_set");

    // -- Create output brigade stdClass --
    abi::emit_call_label(emitter, "__rt_stdclass_new");                         // x0 = out_brigade obj
    emitter.instruction("str x0, [sp, #40]");                                   // save out_brigade

    // -- Point &$consumed at a zeroed scratch slot --
    // An untyped by-ref parameter is an Int by-ref, so the method writes a plain i64 through the
    // address it receives — the same shape `stream_open`'s `&$opened_path` scratch uses. A Mixed
    // cell was passed here before, and the method wrote its count over the cell's TAG word.
    // A per-dispatch slot, not the shared global: a filter may call stream_filter_remove()
    // from inside filter(), which runs a nested closing dispatch before this one returns.
    emitter.instruction("str xzr, [sp, #120]");                                 // move the value
    emitter.instruction("add x9, sp, #120");                                    // compute the address or sum
    emitter.instruction("str x9, [sp, #48]");                                   // save the address the method binds to

    // -- Load $closing as a PLAIN int, not a Mixed cell --
    // An untyped `$closing` parameter is typed Int by the checker, so the method reads
    // the register as a number. Boxing it handed the method the CELL ADDRESS instead:
    // `if ($closing)` was true on every dispatch, which made a filter guarding its
    // closing flush answer PSFS_ERR_FATAL for ordinary reads and writes too.
    // Read/write dispatches leave the flag at 0; the flush `stream_filter_remove()`
    // performs raises it so `filter()` sees PHP's `$closing = true`.
    abi::emit_symbol_address(emitter, "x9", "_user_filter_closing");
    emitter.instruction("ldr x0, [x9]");                                        // the pending $closing value
    emitter.instruction("str x0, [sp, #56]");                                   // save it for the call

    // -- Call filter($this, $in, $out, &consumed, $closing) --
    // The user method's params are inferred as Object (no typehint, default
    // codegen treats them as object refs since the only call site — this
    // dispatcher — hands them stdClass instances). Pass raw obj pointers
    // for $in / $out, and Mixed(int) cell pointers for $consumed / $closing
    // (those flow through the regular Mixed arg path on the method side).
    // -- php publishes `$this->stream` for the DURATION of this call --
    //
    // Measured on `php -n` 8.5.6: the property is UNSET inside `onCreate()`, a live resource
    // inside `filter()`, and NULL again inside `onClose()`. elephc left it null throughout, so a
    // filter could not reach the stream it was filtering — the manual's own example does.
    // The chain published which stream this is; slot 6 of the class's user-filter vtable says
    // where the property lives, and is zero for a class that declares none.
    emit_user_filter_stream_seed_aarch64(emitter);

    // -- select each parameter's representation from the class mask --
    //
    // Slot 7 of the user-filter vtable is a bitmask of the first four parameters that are
    // declared `mixed` (or a union): bit 0 `$in`, bit 1 `$out`, bit 2 `&$consumed`, bit 3
    // `$closing`. The raw 4-arg form receives object/int pointers directly; the `mixed` form
    // receives Mixed cell pointers, and handing it a raw object was the SIGSEGV measured with
    // `filter(mixed $in, mixed $out, mixed &$consumed, mixed $closing)`.
    emitter.instruction("ldr x9, [sp, #0]");                                    // $this
    emitter.instruction("ldr x10, [x9]");                                       // class_id
    abi::emit_symbol_address(emitter, "x11", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // per-class filter vtable
    emitter.instruction("cbz x11, __rt_ufbi_no_mask");                          // no vtable: raw ABI
    emitter.instruction("ldr x9, [x11, #56]");                                  // slot 7 = boxed-parameter mask
    emitter.instruction("b __rt_ufbi_mask_ready");                              // branch to __rt_ufbi_mask_ready
    emitter.label("__rt_ufbi_no_mask");
    emitter.instruction("mov x9, #0");                                          // move the value
    emitter.label("__rt_ufbi_mask_ready");
    emitter.instruction("str x9, [sp, #8]");                                    // the original buffer pair is consumed by now
    emitter.instruction("str xzr, [sp, #64]");                                  // clear the boxed-cell slots
    emitter.instruction("str xzr, [sp, #72]");                                  // move the value
    emitter.instruction("str xzr, [sp, #80]");                                  // move the value
    emitter.instruction("str xzr, [sp, #104]");                                 // move the value
    emitter.instruction("ldr x1, [sp, #32]");                                   // raw $in by default
    emitter.instruction("ldr x2, [sp, #40]");                                   // raw $out by default
    emitter.instruction("ldr x3, [sp, #48]");                                   // consumed address by default
    emitter.instruction("ldr x4, [sp, #56]");                                   // plain $closing by default
    emitter.instruction("tst x9, #1");                                          // is $in declared mixed?
    emitter.instruction("b.eq __rt_ufbi_in_ready");                             // branch to __rt_ufbi_in_ready
    emitter.instruction("ldr x1, [sp, #32]");                                   // raw in obj
    emitter.instruction("mov x0, #6");                                          // tag = object
    emitter.instruction("mov x2, #0");                                          // move the value
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("str x0, [sp, #64]");                                   // boxed $in cell
    emitter.instruction("ldr x1, [sp, #64]");                                   // load the field
    emitter.label("__rt_ufbi_in_ready");
    emitter.instruction("ldr x9, [sp, #8]");                                    // load the field
    emitter.instruction("tst x9, #2");                                          // is $out declared mixed?
    emitter.instruction("b.eq __rt_ufbi_out_ready");                            // branch to __rt_ufbi_out_ready
    emitter.instruction("ldr x1, [sp, #40]");                                   // raw out obj
    emitter.instruction("mov x0, #6");                                          // tag = object
    emitter.instruction("mov x2, #0");                                          // move the value
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("str x0, [sp, #72]");                                   // boxed $out cell
    emitter.instruction("ldr x2, [sp, #72]");                                   // load the field
    emitter.label("__rt_ufbi_out_ready");
    // `&$consumed` stays an int address in both forms: php-src's user filter always receives a
    // plain count pointer, and an untyped by-ref parameter is typed Int by elephc.
    emitter.label("__rt_ufbi_consumed_ready");
    emitter.instruction("ldr x9, [sp, #8]");                                    // load the field
    emitter.instruction("tst x9, #8");                                          // is $closing declared mixed?
    emitter.instruction("b.eq __rt_ufbi_closing_ready");                        // branch to __rt_ufbi_closing_ready
    emitter.instruction("ldr x1, [sp, #56]");                                   // 0 or 1
    emitter.instruction("mov x2, #0");                                          // move the value
    emitter.instruction("mov x0, #3");                                          // tag = bool
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("str x0, [sp, #104]");                                  // boxed closing cell
    emitter.instruction("ldr x4, [sp, #104]");                                  // load the field
    emitter.label("__rt_ufbi_closing_ready");
    // Every boxing call above clobbers the argument registers, so the four operands are
    // reloaded from their frame slots once all of them are ready.
    emitter.instruction("ldr x1, [sp, #64]");                                   // boxed $in, if any
    emitter.instruction("cbnz x1, __rt_ufbi_final_in");                         // branch when the value is non-zero
    emitter.instruction("ldr x1, [sp, #32]");                                   // raw $in
    emitter.label("__rt_ufbi_final_in");
    emitter.instruction("ldr x2, [sp, #72]");                                   // boxed $out, if any
    emitter.instruction("cbnz x2, __rt_ufbi_final_out");                        // branch when the value is non-zero
    emitter.instruction("ldr x2, [sp, #40]");                                   // raw $out
    emitter.label("__rt_ufbi_final_out");
    emitter.instruction("ldr x3, [sp, #48]");                                   // consumed address
    emitter.instruction("ldr x4, [sp, #104]");                                  // boxed $closing, if any
    emitter.instruction("cbnz x4, __rt_ufbi_final_closing");                    // branch when the value is non-zero
    emitter.instruction("ldr x4, [sp, #56]");                                   // plain $closing
    emitter.label("__rt_ufbi_final_closing");
    // -- dispatch inside an exception boundary --
    //
    // `filter()` may throw. A direct call would longjmp past this runtime frame, leaking both
    // brigades, the bucket graph, the seeded `$this->stream` cell and any boxed parameters.
    // The protected wrapper contains the throw, returns status 2, and leaves the throwable
    // pending; the dispatcher retires its own owners below and then rethrows it.
    emitter.instruction("str x1, [sp, #208]");                                  // request.$in
    emitter.instruction("str x2, [sp, #216]");                                  // request.$out
    emitter.instruction("str x3, [sp, #224]");                                  // request.&$consumed
    emitter.instruction("str x4, [sp, #232]");                                  // request.$closing
    emitter.instruction("ldr x9, [sp, #0]");                                    // $this
    emitter.instruction("str x9, [sp, #200]");                                  // request.$this
    emitter.instruction("ldr x9, [sp, #24]");                                   // method pointer
    emitter.instruction("str x9, [sp, #192]");                                  // request.method
    emitter.instruction("str xzr, [sp, #184]");                                 // normal dispatch unless the boundary reports a throw
    emitter.instruction("add x0, sp, #192");                                    // hand the request to the protected wrapper
    abi::emit_call_label(emitter, "__rt_user_filter_brigade_call_protected");
    emitter.instruction("str x0, [sp, #184]");                                  // 0 = returned, 2 = pending throwable
    emitter.instruction("cbnz x0, __rt_ufbi_dispatch_threw");                   // release owners before propagating the throw
    emitter.instruction("ldr x0, [sp, #240]");                                  // request.result
    emitter.instruction("str x0, [sp, #88]");                                   // the PSFS code outlives the clear
    emit_user_filter_stream_clear_aarch64(emitter, "");
    for cell in [64usize, 72, 80, 104] {
        emitter.instruction(&format!("ldr x0, [sp, #{cell}]"));                 // a temporary boxed parameter
        let skip = format!("__rt_ufbi_boxed_ready_{cell}");
        emitter.instruction(&format!("cbz x0, {skip}"));                        // branch when the value is zero
        abi::emit_call_label(emitter, "__rt_decref_mixed");
        emitter.label(&skip);
    }
    emitter.instruction("ldr x0, [sp, #88]");                                   // and comes back for the store below
    emitter.instruction("b __rt_ufbi_psfs");                                    // the throw cleanup is laid out separately

    // -- a throw from filter(): release this frame's owners, then propagate --
    emitter.label("__rt_ufbi_dispatch_threw");
    // php skips the filter's onClose() when filter() itself threw. Mark THIS stream so its
    // later teardown skips only its own close hook, without a process-wide suppression mode.
    abi::emit_symbol_address(emitter, "x9", "_user_filter_current_stream");
    emitter.instruction("ldr x0, [x9]");                                        // the stream this filter is attached to
    emitter.instruction("cbz x0, __rt_ufbi_throw_marked");                      // no chain stream to mark
    abi::emit_call_label(emitter, "__rt_stream_state");
    emitter.instruction("cbz x0, __rt_ufbi_throw_marked");                      // the stream has no live state to mark
    emitter.instruction(&format!(
        "ldr x10, [x0, #{}]",
        crate::codegen_support::runtime::resources::layout::STREAM_OWNERSHIP_FLAGS_OFFSET
    ));                                                                         // current stream flags
    emitter.instruction(&format!(
        "orr x10, x10, #{}",
        crate::codegen_support::runtime::resources::layout::STREAM_STATE_FLAG_SILENT_CLOSE
    ));                                                                         // abandon this stream's close hooks
    emitter.instruction(&format!(
        "str x10, [x0, #{}]",
        crate::codegen_support::runtime::resources::layout::STREAM_OWNERSHIP_FLAGS_OFFSET
    ));                                                                         // publish the per-stream marker
    emitter.label("__rt_ufbi_throw_marked");
    emit_user_filter_stream_clear_aarch64(emitter, "_throw");
    for cell in [64usize, 72, 80, 104] {
        emitter.instruction(&format!("ldr x0, [sp, #{cell}]"));                 // a temporary boxed parameter
        let skip = format!("__rt_ufbi_threw_boxed_{cell}");
        emitter.instruction(&format!("cbz x0, {skip}"));                        // branch when the value is zero
        abi::emit_call_label(emitter, "__rt_decref_mixed");
        emitter.label(&skip);
    }
    emitter.instruction("ldr x0, [sp, #120]");                                  // a boxed count the method may have left behind
    emitter.instruction("str xzr, [sp, #120]");                                 // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // bounds-checks and skips raw integers
    emitter.instruction("mov x9, #1");                                          // mark the shared cleanup as a throw
    emitter.instruction("str x9, [sp, #184]");                                  // move the value
    emitter.instruction("b __rt_ufbi_cleanup");                                 // clear the brigades, then rethrow

    emitter.label("__rt_ufbi_psfs");
    // -- observe the PSFS return code (x0): 0=ERR_FATAL, 1=FEED_ME, 2=PASS_ON --
    emitter.instruction("str x0, [sp, #64]");                                   // save PSFS code (reuse bucket slot, now free)
    abi::emit_symbol_address(emitter, "x9", "_user_filter_last_psfs");
    emitter.instruction("str x0, [x9]");                                        // publish it: the pair this returns cannot carry it

    // -- publish whatever the method left in `&$consumed` --
    // php reports it as `fwrite()`'s answer on a filtered write stream, so a filter that never
    // assigns the parameter makes `fwrite()` return 0 even though the bytes were written.
    //
    // The by-ref lowering stores a boxed Mixed cell into the scratch after an arithmetic
    // update; the count is that cell's integer payload. A method that writes a raw integer
    // leaves a plain word instead. Both shapes are accepted, and the boxed one is released
    // here: the next dispatch zeroes the scratch, so nothing else would ever free it.
    emitter.instruction("ldr x10, [sp, #120]");                                 // raw integer or boxed cell for THIS dispatch
    emitter.instruction("str x10, [sp, #96]");                                  // keep it for the release below
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("cmp x10, x9");                                         // heap start is the buffer's ADDRESS
    emitter.instruction("b.lo __rt_ufbi_consumed_publish");                     // small integers are raw
    abi::emit_symbol_address(emitter, "x9", "_heap_off");
    emitter.instruction("ldr x9, [x9]");                                        // load the field
    abi::emit_symbol_address(emitter, "x11", "_heap_buf");
    emitter.instruction("add x9, x11, x9");                                     // heap end = base + bump extent
    emitter.instruction("cmp x10, x9");                                         // compare against the expected value
    emitter.instruction("b.hs __rt_ufbi_consumed_publish");                     // outside the heap: raw
    emitter.instruction("mov x0, x10");                                         // resolve any reference wrapper
    abi::emit_call_label(emitter, "__rt_mixed_deref_reference");   // tag 11 is a reference cell, not a concrete box
    emitter.instruction("ldr x10, [x0, #8]");                                   // the integer payload
    emitter.label("__rt_ufbi_consumed_publish");
    abi::emit_symbol_address(emitter, "x9", "_user_filter_last_consumed");
    emitter.instruction("str x10, [x9]");                                       // publish it beside the PSFS code
    emitter.instruction("str xzr, [sp, #120]");                                 // leave this dispatch's slot empty
    emitter.instruction("ldr x0, [sp, #96]");                                   // load the field
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // bounds-checks and skips raw integers
    emitter.instruction("ldr x0, [sp, #64]");                                   // restore the PSFS code for the branches below
    emitter.instruction("cmp x0, #0");                                          // ERR_FATAL?
    emitter.instruction("b.eq __rt_ufbi_fatal");                                // -> empty result (error signal)
    emitter.instruction("cmp x0, #1");                                          // FEED_ME?
    emitter.instruction("b.eq __rt_ufbi_feed_me");                              // -> passthrough (return input unchanged)

    // -- PASS_ON with input buckets the filter never took is php's "Unprocessed" warning --
    //
    // php checks the input brigade after the dispatch: a filter that answered PSFS_PASS_ON
    // without draining `$in` leaves buckets behind, which php reports and turns into a zero-byte
    // write. MEASURED on `php -n` 8.5.6.
    emitter.instruction("ldr x0, [sp, #32]");                                   // the input brigade object
    emitter.instruction("cbz x0, __rt_ufbi_input_clear");                       // no brigade: nothing left behind
    abi::emit_symbol_address(emitter, "x1", "_brigade_buckets_key");
    emitter.instruction("mov x2, #8");                                          // prepare AArch64 call argument
    abi::emit_call_label(emitter, "__rt_stdclass_get");                         // x0 = owned Mixed cell
    emitter.instruction("str x0, [sp, #96]");                                   // remember the cell for release
    emitter.instruction("ldr x9, [x0]");                                        // tag
    emitter.instruction("cmp x9, #4");                                          // indexed array?
    emitter.instruction("b.ne __rt_ufbi_input_release");                        // not an array: nothing to count
    emitter.instruction("ldr x9, [x0, #8]");                                    // array payload
    emitter.instruction("cbz x9, __rt_ufbi_input_release");                     // null payload: empty
    emitter.instruction("ldr x9, [x9]");                                        // logical length
    emitter.instruction("cbz x9, __rt_ufbi_input_release");                     // every bucket was consumed
    // -- unconsumed buckets: release the getter, warn with the CALLER's name, write nothing --
    emitter.instruction("ldr x0, [sp, #96]");                                   // the getter cell
    emitter.instruction("str xzr, [sp, #96]");                                  // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    // The diagnostic dispatchers take their fragment in x1/x2 (rdi/rsi on x86_64), not the
    // integer-result pair.
    abi::emit_symbol_address(emitter, "x1", "_diag_unprocessed_filter_prefix");
    emitter.instruction("mov x2, #9");                                          // "Warning: "
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::emit_symbol_address(emitter, "x9", "_io_fail_fn_ptr");
    emitter.instruction("ldr x1, [x9]");                                        // the builtin the program called
    abi::emit_symbol_address(emitter, "x9", "_io_fail_fn_len");
    emitter.instruction("ldr x2, [x9]");                                        // load the field
    // A zero name stands for `fwrite` on the write side, which is where unprocessed buckets can
    // appear; the read-side default would name a function that no filter drains buckets for.
    emitter.instruction("cbnz x2, __rt_ufbi_unprocessed_named");                // branch when the value is non-zero
    abi::emit_symbol_address(emitter, "x1", "_write_fn_name_fwrite");
    emitter.instruction("mov x2, #6");                                          // "fwrite"
    emitter.label("__rt_ufbi_unprocessed_named");
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::emit_symbol_address(emitter, "x1", "_diag_unprocessed_filter_suffix");
    emitter.instruction("mov x2, #58");                                         // "(): Unprocessed ... brigade\n"
    abi::emit_call_label(emitter, "__rt_diag_warning");
    abi::emit_symbol_address(emitter, "x9", "_user_filter_last_consumed");
    emitter.instruction("str xzr, [x9]");                                       // php answers zero bytes consumed
    abi::emit_symbol_address(emitter, "x1", "_stream_filter_buf");              // the pair a write consumes
    emitter.instruction("mov x2, #0");                                          // an empty result
    emitter.instruction("b __rt_ufbi_cleanup");                                 // release the brigades and return it
    emitter.label("__rt_ufbi_input_release");
    emitter.instruction("ldr x0, [sp, #96]");                                   // the getter cell
    emitter.instruction("str xzr, [sp, #96]");                                  // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label("__rt_ufbi_input_clear");

    // -- PASS_ON: walk out_brigade._buckets and concatenate the data fields --
    emitter.instruction("str xzr, [sp, #96]");                                  // no owned getter cell pending yet
    emitter.instruction("ldr x0, [sp, #40]");                                   // out_brigade obj
    abi::emit_symbol_address(emitter, "x1", "_brigade_buckets_key");
    emitter.instruction("mov x2, #8");                                          // prepare AArch64 call argument
    abi::emit_call_label(emitter, "__rt_stdclass_get");                         // x0 = owned Mixed cell
    emitter.instruction("str x0, [sp, #96]");                                   // remember the cell for release
    emitter.instruction("cbz x0, __rt_ufbi_empty");                             // no _buckets → empty output
    emitter.instruction("ldr x9, [x0]");                                        // tag
    emitter.instruction("cmp x9, #4");                                          // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_ufbi_empty");                                // branch when the checked value is nonzero or different
    emitter.instruction("ldr x9, [x0, #8]");                                    // array ptr
    emitter.instruction("str x9, [sp, #104]");                                  // keep the array while the getter cell is released
    emitter.instruction("mov x0, #0");                                          // no value to read back
    emitter.instruction("ldr x0, [sp, #96]");                                   // the getter cell itself
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // release the cell that owned the array
    emitter.instruction("str xzr, [sp, #96]");                                  // no pending cell remains
    emitter.instruction("ldr x9, [sp, #104]");                                  // restore the array pointer
    emit_branch_if_null_container(emitter, "x9", "x11", "__rt_ufbi_empty");
    emitter.instruction("ldr x10, [x9]");                                       // length
    emitter.instruction("cbz x10, __rt_ufbi_empty");                            // branch when the checked value is zero or equal

    // Concatenate loop. x9=array, x10=length, x12=base (_stream_filter_buf),
    // x13=write offset.
    // A previous dispatch may have grown the process-lifetime staging block. Start this
    // dispatch on that block when it exists: the static `.bss` block and the heap block are
    // different bases, and the copy loop's growth call only migrates the STATIC prefix. Starting
    // on the static block after a grown dispatch made the first 64 KiB of a large output come
    // from the heap block's stale previous contents while the tail was copied correctly.
    abi::emit_symbol_address(emitter, "x12", "_stream_filter_out_ptr");
    emitter.instruction("ldr x12, [x12]");                                      // the grown block, 0 before the first growth
    emitter.instruction("cbnz x12, __rt_ufbi_base_ready");                      // reuse the grown block
    abi::emit_symbol_address(emitter, "x12", "_stream_filter_buf");            // otherwise the static fast path
    emitter.label("__rt_ufbi_base_ready");
    abi::emit_symbol_address(emitter, "x16", "_stream_filter_out_cap");
    emitter.instruction("ldr x16, [x16]");                                      // capacity that belongs to the selected base
    emitter.instruction("cbnz x16, __rt_ufbi_cap_ready");                       // a grown block publishes its capacity
    emitter.instruction("mov x16, #65536");                                     // the static block's capacity
    emitter.label("__rt_ufbi_cap_ready");
    emitter.instruction("mov x13, #0");                                         // write cursor
    emitter.instruction("mov x14, #0");                                         // bucket index
    emitter.instruction("str x16, [sp, #136]");                                 // staging capacity before the first growth

    emitter.label("__rt_ufbi_walk_loop");
    emitter.instruction("cmp x14, x10");                                        // compare runtime values for the next branch
    emitter.instruction("b.ge __rt_ufbi_walk_done");                            // branch when comparison is at least target
    emitter.instruction("add x15, x9, #24");                                    // first payload slot
    emitter.instruction("ldr x0, [x15, x14, lsl #3]");                          // x0 = mixed(bucket) ptr
    emitter.instruction("cbz x0, __rt_ufbi_walk_next");                         // branch when the checked value is zero or equal
    emitter.instruction("ldr x16, [x0]");                                       // load runtime value
    emitter.instruction("cmp x16, #6");                                         // tag = obj?
    emitter.instruction("b.ne __rt_ufbi_walk_next");                            // branch when the checked value is nonzero or different
    emitter.instruction("ldr x0, [x0, #8]");                                    // bucket obj
    emit_branch_if_null_container(emitter, "x0", "x16", "__rt_ufbi_walk_next");

    // Save walk state across the stdclass_get call (x0-x18 are caller-saved).
    // Use non-overlapping 16-byte slots: 88..104, 104..120 (the previous
    // 88+96 overlapped at byte 96 and clobbered x10 with x12, which
    // corrupted the length and caused the copy loop to read past the
    // bucket's data string).
    emitter.instruction("stp x9, x10, [sp, #88]");                              // [88..104] = array + length
    emitter.instruction("stp x12, x13, [sp, #104]");                            // [104..120] = buf base + write cursor (non-overlapping)
    emitter.instruction("str x14, [sp, #80]");                                  // [80..88] = bucket index (slot reused — was scratch earlier)
    abi::emit_symbol_address(emitter, "x1", "_brigade_data_key");
    emitter.instruction("mov x2, #4");                                          // prepare AArch64 call argument
    abi::emit_call_label(emitter, "__rt_stdclass_get");                         // x0 = Mixed*
    emitter.instruction("ldp x9, x10, [sp, #88]");                              // restore array + length
    emitter.instruction("ldp x12, x13, [sp, #104]");                            // restore buf base + write cursor
    emitter.instruction("ldr x14, [sp, #80]");                                  // restore bucket index

    emitter.instruction("cbz x0, __rt_ufbi_walk_next");                         // branch when the checked value is zero or equal
    emitter.instruction("str x0, [sp, #64]");                                   // this `data` getter cell is retained and owned here
    emitter.instruction("ldr x16, [x0]");                                       // load runtime value
    emitter.instruction("cmp x16, #1");                                         // tag = string?
    emitter.instruction("b.ne __rt_ufbi_walk_release");                         // release the cell; this bucket has no string to copy
    emitter.instruction("ldr x17, [x0, #8]");                                   // string ptr
    // x18 is the "platform register" on Apple AArch64 — reserved for the OS
    // (TLS pointer) and clobbered by the kernel at arbitrary points. We
    // can't use it for the loop's length variable. Use x26 (callee-saved
    // scratch) instead, both here for the length and below for the copy loop.
    emitter.instruction("ldr x26, [x0, #16]");                                  // string len
    emitter.instruction("mov x25, #0");                                         // copy index
    emitter.label("__rt_ufbi_copy_byte");
    emitter.instruction("cmp x25, x26");                                        // compare runtime values for the next branch
    emitter.instruction("b.hs __rt_ufbi_copy_done");                            // stop copying once the source string length is reached
    emitter.instruction("ldrb w19, [x17, x25]");                                // load runtime value
    // A dispatch may emit more than the static 64 KiB block (a pass-through filter already does
    // for a >64 KiB write), so the staging buffer grows on demand instead of overrunning `.bss`.
    emitter.instruction("ldr x11, [sp, #136]");                                 // current staging capacity
    emitter.instruction("cmp x13, x11");                                        // would this byte overflow it?
    emitter.instruction("b.lo __rt_ufbi_copy_room");                            // still room: store it
    emitter.instruction("str x13, [sp, #248]");                                 // x13 is caller-saved: the write cursor must survive
    emitter.instruction("mov x0, x13");                                         // one more byte than the bytes already written
    emitter.instruction("add x0, x0, #1");                                      // compute the address or sum
    emitter.instruction("mov x1, x13");                                         // migrate the prefix already staged
    abi::emit_call_label(emitter, "__rt_stream_filter_out_reserve");
    emitter.instruction("mov x12, x0");                                         // the base may have moved to the heap
    emitter.instruction("ldr x13, [sp, #248]");                                 // the write cursor again
    // The call clobbers every caller-saved register, and the frame's high slots hold the saved
    // callee-saved registers, so reload the walk state from the slots the walk already keeps
    // for the getter call: [64] = its cell (still owned until the release below), [80] = the
    // bucket index, [88]/[96] = the array and its length.
    emitter.instruction("ldr x0, [sp, #64]");                                   // the retained `data` getter cell
    emitter.instruction("ldr x17, [x0, #8]");                                   // the bucket's string pointer again
    emitter.instruction("ldr x14, [sp, #80]");                                  // the bucket index again
    emitter.instruction("ldp x9, x10, [sp, #88]");                              // the array and its length again
    abi::emit_symbol_address(emitter, "x16", "_stream_filter_out_cap");        // x9 holds the array again
    emitter.instruction("ldr x11, [x16]");                                      // the capacity the growth settled on
    emitter.instruction("str x11, [sp, #136]");                                 // move the value
    emitter.label("__rt_ufbi_copy_room");
    emitter.instruction("strb w19, [x12, x13]");                                // store runtime value
    emitter.instruction("add x13, x13, #1");                                    // advance runtime pointer or counter
    emitter.instruction("add x25, x25, #1");                                    // advance runtime pointer or counter
    emitter.instruction("b __rt_ufbi_copy_byte");                               // continue at target label
    emitter.label("__rt_ufbi_copy_done");
    // `__rt_stdclass_get` retains every property cell it returns, so the per-bucket `data`
    // cell has to be released or every bucket in an out-brigade leaks its property graph.
    emitter.label("__rt_ufbi_walk_release");
    emitter.instruction("stp x9, x10, [sp, #88]");                              // keep array + length across the release
    emitter.instruction("stp x12, x13, [sp, #104]");                            // keep buf base + write cursor
    emitter.instruction("str x14, [sp, #80]");                                  // keep the bucket index
    emitter.instruction("ldr x0, [sp, #64]");                                   // the retained data cell
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // drop this dispatch's own reference
    emitter.instruction("ldp x9, x10, [sp, #88]");                              // restore array + length
    emitter.instruction("ldp x12, x13, [sp, #104]");                            // restore buf base + write cursor
    emitter.instruction("ldr x14, [sp, #80]");                                  // restore the bucket index

    emitter.label("__rt_ufbi_walk_next");
    emitter.instruction("add x14, x14, #1");                                    // advance runtime pointer or counter
    emitter.instruction("b __rt_ufbi_walk_loop");                               // continue at target label

    emitter.label("__rt_ufbi_walk_done");
    emitter.instruction("mov x1, x12");                                         // result ptr (filter buf base)
    emitter.instruction("mov x2, x13");                                         // result len
    emitter.instruction("b __rt_ufbi_cleanup");                                 // release the brigades before returning

    // -- PSFS_ERR_FATAL: return empty (the stream layer treats this as a filter error) --
    emitter.label("__rt_ufbi_fatal");
    abi::emit_symbol_address(emitter, "x1", "_stream_filter_buf");
    emitter.instruction("mov x2, #0");                                          // empty result signals a fatal filter error
    emitter.instruction("b __rt_ufbi_cleanup");                                 // release the brigades before return empty result to the caller

    // -- PSFS_FEED_ME: the filter kept the input and produced nothing yet --
    //
    // This used to hand the ORIGINAL input back, on the theory that the stream layer would
    // re-read and dispatch again. Nothing did, so the caller received the filter's raw,
    // unfiltered bytes — a silent wrong result for any filter that buffers across dispatches.
    // Answering empty is what PSFS_FEED_ME means; `__rt_fread`'s buffered wrapper is what
    // fetches more input and dispatches again.
    emitter.label("__rt_ufbi_feed_me");
    abi::emit_symbol_address(emitter, "x1", "_stream_filter_buf");              // a readable pointer for a zero-length result
    emitter.instruction("mov x2, #0");                                          // the filter has produced nothing to pass on
    emitter.instruction("b __rt_ufbi_cleanup");                                 // release the brigades before return an empty result

    emitter.label("__rt_ufbi_empty");
    emitter.instruction("ldr x0, [sp, #96]");                                   // a getter cell that was not released
    emitter.instruction("cbz x0, __rt_ufbi_empty_ready");                       // branch when the value is zero
    emitter.instruction("str xzr, [sp, #96]");                                  // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label("__rt_ufbi_empty_ready");
    abi::emit_symbol_address(emitter, "x1", "_stream_filter_buf");
    emitter.instruction("mov x2, #0");                                          // prepare AArch64 call argument
    emitter.instruction("b __rt_ufbi_cleanup");                                 // release the brigades before return to caller
    emitter.label("__rt_ufbi_cleanup");
    emitter.instruction("str x1, [sp, #96]");                                   // keep the result pointer across the releases
    emitter.instruction("str x2, [sp, #104]");                                  // and the result length
    // Overwrite each brigade's `_buckets` with null before dropping the object. The property
    // retains its own array cell, and the stdClass teardown does not always reach it on this
    // path; an explicit null store releases the cell (and every bucket it owns) while the
    // brigade is still alive.
    emitter.instruction("ldr x9, [sp, #32]");                                   // the input brigade, if any
    emitter.instruction("cbz x9, __rt_ufbi_clear_in_done");                     // branch when the value is zero
    emitter.instruction("mov x0, #8");                                          // tag = 8 (null)
    emitter.instruction("mov x1, #0");                                          // move the value
    emitter.instruction("mov x2, #0");                                          // move the value
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov x3, x0");                                          // the null cell `stdclass_set` takes
    emitter.instruction("ldr x0, [sp, #32]");                                   // load the field
    abi::emit_symbol_address(emitter, "x1", "_brigade_buckets_key");
    emitter.instruction("mov x2, #8");                                          // move the value
    abi::emit_call_label(emitter, "__rt_stdclass_set");
    emitter.label("__rt_ufbi_clear_in_done");
    emitter.instruction("ldr x9, [sp, #40]");                                   // the output brigade, if any
    emitter.instruction("cbz x9, __rt_ufbi_clear_out_done");                    // branch when the value is zero
    emitter.instruction("mov x0, #8");                                          // tag = 8 (null)
    emitter.instruction("mov x1, #0");                                          // move the value
    emitter.instruction("mov x2, #0");                                          // move the value
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov x3, x0");                                          // move the value
    emitter.instruction("ldr x0, [sp, #40]");                                   // load the field
    abi::emit_symbol_address(emitter, "x1", "_brigade_buckets_key");
    emitter.instruction("mov x2, #8");                                          // move the value
    abi::emit_call_label(emitter, "__rt_stdclass_set");
    emitter.label("__rt_ufbi_clear_out_done");
    emitter.instruction("ldr x0, [sp, #32]");                                   // the input brigade owns its bucket graph
    emitter.instruction("cbz x0, __rt_ufbi_clean_in_done");                     // branch when the value is zero
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_ufbi_clean_in_done");
    emitter.instruction("ldr x0, [sp, #40]");                                   // the output brigade owns the appended buckets
    emitter.instruction("cbz x0, __rt_ufbi_clean_out_done");                    // branch when the value is zero
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_ufbi_clean_out_done");
    emitter.instruction("ldr x1, [sp, #96]");                                   // restore the result pair
    emitter.instruction("ldr x2, [sp, #104]");                                  // load the field
    emitter.instruction("ldr x9, [sp, #184]");                                  // did filter() throw?
    emitter.instruction("cbnz x9, __rt_ufbi_rethrow");                          // propagate the preserved throwable after cleanup
    emitter.instruction("ldr x19, [sp, #160]");                                 // restore the caller's x19
    emitter.instruction("ldr x25, [sp, #168]");                                 // restore the caller's x25
    emitter.instruction("ldr x26, [sp, #176]");                                 // restore the caller's x26
    emitter.instruction("ldp x29, x30, [sp, #144]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #256");                                    // release runtime stack frame
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_ufbi_rethrow");
    abi::emit_call_label(emitter, "__rt_rethrow_current");                     // rethrow never returns
}

/// Emits the Linux x86_64 stream runtime helper for user filter brigade invoke.
fn emit_user_filter_brigade_invoke_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: user_filter_brigade_invoke ---");
    emitter.label_global("__rt_user_filter_brigade_invoke");

    // Frame layout (rbp-relative, 128 bytes):
    //   [rbp -   8] $this obj
    //   [rbp -  16] buf_ptr
    //   [rbp -  24] buf_len
    //   [rbp -  32] method_ptr
    //   [rbp -  40] in_brigade obj
    //   [rbp -  48] out_brigade obj
    //   [rbp -  56] consumed mixed
    //   [rbp -  64] closing  int (0 or 1)
    //   [rbp -  72] bucket obj (transient) / later mixed_in
    //   [rbp -  80] mixed_bucket    / later mixed_out
    //   [rbp -  88] mixed_buckets_array
    //   [rbp - 112] walk-state save slots
    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish runtime frame pointer
    // Frame (240 bytes): slots down to [rbp-128], then two 48-byte exception-cleanup records
    // at [rbp-192] and [rbp-240]. [rbp-128] carries the previous `_exc_call_frame_top` while the
    // records are published; the walk path reuses it after they are popped.
    emitter.instruction("sub rsp, 240");                                        // local frame (16-byte aligned: prior call pushed ret, push rbp → 0-mod-16; -240 stays 0-mod-16)
    emitter.instruction("mov QWORD PTR [rbp - 240], r12");                      // preserve the caller's callee-saved registers
    emitter.instruction("mov QWORD PTR [rbp - 232], r13");                      // move the value
    emitter.instruction("mov QWORD PTR [rbp - 224], r14");                      // move the value
    emitter.instruction("mov QWORD PTR [rbp - 216], r15");                      // move the value
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // $this
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // buf_ptr
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // buf_len
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // method_ptr

    // -- Create input brigade --
    abi::emit_call_label(emitter, "__rt_stdclass_new");
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // store runtime value

    // -- Create bucket --
    abi::emit_call_label(emitter, "__rt_stdclass_new");
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // bucket obj

    // bucket->data = Mixed(string)
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // buf_ptr → payload lo
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // buf_len → payload hi
    emitter.instruction("mov rax, 1");                                          // tag string
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov rcx, rax");                                        // mixed_str → 4th arg
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // bucket obj
    abi::emit_symbol_address(emitter, "rsi", "_brigade_data_key");
    emitter.instruction("mov rdx, 4");                                          // prepare SysV call argument
    abi::emit_call_label(emitter, "__rt_stdclass_set");

    // bucket->datalen = Mixed(int=len)
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // buf_len → int payload
    emitter.instruction("xor esi, esi");                                        // clear register value
    emitter.instruction("mov rax, 0");                                          // tag int
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov rcx, rax");                                        // prepare SysV call argument
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // prepare SysV call argument
    abi::emit_symbol_address(emitter, "rsi", "_brigade_datalen_key");
    emitter.instruction("mov rdx, 7");                                          // prepare SysV call argument
    abi::emit_call_label(emitter, "__rt_stdclass_set");

    // -- Box bucket as Mixed(obj) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // prepare SysV call argument
    emitter.instruction("xor esi, esi");                                        // clear register value
    emitter.instruction("mov rax, 6");                                          // tag obj
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // mixed_bucket
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // the bucket's creation reference
    abi::emit_call_label(emitter, "__rt_decref_any");                          // the Mixed cell now owns the object

    // -- Allocate _buckets array, push bucket, box as Mixed(indexed-array) --
    emitter.instruction("mov rdi, 4");                                          // prepare SysV call argument
    emitter.instruction("mov rsi, 8");                                          // prepare SysV call argument
    abi::emit_call_label(emitter, "__rt_array_new");
    emitter.instruction("mov r10, QWORD PTR [rax - 8]");                        // move runtime value between registers
    emitter.instruction("mov r11, 0xffffffff000080ff");                         // move runtime value between registers
    emitter.instruction("and r10, r11");                                        // mask runtime value
    emitter.instruction("mov r11, 7");                                          // move runtime value between registers
    emitter.instruction("shl r11, 8");                                          // shift runtime value
    emitter.instruction("or r10, r11");                                         // combine runtime bit flags
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // store runtime value
    emitter.instruction("mov rdi, rax");                                        // prepare SysV call argument
    // See the AArch64 counterpart: php's closing dispatch delivers an EMPTY BRIGADE, and a filter
    // that mutates its buckets applied twice without this.
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // the input length
    emitter.instruction("je __rt_ufbi_no_input_bucket_x");                      // no input: the bucket cell is unused
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");                       // mixed_bucket
    abi::emit_call_label(emitter, "__rt_array_push_int");
    emitter.instruction("mov rdi, rax");                                        // prepare SysV call argument
    emitter.instruction("jmp __rt_ufbi_empty_brigade_x");                       // skip the unused-cell release
    emitter.label("__rt_ufbi_no_input_bucket_x");
    emitter.instruction("mov QWORD PTR [rbp - 128], rdi");                      // keep the empty array across the release
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // the unused mixed_bucket cell
    abi::emit_call_label(emitter, "__rt_decref_any");                          // release it and the bucket it owns
    emitter.instruction("mov rdi, QWORD PTR [rbp - 128]");                      // restore the empty array for boxing
    emitter.label("__rt_ufbi_empty_brigade_x");
    // See the AArch64 arm: `mixed_from_value` retains the array, so drop the creation reference.
    emitter.instruction("mov QWORD PTR [rbp - 128], rax");                      // keep the array creation reference
    emitter.instruction("xor esi, esi");                                        // clear register value
    emitter.instruction("mov rax, 4");                                          // tag indexed-array
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // mixed_buckets_array
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // the array's creation reference
    abi::emit_call_label(emitter, "__rt_decref_any");                          // the box retained its own reference
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // restore the boxed cell for the property store

    // -- in_brigade->_buckets = mixed_buckets_array --
    emitter.instruction("mov rcx, rax");                                        // prepare SysV call argument
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // in_brigade
    abi::emit_symbol_address(emitter, "rsi", "_brigade_buckets_key");
    emitter.instruction("mov rdx, 8");                                          // prepare SysV call argument
    abi::emit_call_label(emitter, "__rt_stdclass_set");

    // -- Create output brigade --
    abi::emit_call_label(emitter, "__rt_stdclass_new");
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // out_brigade

    // -- Point &$consumed at a zeroed scratch slot --
    // See the AArch64 counterpart: an untyped by-ref parameter is an Int by-ref, so the method
    // writes a plain i64 through the address it receives, not into a Mixed cell.
    emitter.instruction("mov QWORD PTR [rbp - 144], 0");                        // move the value
    emitter.instruction("lea r10, [rbp - 144]");                                // compute the address or sum
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // save the address the method binds to

    // -- $closing as a PLAIN int, not a Mixed cell --
    // See the AArch64 counterpart: the method reads this register as a number, so a
    // boxed cell reached it as an address and made `if ($closing)` always true. Only
    // the flush `stream_filter_remove()` performs raises the flag.
    abi::emit_symbol_address(emitter, "r10", "_user_filter_closing");
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // the pending $closing value
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // save it for the call

    // -- Call filter($this, $in, $out, $consumed, $closing) --
    // Pass raw obj pointers for $in/$out (the user method's params are
    // inferred as Object). $consumed and $closing are passed as Mixed(int)
    // cells through the regular Mixed-arg ABI path.
    // See the AArch64 counterpart: php publishes `$this->stream` for the DURATION of this call.
    emit_user_filter_stream_seed_x86_64(emitter);

    // -- select each parameter's representation from the class mask --
    // Slot 7 of the user-filter vtable is a bitmask of the first four parameters that are
    // declared `mixed`/union. The raw form takes object/int pointers; the mixed form takes
    // Mixed cell pointers (see the AArch64 arm). `&$consumed` stays an int address.
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // $this
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // class_id
    abi::emit_symbol_address(emitter, "r10", "_user_filter_vtable_ptrs");
    emitter.instruction("mov r10, QWORD PTR [r10 + r11*8]");                    // per-class filter vtable
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_no_mask_x");                              // branch to __rt_ufbi_no_mask_x
    emitter.instruction("mov r10, QWORD PTR [r10 + 56]");                       // slot 7 = boxed-parameter mask
    emitter.instruction("jmp __rt_ufbi_mask_ready_x");                          // branch to __rt_ufbi_mask_ready_x
    emitter.label("__rt_ufbi_no_mask_x");
    emitter.instruction("xor r10d, r10d");                                      // apply the arithmetic operation
    emitter.label("__rt_ufbi_mask_ready_x");
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // the original buffer pair is consumed by now
    emitter.instruction("mov QWORD PTR [rbp - 72], 0");                         // clear the boxed-cell slots
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // move the value
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // move the value
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // raw $in by default
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // raw $out by default
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // consumed address
    emitter.instruction("mov r8, QWORD PTR [rbp - 64]");                        // plain $closing
    emitter.instruction("test r10, 1");                                         // is $in declared mixed?
    emitter.instruction("jz __rt_ufbi_in_ready_x");                             // branch to __rt_ufbi_in_ready_x
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // raw in obj
    emitter.instruction("xor esi, esi");                                        // apply the arithmetic operation
    emitter.instruction("mov rax, 6");                                          // tag = object
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // move the value
    emitter.label("__rt_ufbi_in_ready_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // move the value
    emitter.instruction("test r10, 2");                                         // is $out declared mixed?
    emitter.instruction("jz __rt_ufbi_out_ready_x");                            // branch to __rt_ufbi_out_ready_x
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // raw out obj
    emitter.instruction("xor esi, esi");                                        // apply the arithmetic operation
    emitter.instruction("mov rax, 6");                                          // tag = object
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // move the value
    emitter.label("__rt_ufbi_out_ready_x");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // move the value
    emitter.instruction("test r10, 8");                                         // is $closing declared mixed?
    emitter.instruction("jz __rt_ufbi_closing_ready_x");                        // branch to __rt_ufbi_closing_ready_x
    emitter.instruction("mov rdi, QWORD PTR [rbp - 64]");                       // 0 or 1
    emitter.instruction("xor esi, esi");                                        // apply the arithmetic operation
    emitter.instruction("mov rax, 3");                                          // tag = bool
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // move the value
    emitter.label("__rt_ufbi_closing_ready_x");
    // Reload every argument after the boxing calls.
    emitter.instruction("mov rsi, QWORD PTR [rbp - 72]");                       // move the value
    emitter.instruction("test rsi, rsi");                                       // test the flag or mask
    emitter.instruction("jnz __rt_ufbi_final_in_x");                            // branch to __rt_ufbi_final_in_x
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // move the value
    emitter.label("__rt_ufbi_final_in_x");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 80]");                       // move the value
    emitter.instruction("test rdx, rdx");                                       // test the flag or mask
    emitter.instruction("jnz __rt_ufbi_final_out_x");                           // branch to __rt_ufbi_final_out_x
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // move the value
    emitter.label("__rt_ufbi_final_out_x");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // move the value
    emitter.instruction("mov r8, QWORD PTR [rbp - 88]");                        // move the value
    emitter.instruction("test r8, r8");                                         // test the flag or mask
    emitter.instruction("jnz __rt_ufbi_final_closing_x");                       // branch to __rt_ufbi_final_closing_x
    emitter.instruction("mov r8, QWORD PTR [rbp - 64]");                        // move the value
    emitter.label("__rt_ufbi_final_closing_x");
    // -- dispatch inside an exception boundary --
    //
    // See the AArch64 arm: a direct filter() call would longjmp past this runtime frame and
    // leak both brigades, the bucket graph, the seed cell and any boxed parameters. The
    // protected wrapper contains the throw and reports status 2; this frame retires its own
    // owners below and then rethrows the pending throwable.
    emitter.instruction("mov QWORD PTR [rbp - 184], rsi");                      // request.$in
    emitter.instruction("mov QWORD PTR [rbp - 176], rdx");                      // request.$out
    emitter.instruction("mov QWORD PTR [rbp - 168], rcx");                      // request.&$consumed
    emitter.instruction("mov QWORD PTR [rbp - 160], r8");                       // request.$closing
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // $this
    emitter.instruction("mov QWORD PTR [rbp - 192], r9");                       // request.$this
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // method pointer
    emitter.instruction("mov QWORD PTR [rbp - 200], r9");                       // request.method
    emitter.instruction("mov QWORD PTR [rbp - 136], 0");                        // normal dispatch unless the boundary reports a throw
    emitter.instruction("lea rdi, [rbp - 200]");                                // request.method is field zero
    abi::emit_call_label(emitter, "__rt_user_filter_brigade_call_protected");
    emitter.instruction("mov QWORD PTR [rbp - 136], rax");                      // 0 = returned, 2 = pending throwable
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jnz __rt_ufbi_dispatch_threw_x");                      // release owners before propagating the throw
    emitter.instruction("mov rax, QWORD PTR [rbp - 152]");                      // request.result (field 48)
    emitter.instruction("mov QWORD PTR [rbp - 96], rax");                       // the PSFS code outlives the clear
    emit_user_filter_stream_clear_x86_64(emitter, "");
    for slot in [72usize, 80, 88] {
        emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {slot}]"));     // a temporary boxed parameter
        let skip = format!("__rt_ufbi_boxed_ready_{slot}_x");
        emitter.instruction("test rax, rax");                                   // test the flag or mask
        emitter.instruction(&format!("jz {skip}"));                             // branch to {skip}
        abi::emit_call_label(emitter, "__rt_decref_mixed");
        emitter.label(&skip);
    }
    emitter.instruction("mov rax, QWORD PTR [rbp - 96]");                       // and comes back for the store below
    emitter.instruction("jmp __rt_ufbi_psfs_x");                                // the throw cleanup is laid out separately

    // -- a throw from filter(): release this frame's owners, then propagate --
    emitter.label("__rt_ufbi_dispatch_threw_x");
    // See the AArch64 arm: mark only this stream, not a process-wide close mode.
    abi::emit_symbol_address(emitter, "r10", "_user_filter_current_stream");
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // the stream this filter is attached to
    emitter.instruction("test rax, rax");                                       // did this filter come from a chain node?
    emitter.instruction("jz __rt_ufbi_throw_marked_x");                         // a direct simple-filter dispatch has no stream state
    emitter.instruction("mov rdi, rax");                                        // pass the handle to the state lookup
    abi::emit_call_label(emitter, "__rt_stream_state");
    emitter.instruction("test rax, rax");                                       // did the stream resolve?
    emitter.instruction("jz __rt_ufbi_throw_marked_x");                         // no state to mark
    emitter.instruction(&format!(
        "or QWORD PTR [rax + {}], {}",
        crate::codegen_support::runtime::resources::layout::STREAM_OWNERSHIP_FLAGS_OFFSET,
        crate::codegen_support::runtime::resources::layout::STREAM_STATE_FLAG_SILENT_CLOSE
    ));                                                                         // publish the per-stream marker
    emitter.label("__rt_ufbi_throw_marked_x");
    emit_user_filter_stream_clear_x86_64(emitter, "_throw");
    for slot in [72usize, 80, 88] {
        emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {slot}]"));     // a temporary boxed parameter
        let skip = format!("__rt_ufbi_threw_boxed_{slot}_x");
        emitter.instruction("test rax, rax");                                   // test the flag or mask
        emitter.instruction(&format!("jz {skip}"));                             // branch to {skip}
        abi::emit_call_label(emitter, "__rt_decref_mixed");
        emitter.label(&skip);
    }
    emitter.instruction("mov rax, QWORD PTR [rbp - 144]");                      // move the value
    emitter.instruction("mov QWORD PTR [rbp - 144], 0");                        // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // bounds-checks and skips raw integers
    // The walk never ran, so publish the caller's callee-saved values where the shared
    // cleanup restores them from.
    for (slot, saved) in [(96usize, 240usize), (104, 232), (112, 224), (120, 216)] {
        emitter.instruction(&format!("mov r11, QWORD PTR [rbp - {saved}]"));    // move the value
        emitter.instruction(&format!("mov QWORD PTR [rbp - {slot}], r11"));     // move the value
    }
    emitter.instruction("mov QWORD PTR [rbp - 136], 1");                        // mark the shared cleanup as a throw
    emitter.instruction("xor eax, eax");                                        // the shared cleanup pushes a placeholder result pair
    emitter.instruction("xor edx, edx");                                        // apply the arithmetic operation
    emitter.instruction("jmp __rt_ufbi_cleanup_x");                             // clear the brigades, then rethrow

    emitter.label("__rt_ufbi_psfs_x");
    // -- observe the PSFS return code (rax): 0=ERR_FATAL, 1=FEED_ME, 2=PASS_ON --
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // save PSFS code (reuse bucket slot, now free)
    abi::emit_symbol_address(emitter, "r10", "_user_filter_last_psfs");
    emitter.instruction("mov QWORD PTR [r10], rax");                            // publish it: the pair this returns cannot carry it

    // -- publish whatever the method left in `&$consumed` --
    // See the AArch64 arm: the scratch holds either a raw integer or a boxed Mixed cell,
    // and a boxed one has to be released here or it leaks once per dispatch.
    emitter.instruction("mov r10, QWORD PTR [rbp - 144]");                      // move the value
    emitter.instruction("mov QWORD PTR [rbp - 128], r10");                      // keep it for the release below
    abi::emit_symbol_address(emitter, "r9", "_heap_buf");
    emitter.instruction("cmp r10, r9");                                         // heap start is the buffer's ADDRESS
    emitter.instruction("jb __rt_ufbi_consumed_publish_x");                     // small integers are raw
    abi::emit_symbol_address(emitter, "r9", "_heap_off");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // move the value
    abi::emit_symbol_address(emitter, "r11", "_heap_buf");
    emitter.instruction("add r9, r11");                                         // heap end = base + bump extent
    emitter.instruction("cmp r10, r9");                                         // compare against the expected value
    emitter.instruction("jae __rt_ufbi_consumed_publish_x");                    // outside the heap: raw
    emitter.instruction("mov rax, r10");                                        // resolve any reference wrapper
    abi::emit_call_label(emitter, "__rt_mixed_deref_reference");   // tag 11 is a reference cell, not a concrete box
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // the integer payload
    emitter.label("__rt_ufbi_consumed_publish_x");
    abi::emit_symbol_address(emitter, "r9", "_user_filter_last_consumed");
    emitter.instruction("mov QWORD PTR [r9], r10");                             // publish it beside the PSFS code
    emitter.instruction("mov QWORD PTR [rbp - 144], 0");                        // move the value
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // bounds-checks and skips raw integers
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // restore the PSFS code for the branches below

    emitter.instruction("test rax, rax");                                       // ERR_FATAL?
    emitter.instruction("jz __rt_ufbi_fatal_x");                                // -> empty result (error signal)
    emitter.instruction("cmp rax, 1");                                          // FEED_ME?
    emitter.instruction("je __rt_ufbi_feed_me_x");                              // -> passthrough (return input unchanged)

    // -- PASS_ON: walk out_brigade._buckets, concatenate data --

    // See the AArch64 arm: input buckets the filter never took are php's "Unprocessed" warning,
    // and the write answers zero bytes.
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the input brigade object
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_input_clear_x");                          // no brigade: nothing left behind
    emitter.instruction("mov rdi, rax");                                        // move the value
    abi::emit_symbol_address(emitter, "rsi", "_brigade_buckets_key");
    emitter.instruction("mov rdx, 8");                                          // move the value
    abi::emit_call_label(emitter, "__rt_stdclass_get");                         // rax = owned Mixed cell
    emitter.instruction("mov QWORD PTR [rbp - 128], rax");                      // remember the cell for release
    emitter.instruction("mov r9, QWORD PTR [rax]");                             // tag
    emitter.instruction("cmp r9, 4");                                           // indexed array?
    emitter.instruction("jne __rt_ufbi_input_release_x");                       // not an array: nothing to count
    emitter.instruction("mov r9, QWORD PTR [rax + 8]");                         // array payload
    emitter.instruction("test r9, r9");                                         // test the flag or mask
    emitter.instruction("jz __rt_ufbi_input_release_x");                        // null payload: empty
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // logical length
    emitter.instruction("test r9, r9");                                         // test the flag or mask
    emitter.instruction("jz __rt_ufbi_input_release_x");                        // every bucket was consumed
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // the getter cell
    emitter.instruction("mov QWORD PTR [rbp - 128], 0");                        // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::emit_symbol_address(emitter, "rdi", "_diag_unprocessed_filter_prefix");
    emitter.instruction("mov esi, 9");                                          // "Warning: "
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::emit_symbol_address(emitter, "r9", "_io_fail_fn_ptr");
    emitter.instruction("mov rdi, QWORD PTR [r9]");                             // the builtin the program called
    abi::emit_symbol_address(emitter, "r9", "_io_fail_fn_len");
    emitter.instruction("mov rsi, QWORD PTR [r9]");                             // move the value
    emitter.instruction("test rsi, rsi");                                       // test the flag or mask
    emitter.instruction("jnz __rt_ufbi_unprocessed_named_x");                   // branch to __rt_ufbi_unprocessed_named_x
    abi::emit_symbol_address(emitter, "rdi", "_write_fn_name_fwrite");
    emitter.instruction("mov esi, 6");                                          // "fwrite"
    emitter.label("__rt_ufbi_unprocessed_named_x");
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::emit_symbol_address(emitter, "rdi", "_diag_unprocessed_filter_suffix");
    emitter.instruction("mov esi, 58");                                         // "(): Unprocessed ... brigade\n"
    abi::emit_call_label(emitter, "__rt_diag_warning");
    abi::emit_symbol_address(emitter, "r9", "_user_filter_last_consumed");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // php answers zero bytes consumed
    abi::emit_symbol_address(emitter, "rax", "_stream_filter_buf");             // the pair a write consumes
    emitter.instruction("xor edx, edx");                                        // an empty result
    emitter.instruction("jmp __rt_ufbi_cleanup_x");                             // release the brigades and return it
    emitter.label("__rt_ufbi_input_release_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // the getter cell
    emitter.instruction("mov QWORD PTR [rbp - 128], 0");                        // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label("__rt_ufbi_input_clear_x");

    // -- Walk out_brigade._buckets, concatenate data --
    // See the AArch64 arm: a grown staging block from an earlier dispatch is the base, so the
    // growth call's static-prefix migration never runs against the wrong buffer.
    abi::emit_load_symbol_to_reg(emitter, "rax", "_stream_filter_out_ptr", 0);
    emitter.instruction("test rax, rax");                                       // did an earlier dispatch grow the block?
    emitter.instruction("jnz __rt_ufbi_base_ready_x");                          // reuse the grown block
    abi::emit_symbol_address(emitter, "rax", "_stream_filter_buf");            // otherwise the static fast path
    emitter.label("__rt_ufbi_base_ready_x");
    emitter.instruction("mov QWORD PTR [rbp - 160], rax");                      // the staging base this dispatch starts on
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stream_filter_out_cap", 0);
    emitter.instruction("test r10, r10");                                       // does the selected base publish a capacity?
    emitter.instruction("jnz __rt_ufbi_cap_ready_x");                           // a grown block carries its capacity
    emitter.instruction("mov r10, 65536");                                      // the static block's capacity
    emitter.label("__rt_ufbi_cap_ready_x");
    emitter.instruction("mov QWORD PTR [rbp - 152], r10");                      // staging capacity before the first growth
    emitter.instruction("mov QWORD PTR [rbp - 128], 0");                        // no owned getter cell pending yet
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // prepare SysV call argument
    abi::emit_symbol_address(emitter, "rsi", "_brigade_buckets_key");
    emitter.instruction("mov rdx, 8");                                          // prepare SysV call argument
    abi::emit_call_label(emitter, "__rt_stdclass_get");
    emitter.instruction("mov QWORD PTR [rbp - 128], rax");                      // remember the owned cell for release
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_ufbi_empty_x");                                // branch when the checked value is zero or equal
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // move runtime value between registers
    emitter.instruction("cmp r10, 4");                                          // compare runtime values for the next branch
    emitter.instruction("jne __rt_ufbi_empty_x");                               // branch when the checked value is nonzero or different
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // array
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // keep the array while the getter cell is released
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // rax is the getter cell
    emitter.instruction("mov QWORD PTR [rbp - 128], 0");                        // no pending cell remains
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // restore the array pointer
    emit_branch_if_null_container(emitter, "r10", "r11", "__rt_ufbi_empty_x");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // length
    emitter.instruction("test r11, r11");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_ufbi_empty_x");                                // branch when the checked value is zero or equal

    // Use r12 = array base, r13 = length, r14 = bucket index, r15 = write cursor.
    emitter.instruction("mov QWORD PTR [rbp - 96], r12");                       // save callee-saved regs
    emitter.instruction("mov QWORD PTR [rbp - 104], r13");                      // store runtime value
    emitter.instruction("mov QWORD PTR [rbp - 112], r14");                      // store runtime value
    emitter.instruction("mov QWORD PTR [rbp - 120], r15");                      // store runtime value
    emitter.instruction("lea r12, [r10 + 24]");                                 // first payload slot
    emitter.instruction("mov r13, r11");                                        // length
    emitter.instruction("xor r14, r14");                                        // bucket index
    emitter.instruction("xor r15, r15");                                        // write cursor

    emitter.label("__rt_ufbi_walk_loop_x");
    emitter.instruction("cmp r14, r13");                                        // compare runtime values for the next branch
    emitter.instruction("jge __rt_ufbi_walk_done_x");                           // branch when comparison is at least target
    emitter.instruction("mov rdi, QWORD PTR [r12 + r14 * 8]");                  // Mixed(bucket)
    emitter.instruction("test rdi, rdi");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_ufbi_walk_next_x");                            // branch when the checked value is zero or equal
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // move runtime value between registers
    emitter.instruction("cmp r10, 6");                                          // tag = obj?
    emitter.instruction("jne __rt_ufbi_walk_next_x");                           // branch when the checked value is nonzero or different
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // bucket obj
    emit_branch_if_null_container(emitter, "rdi", "r10", "__rt_ufbi_walk_next_x");
    abi::emit_symbol_address(emitter, "rsi", "_brigade_data_key");
    emitter.instruction("mov rdx, 4");                                          // prepare SysV call argument
    abi::emit_call_label(emitter, "__rt_stdclass_get");
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_ufbi_walk_next_x");                            // branch when the checked value is zero or equal
    emitter.instruction("mov QWORD PTR [rbp - 128], rax");                      // this `data` getter cell is retained and owned here
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // move runtime value between registers
    emitter.instruction("cmp r10, 1");                                          // string?
    emitter.instruction("jne __rt_ufbi_walk_release_x");                        // release the cell; this bucket has no string to copy
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // str ptr
    emitter.instruction("mov r11, QWORD PTR [rax + 16]");                       // str len
    emitter.instruction("mov r8, QWORD PTR [rbp - 160]");                       // the staging base (static block or grown heap block)

    emitter.instruction("xor r9, r9");                                          // clear register value
    emitter.label("__rt_ufbi_copy_byte_x");
    emitter.instruction("cmp r9, r11");                                         // compare runtime values for the next branch
    emitter.instruction("jge __rt_ufbi_copy_done_x");                           // branch when comparison is at least target
    // See the AArch64 arm: grow the staging block instead of overrunning the static 64 KiB one.
    emitter.instruction("mov rax, QWORD PTR [rbp - 152]");                      // current staging capacity
    emitter.instruction("cmp r15, rax");                                        // would this byte overflow it?
    emitter.instruction("jb __rt_ufbi_copy_room_x");                            // still room: store it
    emitter.instruction("mov QWORD PTR [rbp - 168], r9");                       // keep the copy index
    emitter.instruction("mov QWORD PTR [rbp - 176], r10");                      // keep the source string
    emitter.instruction("mov QWORD PTR [rbp - 184], r11");                      // keep its length
    emitter.instruction("mov rax, r15");                                        // one more byte than the bytes already written
    emitter.instruction("add rax, 1");                                          // compute the address or sum
    emitter.instruction("mov rsi, r15");                                        // migrate the prefix already staged
    abi::emit_call_label(emitter, "__rt_stream_filter_out_reserve");
    emitter.instruction("mov QWORD PTR [rbp - 160], rax");                      // the base may have moved to the heap
    emitter.instruction("mov r9, QWORD PTR [rbp - 168]");                       // the copy index again
    emitter.instruction("mov r10, QWORD PTR [rbp - 176]");                      // the source string again
    emitter.instruction("mov r11, QWORD PTR [rbp - 184]");                      // its length again
    abi::emit_symbol_address(emitter, "rax", "_stream_filter_out_cap");
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // the capacity the growth settled on
    emitter.instruction("mov QWORD PTR [rbp - 152], rax");                      // move the value
    emitter.label("__rt_ufbi_copy_room_x");
    emitter.instruction("mov r8, QWORD PTR [rbp - 160]");                       // the staging base for this byte
    emitter.instruction("movzx eax, BYTE PTR [r10 + r9]");                      // load runtime value
    emitter.instruction("mov BYTE PTR [r8 + r15], al");                         // store runtime value
    emitter.instruction("inc r15");                                             // advance runtime pointer or counter
    emitter.instruction("inc r9");                                              // advance runtime pointer or counter
    emitter.instruction("jmp __rt_ufbi_copy_byte_x");                           // continue at target label
    emitter.label("__rt_ufbi_copy_done_x");
    // See the AArch64 arm: `__rt_stdclass_get` retains the cell, so each bucket's `data`
    // property would leak its string and cell without this release.
    emitter.label("__rt_ufbi_walk_release_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // the retained data cell
    emitter.instruction("mov QWORD PTR [rbp - 128], 0");                        // no pending cell remains
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // drop this dispatch's own reference

    emitter.label("__rt_ufbi_walk_next_x");
    emitter.instruction("inc r14");                                             // advance runtime pointer or counter
    emitter.instruction("jmp __rt_ufbi_walk_loop_x");                           // continue at target label

    emitter.label("__rt_ufbi_walk_done_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 160]");                      // the staging base this dispatch filled
    emitter.instruction("mov rdx, r15");                                        // result len
    emitter.instruction("jmp __rt_ufbi_cleanup_x");                             // release the brigades before returning

    // -- PSFS_ERR_FATAL: return empty (the stream layer treats this as a filter error) --
    emitter.label("__rt_ufbi_fatal_x");
    abi::emit_symbol_address(emitter, "rax", "_stream_filter_buf");             // load runtime data address
    emitter.instruction("xor edx, edx");                                        // empty result signals a fatal filter error
    emitter.instruction("jmp __rt_ufbi_cleanup_x");                             // release the brigades before returning

    // -- PSFS_FEED_ME: the filter kept the input and produced nothing yet --
    // See the AArch64 counterpart: handing the original input back leaked unfiltered bytes to
    // the caller. `__rt_fread`'s buffered wrapper is what fetches more input and dispatches again.
    emitter.label("__rt_ufbi_feed_me_x");
    abi::emit_symbol_address(emitter, "rax", "_stream_filter_buf");             // a readable pointer for a zero-length result
    emitter.instruction("xor edx, edx");                                        // the filter has produced nothing to pass on
    emitter.instruction("jmp __rt_ufbi_cleanup_x");                             // release the brigades before returning

    emitter.label("__rt_ufbi_empty_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // a getter cell that was not released
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_empty_ready_x");                          // branch to __rt_ufbi_empty_ready_x
    emitter.instruction("mov QWORD PTR [rbp - 128], 0");                        // move the value
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label("__rt_ufbi_empty_ready_x");
    abi::emit_symbol_address(emitter, "rax", "_stream_filter_buf");             // load runtime data address
    emitter.instruction("xor edx, edx");                                        // clear register value
    emitter.instruction("jmp __rt_ufbi_cleanup_x");                             // release the brigades before returning

    emitter.label("__rt_ufbi_cleanup_x");
    emitter.instruction("push rax");                                            // keep the result pointer across the releases
    emitter.instruction("push rdx");                                            // and the result length
    // See the AArch64 arm: release each brigade's `_buckets` cell before dropping the object.
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // the input brigade, if any
    emitter.instruction("test rdi, rdi");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_clear_in_done_x");                        // branch to __rt_ufbi_clear_in_done_x
    emitter.instruction("mov rax, 8");                                          // tag = 8 (null)
    emitter.instruction("xor edi, edi");                                        // apply the arithmetic operation
    emitter.instruction("xor esi, esi");                                        // apply the arithmetic operation
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov rcx, rax");                                        // the null cell `stdclass_set` takes
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // move the value
    abi::emit_symbol_address(emitter, "rsi", "_brigade_buckets_key");
    emitter.instruction("mov rdx, 8");                                          // move the value
    abi::emit_call_label(emitter, "__rt_stdclass_set");
    emitter.label("__rt_ufbi_clear_in_done_x");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // the output brigade, if any
    emitter.instruction("test rdi, rdi");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_clear_out_done_x");                       // branch to __rt_ufbi_clear_out_done_x
    emitter.instruction("mov rax, 8");                                          // tag = 8 (null)
    emitter.instruction("xor edi, edi");                                        // apply the arithmetic operation
    emitter.instruction("xor esi, esi");                                        // apply the arithmetic operation
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    emitter.instruction("mov rcx, rax");                                        // move the value
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // move the value
    abi::emit_symbol_address(emitter, "rsi", "_brigade_buckets_key");
    emitter.instruction("mov rdx, 8");                                          // move the value
    abi::emit_call_label(emitter, "__rt_stdclass_set");
    emitter.label("__rt_ufbi_clear_out_done_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // the input brigade owns its bucket graph
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_clean_in_done_x");                        // branch to __rt_ufbi_clean_in_done_x
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_ufbi_clean_in_done_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // the output brigade owns the appended buckets
    emitter.instruction("test rax, rax");                                       // test the flag or mask
    emitter.instruction("jz __rt_ufbi_clean_out_done_x");                       // branch to __rt_ufbi_clean_out_done_x
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_ufbi_clean_out_done_x");
    emitter.instruction("pop rdx");                                             // restore the result pair
    emitter.instruction("pop rax");                                             // restore the register from the stack
    emitter.instruction("mov r10, QWORD PTR [rbp - 136]");                      // did filter() throw?
    emitter.instruction("test r10, r10");                                       // test the flag or mask
    emitter.instruction("jnz __rt_ufbi_rethrow_x");                             // propagate the preserved throwable after cleanup
    emitter.instruction("mov r12, QWORD PTR [rbp - 96]");                       // restore callee-saved registers
    emitter.instruction("mov r13, QWORD PTR [rbp - 104]");                      // move the value
    emitter.instruction("mov r14, QWORD PTR [rbp - 112]");                      // move the value
    emitter.instruction("mov r15, QWORD PTR [rbp - 120]");                      // move the value
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to caller
    emitter.label("__rt_ufbi_rethrow_x");
    abi::emit_call_label(emitter, "__rt_rethrow_current");                     // rethrow never returns
}
