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
    scope.set_reference(
        "alias",
        "source",
        RuntimeCellHandle::from_raw(std::ptr::null_mut()),
        ScopeCellOwnership::Owned,
    );

    let replaced =
        scope.set_respecting_references("alias", new_cell, ScopeCellOwnership::Owned);

    assert_eq!(replaced, vec![old_cell]);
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
    scope.set_reference(
        "alias",
        "source",
        RuntimeCellHandle::from_raw(std::ptr::null_mut()),
        ScopeCellOwnership::Owned,
    );
    scope.set_respecting_references("alias", cell, ScopeCellOwnership::Owned);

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
    scope.set_reference("alias", "value", value, ScopeCellOwnership::Owned);
    let owned_before = ["value", "alias"].map(|name| scope.entry(name).unwrap().flags().ownership);
    scope.mark_all_clean();
    scope.mark_reference_changed("alias");
    for (name, ownership) in ["value", "alias"].into_iter().zip(owned_before) {
        let entry = scope.entry(name).unwrap();
        assert!(entry.flags().dirty);
        assert_eq!(entry.flags().ownership, ownership);
    }
    assert_eq!(scope.drain_owned_cells(), vec![value]);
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

    assert_eq!(drained, vec![owned]);
    assert!(scope.entry("owned").is_none());
    assert!(scope.entry("borrowed").is_none());
}

/// A bound scope reads, writes and unsets compiled storage in place, seeing outside changes.
#[test]
fn bound_program_globals_share_compiled_storage() {
    let cell = |address: usize| address as *mut crate::value::RuntimeCell;
    let (mut value, mut written) = (cell(1), 1u64);
    let name = "q";
    let table = [NativeGlobalRow {
        name_ptr: name.as_ptr(), name_len: name.len() as u64, value: &mut value, written: &mut written,
    }];
    let (value, written) = (table[0].value, table[0].written);
    let mut scope = ElephcEvalScope::new();
    assert!(unsafe { scope.bind_native_globals(table.as_ptr(), table.len()) });
    assert_eq!(scope.visible_cell("q"), Some(RuntimeCellHandle::from_raw(cell(1))));

    unsafe { *value = cell(2) };
    assert_eq!(scope.visible_cell("q"), Some(RuntimeCellHandle::from_raw(cell(2))));
    assert_eq!(scope.visible_entries(), vec![("q".to_string(), RuntimeCellHandle::from_raw(cell(2)))]);

    let replaced = scope.set("q", RuntimeCellHandle::from_raw(cell(3)), ScopeCellOwnership::Owned);
    assert_eq!(replaced, Some(RuntimeCellHandle::from_raw(cell(2))));
    assert_eq!(unsafe { *value }, cell(3));
    assert!(scope.dirty_names().is_empty(), "compiled storage needs no write-back");

    assert_eq!(scope.unset("q"), Some(RuntimeCellHandle::from_raw(cell(3))));
    assert_eq!(unsafe { (*value, *written) }, (std::ptr::null_mut(), 0));
    assert_eq!(scope.visible_cell("q"), None);

    unsafe { (*value, *written) = (cell(4), 1) };
    assert_eq!(scope.visible_cell("q"), Some(RuntimeCellHandle::from_raw(cell(4))));
}

/// Compiled code republishing the cell it read keeps an unset name unset.
#[test]
fn republishing_a_program_global_does_not_define_it() {
    let (mut value, mut written) = (std::ptr::null_mut(), 0u64);
    let name = "gone";
    let table = [NativeGlobalRow {
        name_ptr: name.as_ptr(), name_len: name.len() as u64, value: &mut value, written: &mut written,
    }];
    let mut scope = ElephcEvalScope::new();
    assert!(unsafe { scope.bind_native_globals(table.as_ptr(), table.len()) });
    let empty = RuntimeCellHandle::from_raw(std::ptr::null_mut());
    assert_eq!(scope.set_from_aot("gone", empty, ScopeCellOwnership::Owned), None);
    assert!(!scope.contains_visible("gone"));
}

/// Ending a binding gives a name back its own scope entry and leaves compiled storage alone.
#[test]
fn unbound_program_globals_become_ordinary_names() {
    let cell = |address: usize| RuntimeCellHandle::from_raw(address as *mut crate::value::RuntimeCell);
    let (mut value, mut written) = (cell(1).as_ptr(), 1u64);
    let name = "q";
    let table = [NativeGlobalRow {
        name_ptr: name.as_ptr(), name_len: name.len() as u64, value: &mut value, written: &mut written,
    }];
    let mut scope = ElephcEvalScope::new();
    assert!(unsafe { scope.bind_native_globals(table.as_ptr(), table.len()) });
    scope.unbind_native_globals();
    assert_eq!(scope.visible_cell("q"), None);
    scope.set("q", cell(2), ScopeCellOwnership::Owned);
    assert_eq!(scope.visible_cell("q"), Some(cell(2)));
    assert_eq!(unsafe { *table[0].value }, cell(1).as_ptr());
}
