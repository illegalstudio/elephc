//! Purpose:
//! Defines normalized closure targets, capture bindings, and eval closure metadata.
//!
//! Called from:
//! - Closure construction, binding, Reflection, and callable dispatch.
//!
//! Key details:
//! - Bound receivers/scopes and by-reference captures remain explicit runtime metadata.
//! - Foreign PCNTL handler closures retain the eval context that owns their callable metadata.

use super::*;

/// Callable target represented by a PHP-visible eval `Closure` object.
#[derive(Clone)]
pub enum EvalClosureObjectTarget {
    ForeignContext {
        target: Box<EvalClosureObjectTarget>,
        owner: pcntl_runtime::EvalPcntlContextLease,
    },
    NativeDescriptor {
        callback: RuntimeCellHandle,
        display_name: String,
    },
    Named(String),
    BoundNamed {
        name: String,
        bound_this: Option<RuntimeCellHandle>,
        bound_scope: Option<String>,
    },
    InvokableObject {
        object: RuntimeCellHandle,
    },
    ObjectMethod {
        object: RuntimeCellHandle,
        method: String,
        called_class: Option<String>,
        native_class: Option<String>,
        bridge_scope: Option<String>,
    },
    StaticMethod {
        class_name: String,
        method: String,
        called_class: Option<String>,
        native_class: Option<String>,
        bridge_scope: Option<String>,
    },
}

impl EvalClosureObjectTarget {
    /// Returns the receiver edge borrowed by this target, descending through foreign-context wrappers.
    pub(crate) fn receiver_mut(&mut self) -> Option<&mut RuntimeCellHandle> {
        match self {
            Self::ForeignContext { target, .. } => target.receiver_mut(),
            Self::NativeDescriptor { callback, .. } => Some(callback),
            Self::BoundNamed { bound_this, .. } => bound_this.as_mut(),
            Self::InvokableObject { object } | Self::ObjectMethod { object, .. } => Some(object),
            Self::Named(_) | Self::StaticMethod { .. } => None,
        }
    }
}

impl EvalClosureObjectTarget {
    /// Returns whether this callable depends on metadata retained by another eval context.
    pub(crate) fn contains_foreign_context(&self) -> bool {
        matches!(self, Self::ForeignContext { .. })
    }
}

/// What a generator body keeps of the call that created it.
#[derive(Clone, Default)]
pub(crate) struct EvalGeneratorCall {
    /// Fixed parameter names and argument count, for `func_get_args()`.
    pub(crate) regular_params: Vec<String>,
    pub(crate) actual_count: usize,
    /// Arguments past the parameters, owned by the body's closure object.
    pub(crate) surplus: Vec<RuntimeCellHandle>,
    /// The late-static-binding class of a method body.
    pub(crate) called_class: Option<String>,
    /// A method body's magic constants.
    pub(crate) magic: Option<super::reference_metadata::EvalMagicScope>,
}

impl EvalGeneratorCall {
    /// Returns whether the body brought its own magic constants.
    pub(crate) fn has_magic(&self) -> bool {
        self.magic.is_some()
    }
}

/// Runtime value captured by an eval closure literal.
#[derive(Clone)]
pub struct EvalClosureCaptureBinding {
    pub(super) name: String,
    pub(super) value: RuntimeCellHandle,
    pub(super) by_ref_target: Option<EvalReferenceTarget>,
}

impl EvalClosureCaptureBinding {
    /// Creates one captured runtime value with optional caller-side by-reference storage.
    pub fn new(
        name: impl Into<String>,
        value: RuntimeCellHandle,
        by_ref_target: Option<EvalReferenceTarget>,
    ) -> Self {
        Self {
            name: name.into(),
            value,
            by_ref_target,
        }
    }

    /// Returns the captured variable name without the leading `$`.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the runtime cell captured by the closure.
    pub const fn value(&self) -> RuntimeCellHandle {
        self.value
    }

    /// Returns caller-side writeback metadata for by-reference captures.
    pub fn by_ref_target(&self) -> Option<&EvalReferenceTarget> {
        self.by_ref_target.as_ref()
    }
}

/// One eval closure instance retained by a synthetic callable name.
#[derive(Clone)]
pub struct EvalClosure {
    pub(super) function: EvalFunction,
    pub(super) captures: Vec<EvalClosureCaptureBinding>,
    pub(super) is_static: bool,
    /// The class whose code created the closure (lowercased), keying its parameter-default
    /// cache: each copy of a trait method creates its own closure op_array in php-src.
    pub(super) creating_class: Option<String>,
    /// Set for the body of a generator: the call it belongs to.
    pub(super) generator_call: Option<EvalGeneratorCall>,
}

impl EvalClosure {
    /// Creates one closure instance from its function body and captured values.
    pub fn new(
        function: EvalFunction,
        captures: Vec<EvalClosureCaptureBinding>,
        is_static: bool,
    ) -> Self {
        Self {
            function,
            captures,
            is_static,
            creating_class: None,
            generator_call: None,
        }
    }

    /// Marks the closure as the body of a generator created by `call`.
    pub(crate) fn with_generator_call(mut self, call: EvalGeneratorCall) -> Self {
        self.generator_call = Some(call);
        self
    }

    /// Returns the call behind a generator body.
    pub(crate) fn generator_call(&self) -> Option<&EvalGeneratorCall> {
        self.generator_call.as_ref()
    }

    /// Records the class whose code created the closure.
    pub fn with_creating_class(mut self, class: Option<&str>) -> Self {
        self.creating_class = class.filter(|class| !class.is_empty()).map(str::to_ascii_lowercase);
        self
    }

    /// Returns the key of this closure's parameter-default cache: its declaration, and the
    /// class whose code created it.
    pub fn default_site(&self) -> String {
        match &self.creating_class {
            Some(class) => format!("{}@{class}", self.function.name()),
            None => self.function.name().to_string(),
        }
    }

    /// Returns the executable eval function payload for this closure.
    pub fn function(&self) -> &EvalFunction {
        &self.function
    }

    /// Returns the captured runtime values attached to this closure instance.
    pub fn captures(&self) -> &[EvalClosureCaptureBinding] {
        &self.captures
    }

    /// Returns whether this closure was declared with PHP's `static function` form.
    pub const fn is_static(&self) -> bool {
        self.is_static
    }
}
