//! Purpose:
//! Defines fake construction, class queries, raw words, and raw string/heap
//! ownership trait methods.
//!
//! Called from:
//! - The single `RuntimeValueOps for FakeOps` implementation in `super`.
//!
//! Key details:
//! - Opaque fake handles preserve the staging and release behavior under test.

macro_rules! impl_fake_construction_raw_ops {
    () => {

    /// Retains the opaque value in a stable foreign root without changing fake PHP identity.
    fn pin_native_reference_argument_owner(
        &mut self, value: RuntimeCellHandle, pin: *mut std::ffi::c_void, cell: u64, staging: *mut std::ffi::c_void,
    ) -> Result<bool, EvalStatus> {
        if !self.native_argument_pins { return Ok(false); }
        let value = self.retain(value)?;
        unsafe { *pin.cast::<[u64; 6]>() = [0, 0, value.as_ptr() as u64, 0x105, cell, staging as u64]; }
        self.native_argument_pin_events.push((true, value));
        Ok(true)
    }

    /// Unlinks the fake root before ordinary eval cleanup consumes its transferred owner.
    fn take_native_reference_argument_owner(&mut self, pin: *mut std::ffi::c_void) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
        let words = unsafe { std::mem::replace(&mut *pin.cast::<[u64; 6]>(), [0; 6]) };
        if words[2] == 0 { return Ok(None); }
        let value = RuntimeCellHandle::from_raw(words[2] as *mut RuntimeCell);
        self.native_argument_pin_events.push((false, value));
        Ok(Some(value))
    }

    /// Creates one fake object for eval `new` unit tests.
    fn new_object(&mut self, _class_name: &str) -> Result<RuntimeCellHandle, EvalStatus> {
        self.runtime_new_object(_class_name)
    }
    /// Applies fake constructor side effects for eval `new` unit tests.
    fn construct_object(
        &mut self,
        object: RuntimeCellHandle,
        args: Vec<RuntimeCellHandle>,
    ) -> Result<(), EvalStatus> {
        self.runtime_construct_object(object, args)
    }
    /// Reports one fake AOT class for eval `class_exists` unit tests.
    fn class_exists(&mut self, name: &str) -> Result<bool, EvalStatus> {
        self.runtime_class_exists(name)
    }
    /// Reports one fake AOT interface for eval `interface_exists` unit tests.
    fn interface_exists(&mut self, name: &str) -> Result<bool, EvalStatus> {
        self.runtime_interface_exists(name)
    }
    /// Reports one fake AOT trait for eval `trait_exists` unit tests.
    fn trait_exists(&mut self, name: &str) -> Result<bool, EvalStatus> {
        self.runtime_trait_exists(name)
    }
    /// Reports one fake AOT enum for eval `enum_exists` unit tests.
    fn enum_exists(&mut self, name: &str) -> Result<bool, EvalStatus> {
        self.runtime_enum_exists(name)
    }
    /// Reports fake class relations for eval `is_a` and `is_subclass_of` unit tests.
    fn object_is_a(
        &mut self,
        object_or_class: RuntimeCellHandle,
        target_class: &str,
        exclude_self: bool,
    ) -> Result<bool, EvalStatus> {
        self.runtime_object_is_a(object_or_class, target_class, exclude_self)
    }
    /// Returns a fake PHP class name for object-tagged test values.
    fn object_class_name(
        &mut self,
        object: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.runtime_object_class_name(object)
    }
    /// Returns fake parent-class names for eval introspection unit tests.
    fn parent_class_name(
        &mut self,
        object_or_class: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.runtime_parent_class_name(object_or_class)
    }
    /// Returns the visible element count for fake array values.
    fn array_len(&mut self, array: RuntimeCellHandle) -> Result<usize, EvalStatus> {
        self.runtime_array_len(array)
    }
    /// Returns the fake internal pointer recorded for one array cell.
    fn array_cursor(&mut self, array: RuntimeCellHandle) -> Result<usize, EvalStatus> {
        let key = self.cursor_key(array);
        Ok(*self.array_cursors.get(&key).unwrap_or(&0))
    }
    /// Records the fake internal pointer of one array cell.
    fn set_array_cursor(&mut self, array: RuntimeCellHandle, ordinal: usize) -> Result<(), EvalStatus> {
        let key = self.cursor_key(array);
        self.array_cursors.insert(key, ordinal);
        Ok(())
    }
    /// Uses fake storage history for automatic keys instead of recreating interpreter key scans.
    fn array_next_index(&mut self, array: RuntimeCellHandle) -> Result<Option<i64>, EvalStatus> {
        self.runtime_array_next_index(array)
    }
    /// Preserves fake storage history after rebuilding an unset array.
    fn array_copy_index_history(&mut self, source: RuntimeCellHandle, destination: RuntimeCellHandle) -> Result<(), EvalStatus> {
        let mut source = source;
        while let Some(current) = self.references.get(&(source.as_ptr() as usize)) { source = *current; }
        let next = match self.get(source) {
            FakeValue::Array(elements) if !elements.is_empty() => elements.len() as i64,
            _ => *self.array_next_indices.get(&(source.as_ptr() as usize)).unwrap_or(&i64::MIN),
        };
        self.array_next_indices.insert(destination.as_ptr() as usize, next);
        Ok(())
    }
    /// Returns whether a fake runtime cell is an indexed or associative array.
    fn is_array_like(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        self.runtime_is_array_like(value)
    }
    /// Returns whether a fake runtime cell is null.
    fn is_null(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        self.runtime_is_null(value)
    }
    /// Returns the fake runtime tag corresponding to a test value.
    fn type_tag(&mut self, value: RuntimeCellHandle) -> Result<u64, EvalStatus> {
        self.runtime_type_tag(value)
    }
    /// Creates a fake invoker-only by-reference marker.
    fn invoker_ref_cell(
        &mut self,
        slot: *mut *mut crate::value::RuntimeCell,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.runtime_invoker_marker(slot as usize)
    }
    /// Creates a fake invoker-only raw by-reference marker.
    fn invoker_raw_ref_cell(
        &mut self,
        slot: *mut std::ffi::c_void,
        source_tag: u64,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let marker = self.runtime_invoker_marker(slot as usize)?;
        self.invoker_marker_source_tags.insert(marker.as_ptr() as usize, source_tag);
        Ok(marker)
    }
    /// Extracts one fake low payload word for raw by-reference staging.
    fn raw_value_word(&mut self, value: RuntimeCellHandle) -> Result<u64, EvalStatus> {
        Ok(match self.get(value) {
            FakeValue::Bool(value) => u64::from(value),
            FakeValue::Float(value) => value.to_bits(),
            FakeValue::Int(value) => value as u64,
            // A tag-9 cell stores eval's resource key verbatim, exactly as
            // `__elephc_eval_value_resource` boxes it. Falling through to the
            // catch-all zero here would make every stream lookup resolve resource 0.
            // The key is NOT the PHP resource id: it carries
            // `crate::stream_resources::EVAL_RESOURCE_PAYLOAD_BASE` and is only a
            // lookup key into `EvalStreamResources`. What a display path reports is
            // `FakeOps::fake_resource_id`, the fake mirror of the runtime registry.
            FakeValue::Resource(value) => value as u64,
            FakeValue::InvokerRefCell(slot) => slot as u64,
            FakeValue::String(_) | FakeValue::Bytes(_) => value.as_ptr() as u64,
            FakeValue::Array(_)
            | FakeValue::Assoc(_)
            | FakeValue::Object(_)
            | FakeValue::Iterator { .. } => value.as_ptr() as u64,
            _ => 0,
        })
    }
    /// Extracts one fake high payload word for raw by-reference staging.
    fn raw_value_high_word(&mut self, value: RuntimeCellHandle) -> Result<u64, EvalStatus> {
        Ok(match self.get(value) {
            FakeValue::String(value) => value.len() as u64,
            FakeValue::Bytes(value) => value.len() as u64,
            FakeValue::InvokerRefCell(_) => self.invoker_marker_source_tags
                .get(&(value.as_ptr() as usize)).copied().unwrap_or(EVAL_TAG_MIXED),
            _ => 0,
        })
    }
    /// Retains a fake raw string payload for native by-reference staging.
    fn retain_raw_string_words(&mut self, ptr: u64, len: u64) -> Result<(u64, u64), EvalStatus> {
        self.runtime_retain(RuntimeCellHandle::from_raw(ptr as *mut RuntimeCell))?;
        Ok((ptr, len))
    }
    /// Converts a fake raw string payload back to its stable fake handle.
    fn raw_string_value(&mut self, ptr: u64, _len: u64) -> Result<RuntimeCellHandle, EvalStatus> {
        Ok(RuntimeCellHandle::from_raw(ptr as *mut RuntimeCell))
    }
    /// Records release of a fake raw string payload owned by a staged slot.
    fn release_raw_string_words(&mut self, ptr: u64, _len: u64) -> Result<(), EvalStatus> {
        self.runtime_release(RuntimeCellHandle::from_raw(ptr as *mut RuntimeCell))
    }
    /// Retains a fake raw heap word for native by-reference staging.
    fn retain_raw_heap_word(&mut self, word: u64) -> Result<u64, EvalStatus> {
        self.runtime_retain(RuntimeCellHandle::from_raw(word as *mut RuntimeCell))?;
        Ok(word)
    }
    /// Boxes one fake one-word raw payload with the provided runtime tag.
    fn raw_word_value(
        &mut self,
        source_tag: u64,
        word: u64,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        match source_tag {
            EVAL_TAG_INT => self.runtime_int(word as i64),
            EVAL_TAG_FLOAT => self.runtime_float(f64::from_bits(word)),
            EVAL_TAG_BOOL => self.runtime_bool_value(word != 0),
            EVAL_TAG_RESOURCE => self.runtime_resource(word as i64),
            EVAL_TAG_ARRAY | EVAL_TAG_ASSOC | EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE => {
                Ok(RuntimeCellHandle::from_raw(word as *mut RuntimeCell))
            }
            _ => Err(EvalStatus::RuntimeFatal),
        }
    }
    /// Converts a fake raw heap word back to its stable fake handle.
    fn raw_heap_word_value(&mut self, word: u64) -> Result<RuntimeCellHandle, EvalStatus> {
        Ok(RuntimeCellHandle::from_raw(word as *mut RuntimeCell))
    }
    /// Records release of a fake raw heap word owned by a staged slot.
    fn release_raw_heap_word(&mut self, word: u64) -> Result<(), EvalStatus> {
        self.runtime_release(RuntimeCellHandle::from_raw(word as *mut RuntimeCell))
    }

    };
}

pub(super) use impl_fake_construction_raw_ops;
