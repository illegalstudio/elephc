//! Purpose:
//! Decides where a builtin call changes a local array's layout between a packed list and an
//! int-keyed hash, so the checker types the local to match and EIR lowering converts it at
//! exactly that call.
//!
//! Called from:
//! - `Checker::infer_type_with_assignment_effects`, after a builtin call that its statement
//!   always evaluates.
//! - The function, method, closure, and top-level body entry points, which install the
//!   per-body alias scan.
//!
//! Key details:
//! - Packed storage has no room for a permuted key order. `asort`, `arsort`, `uasort`, `uksort`,
//!   `natsort`, `natcasesort`, `krsort`, and a `ksort` whose flags compare keys as strings
//!   therefore promote the list to an int-keyed hash before sorting.
//! - `usort`, `array_unshift`, and `array_splice` renumber every integer key, so an int-keyed
//!   hash they receive becomes a list again. Their packed runtimes then apply.
//! - The decision is recorded in `CheckResult::array_layout_change_sites`. Lowering converts
//!   only at recorded calls, so the checked type and the runtime layout cannot disagree.
//! - A key sort in an operand that may be skipped (`$c ? asort($a) : 0`) promotes its receiver
//!   before the outermost conditional expression, so both paths agree on the layout. A
//!   renumbering mutator there keeps the current layout.
//! - A call inside a `switch` arm keeps the current layout: each arm restores the storage the
//!   earlier arms accumulated, and two arms that both changed it would leave the local boxed.
//! - Every local that shares the receiver's cell is retyped, and only in straight-line code.
//!   A receiver whose alias set is not known exactly, or whose storage other code reaches,
//!   keeps its layout: a key-preserving sort then renumbers the list, as it always did.
//! - Value sorts follow what the hash sort runtimes can compare: scalar, object, array, and
//!   boxed values for `asort`/`arsort`, integer values for `natsort`/`natcasesort`, one-word values for
//!   `uasort`. Key sorts move any value with its key.

mod alias_groups;
mod alias_scan;

pub(crate) use alias_scan::KeySortAliasSites;

use crate::names::php_symbol_key;
use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// Mutators that renumber an int-keyed hash into a list.
const RENUMBERING_MUTATORS: &[&str] = &["usort", "array_unshift", "array_splice"];

/// Reports whether a call to this builtin can change the layout of its by-reference array.
pub(super) fn changes_array_layout(key: &str) -> bool {
    KEY_SORTS.contains(&key) || RENUMBERING_MUTATORS.contains(&key)
}

/// The sorts that keep each value's key, and so need hash storage for a reordered list.
pub(super) const KEY_SORTS: &[&str] = &[
    "asort",
    "arsort",
    "uasort",
    "uksort",
    "natsort",
    "natcasesort",
    "ksort",
    "krsort",
];

/// `SORT_FLAG_CASE`, which only changes how string comparisons fold case.
const SORT_FLAG_CASE: i64 = 8;

impl Checker {
    /// Scans `body` for key-sort receivers with an exact alias set and installs the result.
    ///
    /// Returns the previous body's sites, which the caller restores when the body is done.
    pub(crate) fn install_key_sort_alias_sites(
        &mut self,
        body: &[crate::parser::ast::Stmt],
    ) -> KeySortAliasSites {
        let shared = self
            .active_ref_params
            .iter()
            .chain(self.active_external_ref_bindings.iter())
            .cloned()
            .collect::<Vec<_>>();
        let sites = alias_scan::find_key_sort_alias_sites(body, shared.iter());
        std::mem::replace(&mut self.key_sort_alias_sites, sites)
    }

    /// Retypes the receiver of a call that changes a local array's layout, and its aliases.
    ///
    /// A key-preserving sort turns a packed list into an int-keyed hash. A renumbering mutator
    /// (`usort`, `array_unshift`, `array_splice`) turns an int-keyed hash back into a list. Each
    /// visit re-decides the call: the checker walks a body more than once, and only the last
    /// walk's decision may reach lowering.
    pub(crate) fn apply_array_layout_change(
        &mut self,
        builtin_name: &str,
        args: &[Expr],
        expr: &Expr,
        env: &mut TypeEnv,
    ) {
        let key = php_symbol_key(builtin_name.trim_start_matches('\\'));
        if !changes_array_layout(&key) {
            return;
        }
        let Some((members, retyped)) = self.array_layout_change(&key, args, expr, env) else {
            self.array_layout_change_sites.remove(&expr.span);
            return;
        };
        for member in &members {
            env.insert(member.clone(), retyped.clone());
            self.record_local_storage_effect(member, &retyped);
        }
        if expr.span.identifies_a_node() {
            self.array_layout_change_sites
                .insert(expr.span, members.into_iter().collect());
        }
    }

    /// Promotes the receivers of the key sorts that the expression `expr` may skip.
    ///
    /// Runs before any operand is checked. A list keyed `0..n-1` and the same hash are one PHP
    /// value, so converting on the skipped path too is not observable.
    pub(crate) fn promote_guarded_key_sorts(&mut self, expr: &Expr, env: &mut TypeEnv) {
        let Some(calls) = self.key_sort_alias_sites.guarded_sorts(expr.span) else {
            return;
        };
        for call in calls.to_vec() {
            let ExprKind::FunctionCall { name, args } = &call.kind else {
                continue;
            };
            let key = php_symbol_key(name.trim_start_matches('\\'));
            if let Some((members, retyped)) = self.array_layout_change(&key, args, &call, env) {
                for member in &members {
                    env.insert(member.clone(), retyped.clone());
                    self.record_local_storage_effect(member, &retyped);
                }
            }
        }
    }

    /// Returns the locals to retype and their new type, or `None` to keep the current layout.
    fn array_layout_change(
        &self,
        key: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Option<(Vec<String>, PhpType)> {
        // Only a call that runs whenever its statement runs, or one whose receiver the enclosing
        // conditional expression promotes first. Otherwise the checker's environment for the
        // skipped path would disagree with lowering.
        if !self.key_sort_alias_sites.runs_unconditionally(expr.span)
            && !self.key_sort_alias_sites.is_guarded(expr.span)
        {
            return None;
        }
        if self.inside_switch_arm() {
            return None;
        }
        let receiver = alias_scan::sort_receiver(args)?;
        let current = env.get(receiver)?;
        let retyped = if KEY_SORTS.contains(&key) {
            match current {
                PhpType::Array(element) if packed_sort_promotes(key, args, element) => {
                    PhpType::AssocArray {
                        key: Box::new(PhpType::Int),
                        value: element.clone(),
                    }
                }
                // Assigning a list over a sorted name keeps the hash type here, while the
                // value lowering holds is packed again. Recording the call lets it convert.
                PhpType::AssocArray { key: hash_key, value }
                    if **hash_key == PhpType::Int && packed_sort_promotes(key, args, value) =>
                {
                    current.clone()
                }
                _ => return None,
            }
        } else {
            let PhpType::AssocArray { key: hash_key, value } = current else {
                return None;
            };
            // `array_unshift` already accepts a hash of boxed values. Its packed runtime takes
            // integers, which is what a sorted integer list holds.
            if **hash_key != PhpType::Int
                || (key == "array_unshift" && value.codegen_repr() != PhpType::Int)
            {
                return None;
            }
            PhpType::Array(value.clone())
        };
        let members = if self.non_builtin_ref_aliased_locals.contains(receiver) {
            // An alias set is retyped only in straight-line code. A conditional or loop body
            // would leave the names that share the cell typed differently on another path.
            if self.local_conditional_depth != 0 {
                return None;
            }
            self.key_sort_alias_sites.exact_members(expr.span)?.to_vec()
        } else {
            vec![receiver.to_string()]
        };
        for member in &members {
            if !self.local_layout_is_body_private(member) || env.get(member) != Some(current) {
                return None;
            }
        }
        Some((members, retyped))
    }

    /// Reports whether only this body reads `name`'s storage with its checked type.
    ///
    /// Globals, statics, parameters and captures bound by reference, typed locals, and locals
    /// whose storage contract is wider than a packed list all keep their packed layout. A local
    /// `=&` alias is fine: the alias scan names every local that shares its cell.
    fn local_layout_is_body_private(&self, name: &str) -> bool {
        !self.active_globals.contains(name)
            && !self.active_statics.contains(name)
            && !self.static_local_names.contains(name)
            && !self.active_external_ref_bindings.contains(name)
            && !self.typed_local_names.contains_key(name)
            && self
                .guarded_union_types
                .get(name)
                .is_none_or(|storage| matches!(storage.ty.codegen_repr(), PhpType::Array(_)))
            && !self.top_level_binding_is_program_global(name)
    }
}

/// Reports whether this sort must promote a packed list of `element` to keep its keys.
///
/// `ksort` leaves keys `0..n-1` in place for numeric, regular, and natural order, so it promotes
/// only when its flags may compare keys as strings (`"10"` sorts before `"2"`).
fn packed_sort_promotes(key: &str, args: &[Expr], element: &PhpType) -> bool {
    let element = element.codegen_repr();
    let ordinary = matches!(
        element,
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::Str
            | PhpType::Mixed
            | PhpType::Object(_)
            | PhpType::Never
            | PhpType::Void
    );
    match key {
        // Key sorts never compare values, so any element layout moves with its key.
        "uksort" | "krsort" => true,
        "asort" | "arsort" => {
            ordinary || matches!(element, PhpType::Array(_) | PhpType::AssocArray { .. })
        }
        "uasort" => matches!(
            element,
            PhpType::Int
                | PhpType::Bool
                | PhpType::Mixed
                | PhpType::Object(_)
                | PhpType::Never
                | PhpType::Void
        ),
        "natsort" | "natcasesort" => element == PhpType::Int,
        "ksort" => !ksort_flags_keep_numeric_order(args),
        _ => false,
    }
}

/// Reports whether `ksort`'s `$flags` provably leave keys `0..n-1` in numeric order.
///
/// A missing flag is `SORT_REGULAR`. A flag hidden in a spread or computed at run time may be
/// `SORT_STRING`, so it does not count as numeric order.
fn ksort_flags_keep_numeric_order(args: &[Expr]) -> bool {
    if args.iter().skip(1).any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        return false;
    }
    let named = args.iter().find_map(|arg| match &arg.kind {
        ExprKind::NamedArg { name, value }
            if name.trim_start_matches('$').eq_ignore_ascii_case("flags") =>
        {
            Some(value.as_ref())
        }
        _ => None,
    });
    let flags = match named {
        Some(flags) => flags,
        None => match args.get(1) {
            Some(arg) if !matches!(arg.kind, ExprKind::NamedArg { .. }) => arg,
            _ => return true,
        },
    };
    literal_sort_flags(flags).is_some_and(|flags| matches!(flags & !SORT_FLAG_CASE, 0 | 1 | 6))
}

/// Folds a sort-flag expression built from integer literals and `SORT_*` constants.
fn literal_sort_flags(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        ExprKind::ConstRef(name) => match elephc_builtin_contract::lookup_constant(name.as_str())
            .map(|constant| &constant.value)
        {
            Some(elephc_builtin_contract::ConstValue::Int(value)) => Some(*value),
            _ => None,
        },
        ExprKind::BinaryOp { left, op: BinOp::BitOr, right } => {
            Some(literal_sort_flags(left)? | literal_sort_flags(right)?)
        }
        _ => None,
    }
}
