//! Purpose:
//! Owns the physical storage and replacement protocol of native PCNTL handler records.
//!
//! Called from:
//! - PCNTL signal registration, dispatch, eval bridging and request teardown.
//!
//! Key details:
//! - The compiler decides handler semantics while Memoir owns row geometry and publication order.
//! - Every three-word replacement becomes visible before displaced descriptor and value owners retire.

use crate::{
    Arch, Emitter, cleanup::NativeOwnerRelease, data::StaticStorage,
    symbol_owners::DisplacedOwnerRecord,
};

#[path = "pcntl_callback_arguments.rs"]
mod callback_arguments;

pub use callback_arguments::CallbackArguments;

/// Number of signal rows available to the generated runtime.
pub(crate) use crate::pcntl_storage::SIGNAL_CAPACITY as CAPACITY;
const WORD_BYTES: usize = 8;

/// One word in a native PCNTL handler row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Field {
    /// Semantic handler discriminator.
    Kind,
    /// Callable descriptor owned only by callable rows.
    Descriptor,
    /// Boxed PHP value retained for callable dispatch and eval visibility.
    Value,
}

impl Field {
    /// Every row word in physical publication order.
    pub const ALL: [Self; 3] = [Self::Kind, Self::Descriptor, Self::Value];

    /// Returns this field's backing table.
    pub const fn storage(self) -> StaticStorage {
        match self {
            Self::Kind => KIND,
            Self::Descriptor => DESCRIPTOR,
            Self::Value => VALUE,
        }
    }

    /// Loads a detached field in its original row order.
    fn emit_load_displaced(self, emitter: &mut impl Emitter, record: &DisplacedOwnerRecord) {
        record.emit_load(emitter, self as usize, emitter.int_result_reg());
    }
}

/// Handler-kind words indexed by signal number.
pub const KIND: StaticStorage = StaticStorage {
    symbol: "__rt_pcntl_handler_kind",
    bytes: CAPACITY * WORD_BYTES,
};
/// Callable-descriptor owners indexed by signal number.
pub const DESCRIPTOR: StaticStorage = StaticStorage {
    symbol: "__rt_pcntl_handler_descriptor",
    bytes: CAPACITY * WORD_BYTES,
};
/// Boxed handler-value owners indexed by signal number.
pub const VALUE: StaticStorage = StaticStorage {
    symbol: "__rt_pcntl_handler_value",
    bytes: CAPACITY * WORD_BYTES,
};
/// One pending-dispatch byte per signal number.
const DISPATCH_MASK: StaticStorage = StaticStorage {
    symbol: "__rt_pcntl_dispatch_mask",
    bytes: CAPACITY,
};

/// Declares the three word tables whose geometry is owned by each PCNTL handler row.
pub fn append_handler_tables(out: &mut String) {
    for storage in [KIND, DESCRIPTOR, VALUE] {
        append_zero_storage(out, storage);
    }
}

/// Declares the pending-dispatch byte mask at its stable runtime-data position.
pub fn append_dispatch_mask(out: &mut String) {
    append_zero_storage(out, DISPATCH_MASK);
}

/// Emits one explicit zero-filled definition without changing its historical linkage shape.
fn append_zero_storage(out: &mut String, storage: StaticStorage) {
    out.push_str(&format!(
        ".globl {symbol}\n{symbol}:\n    .zero {bytes}\n",
        symbol = storage.symbol,
        bytes = storage.bytes,
    ));
}

/// Materializes the pending-dispatch mask address.
pub fn emit_dispatch_mask_address(emitter: &mut impl Emitter, destination: &str) {
    DISPATCH_MASK.emit_address(emitter, destination);
}

/// Loads one handler field selected by a checked signal index.
pub fn emit_load_field(
    emitter: &mut impl Emitter,
    field: Field,
    destination: &str,
    index: &str,
    base: &str,
) {
    field.storage().emit_load_indexed_word(emitter, destination, index, base);
}

/// Stores one handler field selected by a checked signal index.
pub fn emit_store_field(
    emitter: &mut impl Emitter,
    field: Field,
    source: &str,
    index: &str,
    base: &str,
) {
    field.storage().emit_store_indexed_word(emitter, source, index, base);
}

/// Clears every word of one handler row without releasing detached owners.
pub fn emit_clear_record(emitter: &mut impl Emitter, index: &str, base: &str) {
    for field in Field::ALL {
        field.storage().emit_clear_indexed_word(emitter, index, base);
    }
}

/// Branches according to whether any word in one handler row is published.
pub fn emit_branch_if_record_present(
    emitter: &mut impl Emitter,
    index: &str,
    base: &str,
    value: &str,
    present: &str,
    empty: &str,
) {
    for field in Field::ALL {
        emit_load_field(emitter, field, value, index, base);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("cbnz {value}, {present}")), // recognize any published handler word
            Arch::X86_64 => {
                emitter.instruction(&format!("test {value}, {value}"));         // inspect one independently stored handler word
                emitter.instruction(&format!("jnz {present}"));                 // keep the row active when this word is nonzero
            }
        }
    }
    emitter.emit_jump(empty);
}

/// Publishes one complete replacement row before exposing its displaced owners.
pub fn emit_replace_record<E, I>(
    emitter: &mut E,
    load_index: I,
    mut load_replacement: impl FnMut(&mut E, Field, &str),
    retire: impl FnOnce(&mut E, DisplacedOwnerRecord),
)
where
    E: Emitter,
    I: Fn(&mut E, &str) + Copy,
{
    crate::symbol_owners::emit_replace_owner_record(
        emitter,
        Field::ALL.len(),
        move |emitter, word, result| {
            let index = emitter.secondary_scratch_reg();
            let base = emitter.tertiary_scratch_reg();
            load_index(emitter, index);
            emit_load_field(emitter, Field::ALL[word], result, index, base);
        },
        move |emitter| {
            for field in Field::ALL {
                let result = emitter.int_result_reg();
                let index = emitter.secondary_scratch_reg();
                let base = emitter.tertiary_scratch_reg();
                load_index(emitter, index);
                load_replacement(emitter, field, result);
                emit_store_field(emitter, field, result, index, base);
            }
        },
        retire,
    );
}

/// Detaches one complete row before exposing its displaced owners.
pub fn emit_take_record<E, I>(
    emitter: &mut E,
    load_index: I,
    retire: impl FnOnce(&mut E, DisplacedOwnerRecord),
)
where
    E: Emitter,
    I: Fn(&mut E, &str) + Copy,
{
    emit_replace_record(
        emitter,
        load_index,
        |emitter, _field, result| emitter.emit_load_int_immediate(result, 0),
        retire,
    );
}

/// Retires the displaced descriptor and value while retaining any pending exception.
pub fn emit_retire_displaced(
    emitter: &mut impl Emitter,
    displaced: &DisplacedOwnerRecord,
    value_release: NativeOwnerRelease,
    skip_descriptor: &str,
    skip_value: &str,
) {
    let result = emitter.int_result_reg();
    use crate::cleanup_preserve::emit_unary_cleanup_preserving_exception;

    Field::Kind.emit_load_displaced(emitter, displaced);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #2");                                  // only callable rows own descriptors
            emitter.instruction(&format!("b.ne {skip_descriptor}"));            // skip the unowned descriptor slot
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 2");                                  // only callable rows own descriptors
            emitter.instruction(&format!("jne {skip_descriptor}"));             // skip the unowned descriptor slot
        }
    }
    Field::Descriptor.emit_load_displaced(emitter, displaced);
    emit_unary_cleanup_preserving_exception(emitter, NativeOwnerRelease::Callable.entry(), result);
    emitter.label(skip_descriptor);

    Field::Value.emit_load_displaced(emitter, displaced);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("cbz x0, {skip_value}")), // skip the empty value slot
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // test the optional value owner
            emitter.instruction(&format!("jz {skip_value}"));                   // skip the empty value slot
        }
    }
    emit_unary_cleanup_preserving_exception(emitter, value_release.entry(), result);
    emitter.label(skip_value);
}
