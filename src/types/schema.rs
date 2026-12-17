//! Purpose:
//! Defines declaration schema records shared across checker phases.
//! Models functions, classes, interfaces, enums, constants, and class members after parser/name resolution.
//!
//! Called from:
//! - `crate::types::checker::schema`
//! - `crate::types::checker::Checker`
//!
//! Key details:
//! - Schema data is the canonical contract for inheritance, calls, property access, and method validation.

use crate::parser::ast::BinOp;
use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::parser::ast::{
    AttributeGroup, ClassMethod, Expr, ExprKind, StaticReceiver, TypeExpr, Visibility,
};
use crate::span::Span;

use super::{ExternAbiType, FunctionSig, PhpType, ScalarWidth};

/// Diagnostic suffix and runtime acceptance code of a typed property's reference cell.
pub type PropertyReferenceGuard = (String, u8);

/// `(slot offset, payload type, starts uninitialized, typed-reference guard)` of an owned cell.
pub type OwnedReferenceSlot = (usize, PhpType, bool, Option<PropertyReferenceGuard>);

mod abstract_setters;
mod narrowed_slots;

/// Compile-time attribute argument value. Captures the subset of PHP
/// attribute argument expressions that reflection helpers can materialize:
/// scalars (string/int/bool/null/float), `ClassName::class` strings, symbolic
/// references, and nested arrays of the same.
///
/// `Float` stores the IEEE-754 bit pattern (`f64::to_bits`) rather than an
/// `f64` so the enum can keep deriving `Eq`/`Hash`/`Ord` (used by the
/// reflection de-duplication `BTreeMap` and schema hashing). Reconstruct the
/// value with `f64::from_bits`.
///
/// `ConstRef` and `ScopedConst` are *deferred symbolic references* — a global
/// constant name, or a `Type::MEMBER` class-constant / enum-case reference.
/// Their values are not known at schema-collection time (global constants are
/// not yet registered and enum cases are not yet built), so they carry the
/// canonical names and are resolved later, when the synthetic reflection method
/// bodies (`getArguments()` / `newInstance()`) are lowered through the normal
/// constant/enum resolution path. Enum-case references resolve to the case
/// *object*, matching PHP's `ReflectionAttribute::getArguments()`.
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
pub(crate) fn collect_attribute_names(groups: &[AttributeGroup]) -> Vec<String> {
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
pub(crate) fn collect_attribute_args(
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
        ExprKind::ScopedConstantAccess {
            receiver: StaticReceiver::Named(class),
            name,
        } if builtin_attribute_flag(class.as_str(), name).is_some() => {
            builtin_attribute_flag(class.as_str(), name).map(AttrArgValue::Int)
        }
        ExprKind::ScopedConstantAccess { receiver, name } => scoped_receiver_type_name(receiver)
            .map(|type_name| AttrArgValue::ScopedConst(type_name, name.clone(), expr.span.line)),
        // `#[\Attribute(\Attribute::TARGET_CLASS | \Attribute::IS_REPEATABLE)]`: flags combine.
        ExprKind::BinaryOp {
            left,
            op: op @ (BinOp::BitOr | BinOp::BitAnd | BinOp::BitXor),
            right,
        } => match (fold_attr_value(left, span)?, fold_attr_value(right, span)?) {
            (AttrArgValue::Int(l), AttrArgValue::Int(r)) => Some(AttrArgValue::Int(match op {
                BinOp::BitOr => l | r,
                BinOp::BitAnd => l & r,
                _ => l ^ r,
            })),
            _ => None,
        },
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

/// Value of a constant of php's built-in `Attribute` class (php 8.5).
///
/// The class has no schema here, so `Attribute::TARGET_METHOD` stayed a symbolic reference the
/// post-pass (`checker::schema::attribute_refs`) found unresolvable, and the WHOLE attribute
/// disappeared from `getAttributes()` -- every `#[\Attribute(\Attribute::TARGET_CLASS)]` class
/// Symfony declares. Same table as Magician's `eval_attribute_builtin_class_constant`.
fn builtin_attribute_flag(class: &str, constant: &str) -> Option<i64> {
    if !class.trim_start_matches('\\').eq_ignore_ascii_case("Attribute") {
        return None;
    }
    Some(match constant {
        "TARGET_CLASS" => 1,
        "TARGET_FUNCTION" => 2,
        "TARGET_METHOD" => 4,
        "TARGET_PROPERTY" => 8,
        "TARGET_CLASS_CONSTANT" => 16,
        "TARGET_PARAMETER" => 32,
        "TARGET_CONSTANT" => 64,
        "TARGET_ALL" => 127,
        "IS_REPEATABLE" => 128,
        _ => return None,
    })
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
        // `self::CONST` / `static::CONST` / `parent::CONST` name the class the attribute is declared
        // on, which this folding does not know. The spelling is kept so the post-pass in
        // `checker::schema::attribute_refs` can substitute the declaring class (or its parent);
        // dropping the argument made the WHOLE attribute vanish from `getAttributes()` --
        // Symfony's `#[AsCommand(name: 'app:add-user', help: self::HELP)]`.
        StaticReceiver::Self_ => Some("self".to_string()),
        StaticReceiver::Static => Some("static".to_string()),
        StaticReceiver::Parent => Some("parent".to_string()),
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
    /// The declaration's `/** ... */` block, for `ReflectionClass::getDocComment()`.
    pub doc_comment: Option<String>,
    /// Source span of the interface declaration, or `Span::dummy()` for compiler-injected interfaces.
    pub declaration_span: crate::span::Span,
    pub parents: Vec<String>,
    pub properties: HashMap<String, PropertyHookContract>,
    pub property_order: Vec<String>,
    /// Source declarations retained so Reflection can preserve lexical parameter-default names.
    pub method_decls: Vec<std::sync::Arc<crate::parser::ast::ClassMethod>>,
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
    pub constants: HashMap<String, crate::parser::ast::Expr>,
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
    /// The name php shows for a monomorphized PHPDoc interface template (`Coll<int>` is `Coll`),
    /// `None` for every other interface (see [`ClassInfo::written_name`]).
    pub written_name: Option<String>,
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
    /// The name php shows for the class when it differs from the compiler's own: a monomorphized
    /// PHPDoc template (`Box<int>`) is the class php knows as `Box`. `None` for every other class.
    pub written_name: Option<String>,
    /// Source span of the class-like declaration, or `Span::dummy()` for compiler-injected classes.
    pub declaration_span: crate::span::Span,
    /// Verbatim PHP doc comment declared directly on this class, when present.
    pub doc_comment: Option<String>,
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
    pub constants: HashMap<String, crate::parser::ast::Expr>,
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
    /// Declared properties a reachable `unset()` empties on a class with `__get`: php's lazy
    /// initialization, where a read of the emptied slot is `__get`'s rather than an `Error`.
    pub lazily_unset_properties: HashSet<String>,
    /// Hooked properties that keep a backing slot because a hook names `$this-><prop>`.
    ///
    /// PHP refuses a write only to a VIRTUAL hooked property — one whose hooks never touch the
    /// store. A backed one is ordinary storage the declaring class assigns like any other.
    pub backed_hooked_properties: HashSet<String>,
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
    /// Per-layout-slot declaring class for instance properties.
    ///
    /// Follows `properties` by index. The name-keyed `property_declaring_classes`
    /// only knows the property visible by name, so a private parent slot that a
    /// child shadows would otherwise render, serialize and cast under the child's
    /// name — and read the child's value.
    pub property_slot_declaring_classes: Vec<String>,
    /// Per-layout-slot flags for object-owned reference cells, set by reference-property
    /// promotion (`$r = &$this->p`). Empty until a promotion touches the class.
    ///
    /// The name-keyed `owned_reference_properties` only covers the slot visible by name, so a
    /// private ancestor slot hidden by a same-named declaration records its cell here or the
    /// object never allocates one.
    pub property_owned_reference_slots: Vec<bool>,
    pub abstract_properties: HashSet<String>,
    pub abstract_property_hooks: HashMap<String, PropertyHookContract>,
    /// The properties php's reflection sees on this class, in its order: the class's own
    /// declarations as written (static and instance interleaved, trait properties last), then
    /// each property the parent lists that is not private to the parent and not redeclared here.
    /// `properties` and `static_properties` are storage layouts: they keep an ancestor's private
    /// slots and order statics apart, so `ReflectionClass::getProperties()`, `hasProperty()`,
    /// `getProperty()` and `new ReflectionProperty()` read this list instead.
    pub reflection_properties: Vec<String>,
    /// The methods php's `ReflectionClass::getMethods()` lists, in its order and declared case:
    /// the class's own methods as written (static and instance interleaved, trait methods after
    /// them), then each method the parent lists that is not private to the parent and not
    /// redeclared here. `methods` and `static_methods` are hashed signature maps, so any order
    /// read from them is the hasher's.
    pub reflection_methods: Vec<String>,
    /// Concrete and inherited hooks, including whether the visible property has backing storage.
    pub property_hooks: HashMap<String, crate::parser::ast::PropertyHooks>,
    pub static_properties: Vec<(String, PhpType)>,
    pub static_defaults: Vec<Option<Expr>>,
    pub static_property_declaring_classes: HashMap<String, String>,
    pub static_property_visibilities: HashMap<String, Visibility>,
    pub declared_static_properties: HashSet<String>,
    /// The declared type of a typed static property whose slot is STORED boxed (`Mixed`) because a
    /// run-time-class reference site must alias it next to classes declaring another type: the
    /// slot's `static_properties` entry is then `Mixed` (its storage), and this record keeps the
    /// declared constraint the weak-mode store guard and the typed-reference guard enforce.
    pub boxed_static_declared_types: HashMap<String, PhpType>,
    /// The declared type of an instance property slot that is STORED boxed (`Mixed`) because a
    /// reference whose receiver class is only known at run time must reach it (`$r = &$o->p` with
    /// an untyped `$o`). The slot's `properties` entry is then `Mixed`; this record, keyed by layout
    /// slot, keeps the constraint its reference cell enforces (`property_slot_reference_guard`).
    pub boxed_property_declared_types: HashMap<usize, PhpType>,
    pub final_static_properties: HashSet<String>,
    pub method_decls: Vec<std::sync::Arc<ClassMethod>>,
    pub methods: crate::fast_hash::FastMap<String, FunctionSig>,
    pub static_methods: crate::fast_hash::FastMap<String, FunctionSig>,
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
    pub method_visibilities: crate::fast_hash::FastMap<String, Visibility>,
    pub final_methods: HashSet<String>,
    pub method_declaring_classes: crate::fast_hash::FastMap<String, String>,
    pub method_impl_classes: crate::fast_hash::FastMap<String, String>,
    /// Methods genuinely declared `abstract` in PHP (or left unimplemented by an abstract class
    /// satisfying an interface contract), keyed by PHP's case-insensitive method key.
    ///
    /// Unlike `method_impl_classes`, this set is never trimmed by codegen reachability: codegen's
    /// `runtime_class_infos()` drops a `method_impl_classes` entry when a method's EIR body was
    /// dead-code-eliminated (nothing in the AOT-compiled program calls it -- only eval-owned code
    /// does, which is exactly the shape of a native class's methods when only interpreted code
    /// touches them). That trimming is correct for vtable emission, which must not reference an
    /// unemitted symbol, but it must not double as "this method is abstract" for the eval
    /// reflection bridge: a concrete-but-unreachable method is still concrete in PHP. This field is
    /// the untrimmed source of truth `eval_reflection_instance_method_flags`/
    /// `eval_reflection_static_method_flags` read for the `ReflectionMethod::isAbstract()` bit.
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
    pub static_method_visibilities: crate::fast_hash::FastMap<String, Visibility>,
    pub final_static_methods: HashSet<String>,
    pub static_method_declaring_classes: crate::fast_hash::FastMap<String, String>,
    pub static_method_impl_classes: crate::fast_hash::FastMap<String, String>,
    /// Static counterpart of `abstract_methods`; see its doc comment.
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
/// denote a class).
pub fn visible_class_name<'a>(classes: &'a HashMap<String, ClassInfo>, class_name: &'a str) -> &'a str {
    classes
        .get(class_name)
        .and_then(|info| info.php_name.as_deref())
        .unwrap_or(class_name)
}

/// Returns the class whose `__construct` PHP runs when `class_name` is instantiated.
///
/// A private method is not inherited, so `ClassInfo::methods` deliberately carries no
/// `__construct` entry on a descendant of a class with a private constructor. PHP still
/// instantiates that descendant through the ancestor's constructor and names the declaring
/// class when the call site may not reach it, which is also what
/// `ReflectionClass::getConstructor()` reports while `method_exists()` answers `false`.
/// Walking to the nearest ancestor that still owns the entry models both halves.
///
/// The owner is the instantiated class itself whenever its own map has the entry, so an
/// inherited public or protected constructor resolves exactly as before.
pub fn constructor_owner<'a>(
    classes: &'a crate::fast_hash::FastMap<String, ClassInfo>,
    class_name: &str,
) -> Option<(&'a str, &'a ClassInfo)> {
    let mut current = Some(class_name);
    let mut seen = HashSet::default();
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

/// What php does with ONE property NAME on one class, seen from one scope.
///
/// A by-name property dispatch has FOUR possible answers, not two, and this compiler's
/// `ClassInfo` cannot distinguish them on its own: `properties` is the PHYSICAL slot table, so it
/// still carries a strict ancestor's private slot under its plain name, and `property_offsets`,
/// `property_visibilities` and `property_declaring_classes` all still answer for that name.
/// Every by-name dispatch has to ask `resolve_property_name` before it matches a runtime name
/// against a slot. All four outcomes were measured against php 8.5.10.
#[derive(Debug, Clone, PartialEq)]
pub enum PropertyNameResolution {
    /// The name addresses the slot `visible_property_index` resolves on this class.
    Visible,
    /// The name addresses the private slot `scope` declares and this class INHERITS.
    ///
    /// The index is the scope class's own layout index, which is also the receiver's because the
    /// physical layout of a subclass starts with its parent's slots in order. This is the same
    /// fact `crate::ir_lower::clone_overrides::scoped_setters` relies on, and it is what keeps
    /// `Base::readP()` on a `Child` that redeclares `private $p` reading BASE's slot.
    ScopePrivate {
        /// Class that declares the private property, an ancestor of the receiver's class.
        scope: String,
        /// That class's own physical slot index for the property.
        index: usize,
    },
    /// The name is not in this class's by-name table from this scope, so it is a DYNAMIC property.
    ///
    /// php 7.4 removed shadow properties: a strict ancestor's private property lives under a
    /// mangled key and the child's by-name table does not contain it at all. Outside the
    /// declaring class a read reports `Undefined property`, `isset()` answers false, `unset()` is
    /// a no-op, and a write CREATES a distinct dynamic property with the usual deprecation.
    Dynamic,
    /// The name is in the table, but this scope may not touch it: php raises a catchable `Error`.
    ///
    /// `Cannot access private property D::$n` for a private property declared by the receiver's
    /// OWN class, `Cannot access protected property P::$p` for a protected one reached from an
    /// unrelated scope. Both verbatim from php 8.5.10, with no scope suffix.
    Inaccessible(Visibility),
}

/// Resolves one property NAME against a receiver class and an invocation scope, `None` for global.
///
/// php's own order, measured against php 8.5.10 across the declaring scope, a child scope, an
/// unrelated scope and global scope:
///
/// 1. A scope that DECLARES a private property of this name, and that the receiver is an instance
///    of, selects its own slot. This is what makes a parent-private property reachable on a child
///    object and what keeps two same-named private slots apart.
/// 2. A name with no visible declaration is dynamic.
/// 3. Public is always visible.
/// 4. Protected needs php's ancestor-or-descendant test against the DECLARING class.
/// 5. Private declared by a STRICT ancestor is invisible, so it is dynamic; private declared by
///    the receiver's own class is an access error, because step 1 already took the one scope that
///    may reach it.
pub fn resolve_property_name(
    classes: &std::collections::HashMap<String, ClassInfo, impl std::hash::BuildHasher>,
    class_name: &str,
    property: &str,
    scope: Option<&str>,
) -> PropertyNameResolution {
    let scope = if crate::strict_php::is_internal_source()
        && crate::ftp_prelude::owns_private_members(class_name)
        && classes.get(class_name).is_some_and(|class| class.is_internal)
    {
        Some(class_name)
    } else {
        scope
    };
    if let Some(resolution) =
        resolve_scope_private_property_name(classes, class_name, property, scope)
    {
        return resolution;
    }
    let Some(info) = classes.get(class_name) else {
        return PropertyNameResolution::Dynamic;
    };
    if info.visible_property_index(property).is_none() {
        return PropertyNameResolution::Dynamic;
    }
    let visibility = info
        .property_visibilities
        .get(property)
        .cloned()
        .unwrap_or(Visibility::Public);
    let declaring = info
        .property_declaring_classes
        .get(property)
        .map(String::as_str)
        .unwrap_or(class_name);
    match visibility {
        Visibility::Public => PropertyNameResolution::Visible,
        Visibility::Protected => {
            if scope_shares_class_hierarchy(classes, scope, declaring) {
                PropertyNameResolution::Visible
            } else {
                PropertyNameResolution::Inaccessible(Visibility::Protected)
            }
        }
        // Checker-injected builtin subclasses use synthetic PHP bodies to model engine-owned
        // methods. Those bodies must be able to reach the private storage inherited from another
        // injected builtin, such as FilterIterator::__construct writing IteratorIterator::$inner.
        // User code never receives this privilege: its lexical scope is not a catalog builtin.
        Visibility::Private
            if builtin_scope_owns_inherited_storage(classes, class_name, declaring, scope) =>
        {
            PropertyNameResolution::Visible
        }
        // Step 1 already answered for the declaring scope, so reaching here means this scope is
        // not it. A STRICT ancestor's slot is invisible rather than refused.
        Visibility::Private if declaring != class_name => PropertyNameResolution::Dynamic,
        Visibility::Private => PropertyNameResolution::Inaccessible(Visibility::Private),
    }
}

/// Returns whether a checker-injected builtin method is accessing inherited engine storage.
///
/// Builtin class bodies are synthetic compiler implementation details, not user-authored PHP.
/// Requiring their inherited private slots to follow userland dynamic-property rules would either
/// add a hash to fixed builtin layouts or reject every program that injects the relevant prelude.
/// The receiver and lexical scope must name the same builtin subclass, and the declaring class
/// must be a builtin ancestor, so ordinary subclasses and unrelated builtin receivers remain
/// governed by PHP visibility.
fn builtin_scope_owns_inherited_storage(
    classes: &std::collections::HashMap<String, ClassInfo, impl std::hash::BuildHasher>,
    class_name: &str,
    declaring: &str,
    scope: Option<&str>,
) -> bool {
    let Some(scope) = scope else {
        return false;
    };
    let is_checker_injected = |name| {
        elephc_builtin_contract::lookup_class(name).is_some_and(|contract| {
            contract.aot == elephc_builtin_contract::ClassRoute::CheckerInjected
        })
    };
    scope == class_name
        && declaring != class_name
        && class_inherits_from(classes, class_name, declaring)
        && is_checker_injected(scope)
        && is_checker_injected(declaring)
}

/// Returns whether the layout of `class_name` carries `property` but php resolves it to a
/// DYNAMIC property from `scope`.
///
/// This is the strict-ancestor-private shape and nothing else. `resolve_property_name` alone is
/// too wide for it: that function answers `Dynamic` for EVERY name a class does not declare, so
/// an ordinary undeclared name on an `#[\AllowDynamicProperties]` class would pass too. The
/// physical-slot test is what narrows it, because only a strict ancestor's private slot is both
/// present in the layout and invisible by name.
///
/// It is the single authority for three decisions that must agree: which mutation sites reserve
/// per-instance hash storage (`crate::types::checker::scope_dynamic_storage`), which names the
/// backend must keep away from the physical slot
/// (`crate::codegen::lower_inst::objects::property_name_is_scope_dynamic`), and which names the
/// checker must not validate against the ancestor's declared type.
pub fn property_name_shadows_ancestor_private_slot(
    classes: &std::collections::HashMap<String, ClassInfo, impl std::hash::BuildHasher>,
    class_name: &str,
    property: &str,
    scope: Option<&str>,
) -> bool {
    let normalized = class_name.trim_start_matches('\\');
    classes.get(normalized).is_some_and(|class_info| {
        class_info
            .properties
            .iter()
            .any(|(name, _)| name == property)
    }) && resolve_property_name(classes, normalized, property, scope)
        == PropertyNameResolution::Dynamic
}

/// Returns the scope-selected private slot for a name, when the scope owns one the receiver has.
fn resolve_scope_private_property_name(
    classes: &std::collections::HashMap<String, ClassInfo, impl std::hash::BuildHasher>,
    class_name: &str,
    property: &str,
    scope: Option<&str>,
) -> Option<PropertyNameResolution> {
    let scope_name = scope?;
    let scope_info = classes.get(scope_name)?;
    if !class_declares_private_property(scope_info, scope_name, property) {
        return None;
    }
    if scope_name == class_name {
        return Some(PropertyNameResolution::Visible);
    }
    if !class_inherits_from(classes, class_name, scope_name) {
        return None;
    }
    // The receiver's own by-name table resolves this name to its own shadowing slot, so the arm
    // has to carry the SCOPE's layout index instead of taking the receiver's answer.
    let index = scope_info.visible_property_index(property)?;
    Some(PropertyNameResolution::ScopePrivate {
        scope: scope_name.to_string(),
        index,
    })
}

/// Returns whether `class_info` itself declares `property` as private.
pub fn class_declares_private_property(
    class_info: &ClassInfo,
    class_name: &str,
    property: &str,
) -> bool {
    class_info.visible_property_index(property).is_some()
        && class_info.property_visibilities.get(property) == Some(&Visibility::Private)
        && class_info
            .property_declaring_classes
            .get(property)
            .map(String::as_str)
            .unwrap_or(class_name)
            == class_name
}

/// Returns whether `child` reaches `ancestor` through the declared parent chain.
pub fn class_inherits_from(
    classes: &std::collections::HashMap<String, ClassInfo, impl std::hash::BuildHasher>,
    child: &str,
    ancestor: &str,
) -> bool {
    let mut current = classes.get(child).and_then(|info| info.parent.as_deref());
    let mut guard = 0usize;
    while let Some(name) = current {
        if name == ancestor {
            return true;
        }
        guard += 1;
        if guard > classes.len() + 1 {
            return false;
        }
        current = classes.get(name).and_then(|info| info.parent.as_deref());
    }
    false
}

/// Returns php-src's `zend_check_protected` verdict: the scope is the class, an ancestor OR a
/// descendant of it.
pub fn scope_shares_class_hierarchy(
    classes: &std::collections::HashMap<String, ClassInfo, impl std::hash::BuildHasher>,
    scope: Option<&str>,
    declaring: &str,
) -> bool {
    let Some(scope) = scope else {
        return false;
    };
    scope == declaring
        || class_inherits_from(classes, scope, declaring)
        || class_inherits_from(classes, declaring, scope)
}

/// Returns the physical object payload size: the class-id word, every declared property slot,
/// and the optional trailing dynamic-property hash slot.
///
/// This is the single authority shared by object allocation and the free path's
/// `_class_object_payload_sizes` table. They used to disagree: the Throwable allocation asked
/// `allow_dynamic_properties` while the table asked `has_property_hash_storage`, so a compiled
/// throwable subclass owned by eval storage was allocated eight bytes short. Freeing it then read
/// the following heap block's word as its property hash and released an unrelated live array.
pub fn object_payload_size(class_name: &str, info: &ClassInfo) -> usize {
    let tail = class_name.eq_ignore_ascii_case("stdClass") || info.has_property_hash_storage();
    8 + info.properties.len() * 16 + usize::from(tail) * 8
}

impl ClassInfo {
    /// Returns the type a static property is DECLARED with (the constraint stores must meet).
    ///
    /// It is the `static_properties` entry unless the slot is stored boxed, in which case the entry
    /// is `Mixed` (the storage) and `boxed_static_declared_types` keeps the declaration.
    pub fn declared_static_property_type(&self, property: &str) -> Option<&PhpType> {
        self.boxed_static_declared_types
            .get(property)
            .or_else(|| self.static_properties.iter().find(|(name, _)| name == property).map(|(_, ty)| ty))
    }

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

    /// Establishes the runtime layout of untyped array slots before return inference reads them.
    /// A hash with boxed values represents both lists and keyed arrays. Keeping a precise packed
    /// type here until EIR metadata is built lets a forwarding function retain that obsolete ABI
    /// after its getter has switched to the hash layout. Declared and scalar slots are unchanged.
    pub(crate) fn normalize_untyped_array_property_storage(&mut self) {
        for index in 0..self.properties.len() {
            let (property, ty) = &self.properties[index];
            if self.property_slot_is_declared(index, property)
                || !matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
            {
                continue;
            }
            self.properties[index].1 = Self::untyped_array_property_storage(ty.clone());
        }
    }

    /// Applies the same array layout when an untyped slot first acquires its type from a write.
    pub(crate) fn untyped_array_property_storage(ty: PhpType) -> PhpType {
        if matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. }) {
            PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Mixed),
            }
        } else {
            ty
        }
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

    /// Returns whether one physical property slot holds a reference cell the object allocates
    /// at construction and releases on destruction.
    pub fn property_slot_is_owned_reference(&self, index: usize) -> bool {
        if self.property_owned_reference_slots.get(index).copied().unwrap_or(false) {
            return true;
        }
        let Some((name, _)) = self.properties.get(index) else {
            return false;
        };
        !self.property_slot_is_hidden(index)
            && self.owned_reference_properties.contains(name)
            && self.property_slot_is_reference(index, name)
    }

    /// Collects the high-word offsets of property slots born with the typed-uninitialized marker.
    ///
    /// Every physical slot without a schema default is PHP-uninitialized, except an owned
    /// REFERENCE slot (its marker lives in the cell, see [`Self::owned_reference_property_slots`])
    /// and an UNTYPED promoted property, which PHP creates null like any untyped property (its
    /// schema default stays absent only so reflection keeps reporting no default). Marking it made
    /// an object built without its constructor (`newInstanceWithoutConstructor()`, which DeepClone
    /// uses) dump `uninitialized(mixed)` and count no properties.
    ///
    /// KNOWN DIVERGENCE, deliberately left in place: excluding owned reference slots disagrees with
    /// PHP, but dropping the exclusion made a caught uninitialized-property fatal on a reference
    /// slot corrupt an unrelated live heap string, so the reference-slot release path must be
    /// fixed first.
    ///
    /// The direct object allocator and `__rt_new_by_name` both read this, so a dynamically named
    /// object starts in exactly the state a `new` site's object does.
    pub fn uninitialized_property_marker_offsets(&self) -> Vec<usize> {
        self.properties
            .iter()
            .enumerate()
            .filter_map(|(index, (property, _))| {
                // Do not key this on the name-level declared-property set: inherited private
                // slots can be intentionally absent from that visible map while still needing
                // their own marker.
                let is_owned_reference = self.property_slot_is_owned_reference(index);
                // An untyped HOOKED property is born null too: the checker withholds its
                // synthetic `null` default (the hook owns initialization) but php still
                // initializes a backed untyped property, so `var_dump(new A)` shows `NULL` for
                // `public $x { set { ... } }`.
                let untyped_promoted = (self.promoted_properties.contains(property)
                    || self.property_hooks.contains_key(property))
                    && !self
                        .property_declared_slots
                        .get(index)
                        .copied()
                        .unwrap_or(false);
                let starts_uninitialized = self
                    .defaults
                    .get(index)
                    .is_some_and(|default| default.is_none())
                    && !is_owned_reference
                    && !untyped_promoted;
                starts_uninitialized.then_some(8 + index * 16 + 8)
            })
            .collect()
    }

    /// Collects `(slot offset, property type, starts uninitialized)` for the object-owned
    /// reference properties, whose ref-cells the object allocates at construction and releases on
    /// destruction. A declared, default-less slot carries the uninitialized sentinel in its cell.
    pub fn owned_reference_property_slots(&self) -> Vec<OwnedReferenceSlot> {
        self.properties
            .iter()
            .enumerate()
            .filter_map(|(index, (property, php_type))| {
                // Per SLOT, not per name: a child redeclaring an ancestor's private `$p` has two
                // `p` slots, and the name-keyed set describes only the child's.
                if self.property_slot_is_owned_reference(index) {
                    let starts_uninitialized = self.property_slot_is_declared(index, property)
                        && self
                            .defaults
                            .get(index)
                            .is_some_and(|default| default.is_none());
                    Some((
                        8 + index * 16,
                        php_type.clone(),
                        starts_uninitialized,
                        self.property_slot_reference_guard(index),
                    ))
                } else {
                    None
                }
            })
            .collect()
    }

    /// The typed-reference guard php-src attaches to a reference bound to a declared property
    /// (`ZEND_REF_HAS_TYPE_SOURCES`): the diagnostic suffix naming the property and its type, and
    /// the runtime acceptance code. `None` for an untyped slot or a type the guard cannot judge.
    pub fn property_slot_reference_guard(&self, index: usize) -> Option<PropertyReferenceGuard> {
        let (property, php_type) = self.properties.get(index)?;
        if !self.property_slot_is_declared(index, property) {
            return None;
        }
        // A slot stored boxed keeps its declaration in `boxed_property_declared_types`.
        let php_type = self.boxed_property_declared_types.get(&index).unwrap_or(php_type);
        let code = crate::types::param_binding::property_ref_type_code(php_type)?;
        let owner = self.property_slot_declaring_classes.get(index)?;
        let suffix = format!(
            " to reference held by property {}::${} of type {}",
            owner.trim_start_matches('\\'),
            property,
            crate::types::diagnostic_names::php_type_name(php_type),
        );
        Some((suffix, code))
    }

    /// Returns whether one physical property slot is a private ancestor slot that
    /// a same-named descendant declaration hides from name lookups.
    pub fn property_slot_is_hidden(&self, index: usize) -> bool {
        self.properties
            .get(index)
            .is_some_and(|(name, _)| self.visible_property_index(name) != Some(index))
    }

    /// Returns the visibility and declaring class of one physical property slot.
    ///
    /// A visible slot answers from the name-keyed maps. A hidden slot can only be
    /// an ancestor's private property, declared by the class its slot records.
    pub fn property_slot_owner<'a>(
        &'a self,
        index: usize,
        class_name: &'a str,
    ) -> (Visibility, &'a str) {
        let Some((name, _)) = self.properties.get(index) else {
            return (Visibility::Public, class_name);
        };
        if self.property_slot_is_hidden(index) {
            let declaring = self
                .property_slot_declaring_classes
                .get(index)
                .map(String::as_str)
                .unwrap_or(class_name);
            return (Visibility::Private, declaring);
        }
        let visibility = self
            .property_visibilities
            .get(name)
            .cloned()
            .unwrap_or(Visibility::Public);
        let declaring = self
            .property_declaring_classes
            .get(name)
            .map(String::as_str)
            .unwrap_or(class_name);
        (visibility, declaring)
    }

    /// Returns whether one slot's default belongs in the class's `_class_propinit_<id>` thunk.
    ///
    /// The thunk assigns `$this-><name>` in the class's own scope, which only reaches the slot
    /// visible by name. A hidden private ancestor slot is written by its declaring class's
    /// `_class_propinit_private_<id>` thunk instead.
    pub fn property_slot_in_init_thunk(&self, index: usize) -> bool {
        self.defaults.get(index).is_some_and(Option::is_some) && !self.property_slot_is_hidden(index)
    }

    /// Returns whether a by-name allocation of this class runs a `_class_propinit_<id>` thunk.
    pub fn has_property_init_thunk(&self) -> bool {
        (0..self.properties.len()).any(|index| self.property_slot_in_init_thunk(index))
    }

    /// Returns whether one slot's default belongs in the class's private-property thunk: a
    /// private property the class declares itself, whose default no descendant can replace.
    pub fn property_slot_in_private_init_thunk(&self, index: usize, class_name: &str) -> bool {
        let class_name = class_name.trim_start_matches('\\');
        self.property_slot_in_init_thunk(index)
            && matches!(
                self.property_slot_owner(index, class_name),
                (Visibility::Private, owner) if owner.eq_ignore_ascii_case(class_name)
            )
    }

    /// Returns the byte offset of one physical property slot.
    pub fn property_slot_offset(&self, index: usize) -> usize {
        match self.properties.get(index) {
            Some((name, _)) if !self.property_slot_is_hidden(index) => self
                .property_offsets
                .get(name)
                .copied()
                .unwrap_or(8 + index * 16),
            _ => 8 + index * 16,
        }
    }
}

/// Returns the classes that need a `_class_propinit_private_<id>` thunk, keyed by lowercase name.
///
/// A by-name allocation runs one thunk in the allocated class's scope, and that scope cannot
/// name a private ancestor slot a same-named declaration hides. Each class that declares such
/// a hidden slot therefore gets a thunk of its own private defaults, which the allocator runs
/// for the ancestors of any class flagged in `_class_hidden_private_slot_flags`.
pub fn private_property_init_thunk_classes<'a>(
    classes: impl IntoIterator<Item = (&'a String, &'a ClassInfo)> + Clone,
) -> HashSet<String> {
    let owners = classes
        .clone()
        .into_iter()
        .flat_map(|(class_name, info)| {
            (0..info.properties.len())
                .filter(|index| info.property_slot_is_hidden(*index))
                .map(|index| {
                    info.property_slot_owner(index, class_name)
                        .1
                        .trim_start_matches('\\')
                        .to_ascii_lowercase()
                })
                .collect::<Vec<_>>()
        })
        .collect::<HashSet<_>>();
    classes
        .into_iter()
        .filter(|(class_name, info)| {
            owners.contains(&class_name.trim_start_matches('\\').to_ascii_lowercase())
                && (0..info.properties.len())
                    .any(|index| info.property_slot_in_private_init_thunk(index, class_name))
        })
        .map(|(class_name, _)| class_name.trim_start_matches('\\').to_ascii_lowercase())
        .collect()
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
    pub default: crate::parser::ast::Expr,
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
    pub runtime_bound: crate::fast_hash::FastSet<String>,
    /// Classes and traits whose binding effects run elsewhere than at their (hoisted)
    /// declaration: those of an included file, at their class-binding mark, and anonymous
    /// classes, at their first `new`. Keys are lowercased names without a leading backslash.
    pub bound_elsewhere: crate::fast_hash::FastSet<String>,
    /// For each class or trait, the used trait each imported (not redeclared) property was
    /// copied from.
    pub property_trait_origins: HashMap<String, HashMap<String, String>>,
    /// The traits each class or trait uses directly, in `use` order.
    pub trait_uses: HashMap<String, Vec<String>>,
}
