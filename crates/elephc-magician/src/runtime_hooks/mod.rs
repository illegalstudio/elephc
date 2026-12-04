//! Purpose:
//! Bridges EvalIR value operations to elephc runtime values.
//! The module wires the stateless adapter type while focused submodules own
//! generated C-ABI symbols, trait operations, and opcode mappings.
//!
//! Called from:
//! - `crate::ffi::execute::__elephc_eval_execute()` in non-test builds.
//!
//! Key details:
//! - The wrapper symbols adapt to elephc's target-specific internal helper ABI.
//! - Unit tests do not link the generated runtime object, so real hooks compile
//!   only outside `cfg(test)`.

#[cfg(not(test))]
mod externs;
#[cfg(not(test))]
mod ops;
#[cfg(not(test))]
mod object_owners;
#[cfg(not(test))]
mod tags;
pub(crate) mod owner_frames;
#[cfg(not(test))]
pub(crate) mod release;

#[cfg(not(test))]
use crate::errors::EvalStatus;
#[cfg(not(test))]
use crate::abi::ElephcEvalContext;
#[cfg(not(test))]
use crate::value::{RuntimeCell, RuntimeCellHandle};
#[cfg(not(test))]
use externs::{
    __elephc_eval_install_closure_bind_hook, __elephc_eval_install_dynamic_object_clone_hook,
    __elephc_eval_install_dynamic_object_destructor_hook, __elephc_eval_install_highlight_scan_hook,
    __elephc_eval_value_array_new,
    __elephc_eval_value_array_set, __elephc_eval_value_int, __elephc_eval_value_object_from_raw,
};

/// Runtime hook adapter that produces and consumes boxed elephc Mixed cells.
#[cfg(not(test))]
pub struct ElephcRuntimeOps {
    context: *const ElephcEvalContext,
    native_class_scope: Option<String>,
}

#[cfg(not(test))]
impl ElephcRuntimeOps {
    /// Creates a runtime hook adapter without caller-sensitive eval context.
    pub const fn new() -> Self {
        Self {
            context: std::ptr::null(),
            native_class_scope: None,
        }
    }

    /// Creates a runtime hook adapter that can expose the active class scope to generated helpers.
    pub const fn with_context(context: *const ElephcEvalContext) -> Self {
        Self { context, native_class_scope: None }
    }

    /// Converts a runtime wrapper result into an interpreter handle.
    pub(crate) fn handle(ptr: *mut RuntimeCell) -> Result<RuntimeCellHandle, EvalStatus> {
        if ptr.is_null() {
            Err(EvalStatus::RuntimeFatal)
        } else {
            Ok(RuntimeCellHandle::from_raw(ptr))
        }
    }

    /// Boxes one borrowed raw object payload for eval `$this` dispatch.
    pub(crate) fn object_from_raw(
        object: *mut RuntimeCell,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_object_from_raw(object) })
    }

    /// Packs borrowed arguments, releasing temporary keys and unfinished arrays on failure.
    fn arg_array(&mut self, args: Vec<RuntimeCellHandle>) -> Result<RuntimeCellHandle, EvalStatus> {
        let arg_array = unsafe { __elephc_eval_value_array_new(args.len() as u64) };
        let arg_array = owner_frames::RuntimeOwnerSlot::new(Self::handle(arg_array)?);
        owner_frames::with_runtime_owners(&arg_array, || {
            let populated = (|| {
                for (index, value) in args.into_iter().enumerate() {
                    let index = i64::try_from(index).map_err(|_| EvalStatus::RuntimeFatal)?;
                    let key = owner_frames::RuntimeOwnerSlot::new(Self::handle(unsafe {
                        __elephc_eval_value_int(index)
                    })?);
                    owner_frames::with_runtime_owners(&key, || {
                        let inserted = Self::handle(unsafe {
                            __elephc_eval_value_array_set(
                                arg_array.borrowed().as_ptr(),
                                key.borrowed().as_ptr(),
                                value.as_ptr(),
                            )
                        });
                        let released = self.release_cells([key.take()]);
                        let inserted = inserted?;
                        released?;
                        arg_array.update_receiver(inserted);
                        Ok(())
                    })?;
                }
                Ok(())
            })();
            arg_array.finish(populated, |array| self.release_cells([array]))
        })
    }

    /// Returns the active eval class-scope bytes in the generated helper ABI shape.
    fn current_class_scope_abi(&self) -> (*const u8, u64) {
        if let Some(scope) = &self.native_class_scope {
            return (scope.as_ptr(), scope.len() as u64);
        }
        let Some(context) = (unsafe { self.context.as_ref() }) else {
            return (std::ptr::null(), 0);
        };
        let Some(class_scope) = context.current_class_scope() else {
            return (std::ptr::null(), 0);
        };
        (class_scope.as_ptr(), class_scope.len() as u64)
    }
}

/// Installs eval destruction, object-edge, and array-reference retirement callbacks.
#[cfg(not(test))]
pub(crate) unsafe fn install_dynamic_object_destructor_hook(callback: usize) {
    unsafe { __elephc_eval_install_dynamic_object_destructor_hook(callback); }
    install_eval_owner_hooks();
}

/// Publishes eval's shared owner visitor and the object and reference retirement adapters.
#[cfg(not(test))]
pub(crate) fn install_eval_owner_hooks() {
    unsafe {
        externs::__elephc_eval_install_object_owner_hooks(
            object_owners::object_gc_child as *const () as usize,
            object_owners::release_object_children as *const () as usize,
            crate::ffi::array_references::retire_array_reference_cell_callback as *const () as usize,
        );
    }
}

/// Installs the native final-owner hook for boxed eval stream resources.
#[cfg(not(test))]
pub(crate) fn install_resource_retire_hook(callback: usize) {
    unsafe { externs::__elephc_eval_install_resource_retire_hook_v1(callback) };
}

/// Installs the eval closure `$this` rebinding callback into the generated runtime.
///
/// # Safety
/// `callback` must be the address of a function with the `__elephc_eval_closure_bind_this` ABI.
#[cfg(not(test))]
pub(crate) unsafe fn install_closure_bind_hook(callback: usize) {
    unsafe {
        __elephc_eval_install_closure_bind_hook(callback);
    }
}

/// Charges `bytes` of an eval highlight scan against the program's `memory_limit`; over the
/// limit an ordinary program stops with PHP's memory fatal, and a host that returns refuses.
#[cfg(not(test))]
fn charge_highlight_scan(bytes: usize) -> Option<Box<dyn std::any::Any>> {
    elephc_memory_contract::Charge::new(bytes).map(|charge| Box::new(charge) as Box<dyn std::any::Any>)
}

/// Scans `len` bytes at `source` into the chopper's highlight snapshot, charged against the
/// program's `memory_limit` until the runtime releases it; a refused charge answers null and
/// writes its byte count through `refused`.
///
/// # Safety
/// A nonempty source must point to `len` readable bytes for the duration of the call, and a
/// non-null `refused` to one writable word.
#[cfg(not(test))]
unsafe extern "C" fn eval_highlight_scan(
    source: *const u8,
    len: usize,
    refused: *mut usize,
) -> *mut elephc_chopper::syntax::php_tokenizer::highlight::HighlightScan {
    unsafe {
        elephc_chopper::syntax::php_tokenizer::highlight::highlight_scan(source, len, charge_highlight_scan, refused)
    }
}

/// Installs the chopper's charged highlight scan and its release into the generated runtime,
/// which reads them for `highlight_*()` and `php_strip_whitespace()`: an eval host links no
/// tokenizer bridge for the direct calls to publish.
#[cfg(not(test))]
pub(crate) fn install_highlight_scan_hook() {
    use elephc_chopper::syntax::php_tokenizer::highlight::highlight_release;
    unsafe {
        __elephc_eval_install_highlight_scan_hook(
            eval_highlight_scan as *const () as usize,
            highlight_release as *const () as usize,
        );
    }
}

/// Installs the eval dynamic-object clone callback into the generated runtime.
///
/// # Safety
/// `callback` must be the address of a function with the
/// `__elephc_eval_dynamic_object_clone` ABI; the generated `clone` lowering calls
/// through it before its own shallow-clone adapter runs.
#[cfg(not(test))]
pub(crate) unsafe fn install_dynamic_object_clone_hook(callback: usize) {
    unsafe {
        __elephc_eval_install_dynamic_object_clone_hook(callback);
    }
}

/// Reports whether one natively built override entry still belongs to a live PHP reference set.
///
/// Magician's own array-element alias table only knows arrays eval itself built, so an override
/// array that generated code built is read here instead. Every input stays borrowed.
#[cfg(not(test))]
pub(crate) fn array_entry_is_shared_reference(
    array: RuntimeCellHandle,
    key: &str,
    value: Option<RuntimeCellHandle>,
) -> bool {
    if array.is_null() {
        return false;
    }
    let shared = unsafe {
        externs::__elephc_eval_array_entry_is_shared_reference(
            array.as_ptr(),
            key.as_ptr(),
            key.len() as u64,
            value.map_or(std::ptr::null_mut(), RuntimeCellHandle::as_ptr),
        )
    };
    shared != 0
}

/// Unit test builds do not link the generated runtime, so no native entry state can exist.
#[cfg(test)]
pub(crate) fn array_entry_is_shared_reference(
    _array: crate::value::RuntimeCellHandle,
    _key: &str,
    _value: Option<crate::value::RuntimeCellHandle>,
) -> bool {
    false
}

/// Installs the eval output-buffering handler callback into the generated runtime.
///
/// # Safety
/// `callback` accepts a writable `OutputHandlerCallV1` pointer and returns a status.
/// The runtime calls it on buffer flushes and consumes returned owners after Rust exits.
/// `release` accepts a registry id and boxed-Throwable output pointer and returns a status.
#[cfg(not(test))]
pub(crate) unsafe fn install_ob_handler_hook(callback: usize, release: usize) {
    unsafe {
        externs::install_ob_handler_hook_raw(callback, release);
    }
}
