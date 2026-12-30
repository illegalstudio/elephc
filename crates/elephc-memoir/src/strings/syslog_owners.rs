//! Purpose:
//! Owns the C strings retained by the system logger and its transient message buffer.
//!
//! Called from:
//! - Compiler syslog emission and fixed runtime storage declarations.
//!
//! Key details:
//! - libc retains the prefix until the next open or close operation.
//! - Replacement retires the old allocation only after libc has adopted the new pointer.

use crate::{Emitter, data::{DataTarget, StaticStorage}, portable::{Asm, Cond}};

const DEVICE: StaticStorage = StaticStorage { symbol: "_rt_syslog_device", bytes: 8 };

/// Declares the nullable libc-owned prefix pointer.
pub fn append_storage(out: &mut String, target: &impl DataTarget) {
    DEVICE.append(out, target);
}

/// Borrows the retained prefix for the next libc open call.
pub fn emit_load_prefix(emitter: &mut impl Emitter, destination: &str) {
    emitter.emit_load_symbol_to_reg(destination, DEVICE.symbol, 0);
}

/// Allocates and publishes a terminated prefix, keeping the displaced owner until libc opens.
/// Allocation failure leaves the existing prefix and the caller's initialized old slot intact.
pub fn emit_replace_prefix(
    a: &mut Asm<'_, impl Emitter>, prefix: usize, length: usize, copy: usize, old: usize,
    allocation_failed: &str,
) {
    let [t0, t1, t2, ..] = a.t;
    let size = a.arg(0);
    a.load(size, length);
    a.addi(size, 1);
    a.e.bl_c("malloc");
    a.bri(Cond::Eq, a.ret, 0, allocation_failed);
    a.store(a.ret, copy);
    let (destination, source, count) = (a.arg(0), a.arg(1), a.arg(2));
    a.mov(destination, a.ret);
    a.load(source, prefix);
    a.load(count, length);
    a.e.bl_c("memcpy");
    a.load(t0, copy);
    a.load(t1, length);
    a.li(t2, 0);
    a.strb(t2, t0, t1);
    emit_load_prefix(a.e, t1);
    a.store(t1, old);
    a.load(t1, copy);
    a.e.emit_store_reg_to_symbol(t1, DEVICE.symbol, 0);
}

/// Frees a C allocation saved in one native frame slot.
pub fn emit_release_frame_buffer(a: &mut Asm<'_, impl Emitter>, slot: usize) {
    let block = a.arg(0);
    a.load(block, slot);
    a.e.bl_c("free");
}

/// Reserves a terminated message with room for four output bytes per source byte.
pub fn emit_allocate_message(a: &mut Asm<'_, impl Emitter>, length: usize, buffer: usize, failed: &str) {
    let size = a.arg(0);
    a.load(size, length);
    a.shl(size, 2);
    a.addi(size, 1);
    a.e.bl_c("malloc");
    a.bri(Cond::Eq, a.ret, 0, failed);
    a.store(a.ret, buffer);
}

/// Detaches the prefix before freeing its C allocation after libc has closed.
pub fn emit_forget_prefix(a: &mut Asm<'_, impl Emitter>) {
    let block = a.arg(0);
    emit_load_prefix(a.e, block);
    a.e.emit_store_zero_to_symbol(DEVICE.symbol, 0);
    a.e.bl_c("free");
}
