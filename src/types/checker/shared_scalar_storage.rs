//! Purpose:
//! Types the scalar locals whose storage a store can change behind the reader's back: a `static`
//! that the next call reads, and a variable that `=&` gives a second name.
//!
//! Called from:
//! - `types::checker::mixed_storage_scan`, which records the facts before a body is checked.
//! - `stmt_check::assignments::locals` for `static` declarations, `=&` bindings and stores.
//!
//! Key details:
//! - The flow environment types one name at one point. After `$x = &$n; $x = null;` the name
//!   `$n` also holds null, and after `static $n = 0; …; $n = 1.5;` the next call starts with a
//!   float. Both are typed `mixed`, which is also how lowering stores them
//!   (`ir_lower::boxed_storage`).
//! - A store the checker rejects for the scalar (`int` to `string`) is still rejected, so no
//!   diagnostic is lost: names with such a store keep their scalar type.

use std::collections::{HashMap, HashSet};

use crate::errors::CompileError;
use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::span::Span;
use crate::types::static_array_storage::mixed_static_arrays;
use crate::types::static_local_references::{LocalStorageUses, StoredValue};
use crate::types::{PhpType, TypeEnv};

use super::mixed_storage_scan::has_exact_syntactic_type;
use super::{infer_expr_type_syntactic, Checker};

/// What the syntax of a store tells about the type it leaves in the local.
enum StoreKind {
    /// Exactly this type.
    Exact(PhpType),
    /// A number that is a float when an integer operand overflows.
    Arithmetic,
    /// The result of `++` or `--`.
    IncDec,
    /// A value bound by `foreach`, `catch` or a list.
    Bound,
    /// Any other expression.
    Unknown,
}

/// The stores and `=&` bindings of the body being checked.
#[derive(Default)]
pub(crate) struct SharedScalarStorage {
    stores: HashMap<String, Vec<StoreKind>>,
    aliases: Vec<(String, String)>,
    /// Both names of every alias bound in a loop.
    loop_aliases: HashSet<String>,
    /// The static arrays whose elements are `mixed` (`types::static_array_storage`).
    mixed_arrays: HashSet<String>,
}

impl SharedScalarStorage {
    /// Keeps the facts of one scanned body.
    pub(super) fn new(uses: &LocalStorageUses<'_>) -> Self {
        let mut stores: HashMap<String, Vec<StoreKind>> = HashMap::new();
        for (name, value) in &uses.stores {
            stores.entry(name.to_string()).or_default().push(store_kind(*value));
        }
        let aliases = uses
            .aliases
            .iter()
            .map(|(target, source)| (target.to_string(), source.to_string()))
            .collect();
        Self {
            stores,
            aliases,
            loop_aliases: uses.loop_aliases.iter().map(|name| name.to_string()).collect(),
            mixed_arrays: mixed_static_arrays(uses),
        }
    }

    /// Returns `name` and every local that `=&` connects to it anywhere in the body.
    fn alias_group(&self, name: &str) -> HashSet<String> {
        let mut group = HashSet::from([name.to_string()]);
        loop {
            let before = group.len();
            for (target, source) in &self.aliases {
                if group.contains(target) || group.contains(source) {
                    group.insert(target.clone());
                    group.insert(source.clone());
                }
            }
            if group.len() == before {
                return group;
            }
        }
    }

    /// Returns the stores of `name`.
    fn stores_of(&self, name: &str) -> impl Iterator<Item = &StoreKind> {
        self.stores.get(name).into_iter().flatten()
    }
}

/// Classifies one store.
fn store_kind(value: StoredValue<'_>) -> StoreKind {
    let expr = match value {
        StoredValue::Expr(expr) => expr,
        StoredValue::IncDec => return StoreKind::IncDec,
        StoredValue::Bound => return StoreKind::Bound,
    };
    match &expr.kind {
        ExprKind::BinaryOp {
            op: BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Pow,
            ..
        } => StoreKind::Arithmetic,
        ExprKind::Negate(inner)
            if matches!(inner.kind, ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)) =>
        {
            StoreKind::Exact(infer_expr_type_syntactic(inner))
        }
        _ if has_exact_syntactic_type(expr) => StoreKind::Exact(infer_expr_type_syntactic(expr)),
        _ => StoreKind::Unknown,
    }
}

/// Returns whether `ty` is a scalar that is stored without a box.
fn is_raw_scalar(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str)
}

/// Returns whether two raw scalars share one representation.
fn same_scalar(left: &PhpType, right: &PhpType) -> bool {
    let boolean = |ty: &PhpType| matches!(ty, PhpType::Bool | PhpType::False);
    left == right || (boolean(left) && boolean(right))
}

impl Checker {
    /// Returns whether the checker rejects this store into a local of type `scalar`.
    fn store_is_rejected(&self, scalar: &PhpType, store: &StoreKind) -> bool {
        match store {
            StoreKind::Exact(ty) => self.merged_assignment_type(scalar, ty).is_none(),
            StoreKind::IncDec => *scalar == PhpType::Str,
            _ => false,
        }
    }

    /// Returns whether a store that is known to run with this syntax can change `scalar`.
    fn store_changes_scalar(scalar: &PhpType, store: &StoreKind) -> bool {
        match store {
            StoreKind::Exact(ty) => !same_scalar(scalar, ty),
            StoreKind::Arithmetic | StoreKind::IncDec => *scalar != PhpType::Float,
            StoreKind::Bound => true,
            StoreKind::Unknown => false,
        }
    }

    /// Returns the type of an inline `static` at its declaration, which later calls also run.
    pub(super) fn persistent_static_type(&self, name: &str, initial: PhpType) -> PhpType {
        let facts = &self.shared_scalar_storage;
        if !is_raw_scalar(&initial)
            || facts.stores_of(name).any(|store| self.store_is_rejected(&initial, store))
        {
            return initial;
        }
        let changes = facts.stores_of(name).any(|store| {
            matches!(store, StoreKind::Unknown) || Self::store_changes_scalar(&initial, store)
        });
        if changes { PhpType::Mixed } else { initial }
    }

    /// Returns whether the static array `name` needs `mixed` elements in every call.
    pub(super) fn static_array_has_mixed_elements(&self, name: &str) -> bool {
        self.shared_scalar_storage.mixed_arrays.contains(name)
    }

    /// Types the scalars that an alias bound in a loop can change before the loop is checked:
    /// its next iteration reads them above the binding.
    pub(super) fn widen_loop_aliases(&self, env: &mut TypeEnv) {
        for name in &self.shared_scalar_storage.loop_aliases {
            let changes = env.get(name).is_some_and(|ty| self.aliased_scalar_changes(name, ty, env));
            if changes {
                env.insert(name.clone(), PhpType::Mixed);
            }
        }
    }

    /// Returns whether a store through any name of the cell that `=&` binds to `source` can give
    /// it another type than `scalar`.
    ///
    /// A nullable integer that a guard narrowed to `int` still has storage for null, and the
    /// flow analysis reports the reads a null store reaches.
    pub(super) fn aliased_scalar_changes(
        &self,
        source: &str,
        scalar: &PhpType,
        env: &TypeEnv,
    ) -> bool {
        if !is_raw_scalar(scalar) || self.typed_local_names.contains_key(source) {
            return false;
        }
        let holds_null = self
            .guarded_local_storage_type(&Expr::var(source), env)
            .is_some_and(|ty| ty.codegen_repr() == PhpType::TaggedScalar);
        let facts = &self.shared_scalar_storage;
        let group = facts.alias_group(source);
        let mut stores = group.iter().flat_map(|name| facts.stores_of(name)).peekable();
        stores.peek().is_some()
            && !group.iter().flat_map(|name| facts.stores_of(name))
                .any(|store| self.store_is_rejected(scalar, store))
            && stores.any(|store| {
                Self::store_changes_scalar(scalar, store)
                    && !(holds_null && matches!(store, StoreKind::Exact(PhpType::Void)))
            })
    }

    /// Types every name of an aliased scalar `mixed` once a store gives the cell another type.
    ///
    /// Returns false, changing nothing, when the store keeps the type or `name` has no alias.
    /// A local declared with a type keeps it, so a store its declaration forbids is an error.
    pub(super) fn widen_aliased_scalar(
        &self,
        name: &str,
        existing: &PhpType,
        stored: &PhpType,
        env: &mut TypeEnv,
        span: Span,
    ) -> Result<bool, CompileError> {
        if !self.ref_assign_aliased_locals.contains(name)
            || !is_raw_scalar(existing)
            || same_scalar(existing, stored)
            || *stored == PhpType::Never
            || self.property_ref_aliased_locals.contains(name)
        {
            return Ok(false);
        }
        let group = self.shared_scalar_storage.alias_group(name);
        if group.len() < 2 {
            return Ok(false);
        }
        if let Some(typed) = group.iter().find(|member| self.typed_local_names.contains_key(*member)) {
            // Only an int given to a float converts without losing anything.
            if *existing == PhpType::Float && *stored == PhpType::Int {
                return Ok(false);
            }
            return Err(CompileError::new(
                span,
                &format!(
                    "Type error: cannot reassign ${name} from {existing} to {stored}: it is bound \
                     by reference to ${typed}, which is declared with a type"
                ),
            ));
        }
        for member in group {
            if let Some(ty) = env.get_mut(&member).filter(|ty| is_raw_scalar(ty)) {
                *ty = PhpType::Mixed;
            }
        }
        Ok(true)
    }
}
