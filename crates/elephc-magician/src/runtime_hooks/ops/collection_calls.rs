//! Purpose:
//! Defines the array, property, object-call, static-call, and native-result
//! methods of the generated-runtime `RuntimeValueOps` adapter.
//!
//! Called from:
//! - The single `RuntimeValueOps for ElephcRuntimeOps` implementation in `super`.
//!
//! Key details:
//! - Temporary argument arrays are released after bridge calls.

macro_rules! impl_collection_call_ops {
    () => {
    /// Creates a boxed Mixed indexed array through the generated runtime wrapper.
    fn array_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_array_new(capacity as u64) })
    }

    /// Creates a boxed Mixed indexed array whose payload uses direct string slots.
    fn string_array_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_string_array_new(capacity as u64) })
    }

    /// Appends one string to a boxed direct-string indexed array.
    fn string_array_push(
        &mut self,
        array: RuntimeCellHandle,
        value: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.string_array_push_bytes(array, value.as_bytes())
    }

    /// Appends raw bytes: the generated wrapper takes a pointer and a length, not UTF-8.
    fn string_array_push_bytes(
        &mut self,
        array: RuntimeCellHandle,
        value: &[u8],
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe {
            __elephc_eval_value_string_array_push(
                array.as_ptr(),
                value.as_ptr(),
                value.len() as u64,
            )
        })
    }

    /// Reads the RAW boxed slot of an indexed Mixed array and reports an invoker by-reference
    /// marker. The layout read here is the runtime's own: a 24-byte header whose first word is the
    /// length, element slots after it, and the element value type in bits 8..15 of the heap kind
    /// word just before the header. Anything that is not boxed-Mixed indexed storage, and any slot
    /// holding something other than a marker, answers `None`.
    fn array_invoker_marker_at(
        &mut self,
        array: RuntimeCellHandle,
        position: usize,
    ) -> Result<Option<(usize, u64)>, EvalStatus> {
        const BOXED_MIXED_VALUE_TYPE: u64 = 7;
        const ARRAY_HEADER_BYTES: usize = 24;
        const TAG_INDEXED_ARRAY: u64 = 4;
        const TAG_INVOKER_REF_CELL: u64 = 11;
        if self.type_tag(array)? != TAG_INDEXED_ARRAY {
            return Ok(None);
        }
        let base = self.raw_value_word(array)? as usize;
        if base == 0 {
            return Ok(None);
        }
        let kind = unsafe { *((base - 8) as *const u64) };
        if (kind >> 8) & 0x7f != BOXED_MIXED_VALUE_TYPE {
            return Ok(None);
        }
        let len = unsafe { *(base as *const u64) } as usize;
        if position >= len {
            return Ok(None);
        }
        let cell = unsafe { *((base + ARRAY_HEADER_BYTES + position * 8) as *const usize) };
        if cell == 0 {
            return Ok(None);
        }
        let cell = RuntimeCellHandle::from_raw(cell as *mut RuntimeCell);
        if self.type_tag(cell)? != TAG_INVOKER_REF_CELL {
            return Ok(None);
        }
        Ok(Some((
            self.raw_value_word(cell)? as usize,
            self.raw_value_high_word(cell)?,
        )))
    }

    /// Creates a boxed indexed array whose payload uses direct object slots.
    fn object_array_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_object_array_new(capacity as u64) })
    }

    /// Appends one boxed object to a boxed direct-object indexed array.
    fn object_array_push(
        &mut self,
        array: RuntimeCellHandle,
        object: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe {
            __elephc_eval_value_object_array_push(array.as_ptr(), object.as_ptr())
        })
    }

    /// Creates a boxed Mixed associative array through the generated runtime wrapper.
    fn assoc_new(&mut self, capacity: usize) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_assoc_new(capacity as u64) })
    }

    /// Reads one element from a boxed Mixed array through the generated runtime wrapper.
    fn array_get(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let value = Self::handle(unsafe { __elephc_eval_value_array_get(array.as_ptr(), index.as_ptr()) })?;
        if self.is_reference(value)? {
            let result = self.copy_value(value);
            self.release(value)?;
            result
        } else {
            Ok(value)
        }
    }

    /// Retains the stored boxed slot for argument binding without detaching its reference identity.
    fn array_get_preserving_references(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_array_get(array.as_ptr(), index.as_ptr()) })
    }

    /// Checks whether a boxed Mixed array contains a normalized PHP key.
    fn array_key_exists(
        &mut self,
        key: RuntimeCellHandle,
        array: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_array_key_exists(key.as_ptr(), array.as_ptr()) })
    }

    /// Returns one foreach-visible key from a boxed Mixed array by iteration position.
    fn array_iter_key(
        &mut self,
        array: RuntimeCellHandle,
        position: usize,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_array_iter_key(array.as_ptr(), position as u64) })
    }

    /// Copies an insertion-order element without conflating numeric string and integer keys.
    fn array_iter_value(&mut self, array: RuntimeCellHandle, position: usize) -> Result<RuntimeCellHandle, EvalStatus> {
        let value = Self::handle(unsafe { __elephc_eval_value_array_iter_value(array.as_ptr(), position as u64) })?;
        if self.is_reference(value)? {
            let result = self.copy_value(value);
            self.release(value)?;
            result
        } else {
            Ok(value)
        }
    }

    /// Detaches the array's boxed value while retaining its payload for ordinary COW writes.
    fn copy_array_value(
        &mut self,
        array: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let tag = self.type_tag(array)?;
        if !self.is_array_like(array)? {
            return Err(EvalStatus::RuntimeFatal);
        }
        let word = self.raw_value_word(array)?;
        self.raw_word_value(tag, word)
    }

    /// Writes one element to a boxed Mixed array through the generated runtime wrapper.
    fn array_set(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
        value: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe {
            __elephc_eval_value_array_set(array.as_ptr(), index.as_ptr(), value.as_ptr())
        })
    }

    /// Fetches attached internal SPL storage without allowing a public offsetGet fallback.
    fn spl_storage_fetch_for_write(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let mut output = std::ptr::null_mut();
        let status = unsafe {
            __elephc_eval_spl_storage_write_v1(
                0,
                array.as_ptr(),
                index.as_ptr(),
                (&mut output as *mut *mut RuntimeCell).cast(),
            )
        };
        if status == 1 {
            return Err(EvalStatus::UnsupportedConstruct);
        }
        self.handle_native_cleanup_status(status)?;
        Self::handle(output)
    }

    /// Mutates an attached child array through the same exception-contained native ABI.
    fn spl_storage_array_set(
        &mut self,
        array: RuntimeCellHandle,
        index: RuntimeCellHandle,
        value: RuntimeCellHandle,
    ) -> Result<(), EvalStatus> {
        let status = unsafe {
            __elephc_eval_spl_storage_write_v1(
                1,
                array.as_ptr(),
                index.as_ptr(),
                value.as_ptr(),
            )
        };
        self.handle_native_cleanup_status(status)
    }

    /// Reads a boxed Mixed object property through the generated user helper.
    fn property_get(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        Self::handle(unsafe {
            __elephc_eval_value_property_get(
                object.as_ptr(),
                property.as_ptr(),
                property.len() as u64,
                scope_ptr,
                scope_len,
            )
        })
    }

    /// Retains an eligible native property's persistent reference without copying its value.
    fn property_reference(
        &mut self, object: RuntimeCellHandle, property: &str, scope: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let reference = unsafe {
            __elephc_eval_value_property_reference(object.as_ptr(), property.as_ptr(),
                property.len() as u64, scope.as_ptr(), scope.len() as u64)
        };
        if reference.is_null() { Ok(None) } else { Self::handle(reference).map(Some) }
    }

    /// Checks an AOT instance property initialization marker through the generated helper.
    fn property_is_initialized(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<bool, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let state = unsafe {
            __elephc_eval_value_property_is_initialized(
                object.as_ptr(), property.as_ptr(), property.len() as u64, scope_ptr, scope_len,
            )
        };
        Ok(state == 1)
    }

    /// The helper answers 2 for a typed slot `unset()` emptied, 1 for a value, 0 otherwise.
    fn property_was_unset(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<bool, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let state = unsafe {
            __elephc_eval_value_property_is_initialized(
                object.as_ptr(), property.as_ptr(), property.len() as u64, scope_ptr, scope_len,
            )
        };
        Ok(state == 2)
    }

    /// Writes a boxed Mixed object property through the generated user helper.
    fn property_set(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
        value: RuntimeCellHandle,
    ) -> Result<(), EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let ok = unsafe {
            __elephc_eval_value_property_set(
                object.as_ptr(),
                property.as_ptr(),
                property.len() as u64,
                value.as_ptr(),
                scope_ptr,
                scope_len,
                self.context.cast(),
            )
        };
        if ok == 0 {
            Err(EvalStatus::RuntimeFatal)
        } else {
            Ok(())
        }
    }

    /// Writes a serialized key onto the declared property slot the compiled decoder would use.
    fn hydrate_declared_property(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
        value: RuntimeCellHandle,
    ) -> Result<(), EvalStatus> {
        unsafe {
            __elephc_eval_value_hydrate_property(
                object.as_ptr(),
                property.as_ptr(),
                property.len() as u64,
                value.as_ptr(),
            );
        }
        Ok(())
    }

    /// Shares eval magic-set recursion state with native property-write lowering.
    fn native_magic_set_guard_push(
        &mut self,
        object_identity: u64,
        property: &str,
        node: &mut [u64; 4],
    ) -> Result<bool, EvalStatus> {
        Ok(unsafe {
            __elephc_eval_magic_set_guard_push(
                object_identity,
                property.as_ptr(),
                property.len() as u64,
                node.as_mut_ptr(),
            ) != 0
        })
    }

    /// Unlinks the eval-owned node before its Rust stack storage leaves scope.
    fn native_magic_set_guard_pop(
        &mut self,
        node: &mut [u64; 4],
    ) -> Result<(), EvalStatus> {
        unsafe { __elephc_eval_magic_set_guard_pop(node.as_mut_ptr()); }
        Ok(())
    }

    /// Uninitializes a native typed slot without assigning a coerced PHP null value.
    fn unset_native_typed_property(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<bool, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let mut throwable = std::ptr::null_mut();
        let unset = unsafe {
            __elephc_eval_value_typed_property_unset(
                object.as_ptr(), property.as_ptr(), property.len() as u64, scope_ptr, scope_len,
                &mut throwable,
            )
        };
        if throwable.is_null() {
            return Ok(unset != 0);
        }
        let throwable = RuntimeCellHandle::from_raw(throwable);
        if let Err(status) = self.schedule_pending_throw(throwable) {
            self.release(throwable)?;
            return Err(status);
        }
        Err(EvalStatus::UncaughtThrowable)
    }

    /// Reads an AOT static property through the generated user helper.
    fn static_property_get(
        &mut self,
        class_name: &str,
        property: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let ptr = unsafe {
            __elephc_eval_value_static_property_get(
                class_name.as_ptr(),
                class_name.len() as u64,
                property.as_ptr(),
                property.len() as u64,
                scope_ptr,
                scope_len,
            )
        };
        if ptr.is_null() {
            Ok(None)
        } else {
            Ok(Some(RuntimeCellHandle::from_raw(ptr)))
        }
    }

    /// Retains an eligible native static reference through the scoped user helper.
    fn static_property_reference(
        &mut self,
        class_name: &str,
        property: &str,
        scope: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let ptr = unsafe {
            __elephc_eval_value_static_property_reference(
                class_name.as_ptr(),
                class_name.len() as u64,
                property.as_ptr(),
                property.len() as u64,
                scope.as_ptr(),
                scope.len() as u64,
            )
        };
        if ptr.is_null() {
            Ok(None)
        } else {
            Ok(Some(RuntimeCellHandle::from_raw(ptr)))
        }
    }

    /// Checks an AOT static property initialization marker through the generated helper.
    fn static_property_is_initialized(
        &mut self,
        class_name: &str,
        property: &str,
    ) -> Result<bool, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let initialized = unsafe {
            __elephc_eval_value_static_property_is_initialized(
                class_name.as_ptr(),
                class_name.len() as u64,
                property.as_ptr(),
                property.len() as u64,
                scope_ptr,
                scope_len,
            )
        };
        Ok(initialized != 0)
    }

    /// Writes an AOT static property through the generated user helper.
    fn static_property_set(
        &mut self,
        class_name: &str,
        property: &str,
        value: RuntimeCellHandle,
    ) -> Result<bool, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let ok = unsafe {
            __elephc_eval_value_static_property_set(
                class_name.as_ptr(),
                class_name.len() as u64,
                property.as_ptr(),
                property.len() as u64,
                value.as_ptr(),
                scope_ptr,
                scope_len,
            )
        };
        Ok(ok != 0)
    }

    /// Reads an AOT class-like constant through the generated user helper.
    fn class_constant_get(
        &mut self,
        class_name: &str,
        constant: &str,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let ptr = unsafe {
            __elephc_eval_value_class_constant_get(
                class_name.as_ptr(),
                class_name.len() as u64,
                constant.as_ptr(),
                constant.len() as u64,
                scope_ptr,
                scope_len,
            )
        };
        if ptr.is_null() {
            Ok(None)
        } else {
            Ok(Some(RuntimeCellHandle::from_raw(ptr)))
        }
    }

    /// Creates a shallow clone of a boxed Mixed stdClass/eval object through the generated wrapper.
    fn object_clone_shallow(
        &mut self,
        object: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_object_clone_shallow(object.as_ptr()) })
    }

    /// Returns the JSON-visible public property count for a boxed Mixed object.
    fn object_property_len(&mut self, object: RuntimeCellHandle) -> Result<usize, EvalStatus> {
        let len = unsafe { __elephc_eval_value_object_property_len(object.as_ptr()) };
        usize::try_from(len).map_err(|_| EvalStatus::RuntimeFatal)
    }

    /// Returns the compiled `(array)` cast of a boxed object the compiled program laid out.
    fn compiled_object_to_array(
        &mut self,
        object: RuntimeCellHandle,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let result = unsafe { __elephc_eval_value_object_to_array(object.as_ptr()) };
        if result.is_null() {
            return Ok(None);
        }
        Ok(Some(RuntimeCellHandle::from_raw(result)))
    }

    /// Returns one JSON-visible public property key for a boxed Mixed object.
    fn object_property_iter_key(
        &mut self,
        object: RuntimeCellHandle,
        position: usize,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe {
            __elephc_eval_value_object_property_iter_key(object.as_ptr(), position as u64)
        })
    }

    /// Probes the generated user class's dynamic-property hash without exposing declared slots.
    fn object_dynamic_property_exists(
        &mut self,
        object: RuntimeCellHandle,
        property: &str,
    ) -> Result<bool, EvalStatus> {
        Ok(unsafe {
            __elephc_eval_value_dynamic_property_exists(
                object.as_ptr(),
                property.as_ptr(),
                property.len() as u64,
            )
        } != 0)
    }

    /// Calls a boxed Mixed object method through the generated user helper.
    fn method_call(
        &mut self,
        object: RuntimeCellHandle,
        method: &str,
        args: Vec<RuntimeCellHandle>,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let arg_array = self.arg_array(args)?;
        crate::runtime_hooks::owner_frames::with_owned_runtime_cell(arg_array, |owner| {
            let result = unsafe {
                __elephc_eval_value_method_call(
                    object.as_ptr(),
                    method.as_ptr(),
                    method.len() as u64,
                    owner.borrowed().as_ptr(),
                    scope_ptr,
                    scope_len,
                    self.context.cast(),
                )
            };
            if crate::eval_trace::enabled() && !result.is_null() {
                let words = unsafe { std::slice::from_raw_parts(result.cast::<u64>(), 3) };
                eprintln!(
                    "[elephc-eval-trace] phase=native_method_bridge_raw method={method:?} result={result:p} arg_array={:p} result_words=[{:#x}, {:#x}, {:#x}]",
                    owner.borrowed().as_ptr(), words[0], words[1], words[2],
                );
            }
            self.finish_native_call_releasing(result, || owner.take())
        })
    }

    /// Calls a boxed Mixed object method and writes its generated result to caller-owned storage.
    fn method_call_out(
        &mut self,
        object: RuntimeCellHandle,
        method: &str,
        args: Vec<RuntimeCellHandle>,
        result_out: &mut RuntimeCellHandle,
    ) -> Result<(), EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let arg_array = self.arg_array(args)?;
        *result_out = crate::runtime_hooks::owner_frames::with_owned_runtime_cell(arg_array, |owner| {
            let result = unsafe {
                __elephc_eval_value_method_call(
                    object.as_ptr(),
                    method.as_ptr(),
                    method.len() as u64,
                    owner.borrowed().as_ptr(),
                    scope_ptr,
                    scope_len,
                    self.context.cast(),
                )
            };
            self.finish_native_call_releasing(result, || owner.take())
        })?;
        Ok(())
    }

    /// Calls an AOT static method through the generated user helper.
    fn static_method_call(
        &mut self,
        class_name: &str,
        method: &str,
        args: Vec<RuntimeCellHandle>,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let (scope_ptr, scope_len) = self.current_class_scope_abi();
        let arg_array = self.arg_array(args)?;
        crate::runtime_hooks::owner_frames::with_owned_runtime_cell(arg_array, |owner| {
            let result = unsafe {
                __elephc_eval_value_static_method_call(
                    class_name.as_ptr(),
                    class_name.len() as u64,
                    method.as_ptr(),
                    method.len() as u64,
                    owner.borrowed().as_ptr(),
                    scope_ptr,
                    scope_len,
                    self.context.cast(),
                )
            };
            self.finish_native_call_releasing(result, || owner.take())
        })
    }

    /// Converts a native free-function result into eval status, preserving pending throwables.
    fn native_call_result(
        &mut self,
        result: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.handle_native_call_result(result.as_ptr())
    }

    };
}

pub(super) use impl_collection_call_ops;
