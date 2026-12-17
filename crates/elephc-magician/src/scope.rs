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

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::context::EvalReferenceTarget;
use crate::value::RuntimeCellHandle;

/// Records whether a scope entry owns or borrows its runtime cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeCellOwnership {
    Borrowed,
    Owned,
}

/// Tracks the observable PHP state associated with one named scope cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeScopeBinding {
    Value,
    ReferenceCell,
    GlobalName,
}

/// Tracks the observable PHP state associated with one named scope cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeEntryFlags {
    pub present: bool,
    pub unset: bool,
    pub dirty: bool,
    pub by_ref: bool,
    pub ownership: ScopeCellOwnership,
    pub native_binding: NativeScopeBinding,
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
            native_binding: NativeScopeBinding::Value,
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
            native_binding: NativeScopeBinding::Value,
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
            native_binding: NativeScopeBinding::Value,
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
    /// PHP-visible native locals with no PHP value (a buffer, a packed record, a pointer), mapped
    /// to the Error message any use of the name raises.
    unrepresentable_names: HashMap<String, String>,
    aot_visible_names: HashSet<String>,
    global_aliases: HashMap<String, String>,
    /// Names bound to a per-function `static` slot, mapped to that slot's function key.
    ///
    /// The same indirection `global_aliases` provides, for the other storage php shares across
    /// activations. Without it a `static` was COPIED into the activation and written back on
    /// return, so a recursive call read the value the frame below it started with.
    static_aliases: HashMap<String, String>,
    reference_targets: HashMap<String, EvalReferenceTarget>,
    generation: u64,
    /// Never reused, unlike the scope's address; see [`EvalScopeRef`].
    id: u64,
}

/// Source of [`ElephcEvalScope`] ids. Zero is never handed out.
static NEXT_SCOPE_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    /// Ids of the scopes that have been created and not yet dropped on this thread.
    ///
    /// Thread-local is exact: a scope holds raw pointers (its reference targets), so it is
    /// `!Send` and is dropped on the thread that created it.
    static LIVE_SCOPE_IDS: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
}

/// A pointer to an activation scope that knows whether that scope still exists.
///
/// Reference targets outlive the statement that built them: a closure's `use (&$x)` keeps its
/// target for as long as the closure lives, and that is routinely longer than the function that
/// defined `$x` (`return static function () use (&$callback) { ... };`). A bare pointer then
/// named freed memory -- or, once the allocator reused the address, an unrelated activation
/// whose variable of the same name the write-back silently overwrote. The id is what tells the
/// two apart: it is fixed at creation, survives moves, and leaves the live set on drop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvalScopeRef {
    scope: *mut ElephcEvalScope,
    id: u64,
}

impl EvalScopeRef {
    /// Captures a pointer to `scope` at its current address.
    pub fn new(scope: &mut ElephcEvalScope) -> Self {
        Self {
            id: scope.id,
            scope: scope as *mut ElephcEvalScope,
        }
    }

    /// A reference to no scope: its id is never live, so [`EvalScopeRef::live_mut`] answers
    /// `None`. Tests use it for a reference target whose scope is already gone.
    #[cfg(test)]
    pub(crate) const fn dangling() -> Self {
        Self { scope: std::ptr::null_mut(), id: u64::MAX }
    }

    /// Returns the scope's never-reused id, which identifies it where an address could not.
    pub const fn id(self) -> u64 {
        self.id
    }

    /// Returns the scope when it is still alive, and `None` once it has been dropped.
    ///
    /// # Safety
    /// The scope must not have MOVED since [`EvalScopeRef::new`]; liveness is tracked by id,
    /// so a moved scope still reads as alive. The caller must also hold no other reference to
    /// it for the returned lifetime.
    pub unsafe fn live_mut<'a>(self) -> Option<&'a mut ElephcEvalScope> {
        let alive = LIVE_SCOPE_IDS
            .try_with(|ids| ids.borrow().contains(&self.id))
            .unwrap_or(false);
        if alive { unsafe { self.scope.as_mut() } } else { None }
    }
}

impl ElephcEvalScope {
    /// Returns this scope's never-reused id, the one an [`EvalScopeRef`] to it carries.
    pub(crate) const fn scope_id(&self) -> u64 {
        self.id
    }

    /// Creates an empty materialized activation scope.
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            local_types: HashMap::new(),
            native_storage_types: HashMap::new(),
            native_detached_names: HashSet::new(),
            unrepresentable_names: HashMap::new(),
            aot_visible_names: HashSet::new(),
            global_aliases: HashMap::new(),
            static_aliases: HashMap::new(),
            reference_targets: HashMap::new(),
            generation: 0,
            id: register_live_scope(),
        }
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

    /// Records that a native local has no PHP value, with the Error message its use raises.
    pub(crate) fn mark_unrepresentable(&mut self, name: String, message: String) {
        self.unrepresentable_names.insert(name, message);
    }

    /// Returns the Error message for a name that is a native buffer/packed/pointer local.
    pub(crate) fn unrepresentable_message(&self, name: &str) -> Option<&str> {
        self.unrepresentable_names.get(name).map(String::as_str)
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
        self.set_with_native_binding(name, cell, ownership, NativeScopeBinding::Value)
    }

    /// Installs a compiled-scope binding while keeping marker ownership explicit.
    pub fn set_with_native_binding(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
        binding: NativeScopeBinding,
    ) -> Option<RuntimeCellHandle> {
        self.bump_generation();
        let name = name.into();
        let transferred = self.hand_ownership_to_peer(&name, Some(cell));
        let mut entry = ScopeEntry::present(cell, ownership, self.generation);
        entry.flags.native_binding = binding;
        let previous = self.entries.insert(
            name,
            entry,
        );
        if transferred {
            return None;
        }
        if ownership == ScopeCellOwnership::Borrowed
            && previous.is_some_and(|entry| entry.cell() == cell && entry.flags().ownership == ScopeCellOwnership::Owned)
        {
            return Some(cell);
        }
        owned_cell_except(previous, cell)
    }

    /// Replaces the prior scope lease with a native borrow or a newly transferred owner.
    pub fn set_from_aot(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
    ) -> Option<RuntimeCellHandle> {
        self.set_from_aot_with_native_binding(name, cell, ownership, NativeScopeBinding::Value)
    }

    /// Publishes one compiled-frame binding, retiring the scope's previous lease on that name.
    pub fn set_from_aot_with_native_binding(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
        binding: NativeScopeBinding,
    ) -> Option<RuntimeCellHandle> {
        let name = name.into();
        // Native markers are not PHP values (a boxed reference-cell lease, or a by-name global
        // with no cell); only plain values are scanned when an eval result crosses back to AOT.
        if binding == NativeScopeBinding::Value {
            self.aot_visible_names.insert(name.clone());
        } else {
            self.aot_visible_names.remove(&name);
        }
        // An owner another reference still borrows hands the cell to it instead of retiring it.
        let survives = self.hand_ownership_to_peer(&name, Some(cell));
        let previous = self.entries.get(&name).copied().filter(|entry| {
            !survives
                && entry.flags().is_visible()
                && entry.flags().ownership == ScopeCellOwnership::Owned
        }).map(ScopeEntry::cell);
        self.set_with_native_binding(name, cell, ownership, binding);
        // Native code hands over a fresh lease on every publish, even for an unchanged address
        // (an Owned republish carries its own retain). The former scope owner must retire.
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
        let Some(entry) = self.entries.get(&name).copied() else {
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
        let same_owner = self.entries.get(&name).is_some_and(|entry| {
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

        // Binding a name to another variable ends its `global` / `static` binding: the name now
        // follows the new reference while the global or static slot keeps its own storage.
        self.clear_global_alias(&target);
        self.clear_static_alias(&target);
        // A target that owned a cell other aliases borrow passes it on before being rebound.
        let target_transferred = self.hand_ownership_to_peer(&target, Some(cell));
        let previous_source = self.entries.insert(
            source,
            ScopeEntry::reference(cell, source_ownership, self.generation),
        );
        let previous_target = self.entries.insert(
            target,
            ScopeEntry::reference(cell, ScopeCellOwnership::Borrowed, self.generation),
        );
        owned_cells_except(
            [previous_source, if target_transferred { None } else { previous_target }],
            cell,
        )
    }

    /// Rebinds one reference variable to fresh storage without changing prior aliases.
    pub fn rebind_reference(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
    ) -> Option<RuntimeCellHandle> {
        let name = name.into();
        self.bump_generation();
        // Rebinding a name to other storage ends its `global` / `static` binding too.
        self.clear_global_alias(&name);
        self.clear_static_alias(&name);
        let transferred = self.hand_ownership_to_peer(&name, Some(cell));
        let previous = self.entries.insert(
            name,
            ScopeEntry::reference(cell, ownership, self.generation),
        );
        if transferred {
            None
        } else {
            owned_cell_except(previous, cell)
        }
    }

    /// When `name` owns a reference cell that other names only borrow, makes the smallest such
    /// peer the owner (as `unset_respecting_references` does) so replacing `name`'s entry cannot
    /// release storage a peer still reads. Returns whether ownership moved.
    fn hand_ownership_to_peer(&mut self, name: &str, new_cell: Option<RuntimeCellHandle>) -> bool {
        let Some(previous) = self.entries.get(name).copied() else { return false; };
        let flags = previous.flags();
        let old_cell = previous.cell();
        if !flags.is_visible()
            || !flags.by_ref
            || flags.ownership != ScopeCellOwnership::Owned
            || new_cell == Some(old_cell)
        {
            return false;
        }
        let heir = self
            .entries
            .iter()
            .filter(|(other, entry)| {
                other.as_str() != name
                    && entry.flags().is_visible()
                    && entry.flags().by_ref
                    && entry.cell() == old_cell
            })
            .map(|(other, _)| other.clone())
            .min();
        match heir {
            Some(heir) => {
                self.entries.insert(
                    heir,
                    ScopeEntry::reference(old_cell, ScopeCellOwnership::Owned, self.generation),
                );
                true
            }
            None => false,
        }
    }

    /// Like `rebind_reference`, for a variable that may OWN a cell other names still reference.
    ///
    /// `$c = &$d; ... $c = &$c['x'];` rebinds `$c` away from the cell it shares with `$d`. When
    /// `$c` held the owning entry, handing the cell back for release freed storage `$d` still
    /// reads (it then showed whatever reused the memory, the element it had just been rebound
    /// to). The ownership moves to a remaining alias instead, as `unset` of a reference does.
    pub fn rebind_reference_respecting_peers(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
    ) -> Option<RuntimeCellHandle> {
        let name = name.into();
        let mut transferred = false;
        if let Some(entry) = self.entries.get(&name).copied() {
            let flags = entry.flags();
            if flags.is_visible()
                && flags.by_ref
                && flags.ownership == ScopeCellOwnership::Owned
                && entry.cell() != cell
            {
                if let Some(peer) = self.reference_peer(&name) {
                    let old_cell = entry.cell();
                    self.bump_generation();
                    let generation = self.generation;
                    if let Some(peer_entry) = self.entries.get_mut(&peer) {
                        *peer_entry =
                            ScopeEntry::reference(old_cell, ScopeCellOwnership::Owned, generation);
                        transferred = true;
                    }
                }
            }
        }
        self.bump_generation();
        let previous = self.entries.insert(
            name,
            ScopeEntry::reference(cell, ownership, self.generation),
        );
        if transferred {
            None
        } else {
            owned_cell_except(previous, cell)
        }
    }

    /// Records the caller-side storage target for one by-reference local variable.
    pub fn set_reference_target(&mut self, name: impl Into<String>, target: EvalReferenceTarget) {
        self.reference_targets.insert(name.into(), target);
    }

    /// Removes the persistent caller-side target associated with one local reference.
    pub fn remove_reference_target(&mut self, name: &str) -> Option<EvalReferenceTarget> {
        self.reference_targets.remove(name)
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
        let transferred = self.hand_ownership_to_peer(&name, None);
        let previous = self
            .entries
            .insert(name, ScopeEntry::unset(self.generation));
        if transferred {
            None
        } else {
            owned_cell(previous)
        }
    }

    /// Marks a variable as unset while preserving ownership for remaining references.
    pub fn unset_respecting_references(
        &mut self,
        name: impl Into<String>,
    ) -> Option<RuntimeCellHandle> {
        let name = name.into();
        self.native_storage_types.remove(&name);
        if self.aot_visible_names.contains(&name) { self.native_detached_names.insert(name.clone()); }
        let Some(entry) = self.entries.get(&name).copied() else {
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
        self.entries.get(name).copied()
    }

    /// Returns another visible name that is a PHP reference to the same storage as `name`
    /// (`$b = &$a` makes each the other's peer), the smallest one for determinism.
    pub fn reference_peer(&self, name: &str) -> Option<String> {
        let entry = self.entries.get(name).copied()?;
        if !entry.flags().is_visible() || !entry.flags().by_ref {
            return None;
        }
        let cell = entry.cell();
        self.entries
            .iter()
            .filter(|(other, other_entry)| {
                other.as_str() != name
                    && other_entry.flags().is_visible()
                    && other_entry.flags().by_ref
                    && other_entry.cell() == cell
            })
            .map(|(other, _)| other.clone())
            .min()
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
            .filter_map(|name| self.visible_cell(name))
            .collect()
    }

    /// Returns every visible variable with its cell, oldest binding first (ties by name).
    pub fn visible_entries_in_binding_order(&self) -> Vec<(String, RuntimeCellHandle)> {
        let mut entries: Vec<(u64, &String, RuntimeCellHandle)> = self
            .entries
            .iter()
            .filter(|(_, entry)| entry.flags().is_visible())
            .map(|(name, entry)| (entry.generation(), name, entry.cell()))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        entries
            .into_iter()
            .map(|(_, name, cell)| (name.clone(), cell))
            .collect()
    }

    /// Returns true when the scope contains a visible value for the named variable.
    pub fn contains_visible(&self, name: &str) -> bool {
        self.visible_cell(name).is_some()
    }

    /// Borrows scope entries without allocating or changing their ownership and reference flags.
    pub(crate) fn entries_iter(&self) -> impl Iterator<Item = (&str, ScopeEntry)> {
        self.entries.iter().map(|(name, entry)| (name.as_str(), *entry))
    }

    /// Returns visible scope entries in stable variable-name order.
    pub(crate) fn visible_entries(&self) -> Vec<(String, RuntimeCellHandle)> {
        let mut entries = self
            .entries
            .iter()
            .filter_map(|(name, entry)| {
                entry
                    .flags()
                    .is_visible()
                    .then_some((name.clone(), entry.cell()))
            })
            .collect::<Vec<_>>();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    /// Marks a variable name as an alias to the eval context's global scope.
    /// Binds one name to a per-function `static` slot for later reads and writes.
    pub fn mark_static_alias(&mut self, name: impl Into<String>, slot: impl Into<String>) {
        self.static_aliases.insert(name.into(), slot.into());
    }

    /// Returns the static slot key a name is bound to.
    pub fn static_alias_slot(&self, name: &str) -> Option<&str> {
        self.static_aliases.get(name).map(String::as_str)
    }

    /// Removes one static binding, which `unset($x)` does to the local name only.
    pub fn clear_static_alias(&mut self, name: &str) {
        self.static_aliases.remove(name);
    }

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

/// Hands out a fresh scope id and records it as live.
fn register_live_scope() -> u64 {
    let id = NEXT_SCOPE_ID.fetch_add(1, Ordering::Relaxed);
    let _ = LIVE_SCOPE_IDS.try_with(|ids| ids.borrow_mut().insert(id));
    id
}

impl Drop for ElephcEvalScope {
    fn drop(&mut self) {
        let _ = LIVE_SCOPE_IDS.try_with(|ids| ids.borrow_mut().remove(&self.id));
    }
}
