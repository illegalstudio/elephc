//! Purpose:
//! Emits the `__rt_crypt` runtime helper for the PHP `crypt` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - AArch64 ABI: `x1`/`x2` = the password, `x3`/`x4` = the salt, result in `x1`/`x2`.
//!   x86_64 ABI: `rdi`/`rsi` and `rdx`/`rcx`, result in `rax`/`rdx`.
//! - The hash is computed by the crypto bridge's `elephc_crypto_crypt`, reached through the
//!   `_elephc_crypto_crypt_fn` slot the call site publishes, so the shared runtime never
//!   names elephc-crypto.
//! - The bridge writes straight into a concat reservation of the longest possible result
//!   (122 bytes), and the helper publishes the length it wrote.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::portable::Asm;

/// The longest result the bridge writes (`elephc_crypto::crypt::MAX_OUTPUT_LEN`).
const MAX_OUTPUT_LEN: i64 = 122;

// The password, the salt, and the reserved result.
const PASSWORD: usize = 8;
const PASSWORD_LEN: usize = 16;
const SALT: usize = 24;
const SALT_LEN: usize = 32;
const RESULT: usize = 40;
const FRAME: usize = 64;

/// Emits `__rt_crypt(password, salt)`, which returns a fresh string: the hash, or `*0`/`*1`.
pub fn emit_crypt(emitter: &mut Emitter) {
    assert!(RESULT <= FRAME - 16);
    emitter.blank();
    emitter.comment("--- runtime: crypt ---");
    emitter.label_global("__rt_crypt");
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, "__rt_crypt");
    let ret = a.ret;
    let (password, password_len, salt, salt_len) = (a.arg(0), a.arg(1), a.arg(2), a.arg(3));
    let [incoming_password, incoming_password_len, incoming_salt, incoming_salt_len] = match a.e.target.arch {
        Arch::AArch64 => ["x1", "x2", "x3", "x4"],
        Arch::X86_64 => ["rdi", "rsi", "rdx", "rcx"],
    };
    a.store(incoming_password, PASSWORD);
    a.store(incoming_password_len, PASSWORD_LEN);
    a.store(incoming_salt, SALT);
    a.store(incoming_salt_len, SALT_LEN);

    a.note("-- reserve room for the longest result --");
    let size = abi::int_result_reg(a.e);
    a.li(size, MAX_OUTPUT_LEN);
    a.call("__rt_concat_reserve");
    a.store(ret, RESULT);

    a.note("-- let the crypto bridge hash into it --");
    let [_, _, entry, ..] = a.t;
    abi::emit_load_symbol_to_reg(a.e, entry, "_elephc_crypto_crypt_fn", 0);
    a.load(password, PASSWORD);
    a.load(password_len, PASSWORD_LEN);
    a.load(salt, SALT);
    a.load(salt_len, SALT_LEN);
    let (out, capacity) = (a.arg(4), a.arg(5));
    a.load(out, RESULT);
    a.li(capacity, MAX_OUTPUT_LEN);
    abi::emit_call_reg(a.e, entry);

    a.note("-- publish the bytes it wrote --");
    let [pointer, length] = a.text;
    a.mov(length, ret);
    a.load(pointer, RESULT);
    a.call("__rt_concat_publish");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies `__rt_crypt` is emitted on every supported target and reaches the bridge only
    /// through its published slot, never by name.
    #[test]
    fn crypt_helper_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_crypt(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_crypt:"), "{name}");
            assert!(assembly.contains("_elephc_crypto_crypt_fn"), "{name}");
            assert!(assembly.contains("__rt_concat_reserve"), "{name}");
            assert!(assembly.contains("__rt_concat_publish"), "{name}");
            assert!(!assembly.contains("elephc_crypto_crypt\n"), "{name}");
        }
    }
}
