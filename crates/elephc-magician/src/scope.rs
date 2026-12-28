//! Purpose:
//! Owns the materialized activation scope used by runtime eval.
//! The scope maps PHP variable names to opaque elephc runtime cells and tracks
//! unset/dirty/generation metadata for native reloads after an eval barrier.
//!
//! Called from:
//! - `crate::abi`
//! - `crate::__elephc_eval_execute()`
//!
//! Key details:
//! - Scope entries store runtime-cell handles only; the eval bridge does not
//!   introduce a second PHP value representation.
//! - Names compiled code keeps in program-global storage resolve to that storage directly in a
//!   scope bound to it (`native_globals`); such a name never has an entry of its own in use.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::context::EvalReferenceTarget;
use crate::value::RuntimeCellHandle;

mod native_globals;

pub use native_globals::NativeGlobalRow;
use native_globals::{NativeGlobalSlot, NativeGlobals};

/// Records whether a scope entry owns or borrows its runtime cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeCellOwnership {
    Borrowed,
    Owned,
}

/// Tracks the observable PHP state associated with one named scope cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeEntryFlags {
    pub present: bool,
    pub unset: bool,
    pub dirty: bool,
    pub by_ref: bool,
    pub ownership: ScopeCellOwnership,
}

impl ScopeEntryFlags {
    /// Builds flags for a present runtime cell written by native code or eval.
    pub const fn present(ownership: ScopeCellOwnership) -> Self {
        Self {
            present: true,
            unset: false,
            dirty: true,
            by_ref: false,
            ownership,
        }
    }

    /// Builds flags for a present runtime cell shared by PHP references.
    pub const fn reference(ownership: ScopeCellOwnership) -> Self {
        Self {
            present: true,
            unset: false,
            dirty: true,
            by_ref: true,
            ownership,
        }
    }

    /// Builds flags for a PHP variable that has been unset from the dynamic scope.
    pub const fn unset() -> Self {
        Self {
            present: false,
            unset: true,
            dirty: true,
            by_ref: false,
            ownership: ScopeCellOwnership::Borrowed,
        }
    }

    /// Returns true when this entry names a PHP variable visible to reads.
    pub const fn is_visible(self) -> bool {
        self.present && !self.unset
    }
}

/// Stores one named variable's runtime cell plus sync metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeEntry {
    cell: RuntimeCellHandle,
    flags: ScopeEntryFlags,
    generation: u64,
}

impl ScopeEntry {
    /// Creates an entry for a present runtime cell at the given scope generation.
    pub const fn present(
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
        generation: u64,
    ) -> Self {
        Self {
            cell,
            flags: ScopeEntryFlags::present(ownership),
            generation,
        }
    }

    /// Creates a present entry that participates in a PHP reference alias set.
    pub const fn reference(
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
        generation: u64,
    ) -> Self {
        Self {
            cell,
            flags: ScopeEntryFlags::reference(ownership),
            generation,
        }
    }

    /// Creates an unset marker at the given scope generation.
    pub const fn unset(generation: u64) -> Self {
        Self {
            cell: RuntimeCellHandle::from_raw(std::ptr::null_mut()),
            flags: ScopeEntryFlags::unset(),
            generation,
        }
    }

    /// Returns the runtime cell handle stored for this variable.
    pub const fn cell(self) -> RuntimeCellHandle {
        self.cell
    }

    /// Returns the PHP visibility and ownership flags for this entry.
    pub const fn flags(self) -> ScopeEntryFlags {
        self.flags
    }

    /// Returns the scope generation when this entry was last updated.
    pub const fn generation(self) -> u64 {
        self.generation
    }

    /// Clears the dirty flag after native code has synchronized the entry.
    pub fn mark_clean(&mut self) {
        self.flags.dirty = false;
    }
}

/// Materialized activation scope passed opaquely across the eval ABI.
pub struct ElephcEvalScope {
    entries: HashMap<String, ScopeEntry>,
    local_types: HashMap<String, crate::eval_ir::EvalParameterType>,
    native_storage_types: HashMap<String, crate::eval_ir::EvalParameterType>,
    native_detached_names: HashSet<String>,
    aot_visible_names: HashSet<String>,
    global_aliases: HashMap<String, String>,
    reference_targets: HashMap<String, EvalReferenceTarget>,
    native_globals: Option<Rc<NativeGlobals>>,
    call_leases: Option<Vec<RuntimeCellHandle>>,
    generation: u64,
}

impl ElephcEvalScope {
    /// Creates an empty materialized activation scope.
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            local_types: HashMap::new(),
            native_storage_types: HashMap::new(),
            native_detached_names: HashSet::new(),
            aot_visible_names: HashSet::new(),
            global_aliases: HashMap::new(),
            reference_targets: HashMap::new(),
            native_globals: None,
            call_leases: None,
            generation: 0,
        }
    }

    /// Makes this global scope resolve a compiled module's program globals in their own storage.
    ///
    /// Generated code binds before it creates any entry for these names, so none is shadowed.
    /// Rebinding the same table is free, so every `eval()` call can request it. Returns false for
    /// an unreadable table.
    ///
    /// # Safety
    /// `table` must address `count` rows of static module data that satisfy
    /// [`NativeGlobals::for_table`].
    pub(crate) unsafe fn bind_native_globals(&mut self, table: *const NativeGlobalRow, count: usize) -> bool {
        if self.native_globals.as_ref().is_some_and(|globals| globals.is_table(table)) { return true; }
        let Some(globals) = (unsafe { NativeGlobals::for_table(table, count) }) else { return false; };
        self.native_globals = Some(globals);
        true
    }

    /// Makes every name of this scope use its own entries again.
    pub(crate) fn unbind_native_globals(&mut self) {
        self.native_globals = None;
    }

    /// Returns the compiled storage behind a name of this scope, if it has any.
    fn native_global(&self, name: &str) -> Option<NativeGlobalSlot> {
        self.native_globals.as_ref()?.slot(name)
    }

    /// Tells whether a name of this scope lives in compiled program-global storage.
    pub(crate) fn is_native_global(&self, name: &str) -> bool {
        self.native_global(name).is_some()
    }

    /// Replaces the leases collected for the call this scope is evaluating, returning the
    /// previous ones. `None` stops collection, so reads outside a call acquire no lease.
    pub(crate) fn replace_call_leases(
        &mut self, leases: Option<Vec<RuntimeCellHandle>>,
    ) -> Option<Vec<RuntimeCellHandle>> {
        std::mem::replace(&mut self.call_leases, leases)
    }

    /// Returns the open lease list of the call this scope is evaluating, if any.
    pub(crate) fn call_leases(&mut self) -> Option<&mut Vec<RuntimeCellHandle>> {
        self.call_leases.as_mut()
    }

    /// Pins the contract of one explicitly typed local.
    pub(crate) fn declare_local_type(&mut self, name: String, declared: crate::eval_ir::EvalParameterType) {
        self.local_types.insert(name, declared);
    }

    /// Returns the contract of an explicitly typed local.
    pub(crate) fn local_type(&self, name: &str) -> Option<&crate::eval_ir::EvalParameterType> {
        self.local_types.get(name)
    }

    /// Removes a tentative declaration whose initializer could not enter shared storage.
    pub(crate) fn clear_local_type(&mut self, name: &str) {
        self.local_types.remove(name);
    }

    /// Refreshes a native reference contract, which ends when eval unsets the imported name.
    pub(crate) fn set_native_storage_type(&mut self, name: String, ty: Option<crate::eval_ir::EvalParameterType>) {
        self.native_storage_types.remove(&name);
        if let Some(ty) = ty { self.native_storage_types.insert(name, ty); }
    }

    /// Remembers name detachment independently of a later present-value scope entry.
    pub(crate) fn native_name_detached(&self, name: &str) -> bool {
        self.native_detached_names.contains(name)
    }

    /// Starts a fresh native snapshot after the previous detachment has been reloaded.
    pub(crate) fn clear_native_name_detachment(&mut self, name: &str) {
        self.native_detached_names.remove(name);
    }

    /// Collects explicit contracts from every visible name sharing this PHP reference group.
    pub(crate) fn local_type_contracts(&self, name: &str) -> Vec<crate::eval_ir::EvalParameterType> {
        let mut types = self.local_type(name).cloned().into_iter().collect::<Vec<_>>();
        if let Some(ty) = self.native_storage_types.get(name).filter(|ty| !types.contains(ty)) {
            types.push(ty.clone());
        }
        if let Some(entry) = self.entry(name).filter(|entry| entry.flags().is_visible() && entry.flags().by_ref) {
            for (alias, alias_entry) in &self.entries {
                if alias_entry.flags().is_visible() && alias_entry.flags().by_ref && alias_entry.cell() == entry.cell() {
                    if let Some(ty) = self.local_type(alias).filter(|ty| !types.contains(ty)) { types.push(ty.clone()); }
                    if let Some(ty) = self.native_storage_types.get(alias).filter(|ty| !types.contains(ty)) { types.push(ty.clone()); }
                }
            }
        }
        types
    }

    /// Returns the current scope generation counter.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Stores or replaces a named variable with a runtime cell handle.
    pub fn set(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
    ) -> Option<RuntimeCellHandle> {
        self.bump_generation();
        let name = name.into();
        if let Some(native) = self.native_global(&name) { return native.set(cell, ownership); }
        let previous = self.entries.insert(
            name,
            ScopeEntry::present(cell, ownership, self.generation),
        );
        owned_cell_except(previous, cell)
    }

    /// Replaces the prior scope lease with a native borrow or a newly transferred owner.
    pub fn set_from_aot(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
    ) -> Option<RuntimeCellHandle> {
        let name = name.into();
        if let Some(native) = self.native_global(&name) {
            self.bump_generation();
            return native.set_from_aot(cell, ownership);
        }
        self.aot_visible_names.insert(name.clone());
        let previous = self.entries.get(&name).copied().filter(|entry| {
            entry.flags().is_visible() && entry.flags().ownership == ScopeCellOwnership::Owned
        }).map(ScopeEntry::cell);
        self.set(name, cell, ownership);
        // Native reload acquired its own lease. Republishing that same address must
        // retire the former scope owner instead of losing it when the flags change.
        previous
    }

    /// Stores a variable while preserving existing PHP reference aliases.
    pub fn set_respecting_references(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
    ) -> Vec<RuntimeCellHandle> {
        let name = name.into();
        let Some(entry) = self.entry(&name) else {
            return self.set(name, cell, ownership).into_iter().collect();
        };
        if !entry.flags().is_visible() || !entry.flags().by_ref {
            return self.set(name, cell, ownership).into_iter().collect();
        }

        self.bump_generation();
        let old_cell = entry.cell();
        let mut replaced = Vec::new();
        for (entry_name, entry) in &mut self.entries {
            let flags = entry.flags();
            if !flags.is_visible() || !flags.by_ref || entry.cell() != old_cell {
                continue;
            }
            if flags.ownership == ScopeCellOwnership::Owned
                && old_cell != cell
                && !replaced.contains(&old_cell)
            {
                replaced.push(old_cell);
            }
            let next_ownership = if entry_name == &name {
                ownership
            } else {
                ScopeCellOwnership::Borrowed
            };
            *entry = ScopeEntry::reference(cell, next_ownership, self.generation);
        }
        replaced
    }

    /// Consumes a new owner and returns displaced leases, including same-cell assignments.
    pub(crate) fn set_owned_respecting_references(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
    ) -> Vec<RuntimeCellHandle> {
        let name = name.into();
        let same_owner = self.entry(&name).is_some_and(|entry| {
            entry.flags().is_visible() && entry.cell() == cell
                && (entry.flags().ownership == ScopeCellOwnership::Owned
                    || (entry.flags().by_ref && self.entries.values().any(|alias| {
                        alias.flags().is_visible() && alias.flags().by_ref
                            && alias.flags().ownership == ScopeCellOwnership::Owned
                            && alias.cell() == cell
                    })))
        });
        let mut replaced = self.set_respecting_references(name, cell, ScopeCellOwnership::Owned);
        if same_owner {
            replaced.push(cell);
        }
        replaced
    }

    /// Binds a target variable name as a PHP reference to a source variable name.
    ///
    /// Compiled storage cannot join a scope alias group, whose members share one lease: a name it
    /// holds may only be bound to itself here, which defines it. `set_reference_alias` binds such
    /// names to other variables through a persistent reference cell instead.
    pub fn set_reference(
        &mut self,
        target: impl Into<String>,
        source: impl Into<String>,
        default_cell: RuntimeCellHandle,
        default_ownership: ScopeCellOwnership,
    ) -> Vec<RuntimeCellHandle> {
        let target = target.into();
        let source = source.into();
        self.bump_generation();
        if let Some(native) = self.native_global(&source) {
            debug_assert_eq!(target, source, "compiled globals alias through reference cells");
            if native.entry(self.generation).is_some() { return Vec::new(); }
            return native.set(default_cell, default_ownership).into_iter().collect();
        }
        let source_entry = self
            .entries
            .get(&source)
            .copied()
            .filter(|entry| entry.flags().is_visible());
        let (cell, source_ownership) = source_entry
            .map_or((default_cell, default_ownership), |entry| {
                (entry.cell(), entry.flags().ownership)
            });
        if target == source {
            let previous = self.entries.insert(
                source,
                ScopeEntry::reference(cell, source_ownership, self.generation),
            );
            return owned_cell_except(previous, cell).into_iter().collect();
        }

        let previous_source = self.entries.insert(
            source,
            ScopeEntry::reference(cell, source_ownership, self.generation),
        );
        let previous_target = self.entries.insert(
            target,
            ScopeEntry::reference(cell, ScopeCellOwnership::Borrowed, self.generation),
        );
        owned_cells_except([previous_source, previous_target], cell)
    }

    /// Records the caller-side storage target for one by-reference local variable.
    pub fn set_reference_target(&mut self, name: impl Into<String>, target: EvalReferenceTarget) {
        self.reference_targets.insert(name.into(), target);
    }

    /// Returns the caller-side storage target associated with one by-reference local.
    pub fn reference_target(&self, name: &str) -> Option<&EvalReferenceTarget> {
        self.reference_targets.get(name)
    }

    /// Marks a named variable as unset while preserving the fact that eval touched it.
    pub fn unset(&mut self, name: impl Into<String>) -> Option<RuntimeCellHandle> {
        self.bump_generation();
        let name = name.into();
        self.native_storage_types.remove(&name);
        if self.aot_visible_names.contains(&name) { self.native_detached_names.insert(name.clone()); }
        self.reference_targets.remove(&name);
        if let Some(native) = self.native_global(&name) { return native.unset(); }
        let previous = self
            .entries
            .insert(name, ScopeEntry::unset(self.generation));
        owned_cell(previous)
    }

    /// Marks a variable as unset while preserving ownership for remaining references.
    pub fn unset_respecting_references(
        &mut self,
        name: impl Into<String>,
    ) -> Option<RuntimeCellHandle> {
        let name = name.into();
        self.native_storage_types.remove(&name);
        if self.aot_visible_names.contains(&name) { self.native_detached_names.insert(name.clone()); }
        let Some(entry) = self.entry(&name) else {
            return self.unset(name);
        };
        if !entry.flags().is_visible() || !entry.flags().by_ref {
            return self.unset(name);
        }
        let old_cell = entry.cell();
        let should_transfer_ownership = entry.flags().ownership == ScopeCellOwnership::Owned;
        self.bump_generation();
        let mut transferred = false;
        if should_transfer_ownership {
            for (entry_name, entry) in &mut self.entries {
                let flags = entry.flags();
                if entry_name == &name
                    || !flags.is_visible()
                    || !flags.by_ref
                    || entry.cell() != old_cell
                {
                    continue;
                }
                *entry =
                    ScopeEntry::reference(old_cell, ScopeCellOwnership::Owned, self.generation);
                transferred = true;
                break;
            }
        }
        self.reference_targets.remove(&name);
        let previous = self
            .entries
            .insert(name, ScopeEntry::unset(self.generation));
        if transferred {
            None
        } else {
            owned_cell(previous)
        }
    }

    /// Marks a mutated reference and its local aliases dirty without transferring their ownership.
    pub fn mark_reference_changed(&mut self, name: &str) {
        // The mutation already happened in the only storage a compiled global has.
        if self.is_native_global(name) { return; }
        let Some(cell) = self.visible_cell(name) else { return; };
        self.bump_generation();
        for (entry_name, entry) in &mut self.entries {
            let flags = entry.flags();
            if flags.is_visible() && entry.cell() == cell && (entry_name == name || flags.by_ref) {
                *entry = if flags.by_ref {
                    ScopeEntry::reference(cell, flags.ownership, self.generation)
                } else {
                    ScopeEntry::present(cell, flags.ownership, self.generation)
                };
            }
        }
    }

    /// Returns the entry for a named variable, including unset markers.
    pub fn entry(&self, name: &str) -> Option<ScopeEntry> {
        if let Some(native) = self.native_global(name) { return native.entry(self.generation); }
        self.entries.get(name).copied()
    }

    /// Returns the visible runtime cell for a named variable, excluding unset markers.
    pub fn visible_cell(&self, name: &str) -> Option<RuntimeCellHandle> {
        self.entry(name)
            .filter(|entry| entry.flags().is_visible())
            .map(ScopeEntry::cell)
            .map(RuntimeCellHandle::borrowed)
    }

    /// Returns visible cells whose names are synchronized back to generated AOT storage.
    pub fn aot_visible_cells(&self) -> Vec<RuntimeCellHandle> {
        self.aot_visible_names
            .iter()
            .filter(|name| !self.is_native_global(name))
            .filter_map(|name| self.visible_cell(name))
            .chain(self.native_entries().map(|(_, entry)| entry.cell()).filter(|cell| !cell.is_null()))
            .collect()
    }

    /// Reads every defined program global from its compiled storage.
    fn native_entries(&self) -> impl Iterator<Item = (&str, ScopeEntry)> {
        self.native_globals.iter().flat_map(|globals| globals.slots())
            .filter_map(|(name, native)| Some((name, native.entry(self.generation)?)))
    }

    /// Returns true when the scope contains a visible value for the named variable.
    pub fn contains_visible(&self, name: &str) -> bool {
        self.visible_cell(name).is_some()
    }

    /// Borrows the entries this scope itself stores, compiled globals excluded, without
    /// allocating or changing their ownership and reference flags.
    pub(crate) fn entries_iter(&self) -> impl Iterator<Item = (&str, ScopeEntry)> {
        self.entries.iter().map(|(name, entry)| (name.as_str(), *entry))
    }

    /// Returns visible scope entries in stable variable-name order.
    pub(crate) fn visible_entries(&self) -> Vec<(String, RuntimeCellHandle)> {
        let mut entries = self
            .entries
            .iter()
            .filter(|(name, _)| !self.is_native_global(name))
            .map(|(name, entry)| (name.as_str(), *entry))
            .chain(self.native_entries())
            .filter_map(|(name, entry)| {
                entry
                    .flags()
                    .is_visible()
                    .then_some((name.to_string(), entry.cell()))
            })
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    /// Marks a variable name as an alias to the eval context's global scope.
    pub fn mark_global_alias(&mut self, name: impl Into<String>) {
        let name = name.into();
        self.mark_global_alias_to(name.clone(), name);
    }

    /// Marks a variable name as an alias to a differently named global variable.
    pub fn mark_global_alias_to(
        &mut self,
        name: impl Into<String>,
        global_name: impl Into<String>,
    ) {
        self.global_aliases.insert(name.into(), global_name.into());
    }

    /// Removes a variable's global alias marker after local `unset()`.
    pub fn clear_global_alias(&mut self, name: &str) {
        self.global_aliases.remove(name);
    }

    /// Returns true when the variable should resolve through the global scope.
    pub fn is_global_alias(&self, name: &str) -> bool {
        self.global_aliases.contains_key(name)
    }

    /// Returns the target global name for a local alias.
    pub fn global_alias_target(&self, name: &str) -> Option<&str> {
        self.global_aliases.get(name).map(String::as_str)
    }

    /// Returns the names of entries dirtied since the last synchronization.
    pub fn dirty_names(&self) -> Vec<&str> {
        self.entries
            .iter()
            .filter_map(|(name, entry)| entry.flags().dirty.then_some(name.as_str()))
            .collect()
    }

    /// Marks one imported native snapshot clean without changing other pending writes.
    pub fn mark_name_clean(&mut self, name: &str) {
        if let Some(entry) = self.entries.get_mut(name) { entry.mark_clean(); }
    }

    /// Clears dirty flags after native code reloads or invalidates affected locals.
    pub fn mark_all_clean(&mut self) {
        for entry in self.entries.values_mut() {
            entry.mark_clean();
        }
    }

    /// Borrows the exact native owner slots retired by scope cleanup, without allocating.
    /// The callback must perform only collector bookkeeping and cannot mutate scope storage.
    pub(crate) fn visit_owned_cell_slots(&self, mut visit: impl FnMut(*const *mut crate::value::RuntimeCell)) {
        for entry in self.entries.values() {
            if entry.flags.is_visible() && entry.flags.ownership == ScopeCellOwnership::Owned {
                visit(entry.cell.owner_slot());
            }
        }
        for lease in self.call_leases.iter().flatten() { visit(lease.owner_slot()); }
    }

    /// Removes every entry and returns runtime cells owned by the scope.
    pub fn drain_owned_cells(&mut self) -> Vec<RuntimeCellHandle> {
        self.aot_visible_names.clear();
        self.reference_targets.clear();
        self.entries
            .drain()
            .filter_map(|(_, entry)| owned_cell(Some(entry)))
            .collect()
    }

    /// Advances the generation counter for a scope mutation.
    fn bump_generation(&mut self) {
        self.generation = self.generation.saturating_add(1);
    }
}

/// Returns the owned cell for a visible owned entry, if one exists.
fn owned_cell(entry: Option<ScopeEntry>) -> Option<RuntimeCellHandle> {
    let entry = entry?;
    let flags = entry.flags();
    (flags.is_visible() && flags.ownership == ScopeCellOwnership::Owned).then_some(entry.cell())
}

/// Returns an owned cell unless it is the same handle as the newly stored cell.
fn owned_cell_except(
    entry: Option<ScopeEntry>,
    replacement: RuntimeCellHandle,
) -> Option<RuntimeCellHandle> {
    owned_cell(entry).filter(|cell| *cell != replacement)
}

/// Returns owned cells from replaced entries unless they match the replacement.
fn owned_cells_except(
    entries: impl IntoIterator<Item = Option<ScopeEntry>>,
    replacement: RuntimeCellHandle,
) -> Vec<RuntimeCellHandle> {
    let mut cells = Vec::new();
    for entry in entries {
        let Some(cell) = owned_cell_except(entry, replacement) else {
            continue;
        };
        if !cells.contains(&cell) {
            cells.push(cell);
        }
    }
    cells
}

impl Default for ElephcEvalScope {
    /// Creates the default empty materialized activation scope.
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
