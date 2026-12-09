//! Purpose:
//! Program-wide pre-pass that stores an UNTYPED static property as a boxed `Mixed` slot when the
//! program takes a reference to it or addresses it through a run-time class, so a store of any
//! type through the alias lands in storage that can hold it.
//!
//! Called from:
//! - `crate::types::checker::driver::check_bodies`, once, before any body is checked.
//!
//! Key details:
//! - An untyped static property is php `mixed`; its Int or Str slot is only a storage choice
//!   inferred from the default. A declared-typed static keeps its typed slot and is never touched.
//! - A reference is `$x = &A::$p`, `return A::$p` inside a by-reference function or method, or
//!   `f(A::$p)` for a by-reference parameter of a named function. Receivers are resolved against
//!   the enclosing class (`self`, `static`, `parent`, a name).
//! - A `$c::$p` receiver names no class at compile time, so every untyped static called `p` is
//!   widened.
//! - The slot is shared by every class that inherits it, so the widening applies to each class
//!   that resolves the property to the same declaring class.
//! - A static passed to a by-reference parameter of a method counts for the receiver's class when the
//!   syntax names it (`$this`, `new C`, `C::`, `self::`, `static::`, `parent::`, walking ancestors);
//!   with any other receiver, when any method of that name
//!   declares the position by-reference (the receiver's class is not known at this point).

use crate::fast_hash::FastMap as HashMap;
use crate::parser::ast::{
    visit::{self, Node},
    Expr, ExprKind, StaticReceiver, Stmt, StmtKind,
};
use crate::types::PhpType;

use super::Checker;

/// One referenced static property: the enclosing class scope, its receiver, and its name.
type Referenced = (Option<String>, StaticReceiver, String);

/// Lowercased class name without a leading separator.
fn class_key(name: &str) -> String {
    name.trim_start_matches('\\').to_ascii_lowercase()
}

/// By-reference parameter flags of the program's callees, read from the declarations.
///
/// Keys: a function's lowercased name; `class::method` for each class method; `::method` for the
/// union over every class declaring that name (the fallback when a call's receiver class is not
/// known from the syntax alone: a variable of unknown type).
#[derive(Default)]
struct Callees {
    flags: HashMap<String, Vec<bool>>,
    parents: HashMap<String, String>,
}

impl Callees {
    /// Records the by-reference flags of one class's methods under both key shapes.
    fn add_methods(&mut self, class: &str, methods: &[crate::parser::ast::ClassMethod]) {
        for method in methods {
            let name = method.name.to_ascii_lowercase();
            let declared: Vec<bool> = method.params.iter().map(|param| param.3).collect();
            let union = self.flags.entry(format!("::{name}")).or_default();
            for (index, flag) in declared.iter().enumerate() {
                if union.len() <= index {
                    union.push(false);
                }
                union[index] |= *flag;
            }
            self.flags.insert(format!("{}::{name}", class_key(class)), declared);
        }
    }

    /// Flags of `method` as `class` resolves it (the class or its nearest declaring ancestor),
    /// or the union over every class when `class` is not known.
    fn method_flags(&self, class: Option<&str>, method: &str) -> Option<&Vec<bool>> {
        let name = method.to_ascii_lowercase();
        let Some(class) = class else {
            return self.flags.get(&format!("::{name}"));
        };
        let mut current = Some(class.to_string());
        let mut guard = 0;
        while let Some(class) = current {
            if let Some(found) = self.flags.get(&format!("{class}::{name}")) {
                return Some(found);
            }
            guard += 1;
            if guard > 64 {
                break;
            }
            current = self.parents.get(&class).cloned();
        }
        None
    }
}

/// What the program's bodies reference: named-receiver statics and run-time-receiver names.
#[derive(Default)]
struct References {
    named: Vec<Referenced>,
    dynamic: Vec<String>,
    /// Property names with a run-time-class reference function (`__elephc_dsp_ref_<name>`).
    dsp_ref: Vec<String>,
}

impl Checker {
    /// Widens every untyped static property that the program references to a boxed `Mixed` slot.
    pub(crate) fn widen_referenced_untyped_statics(&mut self, program: &[Stmt]) {
        let mut found = References::default();
        // The checker's own signatures are not registered yet, so by-reference parameters are read
        // from the declarations themselves.
        let mut functions = Callees::default();
        visit::walk_stmts(program, &mut |stmt| match &stmt.kind {
            StmtKind::FunctionDecl { name, params, .. } => {
                functions.flags.insert(
                    name.trim_start_matches('\\').to_ascii_lowercase(),
                    params.iter().map(|param| param.3).collect(),
                );
            }
            StmtKind::ClassDecl { name, extends, methods, .. } => {
                if let Some(parent) = extends {
                    functions.parents.insert(class_key(name), class_key(parent.as_str()));
                }
                functions.add_methods(name, methods);
            }
            StmtKind::TraitDecl { name, methods, .. } | StmtKind::EnumDecl { name, methods, .. } => {
                functions.add_methods(name, methods);
            }
            _ => {}
        });
        let functions = &functions;
        visit::walk_stmts(program, &mut |stmt| match &stmt.kind {
            StmtKind::ClassDecl { name, methods, .. }
            | StmtKind::TraitDecl { name, methods, .. }
            | StmtKind::EnumDecl { name, methods, .. } => {
                for method in methods {
                    note_dsp_ref(&method.name, &mut found);
                    collect_references(Some(name), method.by_ref_return, &method.body, functions, &mut found);
                }
            }
            StmtKind::FunctionDecl { name, body, by_ref_return, .. } => {
                note_dsp_ref(name, &mut found);
                collect_references(None, *by_ref_return, body, functions, &mut found);
            }
            _ => {}
        });
        collect_references(None, false, program, functions, &mut found);
        for (scope, receiver, property) in found.named {
            let Some(class) = self.static_receiver_in_scope(scope.as_deref(), &receiver) else {
                continue;
            };
            self.widen_untyped_static(&class, &property);
        }
        for property in found.dsp_ref {
            self.box_heterogeneous_typed_statics(&property);
        }
        for property in found.dynamic {
            let classes: Vec<String> = self
                .classes
                .iter()
                .filter(|(_, info)| info.static_properties.iter().any(|(name, _)| *name == property))
                .map(|(name, _)| name.clone())
                .collect();
            for class in classes {
                self.widen_untyped_static(&class, &property);
            }
        }
    }

    /// Resolves a static receiver against an explicit enclosing class instead of the checker's
    /// current one.
    fn static_receiver_in_scope(&self, scope: Option<&str>, receiver: &StaticReceiver) -> Option<String> {
        let class = match receiver {
            StaticReceiver::Named(name) => name.as_str().to_string(),
            StaticReceiver::Self_ | StaticReceiver::Static => scope?.to_string(),
            StaticReceiver::Parent => self.classes.get(scope?.trim_start_matches('\\'))?.parent.clone()?,
            StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => return None,
        };
        Some(class.trim_start_matches('\\').to_string())
    }

    /// Stores the scalar-typed slots of `property` boxed when a run-time-class reference site
    /// (`__elephc_dsp_ref_<property>`) must alias the slot of classes that disagree on its storage.
    ///
    /// One by-reference function can return only one static representation, so a property whose
    /// declaring classes mix an int, a float, a string or a bool slot with a slot of another kind
    /// (or an already boxed untyped one) would hand back a COPY of the typed slot and lose every
    /// write through the alias. Boxing the typed scalar slots makes every arm return its real cell;
    /// the declaration moves to `boxed_static_declared_types`, which the weak-mode store guard and
    /// the typed-reference guard keep enforcing. A uniform population keeps its raw typed slots.
    fn box_heterogeneous_typed_statics(&mut self, property: &str) {
        let mut storage: Vec<PhpType> = Vec::new();
        let mut typed_scalar: Vec<String> = Vec::new();
        for (class, info) in &self.classes {
            let Some(declaring) = info.static_property_declaring_classes.get(property) else { continue };
            if declaring != class {
                continue;
            }
            let Some((_, ty)) = info.static_properties.iter().find(|(name, _)| name == property) else { continue };
            if !storage.contains(ty) {
                storage.push(ty.clone());
            }
            if info.declared_static_properties.contains(property)
                && matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
            {
                typed_scalar.push(class.clone());
            }
        }
        if storage.len() < 2 {
            return;
        }
        for declaring in typed_scalar {
            let Some(declared) = self
                .classes
                .get(&declaring)
                .and_then(|info| info.static_properties.iter().find(|(name, _)| name == property))
                .map(|(_, ty)| ty.clone())
            else {
                continue;
            };
            for info in self.classes.values_mut() {
                if info.static_property_declaring_classes.get(property) != Some(&declaring) {
                    continue;
                }
                info.boxed_static_declared_types.insert(property.to_string(), declared.clone());
                if let Some((_, ty)) = info.static_properties.iter_mut().find(|(name, _)| name == property) {
                    *ty = PhpType::Mixed;
                }
            }
        }
    }

    /// Stores `class::$property` as a boxed `Mixed` slot unless it is declared with a type.
    fn widen_untyped_static(&mut self, class: &str, property: &str) {
        let Some(info) = self.classes.get(class) else { return };
        if info.declared_static_properties.contains(property) {
            return;
        }
        let Some(declaring) = info.static_property_declaring_classes.get(property).cloned() else {
            return;
        };
        for info in self.classes.values_mut() {
            if info.static_property_declaring_classes.get(property) != Some(&declaring) {
                continue;
            }
            if let Some((_, ty)) = info.static_properties.iter_mut().find(|(name, _)| name == property) {
                *ty = PhpType::Mixed;
            }
        }
    }
}

/// Records the property a generated `__elephc_dsp_ref_<property>` dispatch function serves.
fn note_dsp_ref(function: &str, out: &mut References) {
    let function = function.trim_start_matches('\\');
    if let Some(property) = function.strip_prefix("__elephc_dsp_ref_") {
        if !out.dsp_ref.iter().any(|seen| seen == property) {
            out.dsp_ref.push(property.to_string());
        }
    }
}

/// Records `expr` when it is a static property access, as a named or a run-time receiver.
fn record_place(scope: Option<&String>, expr: &Expr, out: &mut References) {
    if let ExprKind::StaticPropertyAccess { receiver, property } = &expr.kind {
        match receiver {
            StaticReceiver::Dynamic(_) => out.dynamic.push(property.clone()),
            _ => out.named.push((scope.cloned(), receiver.clone(), property.clone())),
        }
    }
}

/// Collects the static properties `body` takes a reference to (`=&`, `return` in a by-ref
/// function, a by-reference argument) or addresses through a run-time class, with the class scope
/// the body runs under.
fn collect_references(
    scope: Option<&String>,
    by_ref_return: bool,
    body: &[Stmt],
    functions: &Callees,
    out: &mut References,
) {
    visit::walk_nodes(body, &mut |node| match node {
        Node::Stmt(stmt) => match &stmt.kind {
            StmtKind::RefAssign { source, .. } => record_place(scope, source, out),
            StmtKind::Return(Some(value)) if by_ref_return => record_place(scope, value, out),
            StmtKind::StaticPropertyAssign { receiver: StaticReceiver::Dynamic(_), property, .. }
            | StmtKind::StaticPropertyArrayPush { receiver: StaticReceiver::Dynamic(_), property, .. }
            | StmtKind::StaticPropertyArrayAssign { receiver: StaticReceiver::Dynamic(_), property, .. }
            | StmtKind::StaticPropertyElementRefAssign {
                receiver: StaticReceiver::Dynamic(_), property, ..
            } => out.dynamic.push(property.clone()),
            _ => {}
        },
        Node::Expr(expr) => match &expr.kind {
            ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Dynamic(_), property } => {
                out.dynamic.push(property.clone());
            }
            ExprKind::FunctionCall { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::StaticMethodCall { .. } => {
                let (ref_params, args) = match &expr.kind {
                    ExprKind::FunctionCall { name, args } => (
                        functions.flags.get(&name.as_str().trim_start_matches('\\').to_ascii_lowercase()),
                        args,
                    ),
                    ExprKind::MethodCall { object, method, args } => {
                        let class = match &object.kind {
                            ExprKind::This => scope.map(|scope| class_key(scope)),
                            ExprKind::NewObject { class_name, .. } => Some(class_key(class_name.as_str())),
                            _ => None,
                        };
                        (functions.method_flags(class.as_deref(), method), args)
                    }
                    ExprKind::StaticMethodCall { receiver, method, args } => {
                        let class = match receiver {
                            StaticReceiver::Named(name) => Some(class_key(name.as_str())),
                            StaticReceiver::Self_ | StaticReceiver::Static => scope.map(|scope| class_key(scope)),
                            StaticReceiver::Parent => scope
                                .and_then(|scope| functions.parents.get(&class_key(scope)).cloned()),
                            StaticReceiver::Generic(_) | StaticReceiver::Dynamic(_) => None,
                        };
                        (functions.method_flags(class.as_deref(), method), args)
                    }
                    _ => return,
                };
                let Some(ref_params) = ref_params else {
                    return;
                };
                for (index, arg) in args.iter().enumerate() {
                    if ref_params.get(index).copied().unwrap_or(false) {
                        record_place(scope, arg, out);
                    }
                }
            }
            _ => {}
        },
    });
}
