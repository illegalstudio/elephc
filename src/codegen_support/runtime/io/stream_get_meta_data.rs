//! Purpose:
//! Emits the `__rt_stream_get_meta_data` runtime helper, which builds the
//! PHP-compatible metadata hash describing an open stream resource.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - Returns a `{string => mixed}` hash in php-src's key order. For ordinary
//!   descriptors `eof` comes from the `_eof_flags` table; `seekable`/`stream_type`
//!   are derived from `lseek`; `blocked`/`mode` from `fcntl(F_GETFL)`;
//!   `wrapper_type` is `"plainfile"` and `uri` the empty string, because elephc
//!   does not track per-resource open paths.
//! - `opendir()` handles (`_dir_handles` / `_glob_handles`) report php-src's
//!   eight-key directory shape (`plainfile`/`dir` or `glob`/`glob`, no `uri`).
//! - `php://memory` / `php://temp` descriptors are recognised through the
//!   `_stream_origin` stamp written by `__rt_fopen_php_url`: wrapper `PHP`,
//!   stream type `MEMORY` / `TEMP`, PHP's normalized `rb` / `w+b` / `a+b` mode,
//!   and the canonical `php://memory` / `php://temp` URI; `TEMP` omits the
//!   `timed_out` / `blocked` / `eof` keys exactly like php-src.

use crate::codegen_support::{emit::Emitter, platform::Arch};
use crate::codegen_support::abi;
use crate::codegen_support::fd_tables::{self, FdTable};

/// stream_get_meta_data: build the metadata hash for a stream descriptor.
/// Input:  AArch64 x0 = descriptor / x86_64 rdi = descriptor
/// Output: pointer to a `{string => mixed}` hash table
pub fn emit_stream_get_meta_data(emitter: &mut Emitter, user_stream_wrapper: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_get_meta_data_linux_x86_64(emitter, user_stream_wrapper);
        return;
    }

    let plat = emitter.platform;
    let nonblock = plat.o_nonblock();

    emitter.blank();
    emitter.comment("--- runtime: stream_get_meta_data ---");
    emitter.label_global("__rt_stream_get_meta_data");

    // Frame (96 bytes): [0]=fd [8]=hash [16]=seekable [24]=blocked [32]=eof
    //                   [40]=mode_ptr [48]=mode_len [56]=stype_ptr [64]=stype_len
    //                   [80]=x29 [88]=x30
    emitter.instruction("sub sp, sp, #96");                                     // allocate the metadata frame
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the stream descriptor
    emitter.instruction("str xzr, [sp, #72]");                                  // short-metadata flag (no wrapper_type/uri) starts clear

    if user_stream_wrapper {
        // -- synthetic user-wrapper descriptors (including zip://) --
        emitter.instruction("mov x9, #0x4000");                                 // high half of USER_WRAPPER_FD_BASE
        emitter.instruction("lsl x9, x9, #16");                                 // form 0x40000000
        emitter.instruction("cmp x0, x9");                                      // is this a synthetic wrapper descriptor?
        emitter.instruction("b.lt __rt_sgmd_regular");                          // real descriptors use the filesystem path
        emitter.instruction("sub x10, x0, x9");                                 // handle slot = fd - base
        emitter.instruction("cmp x10, #256");                                   // is the synthetic slot in range?
        emitter.instruction("b.ge __rt_sgmd_regular");                          // out-of-range descriptors use the regular path
        emitter.instruction("str x10, [sp, #72]");                              // save the handle slot
        abi::emit_symbol_address(emitter, "x9", "_zip_stream_kind");
        emitter.instruction("ldrb w11, [x9, x10]");                             // kind = _zip_stream_kind[slot]
        emitter.instruction("str w11, [sp, #64]");                              // save the wrapper kind
        emitter.instruction("mov x0, #16");                                     // initial capacity
        emitter.instruction("mov x1, #7");                                      // value type = mixed
        emitter.instruction("bl __rt_hash_new");                                // allocate the metadata hash
        emitter.instruction("str x0, [sp, #8]");                                // save the hash pointer
        emit_set_bool_const(emitter, "_meta_key_timed_out", 9, 0);
        emit_set_bool_const(emitter, "_meta_key_blocked", 7, 1);
        emitter.instruction("ldr x0, [sp, #0]");                                // reload the synthetic descriptor
        emitter.instruction("bl __rt_feof");                                    // ask the wrapper for its current EOF state
        emitter.instruction("str x0, [sp, #32]");                               // save the wrapper EOF flag
        emit_set_bool_slot(emitter, "_meta_key_eof", 3, 32);
        emitter.instruction("ldr w11, [sp, #64]");                              // reload the wrapper kind
        emitter.instruction("cmp w11, #3");                                     // PostgreSQL socket view?
        emitter.instruction("b.eq __rt_sgmd_pgsql");                            // return native socket metadata
        emitter.instruction("cmp w11, #0");                                     // generic user wrapper?
        emitter.instruction("b.eq __rt_sgmd_synth_generic");                    // use the user-space metadata shape
        emitter.instruction("cmp w11, #1");                                     // direct zip:// wrapper?
        emitter.instruction("b.ne __rt_sgmd_zip_no_wrapper");                   // getStream memory streams omit wrapper_type
        emit_set_str_const(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_zip", 11);
        emitter.label("__rt_sgmd_zip_no_wrapper");
        emit_set_str_const(emitter, "_meta_key_stream_type", 11, "_meta_stype_zip", 3);
        emit_set_wrapper_str_aarch64(emitter, "_meta_key_mode", 4, "_zip_stream_mode", 4, "_zip_stream_mode_len");
        emit_set_int_const(emitter, "_meta_key_unread_bytes", 12);
        emit_set_bool_const(emitter, "_meta_key_seekable", 8, 1);
        emit_set_wrapper_str_aarch64(emitter, "_meta_key_uri", 3, "_zip_stream_uri", 8, "_zip_stream_uri_len");
        emitter.instruction("b __rt_sgmd_synth_done");                          // return the completed hash

        emitter.label("__rt_sgmd_pgsql");
        emit_set_str_const(emitter, "_meta_key_stream_type", 11, "_meta_stype_pgsql", 15);
        emit_set_str_const(emitter, "_meta_key_mode", 4, "_meta_mode_r", 1);
        emit_set_int_const(emitter, "_meta_key_unread_bytes", 12);
        emit_set_bool_const(emitter, "_meta_key_seekable", 8, 0);
        emitter.instruction("b __rt_sgmd_synth_done");                          // return the PostgreSQL metadata hash

        emitter.label("__rt_sgmd_synth_generic");
        emit_set_str_const(emitter, "_meta_key_stream_type", 11, "_meta_stype_userspace", 10);
        emit_set_str_const(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_userspace", 10);
        emit_set_wrapper_str_aarch64(emitter, "_meta_key_mode", 4, "_zip_stream_mode", 4, "_zip_stream_mode_len");
        emit_set_int_const(emitter, "_meta_key_unread_bytes", 12);
        emit_set_bool_const(emitter, "_meta_key_seekable", 8, 1);
        emit_set_wrapper_str_aarch64(emitter, "_meta_key_uri", 3, "_zip_stream_uri", 8, "_zip_stream_uri_len");
        emitter.label("__rt_sgmd_synth_done");
        emitter.instruction("ldr x0, [sp, #8]");                                // load the final hash pointer
        emitter.instruction("ldp x29, x30, [sp, #80]");                         // restore frame pointer and return address
        emitter.instruction("add sp, sp, #96");                                 // release the metadata frame
        emitter.instruction("ret");                                             // return the synthetic-wrapper metadata
    }

    emitter.label("__rt_sgmd_regular");
    // -- directory handles and php://memory / php://temp report their own shapes --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the stream descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::GlobHandles, "x0", "x9", "x10");
    emitter.instruction("ldr x10, [x9]");                                       // glob_state* = _glob_handles[fd] (0 past the table)
    emitter.instruction("cbnz x10, __rt_sgmd_glob");                            // opendir(glob://...) handle
    fd_tables::emit_fd_slot_address(emitter, FdTable::DirHandles, "x0", "x9", "x10");
    emitter.instruction("ldr x10, [x9]");                                       // DIR* = _dir_handles[fd] (0 past the table)
    emitter.instruction("cbnz x10, __rt_sgmd_dir");                             // opendir() handle
    fd_tables::emit_fd_slot_address(emitter, FdTable::StreamOrigin, "x0", "x9", "x10");
    emitter.instruction("ldrb w10, [x9]");                                      // php:// origin stamp for this descriptor (0 past the table)
    emitter.instruction("cbnz w10, __rt_sgmd_php");                             // php://memory or php://temp stream

    emitter.label("__rt_sgmd_probe");
    // -- seekability: lseek(fd, 0, SEEK_CUR) --
    emitter.instruction("mov x1, #0");                                          // offset 0
    emitter.instruction("mov x2, #1");                                          // SEEK_CUR
    emitter.syscall(199);
    if plat.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result means lseek failed
    }
    emitter.instruction(&plat.branch_on_syscall_success("__rt_sgmd_seekable")); // lseek ok: the stream is seekable

    // -- not seekable: classify with fstat (FIFO -> STDIO, socket -> tcp_socket) --
    emitter.instruction("mov x9, #0");                                          // seekable = false
    emitter.instruction("str x9, [sp, #16]");                                   // save the seekable flag
    emitter.instruction("ldr x0, [sp, #0]");                                    // fstat takes the descriptor in x0
    emitter.instruction("sub sp, sp, #160");                                    // scratch room for struct stat
    emitter.instruction("mov x1, sp");                                          // fstat buffer pointer
    emitter.syscall(339);                                                       // fstat(fd, buf)
    emitter.instruction("mov x10, x0");                                         // remember the fstat result
    emitter.instruction("mov x9, #0");                                          // default: unknown mode
    emitter.instruction("cbnz x10, __rt_sgmd_fstat_done");                      // failed fstat keeps the unknown mode
    emitter.instruction(&plat.stat_mode_load_instr("w9", "sp", plat.stat_mode_offset())); // load st_mode
    emitter.label("__rt_sgmd_fstat_done");
    emitter.instruction("add sp, sp, #160");                                    // release the scratch room
    emitter.instruction("and x9, x9, #0xF000");                                 // keep the file-type bits
    emitter.instruction("cmp x9, #0x1000");                                     // S_IFIFO?
    emitter.instruction("b.eq __rt_sgmd_fifo");                                 // pipes are STDIO streams
    emitter.instruction("cmp x9, #0xC000");                                     // S_IFSOCK?
    emitter.instruction("b.eq __rt_sgmd_socket");                               // sockets name their transport
    emitter.instruction("b __rt_sgmd_other");                                   // anything else keeps the legacy socket-like answer
    emitter.label("__rt_sgmd_fifo");
    emitter.instruction("mov x9, #1");                                          // short metadata: no wrapper_type, no uri
    emitter.instruction("str x9, [sp, #72]");                                   // save the short flag
    abi::emit_symbol_address(emitter, "x10", "_meta_stype_stdio");              // load page of the "STDIO" literal
    emitter.instruction("str x10, [sp, #56]");                                  // save the stream_type pointer
    emitter.instruction("mov x10, #5");                                         // length of "STDIO"
    emitter.instruction("str x10, [sp, #64]");                                  // save the stream_type length
    emitter.instruction("b __rt_sgmd_seek_done");                               // classification done
    emitter.label("__rt_sgmd_socket");
    emitter.instruction("mov x9, #1");                                          // short metadata: no wrapper_type, no uri
    emitter.instruction("str x9, [sp, #72]");                                   // save the short flag
    emitter.label("__rt_sgmd_other");
    abi::emit_symbol_address(emitter, "x10", "_meta_stype_socket");             // load page of the "tcp_socket" literal
    emitter.instruction("str x10, [sp, #56]");                                  // save the stream_type pointer
    emitter.instruction("mov x10, #10");                                        // length of "tcp_socket"
    emitter.instruction("str x10, [sp, #64]");                                  // save the stream_type length
    emitter.instruction("b __rt_sgmd_seek_done");                               // skip the seekable branch

    emitter.label("__rt_sgmd_seekable");
    emitter.instruction("mov x9, #1");                                          // seekable = true
    emitter.instruction("str x9, [sp, #16]");                                   // save the seekable flag
    abi::emit_symbol_address(emitter, "x10", "_meta_stype_stdio");              // load page of the "STDIO" literal
    emitter.instruction("str x10, [sp, #56]");                                  // save the stream_type pointer
    emitter.instruction("mov x10, #5");                                         // length of "STDIO"
    emitter.instruction("str x10, [sp, #64]");                                  // save the stream_type length
    emitter.label("__rt_sgmd_seek_done");

    // -- blocking mode + access mode: fcntl(fd, F_GETFL, 0) --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the stream descriptor
    emitter.instruction("mov x1, #3");                                          // F_GETFL
    emitter.instruction("mov x2, #0");                                          // unused third argument
    emitter.syscall(92);
    emitter.instruction(&format!("mov x9, #{}", nonblock));                     // the O_NONBLOCK flag bit
    emitter.instruction("tst x0, x9");                                          // is the O_NONBLOCK bit set?
    emitter.instruction("cset x10, eq");                                        // blocked = 1 when O_NONBLOCK is clear
    emitter.instruction("str x10, [sp, #24]");                                  // save the blocked flag
    emitter.instruction("and x9, x0, #3");                                      // isolate the O_ACCMODE access bits
    emitter.instruction("cmp x9, #1");                                          // O_WRONLY?
    emitter.instruction("b.eq __rt_sgmd_mode_w");                               // write-only stream
    emitter.instruction("cmp x9, #2");                                          // O_RDWR?
    emitter.instruction("b.eq __rt_sgmd_mode_rw");                              // read-write stream

    abi::emit_symbol_address(emitter, "x10", "_meta_mode_r");                   // load page of the "r" literal
    emitter.instruction("mov x11, #1");                                         // length of "r"
    emitter.instruction("b __rt_sgmd_mode_done");                               // mode resolved
    emitter.label("__rt_sgmd_mode_w");
    abi::emit_symbol_address(emitter, "x10", "_meta_mode_w");                   // load page of the "w" literal
    emitter.instruction("mov x11, #1");                                         // length of "w"
    emitter.instruction("b __rt_sgmd_mode_done");                               // mode resolved
    emitter.label("__rt_sgmd_mode_rw");
    abi::emit_symbol_address(emitter, "x10", "_meta_mode_rw");                  // load page of the "r+" literal
    emitter.instruction("mov x11, #2");                                         // length of "r+"
    emitter.label("__rt_sgmd_mode_done");
    emitter.instruction("str x10, [sp, #40]");                                  // save the mode pointer
    emitter.instruction("str x11, [sp, #48]");                                  // save the mode length

    // -- end-of-file flag from the _eof_flags table --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the stream descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "x0", "x9", "x10");
    emitter.instruction("ldrb w10, [x9]");                                      // load _eof_flags[fd] (0 past the table)
    emitter.instruction("cmp w10, #0");                                         // has end-of-file been observed?
    emitter.instruction("cset x10, ne");                                        // eof = 1 when the flag byte is set
    emitter.instruction("str x10, [sp, #32]");                                  // save the eof flag
    super::read_ahead::emit_buffered_bytes_test(emitter, "x0", ["x9", "x10", "x11"], "__rt_sgmd_eof_buffered");
    emitter.instruction("b __rt_sgmd_eof_done");                                // no buffered bytes: keep the flag
    emitter.label("__rt_sgmd_eof_buffered");
    emitter.instruction("str xzr, [sp, #32]");                                  // unread filtered bytes: not at end of file, as in PHP
    emitter.label("__rt_sgmd_eof_done");

    // -- create the metadata hash (capacity 16, value type = mixed) --
    emitter.instruction("mov x0, #16");                                         // initial capacity
    emitter.instruction("mov x1, #7");                                          // value type = mixed
    emitter.instruction("bl __rt_hash_new");                                    // allocate the hash; x0 = hash pointer
    emitter.instruction("str x0, [sp, #8]");                                    // save the hash pointer

    // PHP's key order: timed_out, blocked, eof, wrapper_type, stream_type, mode,
    // unread_bytes, seekable, uri; pipes and sockets carry neither wrapper_type nor uri.
    emit_set_bool_const(emitter, "_meta_key_timed_out", 9, 0);
    emit_set_bool_slot(emitter, "_meta_key_blocked", 7, 24);
    emit_set_bool_slot(emitter, "_meta_key_eof", 3, 32);
    emitter.instruction("ldr x9, [sp, #72]");                                   // short-metadata flag
    emitter.instruction("cbnz x9, __rt_sgmd_no_wrapper");                       // pipes and sockets omit wrapper_type
    emit_set_str_const(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_plainfile", 9);
    emitter.label("__rt_sgmd_no_wrapper");
    emit_set_str_slots(emitter, "_meta_key_stream_type", 11, 56, 64);
    emit_set_str_slots(emitter, "_meta_key_mode", 4, 40, 48);
    emit_set_int_const(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_slot(emitter, "_meta_key_seekable", 8, 16);
    emitter.instruction("ldr x9, [sp, #72]");                                   // short-metadata flag
    emitter.instruction("cbnz x9, __rt_sgmd_no_uri");                           // pipes and sockets omit uri
    emit_set_str_const(emitter, "_meta_key_uri", 3, "_meta_wrapper_plainfile", 0);
    emitter.label("__rt_sgmd_no_uri");
    emitter.instruction("b __rt_sgmd_return");                                  // return the completed hash

    // -- opendir() handles: php-src's dir stream shape, which has no uri key --
    emitter.label("__rt_sgmd_dir");
    emit_dir_shape_aarch64(emitter, "_meta_wrapper_plainfile", 9, "_meta_stype_dir", 3);
    emitter.instruction("b __rt_sgmd_return");                                  // return the completed hash
    emitter.label("__rt_sgmd_glob");
    emit_dir_shape_aarch64(emitter, "_meta_glob", 4, "_meta_glob", 4);
    emitter.instruction("b __rt_sgmd_return");                                  // return the completed hash

    // -- php://memory and php://temp: kind in bits 0-1, mode class in bits 2-3 --
    emitter.label("__rt_sgmd_php");
    emitter.instruction("str x10, [sp, #72]");                                  // save the origin stamp
    emitter.instruction("lsr x11, x10, #2");                                    // isolate the normalized mode class
    emitter.instruction("cmp x11, #1");                                         // class 1 = read-write?
    emitter.instruction("b.eq __rt_sgmd_php_mode_rw");                          // report "w+b"
    emitter.instruction("cmp x11, #2");                                         // class 2 = append?
    emitter.instruction("b.eq __rt_sgmd_php_mode_append");                      // report "a+b"
    abi::emit_symbol_address(emitter, "x9", "_meta_mode_rb");
    emitter.instruction("mov x11, #2");                                         // length of "rb"
    emitter.instruction("b __rt_sgmd_php_mode_done");                           // mode resolved
    emitter.label("__rt_sgmd_php_mode_rw");
    abi::emit_symbol_address(emitter, "x9", "_meta_mode_wpb");
    emitter.instruction("mov x11, #3");                                         // length of "w+b"
    emitter.instruction("b __rt_sgmd_php_mode_done");                           // mode resolved
    emitter.label("__rt_sgmd_php_mode_append");
    abi::emit_symbol_address(emitter, "x9", "_meta_mode_apb");
    emitter.instruction("mov x11, #3");                                         // length of "a+b"
    emitter.label("__rt_sgmd_php_mode_done");
    emitter.instruction("str x9, [sp, #40]");                                   // save the mode pointer
    emitter.instruction("str x11, [sp, #48]");                                  // save the mode length
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the stream descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "x0", "x9", "x10");
    emitter.instruction("ldrb w10, [x9]");                                      // load _eof_flags[fd] (0 past the table)
    emitter.instruction("cmp w10, #0");                                         // has end-of-file been observed?
    emitter.instruction("cset x10, ne");                                        // eof = 1 when the flag byte is set
    emitter.instruction("str x10, [sp, #32]");                                  // save the eof flag
    emitter.instruction("mov x0, #16");                                         // initial capacity
    emitter.instruction("mov x1, #7");                                          // value type = mixed
    emitter.instruction("bl __rt_hash_new");                                    // allocate the metadata hash
    emitter.instruction("str x0, [sp, #8]");                                    // save the hash pointer
    emitter.instruction("ldr x10, [sp, #72]");                                  // reload the origin stamp
    emitter.instruction("and x10, x10, #3");                                    // isolate the stream kind
    emitter.instruction("cmp x10, #2");                                         // php://temp omits the stdio status keys
    emitter.instruction("b.eq __rt_sgmd_temp");                                 // build the TEMP shape
    emit_set_bool_const(emitter, "_meta_key_timed_out", 9, 0);
    emit_set_bool_const(emitter, "_meta_key_blocked", 7, 1);
    emit_set_bool_slot(emitter, "_meta_key_eof", 3, 32);
    emit_set_str_const(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_php", 3);
    emit_set_str_const(emitter, "_meta_key_stream_type", 11, "_meta_stype_memory", 6);
    emit_set_str_slots(emitter, "_meta_key_mode", 4, 40, 48);
    emit_set_int_const(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_const(emitter, "_meta_key_seekable", 8, 1);
    emit_set_str_const(emitter, "_meta_key_uri", 3, "_meta_uri_memory", 12);
    emitter.instruction("b __rt_sgmd_return");                                  // return the completed hash
    emitter.label("__rt_sgmd_temp");
    emit_set_str_const(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_php", 3);
    emit_set_str_const(emitter, "_meta_key_stream_type", 11, "_meta_stype_temp", 4);
    emit_set_str_slots(emitter, "_meta_key_mode", 4, 40, 48);
    emit_set_int_const(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_const(emitter, "_meta_key_seekable", 8, 1);
    emit_set_str_const(emitter, "_meta_key_uri", 3, "_meta_uri_temp", 10);

    // -- return the completed hash --
    emitter.label("__rt_sgmd_return");
    emitter.instruction("ldr x0, [sp, #8]");                                    // load the final hash pointer
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the metadata frame
    emitter.instruction("ret");                                                 // return the metadata hash pointer
}

/// Builds php-src's directory-stream metadata (no `uri` key) into a fresh hash at `[sp, #8]`.
///
/// PHP reports `eof` as false for directory streams even after `readdir()` is exhausted.
fn emit_dir_shape_aarch64(emitter: &mut Emitter, wrapper_sym: &str, wrapper_len: i64, stype_sym: &str, stype_len: i64) {
    emitter.instruction("mov x0, #16");                                         // initial capacity
    emitter.instruction("mov x1, #7");                                          // value type = mixed
    emitter.instruction("bl __rt_hash_new");                                    // allocate the metadata hash
    emitter.instruction("str x0, [sp, #8]");                                    // save the hash pointer
    emit_set_bool_const(emitter, "_meta_key_timed_out", 9, 0);
    emit_set_bool_const(emitter, "_meta_key_blocked", 7, 1);
    emit_set_bool_const(emitter, "_meta_key_eof", 3, 0);
    emit_set_str_const(emitter, "_meta_key_wrapper_type", 12, wrapper_sym, wrapper_len);
    emit_set_str_const(emitter, "_meta_key_stream_type", 11, stype_sym, stype_len);
    emit_set_str_const(emitter, "_meta_key_mode", 4, "_meta_mode_r", 1);
    emit_set_int_const(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_const(emitter, "_meta_key_seekable", 8, 1);
}

/// Stores one synthetic-wrapper string (mode or URI) as an owned hash value.
///
/// The per-handle source buffers are reused when the handle slot is recycled, so the
/// value is persisted before insertion; `__rt_hash_set` copies the key, not a borrowed
/// string value, and saved metadata must keep its original bytes.
fn emit_set_wrapper_str_aarch64(emitter: &mut Emitter, key_sym: &str, key_len: i64, table: &str, shift: i64, len_table: &str) {
    emitter.instruction("ldr x10, [sp, #72]");                                  // reload the handle slot
    abi::emit_symbol_address(emitter, "x1", table);                             // value buffer base
    emitter.instruction(&format!("lsl x11, x10, #{}", shift));                  // slot stride
    emitter.instruction("add x1, x1, x11");                                     // value pointer
    abi::emit_symbol_address(emitter, "x9", len_table);                         // value length table
    emitter.instruction("ldr x2, [x9, x10, lsl #3]");                           // stored value length
    emitter.instruction("bl __rt_str_persist");                                 // copy into owned storage
    emitter.instruction("mov x3, x1");                                          // value_lo = owned pointer
    emitter.instruction("mov x4, x2");                                          // value_hi = length
    emitter.instruction("mov x5, #1");                                          // value tag = string
    emit_hash_put_aarch64(emitter, key_sym, key_len);
}

/// Emit one `__rt_hash_set` with the value already staged in x3/x4/x5.
fn emit_hash_put_aarch64(emitter: &mut Emitter, key_sym: &str, key_len: i64) {
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the hash pointer
    abi::emit_symbol_address(emitter, "x1", key_sym);                           // load page of the key literal
    emitter.instruction(&format!("mov x2, #{}", key_len));                      // key length
    emitter.instruction("bl __rt_hash_set");                                    // insert the entry; x0 = updated hash
    emitter.instruction("str x0, [sp, #8]");                                    // persist any post-grow hash pointer
}

/// Emits the set bool const stream runtime helper.
fn emit_set_bool_const(emitter: &mut Emitter, key_sym: &str, key_len: i64, value: i64) {
    emitter.instruction(&format!("mov x3, #{}", value));                        // value_lo = boolean payload
    emitter.instruction("mov x4, #0");                                          // value_hi unused for booleans
    emitter.instruction("mov x5, #3");                                          // value tag = bool
    emit_hash_put_aarch64(emitter, key_sym, key_len);
}

/// Emits the set bool slot stream runtime helper.
fn emit_set_bool_slot(emitter: &mut Emitter, key_sym: &str, key_len: i64, slot: i64) {
    emitter.instruction(&format!("ldr x3, [sp, #{}]", slot));                   // value_lo = computed boolean
    emitter.instruction("mov x4, #0");                                          // value_hi unused for booleans
    emitter.instruction("mov x5, #3");                                          // value tag = bool
    emit_hash_put_aarch64(emitter, key_sym, key_len);
}

/// Emits the set int const stream runtime helper.
fn emit_set_int_const(emitter: &mut Emitter, key_sym: &str, key_len: i64) {
    emitter.instruction("mov x3, #0");                                          // value_lo = 0 (elephc keeps no read buffer)
    emitter.instruction("mov x4, #0");                                          // value_hi unused for integers
    emitter.instruction("mov x5, #0");                                          // value tag = int
    emit_hash_put_aarch64(emitter, key_sym, key_len);
}

/// Emits the set str const stream runtime helper.
fn emit_set_str_const(emitter: &mut Emitter, key_sym: &str, key_len: i64, val_sym: &str, val_len: i64) {
    abi::emit_symbol_address(emitter, "x3", val_sym);                           // load page of the value literal
    emitter.instruction(&format!("mov x4, #{}", val_len));                      // value_hi = string length
    emitter.instruction("mov x5, #1");                                          // value tag = string
    emit_hash_put_aarch64(emitter, key_sym, key_len);
}

/// Emits the set str slots stream runtime helper.
fn emit_set_str_slots(emitter: &mut Emitter, key_sym: &str, key_len: i64, ptr_slot: i64, len_slot: i64) {
    emitter.instruction(&format!("ldr x3, [sp, #{}]", ptr_slot));               // value_lo = string pointer
    emitter.instruction(&format!("ldr x4, [sp, #{}]", len_slot));               // value_hi = string length
    emitter.instruction("mov x5, #1");                                          // value tag = string
    emit_hash_put_aarch64(emitter, key_sym, key_len);
}

/// Emits the Linux x86_64 stream runtime helper for stream get meta data.
fn emit_stream_get_meta_data_linux_x86_64(emitter: &mut Emitter, user_stream_wrapper: bool) {
    let plat = emitter.platform;
    let nonblock = plat.o_nonblock();

    emitter.blank();
    emitter.comment("--- runtime: stream_get_meta_data ---");
    emitter.label_global("__rt_stream_get_meta_data");

    // Frame (rbp-relative): [-8]=fd [-16]=hash [-24]=seekable [-32]=blocked
    //                       [-40]=eof [-48]=mode_ptr [-56]=mode_len
    //                       [-64]=stype_ptr [-72]=stype_len
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 96");                                         // reserve the metadata spill slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the stream descriptor
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // short-metadata flag (no wrapper_type/uri) starts clear

        if user_stream_wrapper {
        // -- synthetic user-wrapper descriptors (including zip://) --
        emitter.instruction("mov r10, 0x40000000");                             // USER_WRAPPER_FD_BASE
        emitter.instruction("cmp rdi, r10");                                    // is this a synthetic wrapper descriptor?
        emitter.instruction("jl __rt_sgmd_regular_x86");                        // real descriptors use the filesystem path
        emitter.instruction("mov r10, rdi");                                    // copy the synthetic descriptor
        emitter.instruction("sub r10, 0x40000000");                             // handle slot = fd - USER_WRAPPER_FD_BASE
        emitter.instruction("cmp r10, 256");                                    // is the synthetic slot in range?
        emitter.instruction("jge __rt_sgmd_regular_x86");                       // out-of-range descriptors use the regular path
        emitter.instruction("mov QWORD PTR [rbp - 88], r10");                   // save the handle slot
        abi::emit_symbol_address(emitter, "r11", "_zip_stream_kind");
        emitter.instruction("movzx eax, BYTE PTR [r11 + r10]");                 // kind = _zip_stream_kind[slot]
        emitter.instruction("mov QWORD PTR [rbp - 80], rax");                   // save the wrapper kind
        emitter.instruction("mov rdi, 16");                                     // initial capacity
        emitter.instruction("mov rsi, 7");                                      // value type = mixed
        emitter.instruction("call __rt_hash_new");                              // allocate the metadata hash
        emitter.instruction("mov QWORD PTR [rbp - 16], rax");                   // save the hash pointer
        emit_set_bool_const_x86(emitter, "_meta_key_timed_out", 9, 0);
        emit_set_bool_const_x86(emitter, "_meta_key_blocked", 7, 1);
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the synthetic descriptor
        emitter.instruction("call __rt_feof");                                  // ask the wrapper for its current EOF state
        emitter.instruction("mov QWORD PTR [rbp - 40], rax");                   // save the wrapper EOF flag
        emit_set_bool_slot_x86(emitter, "_meta_key_eof", 3, 40);
        emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                   // reload the wrapper kind
        emitter.instruction("cmp rax, 3");                                      // PostgreSQL socket view?
        emitter.instruction("je __rt_sgmd_pgsql_x86");                          // return native socket metadata
        emitter.instruction("test rax, rax");                                   // generic user wrapper?
        emitter.instruction("jz __rt_sgmd_synth_generic_x86");                  // use the user-space metadata shape
        emitter.instruction("cmp rax, 1");                                      // direct zip:// wrapper?
        emitter.instruction("jne __rt_sgmd_zip_no_wrapper_x86");                // getStream memory streams omit wrapper_type
        emit_set_str_const_x86(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_zip", 11);
        emitter.label("__rt_sgmd_zip_no_wrapper_x86");
        emit_set_str_const_x86(emitter, "_meta_key_stream_type", 11, "_meta_stype_zip", 3);
        emit_set_wrapper_str_x86(emitter, "_meta_key_mode", 4, "_zip_stream_mode", 4, "_zip_stream_mode_len");
        emit_set_int_const_x86(emitter, "_meta_key_unread_bytes", 12);
        emit_set_bool_const_x86(emitter, "_meta_key_seekable", 8, 1);
        emit_set_wrapper_str_x86(emitter, "_meta_key_uri", 3, "_zip_stream_uri", 8, "_zip_stream_uri_len");
        emitter.instruction("jmp __rt_sgmd_synth_done_x86");                    // return the completed hash

        emitter.label("__rt_sgmd_pgsql_x86");
        emit_set_str_const_x86(emitter, "_meta_key_stream_type", 11, "_meta_stype_pgsql", 15);
        emit_set_str_const_x86(emitter, "_meta_key_mode", 4, "_meta_mode_r", 1);
        emit_set_int_const_x86(emitter, "_meta_key_unread_bytes", 12);
        emit_set_bool_const_x86(emitter, "_meta_key_seekable", 8, 0);
        emitter.instruction("jmp __rt_sgmd_synth_done_x86");                    // return the PostgreSQL metadata hash

        emitter.label("__rt_sgmd_synth_generic_x86");
        emit_set_str_const_x86(emitter, "_meta_key_stream_type", 11, "_meta_stype_userspace", 10);
        emit_set_str_const_x86(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_userspace", 10);
        emit_set_wrapper_str_x86(emitter, "_meta_key_mode", 4, "_zip_stream_mode", 4, "_zip_stream_mode_len");
        emit_set_int_const_x86(emitter, "_meta_key_unread_bytes", 12);
        emit_set_bool_const_x86(emitter, "_meta_key_seekable", 8, 1);
        emit_set_wrapper_str_x86(emitter, "_meta_key_uri", 3, "_zip_stream_uri", 8, "_zip_stream_uri_len");
        emitter.label("__rt_sgmd_synth_done_x86");
        emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                   // load the final hash pointer
        emitter.instruction("add rsp, 96");                                     // release the metadata spill slots
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
        emitter.instruction("ret");                                             // return the synthetic-wrapper metadata
    }

    emitter.label("__rt_sgmd_regular_x86");
    // -- directory handles and php://memory / php://temp report their own shapes --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the stream descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::GlobHandles, "rdi", "r10", "r11");
    emitter.instruction("cmp QWORD PTR [r10], 0");                              // glob_state* = _glob_handles[fd] (0 past the table)
    emitter.instruction("jne __rt_sgmd_glob_x86");                              // opendir(glob://...) handle
    fd_tables::emit_fd_slot_address(emitter, FdTable::DirHandles, "rdi", "r10", "r11");
    emitter.instruction("cmp QWORD PTR [r10], 0");                              // DIR* = _dir_handles[fd] (0 past the table)
    emitter.instruction("jne __rt_sgmd_dir_x86");                               // opendir() handle
    fd_tables::emit_fd_slot_address(emitter, FdTable::StreamOrigin, "rdi", "r10", "r11");
    emitter.instruction("movzx r11d, BYTE PTR [r10]");                          // php:// origin stamp for this descriptor (0 past the table)
    emitter.instruction("test r11d, r11d");                                     // is this a php://memory or php://temp stream?
    emitter.instruction("jnz __rt_sgmd_php_x86");                               // build the php:// shape

    emitter.label("__rt_sgmd_probe_x86");
    // -- seekability: lseek(fd, 0, SEEK_CUR) --
    emitter.instruction("xor esi, esi");                                        // offset 0
    emitter.instruction("mov edx, 1");                                          // SEEK_CUR
    emitter.instruction("mov eax, 8");                                          // Linux x86_64 syscall 8 = lseek
    emitter.instruction("syscall");                                             // probe whether the descriptor is seekable
    emitter.instruction("test rax, rax");                                       // did lseek fail with a negative result?
    emitter.instruction("jns __rt_sgmd_seekable_x86");                          // lseek ok: the stream is seekable

    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // seekable = false
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fstat takes the descriptor first
    emitter.instruction("sub rsp, 144");                                        // scratch room for struct stat (keeps 16-byte alignment)
    emitter.instruction("mov rsi, rsp");                                        // fstat buffer pointer
    emitter.instruction("call fstat");                                          // libc fstat()
    emitter.instruction("xor r9d, r9d");                                        // default: unknown mode
    emitter.instruction("test eax, eax");                                       // did fstat succeed?
    emitter.instruction("jnz __rt_sgmd_fstat_done_x86");                        // failed fstat keeps the unknown mode
    emitter.instruction("mov r9d, DWORD PTR [rsp + 24]");                       // load st_mode
    emitter.label("__rt_sgmd_fstat_done_x86");
    emitter.instruction("add rsp, 144");                                        // release the scratch room
    emitter.instruction("and r9d, 0xF000");                                     // keep the file-type bits
    emitter.instruction("cmp r9d, 0x1000");                                     // S_IFIFO?
    emitter.instruction("je __rt_sgmd_fifo_x86");                               // pipes are STDIO streams
    emitter.instruction("cmp r9d, 0xC000");                                     // S_IFSOCK?
    emitter.instruction("je __rt_sgmd_socket_x86");                             // sockets name their transport
    emitter.instruction("jmp __rt_sgmd_other_x86");                             // anything else keeps the legacy socket-like answer
    emitter.label("__rt_sgmd_fifo_x86");
    emitter.instruction("mov QWORD PTR [rbp - 80], 1");                         // short metadata: no wrapper_type, no uri
    abi::emit_symbol_address(emitter, "r10", "_meta_stype_stdio");              // address of the "STDIO" literal
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");                       // save the stream_type pointer
    emitter.instruction("mov QWORD PTR [rbp - 72], 5");                         // save the stream_type length
    emitter.instruction("jmp __rt_sgmd_seek_done_x86");                         // classification done
    emitter.label("__rt_sgmd_socket_x86");
    emitter.instruction("mov QWORD PTR [rbp - 80], 1");                         // short metadata: no wrapper_type, no uri
    emitter.label("__rt_sgmd_other_x86");
    abi::emit_symbol_address(emitter, "r10", "_meta_stype_socket");             // address of the "tcp_socket" literal
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");                       // save the stream_type pointer
    emitter.instruction("mov QWORD PTR [rbp - 72], 10");                        // save the stream_type length
    emitter.instruction("jmp __rt_sgmd_seek_done_x86");                         // skip the seekable branch

    emitter.label("__rt_sgmd_seekable_x86");
    emitter.instruction("mov QWORD PTR [rbp - 24], 1");                         // seekable = true
    abi::emit_symbol_address(emitter, "r10", "_meta_stype_stdio");              // address of the "STDIO" literal
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");                       // save the stream_type pointer
    emitter.instruction("mov QWORD PTR [rbp - 72], 5");                         // save the stream_type length
    emitter.label("__rt_sgmd_seek_done_x86");

    // -- blocking mode + access mode: fcntl(fd, F_GETFL, 0) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the stream descriptor
    emitter.instruction("mov esi, 3");                                          // F_GETFL
    emitter.instruction("xor edx, edx");                                        // unused third argument
    emitter.instruction("mov eax, 72");                                         // Linux x86_64 syscall 72 = fcntl
    emitter.instruction("syscall");                                             // read the descriptor flags
    emitter.instruction(&format!("mov r9d, {}", nonblock));                     // the O_NONBLOCK flag bit
    emitter.instruction("test rax, r9");                                        // is the O_NONBLOCK bit set?
    emitter.instruction("sete r10b");                                           // blocked = 1 when O_NONBLOCK is clear
    emitter.instruction("movzx r10, r10b");                                     // widen the blocked flag to a full word
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save the blocked flag
    emitter.instruction("and rax, 3");                                          // isolate the O_ACCMODE access bits
    emitter.instruction("cmp rax, 1");                                          // O_WRONLY?
    emitter.instruction("je __rt_sgmd_mode_w_x86");                             // write-only stream
    emitter.instruction("cmp rax, 2");                                          // O_RDWR?
    emitter.instruction("je __rt_sgmd_mode_rw_x86");                            // read-write stream

    abi::emit_symbol_address(emitter, "r10", "_meta_mode_r");                   // address of the "r" literal
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save the mode pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], 1");                         // save the mode length
    emitter.instruction("jmp __rt_sgmd_mode_done_x86");                         // mode resolved
    emitter.label("__rt_sgmd_mode_w_x86");
    abi::emit_symbol_address(emitter, "r10", "_meta_mode_w");                   // address of the "w" literal
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save the mode pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], 1");                         // save the mode length
    emitter.instruction("jmp __rt_sgmd_mode_done_x86");                         // mode resolved
    emitter.label("__rt_sgmd_mode_rw_x86");
    abi::emit_symbol_address(emitter, "r10", "_meta_mode_rw");                  // address of the "r+" literal
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save the mode pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], 2");                         // save the mode length
    emitter.label("__rt_sgmd_mode_done_x86");

    // -- end-of-file flag from the _eof_flags table --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the stream descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "rdi", "r10", "r11");
    emitter.instruction("movzx r11, BYTE PTR [r10]");                           // load _eof_flags[fd] (0 past the table)
    emitter.instruction("test r11, r11");                                       // has end-of-file been observed?
    emitter.instruction("setne r11b");                                          // eof = 1 when the flag byte is set
    emitter.instruction("movzx r11, r11b");                                     // widen the eof flag to a full word
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // save the eof flag
    super::read_ahead::emit_buffered_bytes_test(emitter, "rdi", ["r10", "r11", "r9"], "__rt_sgmd_eof_buffered_x86");
    emitter.instruction("jmp __rt_sgmd_eof_done_x86");                          // no buffered bytes: keep the flag
    emitter.label("__rt_sgmd_eof_buffered_x86");
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // unread filtered bytes: not at end of file, as in PHP
    emitter.label("__rt_sgmd_eof_done_x86");

    // -- create the metadata hash (capacity 16, value type = mixed) --
    emitter.instruction("mov rdi, 16");                                         // initial capacity
    emitter.instruction("mov rsi, 7");                                          // value type = mixed
    emitter.instruction("call __rt_hash_new");                                  // allocate the hash; rax = hash pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the hash pointer

    // -- keys in php-src's insertion order --
    emit_set_bool_const_x86(emitter, "_meta_key_timed_out", 9, 0);
    emit_set_bool_slot_x86(emitter, "_meta_key_blocked", 7, 32);
    emit_set_bool_slot_x86(emitter, "_meta_key_eof", 3, 40);
    emitter.instruction("cmp QWORD PTR [rbp - 80], 0");                         // short-metadata flag
    emitter.instruction("jne __rt_sgmd_no_wrapper_x86");                        // pipes and sockets omit wrapper_type
    emit_set_str_const_x86(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_plainfile", 9);
    emitter.label("__rt_sgmd_no_wrapper_x86");
    emit_set_str_slots_x86(emitter, "_meta_key_stream_type", 11, 64, 72);
    emit_set_str_slots_x86(emitter, "_meta_key_mode", 4, 48, 56);
    emit_set_int_const_x86(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_slot_x86(emitter, "_meta_key_seekable", 8, 24);
    emitter.instruction("cmp QWORD PTR [rbp - 80], 0");                         // short-metadata flag
    emitter.instruction("jne __rt_sgmd_no_uri_x86");                            // pipes and sockets omit uri
    emit_set_str_const_x86(emitter, "_meta_key_uri", 3, "_meta_wrapper_plainfile", 0);
    emitter.label("__rt_sgmd_no_uri_x86");
    emitter.instruction("jmp __rt_sgmd_return_x86");                            // return the completed hash

    // -- opendir() handles: php-src's dir stream shape, which has no uri key --
    emitter.label("__rt_sgmd_dir_x86");
    emit_dir_shape_x86(emitter, "_meta_wrapper_plainfile", 9, "_meta_stype_dir", 3);
    emitter.instruction("jmp __rt_sgmd_return_x86");                            // return the completed hash
    emitter.label("__rt_sgmd_glob_x86");
    emit_dir_shape_x86(emitter, "_meta_glob", 4, "_meta_glob", 4);
    emitter.instruction("jmp __rt_sgmd_return_x86");                            // return the completed hash

    // -- php://memory and php://temp: kind in bits 0-1, mode class in bits 2-3 --
    emitter.label("__rt_sgmd_php_x86");
    emitter.instruction("mov QWORD PTR [rbp - 88], r11");                       // save the origin stamp
    emitter.instruction("shr r11, 2");                                          // isolate the normalized mode class
    emitter.instruction("cmp r11, 1");                                          // class 1 = read-write?
    emitter.instruction("je __rt_sgmd_php_mode_rw_x86");                        // report "w+b"
    emitter.instruction("cmp r11, 2");                                          // class 2 = append?
    emitter.instruction("je __rt_sgmd_php_mode_append_x86");                    // report "a+b"
    abi::emit_symbol_address(emitter, "r10", "_meta_mode_rb");
    emitter.instruction("mov r11, 2");                                          // length of "rb"
    emitter.instruction("jmp __rt_sgmd_php_mode_done_x86");                     // mode resolved
    emitter.label("__rt_sgmd_php_mode_rw_x86");
    abi::emit_symbol_address(emitter, "r10", "_meta_mode_wpb");
    emitter.instruction("mov r11, 3");                                          // length of "w+b"
    emitter.instruction("jmp __rt_sgmd_php_mode_done_x86");                     // mode resolved
    emitter.label("__rt_sgmd_php_mode_append_x86");
    abi::emit_symbol_address(emitter, "r10", "_meta_mode_apb");
    emitter.instruction("mov r11, 3");                                          // length of "a+b"
    emitter.label("__rt_sgmd_php_mode_done_x86");
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save the mode pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], r11");                       // save the mode length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the stream descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "rdi", "r10", "r11");
    emitter.instruction("movzx r11, BYTE PTR [r10]");                           // load _eof_flags[fd] (0 past the table)
    emitter.instruction("test r11, r11");                                       // has end-of-file been observed?
    emitter.instruction("setne r11b");                                          // eof = 1 when the flag byte is set
    emitter.instruction("movzx r11, r11b");                                     // widen the eof flag to a full word
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // save the eof flag
    emitter.instruction("mov rdi, 16");                                         // initial capacity
    emitter.instruction("mov rsi, 7");                                          // value type = mixed
    emitter.instruction("call __rt_hash_new");                                  // allocate the metadata hash
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the hash pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");                       // reload the origin stamp
    emitter.instruction("and r10, 3");                                          // isolate the stream kind
    emitter.instruction("cmp r10, 2");                                          // php://temp omits the stdio status keys
    emitter.instruction("je __rt_sgmd_temp_x86");                               // build the TEMP shape
    emit_set_bool_const_x86(emitter, "_meta_key_timed_out", 9, 0);
    emit_set_bool_const_x86(emitter, "_meta_key_blocked", 7, 1);
    emit_set_bool_slot_x86(emitter, "_meta_key_eof", 3, 40);
    emit_set_str_const_x86(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_php", 3);
    emit_set_str_const_x86(emitter, "_meta_key_stream_type", 11, "_meta_stype_memory", 6);
    emit_set_str_slots_x86(emitter, "_meta_key_mode", 4, 48, 56);
    emit_set_int_const_x86(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_const_x86(emitter, "_meta_key_seekable", 8, 1);
    emit_set_str_const_x86(emitter, "_meta_key_uri", 3, "_meta_uri_memory", 12);
    emitter.instruction("jmp __rt_sgmd_return_x86");                            // return the completed hash
    emitter.label("__rt_sgmd_temp_x86");
    emit_set_str_const_x86(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_php", 3);
    emit_set_str_const_x86(emitter, "_meta_key_stream_type", 11, "_meta_stype_temp", 4);
    emit_set_str_slots_x86(emitter, "_meta_key_mode", 4, 48, 56);
    emit_set_int_const_x86(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_const_x86(emitter, "_meta_key_seekable", 8, 1);
    emit_set_str_const_x86(emitter, "_meta_key_uri", 3, "_meta_uri_temp", 10);

    // -- return the completed hash --
    emitter.label("__rt_sgmd_return_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // load the final hash pointer
    emitter.instruction("add rsp, 96");                                         // release the metadata spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the metadata hash pointer
}

/// Builds php-src's directory-stream metadata (no `uri` key) into a fresh hash at `[rbp - 16]`.
fn emit_dir_shape_x86(emitter: &mut Emitter, wrapper_sym: &str, wrapper_len: i64, stype_sym: &str, stype_len: i64) {
    emitter.instruction("mov rdi, 16");                                         // initial capacity
    emitter.instruction("mov rsi, 7");                                          // value type = mixed
    emitter.instruction("call __rt_hash_new");                                  // allocate the metadata hash
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the hash pointer
    emit_set_bool_const_x86(emitter, "_meta_key_timed_out", 9, 0);
    emit_set_bool_const_x86(emitter, "_meta_key_blocked", 7, 1);
    emit_set_bool_const_x86(emitter, "_meta_key_eof", 3, 0);
    emit_set_str_const_x86(emitter, "_meta_key_wrapper_type", 12, wrapper_sym, wrapper_len);
    emit_set_str_const_x86(emitter, "_meta_key_stream_type", 11, stype_sym, stype_len);
    emit_set_str_const_x86(emitter, "_meta_key_mode", 4, "_meta_mode_r", 1);
    emit_set_int_const_x86(emitter, "_meta_key_unread_bytes", 12);
    emit_set_bool_const_x86(emitter, "_meta_key_seekable", 8, 1);
}

/// Stores one synthetic-wrapper string as an owned hash value on x86_64.
fn emit_set_wrapper_str_x86(emitter: &mut Emitter, key_sym: &str, key_len: i64, table: &str, shift: i64, len_table: &str) {
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");                       // reload the handle slot
    abi::emit_symbol_address(emitter, "rcx", table);                            // value buffer base
    emitter.instruction("mov r11, r10");                                        // copy the slot index
    emitter.instruction(&format!("shl r11, {}", shift));                        // slot stride
    emitter.instruction("add rcx, r11");                                        // value pointer
    abi::emit_symbol_address(emitter, "r11", len_table);                        // value length table
    emitter.instruction("mov rdx, QWORD PTR [r11 + r10 * 8]");                  // stored value length
    emitter.instruction("mov rax, rcx");                                        // persist the borrowed pointer
    emitter.instruction("call __rt_str_persist");                               // copy into owned storage
    emitter.instruction("mov rcx, rax");                                        // value_lo = owned pointer
    emitter.instruction("mov r8, rdx");                                         // value_hi = length
    emitter.instruction("mov r9, 1");                                           // value tag = string
    emit_hash_put_x86(emitter, key_sym, key_len);
}

/// Emit one `__rt_hash_set` with the value already staged in rcx/r8/r9.
fn emit_hash_put_x86(emitter: &mut Emitter, key_sym: &str, key_len: i64) {
    abi::emit_symbol_address(emitter, "rsi", key_sym);                          // key pointer
    emitter.instruction(&format!("mov rdx, {}", key_len));                      // key length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // hash pointer (first argument)
    emitter.instruction("call __rt_hash_set");                                  // insert the entry; rax = updated hash
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // persist any post-grow hash pointer
}

/// Emits the set bool const x86 stream runtime helper.
fn emit_set_bool_const_x86(emitter: &mut Emitter, key_sym: &str, key_len: i64, value: i64) {
    emitter.instruction(&format!("mov rcx, {}", value));                        // value_lo = boolean payload
    emitter.instruction("xor r8d, r8d");                                        // value_hi unused for booleans
    emitter.instruction("mov r9, 3");                                           // value tag = bool
    emit_hash_put_x86(emitter, key_sym, key_len);
}

/// Emits the set bool slot x86 stream runtime helper.
fn emit_set_bool_slot_x86(emitter: &mut Emitter, key_sym: &str, key_len: i64, slot: i64) {
    emitter.instruction(&format!("mov rcx, QWORD PTR [rbp - {}]", slot));       // value_lo = computed boolean
    emitter.instruction("xor r8d, r8d");                                        // value_hi unused for booleans
    emitter.instruction("mov r9, 3");                                           // value tag = bool
    emit_hash_put_x86(emitter, key_sym, key_len);
}

/// Emits the set int const x86 stream runtime helper.
fn emit_set_int_const_x86(emitter: &mut Emitter, key_sym: &str, key_len: i64) {
    emitter.instruction("xor ecx, ecx");                                        // value_lo = 0 (elephc keeps no read buffer)
    emitter.instruction("xor r8d, r8d");                                        // value_hi unused for integers
    emitter.instruction("xor r9d, r9d");                                        // value tag = int
    emit_hash_put_x86(emitter, key_sym, key_len);
}

/// Emits the set str const x86 stream runtime helper.
fn emit_set_str_const_x86(emitter: &mut Emitter, key_sym: &str, key_len: i64, val_sym: &str, val_len: i64) {
    abi::emit_symbol_address(emitter, "rcx", val_sym);                          // value_lo = string pointer
    emitter.instruction(&format!("mov r8, {}", val_len));                       // value_hi = string length
    emitter.instruction("mov r9, 1");                                           // value tag = string
    emit_hash_put_x86(emitter, key_sym, key_len);
}

/// Emits the set str slots x86 stream runtime helper.
fn emit_set_str_slots_x86(emitter: &mut Emitter, key_sym: &str, key_len: i64, ptr_slot: i64, len_slot: i64) {
    emitter.instruction(&format!("mov rcx, QWORD PTR [rbp - {}]", ptr_slot));   // value_lo = string pointer
    emitter.instruction(&format!("mov r8, QWORD PTR [rbp - {}]", len_slot));    // value_hi = string length
    emitter.instruction("mov r9, 1");                                           // value tag = string
    emit_hash_put_x86(emitter, key_sym, key_len);
}
