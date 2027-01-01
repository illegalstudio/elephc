//! Purpose:
//! Chooses the typed by-reference parameters (`int &$y`) that take a boxed `mixed` cell instead
//! of the caller's raw word, because their body binds them into an array's reference entry.
//!
//! Called from:
//! - `crate::types::checker::driver` repeats the check until no new parameter needs the cell.
//! - The array-write and by-reference argument checks record the parameters that need it.
//! - `Checker::resolve_declared_param_storage_hint()` publishes the boxed storage.
//!
//! Key details:
//! - The entry of `$array[$key] = &$y;` owns a managed cell with a boxed payload. Sharing it with
//!   the caller, as PHP does, needs the caller to pass that same kind of cell.
//! - Only the body shows the bind, while callers are typed from the signature, so the parameters
//!   are found in one pass and installed before the next. The set only grows.
//! - Every override of a method has one ABI: a parameter is boxed in the whole class hierarchy,
//!   and in every include-loaded variant of a function.
//! - `param_type_exprs` keeps the declaration. EIR lowering checks and converts the argument
//!   against it on entry, as PHP's `RECV` does.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{ClassMethod, Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// One parameter: the span of the function, method or closure that declares it, and its name.
pub(crate) type RefParamSite = (Span, String);

/// Returns whether a by-reference parameter of this declared type can take a boxed cell instead.
///
/// Pointers, buffers and other compiler extensions have no boxed payload to share.
fn has_boxed_form(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::Str
            | PhpType::TaggedScalar
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Iterable
            | PhpType::Object(_)
    )
}

impl Checker {
    /// Returns the storage of by-reference parameter `name`, declared as `ty` at `span`.
    pub(crate) fn boxed_ref_param_storage(&self, ty: PhpType, span: Span, name: &str) -> PhpType {
        if has_boxed_form(&ty) && self.boxed_ref_params.contains(&(span, name.to_string())) {
            PhpType::Mixed
        } else {
            ty
        }
    }

    /// Returns the unboxed by-reference parameter whose incoming cell `name` still shares,
    /// directly or through `$name = &$param`.
    pub(crate) fn raw_ref_param_root(&self, name: &str) -> Option<&str> {
        let root = self.raw_ref_param_aliases.get(name).map_or(name, String::as_str);
        let (root, _) = self.raw_ref_params.get_key_value(root)?;
        (root != name || self.active_external_ref_bindings.contains(name)).then_some(root.as_str())
    }

    /// Records what `$target = &$source` makes `target` share with a by-reference parameter.
    pub(crate) fn record_raw_ref_param_alias(&mut self, target: &str, source: &Expr) {
        let root = match &source.kind {
            ExprKind::Variable(name) => self.raw_ref_param_root(name).map(str::to_string),
            _ => None,
        };
        match root {
            Some(root) => self.raw_ref_param_aliases.insert(target.to_string(), root),
            None => self.raw_ref_param_aliases.remove(target),
        };
    }

    /// Records that the parameter behind local `name`, if it is unboxed, needs a boxed cell.
    pub(crate) fn require_boxed_ref_param(&mut self, name: &str) -> bool {
        let Some(root) = self.raw_ref_param_root(name).map(str::to_string) else {
            return false;
        };
        if !self.raw_ref_params.get(&root).is_some_and(has_boxed_form) {
            return false;
        }
        self.required_boxed_ref_params.insert((self.current_callable_span, root));
        true
    }

    /// Records the parameter bound by `$array[$key] = &$param` unless the array can lend it an
    /// element of its own layout: a packed array of the parameter's type keeps raw storage.
    pub(crate) fn record_reference_entry_bind(&mut self, array: &str, value: &Expr, env: &TypeEnv) {
        let ExprKind::Reference(source) = &value.kind else {
            return;
        };
        let ExprKind::Variable(name) = &source.kind else {
            return;
        };
        let payload = self.raw_ref_params.get(name).map(PhpType::codegen_repr);
        let keeps_raw_storage = matches!(env.get(array), Some(PhpType::Array(element))
            if payload.is_some_and(|payload| element.codegen_repr() == payload));
        if !keeps_raw_storage {
            self.require_boxed_ref_param(name);
        }
    }

    /// Returns the recorded parameters with those that must share their ABI.
    pub(crate) fn boxed_ref_param_families(&self) -> HashSet<RefParamSite> {
        let mut sites = self.required_boxed_ref_params.clone();
        for variants in self.function_variant_groups.values() {
            let decls: Vec<_> = variants.iter().filter_map(|name| self.fn_decls.get(name)).collect();
            for decl in &decls {
                for (index, name) in decl.params.iter().enumerate() {
                    if self.required_boxed_ref_params.contains(&(decl.span, name.clone())) {
                        sites.extend(decls.iter().filter_map(|other| {
                            Some((other.span, other.params.get(index)?.clone()))
                        }));
                    }
                }
            }
        }
        let hierarchies = self.class_hierarchies();
        let methods = || {
            let classes = self.classes.iter().map(|(name, info)| (name, &info.method_decls));
            let interfaces = self.interfaces.iter().map(|(name, info)| (name, &info.method_decls));
            classes.chain(interfaces).flat_map(|(owner, methods)| {
                let hierarchy = hierarchies.get(&php_symbol_key(owner)).copied();
                methods.iter().map(move |method| (hierarchy, method))
            })
        };
        // A trait method keeps its span in every class that imports it, so one more round can
        // carry a parameter from one hierarchy to another.
        loop {
            let slots: HashSet<(Option<usize>, String, usize)> = methods()
                .flat_map(|(hierarchy, method)| {
                    ref_param_sites(method)
                        .filter(|(_, site)| sites.contains(site))
                        .map(move |(index, _)| (hierarchy, php_symbol_key(&method.name), index))
                        .collect::<Vec<_>>()
                })
                .collect();
            let known = sites.len();
            sites.extend(methods().flat_map(|(hierarchy, method)| {
                ref_param_sites(method)
                    .filter(|(index, _)| {
                        slots.contains(&(hierarchy, php_symbol_key(&method.name), *index))
                    })
                    .map(|(_, site)| site)
                    .collect::<Vec<_>>()
            }));
            if sites.len() == known {
                return sites;
            }
        }
    }

    /// Numbers the groups of classes and interfaces connected by `extends` or `implements`.
    fn class_hierarchies(&self) -> HashMap<String, usize> {
        let mut neighbours: HashMap<String, Vec<String>> = HashMap::new();
        let classes = self.classes.iter()
            .map(|(name, info)| (name, info.parent.iter().chain(&info.interfaces).collect::<Vec<_>>()));
        let interfaces = self.interfaces.iter()
            .map(|(name, info)| (name, info.parents.iter().collect::<Vec<_>>()));
        for (name, supertypes) in classes.chain(interfaces) {
            let name = php_symbol_key(name);
            neighbours.entry(name.clone()).or_default();
            for supertype in supertypes {
                let supertype = php_symbol_key(supertype);
                neighbours.entry(supertype.clone()).or_default().push(name.clone());
                neighbours.entry(name.clone()).or_default().push(supertype);
            }
        }
        let mut groups = HashMap::new();
        for (group, start) in neighbours.keys().enumerate() {
            let mut pending = vec![start];
            while let Some(name) = pending.pop() {
                if !groups.contains_key(name) {
                    groups.insert(name.clone(), group);
                    pending.extend(&neighbours[name]);
                }
            }
        }
        groups
    }
}

/// Lists the by-reference parameters of `method` with their positions.
fn ref_param_sites(method: &ClassMethod) -> impl Iterator<Item = (usize, RefParamSite)> + '_ {
    method.params.iter().enumerate()
        .filter(|(_, (_, _, _, by_ref))| *by_ref)
        .map(|(index, (name, ..))| (index, (method.span, name.clone())))
}
