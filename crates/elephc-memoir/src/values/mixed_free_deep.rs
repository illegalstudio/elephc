//! Purpose:
//! Emits the `__rt_mixed_free_deep`, `__rt_mixed_free_deep_done` runtime helper assembly for mixed free deep.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `elephc::codegen_support::runtime::emitters::emit_runtime()` via `elephc::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Deep free helpers recursively release owned child storage and must match the heap kind/tag layout exactly.
//! - Tag 9 (resource) dispatches to a kind-specific destructor stored in the high payload word:
//!   kind 0 = generic/unknown (no destructor), kind 1 = native stream fd (close),
//!   kind 2 = HashContext (elephc_crypto_free), kind 3 = popen pipe (__rt_pclose,
//!   closes the FILE* and reaps the child), kind 4 = opendir stream (__rt_closedir),
//!   kind 6 = CurlHandle (__rt_curl_easy_free, which runs curl_easy_cleanup through the
//!   elephc_curl bridge), kind 7 = CurlMultiHandle (__rt_curl_multi_free), kind 8 =
//!   CurlShareHandle/CurlSharePersistentHandle (__rt_curl_share_free - a documented no-op
//!   for the persistent case, see `crates/elephc-curl/src/share.rs`). Kind 6 is what makes
//!   a `CurlHandle` OBJECT's ordinary teardown close its transfer: the object holds the
//!   cell in a property, property release reaches here, and this ladder is the only free
//!   path for the native handle.
//! - KIND 5 IS RESERVED AND MUST NEVER GAIN AN ARM HERE. It is the eval-owned inert
//!   hash-context handle boxed by `__elephc_eval_value_hash_context`, and its low
//!   payload word is NOT a pointer: it is a key into
//!   `elephc_magician::stream_resources::EvalStreamResources` offset by
//!   `EVAL_RESOURCE_PAYLOAD_BASE` (`1 << 62`). The real `elephc_crypto` handle behind
//!   it is owned by `EvalHashContext` and released by its `Drop`, so freeing anything
//!   from here would be a double free of the context and a wild free of the key. Kind 5
//!   deliberately falls off the end of the ladder into `__rt_mixed_free_deep_box`.
//!   A future resource kind must therefore take 7 or higher (6 is CurlHandle).
//! - Native descriptors and bounded userspace wrapper slots use separate close paths.
//!   Explicit close leaves a negative sentinel so the final release cannot close twice.
//! - The kind 3 and kind 4 arms are PAY-FOR-USE. Each is emitted only when the lowered
//!   program calls the one builtin that can produce that kind, which
//!   `RuntimeFnId::resource_cleanup_kind` names. They were the sole reference to
//!   `__rt_pclose` and `__rt_closedir`, so every binary imported `pclose`, `closedir`,
//!   `globfree` and `close` to release handles it had no way to open. Kinds 1 and 2 are
//!   NOT gated: kind 1 closes with a raw syscall on AArch64 and imports nothing, and
//!   kind 2 is stamped by the runtime helper `__rt_hash_init` rather than by a lowering,
//!   so no EIR call names it.

use crate::{abi, Arch, Emitter, ResourceKind, ValueFeatures, ValueTag, SCALAR_VALUE_TAGS};

const STREAM_WRAPPER: &str = "__rt_mixed_free_deep_resource_stream_wrapper";
const DIRECTORY_WRAPPER: &str = "__rt_mixed_free_deep_resource_directory_wrapper";
const FREE_BOX: &str = "__rt_mixed_free_deep_box";
const RELEASE_PROCESS: &str = "__rt_mixed_free_deep_resource_proc";

/// Holds the optional native process closer published by proc resource boxing.
pub const PROC_RELEASE: crate::data::StaticStorage = crate::data::StaticStorage {
    symbol: "_elephc_proc_release_fn",
    bytes: 8,
};

/// Frees a box with no child storage without setting up a deep cleanup frame.
fn emit_release_childless_box(emitter: &mut impl Emitter) {
    let child = "__rt_mixed_free_deep_with_child";
    let free = "__rt_mixed_free_deep_childless";
    let (tag, equal, lower_or_equal, not_equal) = match emitter.arch() {
        Arch::AArch64 => ("x9", "b.eq", "b.ls", "b.ne"),
        Arch::X86_64 => ("r10", "je", "jbe", "jne"),
    };
    abi::emit_load_from_address(emitter, tag, abi::int_result_reg(emitter), 0);
    crate::emit_compare_value_tag(emitter, tag, ValueTag::STRING);
    emitter.instruction(&format!("{equal} {child}"));                           // keep retirement of persistent string storage
    crate::emit_compare_value_tag(emitter, tag, SCALAR_VALUE_TAGS.last());
    emitter.instruction(&format!("{lower_or_equal} {free}"));                   // numeric and boolean cells own only the box
    crate::emit_compare_value_tag(emitter, tag, ValueTag::NULL);
    emitter.instruction(&format!("{not_equal} {child}"));                       // keep deep retirement for other or unknown tags
    emitter.label(free);
    abi::emit_jump(emitter, "__rt_heap_free");
    emitter.label(child);
}

/// Releases an open process through the published bridge entry before reclaiming its box.
fn emit_release_process(emitter: &mut impl Emitter) {
    emitter.label(RELEASE_PROCESS);
    let payload = abi::int_arg_reg_name(emitter, 0);
    let cell = abi::int_result_reg(emitter);
    crate::layout::emit_load_mixed_low(emitter, payload, cell);
    let entry = match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("tbnz {payload}, #63, {FREE_BOX}"));   // skip the closed resource sentinel
            "x9"
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {payload}, {payload}"));         // test whether proc_close already retired the handle
            emitter.instruction(&format!("js {FREE_BOX}"));                     // skip the closed resource sentinel
            "r9"
        }
    };
    abi::emit_load_symbol_to_reg(emitter, entry, PROC_RELEASE.symbol, 0);
    abi::emit_branch_if_zero_wide(emitter, entry, FREE_BOX);
    abi::emit_call_reg(emitter, entry);
    abi::emit_jump(emitter, FREE_BOX);
}

/// Closes a final-owner descriptor only when it belongs to the userspace wrapper table.
fn emit_release_wrapper(emitter: &mut impl Emitter, label: &str, close: &str) {
    use crate::buffers::stream_tables::{WRAPPER_FD_BASE, WRAPPER_HANDLE_CAPACITY};

    let fd = emitter.int_arg_reg_name(0);
    let limit = i64::from(WRAPPER_FD_BASE) + WRAPPER_HANDLE_CAPACITY as i64;
    let scratch = emitter.secondary_scratch_reg();
    emitter.label(label);
    emitter.emit_load_int_immediate(scratch, limit);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, x10");                                 // reject synthetic handles outside the wrapper table
            emitter.instruction(&format!("b.hs {FREE_BOX}"));                   // leave other resource kinds to their own cleanup
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rdi, r10");                                // reject synthetic handles outside the wrapper table
            emitter.instruction(&format!("jae {FREE_BOX}"));                    // leave other resource kinds to their own cleanup
        }
    }
    super::deep_cleanup::invoke(emitter, close, fd);
    emitter.emit_jump(FREE_BOX);
}

/// mixed_free_deep: free a mixed cell and release its owned child payload.
/// Input: x0 = mixed cell pointer
/// Output: none
pub fn emit_mixed_free_deep(emitter: &mut impl Emitter, features: ValueFeatures) {
    if emitter.arch() == Arch::X86_64 {
        emit_mixed_free_deep_linux_x86_64(emitter, features);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: mixed_free_deep ---");
    emitter.label_global("__rt_mixed_free_deep");

    emitter.instruction("cbz x0, __rt_mixed_free_deep_done");                   // skip null mixed cells immediately
    emit_release_childless_box(emitter);

    crate::abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("str x0, [sp, #0]");                                    // save the mixed pointer across child release
    super::deep_cleanup::begin(emitter);

    emitter.instruction("ldr x9, [x0]");                                        // load the boxed runtime value_tag

    crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::STRING);    // is the boxed payload a string?

    emitter.instruction("b.eq __rt_mixed_free_deep_string");                    // strings release through heap_free_safe

    crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::INDEXED_ARRAY); // does the boxed payload hold a heap-backed child?

    emitter.instruction("b.lo __rt_mixed_free_deep_box");                       // scalars/bools/floats/null need no nested release

    crate::emit_compare_value_tag(emitter, "x9", crate::REFCOUNTED_VALUE_TAGS.last()); // do boxed heap-backed tags stay within the supported range?

    emitter.instruction("b.eq __rt_mixed_free_deep_value_any");                 // boxed mixed cells release through the uniform dispatcher

    crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::CALLABLE);  // does the boxed payload hold a callable descriptor?

    emitter.instruction("b.eq __rt_mixed_free_deep_callable");                  // callable descriptors release through the descriptor helper

    crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::RESOURCE);  // does the boxed payload hold a resource handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource");                  // resources release through their kind-specific destructor

    crate::emit_compare_value_tag(emitter, "x9", crate::REFCOUNTED_VALUE_TAGS.last()); // restore the heap-backed upper-bound comparison for array/hash/object tags

    emitter.instruction("b.hi __rt_mixed_free_deep_box");                       // unknown tags are ignored by mixed deep-free

    emitter.label("__rt_mixed_free_deep_value_any");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed heap child pointer

    super::deep_cleanup::invoke(emitter, "__rt_decref_any", "x0");

    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed cell storage after releasing the child

    emitter.label("__rt_mixed_free_deep_callable");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed callable descriptor pointer

    super::deep_cleanup::invoke(emitter, "__rt_callable_descriptor_release", "x0");

    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed cell storage after releasing the descriptor

    emitter.label("__rt_mixed_free_deep_resource");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the original Mixed cell pointer from the saved slot
    emitter.instruction("bl __rt_resource_inventory_retire");                   // retire this cell identity before its native handle can be reused
    if features.eval_bridge {
        super::eval_resource_retirement::emit_close_owner(emitter);
    }

    emitter.instruction("ldr x9, [x0, #16]");                                   // load the resource kind from the high payload word

    crate::resource_kind::emit_compare_pgsql_object_range(emitter, "x10", "x9");
    emitter.instruction("b.hi __rt_mixed_free_deep_resource_native");           // route ordinary resource kinds to their native destructor
    crate::layout::emit_load_mixed_low(emitter, "x10", "x0");
    emitter.instruction("tbnz x10, #63, __rt_mixed_free_deep_box");             // an explicitly closed handle has already released its object
    emitter.instruction("b __rt_mixed_free_deep_value_any");                    // retire the live backing object reference
    emitter.label("__rt_mixed_free_deep_resource_native");
    crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::GENERIC); // generic resources own no native destructor
    emitter.instruction("b.eq __rt_mixed_free_deep_box");                       // skip native cleanup for a generic resource

    crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::STREAM); // is the resource a native stream fd?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_stream");           // native streams need a close() syscall

    crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::HASH_CONTEXT); // is the resource a HashContext handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_hash");             // HashContext needs crypto_free

    if features.popen_resource {
        crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::POPEN); // is the resource a popen pipe?

        emitter.instruction("b.eq __rt_mixed_free_deep_resource_popen");        // popen pipes close + reap the child via __rt_pclose
    }

    if features.directory_resource {
        crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::DIRECTORY); // is the resource an opendir directory stream?

        emitter.instruction("b.eq __rt_mixed_free_deep_resource_dir");          // directory streams release their DIR* via __rt_closedir
    }

    crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::CURL_EASY); // is the resource a libcurl easy handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_curl");             // CurlHandle needs curl_easy_cleanup via the elephc_curl bridge

    crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::CURL_MULTI); // is the resource a libcurl multi handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_curl_multi");       // CurlMultiHandle needs curl_multi_cleanup via the elephc_curl bridge

    crate::emit_compare_resource_kind(emitter, "x9", crate::ResourceKind::CURL_SHARE); // is the resource a libcurl share handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_curl_share");       // CurlShareHandle needs curl_share_cleanup via the elephc_curl bridge (a no-op if persistent)

    if features.process_resource {
        crate::emit_compare_resource_kind(emitter, "x9", ResourceKind::PROCESS); // identify a native process handle
        emitter.instruction(&format!("b.eq {RELEASE_PROCESS}"));                // release the process via the published native entry
    }

    emitter.instruction("b __rt_mixed_free_deep_box");                          // unknown resource kind, free the box without destructor

    emitter.label("__rt_mixed_free_deep_resource_stream");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the native fd from the low payload word

    emitter.instruction("cmp x0, #2");                                          // standard-stream aliases borrow fd 0, 1, and 2

    emitter.instruction("b.ls __rt_mixed_free_deep_box");                       // release the resource box without closing process stdio
    emitter.instruction("cmp x0, #0");                                          // explicit close leaves a negative identity sentinel
    emitter.instruction("b.lt __rt_mixed_free_deep_box");                       // never dispatch an already closed stream to the application closer
    crate::abi::emit_load_symbol_to_reg(emitter, "x9", crate::diagnostics::WEB_STREAM_CLOSE_SLOT, 0);
    emitter.instruction("cbnz x9, __rt_mixed_free_deep_resource_stream_managed"); // application streams retire every descriptor side-table owner

    emitter.instruction("mov x9, #0x40000000");                                 // load the synthetic/sentinel handle threshold into a scratch register

    emitter.instruction("cmp x0, x9");                                          // skip synthetic handles and the -1 sentinel left by an explicit close

    let synthetic_target = if features.user_stream_wrapper { STREAM_WRAPPER } else { FREE_BOX };
    emitter.instruction(&format!("b.hs {synthetic_target}"));                   // dispatch a synthetic descriptor outside libc

    // -- user filters see onClose() when their stream is dropped without fclose(), as in PHP --
    super::deep_cleanup::invoke(emitter, "__rt_user_filter_close_fd", "x0");
    emitter.instruction("str x0, [sp, #8]");                                    // remember whether onClose threw
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the Mixed cell after the close hooks
    emitter.instruction("ldr x0, [x0, #8]");                                    // reload the native fd from the low payload word
    for table in [crate::buffers::fd_tables::FdTable::PhpWrapperFds, crate::buffers::fd_tables::FdTable::StreamOrigin] {
        crate::buffers::fd_tables::emit_clear_fd_byte(emitter, table, "x0", "x9", "x10");
    }
    emitter.instruction("bl __rt_ra_retire_fd");                                // drop read-ahead bytes and filter state before the fd number is recycled
    emitter.instruction("ldr x9, [sp, #8]");                                    // did onClose throw?
    emitter.instruction("cbnz x9, __rt_mixed_free_deep_box");                   // its unwind guard already closed the fd
    emitter.syscall(6);                                                         // close(fd) - AArch64 macOS x16=6/svc #0x80, Linux remapped to x8=57/svc #0
    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed box after closing the native fd

    emitter.label("__rt_mixed_free_deep_resource_stream_managed");
    super::deep_cleanup::invoke(emitter, "__rt_web_close_stream", "x0");
    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the resource cell before propagating a close-hook exception

    if features.user_stream_wrapper {
        emit_release_wrapper(emitter, STREAM_WRAPPER, "__rt_user_wrapper_fclose");
    }

    emitter.label("__rt_mixed_free_deep_resource_hash");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the HashContext handle from the low payload word

    emitter.instruction("bl __rt_hash_ctx_free");                               // free a HashContext through the indirect crypto slot

    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed box after releasing the context

    if features.popen_resource {
        emitter.label("__rt_mixed_free_deep_resource_popen");
        emitter.instruction("ldr x0, [x0, #8]");                                // load the pipe fd from the low payload word

        emitter.instruction("mov x9, #0x40000000");                             // load the synthetic/sentinel handle threshold into a scratch register

        emitter.instruction("cmp x0, x9");                                      // skip the -1 sentinel left by an explicit pclose

        emitter.instruction("b.hs __rt_mixed_free_deep_box");                   // skip release for already-closed pipe handles

        // -- user filters see onClose() when a pipe is dropped without pclose(), as in PHP --
        super::deep_cleanup::invoke(emitter, "__rt_user_filter_close_fd", "x0");
        emitter.instruction("cbnz x0, __rt_mixed_free_deep_box");               // onClose threw: its unwind guard already pclosed the pipe
        emitter.instruction("ldr x0, [sp, #0]");                                // reload the Mixed cell after the close hooks
        emitter.instruction("ldr x0, [x0, #8]");                                // reload the pipe fd from the low payload word
        emitter.instruction("bl __rt_pclose");                                  // pclose the pipe FILE* and reap the child process

        emitter.instruction("b __rt_mixed_free_deep_box");                      // free the mixed box after releasing the pipe
    }

    if features.directory_resource {
        emitter.label("__rt_mixed_free_deep_resource_dir");
        emitter.instruction("ldr x0, [x0, #8]");                                // load the directory fd from the low payload word

        emitter.instruction("mov x9, #0x40000000");                             // load the synthetic/sentinel handle threshold into a scratch register

        emitter.instruction("cmp x0, x9");                                      // skip synthetic and the -1 sentinel left by an explicit closedir

        let synthetic_target = if features.user_stream_wrapper { DIRECTORY_WRAPPER } else { FREE_BOX };
        emitter.instruction(&format!("b.hs {synthetic_target}"));               // dispatch a synthetic directory outside libc

        emitter.instruction("bl __rt_closedir");                                // closedir the DIR* recorded for this directory descriptor

        emitter.instruction("b __rt_mixed_free_deep_box");                      // free the mixed box after releasing the directory
        if features.user_stream_wrapper {
            emit_release_wrapper(emitter, DIRECTORY_WRAPPER, "__rt_user_wrapper_dir_closedir");
        }
    }

    emitter.label("__rt_mixed_free_deep_resource_curl");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the libcurl handle id from the low payload word

    emitter.instruction("bl __rt_curl_easy_free");                              // release the easy handle through the indirect curl slot

    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed box after releasing the handle

    emitter.label("__rt_mixed_free_deep_resource_curl_multi");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the libcurl multi handle id from the low payload word

    emitter.instruction("bl __rt_curl_multi_free");                             // release the multi handle through the indirect curl slot

    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed box after releasing the handle

    emitter.label("__rt_mixed_free_deep_resource_curl_share");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the libcurl share handle id from the low payload word

    emitter.instruction("bl __rt_curl_share_free");                             // release the share handle through the indirect curl slot (no-op if persistent)

    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed box after releasing the handle

    if features.process_resource {
        emit_release_process(emitter);
    }

    emitter.label("__rt_mixed_free_deep_string");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed string pointer

    emitter.instruction("bl __rt_heap_free_safe");                              // release the boxed string payload

    emitter.label("__rt_mixed_free_deep_box");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the mixed pointer after child release

    emitter.instruction("bl __rt_heap_free");                                   // free the mixed cell storage itself

    super::deep_cleanup::finish(emitter, "__rt_mixed_free_deep_return");
    emitter.label("__rt_mixed_free_deep_done");
    emitter.instruction("ret");                                                 // return to caller

}

/// Emits the x86_64 Linux variant of `__rt_mixed_free_deep`.
/// Input: rax = mixed cell pointer
/// Output: none
/// ABI: preserves rbp, uses rax for input/output, calls `__rt_decref_any` and `__rt_heap_free` as needed.
fn emit_mixed_free_deep_linux_x86_64(emitter: &mut impl Emitter, features: ValueFeatures) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_free_deep ---");
    emitter.label_global("__rt_mixed_free_deep");

    emitter.instruction("test rax, rax");                                       // skip null mixed cells immediately because they do not own heap storage

    emitter.instruction("jz __rt_mixed_free_deep_done");                        // null mixed values need no release work
    emit_release_childless_box(emitter);

    crate::abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the mixed pointer across any nested child release helper call
    super::deep_cleanup::begin(emitter);

    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the boxed runtime value tag to decide whether the child owns heap storage

    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::STRING);   // detect string payloads that need their owned string storage released explicitly

    emitter.instruction("je __rt_mixed_free_deep_string");                      // string payloads release through heap_free_safe before the mixed box storage itself is freed

    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::INDEXED_ARRAY); // does the mixed cell point at a heap-backed child such as array/hash/object/mixed?

    emitter.instruction("jl __rt_mixed_free_deep_box");                         // scalar, bool, float, and null payloads can skip directly to freeing the mixed box storage itself

    crate::emit_compare_value_tag(emitter, "r10", crate::REFCOUNTED_VALUE_TAGS.last()); // do the heap-backed child tags stay within the supported runtime range?

    emitter.instruction("je __rt_mixed_free_deep_value_any");                   // boxed mixed cells release through the uniform dispatcher

    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::CALLABLE); // does the boxed payload hold a callable descriptor?

    emitter.instruction("je __rt_mixed_free_deep_callable");                    // callable descriptors release through the descriptor helper

    crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::RESOURCE); // does the boxed payload hold a resource handle?

    emitter.instruction("je __rt_mixed_free_deep_resource");                    // resources release through their kind-specific destructor

    crate::emit_compare_value_tag(emitter, "r10", crate::REFCOUNTED_VALUE_TAGS.last()); // restore the heap-backed upper-bound comparison for array/hash/object tags

    emitter.instruction("jg __rt_mixed_free_deep_box");                         // unknown tags are ignored by the current x86_64 mixed deep-free helper

    emitter.label("__rt_mixed_free_deep_value_any");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed string pointer from the mixed payload before releasing it

    super::deep_cleanup::invoke(emitter, "__rt_decref_any", "rax");

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box storage itself after the boxed heap-backed child has been released

    emitter.label("__rt_mixed_free_deep_callable");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed callable descriptor pointer from the mixed payload

    super::deep_cleanup::invoke(emitter, "__rt_callable_descriptor_release", "rax");

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box storage itself after the descriptor has been released

    emitter.label("__rt_mixed_free_deep_resource");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the original Mixed cell pointer from the saved slot
    emitter.instruction("call __rt_resource_inventory_retire");                 // retire this cell identity before its native handle can be reused
    if features.eval_bridge {
        super::eval_resource_retirement::emit_close_owner(emitter);
    }

    emitter.instruction("mov r9, QWORD PTR [rax + 16]");                        // load the resource kind from the high payload word

    crate::resource_kind::emit_compare_pgsql_object_range(emitter, "r10", "r9");
    emitter.instruction("ja __rt_mixed_free_deep_resource_native");             // route ordinary resource kinds to their native destructor
    emitter.instruction(&format!("cmp QWORD PTR [rax + {}], 0", crate::layout::MIXED_LOW_OFFSET)); // negative ids identify already closed resources
    emitter.instruction("jl __rt_mixed_free_deep_box");                         // explicit close already retired the backing object
    emitter.instruction("jmp __rt_mixed_free_deep_value_any");                  // retire the live backing object reference
    emitter.label("__rt_mixed_free_deep_resource_native");
    crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::GENERIC); // generic resources own no native destructor

    emitter.instruction("je __rt_mixed_free_deep_box");                         // no destructor for generic resources

    crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::STREAM); // is the resource a native stream fd?

    emitter.instruction("je __rt_mixed_free_deep_resource_stream");             // native streams need close()

    crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::HASH_CONTEXT); // is the resource a HashContext handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_hash");               // HashContext needs crypto_free

    if features.popen_resource {
        crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::POPEN); // is the resource a popen pipe?

        emitter.instruction("je __rt_mixed_free_deep_resource_popen");          // popen pipes close + reap the child via __rt_pclose
    }

    if features.directory_resource {
        crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::DIRECTORY); // is the resource an opendir directory stream?

        emitter.instruction("je __rt_mixed_free_deep_resource_dir");            // directory streams release their DIR* via __rt_closedir
    }

    crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::CURL_EASY); // is the resource a libcurl easy handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_curl");               // CurlHandle needs curl_easy_cleanup via the elephc_curl bridge

    crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::CURL_MULTI); // is the resource a libcurl multi handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_curl_multi");         // CurlMultiHandle needs curl_multi_cleanup via the elephc_curl bridge

    crate::emit_compare_resource_kind(emitter, "r9", crate::ResourceKind::CURL_SHARE); // is the resource a libcurl share handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_curl_share");         // CurlShareHandle needs curl_share_cleanup via the elephc_curl bridge (a no-op if persistent)

    if features.process_resource {
        crate::emit_compare_resource_kind(emitter, "r9", ResourceKind::PROCESS); // identify a native process handle
        emitter.instruction(&format!("je {RELEASE_PROCESS}"));                  // release the process via the published native entry
    }

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // unknown resource kind, free the box without destructor

    emitter.label("__rt_mixed_free_deep_resource_stream");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the native fd from the low payload word into the close argument

    emitter.instruction("cmp rdi, 2");                                          // standard-stream aliases borrow fd 0, 1, and 2

    emitter.instruction("jbe __rt_mixed_free_deep_box");                        // release the resource box without closing process stdio
    emitter.instruction("test rdi, rdi");                                       // explicit close preserves identity in a negative payload
    emitter.instruction("js __rt_mixed_free_deep_box");                         // closed aliases must not enter the application close callback
    crate::abi::emit_load_symbol_to_reg(emitter, "r9", crate::diagnostics::WEB_STREAM_CLOSE_SLOT, 0);
    emitter.instruction("test r9, r9");                                         // legacy binaries leave the optional callback slot empty
    emitter.instruction("jnz __rt_mixed_free_deep_resource_stream_managed");    // retain full stream teardown only in application lifecycle

    emitter.instruction("cmp rdi, 0x40000000");                                 // synthetic/sentinel handle threshold (-1 marks an explicit close)

    let synthetic_target = if features.user_stream_wrapper { STREAM_WRAPPER } else { FREE_BOX };
    emitter.instruction(&format!("jae {synthetic_target}"));                    // dispatch a synthetic descriptor outside libc

    // -- user filters see onClose() when their stream is dropped without fclose(), as in PHP --
    super::deep_cleanup::invoke(emitter, "__rt_user_filter_close_fd", "rdi");
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // remember whether onClose threw
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the Mixed cell after the close hooks
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // reload the native fd from the low payload word
    for table in [crate::buffers::fd_tables::FdTable::PhpWrapperFds, crate::buffers::fd_tables::FdTable::StreamOrigin] {
        crate::buffers::fd_tables::emit_clear_fd_byte(emitter, table, "rdi", "r9", "r10");
    }
    emitter.instruction("call __rt_ra_retire_fd");                              // drop read-ahead bytes and filter state before the fd number is recycled
    emitter.instruction("cmp QWORD PTR [rbp - 16], 0");                         // did onClose throw?
    emitter.instruction("jne __rt_mixed_free_deep_box");                        // its unwind guard already closed the fd
    emitter.instruction("mov rdi, rax");                                        // the retire helper returns the fd for close()
    emitter.instruction("call close");                                          // close(fd) via the C library on x86_64 Linux

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after closing the native fd

    emitter.label("__rt_mixed_free_deep_resource_stream_managed");
    super::deep_cleanup::invoke(emitter, "__rt_web_close_stream", "rdi");
    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // retire the cell even when a PHP close hook has thrown

    if features.user_stream_wrapper {
        emit_release_wrapper(emitter, STREAM_WRAPPER, "__rt_user_wrapper_fclose");
    }

    emitter.label("__rt_mixed_free_deep_resource_hash");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the HashContext handle from the low payload word

    emitter.instruction("call __rt_hash_ctx_free");                             // free a HashContext through the indirect crypto slot

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after releasing the context

    if features.popen_resource {
        emitter.label("__rt_mixed_free_deep_resource_popen");
        emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                    // load the pipe fd from the low payload word

        emitter.instruction("cmp rdi, 0x40000000");                             // sentinel(-1)/synthetic handle threshold

        emitter.instruction("jae __rt_mixed_free_deep_box");                    // skip release for already-closed pipe handles

        // -- user filters see onClose() when a pipe is dropped without pclose(), as in PHP --
        super::deep_cleanup::invoke(emitter, "__rt_user_filter_close_fd", "rdi");
        emitter.instruction("test rax, rax");                                   // did onClose throw?
        emitter.instruction("jnz __rt_mixed_free_deep_box");                    // its unwind guard already pclosed the pipe
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the Mixed cell after the close hooks
        emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                    // reload the pipe fd from the low payload word
        emitter.instruction("call __rt_pclose");                                // pclose the pipe FILE* and reap the child process

        emitter.instruction("jmp __rt_mixed_free_deep_box");                    // free the mixed box after releasing the pipe
    }

    if features.directory_resource {
        emitter.label("__rt_mixed_free_deep_resource_dir");
        emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                    // load the directory fd from the low payload word

        emitter.instruction("cmp rdi, 0x40000000");                             // sentinel(-1)/synthetic handle threshold

        let synthetic_target = if features.user_stream_wrapper { DIRECTORY_WRAPPER } else { FREE_BOX };
        emitter.instruction(&format!("jae {synthetic_target}"));                // dispatch a synthetic directory outside libc

        emitter.instruction("call __rt_closedir");                              // closedir the DIR* recorded for this directory descriptor

        emitter.instruction("jmp __rt_mixed_free_deep_box");                    // free the mixed box after releasing the directory
        if features.user_stream_wrapper {
            emit_release_wrapper(emitter, DIRECTORY_WRAPPER, "__rt_user_wrapper_dir_closedir");
        }
    }

    emitter.label("__rt_mixed_free_deep_resource_curl");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the libcurl handle id from the low payload word

    emitter.instruction("call __rt_curl_easy_free");                            // release the easy handle through the indirect curl slot

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after releasing the handle

    emitter.label("__rt_mixed_free_deep_resource_curl_multi");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the libcurl multi handle id from the low payload word

    emitter.instruction("call __rt_curl_multi_free");                           // release the multi handle through the indirect curl slot

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after releasing the handle

    emitter.label("__rt_mixed_free_deep_resource_curl_share");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the libcurl share handle id from the low payload word

    emitter.instruction("call __rt_curl_share_free");                           // release the share handle through the indirect curl slot (no-op if persistent)

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after releasing the handle

    if features.process_resource {
        emit_release_process(emitter);
    }

    emitter.label("__rt_mixed_free_deep_string");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed string pointer from the mixed payload before releasing it

    emitter.instruction("call __rt_heap_free_safe");                            // release the boxed string payload when the mixed cell owns a persisted string

    emitter.label("__rt_mixed_free_deep_box");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the mixed pointer after the optional child release helper call

    emitter.instruction("call __rt_heap_free");                                 // release the mixed box storage itself through the shared x86_64 heap wrapper

    super::deep_cleanup::finish(emitter, "__rt_mixed_free_deep_return");
    emitter.label("__rt_mixed_free_deep_done");
    emitter.instruction("ret");                                                 // return to the caller after releasing the mixed box and its optional string child

}
