//! Purpose:
//! Validates class schema state rules.
//! Owns one slice of class metadata construction used by object inference and method checking.
//!
//! Called from:
//! - `crate::types::checker::schema::classes`
//!
//! Key details:
//! - Class metadata is shared globally after construction, so validation must reject inconsistent inheritance early.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::errors::CompileError;
use crate::parser::ast::{Expr, Visibility};
use crate::types::traits::FlattenedClass;
use crate::types::{ClassInfo, FunctionSig, PhpType, PropertyHookContract};
// One attribute-argument folding for classes, constants, methods and properties: this module
// carried its own copy, which missed what the shared one learned (`\Attribute::TARGET_*`).
use crate::types::collect_attribute_args;

use super::constants::resolve_lexical_class_constant_value;

/// Accumulates class metadata during schema validation, then emits the
/// immutable `ClassInfo` that the type checker and codegen consume.
///
/// All fields start empty and are populated by the class-building pipeline.
/// When inheriting from a parent, the four `inherit_*` methods copy
/// non-private, non-final members so the child class correctly overrides
/// or augments the parent's surface area.
#[derive(Default)]
pub(super) struct ClassBuildState {
    pub(super) allow_dynamic_properties: bool,
    pub(super) prop_types: Vec<(String, PhpType)>,
    pub(super) property_offsets: HashMap<String, usize>,
    pub(super) property_declaring_classes: HashMap<String, String>,
    pub(super) defaults: Vec<Option<Expr>>,
    pub(super) deferred_property_default_error: Option<String>,
    pub(super) property_visibilities: HashMap<String, Visibility>,
    pub(super) property_set_visibilities: HashMap<String, Visibility>,
    pub(super) declared_properties: HashSet<String>,
    pub(super) property_declared_slots: Vec<bool>,
    pub(super) final_properties: HashSet<String>,
    pub(super) readonly_properties: HashSet<String>,
    pub(super) backed_hooked_properties: HashSet<String>,
    pub(super) reference_properties: HashSet<String>,
    pub(super) promoted_properties: HashSet<String>,
    pub(super) property_reference_slots: Vec<bool>,
    pub(super) property_slot_declaring_classes: Vec<String>,
    pub(super) abstract_properties: HashSet<String>,
    pub(super) abstract_property_hooks: HashMap<String, PropertyHookContract>,
    pub(super) property_hooks: HashMap<String, crate::parser::ast::PropertyHooks>,
    pub(super) static_prop_types: Vec<(String, PhpType)>,
    pub(super) static_defaults: Vec<Option<Expr>>,
    pub(super) static_property_declaring_classes: HashMap<String, String>,
    pub(super) static_property_visibilities: HashMap<String, Visibility>,
    pub(super) declared_static_properties: HashSet<String>,
    pub(super) final_static_properties: HashSet<String>,
    pub(super) method_sigs: crate::fast_hash::FastMap<String, FunctionSig>,
    pub(super) static_sigs: crate::fast_hash::FastMap<String, FunctionSig>,
    pub(super) late_static_method_returns: HashMap<String, crate::parser::ast::TypeExpr>,
    pub(super) late_static_static_method_returns: HashMap<String, crate::parser::ast::TypeExpr>,
    pub(super) method_visibilities: crate::fast_hash::FastMap<String, Visibility>,
    pub(super) final_methods: HashSet<String>,
    pub(super) method_declaring_classes: crate::fast_hash::FastMap<String, String>,
    pub(super) method_impl_classes: crate::fast_hash::FastMap<String, String>,
    pub(super) abstract_methods: HashSet<String>,
    pub(super) vtable_methods: Vec<String>,
    pub(super) vtable_slots: HashMap<String, usize>,
    pub(super) narrowed_vtable_slots: HashMap<String, crate::types::NarrowedVtableSlot>,
    pub(super) static_method_visibilities: crate::fast_hash::FastMap<String, Visibility>,
    pub(super) final_static_methods: HashSet<String>,
    pub(super) static_method_declaring_classes: crate::fast_hash::FastMap<String, String>,
    pub(super) static_method_impl_classes: crate::fast_hash::FastMap<String, String>,
    pub(super) abstract_static_methods: HashSet<String>,
    pub(super) static_vtable_methods: Vec<String>,
    pub(super) static_vtable_slots: HashMap<String, usize>,
    pub(super) interfaces: Vec<String>,
    pub(super) method_attribute_names: HashMap<String, Vec<String>>,
    pub(super) method_attribute_args:
        HashMap<String, Vec<Option<Vec<crate::types::AttrArgEntry>>>>,
    pub(super) property_attribute_names: HashMap<String, Vec<String>>,
    pub(super) property_attribute_args:
        HashMap<String, Vec<Option<Vec<crate::types::AttrArgEntry>>>>,
    /// The parent's reflection-visible properties this class inherits: all but its privates.
    pub(super) inherited_reflection_properties: Vec<String>,
    /// The parent's reflection-visible methods this class inherits: all but its privates.
    pub(super) inherited_reflection_methods: Vec<String>,
}

impl ClassBuildState {
    /// Creates a fresh `ClassBuildState`, optionally inheriting metadata from
    /// a parent `ClassInfo` by copying all inheritable properties, static
    /// properties, methods, and static methods.  Private and final members
    /// are excluded.  The parent's interface list and `allow_dynamic_properties`
    /// flag are also propagated.
    pub(super) fn from_parent(parent_info: Option<&ClassInfo>) -> Self {
        let mut state = Self::default();
        if let Some(parent) = parent_info {
            state.inherit_properties(parent);
            state.inherit_static_properties(parent);
            state.inherit_methods(parent);
            state.inherit_static_methods(parent);
            state.interfaces = parent.interfaces.clone();
            state.allow_dynamic_properties = parent.allow_dynamic_properties;
            state.inherited_reflection_properties = parent
                .reflection_properties
                .iter()
                .filter(|name| {
                    let visibility = parent
                        .property_visibilities
                        .get(name.as_str())
                        .or_else(|| parent.static_property_visibilities.get(name.as_str()));
                    visibility != Some(&Visibility::Private)
                })
                .cloned()
                .collect();
            state.inherited_reflection_methods = parent
                .reflection_methods
                .iter()
                .filter(|name| {
                    let key = crate::names::php_symbol_key(name);
                    let visibility = parent
                        .method_visibilities
                        .get(&key)
                        .or_else(|| parent.static_method_visibilities.get(&key));
                    visibility != Some(&Visibility::Private)
                })
                .cloned()
                .collect();
            state.property_hooks = parent.property_hooks.clone();
            state.deferred_property_default_error = parent.deferred_property_default_error.clone();
        }
        state
    }

    /// The class's own methods in declaration order, then what it inherits and does not redeclare.
    fn reflection_methods(&self, class: &FlattenedClass) -> Vec<String> {
        let mut seen = HashSet::default();
        class
            .methods
            .iter()
            .map(|method| &method.name)
            .chain(self.inherited_reflection_methods.iter())
            .filter(|name| seen.insert(crate::names::php_symbol_key(name)))
            .cloned()
            .collect()
    }

    /// The class's own declarations in source order, then what it inherits and does not redeclare.
    fn reflection_properties(&self, class: &FlattenedClass) -> Vec<String> {
        let mut seen = HashSet::default();
        class
            .properties
            .iter()
            .map(|property| &property.name)
            .chain(self.inherited_reflection_properties.iter())
            .filter(|name| !name.starts_with("__elephc_cursor_") && seen.insert(name.as_str()))
            .cloned()
            .collect()
    }

    /// Consumes `self` and assembles an immutable `ClassInfo` struct.
    /// Resolves all class constant expressions via
    /// `resolve_lexical_class_constant_value`, collects attributes, and
    /// merges the accumulated property/method metadata with the flattened
    /// class AST.  `is_internal` records whether elephc declared the class
    /// (`ClassInfo::is_internal`).  Returns `CompileError` if any constant
    /// expression is ill-formed.
    pub(super) fn into_class_info(
        self,
        class_id: u64,
        class: &FlattenedClass,
        constructor_param_to_prop: Vec<Option<String>>,
        is_internal: bool,
    ) -> Result<ClassInfo, CompileError> {
        let attribute_args = collect_attribute_args(&class.attributes);
        let constant_attribute_names = class
            .constants
            .iter()
            .map(|constant| {
                (
                    constant.name.clone(),
                    collect_attribute_names(&constant.attributes),
                )
            })
            .collect();
        let constant_attribute_args = class
            .constants
            .iter()
            .map(|constant| {
                (
                    constant.name.clone(),
                    collect_attribute_args(&constant.attributes),
                )
            })
            .collect();
        let reflection_properties = self.reflection_properties(class);
        let reflection_methods = self.reflection_methods(class);
        Ok(ClassInfo {
            class_id,
            declaration_span: class.span,
            doc_comment: None,
            written_name: None,
            is_internal,
            php_name: None,
            owns_php_name: false,
            parent: class.extends.clone(),
            is_abstract: class.is_abstract,
            is_final: class.is_final,
            is_readonly_class: class.is_readonly_class,
            allow_dynamic_properties: self.allow_dynamic_properties
                || class_has_allow_dynamic_properties(class),
            eval_property_storage: false,
            clone_override_property_storage: false,
            scope_dynamic_property_storage: false,
            constants: class
                .constants
                .iter()
                .map(|c| {
                    Ok((
                        c.name.clone(),
                        resolve_lexical_class_constant_value(&c.value, class)?,
                    ))
                })
                .collect::<Result<HashMap<_, _>, CompileError>>()?,
            constant_order: class
                .constants
                .iter()
                .map(|constant| constant.name.clone())
                .collect(),
            property_initialization_order: Vec::new(),
            trait_collision_defaults: Vec::new(),
            constant_deprecations: class
                .constants
                .iter()
                .filter_map(|constant| {
                    crate::types::checker::schema::validation::extract_deprecation(
                        &constant.attributes,
                    )
                    .map(|reason| (constant.name.clone(), reason))
                })
                .collect(),
            constant_types: class
                .constants
                .iter()
                .filter_map(|constant| {
                    constant
                        .type_expr
                        .clone()
                        .map(|type_expr| (constant.name.clone(), type_expr))
                })
                .collect(),
            constant_visibilities: class
                .constants
                .iter()
                .map(|constant| (constant.name.clone(), constant.visibility.clone()))
                .collect(),
            final_constants: class
                .constants
                .iter()
                .filter(|constant| constant.is_final)
                .map(|constant| constant.name.clone())
                .collect(),
            attribute_names: collect_attribute_names(&class.attributes),
            attribute_args,
            method_attribute_names: self.method_attribute_names,
            method_attribute_args: self.method_attribute_args,
            property_attribute_names: self.property_attribute_names,
            property_attribute_args: self.property_attribute_args,
            constant_attribute_names,
            constant_attribute_args,
            used_traits: class.used_traits.clone(),
            trait_aliases: class.trait_aliases.clone(),
            properties: self.prop_types,
            property_offsets: self.property_offsets,
            property_declaring_classes: self.property_declaring_classes,
            defaults: self.defaults,
            deferred_property_default_error: self.deferred_property_default_error,
            property_visibilities: self.property_visibilities,
            property_set_visibilities: self.property_set_visibilities,
            declared_properties: self.declared_properties,
            property_declared_slots: self.property_declared_slots,
            final_properties: self.final_properties,
            readonly_properties: self.readonly_properties,
            lazily_unset_properties: HashSet::default(),
            backed_hooked_properties: self.backed_hooked_properties,
            reference_properties: self.reference_properties,
            owned_reference_properties: HashSet::default(),
            owned_reference_property_slots: HashSet::default(),
            promoted_properties: self.promoted_properties,
            property_reference_slots: self.property_reference_slots,
            property_slot_declaring_classes: self.property_slot_declaring_classes,
            property_owned_reference_slots: Vec::new(),
            abstract_properties: self.abstract_properties,
            abstract_property_hooks: self.abstract_property_hooks,
            reflection_properties,
            reflection_methods,
            property_hooks: self.property_hooks,
            static_properties: self.static_prop_types,
            static_defaults: self.static_defaults,
            static_property_declaring_classes: self.static_property_declaring_classes,
            static_property_visibilities: self.static_property_visibilities,
            declared_static_properties: self.declared_static_properties,
            boxed_static_declared_types: HashMap::default(),
            boxed_property_declared_types: HashMap::default(),
            final_static_properties: self.final_static_properties,
            method_decls: class.methods.iter().cloned().map(std::sync::Arc::new).collect(),
            methods: self.method_sigs,
            static_methods: self.static_sigs,
            late_static_method_returns: self.late_static_method_returns,
            late_static_static_method_returns: self.late_static_static_method_returns,
            callable_method_return_sigs: HashMap::default(),
            callable_array_method_return_sigs: HashMap::default(),
            method_visibilities: self.method_visibilities,
            final_methods: self.final_methods,
            method_declaring_classes: self.method_declaring_classes,
            method_impl_classes: self.method_impl_classes,
            abstract_methods: self.abstract_methods,
            vtable_methods: self.vtable_methods,
            vtable_slots: self.vtable_slots,
            narrowed_vtable_slots: self.narrowed_vtable_slots,
            static_method_visibilities: self.static_method_visibilities,
            final_static_methods: self.final_static_methods,
            static_method_declaring_classes: self.static_method_declaring_classes,
            static_method_impl_classes: self.static_method_impl_classes,
            abstract_static_methods: self.abstract_static_methods,
            static_vtable_methods: self.static_vtable_methods,
            static_vtable_slots: self.static_vtable_slots,
            declared_interfaces: class.implements.clone(),
            interfaces: self.interfaces,
            constructor_param_to_prop,
        })
    }
}

/// Collect attribute names from a class's attribute groups, preserving source
/// order. Name resolution has already canonicalised fully-qualified names by
/// the time this runs, so names are emitted in ReflectionAttribute::getName()
/// shape without a synthetic leading backslash.
pub(in crate::types::checker::schema) fn collect_attribute_names(
    groups: &[crate::parser::ast::AttributeGroup],
) -> Vec<String> {
    let mut out = Vec::new();
    for group in groups {
        for attr in &group.attributes {
            // Name resolution normalises attribute references to the canonical
            // class-like text (no leading backslash), so emit it as-is and let
            // `class_attribute_names()` callers see PHP's `ReflectionAttribute::
            // getName()` shape — namespace-qualified or bare identifier, never a
            // synthetic leading `\`.
            out.push(attr.name.as_str().to_string());
        }
    }
    out
}

/// Returns `true` if the class declaration carries the PHP 8.2
/// `#[\AllowDynamicProperties]` marker attribute.
pub(super) fn class_has_allow_dynamic_properties(class: &FlattenedClass) -> bool {
    class.attributes.iter().any(|group| {
        group.attributes.iter().any(|attr| {
            super::super::validation::matches_global_builtin_attribute(
                attr,
                "AllowDynamicProperties",
            )
        })
    })
}

impl ClassBuildState {
    /// Copies all inheritable instance property metadata from `parent` into
    /// `self`: types, offsets, defaults, visibilities, declaring classes, and
    /// attributes.  Final, private, and abstract flags are propagated.
    /// Skips properties that are not declared on `parent` itself.
    fn inherit_properties(&mut self, parent: &ClassInfo) {
        for (index, (name, ty)) in parent.properties.iter().enumerate() {
            self.prop_types.push((name.clone(), ty.clone()));
            self.property_offsets.insert(name.clone(), 8 + index * 16);
            self.defaults.push(parent.defaults[index].clone());
            self.property_declared_slots.push(
                parent
                    .property_declared_slots
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| parent.declared_properties.contains(name)),
            );
            self.property_reference_slots.push(
                parent
                    .property_reference_slots
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| parent.reference_properties.contains(name)),
            );
            self.property_slot_declaring_classes.push(
                parent
                    .property_slot_declaring_classes
                    .get(index)
                    .or_else(|| parent.property_declaring_classes.get(name))
                    .cloned()
                    .unwrap_or_default(),
            );
            if let Some(visibility) = parent.property_visibilities.get(name) {
                self.property_visibilities
                    .insert(name.clone(), visibility.clone());
            }
            if let Some(set_visibility) = parent.property_set_visibilities.get(name) {
                self.property_set_visibilities
                    .insert(name.clone(), set_visibility.clone());
            }
            if parent.declared_properties.contains(name) {
                self.declared_properties.insert(name.clone());
            }
            if let Some(declaring_class) = parent.property_declaring_classes.get(name) {
                self.property_declaring_classes
                    .insert(name.clone(), declaring_class.clone());
            }
            if let Some(names) = parent.property_attribute_names.get(name) {
                self.property_attribute_names
                    .insert(name.clone(), names.clone());
            }
            if let Some(args) = parent.property_attribute_args.get(name) {
                self.property_attribute_args
                    .insert(name.clone(), args.clone());
            }
            if parent.final_properties.contains(name) {
                self.final_properties.insert(name.clone());
            }
            if parent.readonly_properties.contains(name) {
                self.readonly_properties.insert(name.clone());
            }
            if parent.backed_hooked_properties.contains(name) {
                self.backed_hooked_properties.insert(name.clone());
            }
            if parent.reference_properties.contains(name) {
                self.reference_properties.insert(name.clone());
            }
            if parent.promoted_properties.contains(name) {
                self.promoted_properties.insert(name.clone());
            }
            if parent.abstract_properties.contains(name) {
                self.abstract_properties.insert(name.clone());
            }
            if let Some(contract) = parent.abstract_property_hooks.get(name) {
                self.abstract_property_hooks
                    .insert(name.clone(), contract.clone());
            }
        }
    }

    /// Copies all inheritable static property metadata from `parent` into
    /// `self`: types, defaults, visibilities, declaring classes, and
    /// attributes.  Final and declared flags are propagated.
    fn inherit_static_properties(&mut self, parent: &ClassInfo) {
        for (index, (name, ty)) in parent.static_properties.iter().enumerate() {
            self.static_prop_types.push((name.clone(), ty.clone()));
            self.static_defaults
                .push(parent.static_defaults[index].clone());
            if let Some(visibility) = parent.static_property_visibilities.get(name) {
                self.static_property_visibilities
                    .insert(name.clone(), visibility.clone());
            }
            if parent.declared_static_properties.contains(name) {
                self.declared_static_properties.insert(name.clone());
            }
            if let Some(declaring_class) = parent.static_property_declaring_classes.get(name) {
                self.static_property_declaring_classes
                    .insert(name.clone(), declaring_class.clone());
            }
            if let Some(names) = parent.property_attribute_names.get(name) {
                self.property_attribute_names
                    .insert(name.clone(), names.clone());
            }
            if let Some(args) = parent.property_attribute_args.get(name) {
                self.property_attribute_args
                    .insert(name.clone(), args.clone());
            }
            if parent.final_static_properties.contains(name) {
                self.final_static_properties.insert(name.clone());
            }
        }
    }

    /// Copies all non-private, non-final method metadata from `parent` into
    /// `self`: signatures, visibilities, declaring/implementing classes, and
    /// attributes.  Also copies the parent's vtable so the child starts
    /// with the parent's method order and slot mapping.
    fn inherit_methods(&mut self, parent: &ClassInfo) {
        for (name, sig) in &parent.methods {
            if parent.method_visibilities.get(name) == Some(&Visibility::Private) {
                continue;
            }
            self.method_sigs.insert(name.clone(), sig.clone());
            if let Some(return_type) = parent.late_static_method_returns.get(name) {
                self.late_static_method_returns
                    .insert(name.clone(), return_type.clone());
            }
            if let Some(visibility) = parent.method_visibilities.get(name) {
                self.method_visibilities
                    .insert(name.clone(), visibility.clone());
            }
            if parent.final_methods.contains(name) {
                self.final_methods.insert(name.clone());
            }
            if let Some(declaring_class) = parent.method_declaring_classes.get(name) {
                self.method_declaring_classes
                    .insert(name.clone(), declaring_class.clone());
            }
            if let Some(impl_class) = parent.method_impl_classes.get(name) {
                self.method_impl_classes
                    .insert(name.clone(), impl_class.clone());
            }
            if parent.abstract_methods.contains(name) {
                self.abstract_methods.insert(name.clone());
            }
            if let Some(names) = parent.method_attribute_names.get(name) {
                self.method_attribute_names
                    .insert(name.clone(), names.clone());
            }
            if let Some(args) = parent.method_attribute_args.get(name) {
                self.method_attribute_args
                    .insert(name.clone(), args.clone());
            }
        }
        self.vtable_methods = parent.vtable_methods.clone();
        self.vtable_slots = parent.vtable_slots.clone();
        self.narrowed_vtable_slots = parent.narrowed_vtable_slots.clone();
    }

    /// Copies all non-private, non-final static method metadata from `parent`
    /// into `self`: signatures, visibilities, declaring/implementing classes,
    /// and attributes.  Also copies the parent's static vtable.
    fn inherit_static_methods(&mut self, parent: &ClassInfo) {
        for (name, sig) in &parent.static_methods {
            if parent.static_method_visibilities.get(name) == Some(&Visibility::Private) {
                continue;
            }
            self.static_sigs.insert(name.clone(), sig.clone());
            if let Some(return_type) = parent.late_static_static_method_returns.get(name) {
                self.late_static_static_method_returns
                    .insert(name.clone(), return_type.clone());
            }
            if let Some(visibility) = parent.static_method_visibilities.get(name) {
                self.static_method_visibilities
                    .insert(name.clone(), visibility.clone());
            }
            if parent.final_static_methods.contains(name) {
                self.final_static_methods.insert(name.clone());
            }
            if let Some(declaring_class) = parent.static_method_declaring_classes.get(name) {
                self.static_method_declaring_classes
                    .insert(name.clone(), declaring_class.clone());
            }
            if let Some(impl_class) = parent.static_method_impl_classes.get(name) {
                self.static_method_impl_classes
                    .insert(name.clone(), impl_class.clone());
            }
            if parent.abstract_static_methods.contains(name) {
                self.abstract_static_methods.insert(name.clone());
            }
            if let Some(names) = parent.method_attribute_names.get(name) {
                self.method_attribute_names
                    .insert(name.clone(), names.clone());
            }
            if let Some(args) = parent.method_attribute_args.get(name) {
                self.method_attribute_args
                    .insert(name.clone(), args.clone());
            }
        }
        self.static_vtable_methods = parent.static_vtable_methods.clone();
        self.static_vtable_slots = parent.static_vtable_slots.clone();
    }
}
