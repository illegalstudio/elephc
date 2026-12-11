//! Purpose:
//! Defines numeric, bitwise, comparison, concatenation, output, byte, and
//! truthiness operations for the generated runtime adapter.
//!
//! Called from:
//! - The single `RuntimeValueOps for ElephcRuntimeOps` implementation in `super`.
//!
//! Key details:
//! - Binary and comparison op tags continue to use the shared target mappings.

macro_rules! impl_numeric_string_ops {
    () => {

    /// Computes PHP `abs()` for a boxed Mixed cell through the generated runtime wrapper.
    fn abs(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_abs(value.as_ptr()) })
    }

    /// Computes PHP `ceil()` for a boxed Mixed cell through the generated runtime wrapper.
    fn ceil(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_ceil(value.as_ptr()) })
    }

    /// Computes PHP `floor()` for a boxed Mixed cell through the generated runtime wrapper.
    fn floor(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_floor(value.as_ptr()) })
    }

    /// Computes PHP `sqrt()` for a boxed Mixed cell through the generated runtime wrapper.
    fn sqrt(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_sqrt(value.as_ptr()) })
    }

    /// Computes PHP `strrev()` for a boxed Mixed cell through the generated runtime wrapper.
    fn strrev(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_strrev(value.as_ptr()) })
    }

    /// Computes PHP `fdiv()` for boxed Mixed cells through the generated runtime wrapper.
    fn fdiv(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_fdiv(left.as_ptr(), right.as_ptr()) })
    }

    /// Computes PHP `fmod()` for boxed Mixed cells through the generated runtime wrapper.
    fn fmod(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_fmod(left.as_ptr(), right.as_ptr()) })
    }

    /// Selects a checked kernel explicitly without changing ordinary PHP runtime hooks.
    fn checked_numeric(
        &mut self, op: elephc_semantics::numeric::CheckedNumericOp,
        left: RuntimeCellHandle, right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let mut result = core::ptr::null_mut();
        let status = unsafe { __elephc_eval_checked_numeric_v1(op as u64, left.as_ptr(), right.as_ptr(), &mut result) };
        if status == 1 { return Err(EvalStatus::UnsupportedConstruct); }
        self.handle_native_cleanup_status(status)?;
        Self::handle(result)
    }

    /// Uses the exact protected unary entry with an explicit per-operation contract.
    fn numeric_unary(
        &mut self, op: elephc_semantics::numeric_unary::NumericUnaryOp,
        policy: elephc_semantics::arithmetic_policy::ArithmeticPolicy, value: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let mut result = core::ptr::null_mut();
        let status = unsafe { __elephc_eval_numeric_unary_v1(op as u64, policy.requirements().bits(), value.as_ptr(), &mut result) };
        if status == 1 { return Err(EvalStatus::UnsupportedConstruct); }
        self.handle_native_cleanup_status(status)?;
        Self::handle(result)
    }

    /// Adds two boxed Mixed cells using elephc runtime numeric semantics.
    fn add_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_add(left.as_ptr(), right.as_ptr()) })
    }

    /// Subtracts two boxed Mixed cells using elephc runtime numeric semantics.
    fn sub_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_sub(left.as_ptr(), right.as_ptr()) })
    }

    /// Multiplies two boxed Mixed cells using elephc runtime numeric semantics.
    fn mul_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_mul(left.as_ptr(), right.as_ptr()) })
    }

    /// Divides two boxed Mixed cells using elephc runtime numeric semantics.
    fn div_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_div(left.as_ptr(), right.as_ptr()) })
    }

    /// Computes modulo for two boxed Mixed cells using elephc runtime integer semantics.
    fn modulo_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_mod(left.as_ptr(), right.as_ptr()) })
    }

    /// Raises two boxed Mixed cells using elephc runtime numeric exponentiation semantics.
    fn pow_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_pow(left.as_ptr(), right.as_ptr()) })
    }

    /// Rounds a boxed Mixed cell through the generated runtime wrapper.
    fn round(
        &mut self,
        value: RuntimeCellHandle,
        precision: Option<RuntimeCellHandle>,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let (precision, has_precision) = if let Some(precision) = precision {
            (precision.as_ptr(), 1)
        } else {
            (core::ptr::null_mut(), 0)
        };
        Self::handle(unsafe { __elephc_eval_value_round(value.as_ptr(), precision, has_precision) })
    }

    /// Applies an integer bitwise or shift operation through the generated runtime wrapper.
    fn bitwise(
        &mut self,
        op: EvalBinOp,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe {
            __elephc_eval_value_bitwise(left.as_ptr(), right.as_ptr(), bitwise_op_tag(op))
        })
    }

    /// Applies PHP bitwise NOT while routing native throws through eval's catch machinery.
    fn bit_not(&mut self, value: RuntimeCellHandle) -> Result<RuntimeCellHandle, EvalStatus> {
        let mut result = core::ptr::null_mut();
        let status = unsafe { __elephc_eval_value_bit_not_v1(value.as_ptr(), &mut result) };
        self.handle_native_cleanup_status(status)?;
        Self::handle(result)
    }

    /// Concatenates two boxed Mixed cells using elephc runtime string semantics.
    fn concat(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_concat(left.as_ptr(), right.as_ptr()) })
    }

    /// Compares two boxed Mixed cells through the generated runtime wrapper.
    fn compare_raw(
        &mut self,
        op: EvalBinOp,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe {
            __elephc_eval_value_compare(left.as_ptr(), right.as_ptr(), compare_op_tag(op))
        })
    }

    /// Computes a PHP numeric spaceship result through the generated runtime wrapper.
    fn spaceship_raw(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        Self::handle(unsafe { __elephc_eval_value_spaceship(left.as_ptr(), right.as_ptr()) })
    }

    /// Compares normalized array keys through the generated native key comparator.
    fn regular_key_compare(
        &mut self,
        left: RuntimeCellHandle,
        right: RuntimeCellHandle,
    ) -> Result<i64, EvalStatus> {
        Ok(unsafe { __elephc_eval_value_regular_key_compare(left.as_ptr(), right.as_ptr()) })
    }

    /// Emits one boxed Mixed cell to stdout through the generated runtime wrapper.
    fn echo(&mut self, value: RuntimeCellHandle) -> Result<(), EvalStatus> {
        self.protected_output(OutputAction::Echo, [value.as_ptr() as u64, 0, 0, 0, 0, 0])?;
        Ok(())
    }

    /// Casts one boxed Mixed cell to a PHP string and copies the bytes into Rust memory.
    fn string_bytes(&mut self, value: RuntimeCellHandle) -> Result<Vec<u8>, EvalStatus> {
        let mut ptr = std::ptr::null();
        let mut len = 0;
        let ok = unsafe { __elephc_eval_value_string_bytes(value.as_ptr(), &mut ptr, &mut len) };
        if ok == 0 || (len > 0 && ptr.is_null()) {
            return Err(EvalStatus::RuntimeFatal);
        }
        let len = usize::try_from(len).map_err(|_| EvalStatus::RuntimeFatal)?;
        let bytes = if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }
        };
        Ok(bytes.to_vec())
    }

    /// Converts one boxed Mixed cell to PHP truthiness through the generated runtime wrapper.
    fn truthy_raw(&mut self, value: RuntimeCellHandle) -> Result<bool, EvalStatus> {
        Ok(unsafe { __elephc_eval_value_truthy(value.as_ptr()) != 0 })
    }

    /// Pushes a new runtime output buffer through the generated ob bridge.
    fn ob_start_ex(
        &mut self,
        handler_id: Option<u64>,
        name: &str,
        chunk_size: i64,
        flags: i64,
    ) -> Result<bool, EvalStatus> {
        let (has_handler, id) = match handler_id {
            Some(id) => (1, i64::try_from(id).map_err(|_| EvalStatus::RuntimeFatal)?),
            None => (0, 0),
        };
        let request = self.protected_output(OutputAction::Start, [has_handler as u64,
            id as u64, chunk_size as u64, flags as u64, name.as_ptr() as u64, name.len() as u64])?;
        Ok(request.result != 0)
    }

    /// Pops the top runtime output buffer through the composite bridge helpers.
    fn ob_get_end(&mut self, flush: bool) -> Result<Option<Vec<u8>>, EvalStatus> {
        let request = self.protected_output(OutputAction::GetEnd, [u64::from(flush), 0, 0, 0, 0, 0])?;
        if request.result == 0 {
            return Ok(None);
        }
        let ptr = request.bytes;
        let len = request.length;
        if len > 0 && ptr.is_null() {
            return Err(EvalStatus::RuntimeFatal);
        }
        let len = usize::try_from(len).map_err(|_| EvalStatus::RuntimeFatal)?;
        let bytes = if len == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
        };
        unsafe { __elephc_eval_ob_release_string(ptr) };
        Ok(Some(bytes))
    }

    /// Reads one buffer's chunk/flags/user/started metadata through the ob bridge.
    fn ob_slot_meta(
        &mut self,
        index: i64,
    ) -> Result<Option<(i64, i64, bool, bool)>, EvalStatus> {
        let mut chunk = 0i64;
        let mut flags = 0i64;
        let mut user_started = 0i64;
        let ok =
            unsafe { __elephc_eval_ob_slot_meta(index, &mut chunk, &mut flags, &mut user_started) };
        Ok((ok != 0).then_some((chunk, flags, user_started & 1 != 0, user_started & 2 != 0)))
    }

    /// Copies one buffer's handler display name through the ob bridge.
    fn ob_slot_name(&mut self, index: i64) -> Result<Option<Vec<u8>>, EvalStatus> {
        let mut ptr = std::ptr::null();
        let mut len = 0i64;
        let ok = unsafe { __elephc_eval_ob_slot_name(index, &mut ptr, &mut len) };
        if ok == 0 {
            return Ok(None);
        }
        if len > 0 && ptr.is_null() {
            return Err(EvalStatus::RuntimeFatal);
        }
        let len = usize::try_from(len).map_err(|_| EvalStatus::RuntimeFatal)?;
        let bytes = if len == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec()
        };
        Ok(Some(bytes))
    }

    /// Reads the runtime output-buffer nesting depth through the generated ob bridge.
    fn ob_level(&mut self) -> Result<i64, EvalStatus> {
        Ok(unsafe { __elephc_eval_ob_level() })
    }

    /// Reads the top runtime output buffer's byte count (-1 bridge sentinel → None).
    fn ob_length(&mut self) -> Result<Option<i64>, EvalStatus> {
        let length = unsafe { __elephc_eval_ob_length() };
        Ok((length >= 0).then_some(length))
    }

    /// Copies the top runtime output buffer's bytes into Rust memory.
    fn ob_contents(&mut self) -> Result<Option<Vec<u8>>, EvalStatus> {
        let mut ptr = std::ptr::null();
        let mut len = 0i64;
        let ok = unsafe { __elephc_eval_ob_contents(&mut ptr, &mut len) };
        if ok == 0 {
            return Ok(None);
        }
        if len > 0 && ptr.is_null() {
            return Err(EvalStatus::RuntimeFatal);
        }
        let len = usize::try_from(len).map_err(|_| EvalStatus::RuntimeFatal)?;
        let bytes = if len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }
        };
        Ok(Some(bytes.to_vec()))
    }

    /// Truncates the top runtime output buffer through the generated ob bridge.
    fn ob_clean(&mut self) -> Result<bool, EvalStatus> {
        Ok(self.protected_output(OutputAction::Clean, [0; 6])?.result != 0)
    }

    /// Flushes the top runtime output buffer to its parent sink through the ob bridge.
    fn ob_flush(&mut self) -> Result<bool, EvalStatus> {
        Ok(self.protected_output(OutputAction::Flush, [0; 6])?.result != 0)
    }

    /// Pops (and optionally flushes) the top runtime output buffer through the ob bridge.
    fn ob_end(&mut self, flush: bool) -> Result<bool, EvalStatus> {
        Ok(self.protected_output(OutputAction::End, [u64::from(flush), 0, 0, 0, 0, 0])?.result != 0)
    }

    /// Reads one buffer's `(used, size)` stats through the generated ob bridge.
    fn ob_stats(&mut self, index: i64) -> Result<Option<(i64, i64)>, EvalStatus> {
        let mut used = 0i64;
        let mut size = 0i64;
        let ok = unsafe { __elephc_eval_ob_stats(index, &mut used, &mut size) };
        Ok((ok != 0).then_some((used, size)))
    }

    /// Stores the (inert) implicit-flush flag through the generated ob bridge.
    fn ob_implicit_flush(&mut self, enable: bool) -> Result<(), EvalStatus> {
        unsafe { __elephc_eval_ob_implicit_flush(i64::from(enable)) };
        Ok(())
    }

    /// Runs the compiled runtime's `flush()` through the generated bridge.
    fn flush(&mut self) -> Result<(), EvalStatus> {
        unsafe { __elephc_eval_flush() };
        Ok(())
    }

    };
}

pub(super) use impl_numeric_string_ops;
