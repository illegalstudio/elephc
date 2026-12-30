//! Purpose:
//! Owns the borrowed eval-context slot used while publishing one native catalog.
//!
//! Called from:
//! - The compiler's module-level eval inventory registration helper.
//!
//! Key details:
//! - The slot borrows a context whose ABI owner remains in Magician.
//! - Memoir owns the physical symbol and its load/store mechanics.

use crate::{Emitter, data::StaticStorage};

const INVENTORY_CONTEXT: StaticStorage = StaticStorage {
    symbol: "_elephc_eval_inventory_context",
    bytes: 8,
};

/// Identifies the borrowed context load when the compiler captures registration rows.
pub const fn symbol() -> &'static str {
    INVENTORY_CONTEXT.symbol
}

/// Declares the borrowed inventory context slot in fixed runtime data.
pub fn append_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    INVENTORY_CONTEXT.append(out, target);
}

/// Publishes the context borrowed by the active inventory transaction.
pub fn emit_store(emitter: &mut impl Emitter, source: &str) {
    emitter.emit_store_reg_to_symbol(source, INVENTORY_CONTEXT.symbol, 0);
}

/// Loads the borrowed inventory context into a caller-selected register.
pub fn emit_load(emitter: &mut impl Emitter, destination: &str) {
    emitter.emit_load_symbol_to_reg(destination, INVENTORY_CONTEXT.symbol, 0);
}
