//! Purpose:
//! Owns the persistent request-local mbstring catalog root.
//!
//! Called from:
//! - Mbstring catalog materialization and request teardown.
//!
//! Key details:
//! - Publication adopts one already acquired array owner.
//! - Teardown detaches the root before invoking refcounted cleanup.

use crate::{Emitter, symbol_owners::StaticOwnerSlot};

/// Request-local cached mbstring catalog array.
pub const OWNER: StaticOwnerSlot = StaticOwnerSlot::new("_mbstring_catalog_array");

/// Loads the currently cached array owner.
pub fn emit_load(emitter: &mut impl Emitter, destination: &str) {
    OWNER.emit_load(emitter, destination);
}

/// Publishes one already acquired catalog owner.
pub fn emit_publish(emitter: &mut impl Emitter, source: &str) {
    OWNER.emit_publish(emitter, source);
}

/// Detaches the cached catalog owner before its release can re-enter runtime code.
pub fn emit_take(emitter: &mut impl Emitter, destination: &str) {
    OWNER.emit_take(emitter, destination);
}
