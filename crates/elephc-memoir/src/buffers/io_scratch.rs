//! Purpose:
//! Declares the fixed byte buffers used by native protocol and system adapters.
//!
//! Called from:
//! - Fixed runtime data emission and the runtime's I/O adapters.
//!
//! Key details:
//! - Each caller selects the byte budget, copy order and lifetime of its window.

use crate::{Arch, Emitter, data::StaticStorage};

pub const HTTP_REQUEST: StaticStorage = StaticStorage { symbol: "_http_req_scratch", bytes: 8_192 };
pub const HTTP_RESPONSE: StaticStorage = StaticStorage { symbol: "_http_resp_buf", bytes: 1_048_576 };
pub const HTTPS_RESPONSE: StaticStorage = StaticStorage { symbol: "_https_resp_buf", bytes: 1_048_576 };
pub const HTTP_REDIRECT: StaticStorage = StaticStorage { symbol: "_http_redirect_path_buf", bytes: 2_048 };
pub const FTP_RESPONSE: StaticStorage = StaticStorage { symbol: "_ftp_resp_buf", bytes: 4_096 };
pub const FTP_COMMAND: StaticStorage = StaticStorage { symbol: "_ftp_cmd_scratch", bytes: 64 };
pub const FTP_DATA_ADDRESS: StaticStorage = StaticStorage { symbol: "_ftp_data_addr", bytes: 64 };
pub const URL_SOCKET_ADDRESS: StaticStorage = StaticStorage { symbol: "_fgc_url_addr", bytes: 512 };
pub const URL_FTP_RETR: StaticStorage = StaticStorage { symbol: "_fgc_url_retr", bytes: 2_048 };
pub const FSOCKOPEN_ADDRESS: StaticStorage = StaticStorage { symbol: "_fsockopen_addr", bytes: 512 };
pub const PHAR_OUTPUT: StaticStorage = StaticStorage { symbol: "_phar_write_out", bytes: 1_048_576 };
pub const RUNTIME_WRAPPER_CLASS: StaticStorage = StaticStorage { symbol: "_runtime_wrapper_class_buf", bytes: 1_024 };
/// Maximum class-name bytes copied before the terminating NUL.
pub const RUNTIME_WRAPPER_CLASS_MAX_BYTES: usize = RUNTIME_WRAPPER_CLASS.bytes - 1;
pub const WRAPPER_DRAIN: StaticStorage = StaticStorage { symbol: "_user_wrapper_drain_buf", bytes: 1_048_576 };
pub const PROTOCOLS: StaticStorage = StaticStorage { symbol: "_protoent_buf", bytes: 32_768 };
pub const SERVICES: StaticStorage = StaticStorage { symbol: "_servent_buf", bytes: 1_048_576 };
pub const PRINCIPAL: StaticStorage = StaticStorage { symbol: "_principal_lookup_buf", bytes: 4_096 };

/// Stores one byte at the caller's cursor in a previously materialized wrapper scratch span.
pub fn emit_store_wrapper_byte(emitter: &mut impl Emitter, base: &str, cursor: &str, byte: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("strb {byte}, [{base}, {cursor}]")), // append one byte to the wrapper line
        Arch::X86_64 => emitter.instruction(&format!("mov BYTE PTR [{base} + {cursor}], {byte}")), // append one byte to the wrapper line
    }
}
