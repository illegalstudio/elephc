//! Purpose:
//! Retains typed-local contracts on persistent reference storage across eval activations.
//!
//! Called from:
//! - Typed declarations, reference promotion, alias binding, and reference write validation.
//!
//! Key details:
//! - Metadata owns no runtime cells; allocation tokens prevent stale contracts after address reuse.
//! - A compiled property stays bound after the activation that bound it returns, so property
//!   bindings are shared by every context of the thread.

use super::*;
use crate::ffi::array_references::{
    register_array_reference_cell, ArrayReferenceCellLifetime, ArrayReferenceRetirements,
};

/// One typed compiled property bound to a reference: its runtime cell, label and type.
#[derive(Clone)]
pub(crate) struct EvalPropertyBinding {
    /// Unowned address of the property's reference cell, or zero when it cannot be queried.
    pub(crate) cell: usize,
    /// PHP's `Class::$name`.
    pub(crate) property: String,
    pub(crate) ty: EvalParameterType,
    /// Position among all property bindings; zero until the context records it.
    pub(crate) order: u64,
}

/// Contracts attached to one live reference allocation, independent of its variable names.
pub(super) struct EvalLocalReferenceTypes {
    types: Vec<EvalParameterType>,
    lifetime: ArrayReferenceCellLifetime,
}

/// The typed compiled properties bound to one live reference allocation, most recent last.
struct EvalReferenceProperties {
    properties: Vec<EvalPropertyBinding>,
    lifetime: ArrayReferenceCellLifetime,
}

/// Every property binding of this thread, keyed by the address of the shared reference.
#[derive(Default)]
struct ReferencePropertyRegistry {
    entries: HashMap<usize, EvalReferenceProperties>,
    retirements: ArrayReferenceRetirements,
    /// Last position handed out by `next_alias_order`.
    order: u64,
}

thread_local! {
    static REFERENCE_PROPERTIES: RefCell<ReferencePropertyRegistry> = RefCell::default();
}

/// Forgets the property bindings of a finished web request; its heap is about to be reused.
pub(crate) fn reset_reference_properties() {
    REFERENCE_PROPERTIES.with(|registry| *registry.borrow_mut() = ReferencePropertyRegistry::default());
}

/// Returns the typed properties ever bound to the exact live reference allocation.
pub(crate) fn reference_properties(wrapper: RuntimeCellHandle) -> Vec<EvalPropertyBinding> {
    REFERENCE_PROPERTIES.with(|registry| {
        registry.borrow().entries.get(&(wrapper.as_ptr() as usize)).filter(|entry| entry.lifetime.is_live())
            .map(|entry| entry.properties.clone()).unwrap_or_default()
    })
}

/// Returns whether an alias slot kept pointing at the same reference cell.
pub(crate) fn same_reference_cell(
    previous: Option<&EvalReferenceTarget>, current: Option<&EvalReferenceTarget>,
) -> bool {
    matches!((previous, current),
        (Some(EvalReferenceTarget::Cell { cell: previous }), Some(EvalReferenceTarget::Cell { cell: current }))
            if previous == current)
}

impl ElephcEvalContext {
    /// Adds the contracts of a typed alias to shared persistent storage without retaining it.
    pub(crate) fn bind_local_reference_types(&mut self, cell: RuntimeCellHandle, types: &[EvalParameterType]) {
        for address in self.local_reference_retirements.take() { self.local_reference_types.remove(&address); }
        if types.is_empty() { return; }
        let address = cell.as_ptr() as usize;
        let entry = self.local_reference_types.entry(address).or_insert_with(|| EvalLocalReferenceTypes {
            types: Vec::new(),
            lifetime: register_array_reference_cell(address, &self.local_reference_retirements),
        });
        for ty in types {
            if !entry.types.contains(ty) { entry.types.push(ty.clone()); }
        }
    }

    /// Records that a typed compiled property shares `wrapper`, so writes to it keep that type
    /// for as long as the property still holds it.
    pub(crate) fn bind_reference_property(&mut self, wrapper: RuntimeCellHandle, mut binding: EvalPropertyBinding) {
        binding.order = self.next_alias_order();
        let address = wrapper.as_ptr() as usize;
        REFERENCE_PROPERTIES.with(|registry| {
            let registry = &mut *registry.borrow_mut();
            for retired in registry.retirements.take() { registry.entries.remove(&retired); }
            let entry = registry.entries.entry(address).or_insert_with(|| EvalReferenceProperties {
                properties: Vec::new(),
                lifetime: register_array_reference_cell(address, &registry.retirements),
            });
            entry.properties.retain(|known| known.cell != binding.cell || known.property != binding.property);
            entry.properties.push(binding);
        });
    }

    /// Returns whether any typed property may currently hold a shared reference.
    ///
    /// Element writes test this first, so a program that binds no typed property pays nothing.
    pub(crate) fn references_are_constrained(&self) -> bool {
        !self.native_static_reference_cells.is_empty() || !self.static_property_aliases.is_empty()
            || !self.dynamic_property_aliases.is_empty()
            || REFERENCE_PROPERTIES.with(|registry| !registry.borrow().entries.is_empty())
    }

    /// Returns the next position in the order properties were bound to references.
    pub(crate) fn next_alias_order(&mut self) -> u64 {
        REFERENCE_PROPERTIES.with(|registry| {
            let mut registry = registry.borrow_mut();
            registry.order += 1;
            registry.order
        })
    }

    /// Returns only the contracts belonging to the exact live reference allocation.
    pub(crate) fn local_reference_types(&self, cell: RuntimeCellHandle) -> Vec<EvalParameterType> {
        self.local_reference_types.get(&(cell.as_ptr() as usize)).filter(|entry| entry.lifetime.is_live())
            .map(|entry| entry.types.clone()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Released reference addresses must not impose their contracts on a later allocation.
    #[test]
    fn local_reference_contracts_retire_before_address_reuse() {
        use crate::eval_ir::EvalParameterTypeVariant;
        let allocation = Box::new(0_u8);
        let address = (&*allocation as *const u8) as usize;
        let cell = RuntimeCellHandle::from_raw(address as *mut _);
        let mut context = ElephcEvalContext::new();
        context.bind_local_reference_types(cell, &[EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false)]);
        assert_eq!(context.local_reference_types(cell), vec![EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false)]);
        crate::ffi::array_references::retire_array_reference_cell(address);
        assert!(context.local_reference_types(cell).is_empty());
        context.bind_local_reference_types(cell, &[EvalParameterType::new(vec![EvalParameterTypeVariant::String], false)]);
        assert_eq!(context.local_reference_types(cell), vec![EvalParameterType::new(vec![EvalParameterTypeVariant::String], false)]);
        crate::ffi::array_references::retire_array_reference_cell(address);
    }
}
