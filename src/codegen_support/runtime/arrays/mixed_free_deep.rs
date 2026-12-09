//! Purpose:
//! Emits the `__rt_mixed_free_deep`, `__rt_mixed_free_deep_done` runtime helper assembly for mixed free deep.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Deep free helpers recursively release owned child storage and must match the heap kind/tag layout exactly.
//! - Tag 9 (resource) dispatches to a kind-specific destructor stored in the high payload word:
//!   kind 0 = generic/unknown (no destructor), kind 1 = native stream fd (close),
//!   kind 2 = HashContext (elephc_crypto_free), kind 3 = popen pipe (__rt_pclose,
//!   closes the FILE* and reaps the child), kind 4 = opendir stream (__rt_closedir),
//!   kind 6 = CurlHandle (__rt_curl_easy_free, which runs curl_easy_cleanup through the
//!   elephc_curl bridge), kind 7 = CurlMultiHandle (__rt_curl_multi_free), kind 8 =
//!   CurlShareHandle/CurlSharePersistentHandle (__rt_curl_share_free — a documented no-op
//!   for the persistent case, see `crates/elephc-curl/src/share.rs`), kind 15 = a
//!   `proc_open()` process (`elephc_proc_release` through the `_elephc_proc_release_fn`
//!   slot, which only a proc-using program publishes, so the shared runtime never names
//!   the bridge). Kind 6 is what makes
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
//! - Each fd-backed kind skips handles >= 0x40000000: synthetic wrapper handles and
//!   the -1 sentinel written into the low payload word by an explicit close (see #4)
//!   so an already-released descriptor is never closed twice.
//! - The kind 3 and kind 4 arms are PAY-FOR-USE. Each is emitted only when the lowered
//!   program calls the one builtin that can produce that kind, which
//!   `RuntimeFnId::resource_cleanup_kind` names. They were the sole reference to
//!   `__rt_pclose` and `__rt_closedir`, so every binary imported `pclose`, `closedir`,
//!   `globfree` and `close` to release handles it had no way to open. Kinds 1 and 2 are
//!   NOT gated: kind 1 closes with a raw syscall on AArch64 and imports nothing, and
//!   kind 2 is stamped by the runtime helper `__rt_hash_init` rather than by a lowering,
//!   so no EIR call names it.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::callable_invoker_args::{
    ARRAY_GLOBAL_REF_CELL_TAG, ARRAY_LOCAL_REF_CELL_TAG,
};
use crate::codegen_support::RuntimeFeatures;
use crate::codegen_support::runtime::PROCESS_RESOURCE_KIND;

/// mixed_free_deep: free a mixed cell and release its owned child payload.
/// Input: x0 = mixed cell pointer
/// Output: none
pub fn emit_mixed_free_deep(emitter: &mut Emitter, features: RuntimeFeatures) {
    if emitter.target.arch == Arch::X86_64 {
        emit_mixed_free_deep_linux_x86_64(emitter, features);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: mixed_free_deep ---");
    emitter.label_global("__rt_mixed_free_deep");

    emitter.instruction("cbz x0, __rt_mixed_free_deep_done");                   // skip null mixed cells immediately

    crate::codegen_support::abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("str x0, [sp, #0]");                                    // save the mixed pointer across child release
    super::deep_cleanup::begin(emitter);

    emitter.instruction("ldr x9, [x0]");                                        // load the boxed runtime value_tag

    emitter.instruction("cmp x9, #1");                                          // is the boxed payload a string?

    emitter.instruction("b.eq __rt_mixed_free_deep_string");                    // strings release through heap_free_safe

    emitter.instruction("cmp x9, #4");                                          // does the boxed payload hold a heap-backed child?

    emitter.instruction("b.lo __rt_mixed_free_deep_box");                       // scalars/bools/floats/null need no nested release

    emitter.instruction("cmp x9, #7");                                          // do boxed heap-backed tags stay within the supported range?

    emitter.instruction("b.eq __rt_mixed_free_deep_value_any");                 // boxed mixed cells release through the uniform dispatcher

    emitter.instruction("cmp x9, #10");                                         // does the boxed payload hold a callable descriptor?

    emitter.instruction("b.eq __rt_mixed_free_deep_callable");                  // callable descriptors release through the descriptor helper

    emitter.instruction("cmp x9, #11");                                         // does the boxed payload hold a managed reference cell?

    emitter.instruction("b.eq __rt_mixed_free_deep_ref_marker");                // a marker owns its cell unless it borrows it

    emitter.instruction("cmp x9, #9");                                          // does the boxed payload hold a resource handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource");                  // resources release through their kind-specific destructor

    emitter.instruction(&format!("cmp x9, #{}", ARRAY_GLOBAL_REF_CELL_TAG));    // does this marker own a shared request-global ref-cell?

    emitter.instruction("b.eq __rt_mixed_free_deep_global_ref_cell");           // release the marker's cell ownership share

    emitter.instruction(&format!("cmp x9, #{}", ARRAY_LOCAL_REF_CELL_TAG));     // does this marker own a promoted local ref-cell?

    emitter.instruction("b.eq __rt_mixed_free_deep_local_ref_cell");            // release the marker's local-cell ownership share

    emitter.instruction("cmp x9, #7");                                          // restore the heap-backed upper-bound comparison for array/hash/object tags

    emitter.instruction("b.hi __rt_mixed_free_deep_box");                       // unknown tags are ignored by mixed deep-free

    emitter.label("__rt_mixed_free_deep_ref_marker");
    emitter.instruction("ldr x9, [x0, #-8]");                                   // load the box's heap-kind word
    emitter.instruction(&format!("tbnz x9, #{}, __rt_mixed_free_deep_box", crate::codegen_support::callable_invoker_args::INVOKER_BORROWED_REF_MARKER_BIT)); // a borrowed address has no share to release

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

    emitter.instruction("ldr x9, [x0, #16]");                                   // load the resource kind from the high payload word

    emitter.instruction("sub x10, x9, #11");                                    // identify the four object-backed PostgreSQL resource subtypes
    emitter.instruction("cmp x10, #3");                                         // unsigned range check rejects earlier native subtypes
    emitter.instruction("b.hi __rt_mixed_free_deep_resource_native");           // continue with stream, hash and curl cleanup
    emitter.instruction("ldr x10, [x0, #8]");                                   // closed cells already released the object reference
    emitter.instruction("tbnz x10, #63, __rt_mixed_free_deep_box");             // preserve the retired resource id without a second release
    emitter.instruction("b __rt_mixed_free_deep_value_any");                    // release the live backing object exactly once
    emitter.label("__rt_mixed_free_deep_resource_native");
    emitter.instruction("cbz x9, __rt_mixed_free_deep_box");                    // kind 0 = generic/unknown resource, no destructor

    emitter.instruction("cmp x9, #1");                                          // is the resource a native stream fd?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_stream");           // native streams need a close() syscall

    emitter.instruction("cmp x9, #2");                                          // is the resource a HashContext handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_hash");             // HashContext needs crypto_free

    if features.popen_resource {
        emitter.instruction("cmp x9, #3");                                      // is the resource a popen pipe?

        emitter.instruction("b.eq __rt_mixed_free_deep_resource_popen");        // popen pipes close + reap the child via __rt_pclose
    }

    if features.directory_resource {
        emitter.instruction("cmp x9, #4");                                      // is the resource an opendir directory stream?

        emitter.instruction("b.eq __rt_mixed_free_deep_resource_dir");          // directory streams release their DIR* via __rt_closedir
    }

    if features.stream_context_resource {
        emitter.instruction("cmp x9, #10");                                     // is the resource a user stream context?

        emitter.instruction("b.eq __rt_mixed_free_deep_resource_context");      // a context owns a heap record freed by __rt_stream_context_free
    }

    emitter.instruction("cmp x9, #6");                                        // is the resource a libcurl easy handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_curl");             // CurlHandle needs curl_easy_cleanup via the elephc_curl bridge

    emitter.instruction("cmp x9, #7");                                          // is the resource a libcurl multi handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_curl_multi");       // CurlMultiHandle needs curl_multi_cleanup via the elephc_curl bridge

    emitter.instruction("cmp x9, #8");                                          // is the resource a libcurl share handle?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_curl_share");       // CurlShareHandle needs curl_share_cleanup via the elephc_curl bridge (a no-op if persistent)

    // -- kind 15: a proc_open() process resource --
    emitter.instruction(&format!("cmp x9, #{PROCESS_RESOURCE_KIND}"));          // is the resource a proc_open() process?

    emitter.instruction("b.eq __rt_mixed_free_deep_resource_proc");             // processes are reaped through the published elephc_proc slot

    emitter.instruction("b __rt_mixed_free_deep_box");                          // unknown resource kind, free the box without destructor


    emitter.label("__rt_mixed_free_deep_resource_stream");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the native fd from the low payload word

    emitter.instruction("cmp x0, #2");                                          // standard-stream aliases borrow fd 0, 1, and 2

    emitter.instruction("b.ls __rt_mixed_free_deep_box");                       // release the resource box without closing process stdio
    emitter.instruction("cmp x0, #0");                                          // explicit close leaves a negative identity sentinel
    emitter.instruction("b.lt __rt_mixed_free_deep_box");                       // never dispatch an already closed stream to the application closer
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x9", crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_SLOT, 0);
    emitter.instruction("cbnz x9, __rt_mixed_free_deep_resource_stream_managed"); // application streams retire every descriptor side-table owner

    emitter.instruction("mov x9, #0x40000000");                                 // load the synthetic/sentinel handle threshold into a scratch register

    emitter.instruction("cmp x0, x9");                                          // skip synthetic handles and the -1 sentinel left by an explicit close

    emitter.instruction("b.hs __rt_mixed_free_deep_box");                       // skip close for synthetic/already-closed handles

    crate::codegen_support::fd_tables::emit_fd_slot_address(emitter, crate::codegen_support::fd_tables::FdTable::PhpWrapperFds, "x0", "x9", "x10");
    emitter.instruction("strb wzr, [x9]");                                      // the next stream on this fd number must not inherit the php:// marker
    // -- forget a php://memory / php://temp origin before the fd number can be reused --
    crate::codegen_support::fd_tables::emit_fd_slot_address(emitter, crate::codegen_support::fd_tables::FdTable::StreamOrigin, "x0", "x9", "x10");
    emitter.instruction("strb wzr, [x9]");                                      // clear the php:// origin stamp for this descriptor
    emitter.syscall(6);                                                         // close(fd) — AArch64 macOS x16=6/svc #0x80, Linux remapped to x8=57/svc #0
    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed box after closing the native fd

    emitter.label("__rt_mixed_free_deep_resource_stream_managed");
    super::deep_cleanup::invoke(emitter, "__rt_web_close_stream", "x0");
    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the resource cell before propagating a close-hook exception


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

        emitter.instruction("bl __rt_pclose");                                  // pclose the pipe FILE* and reap the child process

        emitter.instruction("b __rt_mixed_free_deep_box");                      // free the mixed box after releasing the pipe
    }


    if features.directory_resource {
        emitter.label("__rt_mixed_free_deep_resource_dir");
        emitter.instruction("ldr x0, [x0, #8]");                                // load the directory fd from the low payload word

        emitter.instruction("mov x9, #0x40000000");                             // load the synthetic/sentinel handle threshold into a scratch register

        emitter.instruction("cmp x0, x9");                                      // skip synthetic and the -1 sentinel left by an explicit closedir

        emitter.instruction("b.hs __rt_mixed_free_deep_box");                   // skip release for synthetic/already-closed directory handles

        emitter.instruction("bl __rt_closedir");                                // closedir the DIR* recorded for this directory descriptor

        emitter.instruction("b __rt_mixed_free_deep_box");                      // free the mixed box after releasing the directory
    }


    if features.stream_context_resource {
        emitter.label("__rt_mixed_free_deep_resource_context");
        emitter.instruction("ldr x0, [x0, #8]");                                // load the context record address from the low payload word

        super::deep_cleanup::invoke(emitter, "__rt_stream_context_free", "x0");

        emitter.instruction("b __rt_mixed_free_deep_box");                      // free the mixed box after releasing the record
    }


    emitter.label("__rt_mixed_free_deep_global_ref_cell");
    emitter.instruction("ldr x0, [x0, #8]");                                  // load the shared global ref-cell pointer from the marker
    emitter.instruction("bl __rt_global_ref_cell_decref");                      // release the marker's ownership share
    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the marker Mixed box itself


    emitter.label("__rt_mixed_free_deep_local_ref_cell");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the promoted local ref-cell pointer from the marker
    emitter.instruction("bl __rt_ref_cell_release_claim");                      // release the marker share and claim typed destruction if it was final
    emitter.instruction("cbz x0, __rt_mixed_free_deep_box");                    // another owner keeps the raw local cell and payload alive
    emitter.instruction("str x0, [sp, #8]");                                    // preserve the final-owner cell pointer across payload destruction
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the marker carrying the source runtime tag
    emitter.instruction("ldr x9, [x9, #16]");                                   // load the raw local cell's source runtime tag
    emitter.instruction("cmp x9, #1");                                          // does the raw local cell own a string payload?
    emitter.instruction("b.eq __rt_mixed_free_deep_local_ref_string");          // strings release their owned character storage
    emitter.instruction("cmp x9, #10");                                         // does the raw local cell own a callable descriptor?
    emitter.instruction("b.eq __rt_mixed_free_deep_local_ref_callable");        // callable descriptors use their dedicated release helper
    emitter.instruction("cmp x9, #4");                                          // do only heap-backed PHP payloads need nested decref?
    emitter.instruction("b.lo __rt_mixed_free_deep_local_ref_cell_free");       // scalars own no nested heap allocation
    emitter.instruction("cmp x9, #7");                                          // arrays, hashes, objects, and Mixed are the refcounted tag range
    emitter.instruction("b.hi __rt_mixed_free_deep_local_ref_cell_free");       // resources and internal scalar-like tags own no nested heap payload
    emitter.instruction("ldr x0, [x0]");                                        // load the raw cell's refcounted child pointer
    emitter.instruction("bl __rt_decref_any");                                  // release the final raw-cell ownership share of that child
    emitter.instruction("b __rt_mixed_free_deep_local_ref_cell_free");          // continue with the raw cell allocation itself
    emitter.label("__rt_mixed_free_deep_local_ref_string");
    emitter.instruction("ldr x0, [x0]");                                        // load the raw cell's owned string pointer
    emitter.instruction("bl __rt_heap_free_safe");                              // release the final string payload owner
    emitter.instruction("b __rt_mixed_free_deep_local_ref_cell_free");          // continue with the raw cell allocation itself
    emitter.label("__rt_mixed_free_deep_local_ref_callable");
    emitter.instruction("ldr x0, [x0]");                                        // load the raw cell's callable descriptor pointer
    emitter.instruction("bl __rt_callable_descriptor_release");                 // release the final callable descriptor owner
    emitter.label("__rt_mixed_free_deep_local_ref_cell_free");
    emitter.instruction("ldr x0, [sp, #8]");                                    // restore the final-owner raw cell pointer
    emitter.instruction("bl __rt_heap_free");                                   // free the raw local reference-cell allocation
    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the marker Mixed box itself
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


    // -- kind 15: release a proc_open() process dropped without proc_close() --
    emitter.label("__rt_mixed_free_deep_resource_proc");
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the bridge process id (>= 1 << 40) from the low payload word

    emitter.instruction("tbnz x0, #63, __rt_mixed_free_deep_box");              // proc_close() leaves a negative closed sentinel: nothing left to release
    // -- call the bridge release entry the proc_open() lowering published --
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "x9", crate::codegen_support::runtime::data::PROC_RELEASE_SLOT, 0); // load the published elephc_proc_release entry
    emitter.instruction("cbz x9, __rt_mixed_free_deep_box");                    // no proc_open() call published the bridge release entry

    emitter.instruction("blr x9");                                              // release the pipes and reap the child without blocking

    emitter.instruction("b __rt_mixed_free_deep_box");                          // free the mixed box after releasing the process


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
fn emit_mixed_free_deep_linux_x86_64(emitter: &mut Emitter, features: RuntimeFeatures) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_free_deep ---");
    emitter.label_global("__rt_mixed_free_deep");

    emitter.instruction("test rax, rax");                                       // skip null mixed cells immediately because they do not own heap storage

    emitter.instruction("jz __rt_mixed_free_deep_done");                        // null mixed values need no release work

    crate::codegen_support::abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the mixed pointer across any nested child release helper call
    super::deep_cleanup::begin(emitter);

    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the boxed runtime value tag to decide whether the child owns heap storage

    emitter.instruction("cmp r10, 1");                                          // detect string payloads that need their owned string storage released explicitly

    emitter.instruction("je __rt_mixed_free_deep_string");                      // string payloads release through heap_free_safe before the mixed box storage itself is freed

    emitter.instruction("cmp r10, 4");                                          // does the mixed cell point at a heap-backed child such as array/hash/object/mixed?

    emitter.instruction("jl __rt_mixed_free_deep_box");                         // scalar, bool, float, and null payloads can skip directly to freeing the mixed box storage itself

    emitter.instruction("cmp r10, 7");                                          // do the heap-backed child tags stay within the supported runtime range?

    emitter.instruction("je __rt_mixed_free_deep_value_any");                   // boxed mixed cells release through the uniform dispatcher

    emitter.instruction("cmp r10, 10");                                         // does the boxed payload hold a callable descriptor?

    emitter.instruction("je __rt_mixed_free_deep_callable");                    // callable descriptors release through the descriptor helper

    emitter.instruction("cmp r10, 11");                                         // does the boxed payload hold a managed reference cell?

    emitter.instruction("je __rt_mixed_free_deep_ref_marker");                  // a marker owns its cell unless it borrows it

    emitter.instruction("cmp r10, 9");                                          // does the boxed payload hold a resource handle?

    emitter.instruction("je __rt_mixed_free_deep_resource");                    // resources release through their kind-specific destructor

    emitter.instruction(&format!("cmp r10, {}", ARRAY_GLOBAL_REF_CELL_TAG));    // does this marker own a shared request-global ref-cell?

    emitter.instruction("je __rt_mixed_free_deep_global_ref_cell");             // release the marker's cell ownership share

    emitter.instruction(&format!("cmp r10, {}", ARRAY_LOCAL_REF_CELL_TAG));     // does this marker own a promoted local ref-cell?

    emitter.instruction("je __rt_mixed_free_deep_local_ref_cell");              // release the marker's local-cell ownership share

    emitter.instruction("cmp r10, 7");                                          // restore the heap-backed upper-bound comparison for array/hash/object tags

    emitter.instruction("jg __rt_mixed_free_deep_box");                         // unknown tags are ignored by the current x86_64 mixed deep-free helper

    emitter.label("__rt_mixed_free_deep_ref_marker");
    emitter.instruction(&format!("test DWORD PTR [rax - 8], {}", 1u32 << crate::codegen_support::callable_invoker_args::INVOKER_BORROWED_REF_MARKER_BIT)); // does this marker borrow its address?
    emitter.instruction("jnz __rt_mixed_free_deep_box");                        // a borrowed address has no share to release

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

    emitter.instruction("mov r9, QWORD PTR [rax + 16]");                        // load the resource kind from the high payload word

    emitter.instruction("lea r10, [r9 - 11]");                                  // translate the four PostgreSQL resource subtypes
    emitter.instruction("cmp r10, 3");                                          // unsigned range check rejects earlier native subtypes
    emitter.instruction("ja __rt_mixed_free_deep_resource_native");             // continue with ordinary native handles
    emitter.instruction("cmp QWORD PTR [rax + 8], 0");                          // explicit release stores a negative resource id
    emitter.instruction("jl __rt_mixed_free_deep_box");                         // skip an already-released backing object
    emitter.instruction("jmp __rt_mixed_free_deep_value_any");                  // release the live object reference
    emitter.label("__rt_mixed_free_deep_resource_native");
    emitter.instruction("test r9, r9");                                         // kind 0 = generic/unknown resource?

    emitter.instruction("jz __rt_mixed_free_deep_box");                         // no destructor for generic resources

    emitter.instruction("cmp r9, 1");                                           // is the resource a native stream fd?

    emitter.instruction("je __rt_mixed_free_deep_resource_stream");             // native streams need close()

    emitter.instruction("cmp r9, 2");                                           // is the resource a HashContext handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_hash");               // HashContext needs crypto_free

    if features.popen_resource {
        emitter.instruction("cmp r9, 3");                                       // is the resource a popen pipe?

        emitter.instruction("je __rt_mixed_free_deep_resource_popen");          // popen pipes close + reap the child via __rt_pclose
    }

    if features.directory_resource {
        emitter.instruction("cmp r9, 4");                                       // is the resource an opendir directory stream?

        emitter.instruction("je __rt_mixed_free_deep_resource_dir");            // directory streams release their DIR* via __rt_closedir
    }

    if features.stream_context_resource {
        emitter.instruction("cmp r9, 10");                                      // is the resource a user stream context?

        emitter.instruction("je __rt_mixed_free_deep_resource_context");        // a context owns a heap record freed by __rt_stream_context_free
    }

    emitter.instruction("cmp r9, 6");                                         // is the resource a libcurl easy handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_curl");               // CurlHandle needs curl_easy_cleanup via the elephc_curl bridge

    emitter.instruction("cmp r9, 7");                                           // is the resource a libcurl multi handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_curl_multi");         // CurlMultiHandle needs curl_multi_cleanup via the elephc_curl bridge

    emitter.instruction("cmp r9, 8");                                           // is the resource a libcurl share handle?

    emitter.instruction("je __rt_mixed_free_deep_resource_curl_share");         // CurlShareHandle needs curl_share_cleanup via the elephc_curl bridge (a no-op if persistent)

    // -- kind 15: a proc_open() process resource --
    emitter.instruction(&format!("cmp r9, {PROCESS_RESOURCE_KIND}"));           // is the resource a proc_open() process?

    emitter.instruction("je __rt_mixed_free_deep_resource_proc");               // processes are reaped through the published elephc_proc slot

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // unknown resource kind, free the box without destructor


    emitter.label("__rt_mixed_free_deep_resource_stream");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the native fd from the low payload word into the close argument

    emitter.instruction("cmp rdi, 2");                                          // standard-stream aliases borrow fd 0, 1, and 2

    emitter.instruction("jbe __rt_mixed_free_deep_box");                        // release the resource box without closing process stdio
    emitter.instruction("test rdi, rdi");                                       // explicit close preserves identity in a negative payload
    emitter.instruction("js __rt_mixed_free_deep_box");                         // closed aliases must not enter the application close callback
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "r9", crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_SLOT, 0);
    emitter.instruction("test r9, r9");                                         // legacy binaries leave the optional callback slot empty
    emitter.instruction("jnz __rt_mixed_free_deep_resource_stream_managed");    // retain full stream teardown only in application lifecycle

    emitter.instruction("cmp rdi, 0x40000000");                                 // synthetic/sentinel handle threshold (-1 marks an explicit close)

    emitter.instruction("jae __rt_mixed_free_deep_box");                        // skip synthetic/already-closed handles

    crate::codegen_support::fd_tables::emit_fd_slot_address(emitter, crate::codegen_support::fd_tables::FdTable::PhpWrapperFds, "rdi", "r9", "r10");
    emitter.instruction("mov BYTE PTR [r9], 0");                                // the next stream on this fd number must not inherit the php:// marker
    // -- forget a php://memory / php://temp origin before the fd number can be reused --
    crate::codegen_support::fd_tables::emit_fd_slot_address(emitter, crate::codegen_support::fd_tables::FdTable::StreamOrigin, "rdi", "r9", "r10");
    emitter.instruction("mov BYTE PTR [r9], 0");                                // clear the php:// origin stamp for this descriptor
    emitter.instruction("call close");                                          // close(fd) via the C library on x86_64 Linux

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after closing the native fd

    emitter.label("__rt_mixed_free_deep_resource_stream_managed");
    super::deep_cleanup::invoke(emitter, "__rt_web_close_stream", "rdi");
    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // retire the cell even when a PHP close hook has thrown


    emitter.label("__rt_mixed_free_deep_resource_hash");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the HashContext handle from the low payload word

    emitter.instruction("call __rt_hash_ctx_free");                             // free a HashContext through the indirect crypto slot

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after releasing the context


    if features.popen_resource {
        emitter.label("__rt_mixed_free_deep_resource_popen");
        emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                    // load the pipe fd from the low payload word

        emitter.instruction("cmp rdi, 0x40000000");                             // sentinel(-1)/synthetic handle threshold

        emitter.instruction("jae __rt_mixed_free_deep_box");                    // skip release for already-closed pipe handles

        emitter.instruction("call __rt_pclose");                                // pclose the pipe FILE* and reap the child process

        emitter.instruction("jmp __rt_mixed_free_deep_box");                    // free the mixed box after releasing the pipe
    }


    if features.directory_resource {
        emitter.label("__rt_mixed_free_deep_resource_dir");
        emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                    // load the directory fd from the low payload word

        emitter.instruction("cmp rdi, 0x40000000");                             // sentinel(-1)/synthetic handle threshold

        emitter.instruction("jae __rt_mixed_free_deep_box");                    // skip release for synthetic/already-closed directory handles

        emitter.instruction("call __rt_closedir");                              // closedir the DIR* recorded for this directory descriptor

        emitter.instruction("jmp __rt_mixed_free_deep_box");                    // free the mixed box after releasing the directory
    }

    if features.stream_context_resource {
        emitter.label("__rt_mixed_free_deep_resource_context");
        emitter.instruction("mov rax, QWORD PTR [rax + 8]");                    // load the context record address from the low payload word

        super::deep_cleanup::invoke(emitter, "__rt_stream_context_free", "rax");

        emitter.instruction("jmp __rt_mixed_free_deep_box");                    // free the mixed box after releasing the record
    }


    emitter.label("__rt_mixed_free_deep_global_ref_cell");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                      // load the shared global ref-cell pointer from the marker
    emitter.instruction("call __rt_global_ref_cell_decref");                    // release the marker's ownership share
    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the marker Mixed box itself


    emitter.label("__rt_mixed_free_deep_local_ref_cell");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the promoted local ref-cell pointer from the marker
    emitter.instruction("call __rt_ref_cell_release_claim");                    // release the marker share and claim typed destruction if it was final
    emitter.instruction("test rax, rax");                                       // did another owner keep the raw local cell alive?
    emitter.instruction("jz __rt_mixed_free_deep_box");                         // skip typed destruction unless this marker was the final owner
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // preserve the final-owner cell pointer across payload destruction
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the marker carrying the source runtime tag
    emitter.instruction("mov r10, QWORD PTR [r10 + 16]");                       // load the raw local cell's source runtime tag
    emitter.instruction("cmp r10, 1");                                          // does the raw local cell own a string payload?
    emitter.instruction("je __rt_mixed_free_deep_local_ref_string");            // strings release their owned character storage
    emitter.instruction("cmp r10, 10");                                         // does the raw local cell own a callable descriptor?
    emitter.instruction("je __rt_mixed_free_deep_local_ref_callable");          // callable descriptors use their dedicated release helper
    emitter.instruction("cmp r10, 4");                                          // do only heap-backed PHP payloads need nested decref?
    emitter.instruction("jl __rt_mixed_free_deep_local_ref_cell_free");         // scalars own no nested heap allocation
    emitter.instruction("cmp r10, 7");                                          // arrays, hashes, objects, and Mixed are the refcounted tag range
    emitter.instruction("jg __rt_mixed_free_deep_local_ref_cell_free");         // resources and internal scalar-like tags own no nested heap payload
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // load the raw cell's refcounted child pointer
    emitter.instruction("call __rt_decref_any");                                // release the final raw-cell ownership share of that child
    emitter.instruction("jmp __rt_mixed_free_deep_local_ref_cell_free");        // continue with the raw cell allocation itself
    emitter.label("__rt_mixed_free_deep_local_ref_string");
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // load the raw cell's owned string pointer
    emitter.instruction("call __rt_heap_free_safe");                            // release the final string payload owner
    emitter.instruction("jmp __rt_mixed_free_deep_local_ref_cell_free");        // continue with the raw cell allocation itself
    emitter.label("__rt_mixed_free_deep_local_ref_callable");
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // load the raw cell's callable descriptor pointer
    emitter.instruction("call __rt_callable_descriptor_release");               // release the final callable descriptor owner
    emitter.label("__rt_mixed_free_deep_local_ref_cell_free");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // restore the final-owner raw cell pointer
    emitter.instruction("call __rt_heap_free");                                 // free the raw local reference-cell allocation
    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the marker Mixed box itself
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


    // -- kind 15: release a proc_open() process dropped without proc_close() --
    emitter.label("__rt_mixed_free_deep_resource_proc");
    emitter.instruction("mov rdi, QWORD PTR [rax + 8]");                        // load the bridge process id (>= 1 << 40) from the low payload word

    emitter.instruction("test rdi, rdi");                                       // proc_close() leaves a negative closed sentinel

    emitter.instruction("js __rt_mixed_free_deep_box");                         // an already closed process has nothing left to release
    // -- call the bridge release entry the proc_open() lowering published --
    crate::codegen_support::abi::emit_load_symbol_to_reg(emitter, "r9", crate::codegen_support::runtime::data::PROC_RELEASE_SLOT, 0); // load the published elephc_proc_release entry
    emitter.instruction("test r9, r9");                                         // did a proc_open() call publish the bridge release entry?

    emitter.instruction("jz __rt_mixed_free_deep_box");                         // no published entry: nothing to release

    emitter.instruction("call r9");                                             // release the pipes and reap the child without blocking

    emitter.instruction("jmp __rt_mixed_free_deep_box");                        // free the mixed box after releasing the process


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

#[cfg(test)]
mod tests {
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::{Arch, Platform, Target};
    use crate::ir::ResourceCleanupKind;

    use super::*;

    /// One target's ladder shapes: the dispatch test and the branch taken by each gated arm.
    struct LadderShapes {
        platform: Platform,
        arch: Arch,
        compare: &'static str,
        popen_branch: &'static str,
        dir_branch: &'static str,
    }

    const LADDERS: &[LadderShapes] = &[
        LadderShapes {
            platform: Platform::MacOS,
            arch: Arch::AArch64,
            compare: "cmp x9, #",
            popen_branch: "b.eq __rt_mixed_free_deep_resource_popen\n",
            dir_branch: "b.eq __rt_mixed_free_deep_resource_dir\n",
        },
        LadderShapes {
            platform: Platform::Linux,
            arch: Arch::X86_64,
            compare: "cmp r9, ",
            popen_branch: "je __rt_mixed_free_deep_resource_popen\n",
            dir_branch: "je __rt_mixed_free_deep_resource_dir\n",
        },
    ];

    /// Only a reference marker consults the borrow bit, and a borrowed one skips the release.
    #[test]
    fn only_a_reference_marker_consults_the_borrow_bit() {
        for shapes in LADDERS {
            let asm = emit_for(shapes, RuntimeFeatures::none());
            let (tag, take, skip) = match shapes.arch {
                Arch::AArch64 => (
                    "cmp x9, #11\n",
                    "b.eq __rt_mixed_free_deep_ref_marker\n",
                    "tbnz x9, #8, __rt_mixed_free_deep_box\n",
                ),
                Arch::X86_64 => (
                    "cmp r10, 11\n",
                    "je __rt_mixed_free_deep_ref_marker\n",
                    "jnz __rt_mixed_free_deep_box\n",
                ),
            };
            assert_eq!(asm.matches(take).count(), 1, "tag 7 owns its child unconditionally");
            let after_tag = asm.split_once(tag).expect("the marker tag is tested").1;
            assert!(after_tag.trim_start().starts_with(take), "{after_tag}");
            assert!(asm.contains(skip), "{asm}");
        }
    }

    /// Emits the helper for one target and feature set.
    fn emit_for(shapes: &LadderShapes, features: RuntimeFeatures) -> String {
        let mut emitter = Emitter::new(Target::new(shapes.platform, shapes.arch));
        emit_mixed_free_deep(&mut emitter, features);
        emitter.output()
    }

    /// Returns a feature set with only the named resource kinds enabled.
    fn only(popen: bool, directory: bool) -> RuntimeFeatures {
        RuntimeFeatures {
            popen_resource: popen,
            directory_resource: directory,
            ..RuntimeFeatures::none()
        }
    }

    /// The two kind-specific destructor arms appear only for a program whose EIR can produce
    /// that kind, and each one follows its OWN bit.
    ///
    /// Both directions are checked, because an "is it absent" assertion alone passes just as
    /// well against an emitter that has stopped emitting anything at all. The two bits are then
    /// checked independently: they are separate producers, and a gate written as one shared
    /// condition would still satisfy a both-on/both-off test.
    #[test]
    fn the_kind_specific_destructor_arms_follow_their_producers() {
        for shapes in LADDERS {
            let arch = shapes.arch;

            let wide = emit_for(shapes, RuntimeFeatures::all());
            assert!(wide.contains(shapes.popen_branch), "{arch:?}: popen arm must be emitted");
            assert!(wide.contains(shapes.dir_branch), "{arch:?}: directory arm must be emitted");
            assert!(
                wide.contains("__rt_pclose"),
                "{arch:?}: the popen arm is the only runtime reference to the pclose helper"
            );
            assert!(
                wide.contains("__rt_closedir"),
                "{arch:?}: the directory arm is the only runtime reference to the closedir helper"
            );

            let narrow = emit_for(shapes, RuntimeFeatures::none());
            assert!(!narrow.contains(shapes.popen_branch), "{arch:?}: popen arm must be gone");
            assert!(!narrow.contains(shapes.dir_branch), "{arch:?}: directory arm must be gone");
            assert!(
                !narrow.contains("__rt_pclose"),
                "{arch:?}: nothing may still reach the pclose helper, or pclose stays imported"
            );
            assert!(
                !narrow.contains("__rt_closedir"),
                "{arch:?}: nothing may still reach the closedir helper, or closedir, globfree \
                 and close stay imported"
            );

            let popen_only = emit_for(shapes, only(true, false));
            assert!(
                popen_only.contains(shapes.popen_branch) && !popen_only.contains(shapes.dir_branch),
                "{arch:?}: the popen bit must select the popen arm alone"
            );

            let dir_only = emit_for(shapes, only(false, true));
            assert!(
                dir_only.contains(shapes.dir_branch) && !dir_only.contains(shapes.popen_branch),
                "{arch:?}: the directory bit must select the directory arm alone"
            );
        }
    }

    /// The kinds with no producing builtin are NOT gated and must survive the narrowest build.
    ///
    /// Kind 1 closes with a raw syscall on AArch64 and imports nothing, and kind 2 is stamped by
    /// the runtime helper `__rt_hash_init` rather than by a lowering, so no EIR call names it and
    /// no feature bit could honestly carry it. Gating either by mistake would leak a descriptor or
    /// a hash context in exactly the programs that never mention a directory or a pipe.
    #[test]
    fn the_ungated_kinds_survive_the_narrowest_build() {
        for shapes in LADDERS {
            let arch = shapes.arch;
            let narrow = emit_for(shapes, RuntimeFeatures::none());
            assert!(
                narrow.contains("__rt_mixed_free_deep_resource_stream:\n"),
                "{arch:?}: the kind 1 stream arm is not gated"
            );
            assert!(
                narrow.contains("__rt_hash_ctx_free"),
                "{arch:?}: the kind 2 hash-context arm is not gated"
            );
            assert!(
                narrow.contains("__rt_mixed_free_deep_box:\n"),
                "{arch:?}: the generic box-free path must survive the gating"
            );
        }
    }

    /// Stream cleanup preserves fd 0, 1, and 2 aliases on every supported architecture.
    #[test]
    fn stream_cleanup_preserves_standard_stream_aliases() {
        for shapes in LADDERS {
            let arch = shapes.arch;
            let narrow = emit_for(shapes, RuntimeFeatures::none());
            match arch {
                Arch::AArch64 => {
                    assert!(narrow.contains("cmp x0, #2"), "{arch:?}");
                    assert!(
                        narrow.contains("b.ls __rt_mixed_free_deep_box"),
                        "{arch:?}"
                    );
                }
                Arch::X86_64 => {
                    assert!(narrow.contains("cmp rdi, 2"), "{arch:?}");
                    assert!(
                        narrow.contains("jbe __rt_mixed_free_deep_box"),
                        "{arch:?}"
                    );
                }
            }
        }
    }

    /// The ladder tests the SAME number the lowering stamps.
    ///
    /// `RuntimeFnId::resource_cleanup_kind` is the one authority: the lowering stamps `stamp()`
    /// into the Mixed high payload word, and `lowered_runtime_features` turns that same answer
    /// into the bit gating the arm here. Nothing else ties this emitter's literal to it, so
    /// renumbering a kind on one side only is caught here rather than by a resource that quietly
    /// stops being released.
    #[test]
    fn each_arm_matches_the_kind_its_producer_stamps() {
        for shapes in LADDERS {
            let arch = shapes.arch;
            let wide = emit_for(shapes, RuntimeFeatures::all());
            for (kind, branch) in [
                (ResourceCleanupKind::PopenPipe, shapes.popen_branch),
                (ResourceCleanupKind::Directory, shapes.dir_branch),
            ] {
                let dispatch = format!("{}{}\n    {}", shapes.compare, kind.stamp(), branch);
                assert!(
                    wide.contains(&dispatch),
                    "{arch:?}: {kind:?} must dispatch on the kind its producer stamps ({}), \
                     not on some other number:\n{wide}",
                    kind.stamp()
                );
            }
        }
    }
}
