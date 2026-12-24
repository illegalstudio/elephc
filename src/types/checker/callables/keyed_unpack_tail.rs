//! Purpose:
//! Moves a declared variadic onto the descriptor container (`array<mixed>`) when a
//! call unpacks a source whose keys are only known at run time. Such a call can collect names,
//! and a body compiled for `array<int>` would read the resulting hash as a packed list.
//!
//! Called from:
//! - `Checker::widened_variadic_container()` for functions and include variants.
//! - Method, static method and constructor call inference, and calls of an unknown callable.
//! - `crate::types::checker::driver::check_types_impl()`, which retries refused programs.
//!
//! Key details:
//! - Only storage moves: `param_type_exprs` keeps the declared element, which the callee's entry
//!   converts to (`ir::Function::boxed_variadic_element`).
//! - The body reads the collector as an exact `array`, as a keyed closure's does, because the
//!   builtin lowerings read `array<mixed>` as a list. Callers keep `array<mixed>`.
//! - A method moves together with every override, interface declaration and inherited copy one
//!   dispatch can select, because they all read the same argument.
//! - A callee whose body does not check with an exact `array` keeps its storage, so no program
//!   that compiled is refused. Lowering then throws for a name instead of collecting it.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::signatures::promote_variadic_to_descriptor_container;
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::{Checker, FnDecl};

/// The outcome of one whole-program check.
type Checked = Result<(Checker, TypeEnv), CompileError>;

/// What whole-program checks learned about the variadics promoted for unpacked names.
#[derive(Default)]
pub(crate) struct PromotionLog {
    /// Callees some check promoted.
    pub(crate) promoted: BTreeSet<String>,
    /// Bodies that reported an error while they read their collector as an exact `array`.
    pub(crate) misfits: BTreeSet<String>,
}

/// Checks a program with every variadic a keyed unpack reaches promoted, then again without the
/// promotions that made it fail.
///
/// `check` runs one whole-program check that leaves the callees named in its first argument
/// alone and records what it learned in the second. The bodies that reported an error with an
/// exact `array` are left alone first: a check reports every body's errors, so one more check
/// is normally enough. When errors remain outside those bodies, every promotion is dropped. An
/// error that survives that is the program's own and is the one reported; otherwise the callees
/// are promoted again in halves, down to the ones a caller cannot use promoted.
pub(crate) fn check_with_unpacked_names(
    check: impl Fn(&HashSet<String>, &RefCell<PromotionLog>) -> Checked,
) -> Checked {
    let log = RefCell::new(PromotionLog::default());
    let mut refused: HashSet<String> = HashSet::new();
    let mut result = check(&refused, &log);
    while result.is_err() {
        let known = refused.len();
        refused.extend(std::mem::take(&mut log.borrow_mut().misfits));
        if refused.len() == known {
            break;
        }
        result = check(&refused, &log);
    }
    if result.is_ok() {
        return result;
    }
    let misfits = refused.clone();
    // A walk that stops at an error may not have reached every call that promotes.
    while result.is_err() {
        let known = refused.len();
        refused.extend(std::mem::take(&mut log.borrow_mut().promoted));
        if refused.len() == known {
            return result;
        }
        result = check(&refused, &log);
    }
    let mut candidates: Vec<String> = refused.difference(&misfits).cloned().collect();
    candidates.sort();
    let mut groups = halves(candidates);
    while let Some(group) = groups.pop() {
        group.iter().for_each(|callee| {
            refused.remove(callee);
        });
        match check(&refused, &log) {
            Ok(checked) => result = Ok(checked),
            Err(_) => {
                refused.extend(group.iter().cloned());
                groups.extend(halves(group));
            }
        }
    }
    result
}

/// Splits a group of callees that did not check together, or returns nothing for a single one.
fn halves(mut group: Vec<String>) -> Vec<Vec<String>> {
    if group.len() < 2 {
        return Vec::new();
    }
    let rest = group.split_off(group.len() / 2);
    vec![group, rest]
}

impl Checker {
    /// Returns whether any of `args` unpacks a source that may hold string keys the checker
    /// cannot see. A named argument or a keyed literal is visible, and a hash keyed only by
    /// integers unpacks as its value list.
    pub(crate) fn unpacks_unknown_keys(&mut self, args: &[Expr], env: &TypeEnv) -> bool {
        args.iter().any(|arg| match &arg.kind {
            ExprKind::Spread(source) if !matches!(source.kind, ExprKind::ArrayLiteralAssoc(_)) => {
                !self.is_proven_list(source, env)
                    && !matches!(self.infer_type(source, env),
                        Ok(PhpType::AssocArray { key, .. }) if *key == PhpType::Int)
            }
            _ => false,
        })
    }

    /// Records that `callee`'s variadic takes the descriptor container, unless an earlier check
    /// of the program showed that its body does not accept it.
    pub(crate) fn admits_unpacked_names(&mut self, callee: &str) -> bool {
        let variants = self.function_variant_groups.get(callee);
        if self.unpacked_names_refused.contains(callee)
            || variants.into_iter().flatten().any(|name| self.unpacked_names_refused.contains(name))
        {
            return false;
        }
        self.unpacked_names_promoted.insert(callee.to_string());
        self.exact_collectors_wanted.insert(callee.to_string());
        if let Some(variants) = self.function_variant_groups.get(callee) {
            self.exact_collectors_wanted.extend(variants.iter().cloned());
        }
        true
    }

    /// Returns the type `callee`'s body reads its by-value collector with, given its `stored`
    /// type, and records whether that is the exact `array` view lowering has to provide.
    pub(crate) fn exact_collector_body_type(&mut self, callee: &str, stored: PhpType) -> PhpType {
        if self.exact_collectors_wanted.contains(callee)
            && stored == crate::types::signatures::descriptor_variadic_container()
        {
            self.exact_collector_bodies.insert(callee.to_string());
            return PhpType::php_array();
        }
        self.exact_collector_bodies.remove(callee);
        stored
    }

    /// Records that `callee`'s body reported an error, when it read its collector as an exact
    /// `array`, so the next check of the program leaves that collector alone.
    pub(crate) fn note_exact_collector_error(&mut self, callee: &str) {
        if self.exact_collector_bodies.contains(callee) {
            self.exact_collector_misfits.insert(callee.to_string());
        }
    }

    /// Moves the declared by-value collector of a callee that may receive names to the descriptor
    /// container, whichever call resolves its body.
    pub(crate) fn apply_unpacked_names_container(
        &self,
        name: &str,
        decl: &FnDecl,
        param_types: &mut [(String, PhpType)],
    ) {
        if !self.exact_collectors_wanted.contains(name) || !collects_declared_values(decl) {
            return;
        }
        if let Some((_, stored @ PhpType::Array(_))) = param_types.get_mut(decl.params.len()) {
            *stored = crate::types::signatures::descriptor_variadic_container();
        }
    }

    /// Promotes the functions and static methods a callable string can name when a call through a callee the
    /// checker does not know unpacks unknown keys: lowering may still find the callee.
    pub(crate) fn promote_callable_names_for_unpack(
        &mut self,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        if !self.unpacks_unknown_keys(args, env) {
            return Ok(());
        }
        let methods: Vec<(String, String)> = self.indirect_function_names.iter()
            .filter_map(|name| name.split_once("::"))
            .flat_map(|(class, method)| {
                self.classes.keys().filter(move |name| php_symbol_key(name) == class)
                    .map(move |name| (name.clone(), method.to_string()))
            })
            .collect();
        for (class, method) in methods {
            self.promote_method_variadic_for_unpack(&class, &method, args, env);
        }
        let mut names: Vec<String> = self.fn_decls.keys().chain(self.function_variant_groups.keys())
            .filter(|name| self.indirect_function_names.contains(&php_symbol_key(name)))
            .filter(|name| !self.exact_collectors_wanted.contains(*name))
            .cloned()
            .collect();
        names.sort();
        for name in names {
            let variants = self.function_variant_groups.get(&name).cloned();
            let bodies = variants.clone().unwrap_or_else(|| vec![name.clone()]);
            if !bodies.iter().all(|body| self.fn_decls.get(body).is_some_and(collects_declared_values))
                || !self.admits_unpacked_names(&name)
            {
                continue;
            }
            for body in &bodies {
                if self.resolving_functions.contains(body) {
                    let container = crate::types::signatures::descriptor_variadic_container();
                    self.in_flight_variadic_tails.entry(body.clone()).or_insert(container);
                } else if let (Some(decl), Some(sig)) =
                    (self.fn_decls.get(body).cloned(), self.functions.get(body).cloned())
                {
                    self.resolve_function_signature(body, &decl, sig.params)?;
                }
            }
            if variants.is_some() && self.functions.contains_key(&name) {
                self.remove_function_signature(&name);
                self.completed_function_signatures.remove(&name);
                self.ensure_function_variant_group_signature(&name, crate::span::Span::dummy())?;
            }
        }
        Ok(())
    }

    /// Promotes the declared variadic of every method a call to `class_name::method_key` can
    /// select when the call unpacks unknown keys. `class_name` may name an interface.
    pub(crate) fn promote_method_variadic_for_unpack(
        &mut self,
        class_name: &str,
        method_key: &str,
        args: &[Expr],
        env: &TypeEnv,
    ) {
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            self.promote_method_variadic(class_name, method_key, |checker| {
                checker.unpacks_unknown_keys(args, env)
            });
        }
    }

    /// Promotes them for `call_user_func_array([$object, 'm'], $args)`, whose array is only known
    /// at run time.
    pub(crate) fn promote_method_variadic_for_runtime_array(&mut self, class_name: &str, method: &str) {
        self.promote_method_variadic(class_name, &php_symbol_key(method), |_| true);
    }

    /// Promotes the methods `class_name::method_key` can select, when one of them declares a
    /// variadic, `receives_names` says that the call may pass names, and every body accepts them.
    fn promote_method_variadic(
        &mut self,
        class_name: &str,
        method_key: &str,
        receives_names: impl FnOnce(&mut Self) -> bool,
    ) {
        let family = self.method_family(class_name, method_key);
        let label = |name: &str| format!("{name}::{method_key}");
        let collects = family.iter().any(|name| {
            !self.exact_collectors_wanted.contains(&label(name))
                && self.method_signatures(name, method_key).any(|sig| {
                    crate::types::signatures::variadic_param_index(sig).is_some_and(|index| {
                        !sig.ref_params.get(index).copied().unwrap_or(false)
                            && sig.declared_params.get(index).copied().unwrap_or(false)
                    })
                })
        });
        if !collects
            || family.iter().any(|name| self.unpacked_names_refused.contains(&label(name)))
            || !receives_names(self)
            || !self.admits_unpacked_names(&label(class_name))
        {
            return;
        }
        // An interface only enums implement keeps its storage: such a call binds against the
        // selected case's own method, through an adapter that reboxes an equal-arity collector.
        let enums_only = family.iter().all(|name| {
            !self.classes.contains_key(name) || self.enums.contains_key(name)
        });
        for name in family {
            self.exact_collectors_wanted.insert(label(&name));
            if let Some(info) = self.classes.get_mut(&name) {
                for table in [&mut info.methods, &mut info.static_methods] {
                    table.get_mut(method_key).map(promote_variadic_to_descriptor_container);
                }
            } else if let Some(info) = self.interfaces.get_mut(&name).filter(|_| !enums_only) {
                for table in [&mut info.methods, &mut info.static_methods] {
                    table.get_mut(method_key).map(promote_variadic_to_descriptor_container);
                }
            }
        }
    }

    /// Promotes the declared variadic of every constructor when a construction whose class is only
    /// known at run time unpacks unknown keys: any class can be the one it names.
    pub(crate) fn promote_constructors_for_unpack(&mut self, args: &[Expr], env: &TypeEnv) {
        if !self.unpacks_unknown_keys(args, env) {
            return;
        }
        let mut names: Vec<String> = self.classes.iter()
            .filter(|(_, info)| info.methods.get("__construct")
                .is_some_and(|sig| sig.variadic.is_some()))
            .map(|(name, _)| name.clone())
            .collect();
        names.sort();
        for name in names {
            self.promote_method_variadic_for_unpack(&name, "__construct", args, env);
        }
    }

    /// Returns the instance and static signatures `owner` publishes for `method_key`.
    fn method_signatures<'a>(
        &'a self,
        owner: &str,
        method_key: &'a str,
    ) -> impl Iterator<Item = &'a FunctionSig> {
        let class = self.classes.get(owner).map(|info| [&info.methods, &info.static_methods]);
        let interface = self.interfaces.get(owner).map(|info| [&info.methods, &info.static_methods]);
        class.into_iter().chain(interface).flatten().filter_map(move |table| table.get(method_key))
    }

    /// Returns the classes and interfaces connected to `start` through inheritance that publish
    /// `method_key`: dispatch through any of them can reach the others' bodies.
    fn method_family(&self, start: &str, method_key: &str) -> BTreeSet<String> {
        let mut family = BTreeSet::from([start.to_string()]);
        loop {
            let mut found = Vec::new();
            for (name, info) in &self.classes {
                if !info.methods.contains_key(method_key) && !info.static_methods.contains_key(method_key) {
                    continue;
                }
                // Constructors answer to their own class chain, which `parent` covers.
                let linked = info.parent.iter().chain(&info.interfaces)
                    .filter(|other| self.method_signatures(other, method_key).next().is_some());
                let edge: Vec<&String> = std::iter::once(name).chain(linked).collect();
                if edge.iter().any(|name| family.contains(*name)) {
                    found.extend(edge.into_iter().filter(|name| !family.contains(*name)).cloned());
                }
            }
            if found.is_empty() {
                return family;
            }
            family.extend(found);
        }
    }
}

/// Returns whether `decl` ends in a by-value variadic with a declared element type.
fn collects_declared_values(decl: &FnDecl) -> bool {
    decl.variadic.is_some() && decl.variadic_type.is_some() && !decl.variadic_by_ref
}
