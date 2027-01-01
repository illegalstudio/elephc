//! Purpose:
//! Manages interfaces, traits, enums, dynamic objects, and runtime property aliases.
//!
//! Called from:
//! - Class-like declaration execution and object/property runtime paths.
//!
//! Key details:
//! - Enum cases, destructor state, aliases, and initialized-property markers stay context-owned.

use super::*;

impl ElephcEvalContext {
    /// Defines an eval-declared interface, failing if this context already has the name.
    pub fn define_interface(&mut self, interface: EvalInterface) -> bool {
        let key = normalize_class_name(interface.name());
        if self.interfaces.contains_key(&key)
            || self.classes.contains_key(&key)
            || self.traits.contains_key(&key)
            || self.enums.contains_key(&key)
            || self.class_aliases.contains_key(&key)
        {
            return false;
        }
        self.declared_interface_names
            .push(interface.name().to_string());
        #[cfg(not(test))]
        register_global_eval_interface(&interface);
        self.interfaces.insert(key, interface);
        true
    }

    /// Returns true when this eval context has a dynamic interface with the requested name.
    pub fn has_interface(&self, name: &str) -> bool {
        let key = normalize_class_name(name);
        self.interfaces.contains_key(&key)
            || self
                .class_aliases
                .get(&key)
                .is_some_and(|alias| alias.kind == EvalClassAliasKind::Interface)
    }

    /// Returns a dynamic eval interface by PHP case-insensitive interface name.
    pub fn interface(&self, name: &str) -> Option<&EvalInterface> {
        let key = normalize_class_name(name);
        if let Some(interface) = self.interfaces.get(&key) {
            return Some(interface);
        }
        let alias = self.class_aliases.get(&key)?;
        (alias.kind == EvalClassAliasKind::Interface)
            .then(|| self.interfaces.get(&normalize_class_name(&alias.target)))
            .flatten()
    }

    /// Returns interface names declared through eval or registered from generated metadata.
    pub fn declared_interface_names(&self) -> &[String] {
        &self.declared_interface_names
    }

    /// Registers a runtime-visible interface declaration name for `get_declared_interfaces()`.
    pub fn define_external_declared_interface_name(&mut self, name: &str) -> bool {
        push_external_declared_name(&mut self.declared_interface_names, name)
    }

    /// Defines an eval-declared trait, failing if this context already has the name.
    pub fn define_trait(&mut self, mut trait_decl: EvalTrait) -> bool {
        let key = normalize_class_name(trait_decl.name());
        if self.traits.contains_key(&key)
            || self.classes.contains_key(&key)
            || self.interfaces.contains_key(&key)
            || self.enums.contains_key(&key)
            || self.class_aliases.contains_key(&key)
        {
            return false;
        }
        trait_decl.declared_in(crate::diagnostic_site::current_file());
        self.declared_trait_names
            .push(trait_decl.name().to_string());
        #[cfg(not(test))]
        register_global_eval_trait(&trait_decl);
        self.traits.insert(key, trait_decl);
        true
    }

    /// Returns true when this eval context has a dynamic trait with the requested name.
    pub fn has_trait(&self, name: &str) -> bool {
        let key = normalize_class_name(name);
        self.traits.contains_key(&key)
            || self
                .class_aliases
                .get(&key)
                .is_some_and(|alias| alias.kind == EvalClassAliasKind::Trait)
    }

    /// Returns a dynamic eval trait by PHP case-insensitive trait name.
    pub fn trait_decl(&self, name: &str) -> Option<&EvalTrait> {
        let key = normalize_class_name(name);
        if let Some(trait_decl) = self.traits.get(&key) {
            return Some(trait_decl);
        }
        let alias = self.class_aliases.get(&key)?;
        (alias.kind == EvalClassAliasKind::Trait)
            .then(|| self.traits.get(&normalize_class_name(&alias.target)))
            .flatten()
    }

    /// Returns trait names declared through eval or registered from generated metadata.
    pub fn declared_trait_names(&self) -> &[String] {
        &self.declared_trait_names
    }

    /// Registers a runtime-visible trait declaration name for `get_declared_traits()`.
    pub fn define_external_declared_trait_name(&mut self, name: &str) -> bool {
        push_external_declared_name(&mut self.declared_trait_names, name)
    }

    /// Defines an eval-declared enum plus class-shaped metadata for dispatch.
    pub fn define_enum(&mut self, mut enum_decl: EvalEnum) -> bool {
        let key = normalize_class_name(enum_decl.name());
        if self.enums.contains_key(&key)
            || self.classes.contains_key(&key)
            || self.interfaces.contains_key(&key)
            || self.traits.contains_key(&key)
            || self.class_aliases.contains_key(&key)
        {
            return false;
        }
        enum_decl.declared_in(crate::diagnostic_site::current_file());
        self.declared_enum_names
            .push(enum_decl.name().trim_start_matches('\\').to_string());
        self.declared_class_names
            .push(enum_decl.name().trim_start_matches('\\').to_string());
        #[cfg(not(test))]
        register_global_eval_enum(&enum_decl);
        self.classes
            .insert(key.clone(), enum_decl.as_class_metadata());
        self.enums.insert(key, enum_decl);
        true
    }

    /// Returns true when this eval context has a dynamic enum with the requested name.
    pub fn has_enum(&self, name: &str) -> bool {
        let key = normalize_class_name(name);
        self.enums.contains_key(&key)
            || self
                .class_aliases
                .get(&key)
                .is_some_and(|alias| alias.kind == EvalClassAliasKind::Enum)
    }

    /// Returns a dynamic eval enum by PHP case-insensitive enum name.
    pub fn enum_decl(&self, name: &str) -> Option<&EvalEnum> {
        let key = normalize_class_name(name);
        if let Some(enum_decl) = self.enums.get(&key) {
            return Some(enum_decl);
        }
        let alias = self.class_aliases.get(&key)?;
        (alias.kind == EvalClassAliasKind::Enum)
            .then(|| self.enums.get(&normalize_class_name(&alias.target)))
            .flatten()
    }

    /// Resolves an enum name or enum alias to the canonical eval enum spelling.
    pub fn resolve_enum_name(&self, name: &str) -> Option<String> {
        let key = normalize_class_name(name);
        if let Some(enum_decl) = self.enums.get(&key) {
            return Some(enum_decl.name().to_string());
        }
        self.class_aliases.get(&key).and_then(|alias| {
            (alias.kind == EvalClassAliasKind::Enum).then(|| alias.target.clone())
        })
    }

    /// Returns enum names declared through eval in PHP-visible order.
    pub fn declared_enum_names(&self) -> &[String] {
        &self.declared_enum_names
    }

    /// Returns a materialized singleton case object for one eval enum case.
    pub fn enum_case(&self, enum_name: &str, case_name: &str) -> Option<RuntimeCellHandle> {
        let enum_name = self
            .resolve_enum_name(enum_name)
            .unwrap_or_else(|| enum_name.trim_start_matches('\\').to_string());
        self.enum_cases
            .get(&(
                normalize_class_name(&enum_name),
                normalize_enum_case_name(case_name),
            ))
            .copied()
            .map(RuntimeCellHandle::borrowed)
    }

    /// Stores a materialized singleton case object and returns any replaced distinct cell.
    pub fn set_enum_case(
        &mut self,
        enum_name: &str,
        case_name: &str,
        cell: RuntimeCellHandle,
    ) -> Option<RuntimeCellHandle> {
        let previous = self.enum_cases.insert(
            (
                normalize_class_name(enum_name),
                normalize_enum_case_name(case_name),
            ),
            cell,
        );
        previous.filter(|previous| *previous != cell)
    }

    /// Returns a materialized backing value for one eval backed-enum case.
    pub fn enum_case_value(&self, enum_name: &str, case_name: &str) -> Option<RuntimeCellHandle> {
        let enum_name = self
            .resolve_enum_name(enum_name)
            .unwrap_or_else(|| enum_name.trim_start_matches('\\').to_string());
        self.enum_case_values
            .get(&(
                normalize_class_name(&enum_name),
                normalize_enum_case_name(case_name),
            ))
            .copied()
            .map(RuntimeCellHandle::borrowed)
    }

    /// Stores a materialized backing value and returns any replaced distinct cell.
    pub fn set_enum_case_value(
        &mut self,
        enum_name: &str,
        case_name: &str,
        cell: RuntimeCellHandle,
    ) -> Option<RuntimeCellHandle> {
        let previous = self.enum_case_values.insert(
            (
                normalize_class_name(enum_name),
                normalize_enum_case_name(case_name),
            ),
            cell,
        );
        previous.filter(|previous| *previous != cell)
    }

    /// Records that one runtime object handle was created for an eval-declared class.
    pub fn register_dynamic_object(&mut self, identity: u64, class_name: &str) {
        self.clear_eval_reflection_identity(identity);
        let class_name = self
            .resolve_class_name(class_name)
            .unwrap_or_else(|| class_name.to_string());
        self.dynamic_objects
            .insert(identity, normalize_class_name(&class_name));
        crate::ffi::dynamic_destructors::register_dynamic_object_context(identity, self as *mut Self);
        self.dynamic_destructing_objects.remove(&identity);
        self.dynamic_destructed_objects.remove(&identity);
        self.dynamic_initialized_properties
            .retain(|(object, _)| *object != identity);
    }

    /// Removes one dynamic object identity and all per-object eval metadata.
    pub fn forget_dynamic_object(&mut self, identity: u64) {
        self.clear_eval_reflection_identity(identity);
        self.dynamic_objects.remove(&identity);
        self.closure_objects.remove(&identity);
        self.dynamic_destructing_objects.remove(&identity);
        self.dynamic_destructed_objects.remove(&identity);
        self.dynamic_property_aliases
            .retain(|(object, _), _| *object != identity);
        self.dynamic_initialized_properties
            .retain(|(object, _)| *object != identity);
        crate::ffi::dynamic_destructors::unregister_dynamic_object(identity);
    }

    /// Removes this context from the process-local dynamic object destructor registry.
    pub fn unregister_dynamic_object_context(&self) {
        crate::ffi::dynamic_destructors::unregister_dynamic_objects_for_context(
            self as *const Self as *mut Self,
        );
    }

    /// Returns the dynamic eval class metadata associated with one object identity.
    pub fn dynamic_object_class(&self, identity: u64) -> Option<&EvalClass> {
        if let Some(class_key) = self.dynamic_objects.get(&identity) {
            return self.classes.get(class_key);
        }
        #[cfg(not(test))]
        {
            let owner = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)?;
            let owner = unsafe { owner.as_ref()? };
            if owner.abi_version() != ABI_VERSION {
                return None;
            }
            let class_key = owner.dynamic_objects.get(&identity)?;
            self.classes.get(class_key)
        }
        #[cfg(test)]
        {
            None
        }
    }

    /// Returns the PHP-visible eval class name associated with one dynamic object identity.
    pub fn dynamic_object_class_name(&self, identity: u64) -> Option<String> {
        if self.closure_objects.contains_key(&identity) {
            return Some(String::from("Closure"));
        }
        if let Some(class) = self.dynamic_object_class(identity) {
            return Some(class.name().trim_start_matches('\\').to_string());
        }
        #[cfg(not(test))]
        {
            let owner = crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)?;
            let owner = unsafe { owner.as_ref()? };
            if owner.abi_version() != ABI_VERSION {
                return None;
            }
            owner
                .dynamic_object_class(identity)
                .map(|class| class.name().trim_start_matches('\\').to_string())
        }
        #[cfg(test)]
        {
            None
        }
    }

    /// Marks one dynamic object's destructor as active if it has not already run.
    pub fn begin_dynamic_object_destructor(&mut self, identity: u64) -> bool {
        if self.dynamic_destructed_objects.contains(&identity) {
            return false;
        }
        if !self.dynamic_destructing_objects.insert(identity) {
            return false;
        }
        self.dynamic_destructed_objects.insert(identity);
        true
    }

    /// Clears the active destructor guard for one dynamic object identity.
    pub fn finish_dynamic_object_destructor(&mut self, identity: u64) {
        self.dynamic_destructing_objects.remove(&identity);
    }

    /// Suppresses destructor execution for a receiver whose construction did not complete.
    pub fn suppress_dynamic_object_destructor(&mut self, identity: u64) {
        self.dynamic_destructed_objects.insert(identity);
    }

    /// Reports an executed or suppressed destructor, including failed construction receivers.
    pub fn dynamic_object_destructor_is_finished(&self, identity: u64) -> bool {
        self.dynamic_destructed_objects.contains(&identity)
    }

    /// Returns whether one dynamic object identity was registered with a class-like name.
    pub fn dynamic_object_is_class(&self, identity: u64, class_name: &str) -> bool {
        let class_name = normalize_class_name(class_name);
        if class_name == "closure" && self.closure_objects.contains_key(&identity) {
            return true;
        }
        if self
            .dynamic_objects
            .get(&identity)
            .is_some_and(|class_key| class_key == &class_name)
        {
            return true;
        }
        #[cfg(not(test))]
        {
            let Some(owner) =
                crate::ffi::dynamic_destructors::dynamic_object_owner_context(identity)
            else {
                return false;
            };
            let Some(owner) = (unsafe { owner.as_ref() }) else {
                return false;
            };
            if owner.abi_version() != ABI_VERSION {
                return false;
            }
            owner
                .dynamic_objects
                .get(&identity)
                .is_some_and(|class_key| class_key == &class_name)
        }
        #[cfg(test)]
        {
            false
        }
    }

    /// Binds one eval object property slot to a persistent PHP reference target.
    pub fn bind_dynamic_property_alias(
        &mut self,
        identity: u64,
        storage_property_name: &str,
        target: EvalReferenceTarget,
    ) -> Option<EvalReferenceTarget> {
        let slot = (identity, storage_property_name.to_string());
        let order = self.next_alias_order();
        let previous = self.dynamic_property_aliases.insert(slot.clone(), target);
        if !super::local_types::same_reference_cell(previous.as_ref(), self.dynamic_property_aliases.get(&slot)) {
            self.dynamic_property_alias_order.insert(slot, order);
        }
        previous
    }

    /// Returns every eval object property slot that holds the reference cell `wrapper`.
    pub(crate) fn dynamic_properties_referencing(&self, wrapper: RuntimeCellHandle) -> Vec<(u64, (u64, String))> {
        self.dynamic_property_aliases
            .iter()
            .filter(|(_, target)| matches!(target, EvalReferenceTarget::Cell { cell } if *cell == wrapper))
            .map(|(slot, _)| (self.dynamic_property_alias_order.get(slot).copied().unwrap_or(0), slot.clone()))
            .collect()
    }

    /// Returns the persistent reference target bound to one eval object property slot.
    pub fn dynamic_property_alias(
        &self,
        identity: u64,
        storage_property_name: &str,
    ) -> Option<&EvalReferenceTarget> {
        self.dynamic_property_aliases
            .get(&(identity, storage_property_name.to_string()))
    }

    /// Removes the persistent reference target for one eval object property slot.
    pub fn remove_dynamic_property_alias(
        &mut self,
        identity: u64,
        storage_property_name: &str,
    ) -> Option<EvalReferenceTarget> {
        self.dynamic_property_aliases
            .remove(&(identity, storage_property_name.to_string()))
    }

    /// Binds one runtime array element slot to a PHP reference target.
    pub fn bind_array_element_alias(
        &mut self,
        array: RuntimeCellHandle,
        key: EvalArrayReferenceKey,
        target: EvalReferenceTarget,
    ) -> Option<EvalReferenceTarget> {
        self.prune_retired_array_aliases();
        let address = array.as_ptr() as usize;
        let aliases = self.array_element_aliases.entry(address).or_insert_with(|| {
            let lifetime = crate::ffi::array_references::register_array_reference_cell(
                address, &self.array_reference_retirements,
            );
            EvalArrayReferenceAliases { targets: HashMap::new(), lifetime }
        });
        aliases.targets.insert(key, target)
    }

    /// Returns the persistent reference target bound to one runtime array element slot.
    pub fn array_element_alias(
        &self,
        array: RuntimeCellHandle,
        key: &EvalArrayReferenceKey,
    ) -> Option<&EvalReferenceTarget> {
        self.array_element_aliases
            .get(&(array.as_ptr() as usize))
            .filter(|alias| alias.lifetime.is_live())
            .and_then(|alias| alias.targets.get(key))
    }

    /// Removes one detached reference target while preserving other keys and cursor metadata.
    pub(crate) fn remove_array_element_alias(
        &mut self, array: RuntimeCellHandle, key: &EvalArrayReferenceKey,
    ) -> Option<EvalReferenceTarget> {
        self.prune_retired_array_aliases();
        self.array_element_aliases.get_mut(&(array.as_ptr() as usize))
            .filter(|aliases| aliases.lifetime.is_live())
            .and_then(|aliases| aliases.targets.remove(key))
    }

    /// Copies element references into a fresh COW array, omitting an explicitly removed key.
    pub(crate) fn clone_array_element_aliases(
        &mut self,
        source: RuntimeCellHandle,
        destination: RuntimeCellHandle,
        removed: Option<&EvalArrayReferenceKey>,
    ) {
        self.prune_retired_array_aliases();
        let targets = self.array_element_aliases.get(&(source.as_ptr() as usize))
            .filter(|aliases| aliases.lifetime.is_live())
            .map(|aliases| aliases.targets.iter()
                .filter(|(key, _)| Some(*key) != removed)
                .map(|(key, target)| (key.clone(), target.clone()))
                .collect::<HashMap<_, _>>())
            .unwrap_or_default();
        let destination = destination.as_ptr() as usize;
        self.array_element_aliases.remove(&destination);
        if !targets.is_empty() {
            let lifetime = crate::ffi::array_references::register_array_reference_cell(
                destination, &self.array_reference_retirements,
            );
            self.array_element_aliases.insert(destination, EvalArrayReferenceAliases { targets, lifetime });
        }
    }

    /// Removes alias and cursor metadata when an array box is retired or reused.
    pub(crate) fn clear_array_metadata(&mut self, array: RuntimeCellHandle) {
        let identity = array.as_ptr() as usize;
        self.array_element_aliases.remove(&identity);
        self.array_cursors.remove(&identity);
    }

    /// Copies array references and cursor state to an independently owned array box.
    pub(crate) fn copy_array_metadata(&mut self, source: RuntimeCellHandle, target: RuntimeCellHandle) {
        let source_id = source.as_ptr() as usize;
        let target_id = target.as_ptr() as usize;
        if source_id == target_id { return; }
        let cursor = self.array_cursors.get(&source_id).copied();
        self.clone_array_element_aliases(source, target, None);
        self.array_cursors.remove(&target_id);
        if let Some(cursor) = cursor {
            self.array_cursors.insert(target_id, cursor);
        }
    }

    /// Drops only retired allocation records, preserving any newer allocation at the same address.
    fn prune_retired_array_aliases(&mut self) {
        for address in self.array_reference_retirements.take() {
            if self.array_element_aliases.get(&address).is_some_and(|aliases| !aliases.lifetime.is_live()) {
                self.array_element_aliases.remove(&address);
            }
        }
    }

    /// Marks one eval object storage slot as initialized.
    pub fn mark_dynamic_property_initialized(
        &mut self,
        identity: u64,
        storage_property_name: &str,
    ) {
        self.dynamic_initialized_properties
            .insert((identity, storage_property_name.to_string()));
    }

    /// Marks one eval object storage slot as uninitialized.
    pub fn mark_dynamic_property_uninitialized(
        &mut self,
        identity: u64,
        storage_property_name: &str,
    ) {
        self.dynamic_initialized_properties
            .remove(&(identity, storage_property_name.to_string()));
    }

    /// Returns whether one eval object storage slot is known to be initialized.
    pub fn dynamic_property_is_initialized(
        &self,
        identity: u64,
        storage_property_name: &str,
    ) -> bool {
        self.dynamic_initialized_properties
            .contains(&(identity, storage_property_name.to_string()))
    }

    /// Copies persistent property aliases from a source object identity to a clone identity.
    pub fn clone_dynamic_property_aliases(&mut self, source_identity: u64, clone_identity: u64) {
        let aliases = self
            .dynamic_property_aliases
            .iter()
            .filter_map(|((identity, property), target)| {
                (*identity == source_identity).then(|| (property.clone(), target.clone()))
            })
            .collect::<Vec<_>>();
        for (property, target) in aliases {
            self.bind_dynamic_property_alias(clone_identity, &property, target);
        }
        let initialized = self
            .dynamic_initialized_properties
            .iter()
            .filter_map(|(identity, property)| {
                (*identity == source_identity).then(|| property.clone())
            })
            .collect::<Vec<_>>();
        for property in initialized {
            self.mark_dynamic_property_initialized(clone_identity, &property);
        }
    }
}
