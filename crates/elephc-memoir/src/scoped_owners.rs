//! Purpose:
//! Emits depth-stamped owner-node allocation and prefix detachment.
//!
//! Called from:
//! - Compiler scoped-owner runtime adapters.
//!
//! Key details:
//! - Each node owns its payload and stores next, payload and scope depth in three words.
//! - Memoir owns the backing state symbols; legacy entry labels preserve the existing runtime ABI.
//! - Detachment invokes no PHP cleanup; completion retires the detached owners before propagating exceptions.

use crate::{abi, data::StaticStorage, Arch, Emitter};

/// Private state symbols for a depth-stamped temporary-owner list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ScopedOwnerState<'a> {
    /// Mutable head pointer that owns the current list prefix.
    head: &'a str,
    /// Active scope depth used to delimit that prefix.
    depth: &'a str,
}

const UNSERIALIZE_DEPTH: StaticStorage = StaticStorage {
    symbol: "_unser_depth",
    bytes: 8,
};
const UNSERIALIZE_ALLOWED_MODE: StaticStorage = StaticStorage {
    symbol: "_unser_allowed_mode",
    bytes: 8,
};
const UNSERIALIZE_ALLOWED_LIST: StaticStorage = StaticStorage {
    symbol: "_unser_allowed_list",
    bytes: 8,
};
const UNSERIALIZE_ALLOWED_LIST_MIXED: StaticStorage = StaticStorage {
    symbol: "_unser_allowed_list_mixed",
    bytes: 8,
};
const UNSERIALIZE_ACTIVE: StaticStorage = StaticStorage {
    symbol: "_unser_active",
    bytes: 8,
};
const UNSERIALIZE_CONTEXT: StaticStorage = StaticStorage {
    symbol: "_unser_context",
    bytes: 8,
};
const UNSERIALIZE_TEMPORARIES: StaticStorage = StaticStorage {
    symbol: "_unser_temporaries",
    bytes: 8,
};

/// One word of native state shared by nested unserialize scopes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnserializeStateField {
    /// Recursive serialized-value decoder depth.
    Depth,
    /// Allowed-classes policy mode.
    AllowedMode,
    /// Owned normalized allowed-classes list.
    AllowedList,
    /// Whether allowed-list entries are boxed Mixed cells.
    AllowedListMixed,
    /// Active unserialize parser nesting count.
    Active,
    /// Head of the linked nested-context snapshots.
    Context,
    /// Head of temporary owners stamped by parser depth.
    Temporaries,
}

impl UnserializeStateField {
    /// Returns the private storage shape for this semantic state field.
    const fn storage(self) -> StaticStorage {
        match self {
            Self::Depth => UNSERIALIZE_DEPTH,
            Self::AllowedMode => UNSERIALIZE_ALLOWED_MODE,
            Self::AllowedList => UNSERIALIZE_ALLOWED_LIST,
            Self::AllowedListMixed => UNSERIALIZE_ALLOWED_LIST_MIXED,
            Self::Active => UNSERIALIZE_ACTIVE,
            Self::Context => UNSERIALIZE_CONTEXT,
            Self::Temporaries => UNSERIALIZE_TEMPORARIES,
        }
    }

    /// Returns the stable symbol used by Memoir-owned state protocols.
    pub(crate) const fn symbol(self) -> &'static str {
        self.storage().symbol
    }
}

/// Declares the policy, nesting and owner-chain state shared by unserialize scopes.
pub fn append_unserialize_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for field in [
        UnserializeStateField::Depth,
        UnserializeStateField::AllowedMode,
        UnserializeStateField::AllowedList,
        UnserializeStateField::AllowedListMixed,
        UnserializeStateField::Active,
        UnserializeStateField::Context,
        UnserializeStateField::Temporaries,
    ] {
        field.storage().append(out, target);
    }
}

/// Loads one word of native unserialize state into a caller-selected register.
pub fn emit_load_unserialize_state(
    emitter: &mut impl Emitter, field: UnserializeStateField, destination: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_symbol_address(destination, field.symbol());
            emitter.instruction(&format!("ldr {destination}, [{destination}]")); // load state without clobbering a separate live scratch register
        }
        Arch::X86_64 => emitter.emit_load_symbol_to_reg(destination, field.symbol(), 0),
    }
}

/// Stores one caller-selected register into native unserialize state.
pub fn emit_store_unserialize_state(
    emitter: &mut impl Emitter, field: UnserializeStateField, source: &str,
) {
    emitter.emit_store_reg_to_symbol(source, field.symbol(), 0);
}

/// Clears one word of native unserialize state.
pub fn emit_clear_unserialize_state(
    emitter: &mut impl Emitter, field: UnserializeStateField,
) {
    emitter.emit_store_zero_to_symbol(field.symbol(), 0);
}

/// Returns the private state pair for depth-stamped unserialize temporaries.
const fn unserialize_temporaries() -> ScopedOwnerState<'static> {
    ScopedOwnerState {
        head: UnserializeStateField::Temporaries.symbol(),
        depth: UnserializeStateField::Active.symbol(),
    }
}

/// Consumes one data owner into the active unserialize temporary list.
pub fn emit_defer_unserialize_data(emitter: &mut impl Emitter) {
    emit_defer_data(emitter, unserialize_temporaries());
}

/// Detaches the active unserialize parser's temporary-owner prefix.
pub fn emit_detach_unserialize_data(emitter: &mut impl Emitter) {
    emit_detach_data(emitter, unserialize_temporaries());
}

/// Moves shared nested unserialize owners to their enclosing parser depth.
pub fn emit_promote_unserialize_data(
    emitter: &mut impl Emitter,
    loop_label: &str,
    done: &str,
) {
    emit_promote_prefix(emitter, unserialize_temporaries(), loop_label, done);
}

/// Consumes one data owner into a depth-stamped context node without changing its payload.
///
/// A direct hydration-hook call has no active decoder boundary to drain the
/// list, so depth zero retires the value immediately instead of publishing it.
fn emit_defer_data(emitter: &mut impl Emitter, state: ScopedOwnerState<'_>) {
    let head_symbol = state.head;
    let depth_symbol = state.depth;
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_unserialize_defer_data");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, result, 8);
    abi::emit_load_symbol_to_reg(emitter, scratch, depth_symbol, 0);
    abi::emit_branch_if_zero_wide(emitter, scratch, "__rt_unserialize_defer_data_direct");
    abi::emit_load_int_immediate(emitter, result, 24);
    abi::emit_call_label(emitter, "__rt_heap_alloc");
    abi::emit_load_symbol_to_reg(emitter, scratch, head_symbol, 0);
    abi::emit_store_to_address(emitter, scratch, result, 0);
    abi::load_at_offset(emitter, scratch, 8);
    abi::emit_store_to_address(emitter, scratch, result, 8);
    abi::emit_load_symbol_to_reg(emitter, scratch, depth_symbol, 0);
    abi::emit_store_to_address(emitter, scratch, result, 16);
    abi::emit_store_reg_to_symbol(emitter, result, head_symbol, 0);
    abi::emit_jump(emitter, "__rt_unserialize_defer_data_return");
    emitter.label("__rt_unserialize_defer_data_direct");
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_unserialize_defer_data_return");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Removes the current parser's list prefix, preserving every still-active outer context node.
fn emit_detach_data(emitter: &mut impl Emitter, state: ScopedOwnerState<'_>) {
    let head_symbol = state.head;
    let depth_symbol = state.depth;
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    let depth = abi::tertiary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_unserialize_detach_data");
    abi::emit_frame_prologue(emitter, 48);
    abi::emit_load_symbol_to_reg(emitter, result, head_symbol, 0);
    abi::store_at_offset(emitter, result, 8);
    abi::emit_store_zero_to_local_slot(emitter, 16);
    abi::emit_load_symbol_to_reg(emitter, depth, depth_symbol, 0);
    emitter.label("__rt_unserialize_detach_data_loop");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_unserialize_detach_data_done");
    abi::emit_load_from_address(emitter, scratch, result, 16);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {scratch}, {depth}"));            // compare the node depth with the ABI-selected active-depth register
            emitter.instruction("b.lo __rt_unserialize_detach_data_done");      // leave the outer parser's owner list published
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {scratch}, {depth}"));            // compare the node depth with the ABI-selected active-depth register
            emitter.instruction("jb __rt_unserialize_detach_data_done");        // leave the outer parser's owner list published
        }
    }
    abi::store_at_offset(emitter, result, 16);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_jump(emitter, "__rt_unserialize_detach_data_loop");
    emitter.label("__rt_unserialize_detach_data_done");
    abi::store_at_offset(emitter, result, 24);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_unserialize_detach_data_return");
    abi::emit_store_zero_to_address(emitter, result, 0);
    abi::load_at_offset(emitter, result, 24);
    abi::emit_store_reg_to_symbol(emitter, result, head_symbol, 0);
    abi::load_at_offset(emitter, result, 8);
    emitter.label("__rt_unserialize_detach_data_return");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Lowers the newest owners to their enclosing depth before that scope detaches them.
/// The caller decides whether the inner scope shares the outer registry.
fn emit_promote_prefix(
    emitter: &mut impl Emitter, state: ScopedOwnerState<'_>, loop_label: &str, done: &str,
) {
    let result = emitter.int_result_reg();
    let scratch = emitter.secondary_scratch_reg();
    let depth = emitter.tertiary_scratch_reg();
    emitter.emit_load_symbol_to_reg(depth, state.depth, 0);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("sub {depth}, {depth}, #1")), // promote owners to the enclosing parser depth
        Arch::X86_64 => emitter.instruction(&format!("sub {depth}, 1")),        // promote owners to the enclosing parser depth
    }
    emitter.emit_load_symbol_to_reg(result, state.head, 0);
    emitter.label(loop_label);
    emitter.emit_branch_if_int_result_zero(done);
    emitter.emit_load_from_address(scratch, result, 16);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {scratch}, {depth}"));            // compare each owner with the enclosing context depth
            emitter.instruction(&format!("b.ls {done}"));                       // older owners already belong to the enclosing parser
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {scratch}, {depth}"));            // compare each owner with the enclosing context depth
            emitter.instruction(&format!("jbe {done}"));                        // older owners need no promotion
        }
    }
    emitter.emit_store_to_address(depth, result, 16);
    emitter.emit_load_from_address(result, result, 0);
    emitter.emit_jump(loop_label);
}

/// Releases detached data after context restoration, returning the parsed owner or propagating cleanup.
pub fn emit_finish_unserialize_data(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emitter.blank();
    emitter.label_global("__rt_unserialize_finish_data");
    abi::emit_frame_prologue(emitter, 64);
    emitter.store_at_offset(abi::int_arg_reg_name(emitter, 0), 8);
    emitter.store_at_offset(abi::int_arg_reg_name(emitter, 1), 16);
    crate::exception_state::ACTIVE_EXCEPTION.emit_load(emitter, result);
    emitter.store_at_offset(result, 24);
    crate::exception_state::ACTIVE_EXCEPTION.emit_clear(emitter);
    emitter.emit_store_zero_to_local_slot(32);
    emit_drain_detached_data(emitter);
    emitter.label("__rt_unserialize_finish_data_done");
    emitter.load_at_offset(result, 32);
    emitter.emit_branch_if_int_result_zero("__rt_unserialize_finish_data_return");
    emitter.load_at_offset(result, 8);
    emitter.emit_store_zero_to_local_slot(8);
    crate::cleanup::invoke::emit_guarded_cleanup_call(emitter, "__rt_decref_mixed", result, 24);
    emitter.load_at_offset(result, 24);
    crate::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, result);
    abi::emit_frame_restore(emitter, 64);
    emitter.emit_jump("__rt_throw_current");
    emitter.label("__rt_unserialize_finish_data_return");
    emitter.load_at_offset(result, 24);
    crate::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, result);
    emitter.load_at_offset(result, 8);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// Drains the detached owner chain through the pending-exception boundary.
/// The completion frame stages chain, pending owner and caught flag at offsets 16, 24 and 32.
fn emit_drain_detached_data(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    let scratch = emitter.secondary_scratch_reg();
    emitter.label("__rt_unserialize_finish_data_loop");
    emitter.load_at_offset(result, 16);
    emitter.emit_branch_if_int_result_zero("__rt_unserialize_finish_data_done");
    emitter.emit_load_from_address(scratch, result, 0);
    emitter.store_at_offset(scratch, 40);
    emitter.emit_load_from_address(scratch, result, 8);
    emitter.store_at_offset(scratch, 48);
    emitter.emit_call_label("__rt_heap_free");
    emitter.load_at_offset(result, 48);
    crate::cleanup::invoke::emit_guarded_cleanup_call(emitter, "__rt_decref_any", result, 24);
    emitter.emit_branch_if_int_result_zero("__rt_unserialize_finish_data_next");
    emitter.emit_load_int_immediate(result, 1);
    emitter.store_at_offset(result, 32);
    emitter.label("__rt_unserialize_finish_data_next");
    emitter.load_at_offset(result, 40);
    emitter.store_at_offset(result, 16);
    emitter.emit_jump("__rt_unserialize_finish_data_loop");
}
