//! Class/declaration schema records shared across checker phases and `elephc-ir`.
//! Extracted from the root crate's `types/schema.rs` (split step 17). Pure data types
//! and their field-reader impls live here; the checker-dependent resolver functions stay
//! in the root's `types/schema.rs`, which re-exports everything from this module.

use std::collections::{HashMap, HashSet};
use elephc_chopper::syntax::parser::ast::{
    AttributeGroup, ClassMethod, Expr, ExprKind, StaticReceiver, TypeExpr, Visibility,
};
use elephc_chopper::syntax::span::Span;
use crate::ffi_types::{ExternAbiType, ScalarWidth};
use crate::builtin_semantics::FunctionSig;
use crate::value_model::PhpType;

// alias so moved `super::{...}` imports keep working
mod abstract_setters;
mod destructor_entries;
mod narrowed_slots;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AttrArgValue {
    Null,
    Int(i64),
    Bool(bool),
    Str(String),
    Float(u64),
    Array(Vec<AttrArgEntry>),
    /// Reference to a global constant by canonical name (`#[A(SOME_CONST)]`), with the line
    /// of the read, which reflection reports a deprecated constant at.
    ConstRef(String, u32),
    /// Reference to a class constant or enum case, carried as
    /// (canonical type name, member name, line of the read) — e.g. `#[A(C::BAR)]` or
    /// `#[A(E::Case)]`.
    ScopedConst(String, String, u32),
}

/// One entry of an attribute argument list or of a nested attribute array.
/// `key` is `None` for a positional argument / next sequential array element,
/// `Some(AttrKey::Str)` for a named argument (`#[A(name: 1)]`) or string array
/// key, and `Some(AttrKey::Int)` for an explicit integer array key.
#[derive(Debug, Clone)]
pub struct AttrArgEntry {
    pub key: Option<AttrKey>,
    pub value: AttrArgValue,
    /// Declaration span of the attribute this argument belongs to.
    ///
    /// Reflection reports a deprecated constant read at this span, at every
    /// `newInstance()` call. The span is deliberately NOT part of the identity below:
    /// two identical attributes must share one reflection factory, and only a deprecated
    /// constant read needs per-declaration factories (see `attribute_factory_key`).
    pub span: Span,
}

/// Compares only the PHP-visible key and value, ignoring the diagnostic span.
impl PartialEq for AttrArgEntry {
    /// Returns whether two entries carry the same argument, regardless of declaration site.
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.value == other.value
    }
}

impl Eq for AttrArgEntry {}

/// Hashes only the PHP-visible key and value, ignoring the diagnostic span.
impl std::hash::Hash for AttrArgEntry {
    /// Feeds the argument key and value into `state`.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.key.hash(state);
        self.value.hash(state);
    }
}

/// Orders entries by their PHP-visible key and value, ignoring the diagnostic span.
impl PartialOrd for AttrArgEntry {
    /// Returns the argument order of the two entries.
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Orders entries by their PHP-visible key and value, ignoring the diagnostic span.
impl Ord for AttrArgEntry {
    /// Compares the argument key and value of the two entries.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (&self.key, &self.value).cmp(&(&other.key, &other.value))
    }
}

/// A resolved array/named-argument key for an [`AttrArgEntry`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AttrKey {
    Int(i64),
    Str(String),
}

/// Collects attribute names from attribute groups while preserving source order.
///
/// Name resolution has already canonicalized fully-qualified names by the time
/// checker/codegen metadata uses this helper, so returned names match
/// `ReflectionAttribute::getName()` shape without synthetic leading slashes.
pub fn collect_attribute_names(groups: &[AttributeGroup]) -> Vec<String> {
    let mut out = Vec::new();
    for group in groups {
        for attr in &group.attributes {
            out.push(attr.name.as_str().to_string());
        }
    }
    out
}

/// Collects materializable positional, named, and array attribute arguments in source order.
///
/// Legal PHP attribute expressions outside the current literal subset are
/// represented as `None` so compilation can proceed until a reflection query
/// needs the missing payload and reports the unsupported metadata.
pub fn collect_attribute_args(
    groups: &[AttributeGroup],
) -> Vec<Option<Vec<AttrArgEntry>>> {
    let mut out = Vec::new();
    for group in groups {
        for attr in &group.attributes {
            let mut entries = Vec::new();
            let mut supported = true;
            for arg_expr in &attr.args {
                let (key, value_expr) = match &arg_expr.kind {
                    ExprKind::NamedArg { name, value } => {
                        (Some(AttrKey::Str(name.clone())), value.as_ref())
                    }
                    _ => (None, arg_expr),
                };
                match fold_attr_value(value_expr, attr.span) {
                    Some(value) => entries.push(AttrArgEntry {
                        key,
                        value,
                        span: attr.span,
                    }),
                    None => {
                        supported = false;
                        break;
                    }
                }
            }
            out.push(if supported { Some(entries) } else { None });
        }
    }
    out
}

/// Folds one attribute argument expression to retained reflection metadata.
///
/// Every retained entry carries the ATTRIBUTE's span: php-src reports a deprecated constant
/// read from an attribute argument at the attribute declaration, even when the argument
/// itself sits on a later line of a multi-line attribute.
fn fold_attr_value(expr: &Expr, span: Span) -> Option<AttrArgValue> {
    match &expr.kind {
        ExprKind::StringLiteral(value) => Some(AttrArgValue::Str(value.clone())),
        ExprKind::IntLiteral(value) => Some(AttrArgValue::Int(*value)),
        ExprKind::FloatLiteral(value) => Some(AttrArgValue::Float(value.to_bits())),
        ExprKind::BoolLiteral(value) => Some(AttrArgValue::Bool(*value)),
        ExprKind::Null => Some(AttrArgValue::Null),
        ExprKind::ConstRef(name) => Some(AttrArgValue::ConstRef(name.as_str().to_string(), expr.span.line)),
        ExprKind::ScopedConstantAccess { receiver, name } => scoped_receiver_type_name(receiver)
            .map(|type_name| AttrArgValue::ScopedConst(type_name, name.clone(), expr.span.line)),
        ExprKind::ClassConstant {
            receiver: StaticReceiver::Named(name),
        } => Some(AttrArgValue::Str(name.as_str().to_string())),
        ExprKind::ClassConstant { .. } => None,
        ExprKind::Negate(inner) => match &inner.kind {
            ExprKind::IntLiteral(n) => Some(AttrArgValue::Int(n.wrapping_neg())),
            ExprKind::FloatLiteral(n) => Some(AttrArgValue::Float((-*n).to_bits())),
            _ => None,
        },
        ExprKind::ArrayLiteral(elements) => {
            let mut entries = Vec::with_capacity(elements.len());
            for element in elements {
                entries.push(AttrArgEntry {
                    key: None,
                    value: fold_attr_value(element, span)?,
                    span,
                });
            }
            Some(AttrArgValue::Array(entries))
        }
        ExprKind::ArrayLiteralAssoc(pairs) => {
            let mut entries = Vec::with_capacity(pairs.len());
            for (key_expr, value_expr) in pairs {
                entries.push(AttrArgEntry {
                    key: Some(fold_attr_key(key_expr)?),
                    value: fold_attr_value(value_expr, span)?,
                    span,
                });
            }
            Some(AttrArgValue::Array(entries))
        }
        _ => None,
    }
}

/// Folds one supported associative attribute array key.
fn fold_attr_key(expr: &Expr) -> Option<AttrKey> {
    match &expr.kind {
        ExprKind::ClassConstant { receiver: StaticReceiver::Named(name) } => {
            Some(AttrKey::Str(name.as_str().to_string()))
        }
        ExprKind::IntLiteral(value) => Some(AttrKey::Int(*value)),
        ExprKind::Negate(inner) => match &inner.kind {
            ExprKind::IntLiteral(n) => Some(AttrKey::Int(n.wrapping_neg())),
            _ => None,
        },
        ExprKind::StringLiteral(value) => Some(AttrKey::Str(value.clone())),
        _ => None,
    }
}

/// Returns the canonical named receiver for class-constant attribute arguments.
fn scoped_receiver_type_name(receiver: &StaticReceiver) -> Option<String> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(name) => Some(name.as_str().to_string()),
        StaticReceiver::Self_ | StaticReceiver::Static | StaticReceiver::Parent => None,
        StaticReceiver::Dynamic(_) => None,
    }
}

/// Property hook contract for `get`/`set` hook declarations in classes and interfaces.
#[derive(Debug, Clone)]
pub struct PropertyHookContract {
    pub get_type: Option<PhpType>,
    pub set_type: Option<PhpType>,
    pub get_by_ref: bool,
    pub declaring_type: String,
    pub span: Span,
}

/// Compares PropertyHookContract by get/set types and declaring type.
/// Does not compare span — two contracts at different source positions
/// are considered equivalent if their types and declaring class match.
impl PartialEq for PropertyHookContract {
    /// Provides the Eq helper used by the schema module.
    fn eq(&self, other: &Self) -> bool {
        self.get_type == other.get_type
            && self.set_type == other.set_type
            && self.get_by_ref == other.get_by_ref
            && self.declaring_type == other.declaring_type
    }
}

/// Interface metadata for resolved declarations. Tracks parents, properties,
/// instance/static methods, constants, and instance vtable layout after name
/// resolution and inheritance flattening.
#[derive(Debug, Clone)]
pub struct InterfaceInfo {
    pub interface_id: u64,
    /// Source span of the interface declaration, or `Span::dummy()` for compiler-injected interfaces.
    pub declaration_span: elephc_chopper::syntax::span::Span,
    pub parents: Vec<String>,
    pub properties: HashMap<String, PropertyHookContract>,
    pub property_order: Vec<String>,
    /// Source declarations retained so Reflection can preserve lexical parameter-default names.
    pub method_decls: Vec<elephc_chopper::syntax::parser::ast::ClassMethod>,
    /// Instance method contracts, keyed by PHP's case-insensitive method key.
    ///
    /// These entries are the only methods that participate in interface
    /// dispatch tables and `method_slots`.
    pub methods: HashMap<String, FunctionSig>,
    /// Exact return syntax for instance methods containing PHP's late-bound `static` type.
    pub late_static_method_returns: HashMap<String, TypeExpr>,
    pub method_declaring_interfaces: HashMap<String, String>,
    pub method_order: Vec<String>,
    pub method_slots: HashMap<String, usize>,
    /// Static method contracts, keyed by PHP's case-insensitive method key.
    ///
    /// PHP requires implementors to provide matching public static methods, but
    /// these entries never participate in instance interface dispatch tables.
    pub static_methods: HashMap<String, FunctionSig>,
    /// Exact return syntax for static methods containing PHP's late-bound `static` type.
    pub late_static_static_method_returns: HashMap<String, TypeExpr>,
    pub static_method_declaring_interfaces: HashMap<String, String>,
    pub static_method_order: Vec<String>,
    /// Interface constants (PHP 5.0+). Inherited from parent interfaces.
    pub constants: HashMap<String, elephc_chopper::syntax::parser::ast::Expr>,
    /// The names in `constants` in PHP's order: the interface's own in declaration order, then
    /// each parent interface's.
    pub constant_order: Vec<String>,
    /// PHP 8.3 declared types for visible interface constants.
    pub constant_types: HashMap<String, TypeExpr>,
    /// Declaring interface for each visible constant, keyed by case-sensitive constant name.
    pub constant_declaring_interfaces: HashMap<String, String>,
    /// Interface constants declared with PHP 8.1+ `final`, including inherited parents.
    pub final_constants: HashSet<String>,
    /// `true` for the marker interface a generic CLASS template leaves behind
    /// (`crate::generics::classes`). php-src has a class there, not an interface, so the marker
    /// answers `instanceof` and nothing else: reflection (`interface_exists`,
    /// `get_declared_interfaces`, `class_implements`, `is_subclass_of`) does not see it.
    pub reflection_hidden: bool,
}

/// One retired, narrower instance-vtable slot left behind by a widening override.
#[derive(Debug, Clone, PartialEq)]
pub struct NarrowedVtableSlot {
    /// PHP's case-insensitive key of the method the slot dispatches.
    pub method: String,
    /// The signature callers of the slot's owning ancestor compile against.
    pub signature: FunctionSig,
}

/// Class metadata for resolved declarations. Tracks inheritance, properties,
/// methods, constants, attributes, and vtable layout after name resolution and inheritance flattening.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassInfo {
    pub class_id: u64,
    /// Source span of the class-like declaration, or `Span::dummy()` for compiler-injected classes.
    pub declaration_span: elephc_chopper::syntax::span::Span,
    /// `true` when elephc itself declares the class: a runtime-registered builtin, or a class
    /// from compiler-generated source such as an injected prelude (whose declarations can carry
    /// real spans, so the dummy span above does not identify them). `false` for a class written
    /// in the program's own source. Behaviour PHP ties to an internal class must check this, not
    /// the name alone: a program that does not pull in a prelude may declare its own class with
    /// that prelude's class name.
    pub is_internal: bool,
    /// The class name PHP code observes, when it differs from the compiled name.
    ///
    /// Set by `crate::generics::php_names` for an instantiation of a PHPDoc class template:
    /// php-src ignores doc comments and declares one class `Box`, so `Box<int>` and `Box<mixed>`
    /// both report `Box` through `get_class()`, `::class`, dumps and runtime messages, while
    /// storage and dispatch stay per instantiation. `None` keeps the compiled name.
    pub php_name: Option<String>,
    /// Whether a runtime lookup of `php_name` (`new $name()`, `unserialize()`,
    /// `class_exists()`) resolves to this class. At most one instantiation per PHP name owns it:
    /// the one a bare mention of the template reads as, or else the only instantiation.
    pub owns_php_name: bool,
    pub parent: Option<String>,
    pub is_abstract: bool,
    pub is_final: bool,
    pub is_readonly_class: bool,
    /// `true` if the class declaration carries the PHP 8.2
    /// `#[\AllowDynamicProperties]` attribute or inherits it from a parent.
    /// Codegen routes undeclared property storage through a per-object
    /// side-table when this flag is set.
    pub allow_dynamic_properties: bool,
    /// EIR reserves a GC-visible property hash for subclasses declared by opaque eval.
    /// This is a storage capability, not PHP's permission to create dynamic properties.
    pub eval_property_storage: bool,
    /// EIR reserves the same GC-visible property hash for a class a two-argument `clone()`
    /// can reach with an override key whose name is only known at run time. Like
    /// `eval_property_storage` this is a storage capability, not PHP's permission: creating
    /// the property still emits php 8.5's `Creation of dynamic property C::$n is deprecated`.
    pub clone_override_property_storage: bool,
    /// EIR reserves the same GC-visible property hash for a class a reachable MUTATION can
    /// address under a strict ancestor's private name.
    ///
    /// php 7.4 removed shadow properties: `$child->p = 1` outside the class that declared
    /// `private $p` creates a DISTINCT dynamic property and leaves the ancestor's slot alone.
    /// Without a hash the write has nowhere to go and the backend's by-name ladder falls back
    /// onto the ancestor's physical slot, which is the storage escape phase B2 exists to close.
    /// Like the two flags above this is a storage capability, not php's permission: creating the
    /// property still emits php 8.5's `Creation of dynamic property C::$n is deprecated`.
    pub scope_dynamic_property_storage: bool,
    /// User-declared class constants (PHP 7.1+). Maps the constant name to
    /// its value expression — codegen inlines the literal at access time.
    pub constants: HashMap<String, elephc_chopper::syntax::parser::ast::Expr>,
    /// The names in `constants`, in declaration order (trait constants after the class's own).
    /// `constants` is a map and has no order; `ReflectionClass::getConstants()` needs PHP's.
    pub constant_order: Vec<String>,
    /// Deprecation reason for class constants carrying `#[\Deprecated]`, keyed
    /// by the case-sensitive constant name. An empty string means no reason.
    pub constant_deprecations: HashMap<String, String>,
    /// Properties this class declares itself (instance and static), in the order php-src
    /// evaluates their defaults when it initializes the class: its own declarations in source
    /// order, then the ones imported from traits. Empty for compiler-built classes.
    pub property_initialization_order: Vec<String>,
    /// Default expressions php-src evaluates when execution reaches the class statement,
    /// because a class property compatibly redeclares a trait property: per such property, in
    /// trait order, the class's default and then the trait's.
    pub trait_collision_defaults: Vec<TraitCollisionDefault>,
    /// PHP 8.3 declared types for constants declared directly on this class-like symbol.
    pub constant_types: HashMap<String, TypeExpr>,
    /// Class constant visibilities keyed by case-sensitive constant name.
    pub constant_visibilities: HashMap<String, Visibility>,
    /// Class constants declared with PHP 8.1+ `final`, keyed by constant name.
    pub final_constants: HashSet<String>,
    /// Names of PHP 8 attributes attached to this class declaration, in
    /// source order. Name resolution stores canonical class-like text without
    /// a synthetic leading backslash, matching `ReflectionAttribute::getName()`.
    /// Reflection helpers read this list during codegen when materializing
    /// attribute-name arrays and `ReflectionAttribute` objects.
    pub attribute_names: Vec<String>,
    /// Literal arguments captured for each attribute, in source order and
    /// aligned with `attribute_names`. `None` means the source uses legal PHP
    /// attribute arguments that this reflection metadata model cannot
    /// materialize yet; callers that need arguments report that at query time.
    pub attribute_args: Vec<Option<Vec<AttrArgEntry>>>,
    /// Attribute names attached to methods visible on this class, keyed by
    /// PHP's case-insensitive method key. Inherited methods keep the metadata
    /// from the declaring class until overridden.
    pub method_attribute_names: HashMap<String, Vec<String>>,
    /// Literal method-attribute args aligned with `method_attribute_names`.
    pub method_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    /// Attribute names attached to properties visible on this class. Property
    /// names are case-sensitive, so the source property name is the key.
    pub property_attribute_names: HashMap<String, Vec<String>>,
    /// Literal property-attribute args aligned with `property_attribute_names`.
    pub property_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    /// Attribute names attached to class constants visible on this class.
    /// Constant names are case-sensitive, so the source constant name is the key.
    pub constant_attribute_names: HashMap<String, Vec<String>>,
    /// Literal class-constant-attribute args aligned with `constant_attribute_names`.
    pub constant_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    /// Trait names used directly by this class declaration, preserving source order.
    pub used_traits: Vec<String>,
    /// Trait method aliases declared directly by this class, as `(alias, Trait::method)`.
    pub trait_aliases: Vec<(String, String)>,
    pub properties: Vec<(String, PhpType)>,
    pub property_offsets: HashMap<String, usize>,
    pub property_declaring_classes: HashMap<String, String>,
    pub defaults: Vec<Option<Expr>>,
    /// A trait's unbound parent default fails only when this class initializes its properties.
    pub deferred_property_default_error: Option<String>,
    pub property_visibilities: HashMap<String, Visibility>,
    /// PHP 8.4 asymmetric write (`set`) visibility, only for properties whose write visibility
    /// differs from their read visibility (e.g. `public private(set)`). Properties absent here
    /// use their `property_visibilities` entry for writes too.
    pub property_set_visibilities: HashMap<String, Visibility>,
    pub declared_properties: HashSet<String>,
    /// Per-layout-slot typed-declaration flags for instance properties.
    ///
    /// The name-keyed `declared_properties` map describes the property currently
    /// visible by name in this class. This vector follows `properties` by index
    /// so hidden private parent slots keep their typed-property initialization
    /// metadata when a child declares a same-named property.
    pub property_declared_slots: Vec<bool>,
    pub final_properties: HashSet<String>,
    pub readonly_properties: HashSet<String>,
    pub reference_properties: HashSet<String>,
    /// Reference properties whose ref-cell the OBJECT allocates and frees (created by
    /// taking a reference to a regular property — `$x = &$obj->prop` — or returning one
    /// by reference). A subset of `reference_properties`. Constructor-promoted `&$param`
    /// properties are reference properties but NOT here (their cell is borrowed from the
    /// caller). The object allocates a cell per such property at construction and releases
    /// it on destruction.
    pub owned_reference_properties: HashSet<String>,
    /// Physical indices of object-owned reference cells, including hidden ancestor slots.
    pub owned_reference_property_slots: HashSet<usize>,
    pub promoted_properties: HashSet<String>,
    /// Per-layout-slot by-reference flags for instance properties.
    ///
    /// The name-keyed `reference_properties` map describes the currently
    /// visible property by name. Runtime GC descriptors need the original slot
    /// flag even when a private parent slot is shadowed by a child property.
    pub property_reference_slots: Vec<bool>,
    pub abstract_properties: HashSet<String>,
    pub abstract_property_hooks: HashMap<String, PropertyHookContract>,
    /// Concrete and inherited hooks, including whether the visible property has backing storage.
    pub property_hooks: HashMap<String, elephc_chopper::syntax::parser::ast::PropertyHooks>,
    pub static_properties: Vec<(String, PhpType)>,
    pub static_defaults: Vec<Option<Expr>>,
    pub static_property_declaring_classes: HashMap<String, String>,
    pub static_property_visibilities: HashMap<String, Visibility>,
    pub declared_static_properties: HashSet<String>,
    pub final_static_properties: HashSet<String>,
    pub method_decls: Vec<ClassMethod>,
    pub methods: HashMap<String, FunctionSig>,
    pub static_methods: HashMap<String, FunctionSig>,
    /// Exact return syntax for instance methods containing PHP's late-bound `static` type.
    pub late_static_method_returns: HashMap<String, TypeExpr>,
    /// Exact return syntax for static methods containing PHP's late-bound `static` type.
    pub late_static_static_method_returns: HashMap<String, TypeExpr>,
    /// Callable signatures returned by instance/static methods, keyed by PHP's
    /// case-insensitive method key. The method body pass fills this after schemas exist.
    pub callable_method_return_sigs: HashMap<String, FunctionSig>,
    /// Callable element signatures returned by methods whose effective return
    /// type is `array<callable>` or an assoc array of callable values.
    pub callable_array_method_return_sigs: HashMap<String, FunctionSig>,
    pub method_visibilities: HashMap<String, Visibility>,
    pub final_methods: HashSet<String>,
    pub method_declaring_classes: HashMap<String, String>,
    pub method_impl_classes: HashMap<String, String>,
    /// Instance methods visible on this class that carry no implementation because they
    /// were *declared* abstract, keyed by PHP's case-insensitive method key.
    ///
    /// `method_impl_classes` cannot answer this on its own: codegen trims that map down to
    /// the methods whose body symbol the backend actually emitted, so a concrete method
    /// nothing calls loses its entry. Abstractness is a property of the declaration, so it
    /// is recorded once here and never narrowed by emission.
    pub abstract_methods: HashSet<String>,
    pub vtable_methods: Vec<String>,
    pub vtable_slots: HashMap<String, usize>,
    /// Inherited instance-vtable slots an override retired by adding trailing optional
    /// parameters, keyed by the slot's generated key in `vtable_methods`.
    ///
    /// A call through the ancestor that owns such a slot passes the ancestor's argument count,
    /// so the slot holds an EIR adapter that supplies the override's defaults, while the method
    /// key itself names the new, wider slot (see `docs/internals/the-type-checker.md`).
    pub narrowed_vtable_slots: HashMap<String, NarrowedVtableSlot>,
    pub static_method_visibilities: HashMap<String, Visibility>,
    pub final_static_methods: HashSet<String>,
    pub static_method_declaring_classes: HashMap<String, String>,
    pub static_method_impl_classes: HashMap<String, String>,
    /// Static methods visible on this class declared abstract, keyed by PHP's
    /// case-insensitive method key. The instance counterpart documents why this is
    /// tracked separately from `static_method_impl_classes`.
    pub abstract_static_methods: HashSet<String>,
    pub static_vtable_methods: Vec<String>,
    pub static_vtable_slots: HashMap<String, usize>,
    /// Direct interface clauses in source order, including implicit enum contracts.
    /// Reflection prototype selection needs this before inheritance flattening and deduplication.
    pub declared_interfaces: Vec<String>,
    pub interfaces: Vec<String>,
    /// Maps constructor param index -> property name (for type propagation from new ClassName(args))
    pub constructor_param_to_prop: Vec<Option<String>>,
}

impl ClassInfo {
    /// Returns the name PHP code observes for this class, compiled as `compiled_name`.
    pub fn visible_name<'a>(&'a self, compiled_name: &'a str) -> &'a str {
        self.php_name.as_deref().unwrap_or(compiled_name)
    }
}

/// Returns the name PHP code observes for the class compiled as `class_name`: its
/// `ClassInfo::php_name` when it has one, otherwise the name itself (including names that do not

impl ClassInfo {
    /// Returns whether the physical object layout includes a trailing property hash pointer.
    pub fn has_property_hash_storage(&self) -> bool {
        self.allow_dynamic_properties
            || self.eval_property_storage
            || self.clone_override_property_storage
            || self.scope_dynamic_property_storage
    }

    /// Returns whether CREATING a dynamic property on an instance is deprecated rather than free.
    ///
    /// The clone-override hash is reserved by the compiler, not requested by the program, so php
    /// 8.5 still reports `Creation of dynamic property C::$n is deprecated` for every class that
    /// carries neither `#[\AllowDynamicProperties]` nor stdClass's engine exemption. Eval's own
    /// reserved storage keeps its established behavior and is deliberately not consulted here.
    pub fn dynamic_property_creation_is_deprecated(&self) -> bool {
        (self.clone_override_property_storage || self.scope_dynamic_property_storage)
            && !self.allow_dynamic_properties
    }

    /// Only host row hydration reserves addressable hash storage on readonly classes.
    /// Existing keys are writable, while ordinary PHP code cannot create new keys.
    pub fn readonly_hydration_storage(&self) -> bool {
        self.is_readonly_class && self.scope_dynamic_property_storage
    }

    /// Returns whether an UNDECLARED property name addresses this class's hash directly.
    ///
    /// Eval's reserved storage is deliberately excluded: it is reached only through
    /// `__elephc_eval_property_hash_slot`, which gates every access on eval ownership so an
    /// ordinary native instance of the same class keeps refusing the name.
    pub fn dynamic_property_hash_is_name_addressable(&self) -> bool {
        self.allow_dynamic_properties
            || self.clone_override_property_storage
            || self.scope_dynamic_property_storage
    }

    /// Returns whether a method-map entry is a generated property accessor rather than a PHP method.
    pub fn is_property_hook_method(&self, method: &str) -> bool {
        self.property_hooks.iter().any(|(property, hooks)| hooks.matches_accessor(property, method))
    }

    /// Returns whether the visible property has hooks but no backing value anywhere in its ancestry.
    pub fn property_is_virtual(&self, property: &str) -> bool {
        self.property_hooks.get(property).is_some_and(|hooks| hooks.is_virtual())
    }

    /// Resolves the layout index of the property visible by name on this class.
    ///
    /// The result follows `property_offsets` when present so private parent
    /// slots shadowed by child declarations do not win merely because they occur
    /// earlier in the physical object layout.
    pub fn visible_property_index(&self, property: &str) -> Option<usize> {
        self.property_offsets
            .get(property)
            .and_then(|offset| property_index_from_offset(*offset, self.properties.len()))
            .or_else(|| {
                self.properties
                    .iter()
                    .rposition(|(name, _)| name == property)
            })
    }

    /// Returns the property tuple visible by name on this class.
    pub fn visible_property(&self, property: &str) -> Option<(usize, &(String, PhpType))> {
        let index = self.visible_property_index(property)?;
        self.properties.get(index).map(|entry| (index, entry))
    }

    /// Returns whether one physical property slot has a declared PHP type.
    pub fn property_slot_is_declared(&self, index: usize, property: &str) -> bool {
        self.property_declared_slots
            .get(index)
            .copied()
            .unwrap_or_else(|| self.declared_properties.contains(property))
    }

    /// Returns whether this physical slot owns its native reference-cell allocation.
    pub fn property_slot_owns_reference(&self, index: usize) -> bool {
        self.owned_reference_property_slots.contains(&index)
    }

    /// Returns whether the property visible by name has a declared PHP type.
    pub fn visible_property_is_declared(&self, property: &str) -> bool {
        self.visible_property(property)
            .is_some_and(|(index, (name, _))| self.property_slot_is_declared(index, name))
    }

    /// Returns whether one physical property slot stores a by-reference cell.
    pub fn property_slot_is_reference(&self, index: usize, property: &str) -> bool {
        self.property_reference_slots
            .get(index)
            .copied()
            .unwrap_or_else(|| self.reference_properties.contains(property))
    }

}

/// Converts a property offset into a `properties` vector index when it points
/// at a normal object-property slot.
fn property_index_from_offset(offset: usize, property_count: usize) -> Option<usize> {
    let payload_offset = offset.checked_sub(8)?;
    if payload_offset % 16 != 0 {
        return None;
    }
    let index = payload_offset / 16;
    (index < property_count).then_some(index)
}

/// Enum case value, either an integer or a string (PHP 8.1+ backed enums).
#[derive(Debug, Clone, PartialEq)]

pub enum EnumCaseValue {
    Int(i64),
    Str(String),
}

/// Enum case metadata for a single case in a backed enum (PHP 8.1+).
/// The `value` field is `None` for unit-only enums with no backing type.
#[derive(Debug, Clone)]
pub struct EnumCaseInfo {
    pub name: String,
    pub value: Option<EnumCaseValue>,
    /// Declaration span, when the case came from user source.
    pub span: Option<Span>,
    /// True when the backing value read `MT_RAND_PHP`, which php-src deprecates at first
    /// access. Keeping the flag here lets lowering raise the notice without re-reading
    /// the (folded) value expression.
    pub deprecated_mt_rand_php: bool,
    pub attribute_names: Vec<String>,
    pub attribute_args: Vec<Option<Vec<AttrArgEntry>>>,
}

/// Enum metadata for a resolved backed enum declaration (PHP 8.1+).
/// Tracks the backing type and ordered case list.
#[derive(Debug, Clone)]
pub struct EnumInfo {
    pub backing_type: Option<PhpType>,
    pub cases: Vec<EnumCaseInfo>,
}

/// Extern (FFI) function signature with name, parameters, return type,
/// and optional linked library for codegen linkage.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ExternFunctionSig {
    pub name: String,
    pub params: Vec<(String, PhpType)>,
    /// C ABI shape of each parameter, parallel to `params`.
    pub abi_params: Vec<ExternAbiType>,
    pub return_type: PhpType,
    /// C ABI shape of the return slot; decides how the return register is normalized.
    pub abi_return: ExternAbiType,
    pub library: Option<String>,
}

/// Extern (FFI) class metadata: the C struct's fields in declaration order with their natural
/// offsets, and `total_size`, the C `sizeof` (padded to the largest field alignment).
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ExternClassInfo {
    pub name: String,
    pub fields: Vec<ExternFieldInfo>,
    pub total_size: usize,
}

/// Extern (FFI) field metadata: name, PHP-visible type, byte offset into the C struct, and the
/// declared C shape (`abi`) that decides the access width, extension, and float precision.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct ExternFieldInfo {
    pub name: String,
    pub php_type: PhpType,
    pub offset: usize,
    pub abi: ExternAbiType,
}

/// Packed (non-nullable) class metadata with fields, total size, and per-field
/// offsets for codegen to emit a packed struct layout.
///
/// `total_size` is the record's stride (padded to `align`, the alignment of its widest
/// field), so an array of records and an embedded record keep every field naturally aligned.
#[derive(Debug, Clone)]
pub struct PackedClassInfo {
    pub fields: Vec<PackedFieldInfo>,
    pub total_size: usize,
    pub align: usize,
}

/// Packed field metadata with name, PHP type, and offset into the containing
/// packed class struct for codegen layout.
///
/// `php_type` is the type the field reads as and is written from (`int` for every integer
/// width, `float` for `f32`); `width` is the narrower storage format a field declared with a
/// C width name keeps in memory, `None` for the 8-byte word types and embedded records.
#[derive(Debug, Clone)]
pub struct PackedFieldInfo {
    pub name: String,
    pub php_type: PhpType,
    pub offset: usize,
    pub width: Option<ScalarWidth>,
}

/// One default php-src evaluates at a class or trait statement while binding a used trait
/// (see `ClassInfo::trait_collision_defaults`).
#[derive(Debug, Clone, PartialEq)]
pub struct TraitCollisionDefault {
    /// The default expression.
    pub default: elephc_chopper::syntax::parser::ast::Expr,
    /// The trait the default was imported from, or `None` for the class's own declaration.
    /// A trait initialized before the statement already holds its value evaluated.
    pub trait_name: Option<String>,
}

/// How php-src binds each user class-like, which decides what a class copies from its parent
/// and traits: a class bound at run time (at its statement) copies their defaults and trait
/// constants as they are then, already evaluated when those were initialized.
#[derive(Debug, Clone, Default)]
pub struct ClassBindingFacts {
    /// Classes and traits php-src binds when execution reaches their statement rather than at
    /// compile time: not top level, implementing an interface, using a trait, or extending a
    /// class not bound before them.
    pub runtime_bound: std::collections::HashSet<String>,
    /// Classes and traits whose binding effects run elsewhere than at their (hoisted)
    /// declaration: those of an included file, at their class-binding mark, and anonymous
    /// classes, at their first `new`. Keys are lowercased names without a leading backslash.
    pub bound_elsewhere: std::collections::HashSet<String>,
    /// For each class or trait, the used trait each imported (not redeclared) property was
    /// copied from.
    pub property_trait_origins: HashMap<String, HashMap<String, String>>,
    /// The traits each class or trait uses directly, in `use` order.
    pub trait_uses: HashMap<String, Vec<String>>,
}

/// The builtin Reflection classes, in injection order. The checker learns they exist only
/// when a program can reach one of them.
pub const REFLECTION_CLASS_NAMES: &[&str] = &[
    "ReflectionAttribute",
    "ReflectionClass",
    "ReflectionObject",
    "ReflectionEnum",
    "ReflectionFunction",
    "ReflectionMethod",
    "ReflectionProperty",
    "ReflectionParameter",
    "ReflectionNamedType",
    "ReflectionUnionType",
    "ReflectionIntersectionType",
    "ReflectionClassConstant",
    "ReflectionEnumUnitCase",
    "ReflectionEnumBackedCase",
];

/// Selects internal SPL storage only when the actual offset getter is inherited unchanged.
pub fn spl_storage_write_fetch_owner<'a>(
    name: &str,
    classes: &'a HashMap<String, ClassInfo>,
) -> Option<&'a ClassInfo> {
    let info = classes.get(name.trim_start_matches('\\'))?;
    let owner = info
        .method_declaring_classes
        .get("offsetget")
        .map_or(name.trim_start_matches('\\'), String::as_str);
    if !["ArrayObject", "ArrayIterator"]
        .iter()
        .any(|candidate| owner.eq_ignore_ascii_case(candidate))
    {
        return None;
    }
    classes.get(owner).filter(|info| {
        info.is_internal && info.methods.contains_key("__elephc_fetch_for_write")
    })
}

/// Walks the ancestor chain and reports whether any internal ancestor is a Simplexml
/// native-dimension class.
pub fn has_native_dimensions(name: &str, classes: &HashMap<String, ClassInfo>) -> bool {
    let mut current = Some(name.trim_start_matches('\\'));
    for _ in 0..=classes.len() {
        let Some(name) = current else { return false };
        let Some(info) = classes.get(name) else { return false };
        if info.is_internal
            && elephc_builtin_contract::lookup_class(name).is_some_and(|class| {
                class.module == elephc_builtin_contract::PhpModule::Simplexml
            })
        {
            return true;
        }
        current = info.parent.as_deref();
    }
    false
}

/// Resolves a native dimension adapter through the declaring internal ancestor.
pub fn native_dimension_method(
    name: &str,
    operation: elephc_builtin_contract::ObjectDimension,
    classes: &HashMap<String, ClassInfo>,
) -> Option<&'static str> {
    let mut current = Some(name.trim_start_matches('\\'));
    for _ in 0..=classes.len() {
        let info = classes.get(current?)?;
        if info.is_internal {
            if let Some(method) = elephc_builtin_contract::lookup_class(current?)
                .and_then(|class| class.operators)
                .and_then(|operators| operators.dimension_method(operation))
            {
                return Some(method);
            }
        }
        current = info.parent.as_deref();
    }
    None
}

/// Matches the private FTP owner class that never participates in PHP dispatch.
pub fn ftp_owns_private_members(class: &str) -> bool {
    matches!(class, "FTP\\Connection" | "__elephc_ftp_session")
}

/// Matches the private owner class that never participates in PHP dispatch.
pub fn ftp_is_session_class(class: &str, info: &ClassInfo) -> bool {
    class == "__elephc_ftp_session" && info.is_internal
}

/// Matches the connection minting method, which only direct prelude calls may reach.
pub fn ftp_is_connection_factory(class: &str, method: &str, info: &ClassInfo) -> bool {
    class == "FTP\\Connection" && method == "__elephc_create" && info.is_internal
}

/// Matches the internal URI classes the uri prelude injects.
pub fn is_internal_uri_class(name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    name.eq_ignore_ascii_case("Uri\\Rfc3986\\Uri") || name.eq_ignore_ascii_case("Uri\\WhatWg\\Url")
}

/// Walks to the nearest ancestor that still owns a `__construct` entry, mirroring
/// `ReflectionClass::getConstructor()` for inherited constructors.
pub fn constructor_owner<'a>(
    classes: &'a HashMap<String, ClassInfo>,
    class_name: &str,
) -> Option<(&'a str, &'a ClassInfo)> {
    let mut current = Some(class_name);
    let mut seen = HashSet::new();
    while let Some(name) = current {
        if !seen.insert(name) {
            return None;
        }
        let (owner_name, info) = classes.get_key_value(name)?;
        if info.methods.contains_key("__construct") {
            return Some((owner_name.as_str(), info));
        }
        current = info.parent.as_deref();
    }
    None
}

/// View of a checker class entry that the generics pass rewrites.
///
/// Declared here (not in `elephc-resolver`) so `ClassInfo` can implement it in
/// the same crate; `elephc_resolver::generics` drives it through
/// `GenericCheckResult`.
pub trait GenericClassInfo {
    fn rewrite_method_bodies(&mut self, pass: &mut dyn crate::magic_constants::walker::Pass);
    fn php_name_mut(&mut self) -> &mut Option<String>;
    fn owns_php_name_mut(&mut self) -> &mut bool;
    fn method_param_types_mut(&mut self, method_key: &str) -> Option<&mut Vec<Option<elephc_chopper::syntax::parser::ast::TypeExpr>>>;
    fn static_method_param_types_mut(&mut self, method_key: &str) -> Option<&mut Vec<Option<elephc_chopper::syntax::parser::ast::TypeExpr>>>;
}

impl GenericClassInfo for ClassInfo {
    fn rewrite_method_bodies(&mut self, pass: &mut dyn crate::magic_constants::walker::Pass) {
        for method in &mut self.method_decls {
            method.body = crate::magic_constants::walker::walk_program(std::mem::take(&mut method.body), pass);
        }
    }
    fn php_name_mut(&mut self) -> &mut Option<String> {
        &mut self.php_name
    }
    fn owns_php_name_mut(&mut self) -> &mut bool {
        &mut self.owns_php_name
    }
    fn method_param_types_mut(&mut self, method_key: &str) -> Option<&mut Vec<Option<elephc_chopper::syntax::parser::ast::TypeExpr>>> {
        self.methods.get_mut(method_key).map(|sig| &mut sig.param_type_exprs)
    }
    fn static_method_param_types_mut(&mut self, method_key: &str) -> Option<&mut Vec<Option<elephc_chopper::syntax::parser::ast::TypeExpr>>> {
        self.static_methods.get_mut(method_key).map(|sig| &mut sig.param_type_exprs)
    }
}

/// Declaration info for a builtin interface (name, extends, members).
#[derive(Clone)]
pub struct InterfaceDeclInfo {
    pub name: String,
    pub extends: Vec<String>,
    pub properties: Vec<elephc_chopper::syntax::parser::ast::ClassProperty>,
    pub methods: Vec<elephc_chopper::syntax::parser::ast::ClassMethod>,
    pub span: elephc_chopper::syntax::span::Span,
    pub constants: Vec<elephc_chopper::syntax::parser::ast::ClassConst>,
}

/// canonical form.
pub fn is_stdclass(class_name: &str) -> bool {
    class_name == "stdClass"
}

pub fn visibility_label(visibility: &Visibility) -> &'static str {
    match visibility {
        Visibility::Public => "public",
        Visibility::Protected => "protected",
        Visibility::Private => "private",
    }
}



pub fn declared_method_param_flags(
    class_info: &ClassInfo,
    method_name: &str,
    is_static: bool,
) -> Vec<bool> {
    let method_key = elephc_chopper::syntax::names::php_symbol_key(method_name);
    class_info
        .method_decls
        .iter()
        .find(|method| {
            elephc_chopper::syntax::names::php_symbol_key(&method.name) == method_key
                && method.is_static == is_static
        })
        .map(|method| {
            // A typed variadic (`int ...$xs`) is a declared parameter too, so its element
            // type survives the undeclared-params-become-mixed pass and stays enforceable.
            method
                .params
                .iter()
                .map(|(_, type_ann, _, _)| type_ann.is_some())
                .chain(method.variadic.iter().map(|_| method.variadic_type.is_some()))
                .collect()
        })
        .unwrap_or_else(|| {
            let signatures = if is_static { &class_info.static_methods } else { &class_info.methods };
            signatures.get(&method_key).map(|sig| sig.declared_params.clone()).unwrap_or_default()
        })
}



pub fn callable_sig_for_declared_params(
    sig: &FunctionSig,
    declared_flags: &[bool],
) -> FunctionSig {
    let mut effective_sig = sig.clone();
    for (idx, (_, ty)) in effective_sig.params.iter_mut().enumerate() {
        if !declared_flags.get(idx).copied().unwrap_or(false) {
            *ty = PhpType::Mixed;
        }
    }
    effective_sig.declared_params = declared_flags.to_vec();
    effective_sig
}


