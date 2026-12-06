//! Purpose:
//! Owns the mutable scalar state shared by serialize and unserialize reference tracking.
//!
//! Called from:
//! - Serializer traversal, nested wire-operation contexts and hydration hook adapters.
//! - Request-boundary reset emission.
//!
//! Key details:
//! - Compiler code selects semantic fields and callback policy, never physical symbols.
//! - The running serialize index and both legacy-sharing modes retain their historical order.

use crate::{Arch, Emitter, data::StaticStorage};

const SERIALIZE_VALUE_COUNTER: StaticStorage = StaticStorage {
    symbol: "_ser_value_counter",
    bytes: 8,
};
const SERIALIZE_LEGACY_ACTIVE: StaticStorage = StaticStorage {
    symbol: "_ser_legacy_active",
    bytes: 8,
};
const UNSERIALIZE_LEGACY_ACTIVE: StaticStorage = StaticStorage {
    symbol: "_unser_legacy_active",
    bytes: 8,
};

/// One scalar participating in native wire-reference lifetime policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireReferenceStateField {
    /// Next PHP reference index consumed by serialize traversal.
    SerializeValueCounter,
    /// Whether a serialize hook shares its enclosing reference registry.
    SerializeLegacyActive,
    /// Whether an unserialize hook shares its enclosing reference registry.
    UnserializeLegacyActive,
}

impl WireReferenceStateField {
    /// Returns the private storage shape for this semantic field.
    const fn storage(self) -> StaticStorage {
        match self {
            Self::SerializeValueCounter => SERIALIZE_VALUE_COUNTER,
            Self::SerializeLegacyActive => SERIALIZE_LEGACY_ACTIVE,
            Self::UnserializeLegacyActive => UNSERIALIZE_LEGACY_ACTIVE,
        }
    }
}

/// Declares the three scalar words in their historical fixed-data order.
pub fn append_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for field in [
        WireReferenceStateField::SerializeValueCounter,
        WireReferenceStateField::SerializeLegacyActive,
        WireReferenceStateField::UnserializeLegacyActive,
    ] {
        field.storage().append(out, target);
    }
}

/// Loads one wire-reference state word into a caller-selected register.
pub fn emit_load(
    emitter: &mut impl Emitter,
    field: WireReferenceStateField,
    destination: &str,
) {
    emitter.emit_load_symbol_to_reg(destination, field.storage().symbol, 0);
}

/// Stores one caller-selected register into wire-reference state.
pub fn emit_store(
    emitter: &mut impl Emitter,
    field: WireReferenceStateField,
    source: &str,
) {
    emitter.emit_store_reg_to_symbol(source, field.storage().symbol, 0);
}

/// Clears one wire-reference state word at an operation or request boundary.
pub fn emit_clear(emitter: &mut impl Emitter, field: WireReferenceStateField) {
    emitter.emit_store_zero_to_symbol(field.storage().symbol, 0);
}

/// Clears every scalar and registry word shared by one wire operation.
pub fn emit_clear_operation_state(emitter: &mut impl Emitter) {
    for field in [
        WireReferenceStateField::SerializeValueCounter,
        WireReferenceStateField::SerializeLegacyActive,
        WireReferenceStateField::UnserializeLegacyActive,
    ] {
        emit_clear(emitter, field);
    }
    super::serialize_registry::emit_reset(emitter);
    super::reference_registry::emit_clear_count(emitter);
    crate::scoped_owners::emit_clear_unserialize_state(
        emitter,
        crate::scoped_owners::UnserializeStateField::Active,
    );
}

/// Advances the serialize value counter and leaves the assigned index in `value`.
pub fn emit_increment_serialize_counter(
    emitter: &mut impl Emitter,
    address: &str,
    value: &str,
) {
    debug_assert_ne!(address, value);
    SERIALIZE_VALUE_COUNTER.emit_address(emitter, address);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {value}, [{address}]"));
            emitter.instruction(&format!("add {value}, {value}, #1"));
            emitter.instruction(&format!("str {value}, [{address}]"));
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {value}, QWORD PTR [{address}]"));
            emitter.instruction(&format!("add {value}, 1"));
            emitter.instruction(&format!("mov QWORD PTR [{address}], {value}"));
        }
    }
}

/// Removes the index consumed by one serialized array key and leaves the counter in `value`.
pub fn emit_decrement_serialize_counter(
    emitter: &mut impl Emitter,
    address: &str,
    value: &str,
) {
    debug_assert_ne!(address, value);
    SERIALIZE_VALUE_COUNTER.emit_address(emitter, address);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {value}, [{address}]"));
            emitter.instruction(&format!("sub {value}, {value}, #1"));
            emitter.instruction(&format!("str {value}, [{address}]"));
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {value}, QWORD PTR [{address}]"));
            emitter.instruction(&format!("sub {value}, 1"));
            emitter.instruction(&format!("mov QWORD PTR [{address}], {value}"));
        }
    }
}
