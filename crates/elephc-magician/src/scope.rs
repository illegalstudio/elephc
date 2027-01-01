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

use std::collections::{HashMap, HashSet};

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
    /// When each name first entered the scope, which is PHP's variable order.
    positions: HashMap<String, usize>,
    local_types: HashMap<String, crate::eval_ir::EvalParameterType>,
    native_storage_types: HashMap<String, crate::eval_ir::EvalParameterType>,
    /// Names that alias a typed compiled property, until the property lets the reference go.
    native_property_contracts: HashMap<String, crate::context::EvalPropertyBinding>,
    native_detached_names: HashSet<String>,
    /// Native slots to update when their flushed value is displaced during an eval.
    native_owners: HashMap<String, EvalNativeOwner>,
    native_aliases: Vec<(usize, String)>,
    /// Reference variables bound to a `global` of the same function for one fragment.
    native_global_links: Vec<String>,
    aot_visible_names: HashSet<String>,
    global_aliases: HashMap<String, String>,
    reference_targets: HashMap<String, EvalReferenceTarget>,
    generation: u64,
    /// Set in a generator body's scope: what its activation pushed, for `yield` to set aside.
    generator_depths: Option<crate::context::EvalActivationDepths>,
    /// Set in a generator body's scope: the `strict_types` mode of whoever resumed it last.
    generator_resumer_strict_types: Option<bool>,
}

impl ElephcEvalScope {
    /// Creates an empty materialized activation scope.
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            positions: HashMap::new(),
            local_types: HashMap::new(),
            native_storage_types: HashMap::new(),
            native_property_contracts: HashMap::new(),
            native_detached_names: HashSet::new(),
            native_owners: HashMap::new(),
            native_aliases: Vec::new(),
            native_global_links: Vec::new(),
            aot_visible_names: HashSet::new(),
            global_aliases: HashMap::new(),
            reference_targets: HashMap::new(),
            generation: 0,
            generator_depths: None,
            generator_resumer_strict_types: None,
        }
    }

    /// Marks this as a generator body's scope.
    pub(crate) fn set_generator_depths(&mut self, depths: crate::context::EvalActivationDepths) {
        self.generator_depths = Some(depths);
    }

    /// Returns what a generator body's activation pushed.
    pub(crate) fn generator_depths(&self) -> Option<crate::context::EvalActivationDepths> {
        self.generator_depths
    }

    /// Records the `strict_types` mode of whoever resumed this generator body.
    pub(crate) fn set_generator_resumer_strict_types(&mut self, strict: bool) {
        self.generator_resumer_strict_types = Some(strict);
    }

    /// Returns the mode of a generator body's last resumer, `None` outside a generator.
    pub(crate) fn generator_resumer_strict_types(&self) -> Option<bool> {
        self.generator_resumer_strict_types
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
        self.native_property_contracts.remove(&name);
        if let Some(ty) = ty { self.native_storage_types.insert(name, ty); }
    }

    /// Records that `name` aliases a typed compiled property until eval unsets it.
    pub(crate) fn set_native_property_contract(&mut self, name: String, binding: crate::context::EvalPropertyBinding) {
        self.native_property_contracts.insert(name, binding);
    }

    /// Records the runtime cell of the contract `name` already carries.
    pub(crate) fn set_native_property_cell(&mut self, name: &str, cell: usize) {
        if let Some(binding) = self.native_property_contracts.get_mut(name) {
            binding.cell = cell;
        }
    }

    /// Returns the typed property `name`, or a name sharing its eval reference group, aliases.
    pub(crate) fn native_property_contract(&self, name: &str) -> Option<crate::context::EvalPropertyBinding> {
        if let Some(contract) = self.native_property_contracts.get(name) {
            return Some(contract.clone());
        }
        let entry = self.entry(name).filter(|entry| entry.flags().is_visible() && entry.flags().by_ref)?;
        self.native_property_contracts.iter()
            .find(|(alias, _)| self.entry(alias).is_some_and(|alias| {
                alias.flags().is_visible() && alias.flags().by_ref && alias.cell() == entry.cell()
            }))
            .map(|(_, contract)| contract.clone())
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

    /// Stores an entry, keeping the position its name took when it first appeared.
    fn insert_entry(&mut self, name: impl Into<String>, mut entry: ScopeEntry) -> Option<ScopeEntry> {
        let name = name.into();
        // A PHP variable holds an ordinary string, so `$a[$k]` normalizes it as PHP does.
        // Hidden slots keep a collected argument name's mark for the write that follows.
        if !name.starts_with('\0') {
            entry.cell = entry.cell.unnamed();
        }
        if !self.positions.contains_key(&name) {
            self.positions.insert(name.clone(), self.positions.len());
        }
        if !self.native_owners.is_empty() {
            let next = entry.flags().is_visible().then_some(entry.cell());
            self.retire_native_owner(&name, next);
        }
        self.entries.insert(name, entry)
    }

    /// Makes `name` a PHP reference to any earlier name flushed from the same native reference
    /// cell, so writes inside the fragment reach every alias. Returns the displaced owners.
    pub(crate) fn bind_native_alias(&mut self, name: String, cell: usize) -> Vec<RuntimeCellHandle> {
        if self.visible_cell(&name).is_none() {
            return Vec::new();
        }
        let source = self.native_aliases.iter()
            .find(|(alias_cell, _)| *alias_cell == cell)
            .map(|(_, source)| source.clone());
        let shared = source.and_then(|source| Some((self.visible_cell(&source)?, source)));
        self.native_aliases.push((cell, name.clone()));
        let Some((current, source)) = shared else { return Vec::new(); };
        let mut replaced =
            self.set_reference(name, source, current, ScopeCellOwnership::Borrowed);
        replaced.extend(self.keep_one_alias_owner(current));
        replaced
    }

    /// Leaves one owner among the references to `cell`, preferring a variable only eval() has
    /// because it outlives the reload, and returns the other leases.
    fn keep_one_alias_owner(&mut self, cell: RuntimeCellHandle) -> Vec<RuntimeCellHandle> {
        let mut owners: Vec<String> = self.entries.iter()
            .filter(|(_, entry)| {
                entry.flags().is_visible() && entry.flags().by_ref && entry.cell() == cell
                    && entry.flags().ownership == ScopeCellOwnership::Owned
            })
            .map(|(name, _)| name.clone())
            .collect();
        owners.sort_by_key(|name| self.native_aliases.iter().any(|(_, native)| native == name));
        owners.into_iter().skip(1).map(|name| {
            let entry = ScopeEntry::reference(cell, ScopeCellOwnership::Borrowed, self.generation);
            self.entries.insert(name, entry);
            cell
        }).collect()
    }

    /// Moves the ownership of a reference `name` is about to leave to another of its aliases, so
    /// rebinding one name does not release the value the others still read.
    pub(crate) fn hand_over_alias_ownership(&mut self, name: &str) {
        let Some(entry) = self.entries.get(name).copied().filter(|entry| {
            entry.flags().is_visible() && entry.flags().by_ref
                && entry.flags().ownership == ScopeCellOwnership::Owned
        }) else { return; };
        let cell = entry.cell();
        let heir = self.entries.iter()
            .filter(|(other, alias)| other.as_str() != name && alias.flags().is_visible()
                && alias.flags().by_ref && alias.cell() == cell)
            .map(|(other, _)| other.clone())
            .min();
        let Some(heir) = heir else { return; };
        self.entries.insert(heir, ScopeEntry::reference(cell, ScopeCellOwnership::Owned, self.generation));
        self.entries.insert(name.to_string(),
            ScopeEntry::reference(cell, ScopeCellOwnership::Borrowed, self.generation));
    }

    /// Drops the borrowed alias entries once generated code has reloaded them: the next flush
    /// publishes them again, and a borrow must not outlive the entry that owns its cell.
    pub(crate) fn release_native_aliases(&mut self) {
        for (_, name) in std::mem::take(&mut self.native_aliases) {
            let borrowed = self.entries.get(&name).is_some_and(|entry| {
                entry.flags().is_visible() && entry.flags().by_ref
                    && entry.flags().ownership == ScopeCellOwnership::Borrowed
            });
            if borrowed {
                self.entries.remove(&name);
            }
        }
    }

    /// Makes the reference variable `name` read and write the global it is bound to. Returns the
    /// flushed value it no longer holds.
    pub(crate) fn link_native_global(&mut self, name: String, global: String) -> Option<RuntimeCellHandle> {
        if self.visible_cell(&name).is_none() {
            return None;
        }
        let previous = self.unset(name.clone());
        self.native_detached_names.remove(&name);
        self.mark_global_alias_to(name.clone(), global);
        self.native_global_links.push(name);
        previous
    }

    /// Ends the global links before the reload, publishing each global's value under the
    /// reference variable's own name. `globals` is the scope that holds the globals.
    pub(crate) fn unlink_native_globals(&mut self, globals: &[(String, Option<RuntimeCellHandle>)]) {
        for (name, cell) in globals {
            self.clear_global_alias(name);
            if let Some(cell) = cell {
                self.set(name.clone(), *cell, ScopeCellOwnership::Borrowed);
            }
        }
        self.native_global_links.clear();
    }

    /// Lists the linked reference variables with the global each one reads.
    pub(crate) fn native_global_links(&self) -> Vec<(String, String)> {
        self.native_global_links.iter()
            .filter_map(|name| Some((name.clone(), self.global_alias_target(name)?.to_string())))
            .collect()
    }

    /// Records that a flushed native name left its former cell for another reference.
    pub(crate) fn detach_native_name(&mut self, name: &str) {
        // Rebinding a name leaves the value of its former binding where native code holds it.
        self.native_owners.remove(name);
        if self.aot_visible_names.contains(name) {
            self.native_detached_names.insert(name.to_string());
        }
    }

    /// Returns the flushed native variables that are now PHP references, in a stable order.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn native_reference_names(&self) -> Vec<String> {
        // An untouched compiled alias is already a reference native code holds. A fragment that
        // binds another name to it publishes that name, which promotes the whole group.
        let native = |name: &String| {
            !self.native_detached_names.contains(name)
                && self.native_aliases.iter().any(|(_, alias)| alias == name)
        };
        // A variable the fragment made a reference to one of them has no native slot to keep
        // them together, so that group is published too.
        let untouched_alias = |name: &String| {
            native(name) && self.entries.get(name).is_some_and(|alias| {
                self.entries.iter().all(|(other, entry)| {
                    !entry.flags().is_visible() || !entry.flags().by_ref
                        || entry.cell() != alias.cell() || native(other)
                })
            })
        };
        let mut names = self.aot_visible_names.iter()
            .filter(|name| !untouched_alias(name))
            .filter(|name| self.entries.get(*name).is_some_and(|entry| {
                entry.flags().is_visible() && entry.flags().by_ref
            }))
            .cloned()
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    /// Records the native slot that shares the value just flushed under `name`.
    pub(crate) fn set_native_owner(&mut self, name: String, owner: EvalNativeOwner) {
        self.native_owners.insert(name, owner);
    }

    /// Forgets every native slot, before generated code reloads them.
    pub(crate) fn clear_native_owners(&mut self) {
        self.native_owners.clear();
    }

    /// Hands a native slot its variable's new value, or null, when the flushed one is displaced.
    ///
    /// A slot that received a new value holds it like the flushed one, so it stays registered
    /// and a later write or `unset()` releases that value too.
    fn retire_native_owner(&mut self, name: &str, next: Option<RuntimeCellHandle>) {
        let Some(held) = self.visible_cell(name) else { return; };
        if next == Some(held) {
            return;
        }
        if let Some(owner) = self.native_owners.remove(name) {
            if next.is_some() || !owner.shared {
                (owner.replace)(owner.slot, next);
            }
            if next.is_some() {
                self.native_owners.insert(name.to_string(), owner);
            }
        }
    }

    /// Stores or replaces a named variable with a runtime cell handle.
    pub fn set(
        &mut self,
        name: impl Into<String>,
        cell: RuntimeCellHandle,
        ownership: ScopeCellOwnership,
    ) -> Option<RuntimeCellHandle> {
        self.bump_generation();
        let previous = self.insert_entry(
            name.into(),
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
        self.aot_visible_names.insert(name.clone());
        self.native_owners.remove(&name);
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
        let Some(entry) = self.entries.get(&name).copied() else {
            return self.set(name, cell, ownership).into_iter().collect();
        };
        if !entry.flags().is_visible() || !entry.flags().by_ref {
            return self.set(name, cell, ownership).into_iter().collect();
        }

        self.bump_generation();
        let old_cell = entry.cell();
        if !self.native_owners.is_empty() {
            let aliases: Vec<String> = self.entries.iter()
                .filter(|(_, alias)| alias.flags().is_visible() && alias.flags().by_ref && alias.cell() == old_cell)
                .map(|(alias, _)| alias.clone())
                .collect();
            for alias in aliases {
                self.retire_native_owner(&alias, Some(cell));
            }
        }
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
            let previous = self.insert_entry(
                source,
                ScopeEntry::reference(cell, source_ownership, self.generation),
            );
            return owned_cell_except(previous, cell).into_iter().collect();
        }

        // One box flushed under both names carries one lease for each, and only one stays.
        let target_lease = self.entries.get(&target).is_some_and(|entry| {
            entry.flags().is_visible() && entry.cell() == cell
                && entry.flags().ownership == ScopeCellOwnership::Owned
        });
        let duplicate = target_lease && source_ownership == ScopeCellOwnership::Owned;
        let source_ownership =
            if target_lease { ScopeCellOwnership::Owned } else { source_ownership };
        let previous_source = self.insert_entry(
            source,
            ScopeEntry::reference(cell, source_ownership, self.generation),
        );
        let previous_target = self.insert_entry(
            target,
            ScopeEntry::reference(cell, ScopeCellOwnership::Borrowed, self.generation),
        );
        let mut replaced = owned_cells_except([previous_source, previous_target], cell);
        if duplicate {
            replaced.push(cell);
        }
        replaced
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
        self.native_property_contracts.remove(&name);
        if self.aot_visible_names.contains(&name) { self.native_detached_names.insert(name.clone()); }
        self.reference_targets.remove(&name);
        let previous = self.insert_entry(name, ScopeEntry::unset(self.generation));
        owned_cell(previous)
    }

    /// Marks a variable as unset while preserving ownership for remaining references.
    pub fn unset_respecting_references(
        &mut self,
        name: impl Into<String>,
    ) -> Option<RuntimeCellHandle> {
        let name = name.into();
        self.native_storage_types.remove(&name);
        self.native_property_contracts.remove(&name);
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
        let previous = self.insert_entry(name, ScopeEntry::unset(self.generation));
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

    /// Returns true when the scope contains a visible value for the named variable.
    pub fn contains_visible(&self, name: &str) -> bool {
        self.visible_cell(name).is_some()
    }

    /// Borrows scope entries without allocating or changing their ownership and reference flags.
    pub(crate) fn entries_iter(&self) -> impl Iterator<Item = (&str, ScopeEntry)> {
        self.entries.iter().map(|(name, entry)| (name.as_str(), *entry))
    }

    /// Returns visible scope entries in the order their names first appeared, as PHP lists them.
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
        entries.sort_by_key(|(name, _)| self.positions.get(name).copied());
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

    /// Returns the flushed native variables bound to a `global` under another name, with targets.
    ///
    /// A `global` statement's own name is never flushed, so these are references the fragment made.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn native_global_aliases(&self) -> Vec<(String, String)> {
        let mut aliases = self.global_aliases.iter()
            .filter(|(name, target)| name != target && self.aot_visible_names.contains(*name))
            .map(|(name, target)| (name.clone(), target.clone()))
            .collect::<Vec<_>>();
        aliases.sort();
        aliases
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
        self.native_owners.clear();
        self.native_aliases.clear();
        self.reference_targets.clear();
        self.positions.clear();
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

/// A native local or global slot that still holds the value generated code flushed into a
/// scope. `replace` drops that hold once the interpreter displaces the value, so PHP's
/// last reference ends where PHP ends it rather than when native code reloads.
#[derive(Clone, Copy)]
pub(crate) struct EvalNativeOwner {
    pub(crate) slot: usize,
    /// The slot is a reference cell that other names read, so `unset()` must leave it alone.
    pub(crate) shared: bool,
    pub(crate) replace: fn(usize, Option<RuntimeCellHandle>),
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
