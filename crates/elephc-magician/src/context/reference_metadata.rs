//! Purpose:
//! Defines callable ABI aliases, execution-scope snapshots, reference target
//! shapes, and PHP internal array pointer state.
//!
//! Called from:
//! - Argument binding, reference writeback, object properties, and native invokers.
//!
//! Key details:
//! - Reference targets retain the exact caller-side storage and access scope needed for writeback.

use super::*;

/// Native descriptor-invoker ABI registered by generated code for AOT functions.
pub type NativeFunctionInvoker =
    unsafe extern "C" fn(*mut c_void, *mut RuntimeCell, i64) -> *mut RuntimeCell;

/// Module-generated global transfer routine. The argument is the live global
/// scope for this invocation, never a captured caller-frame address.
pub type NativeGlobalSyncHook = unsafe extern "C" fn(*mut ElephcEvalScope);

/// Both directions are registered together so a bridge cannot silently install
/// only half of the native/eval global visibility protocol.
#[derive(Clone, Copy)]
pub struct NativeGlobalSyncHooks {
    pub native_to_eval: NativeGlobalSyncHook,
    pub eval_to_native: NativeGlobalSyncHook,
}

/// Snapshot of eval execution stacks used to restore caller-sensitive access checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElephcEvalExecutionScope {
    pub(super) function_stack: Vec<String>,
    pub(super) class_stack: Vec<String>,
    pub(super) called_class_stack: Vec<String>,
}

/// PHP argument-introspection metadata for one active eval-declared callable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalFunctionArgsFrame {
    regular_params: Vec<String>,
    actual_count: usize,
    surplus: Vec<RuntimeCellHandle>,
    scope: *const ElephcEvalScope,
    sensitive_parameters: Vec<bool>,
    sensitive_variadic: Option<usize>,
}

/// One active eval callable as exposed through PHP backtrace functions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct EvalBacktraceFrame {
    function: String,
    arguments: EvalFunctionArgsFrame,
    file: String,
    line: i64,
    class_name: Option<String>,
    object: Option<RuntimeCellHandle>,
    call_type: Option<&'static str>,
}

impl EvalBacktraceFrame {
    /// Transfers the activation's retained surplus cells to its exit cleanup.
    pub(super) fn into_argument_cells(self) -> Vec<RuntimeCellHandle> {
        self.arguments.surplus
    }

    /// Creates an active frame with its entry-site and callable-kind metadata.
    pub(crate) fn new(
        function: String,
        arguments: EvalFunctionArgsFrame,
        file: String,
        line: i64,
        class_name: Option<String>,
        object: Option<RuntimeCellHandle>,
        call_type: Option<&'static str>,
    ) -> Self {
        Self {
            function,
            arguments,
            file,
            line,
            class_name,
            object,
            call_type,
        }
    }

    /// Returns the PHP function or method name without a class prefix.
    pub(crate) fn function(&self) -> &str {
        &self.function
    }

    /// Returns the live PHP argument metadata for this activation.
    pub(crate) const fn arguments(&self) -> &EvalFunctionArgsFrame {
        &self.arguments
    }

    /// Returns the source file containing the call that entered this activation.
    pub(crate) fn file(&self) -> &str {
        &self.file
    }

    /// Returns the source line containing the call that entered this activation.
    pub(crate) const fn line(&self) -> i64 {
        self.line
    }

    /// Returns the PHP class name for method and class-bound closure frames.
    pub(crate) fn class_name(&self) -> Option<&str> {
        self.class_name.as_deref()
    }

    /// Returns the borrowed active object for an instance frame.
    pub(crate) const fn object(&self) -> Option<RuntimeCellHandle> {
        self.object
    }

    /// Returns `->` for instance calls, `::` for static calls, or no marker for functions.
    pub(crate) const fn call_type(&self) -> Option<&'static str> {
        self.call_type
    }
}

/// Reads which parameters carry `#[SensitiveParameter]`, and where a sensitive variadic starts.
pub(crate) fn sensitive_parameter_flags(
    attributes: &[Vec<crate::eval_ir::EvalAttribute>],
    variadic: &[bool],
) -> (Vec<bool>, Option<usize>) {
    let flags: Vec<bool> = attributes.iter().map(|attributes| attributes.iter()
        .any(|attribute| attribute.name().trim_start_matches('\\').eq_ignore_ascii_case("SensitiveParameter")))
        .collect();
    let start = variadic.iter().position(|variadic| *variadic)
        .filter(|index| flags.get(*index).copied().unwrap_or(false));
    (flags, start)
}

impl EvalFunctionArgsFrame {
    /// Builds an active frame from fixed parameter names and positional surplus values.
    pub(crate) fn new(
        regular_params: Vec<String>,
        actual_count: usize,
        surplus: Vec<RuntimeCellHandle>,
    ) -> Self {
        Self {
            regular_params,
            actual_count,
            surplus,
            scope: std::ptr::null(),
            sensitive_parameters: Vec::new(),
            sensitive_variadic: None,
        }
    }

    /// Associates the frame with the stable stack scope used for this activation.
    pub(crate) fn bind_scope(&mut self, scope: &ElephcEvalScope) {
        self.scope = scope as *const ElephcEvalScope;
    }

    /// Keeps redaction metadata separate from func_get_args, which returns real arguments.
    pub(crate) fn set_sensitive_parameters(&mut self, attributes: &[Vec<crate::eval_ir::EvalAttribute>], variadic: &[bool]) {
        (self.sensitive_parameters, self.sensitive_variadic) = sensitive_parameter_flags(attributes, variadic);
    }

    /// Reports whether a positional argument belongs to a sensitive fixed or variadic parameter.
    pub(crate) fn is_sensitive(&self, position: usize) -> bool {
        self.sensitive_parameters.get(position).copied().unwrap_or(false)
            || self.sensitive_variadic.is_some_and(|start| position >= start)
    }

    /// Lists which actual arguments a backtrace must redact, or nothing when none is sensitive.
    pub(crate) fn sensitive_positions(&self) -> Vec<bool> {
        let flags: Vec<bool> = (0..self.actual_count).map(|position| self.is_sensitive(position)).collect();
        if flags.iter().any(|flag| *flag) { flags } else { Vec::new() }
    }

    /// Returns the live activation scope associated before the frame was pushed.
    pub(crate) fn scope(&self) -> Option<&ElephcEvalScope> {
        // SAFETY: callable execution binds this pointer after the scope reaches its final
        // stack location, pops the frame before that local is dropped, and never moves the
        // scope while the frame is active.
        unsafe { self.scope.as_ref() }
    }

    /// Returns the number of arguments PHP considers passed to this invocation.
    pub(crate) const fn actual_count(&self) -> usize {
        self.actual_count
    }

    /// Returns the fixed parameter name at one PHP argument position.
    pub(crate) fn regular_param(&self, position: usize) -> Option<&str> {
        self.regular_params.get(position).map(String::as_str)
    }

    /// Returns a positional surplus argument after the fixed parameter prefix.
    pub(crate) fn surplus_arg(&self, position: usize) -> Option<RuntimeCellHandle> {
        self.surplus.get(position).copied()
    }

    /// Returns the number of fixed parameters preceding the positional surplus tail.
    pub(crate) const fn regular_param_count(&self) -> usize {
        self.regular_params.len()
    }
}

/// PHP-visible magic-constant names for the current eval execution frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EvalMagicScope {
    pub(super) function_name: String,
    pub(super) method_name: String,
    pub(super) class_name: String,
    pub(super) trait_name: String,
}

/// Caller-side storage target that can remain linked to an eval object property.
#[derive(Clone)]
pub enum EvalReferenceTarget {
    Variable {
        scope: crate::scope::EvalScopeRef,
        name: String,
    },
    ArrayElement {
        scope: crate::scope::EvalScopeRef,
        array_name: String,
        index: EvalArrayReferenceKey,
    },
    NestedArrayElement {
        array_target: Box<EvalReferenceTarget>,
        index: EvalArrayReferenceKey,
    },
    /// An escaping element alias keeps its normalized key as Rust-owned data, never as a native cell.
    PersistentArrayElement {
        array_target: Box<EvalReferenceTarget>,
        key: EvalArrayReferenceKey,
    },
    ObjectProperty {
        object: RuntimeCellHandle,
        property: String,
        access_scope: ElephcEvalExecutionScope,
    },
    StaticProperty {
        class_name: String,
        property: String,
        access_scope: ElephcEvalExecutionScope,
    },
    /// One function's `static` local, which lives in the context and outlives every activation.
    ///
    /// A by-reference RETURN of a static local must name it this way. The scope-based
    /// `Variable` target points into the activation scope, which is drained the moment the call
    /// returns, so the caller would hold a reference into freed storage.
    StaticLocal {
        function: String,
        name: String,
    },
    Cell {
        cell: RuntimeCellHandle,
    },
    InvokerSlot {
        slot: usize,
        source_tag: u64,
    },
}

impl EvalReferenceTarget {
    /// Returns the object an `ObjectProperty` target names.
    ///
    /// A property alias (`$this->ref = &$items`) keeps a reference of its own to that object (the
    /// binding retains it), so whoever drops or copies an alias entry gives back or takes that
    /// reference through this handle.
    pub fn property_alias_object(&self) -> Option<RuntimeCellHandle> {
        match self {
            Self::ObjectProperty { object, .. } => Some(*object),
            _ => None,
        }
    }

    /// Names the target's kind for eval traces.
    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Variable { .. } => "Variable",
            Self::ArrayElement { .. } => "ArrayElement",
            Self::NestedArrayElement { .. } => "NestedArrayElement",
            Self::PersistentArrayElement { .. } => "PersistentArrayElement",
            Self::ObjectProperty { .. } => "ObjectProperty",
            Self::StaticProperty { .. } => "StaticProperty",
            Self::StaticLocal { .. } => "StaticLocal",
            Self::Cell { .. } => "Cell",
            Self::InvokerSlot { .. } => "InvokerSlot",
        }
    }
}

/// Normalized PHP array key used for eval-side reference metadata.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum EvalArrayReferenceKey {
    Int(i64),
    String(Vec<u8>),
}

/// Reference metadata that is valid only while its original boxed array allocation is live.
#[derive(Clone)]
pub(crate) struct EvalArrayReferenceAliases {
    pub(super) targets: HashMap<EvalArrayReferenceKey, EvalReferenceTarget>,
    pub(super) lifetime: crate::ffi::array_references::ArrayReferenceCellLifetime,
}

/// PHP internal array pointer state tracked per runtime array cell.
///
/// Runtime cells do not carry PHP's `zend_array` internal position, so eval
/// models it as a cursor over the array's iteration order. PHP has exactly one
/// invalid state: once the cursor runs off either end, only `reset()`/`end()`
/// bring it back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvalArrayCursor {
    /// The pointer addresses one zero-based iteration position.
    Position(usize),
    /// The pointer ran off an end and no longer addresses an element.
    Invalid,
}

/// Late-static dispatch metadata attached to eval-created static callable arrays.
#[derive(Clone)]
pub(super) struct EvalStaticCallableMetadata {
    pub(super) class_name: String,
    pub(super) method: String,
    pub(super) called_class: String,
    pub(super) native_class: Option<String>,
    pub(super) bridge_scope: Option<String>,
}

/// Native instance-method dispatch metadata attached to eval-created method callables.
#[derive(Clone)]
pub(super) struct EvalObjectCallableMetadata {
    pub(super) object: usize,
    pub(super) method: String,
    pub(super) called_class: String,
    pub(super) native_class: String,
    pub(super) bridge_scope: String,
}
