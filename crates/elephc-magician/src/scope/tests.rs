//! Purpose:
//! Unit tests for scope visibility, ownership, references, aliases, generations,
//! dirty markers, unset behavior, and draining.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - Fake cell pointers are compared as opaque handles and never dereferenced.

use super::*;

/// A separate lease for the same cell remains owned when another scope name is removed.
#[test]
fn unsetting_reference_retires_its_independent_lease_when_alias_already_owns() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    for name in ["source", "other"] {
        assert!(scope.set_reference(name, name, cell, ScopeCellOwnership::Owned).is_empty());
    }
    let retired = scope.unset_respecting_references("source").unwrap();
    assert_eq!(retired, cell);
    assert!(!retired.is_borrowed());
    assert_eq!(scope.visible_cell("source"), None);
    assert_eq!(scope.visible_cell("other"), Some(cell));
    let mut remaining = scope.drain_owned_cells().into_iter();
    assert_eq!(remaining.next(), Some(cell));
    assert_eq!(remaining.next(), None);
}

/// Rebinding an unset native name preserves its detachment until the next native snapshot.
#[test]
fn native_name_detachment_survives_rebinding() {
    let mut scope = ElephcEvalScope::new();
    let original = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    let replacement = RuntimeCellHandle::from_raw(2usize as *mut crate::value::RuntimeCell);
    scope.set_from_aot("node", original, ScopeCellOwnership::Borrowed);
    scope.unset_respecting_references("node");
    scope.set("node", replacement, ScopeCellOwnership::Borrowed);
    assert_eq!(scope.visible_cell("node"), Some(replacement));
    assert!(scope.native_name_detached("node"));
    scope.clear_native_name_detachment("node");
    assert!(!scope.native_name_detached("node"));
}

/// Snapshot import keeps other pending writes, while mutation, replacement and unset become dirty.
#[test]
fn clean_native_snapshots_preserve_other_writes_and_observe_all_binding_changes() {
    let mut scope = ElephcEvalScope::new();
    let first = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    let second = RuntimeCellHandle::from_raw(2usize as *mut crate::value::RuntimeCell);
    scope.set("pending", first, ScopeCellOwnership::Borrowed);
    scope.set_from_aot("native", first, ScopeCellOwnership::Borrowed);
    scope.mark_name_clean("native");
    assert_eq!(scope.dirty_names(), vec!["pending"]);
    scope.mark_reference_changed("native");
    assert!(scope.entry("native").unwrap().flags().dirty);
    scope.mark_name_clean("native");
    scope.set("native", second, ScopeCellOwnership::Borrowed);
    assert!(scope.entry("native").unwrap().flags().dirty);
    scope.mark_name_clean("native");
    scope.unset("native");
    assert!(scope.entry("native").unwrap().flags().dirty);
    assert!(!scope.entry("native").unwrap().flags().is_visible());
}

/// Releases native copies while retaining the only lease of any eval-only reference.
#[test]
fn reloaded_native_locals_leave_eval_only_owners_live() {
    let mut scope = ElephcEvalScope::new();
    let shared = RuntimeCellHandle::from_raw(8usize as *mut crate::value::RuntimeCell);
    let mirror = RuntimeCellHandle::from_raw(16usize as *mut crate::value::RuntimeCell);
    scope.set_from_aot("native", shared, ScopeCellOwnership::Owned);
    scope.set_from_aot("mirror", mirror, ScopeCellOwnership::Owned);
    assert!(scope.set_reference("alias", "native", shared, ScopeCellOwnership::Borrowed).is_empty());

    let retired = scope.take_reloaded_native_snapshots();
    assert_eq!(retired.iter().collect::<Vec<_>>(), vec![mirror]);
    assert!(scope.entry("native").is_none());
    assert!(scope.entry("mirror").is_none());
    assert_eq!(scope.unset_respecting_references("alias"), Some(shared));
}

/// Plain native snapshots retire in publication order and leave interpreted locals alone.
#[test]
fn reloaded_plain_snapshots_follow_generation_order() {
    let mut scope = ElephcEvalScope::new();
    let first = RuntimeCellHandle::from_raw(8usize as *mut crate::value::RuntimeCell);
    let second = RuntimeCellHandle::from_raw(16usize as *mut crate::value::RuntimeCell);
    let local = RuntimeCellHandle::from_raw(24usize as *mut crate::value::RuntimeCell);
    scope.set_from_aot("z", first, ScopeCellOwnership::Owned);
    scope.set_from_aot("a", second, ScopeCellOwnership::Owned);
    scope.set("local", local, ScopeCellOwnership::Borrowed);

    let retired = scope.take_reloaded_native_snapshots();
    assert_eq!(retired.iter().collect::<Vec<_>>(), vec![first, second]);
    assert!(scope.entry("z").is_none());
    assert!(scope.entry("a").is_none());
    assert_eq!(scope.visible_cell("local"), Some(local));
}

/// A retired native name stays invisible and reuses its key when imported again.
#[test]
fn reloaded_native_snapshot_reuses_the_hidden_key() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(8usize as *mut crate::value::RuntimeCell);
    scope.set_from_aot("native", cell, ScopeCellOwnership::Owned);
    let key = scope.entries.get_key_value("native").unwrap().0.as_ptr();

    let mut retired = scope.take_reloaded_native_snapshots();
    assert_eq!(retired.pop(), Some(cell));
    assert!(retired.is_empty());
    assert!(scope.entry("native").is_none());
    assert_eq!(scope.entries_iter().count(), 0);
    assert!(scope.dirty_names().is_empty());
    assert!(scope.take_reloaded_native_snapshots().is_empty());

    assert!(scope.set_from_aot("native", cell, ScopeCellOwnership::Owned).is_none());
    assert_eq!(scope.entries.get_key_value("native").unwrap().0.as_ptr(), key);
    assert_eq!(scope.take_native_snapshot("native"), Some(cell));
    assert!(scope.entry("native").is_none());
}

/// Verifies setting a variable records a visible dirty runtime-cell handle.
#[test]
fn set_records_visible_dirty_cell() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    let old = scope.set("x", cell, ScopeCellOwnership::Borrowed);

    let entry = scope.entry("x").expect("entry must exist");
    assert_eq!(old, None);
    assert_eq!(entry.cell(), cell);
    assert!(entry.flags().is_visible());
    assert!(entry.flags().dirty);
    assert_eq!(entry.generation(), 1);
    assert_eq!(scope.visible_cell("x"), Some(cell));
}

/// Verifies only generated-code synchronized names participate in AOT escape validation.
#[test]
fn aot_visible_cells_exclude_interpreter_only_locals() {
    let mut scope = ElephcEvalScope::new();
    let native = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    let interpreter_only =
        RuntimeCellHandle::from_raw(2usize as *mut crate::value::RuntimeCell);

    scope.set_from_aot("native", native, ScopeCellOwnership::Borrowed);
    scope.set(
        "interpreter_only",
        interpreter_only,
        ScopeCellOwnership::Borrowed,
    );

    assert_eq!(scope.aot_visible_cells(), vec![native]);
}

/// Republishing a synchronized address retires exactly the previous scope-owned lease.
#[test]
fn aot_sync_retires_the_prior_scope_lease_for_identical_cells() {
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    for previous in [ScopeCellOwnership::Borrowed, ScopeCellOwnership::Owned] {
        for incoming in [ScopeCellOwnership::Borrowed, ScopeCellOwnership::Owned] {
            let mut scope = ElephcEvalScope::new();
            scope.set("value", cell, previous);
            let replaced = scope.set_from_aot("value", cell, incoming);
            assert_eq!(replaced, (previous == ScopeCellOwnership::Owned).then_some(cell));
            assert_eq!(scope.entry("value").unwrap().flags().ownership, incoming);
            assert_eq!(scope.aot_visible_cells(), vec![cell]);
        }
    }
}

/// Verifies unsetting a variable creates a dirty marker that is not visible.
#[test]
fn unset_records_missing_dirty_marker() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    scope.set("x", cell, ScopeCellOwnership::Borrowed);
    scope.mark_all_clean();
    let old = scope.unset("x");

    let entry = scope.entry("x").expect("unset marker must exist");
    assert_eq!(old, None);
    assert!(entry.flags().unset);
    assert!(!entry.flags().is_visible());
    assert!(entry.flags().dirty);
    assert_eq!(scope.visible_cell("x"), None);
    assert_eq!(scope.dirty_names(), vec!["x"]);
}

/// Verifies replacing an owned entry returns the old cell for release.
#[test]
fn set_returns_replaced_owned_cell() {
    let mut scope = ElephcEvalScope::new();
    let old_cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    let new_cell = RuntimeCellHandle::from_raw(2usize as *mut crate::value::RuntimeCell);

    scope.set("x", old_cell, ScopeCellOwnership::Owned);
    let replaced = scope.set("x", new_cell, ScopeCellOwnership::Owned);

    assert_eq!(replaced, Some(old_cell));
    assert_eq!(scope.visible_cell("x"), Some(new_cell));
}

/// Verifies replacing an owned entry with the same cell does not release it.
#[test]
fn set_does_not_return_same_owned_cell() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);

    scope.set("x", cell, ScopeCellOwnership::Owned);
    let replaced = scope.set("x", cell, ScopeCellOwnership::Owned);

    assert_eq!(replaced, None);
}

/// Verifies AOT synchronization releases a same-cell owner when the scope starts borrowing it.
#[test]
fn set_from_aot_returns_same_cell_when_dropping_scope_ownership() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    scope.set("x", cell, ScopeCellOwnership::Owned);

    let replaced = scope
        .set_from_aot("x", cell.borrowed(), ScopeCellOwnership::Borrowed)
        .expect("the previous scope owner must be returned");

    assert_eq!(replaced, cell);
    assert!(!replaced.is_borrowed());
    assert_eq!(scope.visible_cell("x"), Some(cell));
    assert_eq!(
        scope.entry("x").expect("x").flags().ownership,
        ScopeCellOwnership::Borrowed
    );
    assert_eq!(
        scope.set_from_aot("x", cell.borrowed(), ScopeCellOwnership::Borrowed),
        None
    );
}

/// Verifies reference binding points two variable names at one runtime cell.
#[test]
fn set_reference_binds_names_to_source_cell() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);

    scope.set("source", cell, ScopeCellOwnership::Owned);
    let replaced = scope.set_reference(
        "alias",
        "source",
        RuntimeCellHandle::from_raw(std::ptr::null_mut()),
        ScopeCellOwnership::Owned,
    );

    let source = scope.entry("source").expect("source entry should exist");
    let alias = scope.entry("alias").expect("alias entry should exist");
    assert!(replaced.is_empty());
    assert_eq!(source.cell(), cell);
    assert_eq!(alias.cell(), cell);
    assert!(source.flags().by_ref);
    assert!(alias.flags().by_ref);
    assert_eq!(source.flags().ownership, ScopeCellOwnership::Owned);
    assert_eq!(alias.flags().ownership, ScopeCellOwnership::Borrowed);
}

/// Verifies writing through one reference alias updates every alias in the group.
#[test]
fn set_respecting_references_updates_alias_group() {
    let mut scope = ElephcEvalScope::new();
    let old_cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    let new_cell = RuntimeCellHandle::from_raw(2usize as *mut crate::value::RuntimeCell);
    scope.set("source", old_cell, ScopeCellOwnership::Owned);
    assert!(scope.set_reference(
        "alias",
        "source",
        RuntimeCellHandle::from_raw(std::ptr::null_mut()),
        ScopeCellOwnership::Owned,
    ).is_empty());

    let replaced =
        scope.set_respecting_references("alias", new_cell, ScopeCellOwnership::Owned);

    assert_eq!(replaced.iter().collect::<Vec<_>>(), vec![old_cell]);
    assert_eq!(scope.visible_cell("source"), Some(new_cell));
    assert_eq!(scope.visible_cell("alias"), Some(new_cell));
    assert_eq!(
        scope.entry("alias").expect("alias").flags().ownership,
        ScopeCellOwnership::Owned
    );
    assert_eq!(
        scope.entry("source").expect("source").flags().ownership,
        ScopeCellOwnership::Borrowed
    );
}

/// Verifies unsetting an owned alias transfers ownership to a remaining reference.
#[test]
fn unset_respecting_references_transfers_owned_cell() {
    let mut scope = ElephcEvalScope::new();
    let cell = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    scope.set("source", cell, ScopeCellOwnership::Owned);
    assert!(scope.set_reference(
        "alias",
        "source",
        RuntimeCellHandle::from_raw(std::ptr::null_mut()),
        ScopeCellOwnership::Owned,
    ).is_empty());
    assert!(scope
        .set_respecting_references("alias", cell, ScopeCellOwnership::Owned)
        .is_empty());

    let replaced = scope.unset_respecting_references("alias");

    assert_eq!(replaced, None);
    assert!(scope.entry("alias").expect("alias").flags().unset);
    assert_eq!(
        scope.entry("source").expect("source").flags().ownership,
        ScopeCellOwnership::Owned
    );
}

/// Verifies local aliases can point at differently named globals.
#[test]
fn global_alias_to_records_target_name() {
    let mut scope = ElephcEvalScope::new();

    scope.mark_global_alias_to("alias", "source");

    assert!(scope.is_global_alias("alias"));
    assert_eq!(scope.global_alias_target("alias"), Some("source"));
    assert_eq!(scope.global_alias_target("source"), None);
}

/// Marks every local reference alias dirty while keeping exactly one owner for the group.
#[test]
fn reference_mutation_preserves_alias_ownership() {
    let mut scope = ElephcEvalScope::new();
    let value = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    scope.set("value", value, ScopeCellOwnership::Owned);
    assert!(scope
        .set_reference("alias", "value", value, ScopeCellOwnership::Owned)
        .is_empty());
    let owned_before = ["value", "alias"].map(|name| scope.entry(name).unwrap().flags().ownership);
    scope.mark_all_clean();
    scope.mark_reference_changed("alias");
    for (name, ownership) in ["value", "alias"].into_iter().zip(owned_before) {
        let entry = scope.entry(name).unwrap();
        assert!(entry.flags().dirty);
        assert_eq!(entry.flags().ownership, ownership);
    }
    assert_eq!(
        scope.drain_owned_cells().iter().collect::<Vec<_>>(),
        vec![value],
    );
}

/// Verifies draining a scope returns only visible owned cells.
#[test]
fn drain_owned_cells_returns_visible_owned_entries() {
    let mut scope = ElephcEvalScope::new();
    let owned = RuntimeCellHandle::from_raw(1usize as *mut crate::value::RuntimeCell);
    let borrowed = RuntimeCellHandle::from_raw(2usize as *mut crate::value::RuntimeCell);
    scope.set("owned", owned, ScopeCellOwnership::Owned);
    scope.set("borrowed", borrowed, ScopeCellOwnership::Borrowed);
    scope.unset("borrowed");

    let drained = scope.drain_owned_cells();

    assert_eq!(drained.iter().collect::<Vec<_>>(), vec![owned]);
    assert!(scope.entry("owned").is_none());
    assert!(scope.entry("borrowed").is_none());
}
