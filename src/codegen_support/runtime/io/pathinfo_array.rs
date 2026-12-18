//! Purpose:
//! Emits the `__rt_str_persist`, `__rt_pathinfo_array` runtime helper assembly for pathinfo array.
//! Keeps PHP filesystem/resource behavior, libc calls, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - I/O helpers bridge PHP strings, resources, descriptors, and libc calls while returning runtime arrays or pointer/length strings.

use crate::codegen_support::{emit::Emitter, platform::Arch};
use elephc_memoir::values::hash_payload;

/// pathinfo (no-flag form): build an associative array with the path components.
/// Input:  x1/x2 = path
/// Output: x0 = pointer to a freshly allocated hash table containing
///         "dirname" (except for empty paths), "basename", "extension" (only
///         when the basename contains a dot), and "filename".
///
/// Insertion order matches PHP: dirname → basename → extension (if present) → filename.
/// String values are persisted into owned heap storage via `__rt_str_persist`
/// before being inserted, so the hash remains valid after the path argument
/// is dropped.
pub fn emit_pathinfo_array(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_pathinfo_array_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.raw("    .p2align 2");                                              // ensure 4-byte alignment after preceding runtime literals
    emitter.comment("--- runtime: pathinfo (no-flag, array form) ---");
    emitter.label_global("__rt_pathinfo_array");

    // Frame layout (80 bytes, 16-byte aligned):
    //   sp+ 0  : path_ptr
    //   sp+ 8  : path_len
    //   sp+16  : hash_ptr (saved across hash_set calls)
    //   sp+24  : value_ptr (component string after persist)
    //   sp+32  : value_len
    //   sp+40  : (padding)
    //   sp+48  : (padding)
    //   sp+56  : (padding)
    //   sp+64  : x29
    //   sp+72  : x30
    emitter.instruction("sub sp, sp, #80");                                     // allocate the pathinfo-array frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish new frame pointer

    // -- save the input path --
    emitter.instruction("str x1, [sp, #0]");                                    // preserve path pointer across helper calls
    emitter.instruction("str x2, [sp, #8]");                                    // preserve path length across helper calls

    // -- create the hash table (capacity 16, value_tag = 1 = Str) --
    emitter.instruction("mov x0, #16");                                         // initial capacity
    elephc_memoir::emit_load_value_tag(emitter, "x1", elephc_memoir::ValueTag::STRING);                                          // value type = Str
    emitter.instruction("bl __rt_hash_new");                                    // allocate empty hash; x0 = hash pointer
    emitter.instruction("str x0, [sp, #16]");                                   // save the hash pointer

    // -- insert "dirname" (flag = 1) --
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the original path length before deciding whether dirname exists
    emitter.instruction("cbz x9, __rt_pathinfo_array_skip_dirname");            // pathinfo("") omits the dirname key
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload path pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload path length
    emitter.instruction("mov x3, #1");                                          // PATHINFO_DIRNAME
    emitter.instruction("bl __rt_pathinfo_str");                                // x1/x2 = dirname slice
    hash_payload::emit_insert_string_result(emitter, 16, 24, "_pathinfo_key_dirname", 7);

    emitter.label("__rt_pathinfo_array_skip_dirname");

    // -- insert "basename" (flag = 2) --
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload path pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload path length
    emitter.instruction("mov x3, #2");                                          // PATHINFO_BASENAME
    emitter.instruction("bl __rt_pathinfo_str");                                // x1/x2 = basename slice
    hash_payload::emit_insert_string_result(emitter, 16, 24, "_pathinfo_key_basename", 8);

    // -- insert "extension" (flag = 4) only when non-empty --
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload path pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload path length
    emitter.instruction("mov x3, #4");                                          // PATHINFO_EXTENSION
    emitter.instruction("bl __rt_pathinfo_str");                                // x1/x2 = extension slice (or 0/0 when absent)
    emitter.instruction("cbz x1, __rt_pathinfo_array_skip_ext");                // no dot in basename → skip the extension key
    hash_payload::emit_insert_string_result(emitter, 16, 24, "_pathinfo_key_extension", 9);

    emitter.label("__rt_pathinfo_array_skip_ext");

    // -- insert "filename" (flag = 8) --
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload path pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload path length
    emitter.instruction("mov x3, #8");                                          // PATHINFO_FILENAME
    emitter.instruction("bl __rt_pathinfo_str");                                // x1/x2 = filename slice
    hash_payload::emit_insert_string_result(emitter, 16, 24, "_pathinfo_key_filename", 8);

    // -- return the completed hash --
    emitter.instruction("ldr x0, [sp, #16]");                                   // load final hash pointer into the result register
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // deallocate the pathinfo-array frame
    emitter.instruction("ret");                                                 // return hash pointer in x0
}

/// x86_64 Linux variant of `emit_pathinfo_array`.
///
/// ABI: `rax` = path pointer, `rdx` = path length → `rax` = hash pointer.
///
/// Frame layout (rbp-relative, 64 bytes):
///   `[rbp - 8]`  : path_ptr
///   `[rbp - 16]` : path_len
///   `[rbp - 24]` : hash_ptr
///   `[rbp - 32]` : value_ptr (persisted component pointer)
///   `[rbp - 40]` : value_len (persisted component length)
///
/// Mirrors the ARM64 pathinfo_array logic but uses System V AMD64 ABI registers:
/// dirname (flag=1) → basename (flag=2) → extension (flag=4, only when non-empty) → filename (flag=8).
/// String values are persisted via `__rt_str_persist` before hash insertion.
fn emit_pathinfo_array_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: pathinfo (no-flag, array form) ---");
    emitter.label_global("__rt_pathinfo_array");

    emitter.instruction("push rbp");                                            // preserve caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 64");                                         // reserve aligned spill slots for the path/hash/component fields

    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save path pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save path length

    emitter.instruction("mov rdi, 16");                                         // initial capacity
    elephc_memoir::emit_load_value_tag(emitter, "rsi", elephc_memoir::ValueTag::STRING);                                          // value type = Str
    emitter.instruction("call __rt_hash_new");                                  // allocate empty hash; rax = hash pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save hash pointer

    // -- "dirname" (flag = 1) --
    emitter.instruction("mov r8, QWORD PTR [rbp - 16]");                        // reload the original path length before deciding whether dirname exists
    emitter.instruction("test r8, r8");                                         // is the original path empty?
    emitter.instruction("jz __rt_pathinfo_array_skip_dirname_x86");             // pathinfo("") omits the dirname key
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload path pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload path length
    emitter.instruction("mov rdi, 1");                                          // PATHINFO_DIRNAME
    emitter.instruction("call __rt_pathinfo_str");                              // rax/rdx = dirname slice
    hash_payload::emit_insert_string_result(emitter, 24, 32, "_pathinfo_key_dirname", 7);

    emitter.label("__rt_pathinfo_array_skip_dirname_x86");

    // -- "basename" (flag = 2) --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload path pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload path length
    emitter.instruction("mov rdi, 2");                                          // PATHINFO_BASENAME
    emitter.instruction("call __rt_pathinfo_str");                              // rax/rdx = basename slice
    hash_payload::emit_insert_string_result(emitter, 24, 32, "_pathinfo_key_basename", 8);

    // -- "extension" (flag = 4), only when non-empty --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload path pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload path length
    emitter.instruction("mov rdi, 4");                                          // PATHINFO_EXTENSION
    emitter.instruction("call __rt_pathinfo_str");                              // rax/rdx = extension slice (or 0/0)
    emitter.instruction("test rax, rax");                                       // no dot in basename?
    emitter.instruction("jz __rt_pathinfo_array_skip_ext_x86");                 // → skip the extension key
    hash_payload::emit_insert_string_result(emitter, 24, 32, "_pathinfo_key_extension", 9);

    emitter.label("__rt_pathinfo_array_skip_ext_x86");

    // -- "filename" (flag = 8) --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload path pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload path length
    emitter.instruction("mov rdi, 8");                                          // PATHINFO_FILENAME
    emitter.instruction("call __rt_pathinfo_str");                              // rax/rdx = filename slice
    hash_payload::emit_insert_string_result(emitter, 24, 32, "_pathinfo_key_filename", 8);

    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return final hash pointer
    emitter.instruction("add rsp, 64");                                         // release the spill frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return hash pointer in rax
}
