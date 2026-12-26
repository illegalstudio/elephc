//! Purpose: own the scan, exception hold and byte buffers of a highlight operation.
//! Called from: normal and exceptional exits of the portable highlight emitter.
//! Key details: the host selects rendering semantics and supplies the scanner callback slot.

use crate::{abi, Emitter, portable::{Asm, Cond}};
use super::{output, owned_bytes, reader_frames::{highlight::*, tag}};

/// Both tag exits must use the same guarded allocation.
pub const TAG_OWNER: owned_bytes::GuardedBlock =
    owned_bytes::GuardedBlock::new(tag::TAG_GUARD, tag::TAG_BLOCK);

/// Enters an exception hold and records the obligation in this frame.
pub fn begin_body(a: &mut Asm<'_, impl Emitter>) {
    let [t0, t1, ..] = a.t;
    output::emit_control_address(a.e, t0, output::ControlField::Hold);
    a.load_word(t1, t0, 0);
    a.addi(t1, 1);
    a.store_word(t1, t0, 0);
    a.li(t1, 1);
    a.store(t1, HOLD);
}

/// Discharges the hold before calling the foreign scan destructor.
pub fn end_body(a: &mut Asm<'_, impl Emitter>, release_fn: &str) {
    let [t0, t1, ..] = a.t;
    output::emit_control_address(a.e, t0, output::ControlField::Hold);
    a.load_word(t1, t0, 0);
    a.subi(t1, 1);
    a.store_word(t1, t0, 0);
    a.li(t1, 0);
    a.store(t1, HOLD);
    release_held(a);
    release_scan(a, release_fn);
}

/// Releases the exception a highlight body holds, if any, and clears the slot.
fn release_held(a: &mut Asm<'_, impl Emitter>) {
    let [t0, t1, ..] = a.t;
    let ret = a.ret;
    let done = a.fresh("held_released");
    output::emit_control_address(a.e, t0, output::ControlField::HeldException);
    a.load_word(ret, t0, 0);
    a.branch_const(Cond::Eq, ret, 0, &done);
    a.li(t1, 0);
    a.store_word(t1, t0, 0);
    crate::reference_count::release(a.e);
    a.bind(&done);
}

/// Releases the scan through the published release function.
fn release_scan(a: &mut Asm<'_, impl Emitter>, release_fn: &str) {
    let [t0, ..] = a.t;
    let done = a.fresh("scan_released");
    a.load(t0, SCAN);
    a.branch_const(Cond::Eq, t0, 0, &done);
    a.symbol(t0, release_fn);
    a.load_word(t0, t0, 0);
    a.branch_const(Cond::Eq, t0, 0, &done);
    let scan = a.arg(0);
    a.load(scan, SCAN);
    abi::emit_call_reg(a.e, t0);
    a.bind(&done);
    a.li(t0, 0);
    a.store(t0, SCAN);
}

/// Retires a scan and discharges only the interrupted frame's hold.
pub fn unwind_body(a: &mut Asm<'_, impl Emitter>, release_fn: &str) {
    let [t0, t1, ..] = a.t;
    a.note("-- the scan, through the published release function --");
    dead_slot(a, t1, SCAN);
    a.bri(Cond::Eq, t1, 0, "scan_released");
    a.symbol(t0, release_fn);
    a.load_word(t0, t0, 0);
    a.bri(Cond::Eq, t0, 0, "scan_released");
    let scan = a.arg(0);
    a.mov(scan, t1);
    abi::emit_call_reg(a.e, t0);
    a.label("scan_released");
    a.note("-- a body that did not end: its count in _ob_hold, and a held exception --");
    dead_slot(a, t0, HOLD);
    a.bri(Cond::Eq, t0, 0, "hold_kept");
    output::emit_control_address(a.e, t0, output::ControlField::Hold);
    a.load_word(t1, t0, 0);
    a.subi(t1, 1);
    a.store_word(t1, t0, 0);
    release_held(a);
    a.label("hold_kept");
}

/// Drains the two separate nullable byte owners on the abandoned frame.
pub fn unwind_bytes(a: &mut Asm<'_, impl Emitter>) {
    let ret = a.ret;
    for slot in [BUFFER, RESULT] {
        dead_slot(a, ret, slot);
        owned_bytes::emit_release_safe_result(a.e);
    }
}

/// Loads the word the dead `__rt_highlight` frame (its pointer in slot 8) holds at `slot`.
pub fn dead_slot(a: &mut Asm<'_, impl Emitter>, dst: &str, slot: usize) {
    a.load(dst, 8);
    a.subi(dst, slot as u32);
    a.load_word(dst, dst, 0);
}
