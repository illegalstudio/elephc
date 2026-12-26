//! Purpose:
//! Describes, as plain data, which runtime values a declared parameter type accepts unchanged
//! and which scalar conversions PHP attempts for the others.
//!
//! Called from:
//! - Descriptor invokers (calls through a callable), which bind boxed arguments by this data.
//! - EIR argument lowering, which encodes it in a `ScalarParamGuard` for a direct call.
//!
//! Key details:
//! - Both call forms share one spec and one runtime routine, so they accept, convert and
//!   refuse the same values.
//! - A type with a member no runtime tag can establish (`mixed`, a pointer, a buffer) has no
//!   spec: it is not checked.
//! - The encoded form contains no control characters: the guard immediate uses those as field
//!   separators.

use crate::types::{FunctionSig, PhpType};

/// Runtime tags of the boxed value cells a spec accepts, as bit positions of `tags`.
const TAG_INT: u32 = 0;
const TAG_STRING: u32 = 1;
const TAG_FLOAT: u32 = 2;
const TAG_BOOL: u32 = 3;
const TAG_LIST: u32 = 4;
const TAG_HASH: u32 = 5;
const TAG_OBJECT: u32 = 6;
const TAG_NULL: u32 = 8;
const TAG_CLOSURE: u32 = 10;

/// The declaration names `int`: PHP tries an integer conversion in coercive mode.
pub(crate) const BIND_INT: u32 = 1;
/// The declaration names `float` (the only member an int also widens to in strict mode).
pub(crate) const BIND_FLOAT: u32 = 2;
/// The declaration names `string`.
pub(crate) const BIND_STRING: u32 = 4;
/// The declaration names `bool`.
pub(crate) const BIND_BOOL: u32 = 8;
/// The declaration names the literal `false`, which only the value `false` satisfies.
pub(crate) const BIND_FALSE: u32 = 16;
/// The declaration names `callable`.
pub(crate) const BIND_CALLABLE: u32 = 32;

/// The [`ParamBindSpec::scope`] of a callee whose class is only known at run time (a closure).
pub(crate) const ANY_CLASS_SCOPE: &str = "*";

/// In a binding guard's message prefix, separates the texts around an argument position that is
/// only known at run time (a variadic element's).
pub(crate) const PARAM_POSITION_MARK: char = '\u{1e}';

/// What one declared parameter type accepts at run time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParamBindSpec {
    /// One bit per runtime tag that binds unchanged.
    pub(crate) tags: u32,
    /// The `BIND_*` members that need more than a tag test.
    pub(crate) flags: u32,
    /// The callee's class (`Class`, or `Class::method` for a call an override may receive), for a
    /// declaration naming `callable`: PHP checks callability from there, so a non-public method
    /// that class can call is left to the callee's own entry check. `None` when only public
    /// methods are callable.
    pub(crate) scope: Option<String>,
    /// Class and interface names an object may be an instance of.
    pub(crate) classes: Vec<String>,
}

impl ParamBindSpec {
    /// Spells the spec for an instruction immediate: `tags,flags,scope[,class...]`.
    pub(crate) fn encode(&self) -> String {
        let mut encoded = format!("{},{},{}", self.tags, self.flags, self.scope.as_deref().unwrap_or(""));
        for class in &self.classes {
            encoded.push(',');
            encoded.push_str(class);
        }
        encoded
    }

    /// Reads back [`Self::encode`]'s spelling, or `None` when it is malformed.
    pub(crate) fn decode(encoded: &str) -> Option<Self> {
        let mut fields = encoded.split(',');
        Some(Self {
            tags: fields.next()?.parse().ok()?,
            flags: fields.next()?.parse().ok()?,
            scope: Some(fields.next()?).filter(|scope| !scope.is_empty()).map(str::to_string),
            classes: fields.map(str::to_string).collect(),
        })
    }

    /// Records the callee's class scope when the declaration names `callable`.
    pub(crate) fn set_callable_scope(&mut self, scope: &str) {
        if self.flags & BIND_CALLABLE != 0 {
            self.scope = Some(scope.trim_start_matches('\\').to_string());
        }
    }

    /// Adds one declared member, or returns `None` when no runtime test can establish it.
    fn add(&mut self, member: &PhpType) -> Option<()> {
        match member {
            PhpType::Int => self.scalar(TAG_INT, BIND_INT),
            PhpType::Str => self.scalar(TAG_STRING, BIND_STRING),
            PhpType::Float => self.scalar(TAG_FLOAT, BIND_FLOAT),
            PhpType::Bool => self.scalar(TAG_BOOL, BIND_BOOL),
            PhpType::False => self.flags |= BIND_FALSE,
            PhpType::Void => self.tags |= 1 << TAG_NULL,
            PhpType::Array(_) | PhpType::AssocArray { .. } => {
                self.tags |= 1 << TAG_LIST | 1 << TAG_HASH;
            }
            PhpType::Iterable => {
                self.tags |= 1 << TAG_LIST | 1 << TAG_HASH;
                self.class("Traversable");
            }
            PhpType::DeclaredCallable => {
                self.tags |= 1 << TAG_CLOSURE;
                self.flags |= BIND_CALLABLE;
            }
            PhpType::Object(class) => {
                let class = class.trim_start_matches('\\');
                if class.is_empty() || class.eq_ignore_ascii_case("object") {
                    self.tags |= 1 << TAG_OBJECT | 1 << TAG_CLOSURE;
                } else {
                    self.class(class);
                }
            }
            PhpType::Union(members) => {
                for member in members {
                    self.add(member)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    /// Records a scalar member: its exact tag and its conversion.
    fn scalar(&mut self, tag: u32, flag: u32) {
        self.tags |= 1 << tag;
        self.flags |= flag;
    }

    /// Records a class member once. A closure value has its own tag, so a declaration naming
    /// `Closure` accepts that tag as well.
    fn class(&mut self, class: &str) {
        if class.eq_ignore_ascii_case("Closure") {
            self.tags |= 1 << TAG_CLOSURE;
        }
        if !self.classes.iter().any(|known| known.eq_ignore_ascii_case(class)) {
            self.classes.push(class.to_string());
        }
    }
}

/// Returns what a parameter declared `ty` accepts, or `None` when it is not checked.
///
/// A parameter declared exactly `object` is kept as a raw object pointer, which cannot hold a
/// closure: its payload is a callable descriptor.
pub(crate) fn param_bind_spec(ty: &PhpType) -> Option<ParamBindSpec> {
    let mut spec = ParamBindSpec { tags: 0, flags: 0, scope: None, classes: Vec::new() };
    spec.add(ty)?;
    if matches!(ty, PhpType::Object(_)) {
        spec.tags &= !(1 << TAG_CLOSURE);
    }
    Some(spec)
}

/// Returns the declared type of by-value parameter `index`, when run-time binding applies.
///
/// Undeclared and by-reference parameters answer `None`. A `null` default makes the declared
/// type implicitly nullable. The variadic collector answers its element type, read from the
/// source declaration because the collector's storage may have been widened.
pub(crate) fn runtime_bound_param(
    sig: &FunctionSig,
    index: usize,
    resolve: impl Fn(&crate::parser::ast::TypeExpr) -> PhpType,
) -> Option<PhpType> {
    if !sig.declared_params.get(index).copied().unwrap_or(false)
        || sig.ref_params.get(index).copied().unwrap_or(false)
    {
        return None;
    }
    if crate::types::signatures::variadic_param_index(sig) == Some(index) {
        return crate::types::signatures::variadic_source_element_type_expr(sig).map(resolve);
    }
    let (_, declared) = sig.params.get(index)?;
    let null_default = matches!(sig.defaults.get(index), Some(Some(default))
        if matches!(default.kind, crate::parser::ast::ExprKind::Null));
    if null_default && !accepts_null(declared) {
        return Some(PhpType::Union(vec![declared.clone(), PhpType::Void]));
    }
    Some(declared.clone())
}

/// Returns whether a declared type names `null`.
fn accepts_null(ty: &PhpType) -> bool {
    match ty {
        PhpType::Void | PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().any(accepts_null),
        _ => false,
    }
}

/// Returns whether `ty` is one non-nullable scalar, which the single-scalar guard converts
/// without building a boxed result.
pub(crate) fn is_plain_scalar(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the tag mask and conversion flags of scalar, nullable and literal members.
    #[test]
    fn scalar_unions_record_exact_tags_and_conversions() {
        let spec = param_bind_spec(&PhpType::Union(vec![PhpType::Int, PhpType::Void])).unwrap();
        assert_eq!((spec.tags, spec.flags), (1 << TAG_INT | 1 << TAG_NULL, BIND_INT));
        let spec = param_bind_spec(&PhpType::Union(vec![PhpType::Str, PhpType::False])).unwrap();
        assert_eq!((spec.tags, spec.flags), (1 << TAG_STRING, BIND_STRING | BIND_FALSE));
    }

    /// Verifies `iterable`, `array` and `callable` members, alone and nested in a union.
    #[test]
    fn compound_members_record_their_storage_tags() {
        let iterable = param_bind_spec(&PhpType::Iterable).unwrap();
        assert_eq!(iterable.tags, 1 << TAG_LIST | 1 << TAG_HASH);
        assert_eq!(iterable.classes, ["Traversable"]);
        assert_eq!(param_bind_spec(&PhpType::php_array()).unwrap().tags, 1 << TAG_LIST | 1 << TAG_HASH);
        assert_eq!(param_bind_spec(&PhpType::DeclaredCallable).unwrap().flags, BIND_CALLABLE);
    }

    /// Verifies a raw object parameter refuses a closure's descriptor while a boxed union
    /// naming `object` accepts it.
    #[test]
    fn bare_objects_accept_closures_only_in_boxed_storage() {
        let object = PhpType::Object(String::new());
        assert_eq!(param_bind_spec(&object).unwrap().tags, 1 << TAG_OBJECT);
        let boxed = PhpType::Union(vec![object, PhpType::Void]);
        assert_ne!(param_bind_spec(&boxed).unwrap().tags & 1 << TAG_CLOSURE, 0);
    }

    /// Verifies a type no runtime tag establishes stays unchecked, also inside a union.
    #[test]
    fn unrepresentable_members_have_no_spec() {
        for ty in [PhpType::Mixed, PhpType::Pointer(None), PhpType::Callable] {
            assert_eq!(param_bind_spec(&ty), None, "{ty:?}");
            assert_eq!(param_bind_spec(&PhpType::Union(vec![PhpType::Int, ty])), None);
        }
    }

    /// Verifies the immediate spelling round-trips, namespaced class names included.
    #[test]
    fn encoded_specs_round_trip() {
        let ty = PhpType::Union(vec![PhpType::Object("\\App\\P".into()), PhpType::Int]);
        let spec = param_bind_spec(&ty).unwrap();
        assert_eq!(spec.classes, ["App\\P"]);
        assert_eq!(ParamBindSpec::decode(&spec.encode()), Some(spec));
        assert_eq!(ParamBindSpec::decode("1"), None);
        let mut spec = param_bind_spec(&PhpType::DeclaredCallable).unwrap();
        spec.set_callable_scope("\\App\\P");
        assert_eq!(spec.scope.as_deref(), Some("App\\P"));
        assert_eq!(ParamBindSpec::decode(&spec.encode()), Some(spec));
    }
}
