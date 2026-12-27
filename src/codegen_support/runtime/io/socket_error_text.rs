//! Purpose:
//! Emits `__rt_socket_error_text`, the lookup that turns the errno a failed socket connect left in
//! `_stream_error_code` into the `($errno, $errstr)` pair `stream_socket_client()` and
//! `fsockopen()` hand back.
//!
//! Called from:
//! - The by-reference error output stores of the socket-connect builtins
//!   (`store_socket_error_outputs`).
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - Output registers are the ones the lowering already stores from: x9/x10/x11 on AArch64 and
//!   r9/r10/r11 on x86_64 hold the errno, the message pointer and the message length.
//! - The messages are the platform's `strerror()` text, which is what php appends to the
//!   `Unable to connect` warning and returns in `$errstr`: macOS and Linux differ for a timeout
//!   (`Operation timed out` vs `Connection timed out`) and for `EADDRNOTAVAIL`.
//! - An unset or unlisted code keeps the historical answer (`ECONNREFUSED`, `Connection refused`)
//!   so resolver failures and uncaptured errors behave as before.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, platform::Platform};

/// One row: (macOS errno, Linux errno, data label of the macOS text, data label of the Linux text).
const ROWS: &[(u64, u64, &str, &str)] = &[
    (61, 111, "_sockerr_refused", "_sockerr_refused"),
    (60, 110, "_sockerr_timeout_mac", "_sockerr_timeout_linux"),
    (65, 113, "_sockerr_hostunreach", "_sockerr_hostunreach"),
    (51, 101, "_sockerr_netunreach", "_sockerr_netunreach"),
    (54, 104, "_sockerr_reset", "_sockerr_reset"),
    (64, 112, "_sockerr_hostdown", "_sockerr_hostdown"),
    (49, 99, "_sockerr_addrnotavail_mac", "_sockerr_addrnotavail_linux"),
    (13, 13, "_sockerr_acces", "_sockerr_acces"),
    (24, 24, "_sockerr_mfile", "_sockerr_mfile"),
    (22, 22, "_sockerr_inval", "_sockerr_inval"),
    (48, 98, "_sockerr_addrinuse", "_sockerr_addrinuse"),
];

/// Text of each data label, in the order `fixed.rs` emits them; `text_len` reads it from here so
/// the emitted lengths cannot drift from the data section.
pub(crate) const TEXTS: &[(&str, &str)] = &[
    ("_sockerr_refused", "Connection refused"),
    ("_sockerr_timeout_mac", "Operation timed out"),
    ("_sockerr_timeout_linux", "Connection timed out"),
    ("_sockerr_hostunreach", "No route to host"),
    ("_sockerr_netunreach", "Network is unreachable"),
    ("_sockerr_reset", "Connection reset by peer"),
    ("_sockerr_hostdown", "Host is down"),
    ("_sockerr_addrnotavail_mac", "Can't assign requested address"),
    ("_sockerr_addrnotavail_linux", "Cannot assign requested address"),
    ("_sockerr_acces", "Permission denied"),
    ("_sockerr_mfile", "Too many open files"),
    ("_sockerr_inval", "Invalid argument"),
    ("_sockerr_addrinuse", "Address already in use"),
];

fn text_len(label: &str) -> usize {
    TEXTS
        .iter()
        .find(|(name, _)| *name == label)
        .map(|(_, text)| text.len())
        .expect("socket error text label")
}

/// Emits `__rt_socket_error_text` (client lookup: an unlisted errno reports `ECONNREFUSED`) and
/// `__rt_socket_error_text_server` (server lookup).
///
/// php reports a failed `stream_socket_server()` bind with `$errno = 0` and the strerror text of
/// the cause in `$errstr`, or an empty text when the cause is not one it names, so the server
/// variant zeroes the errno and answers an empty message for an unlisted code.
pub fn emit_socket_error_text(emitter: &mut Emitter) {
    emit_lookup(emitter, "__rt_socket_error_text", false);
    emit_lookup(emitter, "__rt_socket_error_text_server", true);
}

/// Emits one lookup entry point; `server` selects the php `stream_socket_server()` answers.
fn emit_lookup(emitter: &mut Emitter, name: &str, server: bool) {
    let linux = emitter.platform == Platform::Linux;
    let refused = ROWS[0];
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", name.trim_start_matches("__rt_")));
    emitter.label_global(name);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", "_stream_error_code", 0);
            for (index, (mac, lin, mac_label, linux_label)) in ROWS.iter().enumerate() {
                let code = if linux { *lin } else { *mac };
                let label = if linux { linux_label } else { mac_label };
                emitter.instruction(&format!("cmp x9, #{}", code));             // is this the captured errno?
                emitter.instruction(&format!("b.ne {}_next{}", name, index));   // no: try the next row
                abi::emit_symbol_address(emitter, "x10", label);
                emitter.instruction(&format!("mov x11, #{}", text_len(label))); // message length
                if server {
                    emitter.instruction("mov x9, #0");                          // php leaves $errno at zero for a server bind failure
                }
                emitter.instruction("ret");                                     // errno, text pointer and length are in x9/x10/x11
                emitter.label(&format!("{}_next{}", name, index));
            }
            if server {
                emitter.instruction("mov x9, #0");                              // php leaves $errno at zero for a server bind failure
                abi::emit_symbol_address(emitter, "x10", "_stream_empty_error");
                emitter.instruction("mov x11, #0");                             // an unnamed cause reports an empty message
            } else {
                let (mac, lin, mac_label, linux_label) = refused;
                emitter.instruction(&format!("mov x9, #{}", if linux { lin } else { mac })); // unknown code: report ECONNREFUSED as before
                let label = if linux { linux_label } else { mac_label };
                abi::emit_symbol_address(emitter, "x10", label);
                emitter.instruction(&format!("mov x11, #{}", text_len(label))); // message length
            }
            emitter.instruction("ret");                                         // errno, text pointer and length are in x9/x10/x11
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r9", "_stream_error_code", 0);
            for (index, (mac, lin, mac_label, linux_label)) in ROWS.iter().enumerate() {
                let code = if linux { *lin } else { *mac };
                let label = if linux { linux_label } else { mac_label };
                emitter.instruction(&format!("cmp r9, {}", code));              // is this the captured errno?
                emitter.instruction(&format!("jne {}_next{}_x86", name, index)); // no: try the next row
                abi::emit_symbol_address(emitter, "r10", label);
                emitter.instruction(&format!("mov r11, {}", text_len(label)));  // message length
                if server {
                    emitter.instruction("xor r9d, r9d");                        // php leaves $errno at zero for a server bind failure
                }
                emitter.instruction("ret");                                     // errno, text pointer and length are in r9/r10/r11
                emitter.label(&format!("{}_next{}_x86", name, index));
            }
            if server {
                emitter.instruction("xor r9d, r9d");                            // php leaves $errno at zero for a server bind failure
                abi::emit_symbol_address(emitter, "r10", "_stream_empty_error");
                emitter.instruction("xor r11d, r11d");                          // an unnamed cause reports an empty message
            } else {
                let (mac, lin, mac_label, linux_label) = refused;
                emitter.instruction(&format!("mov r9, {}", if linux { lin } else { mac })); // unknown code: report ECONNREFUSED as before
                let label = if linux { linux_label } else { mac_label };
                abi::emit_symbol_address(emitter, "r10", label);
                emitter.instruction(&format!("mov r11, {}", text_len(label)));  // message length
            }
            emitter.instruction("ret");                                         // errno, text pointer and length are in r9/r10/r11
        }
    }
}
