//! Purpose:
//! Collects compiled class-like activation overlays for native runtime metadata.
//!
//! Called from:
//! - The module-level codegen that emits the class-like activation registry.
//!
//! Key details:
//! - Names are sorted PHP lookup keys; compiler-injected declarations (dummy span) are skipped
//!   because they keep their always-active runtime behaviour.

use std::collections::BTreeSet;

use crate::ir::{Immediate, Module};
use crate::names::php_symbol_key;
use crate::parser::ast::ClassLikeKind;
use crate::span::Span;

/// Sorted PHP lookup keys whose interface metadata requires a runtime binding.
#[derive(Debug, Default)]
pub(super) struct ActivationRegistryNames {
    pub(super) interfaces: Vec<String>,
}

/// Collects the sorted lookup keys of every interface and class-like whose metadata needs a
/// runtime activation binding, from source spans that survive dead-code elimination.
pub(super) fn collect_activation_registry_names(module: &Module) -> ActivationRegistryNames {
    // Memoized: asked once the bodies were released, answered before (`precompute_body_facts`).
    let interfaces = module.scan_memo("classlike_activation::registry_names", || {
        scan_activation_registry_interfaces(module)
    });
    ActivationRegistryNames { interfaces: (*interfaces).clone() }
}

/// Walks the module for [`collect_activation_registry_names`].
fn scan_activation_registry_interfaces(module: &Module) -> Vec<String> {
    let mut interfaces = BTreeSet::new();
    // Source spans are retained after AST/EIR dead-code elimination. A
    // declaration after `throw` still needs an inactive cell; otherwise an
    // existence query falls back to immutable metadata and mistakes discovery
    // for PHP activation. Compiler-injected interfaces deliberately use the
    // dummy span and retain their always-active runtime behavior.
    for (name, info) in &module.interface_infos {
        if info.declaration_span == Span::dummy() {
            continue;
        }
        let key = php_symbol_key(name.trim_start_matches('\\'));
        interfaces.insert(key);
    }
    for event in activation_events(module).iter() {
        if event.kind == ClassLikeKind::Interface {
            interfaces.insert(php_symbol_key(&event.name));
        }
    }
    interfaces.into_iter().collect()
}

/// One `ClassLikeActivation` instruction of the module: the source that declares the class-like,
/// its kind, and its name.
#[derive(Debug, Clone)]
pub(super) struct ActivationEvent {
    pub(super) source: crate::ir::SourceId,
    pub(super) kind: ClassLikeKind,
    pub(super) name: String,
}

/// Every activation event of every body, in table order, scanned once (the bodies are gone by the
/// time the final passes ask; `precompute_body_facts` answers it first).
pub(super) fn activation_events(module: &Module) -> std::sync::Arc<Vec<ActivationEvent>> {
    module.scan_memo("classlike_activation::events", || {
        let mut events = Vec::new();
        for function in module.scan_bodies("classlike_activation::events") {
            for instruction in &function.instructions {
                let Some(Immediate::ClassLikeActivation(activation)) = &instruction.immediate else {
                    continue;
                };
                let Some(name) = module.data.strings.get(activation.name.as_raw() as usize) else {
                    continue;
                };
                events.push(ActivationEvent {
                    source: activation.source,
                    kind: activation.kind,
                    name: name.clone(),
                });
            }
        }
        events
    })
}

/// The (kind, lookup key) pairs that carry an activation event anywhere in the module, memoized.
pub(super) fn activation_keys(
    module: &Module,
) -> std::sync::Arc<std::collections::HashSet<(ClassLikeKind, String)>> {
    module.scan_memo("classlike_activation::keys", || {
        activation_events(module)
            .iter()
            .map(|event| (event.kind, php_symbol_key(event.name.trim_start_matches('\\'))))
            .collect()
    })
}

/// The request-local cell of a class, trait, enum or function whose declaration an activation
/// event raises, or `None` when the name has no event (it is active from the start, or unknown).
///
/// `name` is the name as asked; the lookup is case-insensitive and ignores a leading `\`.
pub(super) fn activation_cell(module: &Module, kind: ClassLikeKind, name: &str) -> Option<String> {
    let key = php_symbol_key(name.trim_start_matches('\\'));
    activation_keys(module)
        .contains(&(kind, key))
        .then(|| crate::names::classlike_activation_symbol(kind, name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Builder, Function, IrType, Op, Ownership, SourceCatalog, SourceId, Terminator};
    use crate::span::Span;
    use crate::types::PhpType;

    /// Checks the registry names are case-folded, deduplicated and filtered by declaration kind.
    #[test]
    fn activation_overlay_names_are_folded_deduplicated_and_kind_filtered() {
        let catalog = SourceCatalog::from_units([crate::resolver::SourceUnit {
            canonical_path: "/unit.php".into(), mode: crate::source::SourceMode::Php, source: "<?php".into(),
        }]).unwrap();
        let mut module = Module::with_source_catalog(crate::codegen::platform::Target::detect_host(), catalog);
        let interface = module.data.intern_string("Scope\\Probe");
        let class = module.data.intern_string("Scope\\ProbeClass");
        let mut function = Function::new("main".into(), IrType::Void, PhpType::Void);
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        for (kind, name) in [(ClassLikeKind::Interface, interface), (ClassLikeKind::Interface, interface), (ClassLikeKind::Class, class)] {
            builder.emit(Op::ClassLikeActivate, vec![], Some(Immediate::class_like_activation(
                SourceId::from_raw(0), Span::dummy(), kind, name,
            )), IrType::Void, PhpType::Void, Ownership::NonHeap);
        }
        builder.terminate(Terminator::Return { value: None });
        module.add_function(function);
        assert_eq!(collect_activation_registry_names(&module).interfaces, ["scope\\probe"]);
    }
}
