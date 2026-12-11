//! Purpose:
//! Defines the runtime value operation contract used by the EvalIR interpreter.
//! The trait abstracts over opaque elephc runtime cells while eval drives PHP semantics.
//!
//! Called from:
//! - `crate::interpreter::execute_program_with_context()`
//! - Eval builtin and expression execution helpers.
//!
//! Key details:
//! - Implementors own allocation, retain/release, casting, arithmetic, and target runtime calls.
//! - Tag constants mirror boxed Mixed runtime tags consumed by eval-only helpers.

use std::ffi::c_void;

use elephc_builtin_contract::RuntimeBuiltinId;

use crate::errors::EvalStatus;
use crate::eval_ir::EvalBinOp;
use crate::value::RuntimeCellHandle;

mod builtins;
pub(in crate::interpreter) mod object_operators;
pub(in crate::interpreter) mod simplexml_properties;
pub(crate) use builtins::default_builtin_call;

thread_local! {
    /// Fallback recursion chain for embedders without the generated Fiber-aware runtime hook.
    static FALLBACK_MAGIC_SET_GUARDS: std::cell::RefCell<Vec<(usize, u64, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// Getter identities have a separate namespace for non-native embedders.
    static FALLBACK_MAGIC_GET_GUARDS: std::cell::RefCell<Vec<(usize, u64, String)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// One PHP-visible parameter decoded from a native callable descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeCallableParameterMetadata {
    /// PHP parameter name, without `$`.
    pub name: String,
    /// Descriptor ABI type tag for the parameter's physical representation.
    pub type_tag: u64,
    /// Whether the PHP declaration passes this parameter by reference.
    pub by_ref: bool,
    /// Exact optional source declaration, independent from the physical type tag.
    pub logical_type: Option<elephc_generics::Type>,
}

/// The caller-visible argument shape carried by a native callable descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeCallableSignatureMetadata {
    /// Whether the declaration record exists, separate from untyped parameters in a new record.
    pub has_logical_sources: bool,
    /// Optional immutable declared result, never inferred from a returned cell.
    pub return_type: Option<elephc_generics::Type>,
    /// PHP display name retained by the descriptor.
    pub display_name: String,
    /// Caller-visible regular parameters followed by the source variadic, when present.
    pub parameters: Vec<NativeCallableParameterMetadata>,
    /// Number of non-variadic parameters visible to PHP callers.
    pub regular_param_count: usize,
    /// Public index of the source-declared variadic parameter.
    pub variadic_index: Option<usize>,
}

/// Runtime value hooks required by the EvalIR interpreter.
pub trait RuntimeValueOps {
    /// Reports the policy encoded by these hooks before any value operation runs.
    /// Existing hosts default to permissive hooks. Only a policy-independent implementation
    /// may return None; generated native hooks report their immutable compiled profile.
    fn fixed_semantic_profile(&self) -> Result<Option<elephc_semantics::SemanticProfile>, EvalStatus> {
        Ok(Some(elephc_semantics::SemanticProfile::PERMISSIVE))
    }

    /// Replaces the explicitly authorized native bridge scope, returning the previous override.
    fn replace_native_class_scope(&mut self, _scope: Option<String>) -> Option<String> { None }

    /// Boxes a borrowed persistent native callable descriptor for Reflection default factories.
    fn native_callable_from_raw(&mut self, _descriptor: usize) -> Result<RuntimeCellHandle, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Decodes the public signature of a boxed native callable descriptor.
    fn native_callable_signature(
        &mut self,
        _callback: RuntimeCellHandle,
    ) -> Result<Option<NativeCallableSignatureMetadata>, EvalStatus> {
        Ok(None)
    }

    /// Invokes a borrowed native callable and supplied argument box under an explicit native scope.
    /// Implementors return an owned result and contain native exceptions below the Rust boundary.
    fn invoke_native_callable(
        &mut self,
        _callback: RuntimeCellHandle,
        _arguments: RuntimeCellHandle,
        _invocation_scope: i64,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Invokes a reviewed static operator adapter using PHP-visible arguments.
    /// Native implementations bind hidden physical parameters before entering the method.
    fn operator_static_call(&mut self, class: &str, method: &str, args: Vec<RuntimeCellHandle>) -> Result<RuntimeCellHandle, EvalStatus> {
        self.static_method_call(class, method, args)
    }

    /// Invokes a reviewed instance operator adapter using PHP-visible arguments.
    fn operator_method_call(&mut self, object: RuntimeCellHandle, method: &str, args: Vec<RuntimeCellHandle>) -> Result<RuntimeCellHandle, EvalStatus> {
        self.method_call(object, method, args)
    }

    /// Converts a borrowed value into an independently owned PHP array.
    fn cast_array(&mut self, _value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Checks the shared native formatter recursion stack before invoking a debug hook.
    fn debug_guard_find(&mut self, _object: RuntimeCellHandle) -> Result<bool, EvalStatus> { Ok(false) }

    /// Pushes one native formatter receiver, returning the previous shared depth when supported.
    fn debug_guard_push(&mut self, _object: RuntimeCellHandle) -> Result<Option<u64>, EvalStatus> { Ok(None) }

    /// Restores a previously acquired native formatter recursion depth.
    fn debug_guard_restore(&mut self, _depth: u64) -> Result<(), EvalStatus> { Ok(()) }

    /// Borrows operands for an explicitly checked operation and returns one independent owner.
    /// The versioned native adapter contains exceptions below Rust; unsupported hosts fail closed.
    fn checked_numeric(
        &mut self, _op: elephc_semantics::numeric::CheckedNumericOp,
        _left: RuntimeCellHandle, _right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Borrows one scalar for exact unary arithmetic; strict hosts must provide the protected hook.
    fn numeric_unary(
        &mut self, op: elephc_semantics::numeric_unary::NumericUnaryOp,
        policy: elephc_semantics::arithmetic_policy::ArithmeticPolicy, value: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        if !policy.is_permissive() { return Err(EvalStatus::UnsupportedConstruct); }
        let zero = self.int(0)?;
        let result = match op {
            elephc_semantics::numeric_unary::NumericUnaryOp::Plus => self.add_raw(zero, value),
            elephc_semantics::numeric_unary::NumericUnaryOp::Negate => self.sub_raw(zero, value),
        };
        match (result, self.release(zero)) {
            (Err(status), _) => Err(status),
            (Ok(result), Err(status)) => {
                if !result.is_borrowed() { let _ = self.release(result); }
                Err(status)
            }
            (Ok(result), Ok(())) => Ok(result),
        }
    }

    /// Applies the shared internal-class handler before scalar runtime arithmetic.
    fn add(&mut self, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::arithmetic(self, elephc_builtin_contract::ObjectArithmetic::Add, left, right)? {
            return Ok(result);
        }
        self.add_raw(left, right)
    }

    /// Applies the shared internal-class handler before scalar runtime arithmetic.
    fn sub(&mut self, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::arithmetic(self, elephc_builtin_contract::ObjectArithmetic::Sub, left, right)? {
            return Ok(result);
        }
        self.sub_raw(left, right)
    }

    /// Applies the shared internal-class handler before scalar runtime arithmetic.
    fn mul(&mut self, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::arithmetic(self, elephc_builtin_contract::ObjectArithmetic::Mul, left, right)? {
            return Ok(result);
        }
        self.mul_raw(left, right)
    }

    /// Applies the shared internal-class handler before scalar runtime arithmetic.
    fn div(&mut self, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::arithmetic(self, elephc_builtin_contract::ObjectArithmetic::Div, left, right)? {
            return Ok(result);
        }
        self.div_raw(left, right)
    }

    /// Applies the shared internal-class handler before scalar runtime arithmetic.
    fn modulo(&mut self, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::arithmetic(self, elephc_builtin_contract::ObjectArithmetic::Mod, left, right)? {
            return Ok(result);
        }
        self.modulo_raw(left, right)
    }

    /// Applies the shared internal-class handler before scalar runtime arithmetic.
    fn pow(&mut self, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::arithmetic(self, elephc_builtin_contract::ObjectArithmetic::Pow, left, right)? {
            return Ok(result);
        }
        self.pow_raw(left, right)
    }

    /// Applies the shared internal-class handler before scalar bitwise operations.
    fn bitwise_dispatch(
        &mut self,
        op: EvalBinOp,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        object_operators::bitwise_result(self, op, left, right)
    }

    /// Applies the shared internal-class handler before scalar bitwise NOT.
    fn bit_not_dispatch(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::bit_not(self, value)? {
            return Ok(result);
        }
        self.bit_not(value)
    }

    /// Materializes PHP's `_IS_NUMBER` view of an internal value object for numeric aggregates.
    fn number_value(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        match object_operators::number_cast(self, value)? {
            Some(number) => Ok(number),
            None => Ok(value),
        }
    }

    /// Compares internal value classes while preserving strict object identity.
    fn compare(&mut self, op: EvalBinOp, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if !matches!(op, EvalBinOp::StrictEq | EvalBinOp::StrictNotEq) {
            if let Some(result) = object_operators::comparison(self, op, left, right)? { return Ok(result); }
        }
        self.compare_raw(op, left, right)
    }

    /// Orders internal value classes through their full-precision comparison contract.
    fn spaceship(&mut self, left: RuntimeCellHandle, right: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = object_operators::comparison(self, EvalBinOp::Spaceship, left, right)? { return Ok(result); }
        self.spaceship_raw(left, right)
    }

    /// Reads the reviewed internal boolean handler before ordinary object truthiness.
    fn truthy(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        if let Some(result) = object_operators::truthy(self, value)? { return Ok(result); }
        self.truthy_raw(value)
    }

    /// Boolean casts and conditional tests consume the same internal object contract.
    fn cast_bool(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        let truthy = self.truthy(value)?;
        self.bool_value(truthy)
    }

    /// Publishes a successful eval-owned resource close to a shared native inventory.
    fn resource_closed(&mut self, _resource: RuntimeCellHandle) -> Result<(), EvalStatus> { Ok(()) }

    /// Writes a diagnostic already dispatched and filtered by its precise PHP error level.
    fn warning_unhandled(&mut self, message: &str) -> Result<(), EvalStatus> {
        self.warning(message)
    }

    /// Records a diagnostic that reached PHP's default error path for `error_get_last()`.
    /// Implementations without a native runtime keep no such record.
    fn record_last_error(&mut self, _level: i64, _message: &str, _file: &str, _line: i64) -> Result<(), EvalStatus> {
        Ok(())
    }

    /// Materializes one suspended native PHP frame, or returns None at the end of the stack.
    fn runtime_backtrace_entry(&mut self, _index: usize, _options: i64) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Ok(None)
    }

    /// Returns the process resource inventory when a shared native runtime is available.
    fn runtime_resource_inventory(&mut self, _selector: i64) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Ok(None)
    }

    /// Calls a typed boxed-cell runtime builtin when this implementation supports it.
    /// Arguments are borrowed for the call. A successful result owns an independent
    /// lease, or carries borrowed provenance so its caller can retain it before cleanup.
    /// Returning `None` declines dispatch without consuming any argument.
    ///
    /// Test and embedding implementations inherit this adapter over the existing
    /// value-operation contract. The generated-runtime adapter overrides it with
    /// the versioned C ABI, so Magician does not select production helpers by name.
    fn runtime_builtin_call(
        &mut self,
        id: RuntimeBuiltinId,
        args: &[RuntimeCellHandle],
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        default_builtin_call(self, id, args)
    }

    /// Transfers a pending exception produced by the boxed builtin runtime to its eval caller.
    fn take_pending_runtime_throwable(&mut self) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Ok(None)
    }

    /// Gets or replaces the process-wide error-reporting mask through the generated runtime.
    ///
    /// Pure interpreter implementations return `UnsupportedConstruct` so the
    /// eval context can retain its local mask.
    fn runtime_error_reporting(
        &mut self,
        _replacement: Option<i64>,
    ) -> Result<i64, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Installs a process-wide user error handler through the generated runtime.
    fn runtime_error_handler_set(
        &mut self,
        _callback: Option<RuntimeCellHandle>,
        _levels: i64,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Restores the prior process-wide user error handler through the generated runtime.
    fn runtime_error_handler_restore(&mut self) -> Result<(), EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Returns an independently owned copy of the process-wide user error handler callback.
    ///
    /// `Ok(None)` means no handler is active. Pure interpreter implementations return
    /// `UnsupportedConstruct` so the eval context can read its local handler stack.
    fn runtime_error_handler_get(&mut self) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Invokes the active process-wide user error handler with borrowed callback arguments.
    ///
    /// Returns `Ok(None)` when no handler covers `level`, otherwise returns the
    /// handler's owned boxed result for exact-false classification by eval.
    fn runtime_error_handler_dispatch(
        &mut self,
        _level: i64,
        _args: &[RuntimeCellHandle],
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Installs a process-wide exception handler through the generated runtime.
    ///
    /// Pure interpreter implementations return `UnsupportedConstruct` so the
    /// eval context can use its local handler stack instead.
    fn runtime_exception_handler_set(
        &mut self,
        _callback: Option<RuntimeCellHandle>,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Restores the prior process-wide exception handler through the generated runtime.
    fn runtime_exception_handler_restore(&mut self) -> Result<(), EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Returns an independently owned copy of the process-wide exception handler callback.
    ///
    /// `Ok(None)` means no handler is active. Pure interpreter implementations return
    /// `UnsupportedConstruct` so the eval context can read its local handler stack.
    fn runtime_exception_handler_get(&mut self) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Creates a runtime indexed-array cell with room for at least `capacity` elements.
    fn array_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime indexed-array cell specialized for direct string payload slots.
    fn string_array_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Appends one string payload to a runtime string-array cell.
    fn string_array_push(
        &mut self,
        array: RuntimeCellHandle,
        value: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime indexed-array cell specialized for direct object payload slots: the
    /// storage compiled `array<Class>` readers (a reflector's member list) expect.
    fn object_array_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Appends one object to a runtime object-array cell, retaining it for the array; the
    /// caller keeps its own owner.
    fn object_array_push(
        &mut self,
        array: RuntimeCellHandle,
        object: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime associative-array cell with room for at least `capacity` elements.
    fn assoc_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Reads one element from a runtime Mixed cell using PHP array-read semantics.
    ///
    /// Missing keys and non-array receivers return PHP null, matching the generated
    /// `__rt_mixed_array_get` runtime helper.
    fn array_get(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Reads once, distinguishing an absent element from an owned present null cell.
    /// Providers preserve original-key conversion and return no lease for absence.
    fn array_get_checked(
        &mut self, array: RuntimeCellHandle, index: RuntimeCellHandle, preserve_reference: bool,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus>;

    /// Returns an owned argument read, preserving a stored PHP reference when supported.
    fn array_get_preserving_references(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.array_get(array, index)
    }

    /// Copies a stored element, preserving only references with another owner before the read.
    fn array_get_for_structural_copy(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let value = self.array_get_preserving_references(array, index)?;
        let reference = match self.is_reference(value) {
            Ok(reference) => reference,
            Err(status) => {
                if !value.is_borrowed() { let _ = self.release(value); }
                return Err(status);
            }
        };
        if !reference { return Ok(value); }
        // The source array still owns this slot. Retire the read lease before testing
        // whether some other PHP owner shares it, just as native array COW does.
        if !value.is_borrowed() { self.release(value)?; }
        let stored = value.borrowed();
        if self.reference_is_shared(stored)? {
            self.retain(stored)
        } else {
            self.copy_value(stored)
        }
    }

    /// Checks whether a normalized PHP array key exists without conflating null values with misses.
    fn array_key_exists(
        &mut self,
        key: RuntimeCellHandle,
        array: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns the foreach-visible key at a zero-based iteration position.
    fn array_iter_key(
        &mut self,
        array: RuntimeCellHandle,
        position: usize,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Writes one element to a runtime array-like Mixed cell and returns the target cell.
    /// Borrows the receiver, key, and value. Storage retains the value; callers must
    /// release temporary key/value owners separately. The returned receiver adds no owner.
    fn array_set(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
        value: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Fetches an owned child cell attached to trusted internal SPL storage for mutation.
    fn spl_storage_fetch_for_write(
        &mut self,
        _array: RuntimeCellHandle,
        _index: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Stores one element through the protected companion path for an attached SPL child cell.
    fn spl_storage_array_set(
        &mut self,
        _array: RuntimeCellHandle,
        _index: RuntimeCellHandle,
        _value: RuntimeCellHandle,
    ) -> Result<(), EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Reads one insertion-order element using the same ownership contract as array_get.
    /// Providers with distinct numeric string keys must override the normalized-key fallback.
    fn array_iter_value(&mut self, array: RuntimeCellHandle, position: usize) -> Result<RuntimeCellHandle, EvalStatus> {
        let key = self.array_iter_key(array, position)?;
        let value = self.array_get(array, key);
        let released = if key.is_borrowed() { Ok(()) } else { self.release(key) };
        match (value, released) {
            (Err(error), _) => Err(error),
            (Ok(value), Err(error)) => {
                if !value.is_borrowed() { let _ = self.release(value); }
                Err(error)
            }
            (Ok(value), Ok(())) => Ok(value),
        }
    }

    /// Creates an independent PHP array value for a by-value variable assignment.
    /// Native implementations may share the payload until an ordinary COW write.
    fn copy_array_value(
        &mut self,
        array: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.array_clone_shallow(array)
    }

    /// Creates a shallow array copy before writeback paths perform PHP COW writes.
    fn array_clone_shallow(
        &mut self,
        array: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let len = self.array_len(array)?;
        let result = match self.type_tag(array)? {
            EVAL_TAG_ARRAY => self.array_new(len)?,
            EVAL_TAG_ASSOC => self.assoc_new(len)?,
            _ => return Err(EvalStatus::RuntimeFatal),
        };
        let mut operands = Vec::new();
        let mut copied = (|| {
            for position in 0..len {
                let key = self.array_iter_key(array, position)?;
                operands.push(key);
                let value = self.array_get_for_structural_copy(array, key)?;
                operands.push(value);
                self.array_set(result, key, value)?;
            }
            Ok(())
        })();
        for operand in operands {
            if !operand.is_borrowed() {
                let released = self.release(operand);
                if copied.is_ok() { copied = released; }
            }
        }
        match copied {
            Ok(()) => Ok(result),
            Err(status) => {
                let _ = self.release(result);
                Err(status)
            }
        }
    }

    /// Reads a named property from a runtime object held in a boxed Mixed cell.
    fn property_get(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns an owned native reference in the declaring scope authorized by the interpreter.
    fn property_reference(
        &mut self, _object: RuntimeCellHandle, _property: &str, _scope: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Ok(None)
    }

    /// Checks whether a generated/AOT instance property is initialized.
    fn property_is_initialized(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<bool, EvalStatus>;

    /// Writes a named property while borrowing both boxed operands.
    /// Stored values acquire an independent reference; callers still own their input leases.
    fn property_set(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
        value: RuntimeCellHandle,
    ) -> Result<(), EvalStatus>;

    /// Writes a byte-exact property name, with UTF-8 fallback for providers without raw names.
    fn property_set_bytes(&mut self, object: RuntimeCellHandle, property: &[u8],
        value: RuntimeCellHandle) -> Result<(), EvalStatus> {
        let property = std::str::from_utf8(property).map_err(|_| EvalStatus::UnsupportedConstruct)?;
        self.property_set(object, property, value)
    }

    /// Mirrors an eval `__set` pair into the generated runtime's Fiber-local guard chain.
    fn native_magic_set_guard_push(
        &mut self,
        object_identity: u64,
        property: &str,
        node: &mut [u64; 4],
    ) -> Result<bool, EvalStatus> {
        FALLBACK_MAGIC_SET_GUARDS.with(|guards| {
            let mut guards = guards.borrow_mut();
            if guards.iter().any(|(_, active_object, active_property)| {
                *active_object == object_identity && active_property == property
            }) {
                return Ok(false);
            }
            guards.push((node.as_ptr() as usize, object_identity, property.to_string()));
            Ok(true)
        })
    }

    /// Removes a guard node previously accepted by `native_magic_set_guard_push`.
    fn native_magic_set_guard_pop(
        &mut self,
        node: &mut [u64; 4],
    ) -> Result<(), EvalStatus> {
        FALLBACK_MAGIC_SET_GUARDS.with(|guards| {
            let removed = guards.borrow_mut().pop();
            debug_assert_eq!(removed.as_ref().map(|guard| guard.0), Some(node.as_ptr() as usize));
        });
        Ok(())
    }

    /// Mirrors an eval `__get` pair into the generated runtime's Fiber-local guard chain.
    fn native_magic_get_guard_push(
        &mut self,
        object_identity: u64,
        property: &str,
        node: &mut [u64; 4],
    ) -> Result<bool, EvalStatus> {
        FALLBACK_MAGIC_GET_GUARDS.with(|guards| {
            let mut guards = guards.borrow_mut();
            if guards.iter().any(|(_, active_object, active_property)| {
                *active_object == object_identity && active_property == property
            }) {
                return Ok(false);
            }
            guards.push((node.as_ptr() as usize, object_identity, property.to_string()));
            Ok(true)
        })
    }

    /// Removes a guard node previously accepted by `native_magic_get_guard_push`.
    fn native_magic_get_guard_pop(
        &mut self,
        node: &mut [u64; 4],
    ) -> Result<(), EvalStatus> {
        FALLBACK_MAGIC_GET_GUARDS.with(|guards| {
            let removed = guards.borrow_mut().pop();
            debug_assert_eq!(removed.as_ref().map(|guard| guard.0), Some(node.as_ptr() as usize));
        });
        Ok(())
    }

    /// Uninitializes an authorized native slot or removes a public dynamic entry, returning false for eval-only storage.
    /// The native owner is released after the slot receives its uninitialized marker.
    fn unset_native_typed_property(
        &mut self,
        _object: RuntimeCellHandle,
        _property: &str,
    ) -> Result<bool, EvalStatus> {
        Ok(false)
    }

    /// Reads a generated/AOT static property through the generated bridge.
    fn static_property_get(
        &mut self,
        class_name: &str,
        property: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus>;

    /// Retains an eligible native static property's persistent PHP reference when supported.
    fn static_property_reference(
        &mut self, _class_name: &str, _property: &str, _scope: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> { Ok(None) }

    /// Physically rebinds an eligible native static declaration to a borrowed persistent reference.
    fn static_property_reference_bind(
        &mut self, _class_name: &str, _property: &str, _reference: RuntimeCellHandle,
    ) -> Result<bool, EvalStatus> { Ok(false) }

    /// Checks whether a generated/AOT static property is initialized.
    fn static_property_is_initialized(
        &mut self,
        class_name: &str,
        property: &str,
    ) -> Result<bool, EvalStatus>;

    /// Writes a generated/AOT static property through the generated bridge.
    fn static_property_set(
        &mut self,
        class_name: &str,
        property: &str,
        value: RuntimeCellHandle,
    ) -> Result<bool, EvalStatus>;

    /// Consumes one ReflectionClass value argument, retiring conversions before publication when supported.
    fn static_property_class_set(
        &mut self, class_name: &str, property: &str, argument: RuntimeCellHandle,
    ) -> Result<bool, EvalStatus> {
        let result = self.static_property_set(class_name, property, argument);
        let cleanup = self.release(argument);
        match result { Err(status) => Err(status), Ok(updated) => cleanup.map(|()| updated) }
    }

    /// Reads a generated/AOT class-like constant through the generated bridge.
    fn class_constant_get(
        &mut self,
        class_name: &str,
        constant: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus>;

    /// Creates a shallow clone of a runtime object held in a boxed Mixed cell.
    fn object_clone_shallow(
        &mut self,
        object: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns the number of public JSON-visible properties on a runtime object.
    fn object_property_len(&mut self, object: RuntimeCellHandle) -> Result<usize, EvalStatus>;

    /// Returns the public property key at a zero-based JSON object iteration position.
    fn object_property_iter_key(
        &mut self,
        object: RuntimeCellHandle,
        position: usize,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Reports whether the object has a public dynamic-property entry with this exact name.
    ///
    /// Pure interpreter implementations can derive this from their visible-property iterator.
    /// The generated runtime overrides it because user-class dynamic hashes are layout-specific
    /// and deliberately absent from the stdClass-oriented object iterator.
    fn object_dynamic_property_exists(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<bool, EvalStatus> {
        let property_count = self.object_property_len(object)?;
        for position in 0..property_count {
            let key = self.object_property_iter_key(object, position)?;
            let key_bytes = self.string_bytes(key);
            self.release(key)?;
            if key_bytes? == property.as_bytes() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Calls a named method on a runtime object held in a boxed Mixed cell.
    fn method_call(
        &mut self,
        object: RuntimeCellHandle,
        method: &str,
        args: Vec<RuntimeCellHandle>,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Calls a named static method through the generated AOT bridge.
    fn static_method_call(
        &mut self,
        class_name: &str,
        method: &str,
        args: Vec<RuntimeCellHandle>,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Converts a generated native call result into an eval result or pending throwable status.
    fn native_call_result(
        &mut self,
        result: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        if result.is_null() {
            Err(EvalStatus::RuntimeFatal)
        } else {
            Ok(result)
        }
    }

    /// Materializes a synthetic `ReflectionAttribute` object through generated private-layout code.
    fn reflection_attribute_new(
        &mut self,
        name: &str,
        args: RuntimeCellHandle,
        target: u64,
        repeated: bool,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Materializes a synthetic ReflectionClass/Method/Property object through generated private-layout code.
    fn reflection_owner_new(
        &mut self,
        owner_kind: u64,
        reflected_name: &str,
        attrs: RuntimeCellHandle,
        interface_names: RuntimeCellHandle,
        trait_names: RuntimeCellHandle,
        method_names: RuntimeCellHandle,
        property_names: RuntimeCellHandle,
        method_objects: RuntimeCellHandle,
        property_objects: RuntimeCellHandle,
        parent_class: RuntimeCellHandle,
        flags: u64,
        modifiers: u64,
        method_modifiers: u64,
        constant_value: RuntimeCellHandle,
        backing_value: RuntimeCellHandle,
        constructor: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns generated AOT ReflectionMethod flags for a class/method pair.
    fn reflection_method_flags(
        &mut self,
        class_name: &str,
        method_name: &str,
    ) -> Result<Option<u64>, EvalStatus>;

    /// Returns the generated AOT declaring class for a class/method pair.
    fn reflection_method_declaring_class(
        &mut self,
        class_name: &str,
        method_name: &str,
    ) -> Result<Option<String>, EvalStatus>;

    /// Returns generated AOT ReflectionMethod names visible for one class.
    fn reflection_method_names(
        &mut self,
        class_name: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns the generated program source file used for AOT reflection metadata.
    fn reflection_source_file(&mut self) -> Result<Option<String>, EvalStatus> {
        Ok(None)
    }

    /// Returns generated AOT ReflectionClass modifier flags for one class.
    fn reflection_class_flags(&mut self, class_name: &str) -> Result<Option<u64>, EvalStatus>;

    /// Returns generated AOT ReflectionProperty flags for a class/property pair.
    fn reflection_property_flags(
        &mut self,
        class_name: &str,
        property_name: &str,
    ) -> Result<Option<u64>, EvalStatus>;

    /// Returns the generated AOT declaring class for a class/property pair.
    fn reflection_property_declaring_class(
        &mut self,
        class_name: &str,
        property_name: &str,
    ) -> Result<Option<String>, EvalStatus>;

    /// Returns generated AOT ReflectionProperty names visible for one class.
    fn reflection_property_names(
        &mut self,
        class_name: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns generated AOT ReflectionClassConstant values without visibility checks.
    fn reflection_constant_value(
        &mut self,
        class_name: &str,
        constant_name: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus>;

    /// Returns generated AOT ReflectionClassConstant flags for a class/constant pair.
    fn reflection_constant_flags(
        &mut self,
        class_name: &str,
        constant_name: &str,
    ) -> Result<Option<u64>, EvalStatus>;

    /// Returns the generated AOT declaring class for a class/constant pair.
    fn reflection_constant_declaring_class(
        &mut self,
        class_name: &str,
        constant_name: &str,
    ) -> Result<Option<String>, EvalStatus>;

    /// Returns generated AOT ReflectionClassConstant names visible for one class.
    fn reflection_constant_names(
        &mut self,
        class_name: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns generated/AOT interface names visible for one reflected class-like symbol.
    fn reflection_class_interface_names(
        &mut self,
        class_name: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns generated/AOT trait names visible for one reflected class-like symbol.
    fn reflection_class_trait_names(
        &mut self,
        class_name: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns generated/AOT trait alias names visible for one reflected class-like symbol.
    fn reflection_class_trait_alias_names(
        &mut self,
        class_name: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns generated/AOT trait alias sources visible for one reflected class-like symbol.
    fn reflection_class_trait_alias_sources(
        &mut self,
        class_name: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a named runtime object without constructor arguments.
    fn new_object(&mut self, class_name: &str) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Calls the runtime constructor for an object when the class declares one.
    fn construct_object(
        &mut self,
        object: RuntimeCellHandle,
        args: Vec<RuntimeCellHandle>,
    ) -> Result<(), EvalStatus>;

    /// Returns whether a runtime class table contains the requested class name.
    fn class_exists(&mut self, name: &str) -> Result<bool, EvalStatus>;

    /// Returns whether a runtime interface table contains the requested interface name.
    fn interface_exists(&mut self, name: &str) -> Result<bool, EvalStatus>;

    /// Returns whether a runtime trait table contains the requested trait name.
    fn trait_exists(&mut self, name: &str) -> Result<bool, EvalStatus>;

    /// Returns whether a runtime enum table contains the requested enum name.
    fn enum_exists(&mut self, name: &str) -> Result<bool, EvalStatus>;

    /// Tests whether a boxed object cell satisfies a class/interface relation.
    fn object_is_a(
        &mut self,
        object_or_class: RuntimeCellHandle,
        target_class: &str,
        exclude_self: bool,
    ) -> Result<bool, EvalStatus>;

    /// Returns the PHP-visible runtime class name for an object cell.
    fn object_class_name(
        &mut self,
        object: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns the PHP-visible parent class name for an object or class-name cell.
    fn parent_class_name(
        &mut self,
        object_or_class: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Returns the visible element count for an array-like runtime cell.
    fn array_len(&mut self, array: RuntimeCellHandle) -> Result<usize, EvalStatus>;

    /// Borrows the host's persistent next integer index; None reports an exhausted append.
    fn array_next_index(&mut self, array: RuntimeCellHandle) -> Result<Option<i64>, EvalStatus>;

    /// Copies exact append history into a freshly reconstructed associative array.
    fn array_copy_index_history(&mut self, source: RuntimeCellHandle, destination: RuntimeCellHandle) -> Result<(), EvalStatus>;

    /// Returns whether a runtime cell can be indexed like an array by eval writes.
    fn is_array_like(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus>;

    /// Returns whether a runtime cell holds PHP null.
    fn is_null(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus>;

    /// Returns the concrete boxed Mixed runtime tag after unwrapping nested Mixed cells.
    fn type_tag(&mut self, value: RuntimeCellHandle) -> Result<u64, EvalStatus>;

    /// Creates an invoker-only by-reference marker for a staged Mixed slot.
    fn invoker_ref_cell(
        &mut self,
        slot: *mut *mut crate::value::RuntimeCell,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Allocates a retainable native Mixed slot owning an existing persistent PHP reference.
    /// Embeddings without native managed cells keep the temporary staging representation.
    fn native_mixed_reference_cell(
        &mut self,
        _reference: RuntimeCellHandle,
        _pin: *mut c_void,
    ) -> Result<Option<u64>, EvalStatus> {
        Ok(None)
    }

    /// Consumes a native staging-cell lease, containing any destructor exception in the host ABI.
    fn release_native_mixed_reference_cell(
        &mut self, cell: u64, _pin: *mut c_void,
    ) -> Result<(), EvalStatus> {
        self.release_raw_heap_word(cell)
    }

    /// Retains one source lease in a six-word root associated with its native cell and staging pin.
    /// Native parameter acquisition makes the root invisible; staging retirement cancels association.
    /// Unsupported embeddings leave the original evaluation owner unchanged.
    fn pin_native_reference_argument_owner(
        &mut self, _reference: RuntimeCellHandle, _pin: *mut c_void, _cell: u64, _staging: *mut c_void,
    ) -> Result<bool, EvalStatus> {
        Ok(false)
    }

    /// Unlinks a root, returning no owner when native parameter entry already consumed it.
    fn take_native_reference_argument_owner(&mut self, _pin: *mut c_void) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Creates an invoker-only marker for raw storage whose source tag identifies its full layout.
    fn invoker_raw_ref_cell(
        &mut self,
        slot: *mut c_void,
        source_tag: u64,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Extracts the low raw payload word from a boxed Mixed cell.
    fn raw_value_word(&mut self, value: RuntimeCellHandle) -> Result<u64, EvalStatus>;

    /// Extracts the high raw payload word from a boxed Mixed cell.
    fn raw_value_high_word(&mut self, value: RuntimeCellHandle) -> Result<u64, EvalStatus>;

    /// Duplicates one raw string payload so a staged native by-ref slot owns it.
    fn retain_raw_string_words(&mut self, ptr: u64, len: u64) -> Result<(u64, u64), EvalStatus>;

    /// Boxes one raw string payload as a Mixed string cell.
    fn raw_string_value(&mut self, ptr: u64, len: u64) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Releases one raw string payload owned by a staged native by-ref slot.
    fn release_raw_string_words(&mut self, ptr: u64, len: u64) -> Result<(), EvalStatus>;

    /// Retains one raw heap payload word so a staged native by-ref slot owns it.
    fn retain_raw_heap_word(&mut self, word: u64) -> Result<u64, EvalStatus>;

    /// Boxes one one-word raw payload as a Mixed cell with the provided runtime tag.
    fn raw_word_value(
        &mut self,
        source_tag: u64,
        word: u64,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Boxes one raw heap payload word as a Mixed cell after inspecting its heap kind.
    fn raw_heap_word_value(&mut self, word: u64) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Releases one raw heap payload word owned by a staged native by-ref slot.
    fn release_raw_heap_word(&mut self, word: u64) -> Result<(), EvalStatus>;

    /// Returns the unboxed object payload pointer used for PHP object identity.
    fn object_identity(&mut self, object: RuntimeCellHandle) -> Result<u64, EvalStatus>;

    /// Returns the PHP OBJECT HANDLE — the small dense integer `spl_object_id()`
    /// reports and `var_dump()` prints as `object(C)#N`. This is deliberately not
    /// `object_identity`: that one is the storage address, which destructor
    /// bookkeeping keys on, while this one must match the AOT engine's pool.
    fn php_object_handle(&mut self, object: RuntimeCellHandle) -> Result<u64, EvalStatus>;

    /// Returns the object identity that would be freed by releasing this owned cell, if any.
    fn final_object_identity_for_release(
        &mut self,
        value: RuntimeCellHandle,
    ) -> Result<Option<u64>, EvalStatus>;

    /// Releases one owned runtime cell that is no longer held by the eval scope.
    fn release(&mut self, value: RuntimeCellHandle) -> Result<(), EvalStatus>;

    /// Collects native cycles after an explicit root removal.
    fn collect_cycles(&mut self) -> Result<(), EvalStatus> {
        self.gc_collect_cycles().map(|_| ())
    }

    /// Forces a cycle-collection pass and returns the number of reclaimed graph nodes.
    fn gc_collect_cycles(&mut self) -> Result<i64, EvalStatus>;

    /// Disables automatic cycle-collection safe points.
    fn gc_disable(&mut self) -> Result<(), EvalStatus>;

    /// Enables automatic cycle-collection safe points.
    fn gc_enable(&mut self) -> Result<(), EvalStatus>;

    /// Reports whether automatic cycle collection is enabled.
    fn gc_enabled(&mut self) -> Result<bool, EvalStatus>;

    /// Releases detachable allocator caches and returns the reclaimed byte count.
    fn gc_mem_caches(&mut self) -> Result<i64, EvalStatus>;

    /// Reads one integer GC status metric using the shared runtime selector ABI.
    fn gc_status_metric(&mut self, metric: u64) -> Result<i64, EvalStatus>;

    /// Reads one floating-point GC status metric through the shared scalar selector ABI.
    fn gc_status_time(&mut self, metric: u64) -> Result<f64, EvalStatus>;

    /// Retains one runtime cell so the eval caller receives an independent owner.
    fn retain(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Appends a borrowed Throwable at an existing chain's tail, preserving identity and avoiding cycles.
    /// Both arguments remain owned by the caller on success and failure.
    fn chain_throwables(&mut self, _current: RuntimeCellHandle, _previous: RuntimeCellHandle) -> Result<(), EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Reports whether the host stores PHP references independently of eval scope metadata.
    fn supports_persistent_references(&self) -> bool { false }

    /// Native publishers coordinate eval and native declarations from the same original RHS.
    fn coordinates_property_reference_candidates(&self) -> bool { false }

    /// Checks logical source retirement for runtimes whose live metadata cells remain inspectable.
    /// Native allocations are already protected by their allocation-lifetime token.
    fn reference_source_is_live(&self, _value: RuntimeCellHandle) -> bool { true }

    /// Reports whether a boxed value is a writable persistent PHP reference.
    fn is_reference(&mut self, _value: RuntimeCellHandle) -> Result<bool, EvalStatus> { Ok(false) }

    /// Reports whether a reference still has another physical owner before array COW.
    fn reference_is_shared(&mut self, _value: RuntimeCellHandle) -> Result<bool, EvalStatus> { Ok(false) }

    /// Pins the current value cell without copying it or retaining a mutable reference wrapper.
    /// Reference-aware hosts must override this with an owner of the dereferenced current cell.
    fn retain_value_cell(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        if self.is_reference(value)? { return Err(EvalStatus::UnsupportedConstruct); }
        self.retain(value)
    }

    /// Creates an owned reference containing an independent PHP value.
    fn reference_new(&mut self, _value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Replaces a reference value and transfers its previous owner.
    fn reference_replace(&mut self, _reference: RuntimeCellHandle, _value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Err(EvalStatus::UnsupportedConstruct)
    }

    /// Copies a PHP value independently from a persistent reference wrapper.
    fn copy_value(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> { self.retain(value) }

    /// Retains hidden object-owned edges for native GC; arena-backed adapters need no extra owners.
    fn retain_object_children(
        &mut self,
        _object: RuntimeCellHandle,
        _children: &[RuntimeCellHandle],
    ) -> Result<(), EvalStatus> {
        Ok(())
    }

    /// Emits or suppresses one PHP runtime warning through the target runtime.
    fn warning(&mut self, message: &str) -> Result<(), EvalStatus>;

    /// Emits one PHP warning reported at an explicit source line.
    ///
    /// Adapters that cannot carry a line fall back to the interpreter's current line.
    fn warning_at(&mut self, message: &str, line: usize) -> Result<(), EvalStatus> {
        let _ = line;
        self.warning(message)
    }

    /// Emits one unsuppressible PHP fatal diagnostic and stops eval execution.
    fn fatal(&mut self, message: &str) -> Result<(), EvalStatus> {
        self.warning(message)?;
        Err(EvalStatus::RuntimeFatal)
    }

    /// Publishes whether eval is invoking a signal handler so Fiber switches can be rejected.
    fn set_pcntl_dispatching(&mut self, active: bool) -> Result<(), EvalStatus> {
        crate::context::pcntl_runtime::set_fiber_dispatching(active);
        Ok(())
    }

    /// Retains an AOT-installed signal handler value for eval introspection when available.
    fn pcntl_aot_signal_handler(
        &mut self,
        _signal: i64,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        Ok(None)
    }

    /// Creates a runtime null cell.
    fn null(&mut self) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime bool cell.
    fn bool_value(&mut self, value: bool) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime int cell.
    fn int(&mut self, value: i64) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime resource cell with a zero-based native resource payload.
    fn resource(&mut self, value: i64) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime cell for an eval-owned incremental hash context.
    ///
    /// SEPARATE FROM `resource()` ON PURPOSE. PHP 8's `hash_init()` returns a
    /// `HashContext` OBJECT, which draws from the object-handle space and consumes
    /// nothing from the per-request RESOURCE counter that `get_resource_id()` and
    /// `var_dump()` report. Routing hash contexts through `resource()` made
    /// `eval('hash_init("md5"); $x = fopen(...);')` report an id one higher than PHP
    /// for `$x`, and shifted the host program's later `fopen()`s too, because eval and
    /// the compiled program share one id counter.
    ///
    /// The cell still carries runtime tag 9, because that is the shape
    /// `eval_resource_payload` reads the table key back out of; what changes is the
    /// resource KIND word, which becomes 5 = eval-owned inert handle: no PHP id is
    /// bound and no destructor runs. `value` is a key into `EvalStreamResources`, which
    /// owns the real `elephc_crypto` handle and frees it in its own `Drop` — this cell
    /// must never free anything.
    fn hash_context(&mut self, value: i64) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime cell for an eval-owned curl easy/multi/share handle.
    ///
    /// A DEFAULT METHOD, not a new generated-runtime wrapper: PHP 8's `CurlHandle` /
    /// `CurlMultiHandle` / `CurlShareHandle` are OBJECTS that consume nothing from the
    /// resource counter, exactly like `HashContext` above, and the box shape that fact
    /// requires — runtime tag 9, resource kind 5, no PHP id, no destructor — is already
    /// exactly what `hash_context()` produces. Reusing it here means curl needs no new
    /// entry in the generated `__elephc_eval_value_*` wrapper family
    /// (`elephc::codegen_support::runtime::eval_bridge`) at all. `value` is a key into
    /// `EvalStreamResources`'s curl tables (`crate::stream_resources::curl`, behind the
    /// `curl` Cargo feature), which own the real `elephc_curl_*` handle and free it in
    /// `EvalStreamResources`'s own `Drop`.
    fn curl_handle(&mut self, value: i64) -> Result<RuntimeCellHandle, EvalStatus> {
        self.hash_context(value)
    }

    /// Creates a runtime float cell.
    fn float(&mut self, value: f64) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a runtime string cell.
    fn string(&mut self, value: &str) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Creates a PHP literal with interned logical identity when the runtime models string origins.
    fn string_literal(&mut self, value: &str) -> Result<RuntimeCellHandle, EvalStatus> { self.string(value) }

    /// Creates an interned PHP literal from raw bytes without assuming valid UTF-8.
    fn string_literal_bytes(&mut self, value: &[u8]) -> Result<RuntimeCellHandle, EvalStatus> { self.string_bytes_value(value) }

    /// Creates a runtime byte-string cell from raw PHP string bytes.
    fn string_bytes_value(&mut self, value: &[u8]) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Casts one runtime cell to a boxed PHP integer cell.
    fn cast_int(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Casts one runtime cell to a boxed PHP float cell.
    fn cast_float(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Casts one runtime cell to a boxed PHP string cell.
    fn cast_string(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Casts one runtime cell to a boxed PHP boolean cell.
    fn cast_bool_raw(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Computes PHP `abs()` for one runtime cell while preserving integer/float result typing.
    fn abs(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Computes PHP `ceil()` for one runtime cell after PHP numeric conversion.
    fn ceil(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Computes PHP `floor()` for one runtime cell after PHP numeric conversion.
    fn floor(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Computes PHP `sqrt()` for one runtime cell after PHP numeric conversion.
    fn sqrt(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Reverses a string value using PHP `strrev()` byte-string semantics.
    fn strrev(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Divides two runtime cells using PHP `fdiv()` semantics.
    fn fdiv(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Computes the floating-point remainder using PHP `fmod()` semantics.
    fn fmod(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Adds two runtime cells using PHP addition semantics.
    fn add_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Subtracts two runtime cells using PHP numeric semantics.
    fn sub_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Multiplies two runtime cells using PHP numeric semantics.
    fn mul_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Divides two runtime cells using PHP numeric semantics.
    fn div_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Computes modulo for two runtime cells using PHP integer modulo semantics.
    fn modulo_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Raises one runtime cell to another using PHP exponentiation semantics.
    fn pow_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Rounds one runtime cell using PHP `round()` semantics and optional precision.
    fn round(
        &mut self,
        value: RuntimeCellHandle,
        precision: Option<RuntimeCellHandle>,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Applies an integer bitwise or shift operation to two runtime cells.
    fn bitwise(
        &mut self,
        op: EvalBinOp,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Applies integer bitwise NOT to one runtime cell.
    fn bit_not(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Concatenates two runtime cells using PHP string conversion semantics.
    fn concat(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Compares two runtime cells and returns a boxed PHP boolean cell.
    fn compare_raw(
        &mut self,
        op: EvalBinOp,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Compares two runtime cells and returns a boxed PHP spaceship integer.
    fn spaceship_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus>;

    /// Compares two normalized PHP array keys with native `SORT_REGULAR` semantics.
    fn regular_key_compare(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<i64, EvalStatus>;

    /// Emits one runtime cell to stdout using PHP echo semantics.
    fn echo(&mut self, value: RuntimeCellHandle) -> Result<(), EvalStatus>;

    /// Casts one runtime cell to a PHP string and copies its bytes for parsing.
    fn string_bytes(&mut self, value: RuntimeCellHandle) -> Result<Vec<u8>, EvalStatus>;

    /// Converts one runtime cell to PHP boolean truthiness.
    fn truthy_raw(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus>;

    /// Pushes a new output buffer with handler metadata; false when refused.
    /// `handler_id` is a magician ob-handler registry id (None = default handler),
    /// `name` the PHP-visible display name, `chunk_size`/`flags` PHP's ob_start
    /// parameters.
    fn ob_start_ex(
        &mut self,
        handler_id: Option<u64>,
        name: &str,
        chunk_size: i64,
        flags: i64,
    ) -> Result<bool, EvalStatus>;

    /// Pops the top output buffer and returns its raw bytes (handler applied and
    /// contents flushed to the parent sink when `flush`); None when refused.
    fn ob_get_end(&mut self, flush: bool) -> Result<Option<Vec<u8>>, EvalStatus>;

    /// Returns `(chunk_size, stored_flags, is_user_handler, started)` for the
    /// 0-based buffer index, if it exists.
    fn ob_slot_meta(&mut self, index: i64)
        -> Result<Option<(i64, i64, bool, bool)>, EvalStatus>;

    /// Returns a copy of one buffer's handler display name, if the slot exists.
    fn ob_slot_name(&mut self, index: i64) -> Result<Option<Vec<u8>>, EvalStatus>;

    /// Returns the current output-buffer nesting depth (0 = no buffering).
    fn ob_level(&mut self) -> Result<i64, EvalStatus>;

    /// Returns the top output buffer's byte count, or None when no buffer is active.
    fn ob_length(&mut self) -> Result<Option<i64>, EvalStatus>;

    /// Returns a copy of the top output buffer's bytes, or None when no buffer is active.
    fn ob_contents(&mut self) -> Result<Option<Vec<u8>>, EvalStatus>;

    /// Truncates the top output buffer in place; false when no buffer is active.
    fn ob_clean(&mut self) -> Result<bool, EvalStatus>;

    /// Flushes the top output buffer to the parent sink without popping it.
    fn ob_flush(&mut self) -> Result<bool, EvalStatus>;

    /// Pops the top output buffer, flushing it to the parent sink when `flush` is true.
    fn ob_end(&mut self, flush: bool) -> Result<bool, EvalStatus>;

    /// Returns `(buffer_used, buffer_size)` for the 0-based buffer index, if it exists.
    fn ob_stats(&mut self, index: i64) -> Result<Option<(i64, i64)>, EvalStatus>;

    /// Stores the (semantically inert) implicit-flush flag.
    fn ob_implicit_flush(&mut self, enable: bool) -> Result<(), EvalStatus>;

    /// Runs PHP `flush()`: freezes the response headers and, under `--web`, sends them.
    fn flush(&mut self) -> Result<(), EvalStatus>;
}

pub(crate) const EVAL_TAG_INT: u64 = 0;
pub(crate) const EVAL_TAG_STRING: u64 = 1;
pub(crate) const EVAL_TAG_FLOAT: u64 = 2;
pub(crate) const EVAL_TAG_BOOL: u64 = 3;
pub(super) const EVAL_TAG_ARRAY: u64 = 4;
pub(super) const EVAL_TAG_ASSOC: u64 = 5;
pub(super) const EVAL_TAG_OBJECT: u64 = 6;
pub(super) const EVAL_TAG_MIXED: u64 = 7;
pub(crate) const EVAL_TAG_NULL: u64 = 8;
pub(super) const EVAL_TAG_RESOURCE: u64 = 9;
pub(super) const EVAL_TAG_CALLABLE: u64 = 10;
pub(super) const EVAL_TAG_INVOKER_REF_CELL: u64 = 11;
/// Internal invoker source shape for a two-word nullable integer, never a PHP value tag.
pub(super) const EVAL_INVOKER_TAGGED_SCALAR_SOURCE: u64 = 12;

pub(super) const EVAL_REFLECTION_OWNER_CLASS: u64 = 0;
pub(super) const EVAL_REFLECTION_OWNER_METHOD: u64 = 1;
pub(super) const EVAL_REFLECTION_OWNER_PROPERTY: u64 = 2;
pub(super) const EVAL_REFLECTION_OWNER_CLASS_CONSTANT: u64 = 3;
pub(super) const EVAL_REFLECTION_OWNER_ENUM_UNIT_CASE: u64 = 4;
pub(super) const EVAL_REFLECTION_OWNER_ENUM_BACKED_CASE: u64 = 5;
pub(super) const EVAL_REFLECTION_OWNER_PARAMETER: u64 = 6;
pub(super) const EVAL_REFLECTION_OWNER_NAMED_TYPE: u64 = 7;
pub(super) const EVAL_REFLECTION_OWNER_UNION_TYPE: u64 = 8;
pub(super) const EVAL_REFLECTION_OWNER_INTERSECTION_TYPE: u64 = 9;
pub(super) const EVAL_REFLECTION_OWNER_FUNCTION: u64 = 10;
pub(super) const EVAL_REFLECTION_OWNER_ENUM: u64 = 11;
pub(super) const EVAL_REFLECTION_OWNER_OBJECT: u64 = 12;
