//! Purpose:
//! Checks that a variadic method's element type accepts the inherited or interface one.
//!
//! Called from:
//! - `crate::types::checker::driver`, after every class, interface and enum schema is built.
//!
//! Key details:
//! - The per-declaration schema checks compare the rest of the parameter shape. This part waits
//!   for the whole hierarchy, because an element type may name a class that is built later, such
//!   as the overriding class itself.
//! - The collector's name is not part of the contract.
//! - Only contracts whose two sides come from PHP source are compared, like the untyped-parameter
//!   check of `validate_signature_compatibility`. Enums compare every parameter type themselves.

use std::collections::HashMap;

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::Visibility;
use crate::span::Span;
use crate::types::traits::FlattenedClass;
use crate::types::FunctionSig;

use super::super::super::Checker;
use super::super::validation::{compare_variadic_element, declaration_is_source, VariadicElement};

/// What the variadic comparison found across the program.
#[derive(Default)]
struct Findings {
    errors: Vec<CompileError>,
    /// Folded method names whose collectors should move to shared storage, with the error to
    /// report when the compiled program would misread the elements without it.
    shared: Vec<(String, Option<CompileError>)>,
}

/// Reports each registered class or interface method whose collector narrows its contract's, and
/// asks for shared storage where the two store the same values differently.
/// Classes and interfaces whose schema was rejected are absent from the metadata and skipped.
pub(crate) fn validate_variadic_contracts(
    checker: &mut Checker,
    classes: &[FlattenedClass],
) -> Vec<CompileError> {
    let Findings { errors, shared } = compare_contracts(checker, classes);
    for (key, unshared_error) in shared {
        checker.request_shared_method_storage(key, unshared_error);
    }
    errors
}

/// Compares every variadic method with its contracts, without changing the checker.
fn compare_contracts(checker: &Checker, classes: &[FlattenedClass]) -> Findings {
    let mut findings = Findings::default();
    for class in classes {
        validate_class(checker, class, &mut findings);
    }
    let mut interfaces: Vec<&String> = checker.interfaces.keys().collect();
    interfaces.sort();
    for name in interfaces {
        validate_interface(checker, name, &mut findings);
    }
    findings
}

/// Compares one class's variadic methods with its parent class and the interfaces it implements.
fn validate_class(checker: &Checker, class: &FlattenedClass, findings: &mut Findings) {
    let Some(info) = checker.classes.get(&class.name) else { return };
    let parent = info.parent.as_ref().and_then(|name| checker.classes.get(name));
    for is_static in [false, true] {
        let (methods, owners) = if is_static {
            (&info.static_methods, &info.static_method_declaring_classes)
        } else {
            (&info.methods, &info.method_declaring_classes)
        };
        for (key, sig) in sorted_variadics(methods) {
            let owner = owners.get(key).unwrap_or(&class.name);
            if !declaration_is_source(checker, owner) { continue; }
            let method = class.methods.iter()
                .find(|method| method.is_static == is_static && php_symbol_key(&method.name) == key);
            let span = method.map_or(class.span, |method| method.span);
            let name = method.map_or(key, |method| method.name.as_str());
            // PHP checks a constructor against interfaces only, and a private method against
            // nothing the child declares.
            let overridden = parent.filter(|_| key != "__construct").and_then(|parent| {
                let (sigs, owners, visibilities) = if is_static {
                    (&parent.static_methods, &parent.static_method_declaring_classes,
                        &parent.static_method_visibilities)
                } else {
                    (&parent.methods, &parent.method_declaring_classes, &parent.method_visibilities)
                };
                (visibilities.get(key) != Some(&Visibility::Private)
                    && owners.get(key).is_none_or(|owner| declaration_is_source(checker, owner)))
                    .then(|| sigs.get(key)).flatten()
            });
            // An unchanged inherited method already met the interfaces of its own class.
            let implemented = info.interfaces.iter()
                .filter(|interface| method.is_some()
                    || parent.is_none_or(|parent| !parent.interfaces.contains(*interface)))
                .filter_map(|interface| interface_contract(checker, interface, key, is_static));
            let contracts = overridden.map(|sig| (sig, "overriding")).into_iter()
                .chain(implemented.map(|sig| (sig, "implementing interface")));
            report_first(checker, span, &class.name, name, is_static, sig, contracts, findings);
        }
    }
}

/// Compares one interface's variadic methods with those of the interfaces it extends.
fn validate_interface(checker: &Checker, interface: &str, findings: &mut Findings) {
    let info = &checker.interfaces[interface];
    if info.parents.is_empty() { return; }
    for is_static in [false, true] {
        let (methods, owners) = if is_static {
            (&info.static_methods, &info.static_method_declaring_interfaces)
        } else {
            (&info.methods, &info.method_declaring_interfaces)
        };
        for (key, sig) in sorted_variadics(methods) {
            if !owners.get(key).is_none_or(|owner| declaration_is_source(checker, owner)) { continue; }
            let declared = info.method_decls.iter()
                .find(|method| method.is_static == is_static && php_symbol_key(&method.name) == key);
            let span = declared.map_or(info.declaration_span, |method| method.span);
            let name = declared.map_or(key, |method| method.name.as_str());
            let context = if declared.is_some() { "redeclaring interface" } else { "combining interface parent" };
            let contracts = info.parents.iter()
                .filter_map(|parent| interface_contract(checker, parent, key, is_static))
                .map(|sig| (sig, context));
            report_first(checker, span, interface, name, is_static, sig, contracts, findings);
        }
    }
}

/// Returns the source-declared signature `interface` requires for a method, if it has one.
fn interface_contract<'a>(
    checker: &'a Checker, interface: &str, key: &str, is_static: bool,
) -> Option<&'a FunctionSig> {
    let info = checker.interfaces.get(interface)?;
    let (methods, owners) = if is_static {
        (&info.static_methods, &info.static_method_declaring_interfaces)
    } else {
        (&info.methods, &info.method_declaring_interfaces)
    };
    let owner = owners.get(key).map_or(interface, String::as_str);
    methods.get(key).filter(|_| declaration_is_source(checker, owner))
}

/// Lists the variadic methods in name order, so diagnostics do not depend on map order.
fn sorted_variadics(methods: &HashMap<String, FunctionSig>) -> Vec<(&str, &FunctionSig)> {
    let mut variadics: Vec<_> = methods.iter()
        .filter(|(_, sig)| sig.variadic.is_some())
        .map(|(key, sig)| (key.as_str(), sig))
        .collect();
    variadics.sort_by_key(|(key, _)| *key);
    variadics
}

/// Records the first contract `sig` breaks; later ones usually repeat the same declaration.
#[allow(clippy::too_many_arguments)]
fn report_first<'a>(
    checker: &Checker, span: Span, owner: &str, method: &str, is_static: bool, sig: &FunctionSig,
    contracts: impl Iterator<Item = (&'a FunctionSig, &'static str)>, findings: &mut Findings,
) {
    let kind = if is_static { "static method" } else { "method" };
    let collector = sig.variadic.as_deref().unwrap_or_default();
    for (contract, context) in contracts {
        let changed = |reason: &str| CompileError::new(span, &format!(
            "Cannot change variadic parameter shape when {context} {kind}: {owner}::{method} \
             (${collector} {reason})",
        ));
        match compare_variadic_element(checker, span, sig, contract) {
            Ok(VariadicElement::Accepts) => continue,
            Ok(VariadicElement::PrefersSharedStorage) => {
                findings.shared.push((php_symbol_key(method), None));
                continue;
            }
            Ok(VariadicElement::NeedsSharedStorage) => {
                findings.shared.push((php_symbol_key(method), Some(changed(
                    "stores its elements differently from the inherited variadic, which this \
                     method body does not support"))));
                continue;
            }
            Ok(VariadicElement::Narrows) => findings.errors.push(
                changed("must accept every type the inherited variadic accepts")),
            Err(error) => findings.errors.extend(error.flatten()),
        }
        return;
    }
}
