//! Purpose:
//! Types a function `static` by every value a call can enter with, not only its initializer.
//! A call reads whatever the previous one stored, so `static $x = 0; $r = $x; $x = 1.5;`
//! gives `$r` an `int|float`.
//!
//! Called from:
//! - `stmt_check::assignments::locals` for the declaration and for each merged assignment.
//! - `Checker::check_stmt`, which compares the environment after every checked statement.
//! - The function, method and top-level drivers, which walk a body again while it learns.
//!
//! Key details:
//! - The first walk starts from the initializer's type. A value that type does not hold widens
//!   the recorded entry type, and the body is walked again with the wider declaration.
//! - Each widening counts as one revision. Revisions only grow and are capped per static, after
//!   which its entry type is `mixed`, so the repetition ends.
//! - Assignments the checker rejects (`cannot reassign`) stay errors: they are not observed,
//!   except for a `null`, which every static accepts, and for any value of a static that starts
//!   as `null`, whose entry type comes from its stores alone.
//! - A name that `=&`, `unset` or `global` rebinds no longer names the static, so what it holds
//!   afterwards is not observed (`Checker::end_static_binding`).
//! - A static passed to a parameter `T &` of its initializer's scalar type `T` keeps that type:
//!   the callee addresses the cell as a raw `T` (`Checker::pin_static_reference`).
//! - `$a = &$x` and a by-reference capture give the static another name. Values stored through it
//!   are observed for the static (`Checker::static_aliases`).
//! - EIR lowering boxes the storage of such a static on its own evidence
//!   (`ir_lower::numeric_storage`); this module only decides the types reads have. A closure is
//!   lowered apart from the body that owns the static, so for a store made there the checker
//!   publishes the decision under `retyped_static_key`.

use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// Widenings one static may take before its entry type becomes `mixed`.
const MAX_REVISIONS: usize = 3;

/// `(scope, name)` of one static.
pub(crate) type StaticKey = (String, String);

/// The `string_incdec_locals` key that asks lowering to box the cell of static `name`.
///
/// The sigil keeps it apart from the counter contract of a local with the same name.
pub(crate) fn retyped_static_key(scope: &str, name: &str) -> (String, String) {
    (scope.to_string(), format!("\u{1}static:{name}"))
}

/// The type the values of one static have when a call enters its body.
#[derive(Clone, Debug)]
pub struct StaticEntry {
    /// Initializer type this entry was widened from.
    initial: PhpType,
    /// Join of the initializer and every observed store.
    ty: PhpType,
    /// How many times `ty` was widened; never decreases.
    revisions: usize,
    /// Whether the name still refers to the static at this point of the walk.
    bound: bool,
    /// Whether a typed by-reference parameter addresses the static; never cleared.
    pinned: bool,
    /// Whether an assignment may store `null`; never cleared.
    stores_null: bool,
    /// Whether a closure widened it through a by-reference capture; never cleared.
    retyped_by_capture: bool,
}

impl Checker {
    /// Returns the type `static $name = <init>` binds: the initializer's, or the wider type a
    /// previous walk of this body learned.
    ///
    /// An initializer that infers another type than before (a callee resolved since) restarts
    /// the join, so a placeholder type does not widen the static for good.
    pub(crate) fn static_entry_type(&mut self, name: &str, init: PhpType) -> PhpType {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let entry = self.static_entries.entry(key.clone()).or_insert_with(|| StaticEntry {
            initial: init.clone(), ty: init.clone(), revisions: 0, bound: true, pinned: false,
            stores_null: false, retyped_by_capture: false,
        });
        entry.bound = true;
        // The aliases a previous walk recorded are bound again where this walk reaches them.
        for statics in self.static_aliases.values_mut() {
            statics.retain(|aliased| *aliased != key);
        }
        if entry.retyped_by_capture {
            self.string_incdec_locals.insert(retyped_static_key(&key.0, name));
        }
        if entry.initial != init {
            entry.pinned = false;
            entry.ty = if entry.revisions >= MAX_REVISIONS { PhpType::Mixed } else { init.clone() };
            entry.initial = init;
        }
        entry.ty.clone()
    }

    /// Returns the statics and shared ordinary locals `name` may refer to here: its own, or those
    /// it is an alias of.
    pub(super) fn statics_named(&self, name: &str) -> Vec<StaticKey> {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let mut statics = self.static_aliases.get(&key).cloned().unwrap_or_default();
        if self.active_statics.contains(name)
            && self.static_entries.get(&key).is_some_and(|entry| entry.bound)
        {
            statics.push(key);
        } else if self.local_cell_is_shared(&key) {
            statics.push(key);
        }
        statics
    }

    /// Records that `name` is rebound here and stops naming its static for the rest of the walk.
    ///
    /// Ignored inside a conditional scope, where the other path still writes the static.
    pub(crate) fn end_static_binding(&mut self, name: &str) {
        if self.local_conditional_depth > 0 {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.static_aliases.remove(&key);
        self.end_shared_local_cell(&key);
        if self.active_statics.contains(name) {
            if let Some(entry) = self.static_entries.get_mut(&key) {
                entry.bound = false;
            }
        }
    }

    /// Records `$target = &$source`: from here on `target` names what `source` names.
    pub(crate) fn alias_static_binding(&mut self, target: &str, source: &str) {
        let statics = self.statics_named(source);
        self.end_static_binding(target);
        self.add_static_aliases(self.current_loop_storage_scope.clone(), target, statics);
    }

    /// Records that the closure body `scope` reaches this body's statics through its
    /// by-reference captures.
    pub(crate) fn alias_captured_statics(&mut self, scope: &str, capture_refs: &[String]) {
        for name in capture_refs {
            let statics = self.statics_named(name);
            self.add_static_aliases(scope.to_string(), name, statics);
        }
    }

    /// Adds `statics` to those `name` may refer to in `scope`.
    fn add_static_aliases(&mut self, scope: String, name: &str, statics: Vec<StaticKey>) {
        if statics.is_empty() {
            return;
        }
        let known = self.static_aliases.entry((scope, name.to_string())).or_default();
        for aliased in statics {
            if !known.contains(&aliased) {
                known.push(aliased);
            }
        }
    }

    /// Returns whether static `name` was declared without a value or with `null`, so that its
    /// declaration restricts no later assignment.
    pub(crate) fn static_starts_null(&self, name: &str) -> bool {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.active_statics.contains(name)
            && self.static_entries.get(&key).is_some_and(|entry| entry.initial == PhpType::Void)
    }

    /// Records an assignment that may put `null` in static `name`.
    ///
    /// The first one counts as a revision: an earlier statement of the body may have relied on
    /// `static_object_view`.
    pub(crate) fn note_static_null_store(&mut self, name: &str) {
        for key in self.statics_named(name) {
            if let Some(entry) = self.static_entries.get_mut(&key).filter(|entry| !entry.stores_null) {
                entry.stores_null = true;
                entry.revisions += 1;
            }
        }
    }

    /// Returns the class type of a nullable-object static that can only leave `null`, never
    /// return to it.
    ///
    /// Another activation may write the static between two statements of this one, so a view of
    /// the current value holds only when no write can break it. With no `null` store in the body
    /// and no reference to the static, an object found or stored there stays an object of the
    /// static's class, though not necessarily of a subclass stored last.
    pub(crate) fn static_object_view(&self, name: &str) -> Option<PhpType> {
        if !self.active_statics.contains(name) || !self.local_binding_has_no_alias(name) {
            return None;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let entry = self.static_entries.get(&key).filter(|entry| entry.bound && !entry.stores_null)?;
        match &entry.ty {
            PhpType::Union(members) if members.len() == 2 && members.contains(&PhpType::Void) => {
                members.iter().find(|member| matches!(member, PhpType::Object(_))).cloned()
            }
            _ => None,
        }
    }

    /// Records that a by-reference parameter of scalar type `expected` addresses static `name`,
    /// and gives the static its initializer's type back when that is the same type.
    ///
    /// Undoing an earlier widening counts as a revision, so the body is walked again.
    pub(crate) fn pin_static_reference(&mut self, name: &str, expected: &PhpType) {
        if matches!(expected.codegen_repr(), PhpType::Pointer(_)) {
            // The callee writes a raw pointer word, which a boxed cell cannot hold.
            for key in self.statics_named(name) {
                self.pin_shared_cell(&key, &PhpType::Void);
            }
            return;
        }
        if !matches!(expected, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str) {
            return;
        }
        self.typed_reference_arguments
            .insert((self.current_loop_storage_scope.clone(), name.to_string()));
        for key in self.statics_named(name) {
            self.pin_shared_cell(&key, expected);
            let Some(entry) = self.static_entries.get_mut(&key) else { continue; };
            if entry.pinned || entry.initial != *expected {
                continue;
            }
            entry.pinned = true;
            if entry.ty != entry.initial {
                entry.ty = entry.initial.clone();
                entry.revisions += 1;
            }
        }
    }

    /// Widens the entry types of the statics this body can name to the types they hold in `env`.
    pub(crate) fn observe_static_bindings(&mut self, env: &TypeEnv) {
        if self.active_statics.is_empty() && self.static_aliases.is_empty()
            && self.referenced_locals.is_empty()
        {
            return;
        }
        let bound: Vec<_> = self.active_statics.iter()
            .chain(self.static_aliases.keys().chain(self.referenced_locals.keys())
                .filter(|(scope, _)| *scope == self.current_loop_storage_scope)
                .map(|(_, name)| name))
            .filter_map(|name| env.get(name).map(|ty| (name.clone(), ty.clone())))
            .collect();
        for (name, ty) in bound {
            for key in self.statics_named(&name) {
                // An element reference made the binding `mixed` without a store, and names of
                // one scope compare their array layouts below.
                let local_array = key.0 == self.current_loop_storage_scope
                    && matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. });
                let element_view = ty == PhpType::Mixed && self.shared_cell_has_element_view(&key);
                if !element_view && !local_array {
                    self.observe_shared_cell_value(&key, &ty);
                }
                self.widen_static_at(key, &ty);
            }
        }
        self.observe_shared_layouts(env);
    }

    /// Widens a scalar static, or boxes a shared local, that an array literal references as an
    /// element (`[&$x]`).
    ///
    /// The element shares a boxed cell with the static, and a write through the array can store
    /// anything there without naming the static again.
    pub(crate) fn observe_static_element(&mut self, name: &str) {
        for key in self.statics_named(name) {
            self.box_referenced_element(&key);
        }
        let scalar = self.statics_named(name).iter().any(|key| self.static_entries.get(key)
            .is_some_and(|entry| matches!(entry.initial,
                PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str)));
        if scalar {
            self.observe_static_value(name, &PhpType::Mixed);
        }
    }

    /// Widens the entry type of the static `name` refers to when it does not hold a value of
    /// type `ty`.
    ///
    /// A no-op for any other local. Assignments call it with the stored type because the merged
    /// binding hides a `null` and some container conversions.
    pub(crate) fn observe_static_value(&mut self, name: &str, ty: &PhpType) {
        for key in self.statics_named(name) {
            self.observe_shared_cell_value(&key, ty);
            self.widen_static_at(key, ty);
        }
    }

    /// Joins `ty` into the entry of the static at `key`, unless it already holds such values.
    fn widen_static_at(&mut self, key: StaticKey, ty: &PhpType) {
        let Some(entry) = self.static_entries.get(&key).filter(|entry| !entry.pinned) else {
            return;
        };
        let Some(widened) = self.widened_static_entry(entry, ty) else { return; };
        let captured = key.0 != self.current_loop_storage_scope;
        if let Some(entry) = self.static_entries.get_mut(&key) {
            entry.ty = widened;
            entry.revisions += 1;
            entry.retyped_by_capture |= captured;
        }
    }

    /// Joins an observed value type into a static's entry type, or returns `None` when the entry
    /// already describes it.
    fn widened_static_entry(&self, entry: &StaticEntry, ty: &PhpType) -> Option<PhpType> {
        use PhpType::{Array, AssocArray, Bool, False, Float, Int, Mixed, Never, Object, Union, Void};
        let numeric = |ty: &PhpType| matches!(ty, Int | Float) || ty.is_int_float_union();
        let current = &entry.ty;
        let held = current == ty
            || matches!((current, ty), (Mixed, _) | (_, Never) | (Bool, False))
            || (current.is_int_float_union() && numeric(ty))
            || matches!((current, ty), (Array(_) | AssocArray { .. }, Array(element))
                if matches!(**element, Never))
            || matches!((current, ty), (Object(expected), Object(actual))
                if self.object_is_a(actual, expected))
            || matches!((current, ty), (Union(members), narrowed) if members.contains(narrowed)
                || matches!(narrowed, Object(actual) if members.iter().any(|member|
                    matches!(member, Object(expected) if self.object_is_a(actual, expected)))));
        if held {
            return None;
        }
        if entry.revisions + 1 >= MAX_REVISIONS {
            return Some(Mixed);
        }
        Some(match (current, ty) {
            (left, right) if numeric(left) && numeric(right) => Union(vec![Int, Float]),
            (False, Bool) => Bool,
            (Object(_), Void) => self.normalize_union_type(vec![current.clone(), Void]),
            (Void, Object(_)) => self.normalize_union_type(vec![ty.clone(), Void]),
            (Void, Union(members)) if members.iter().all(|member| matches!(member, Object(_) | Void)) => {
                self.normalize_union_type(members.iter().cloned().chain([Void]).collect())
            }
            (Object(_), Union(members)) if members.contains(current) => ty.clone(),
            (Union(members), Object(_)) if members.iter().all(|member| matches!(member, Object(_) | Void)) => {
                // A parent class replaces the subclasses seen before it.
                let others = members.iter().filter(|member| !matches!((member, ty),
                    (Object(seen), Object(parent)) if self.object_is_a(seen, parent)));
                self.normalize_union_type(others.cloned().chain([ty.clone()]).collect())
            }
            // The environment already merged the element types of a container it retyped.
            (Array(_) | AssocArray { .. }, Array(_) | AssocArray { .. }) => ty.clone(),
            _ => Mixed,
        })
    }

    /// Counts the facts a walk of `scope` or its closures learned that only another walk can
    /// apply: denied promotable views, widened statics and boxed references.
    pub(crate) fn rewalk_facts_within(&self, scope: &str) -> usize {
        self.promotable_view_denials_within(scope)
            + self.static_entries.iter()
                .filter(|((walked, _), _)| crate::types::loop_storage_scope_is_within(walked, scope))
                .map(|(_, entry)| entry.revisions).sum::<usize>()
            + self.referenced_locals.iter()
                .filter(|((walked, _), _)| crate::types::loop_storage_scope_is_within(walked, scope))
                .map(|(_, local)| local.revisions()).sum::<usize>()
    }

    /// Counts the same facts as `rewalk_facts_within` over every body.
    pub(crate) fn rewalk_facts(&self) -> usize {
        self.promotable_view_denied.len()
            + self.static_entries.values().map(|entry| entry.revisions).sum::<usize>()
            + self.referenced_locals.values().map(|local| local.revisions()).sum::<usize>()
    }
}
