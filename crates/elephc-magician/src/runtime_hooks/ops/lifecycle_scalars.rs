//! Purpose:
//! Defines object identity, retain/release, warning, scalar construction, and
//! scalar-cast methods for the generated runtime adapter.
//!
//! Called from:
//! - The single `RuntimeValueOps for ElephcRuntimeOps` implementation in `super`.
//!
//! Key details:
//! - Every runtime pointer is validated before it becomes a handle.

macro_rules! impl_lifecycle_scalar_ops {
    () => {

    /// Returns the unboxed object payload pointer for SPL object identity builtins.
    fn object_identity(&mut self, object: RuntimeCellHandle) -> Result<u64, EvalStatus> {
        let identity = unsafe { __elephc_eval_value_object_identity(object.as_ptr()) };
        if identity == 0 {
            Err(EvalStatus::RuntimeFatal)
        } else {
            Ok(identity)
        }
    }

    /// Returns the PHP object handle reported by `spl_object_id()`.
    fn php_object_handle(&mut self, object: RuntimeCellHandle) -> Result<u64, EvalStatus> {
        let handle = unsafe { __elephc_eval_value_object_handle(object.as_ptr()) };
        if handle == 0 {
            Err(EvalStatus::RuntimeFatal)
        } else {
            Ok(handle)
        }
    }

    /// Returns the object payload that the next release would destroy, when known.
    fn final_object_identity_for_release(
        &mut self,
        value: RuntimeCellHandle,
    ) -> Result<Option<u64>, EvalStatus> {
        let identity = unsafe { __elephc_eval_value_final_object_identity(value.as_ptr()) };
        Ok((identity != 0).then_some(identity))
    }

    /// Releases a Mixed owner and schedules any contained native destructor exception for eval.
    fn release(&mut self, value: RuntimeCellHandle) -> Result<(), EvalStatus> {
        self.release_cells([value])
    }

    /// Runs an automatic collection safe point after eval releases a scope root.
    fn collect_cycles(&mut self) -> Result<(), EvalStatus> {
        let status = unsafe { __elephc_eval_collect_cycles() };
        self.handle_native_cleanup_status(status)
    }

    /// Forces collection and schedules a bounded native Throwable for eval's catch machinery.
    fn gc_collect_cycles(&mut self) -> Result<i64, EvalStatus> {
        let mut throwable = elephc_memoir::runtime_owner_out::RuntimeOwnerInOut::default();
        let count = unsafe { __elephc_eval_gc_collect_cycles(throwable.as_mut_ptr()) };
        self.finish_native_throw_output(count, throwable)
    }

    /// Disables generated-runtime automatic collection safe points.
    fn gc_disable(&mut self) -> Result<(), EvalStatus> {
        unsafe {
            __elephc_eval_gc_disable();
        }
        Ok(())
    }

    /// Enables generated-runtime automatic collection safe points.
    fn gc_enable(&mut self) -> Result<(), EvalStatus> {
        unsafe {
            __elephc_eval_gc_enable();
        }
        Ok(())
    }

    /// Reads the generated-runtime automatic collection flag.
    fn gc_enabled(&mut self) -> Result<bool, EvalStatus> {
        Ok(unsafe { __elephc_eval_gc_enabled() } != 0)
    }

    /// Flushes generated-runtime allocator caches and returns reclaimed bytes.
    fn gc_mem_caches(&mut self) -> Result<i64, EvalStatus> {
        Ok(unsafe { __elephc_eval_gc_mem_caches() })
    }

    /// Reads one generated-runtime GC status metric.
    fn gc_status_metric(&mut self, metric: u64) -> Result<i64, EvalStatus> {
        Ok(unsafe { __elephc_eval_gc_status_metric(metric) })
    }

    /// Reads one generated-runtime GC timing metric from its scalar ABI bit pattern.
    fn gc_status_time(&mut self, metric: u64) -> Result<f64, EvalStatus> {
        let bits = unsafe { __elephc_eval_gc_status_metric(metric) } as u64;
        Ok(f64::from_bits(bits))
    }

    /// Retains one boxed Mixed cell through the generated runtime wrapper.
    fn retain(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Ok(RuntimeCellHandle::from_raw(unsafe {
            __elephc_eval_value_retain(value.as_ptr())
        }))
    }

    /// Attaches retained receiver cells to the native object's GC graph and final-release callback.
    fn retain_object_children(
        &mut self,
        object: RuntimeCellHandle,
        children: &[RuntimeCellHandle],
    ) -> Result<(), EvalStatus> {
        crate::runtime_hooks::object_owners::retain_object_children(self, object, children)
    }

    /// Uses the runtime's GC-traced persistent reference cells.
    fn supports_persistent_references(&self) -> bool { true }

    /// Checks the runtime wrapper marker before an assignment writes through it.
    fn is_reference(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        Ok(unsafe { __elephc_eval_value_is_reference(value.as_ptr()) } != 0)
    }

    /// Inspects the native wrapper's physical owners before COW separates an orphan reference.
    fn reference_is_shared(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        Ok(unsafe { __elephc_eval_value_reference_is_shared(value.as_ptr()) } != 0)
    }

    /// Allocates an independently owned reference wrapper around a copied PHP value.
    fn reference_new(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_reference_new(value.as_ptr()) })
    }

    /// Publishes a copied replacement and transfers the previous owner for cleanup.
    fn reference_replace(&mut self, reference: RuntimeCellHandle, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        let previous = unsafe { __elephc_eval_value_reference_replace(reference.as_ptr(), value.as_ptr()) };
        if previous.is_null() { self.null() } else { Self::handle(previous) }
    }

    /// Detaches a reference before returning an ordinary PHP value copy.
    fn copy_value(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_copy(value.as_ptr()) })
    }

    /// Emits one PHP warning through the generated runtime diagnostic helper.
    fn warning(&mut self, message: &str) -> Result<(), EvalStatus> {
        // Magician submits complete diagnostics, unlike native fragment producers. php's
        // display copy carries the level prefix, and the native producers add it themselves;
        // submitting a message without one gets it here so every eval warning renders exactly
        // like its native counterpart.
        let message = if [
            "Warning: ",
            "Notice: ",
            "Deprecated: ",
            "Strict Standards: ",
            "Fatal error: ",
        ]
        .iter()
        .any(|prefix| message.starts_with(prefix))
        {
            message.to_string()
        } else {
            format!("Warning: {message}")
        };
        let terminated;
        let message = if message.ends_with('\n') { message.as_str() } else {
            terminated = format!("{message}\n");
            &terminated
        };
        unsafe {
            __elephc_eval_warning(message.as_ptr(), message.len() as u64);
        }
        Ok(())
    }

    /// Emits one PHP warning reported at an explicit line inside the scanned source.
    fn warning_at(&mut self, message: &str, line: usize) -> Result<(), EvalStatus> {
        let terminated;
        let message = if message.ends_with('\n') { message } else {
            terminated = format!("{message}\n");
            &terminated
        };
        unsafe {
            __elephc_eval_warning_at(message.as_ptr(), message.len() as u64, line as u64);
        }
        Ok(())
    }

    /// Emits one unsuppressible PHP fatal through the generated runtime and terminates.
    fn fatal(&mut self, message: &str) -> Result<(), EvalStatus> {
        unsafe {
            __elephc_eval_fatal(message.as_ptr(), message.len() as u64);
        }
        Err(EvalStatus::RuntimeFatal)
    }

    /// Mirrors eval handler execution into the generated runtime Fiber-switch guard.
    fn set_pcntl_dispatching(&mut self, active: bool) -> Result<(), EvalStatus> {
        crate::context::pcntl_runtime::set_fiber_dispatching(active);
        unsafe {
            __elephc_eval_set_pcntl_dispatching(u64::from(active));
        }
        Ok(())
    }

    /// Creates a boxed null Mixed cell through the generated runtime wrapper.
    fn null(&mut self) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_null() })
    }

    /// Creates a boxed bool Mixed cell through the generated runtime wrapper.
    fn bool_value(&mut self, value: bool) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_bool(u64::from(value)) })
    }

    /// Creates a boxed int Mixed cell through the generated runtime wrapper.
    fn int(&mut self, value: i64) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_int(value) })
    }

    /// Creates a boxed resource Mixed cell through the generated runtime wrapper.
    fn resource(&mut self, value: i64) -> Result<RuntimeCellHandle, EvalStatus> {
        let resource = crate::runtime_hooks::owner_frames::RuntimeOwnerSlot::new(Self::handle(
            unsafe { __elephc_eval_value_resource(value) },
        )?);
        crate::runtime_hooks::owner_frames::with_runtime_owners(&resource, || {
            if let Some(context) = unsafe { self.context.as_ref() } {
                if context.stream_resources().has_resource_finalizer(value) {
                    crate::ffi::resource_retirement::register(resource.borrowed(), self.context, value);
                }
                let subtype = match context.stream_resources().resource_type(value) {
                    Some("stream-context") => {
                        Some(elephc_memoir::ResourceKind::STREAM_CONTEXT.abi_i64())
                    }
                    Some("stream filter") => {
                        Some(elephc_memoir::ResourceKind::STREAM_FILTER.abi_i64())
                    }
                    Some("Unknown") => Some(-1),
                    _ => None,
                };
                if let Some(subtype) = subtype {
                    unsafe { __elephc_eval_resource_state(resource.borrowed().as_ptr(), subtype); }
                }
            }
            Ok(resource.take())
        })
    }

    /// Creates a boxed inert hash-context Mixed cell through the generated runtime wrapper.
    ///
    /// The wrapper skips PHP resource id binding. For a crypto record the Memoir
    /// final-cell callback retires its handle from the owning eval context.
    fn hash_context(&mut self, value: i64) -> Result<RuntimeCellHandle, EvalStatus> {
        let tracked = unsafe { self.context.as_ref() }
            .is_some_and(|context| context.stream_resources().owns_inert_handle(value));
        if tracked {
            if let Some(cell) = crate::ffi::resource_retirement::inert_cell(value, self.context) {
                return self.retain(cell);
            }
        }
        let cell = Self::handle(unsafe { __elephc_eval_value_hash_context(value) })?;
        if tracked {
            crate::ffi::resource_retirement::register(cell, self.context, value);
        }
        Ok(cell)
    }

    /// Creates a boxed float Mixed cell through the generated runtime wrapper.
    fn float(&mut self, value: f64) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_float(value) })
    }

    /// Creates a boxed string Mixed cell through the generated runtime wrapper.
    fn string(&mut self, value: &str) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_string(value.as_ptr(), value.len() as u64) })
    }

    /// Boxes a PHP literal and registers its native payload as an interned logical origin.
    fn string_literal(&mut self, value: &str) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_string_literal(value.as_ptr(), value.len() as u64) })
    }

    /// Boxes arbitrary literal bytes with the same native interned origin as UTF-8 literals.
    fn string_literal_bytes(&mut self, value: &[u8]) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_string_literal(value.as_ptr(), value.len() as u64) })
    }

    /// Creates a boxed string Mixed cell from raw PHP bytes through the generated runtime wrapper.
    fn string_bytes_value(&mut self, value: &[u8]) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_string(value.as_ptr(), value.len() as u64) })
    }

    /// Casts a boxed Mixed cell to a boxed integer Mixed cell through the generated runtime wrapper.
    fn cast_int(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_cast_int(value.as_ptr()) })
    }

    /// Casts a boxed Mixed cell to a boxed float Mixed cell through the generated runtime wrapper.
    fn cast_float(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_cast_float(value.as_ptr()) })
    }

    /// Casts a boxed Mixed cell to a boxed string Mixed cell through the generated runtime wrapper.
    fn cast_string(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_cast_string(value.as_ptr()) })
    }

    /// Casts a boxed Mixed cell to a boxed boolean Mixed cell through the generated runtime wrapper.
    fn cast_bool_raw(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_cast_bool(value.as_ptr()) })
    }

    };
}

pub(super) use impl_lifecycle_scalar_ops;
