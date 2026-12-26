//! Purpose:
//! Gives an eval global scope direct access to the program globals compiled code stores in
//! its `_eir_global_*` symbols, so neither side ever works on a copy of the other's value.
//!
//! Called from:
//! - `crate::scope::ElephcEvalScope` for every named read, write and unset.
//! - `crate::ffi::scope::__elephc_eval_scope_bind_native_globals_v1()`.
//!
//! Key details:
//! - The compiled symbol is the single owner of the boxed Mixed cell. A scope never keeps a
//!   lease of its own, so an object is destroyed when either side replaces its last reference.
//! - The written marker distinguishes an unset name from one that holds null, as it does for
//!   compiled reads; storage without a cell but with the marker set is PHP null.
//! - The table is static data of the compiled module, so its name index is built once per thread
//!   and shared by every activation that binds it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::{ScopeCellOwnership, ScopeEntry};
use crate::value::{RuntimeCell, RuntimeCellHandle};

/// One row of the compiled module's program-global table.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeGlobalRow {
    pub(crate) name_ptr: *const u8,
    pub(crate) name_len: u64,
    pub(crate) value: *mut *mut RuntimeCell,
    pub(crate) written: *mut u64,
}

/// Compiled storage of one program global.
#[derive(Clone, Copy)]
pub(super) struct NativeGlobalSlot {
    value: *mut *mut RuntimeCell,
    written: *mut u64,
}

impl NativeGlobalSlot {
    /// Reads the cell currently stored by either side, or `None` while the global is unset.
    pub(super) fn entry(self, generation: u64) -> Option<ScopeEntry> {
        // SAFETY: rows point at static storage of the loaded module, used by this thread only.
        let (cell, written) = unsafe { (*self.value, *self.written) };
        (written != 0).then(|| {
            // `global $x;` defines the name without storing a box; readers need a real null.
            let cell = if cell.is_null() { self.materialize_null() } else { cell };
            let mut entry =
                ScopeEntry::present(RuntimeCellHandle::from_raw(cell), ScopeCellOwnership::Owned, generation);
            // The value already is in native storage; there is nothing left to write back.
            entry.mark_clean();
            entry
        })
    }

    /// Gives a defined global without a box a null box owned by compiled storage.
    fn materialize_null(self) -> *mut RuntimeCell {
        #[cfg(not(test))]
        let cell = crate::runtime_hooks::new_null_cell();
        // Crate unit tests have no runtime allocator.
        #[cfg(test)]
        let cell = std::ptr::null_mut();
        // SAFETY: see `entry`.
        unsafe { *self.value = cell };
        cell
    }

    /// Returns the stored cell even when the name is unset, or `None` for empty storage.
    fn stored(self) -> Option<RuntimeCellHandle> {
        // SAFETY: see `entry`.
        let cell = unsafe { *self.value };
        (!cell.is_null()).then(|| RuntimeCellHandle::from_raw(cell))
    }

    /// Publishes a cell and returns the previous owner unless it is the same cell.
    ///
    /// A borrowed cell is retained first, because compiled storage always owns its value.
    pub(super) fn set(self, cell: RuntimeCellHandle, ownership: ScopeCellOwnership) -> Option<RuntimeCellHandle> {
        let previous = self.stored();
        if ownership == ScopeCellOwnership::Borrowed && previous != Some(cell) {
            retain_native_cell(cell);
        }
        // SAFETY: see `entry`.
        unsafe {
            *self.value = cell.as_ptr();
            *self.written = 1;
        }
        previous.filter(|previous| *previous != cell)
    }

    /// Consumes a cell compiled code assigns or republishes, returning the previous lease even
    /// for the same cell. Republishing what is stored must not define a name that is unset, and
    /// an assignment to a name in a PHP reference set changes the value the set shares.
    pub(super) fn set_from_aot(self, cell: RuntimeCellHandle, ownership: ScopeCellOwnership) -> Option<RuntimeCellHandle> {
        // SAFETY: see `entry`.
        if unsafe { *self.value } == cell.as_ptr() {
            return (ownership == ScopeCellOwnership::Owned && !cell.is_null()).then_some(cell);
        }
        if let Some(shared) = self.stored().and_then(shared_value_slot) {
            if ownership == ScopeCellOwnership::Borrowed { retain_native_cell(cell); }
            // SAFETY: `shared` is the child word of the live wrapper compiled storage owns.
            let previous = unsafe { std::ptr::replace(shared, cell.as_ptr()) };
            return (!previous.is_null()).then(|| RuntimeCellHandle::from_raw(previous));
        }
        self.set(cell, ownership)
    }

    /// Removes the global and returns the owner that compiled storage held.
    pub(super) fn unset(self) -> Option<RuntimeCellHandle> {
        let previous = self.stored();
        // SAFETY: see `entry`.
        unsafe {
            *self.value = std::ptr::null_mut();
            *self.written = 0;
        }
        previous
    }
}

/// Name index over one compiled program-global table.
pub(super) struct NativeGlobals {
    table: *const NativeGlobalRow,
    slots: HashMap<String, NativeGlobalSlot>,
}

impl NativeGlobals {
    /// Returns the storage of a program global, if compiled code has any for this name.
    pub(super) fn slot(&self, name: &str) -> Option<NativeGlobalSlot> {
        self.slots.get(name).copied()
    }

    /// Iterates every program global with its storage, in no particular order.
    pub(super) fn slots(&self) -> impl Iterator<Item = (&str, NativeGlobalSlot)> {
        self.slots.iter().map(|(name, slot)| (name.as_str(), *slot))
    }

    /// Tells whether this index was built from the given table.
    pub(super) fn is_table(&self, table: *const NativeGlobalRow) -> bool {
        self.table == table
    }

    /// Returns the thread's index for a compiled table, building it on first use.
    ///
    /// # Safety
    /// `table` must address `count` rows of static module data whose names are readable and
    /// whose storage pointers stay valid for the life of the thread.
    pub(super) unsafe fn for_table(table: *const NativeGlobalRow, count: usize) -> Option<Rc<Self>> {
        thread_local! {
            static INDEXES: RefCell<Vec<Rc<NativeGlobals>>> = const { RefCell::new(Vec::new()) };
        }
        INDEXES.with(|indexes| {
            if let Some(index) = indexes.borrow().iter().find(|index| index.is_table(table)) {
                return Some(index.clone());
            }
            let mut slots = HashMap::with_capacity(count);
            for row in unsafe { std::slice::from_raw_parts(table, count) } {
                let name = unsafe { std::slice::from_raw_parts(row.name_ptr, usize::try_from(row.name_len).ok()?) };
                slots.insert(
                    std::str::from_utf8(name).ok()?.to_string(),
                    NativeGlobalSlot { value: row.value, written: row.written },
                );
            }
            let index = Rc::new(Self { table, slots });
            indexes.borrow_mut().push(index.clone());
            Some(index)
        })
    }
}

/// Returns the word that owns the value of a persistent reference wrapper, or `None` for any
/// other cell. The wrapper's second word is its child, as in the runtime's own reference stores.
fn shared_value_slot(cell: RuntimeCellHandle) -> Option<*mut *mut RuntimeCell> {
    #[cfg(not(test))]
    if crate::runtime_hooks::is_reference_cell(cell) {
        return Some(cell.as_ptr().cast::<*mut RuntimeCell>().wrapping_add(1));
    }
    // Crate unit tests use fake cells, which are never wrappers and cannot be read.
    #[cfg(test)]
    let _ = cell;
    None
}

/// Acquires the lease compiled storage needs for a cell the caller keeps owning.
fn retain_native_cell(cell: RuntimeCellHandle) {
    #[cfg(not(test))]
    crate::runtime_hooks::retain_native_cell(cell);
    // Crate unit tests use fake cells and do not link the generated runtime wrappers.
    #[cfg(test)]
    let _ = cell;
}
