//! Purpose:
//! Defines registered native function descriptors and their callable signatures.
//!
//! Called from:
//! - FFI registration and native function binding/dispatch.
//!
//! Key details:
//! - Parameter metadata, bridge support, required arity, and return type travel with the invoker.
//! - Only PHP-VISIBLE parameters are registered for a free function: eval reaches one through a
//!   descriptor invoker that synthesizes the compiler-internal `func_args` slots itself. The
//!   registered `NativeCallableShape` is still what states the required arity, because a default
//!   that the eval default ABI cannot represent registers no default at all.
//! - A call passes the calling frame's `strict_types` mode in the invoker's encoded global
//!   profile (`native_invocation_profile`), which the builtin wrappers that bind by the
//!   caller's mode read.

use super::*;

/// Where the compiled program declares one of its functions or methods.
#[derive(Clone, Copy)]
pub struct NativeDeclarationSite {
    /// Name or `Class::method` as the program spells it.
    pub name: &'static str,
    /// Declaring file, interned for the life of the thread.
    pub file: &'static str,
    /// Line of the declaration.
    pub line: i64,
    /// Whether the declaration is a static method.
    pub is_static: bool,
}

/// Native AOT function callback metadata visible to runtime eval fragments.
#[derive(Clone)]
pub struct NativeFunction {
    pub(super) name: String,
    pub(super) descriptor: *mut c_void,
    pub(super) invoker: NativeFunctionInvoker,
    pub(super) param_count: usize,
    pub(super) param_names: Vec<String>,
    pub(super) param_types: Vec<Option<EvalParameterType>>,
    pub(super) param_defaults: Vec<Option<NativeCallableDefault>>,
    pub(super) param_default_constant_names: Vec<Option<String>>,
    pub(super) param_by_ref: Vec<bool>,
    pub(super) param_tagged_scalar_ref: Vec<bool>,
    pub(super) param_boxed_ref: Vec<bool>,
    pub(super) variadic_index: Option<usize>,
    pub(super) return_type: Option<EvalParameterType>,
    pub(super) returns_reference: bool,
    pub(super) attributes: Vec<EvalAttribute>,
    pub(super) bridge_supported: bool,
    pub(super) shape: Option<NativeCallableShape>,
}

impl NativeFunction {
    /// Creates callback metadata for a descriptor-compatible AOT function.
    pub fn new(
        descriptor: *mut c_void,
        invoker: NativeFunctionInvoker,
        param_count: usize,
    ) -> Self {
        Self {
            name: String::new(),
            descriptor,
            invoker,
            param_count,
            param_names: Vec::new(),
            param_types: Vec::new(),
            param_defaults: Vec::new(),
            param_default_constant_names: Vec::new(),
            param_by_ref: Vec::new(),
            param_tagged_scalar_ref: Vec::new(),
            param_boxed_ref: Vec::new(),
            variadic_index: None,
            return_type: None,
            returns_reference: false,
            attributes: Vec::new(),
            bridge_supported: true,
            shape: None,
        }
    }

    /// Returns this entry point reporting `name`, for a wrapper called in place of a builtin.
    pub(crate) fn with_public_name(mut self, name: &str) -> Self {
        self.name = name.to_string();
        self
    }

    /// Returns the lowercase name this callback was registered under, empty until registered.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns declaration attributes retained for native function reflection.
    pub fn attributes(&self) -> &[EvalAttribute] {
        &self.attributes
    }

    /// Appends one declaration attribute in source order, including repeated attributes.
    pub fn add_attribute(&mut self, attribute: EvalAttribute) {
        self.attributes.push(attribute);
    }

    /// Returns whether the generated registration identifies a compiler-internal declaration.
    /// Registrations without origin metadata retain user-function semantics.
    pub fn is_internal(&self) -> bool {
        self.shape.is_some_and(|shape| shape.is_internal)
    }

    /// Returns the visible positional parameter count accepted by this callback.
    pub const fn param_count(&self) -> usize {
        self.param_count
    }

    /// Records the PHP parameter name for one positional callback slot.
    pub fn set_param_name(&mut self, index: usize, name: impl Into<String>) -> bool {
        if index >= self.param_count {
            return false;
        }
        if self.param_names.len() < self.param_count {
            self.param_names.resize(self.param_count, String::new());
        }
        self.param_names[index] = name.into();
        true
    }

    /// Returns the PHP-visible parameter names registered for this callback.
    pub fn param_names(&self) -> &[String] {
        &self.param_names
    }

    /// Records the PHP declared type metadata for one positional callback slot.
    pub fn set_param_type(&mut self, index: usize, param_type: EvalParameterType) -> bool {
        if index >= self.param_count {
            return false;
        }
        if self.param_types.len() < self.param_count {
            self.param_types.resize(self.param_count, None);
        }
        self.param_types[index] = Some(param_type);
        true
    }

    /// Returns PHP declared parameter types registered for this callback.
    pub fn param_types(&self) -> &[Option<EvalParameterType>] {
        &self.param_types
    }

    /// Returns the registered declared type for one parameter slot, if any.
    pub fn param_type(&self, index: usize) -> Option<&EvalParameterType> {
        self.param_types.get(index).and_then(Option::as_ref)
    }

    /// Records a PHP default value for one positional callback slot.
    pub fn set_param_default(&mut self, index: usize, default: NativeCallableDefault) -> bool {
        if index >= self.param_count {
            return false;
        }
        if self.param_defaults.len() < self.param_count {
            self.param_defaults.resize(self.param_count, None);
        }
        self.param_defaults[index] = Some(default);
        true
    }

    /// Returns the registered default for one parameter slot, if any.
    pub fn param_default(&self, index: usize) -> Option<&NativeCallableDefault> {
        self.param_defaults.get(index).and_then(Option::as_ref)
    }

    /// Records the source constant name without replacing its lazy executable default.
    pub fn set_param_default_constant_name(&mut self, index: usize, name: String) -> bool {
        if index >= self.param_count || self.param_default(index).is_none() || name.is_empty() {
            return false;
        }
        self.param_default_constant_names.resize(self.param_count, None);
        self.param_default_constant_names[index] = Some(name);
        true
    }

    /// Returns the declared constant spelling even when evaluating its default raises Error.
    pub fn param_default_constant_name(&self, index: usize) -> Option<&str> {
        self.param_default_constant_names.get(index).and_then(Option::as_deref)
    }

    /// Records whether one positional callback parameter is by-reference.
    pub fn set_param_by_ref(&mut self, index: usize, by_ref: bool) -> bool {
        if index >= self.param_count {
            return false;
        }
        if self.param_by_ref.len() < self.param_count {
            self.param_by_ref.resize(self.param_count, false);
        }
        self.param_by_ref[index] = by_ref;
        true
    }

    /// Records which positional callback parameter is variadic.
    pub fn set_variadic_index(&mut self, index: usize) -> bool {
        if index >= self.param_count {
            return false;
        }
        self.variadic_index = Some(index);
        true
    }

    /// Records the PHP declared return type metadata for this callback.
    pub fn set_return_type(&mut self, return_type: EvalParameterType) {
        self.return_type = Some(return_type);
    }

    /// Records whether eval may dispatch this callback through the generated bridge.
    pub fn set_bridge_supported(&mut self, supported: bool) {
        self.bridge_supported = supported;
    }

    /// Returns whether one registered parameter is by-reference.
    pub fn param_by_ref(&self, index: usize) -> bool {
        self.param_by_ref.get(index).copied().unwrap_or(false)
    }

    /// Records the compiled two-word nullable-integer layout independently of PHP type metadata.
    pub fn set_param_tagged_scalar_ref(&mut self, index: usize, tagged: bool) -> bool {
        if index >= self.param_count { return false; }
        self.param_tagged_scalar_ref.resize(self.param_count, false);
        self.param_tagged_scalar_ref[index] = tagged;
        true
    }

    /// Returns whether a reference slot uses the compiled inline payload/tag scalar layout.
    pub fn param_tagged_scalar_ref(&self, index: usize) -> bool {
        self.param_tagged_scalar_ref.get(index).copied().unwrap_or(false)
    }

    /// Records the physical boxed layout independently of a parameter's declared PHP class or array type.
    pub fn set_param_boxed_ref(&mut self, index: usize, boxed: bool) -> bool {
        if index >= self.param_count { return false; }
        self.param_boxed_ref.resize(self.param_count, false);
        self.param_boxed_ref[index] = boxed;
        true
    }

    /// Reports whether the compiled invoker exposes a writable Mixed pointer slot.
    pub fn param_boxed_ref(&self, index: usize) -> bool {
        self.param_boxed_ref.get(index).copied().unwrap_or(false)
    }

    /// Returns whether one registered parameter is the variadic parameter.
    pub fn param_variadic(&self, index: usize) -> bool {
        self.variadic_index == Some(index)
    }

    /// Returns the registered declared return type, if any.
    pub fn return_type(&self) -> Option<&EvalParameterType> {
        self.return_type.as_ref()
    }

    /// Records that the AOT declaration is `function &name()`.
    pub fn set_returns_reference(&mut self, returns_reference: bool) {
        self.returns_reference = returns_reference;
    }

    /// Returns whether the AOT declaration returns by reference, for
    /// `ReflectionFunction::returnsReference()`.
    pub const fn returns_reference(&self) -> bool {
        self.returns_reference
    }

    /// Returns whether eval may dispatch this callback through the generated bridge.
    pub const fn bridge_supported(&self) -> bool {
        self.bridge_supported
    }

    /// Records the explicit PHP signature shape emitted by the generated registration.
    pub fn set_shape(&mut self, shape: NativeCallableShape) {
        self.shape = Some(shape);
    }

    /// Returns the resolved PHP-visible / compiler-internal partition of the registered slots.
    pub fn frame_shape(&self) -> NativeCallableFrameShape {
        NativeCallableFrameShape::new(self.param_count, self.variadic_index, self.shape)
    }

    /// Returns how many registered slots are PHP-visible NON-variadic parameters.
    pub fn visible_regular_param_count(&self) -> usize {
        self.frame_shape().visible_regular_param_count()
    }

    /// Returns the variadic slot the PHP source itself declared, if the source declared one.
    pub fn source_variadic_index(&self) -> Option<usize> {
        self.frame_shape().source_variadic_index()
    }

    /// Returns the minimum number of arguments this callback requires.
    ///
    /// The registered shape is authoritative, because a declared default whose VALUE the eval
    /// default ABI cannot represent (an enum case, a deeply nested constant expression) registers
    /// no default at all and would otherwise make an optional parameter look required. Only a
    /// registration that emitted no shape falls back to reading the registered defaults.
    pub fn required_param_count(&self) -> usize {
        let shape = self.frame_shape();
        if let Some(required) = shape.declared_required_param_count() {
            return required;
        }
        (0..shape.visible_regular_param_count())
            .rfind(|index| self.param_default(*index).is_none())
            .map_or(0, |index| index + 1)
    }

    /// Invokes the descriptor-compatible callback with a boxed Mixed arg array, from a frame
    /// whose `declare(strict_types=...)` mode is `strict_types`.
    ///
    /// # Safety
    /// `arg_array` must be a boxed Mixed indexed array whose elements are boxed
    /// Mixed cells following the descriptor-invoker ABI.
    pub unsafe fn call(&self, arg_array: RuntimeCellHandle, strict_types: bool) -> RuntimeCellHandle {
        // Registered AOT user functions ignore the descriptor ABI's trailing lexical-scope
        // argument. Eval-owned callbacks have their own scope stack, so global is the only
        // honest native invocation-site value at this bridge boundary; its strictness is the
        // calling frame's, which a builtin wrapper that binds by the caller's mode reads.
        RuntimeCellHandle::from_raw((self.invoker)(
            self.descriptor,
            arg_array.as_ptr(),
            native_invocation_profile(strict_types),
        ))
    }
}

/// Returns the encoded global invocation profile a descriptor invoker expects from a frame in
/// the given `strict_types` mode: `-4` for weak and `-8` for strict.
///
/// The invoker keeps private bits below the scope (bit 1 is the `call_user_func*` by-reference
/// warning marker) and shifts them away arithmetically, so the scope travels shifted left by
/// two: weak global `-1` becomes `-4` and strict global `-2` becomes `-8`. A raw `-1` would set
/// bit 1 and make every direct native invocation take the by-value path.
pub const fn native_invocation_profile(strict_types: bool) -> i64 {
    if strict_types { -8 } else { -4 }
}
