//! Purpose:
//! Owns the optional regex-provider ABI used by dynamic eval builtins.
//! Keeps libelephc_magician independent from PCRE2 until generated code
//! explicitly registers the managed native shim.
//!
//! Called from:
//! - Generated eval setup through `__elephc_eval_register_regex_provider()`.
//! - `crate::interpreter::builtins::regex` for opaque compile/execute/free calls.
//! - Eval builtin lookup when deciding whether `preg_*` names are available.
//!
//! Key details:
//! - Provider callbacks use the versioned managed PCRE2 shim ABI.
//! - Registration also hands over the compiled program's `_preg_last_error` slot, so
//!   eval and compiled code share one `preg_last_error()` state, as PHP has one.
//! - Test builds install an equivalent host-PCRE2 provider without changing
//!   production staticlib dependencies.

use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;

/// Compiles one null-terminated regex and returns an opaque provider handle.
pub(crate) type RegexCompileFn =
    unsafe extern "C" fn(*mut *mut c_void, *const c_char, u32, *mut u64) -> i32;
/// Executes one compiled regex and fills signed start/end offset pairs.
pub(crate) type RegexExecFn =
    unsafe extern "C" fn(*mut c_void, *const c_char, u64, *mut i64, u32) -> i32;
/// Releases one opaque regex handle.
pub(crate) type RegexFreeFn = unsafe extern "C" fn(*mut c_void);

/// Registered callback table for the managed regex implementation.
#[derive(Clone, Copy)]
pub(crate) struct RegexProvider {
    pub(crate) compile: RegexCompileFn,
    pub(crate) exec: RegexExecFn,
    pub(crate) free: RegexFreeFn,
}

/// Process-wide provider selected before the first dynamic eval executes.
static REGEX_PROVIDER: OnceLock<RegexProvider> = OnceLock::new();

/// The compiled program's `_preg_last_error` slot, or null before registration.
static PREG_LAST_ERROR_SLOT: AtomicPtr<i64> = AtomicPtr::new(std::ptr::null_mut());

/// Registers the managed PCRE2 shim callbacks used by dynamic eval regex builtins,
/// plus the compiled program's `preg_last_error()` slot (null keeps eval's own slot).
///
/// Registration is idempotent because generated code may initialize more than
/// one eval call site. Returns `1` once a provider is available.
#[no_mangle]
pub extern "C" fn __elephc_eval_register_regex_provider(
    compile: RegexCompileFn,
    exec: RegexExecFn,
    free: RegexFreeFn,
    last_error: *mut i64,
) -> i32 {
    let _ = REGEX_PROVIDER.set(RegexProvider {
        compile,
        exec,
        free,
    });
    if !last_error.is_null() {
        PREG_LAST_ERROR_SLOT.store(last_error, Ordering::Release);
    }
    i32::from(regex_provider().is_some())
}

/// Returns the compiled program's `_preg_last_error` slot once generated code registered it.
pub(crate) fn shared_preg_last_error_slot() -> Option<*mut i64> {
    let slot = PREG_LAST_ERROR_SLOT.load(Ordering::Acquire);
    (!slot.is_null()).then_some(slot)
}

/// Returns whether dynamic eval may expose its regex builtin family.
pub(crate) fn regex_provider_available() -> bool {
    regex_provider().is_some()
}

/// Overrides the test provider's match/depth limits, mirroring php-src's
/// `pcre.backtrack_limit` / `pcre.recursion_limit` INI settings for one test.
#[cfg(test)]
pub(crate) fn eval_test_set_pcre_limits(match_limit: u64, depth_limit: u64) {
    test_provider::set_pcre_limits(match_limit, depth_limit);
}

/// Restores the test provider's PCRE2 default limits (10,000,000 each).
#[cfg(test)]
pub(crate) fn eval_test_reset_pcre_limits() {
    test_provider::reset_pcre_limits();
}

/// Enables or disables JIT compilation in the test provider, mirroring php-src's
/// `pcre.jit` INI setting for one test.
#[cfg(test)]
pub(crate) fn eval_test_enable_jit(enabled: bool) {
    test_provider::enable_jit(enabled);
}

/// Returns the registered provider, or the host-backed unit-test provider.
pub(crate) fn regex_provider() -> Option<RegexProvider> {
    #[cfg(test)]
    {
        return Some(test_provider::provider());
    }
    #[cfg(not(test))]
    {
        REGEX_PROVIDER.get().copied()
    }
}

#[cfg(test)]
mod test_provider {
    //! Purpose:
    //! Adapts host PCRE2 into the same opaque ABI used by managed native builds.
    //!
    //! Called from:
    //! - `super::regex_provider()` in elephc-magician unit tests.
    //!
    //! Key details:
    //! - Native link arguments are test-only directives from `build.rs`.
    //! - REG_STARTEND preserves the caller-supplied first offset pair.

    use std::cell::Cell;
    use std::ffi::{c_char, c_int, c_void};

    use libc::size_t;

    thread_local! {
        /// PCRE2's default match (backtrack) limit; overridable per test thread.
        static MATCH_LIMIT: Cell<u64> = const { Cell::new(10_000_000) };
        /// PCRE2's default depth (recursion) limit; overridable per test thread.
        static DEPTH_LIMIT: Cell<u64> = const { Cell::new(10_000_000) };
    }

    pub(super) fn set_pcre_limits(match_limit: u64, depth_limit: u64) {
        MATCH_LIMIT.with(|cell| cell.set(match_limit));
        DEPTH_LIMIT.with(|cell| cell.set(depth_limit));
    }

    pub(super) fn reset_pcre_limits() {
        set_pcre_limits(10_000_000, 10_000_000);
    }

    thread_local! {
        /// Whether the test provider JIT-compiles patterns, like `pcre.jit=1`.
        static JIT_ENABLED: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn enable_jit(enabled: bool) {
        JIT_ENABLED.with(|cell| cell.set(enabled));
    }

    /// Frees a match context and JIT stack on every exit path of `exec`.
    struct MatchContextGuard {
        mctx: *mut c_void,
        jit_stack: *mut c_void,
    }

    impl Drop for MatchContextGuard {
        fn drop(&mut self) {
            if !self.mctx.is_null() {
                unsafe { pcre2_match_context_free_8(self.mctx) }
            }
            if !self.jit_stack.is_null() {
                unsafe { pcre2_jit_stack_free_8(self.jit_stack) }
            }
        }
    }

    use super::RegexProvider;

    const REG_BADPAT: i32 = 3;
    const REG_ESPACE: i32 = 12;
    const REG_STARTEND: u32 = 0x0080;
    const ELEPHC_PCRE2_GLOBAL_NEXT: u32 = 1 << 16;
    const PCRE2_NOTEMPTY_ATSTART: u32 = 0x00000008;
    // Shim statuses mirroring the managed shim's, so eval records PHP's PREG_*_ERROR codes:
    // PCRE2's NOMATCH, MATCHLIMIT, DEPTHLIMIT, BADUTFOFFSET, and UTF8_ERR1..=21.
    const SHIM_NOMATCH: i32 = 17;
    const SHIM_MATCH_LIMIT: i32 = 14;
    const SHIM_BAD_UTF8: i32 = 16;
    const SHIM_DEPTH_LIMIT: i32 = 0x103;
    const SHIM_BAD_UTF_OFFSET: i32 = 0x105;
    const SHIM_JIT_STACKLIMIT: i32 = 0x107;

    /// Maps a `pcre2_match_8` failure to the shim status the managed wrapper returns.
    fn shim_exec_status(result: i32) -> i32 {
        match result {
            -1 => SHIM_NOMATCH,
            -46 => SHIM_JIT_STACKLIMIT,
            -47 => SHIM_MATCH_LIMIT,
            -53 => SHIM_DEPTH_LIMIT,
            -36 => SHIM_BAD_UTF_OFFSET,
            -23..=-3 => SHIM_BAD_UTF8,
            _ => REG_BADPAT,
        }
    }

    /// PCRE2 POSIX `regex_t` layout for the supported host wrapper ABI.
    #[repr(C)]
    struct Pcre2Regex {
        re_pcre2_code: *mut c_void,
        re_match_data: *mut c_void,
        re_endp: *const c_char,
        re_nsub: size_t,
        re_erroffset: size_t,
        re_cflags: c_int,
    }

    /// Opaque test handle mirroring the managed shim's owned state.
    struct TestRegexHandle {
        regex: Pcre2Regex,
        slots: usize,
    }

    // PCRE2 compile options, mirroring the managed shim's flag mapping so the host
    // `pcre2posix` (which does not know the private ELEPHC_* bits) is never in the way.
    const PCRE2_CASELESS: u32 = 0x00000008;
    const PCRE2_DOLLAR_ENDONLY: u32 = 0x00000010;
    const PCRE2_DOTALL: u32 = 0x00000020;
    const PCRE2_DUPNAMES: u32 = 0x00000040;
    const PCRE2_EXTENDED: u32 = 0x00000080;
    const PCRE2_MULTILINE: u32 = 0x00000400;
    const PCRE2_ANCHORED: u32 = 0x80000000;
    const PCRE2_NO_AUTO_CAPTURE: u32 = 0x00002000;
    const PCRE2_UCP: u32 = 0x00020000;
    const PCRE2_EXTRA_CASELESS_RESTRICT: u32 = 0x00000080;
    const PCRE2_NEVER_BACKSLASH_C: u32 = 0x00100000;
    const PCRE2_INFO_ALLOPTIONS: u32 = 0;
    const PCRE2_INFO_HASBACKSLASHC: u32 = 23;
    const PCRE2_UNGREEDY: u32 = 0x00040000;
    const PCRE2_UTF: u32 = 0x00080000;
    const PCRE2_INFO_CAPTURECOUNT: u32 = 4;

    /// Returns the PCRE2 extra options for private flags, set through a compile context
    /// like the managed shim's `pcre2_set_compile_extra_options`.
    fn pcre2_extra_options(flags: u32) -> u32 {
        let mut extra = 0;
        if flags & 0x80000 != 0 { extra |= PCRE2_EXTRA_CASELESS_RESTRICT; }
        extra
    }

    /// Translates engine compile flags into PCRE2 options like the managed shim does.
    fn pcre2_options(flags: u32) -> u32 {
        let mut options = 0;
        if flags & 0x0001 != 0 { options |= PCRE2_CASELESS; }
        if flags & 0x0002 != 0 { options |= PCRE2_MULTILINE; }
        if flags & 0x0010 != 0 { options |= PCRE2_DOTALL; }
        if flags & 0x0040 != 0 { options |= PCRE2_UTF | PCRE2_NEVER_BACKSLASH_C; }
        if flags & 0x0400 != 0 { options |= PCRE2_UCP; }
        if flags & 0x0200 != 0 { options |= PCRE2_UNGREEDY; }
        if flags & 0x2000 != 0 { options |= PCRE2_EXTENDED; }
        if flags & 0x4000 != 0 { options |= PCRE2_ANCHORED; }
        if flags & 0x8000 != 0 { options |= PCRE2_DOLLAR_ENDONLY; }
        if flags & 0x20000 != 0 { options |= PCRE2_NO_AUTO_CAPTURE; }
        if flags & 0x40000 != 0 { options |= PCRE2_DUPNAMES; }
        options
    }

    unsafe extern "C" {
        /// Compiles through host PCRE2 directly, mapping the private ELEPHC_* flags itself.
        fn pcre2_compile_8(
            pattern: *const u8, length: usize, options: u32,
            errorcode: *mut c_int, erroroffset: *mut usize, ccontext: *mut c_void,
        ) -> *mut c_void;
        /// Releases one compiled code block.
        fn pcre2_code_free_8(code: *mut c_void);
        /// Creates match data sized for one compiled pattern's captures.
        fn pcre2_match_data_create_8(count: u32, ccontext: *mut c_void) -> *mut c_void;
        /// Releases match data.
        fn pcre2_match_data_free_8(data: *mut c_void);
        /// Reads one pattern info item (capture count).
        fn pcre2_pattern_info_8(code: *const c_void, what: u32, out: *mut c_void) -> c_int;
        /// Creates a compile context.
        fn pcre2_compile_context_create_8(gctx: *mut c_void) -> *mut c_void;
        /// Releases a compile context.
        fn pcre2_compile_context_free_8(cctx: *mut c_void);
        /// Sets extra compile options on a compile context.
        fn pcre2_set_compile_extra_options_8(cctx: *mut c_void, options: u32) -> c_int;
        /// Creates a match context.
        fn pcre2_match_context_create_8(gctx: *mut c_void) -> *mut c_void;
        /// Releases a match context.
        fn pcre2_match_context_free_8(mctx: *mut c_void);
        /// Sets the match (backtrack) limit on a match context.
        fn pcre2_set_match_limit_8(mctx: *mut c_void, limit: u32) -> c_int;
        /// Sets the depth (recursion) limit on a match context.
        fn pcre2_set_depth_limit_8(mctx: *mut c_void, limit: u32) -> c_int;
        /// JIT-compiles a code block (PCRE2_JIT_COMPLETE).
        fn pcre2_jit_compile_8(code: *mut c_void, options: u32) -> c_int;
        /// Creates a JIT stack of `start` to `max` bytes.
        fn pcre2_jit_stack_create_8(start: usize, max: usize, gctx: *mut c_void) -> *mut c_void;
        /// Releases a JIT stack.
        fn pcre2_jit_stack_free_8(stack: *mut c_void);
        /// Assigns a JIT stack to a match context (null callback = default).
        fn pcre2_jit_stack_assign_8(mctx: *mut c_void, cb: *mut c_void, data: *mut c_void);
        /// Executes against the original subject instead of the POSIX wrapper's sliced range.
        fn pcre2_match_8(
            code: *const c_void, subject: *const u8, length: usize, start: usize,
            options: u32, data: *mut c_void, context: *mut c_void,
        ) -> c_int;
        /// Returns native absolute capture pairs from the retained match data.
        fn pcre2_get_ovector_pointer_8(data: *mut c_void) -> *mut usize;
    }

    /// Returns the test-only provider callback table.
    pub(super) fn provider() -> RegexProvider {
        RegexProvider {
            compile,
            exec,
            free,
        }
    }

    /// Compiles one test regex into an opaque owned handle.
    unsafe extern "C" fn compile(
        handle_out: *mut *mut c_void,
        pattern: *const c_char,
        flags: u32,
        slot_count_out: *mut u64,
    ) -> i32 {
        if handle_out.is_null()
            || pattern.is_null()
            || slot_count_out.is_null()
            || flags > c_int::MAX as u32
        {
            return REG_BADPAT;
        }
        unsafe {
            *handle_out = std::ptr::null_mut();
            *slot_count_out = 0;
        }
        let mut regex = Pcre2Regex {
            re_pcre2_code: std::ptr::null_mut(),
            re_match_data: std::ptr::null_mut(),
            re_endp: std::ptr::null(),
            re_nsub: 0,
            re_erroffset: 0,
            re_cflags: 0,
        };
        let mut errorcode: c_int = 0;
        let mut erroroffset: usize = 0;
        let extra_options = pcre2_extra_options(flags);
        let cctx = if extra_options != 0 {
            let cctx = unsafe { pcre2_compile_context_create_8(std::ptr::null_mut()) };
            if cctx.is_null() {
                return REG_ESPACE;
            }
            unsafe { pcre2_set_compile_extra_options_8(cctx, extra_options) };
            cctx
        } else {
            std::ptr::null_mut()
        };
        let code = unsafe {
            pcre2_compile_8(
                pattern.cast(),
                usize::MAX, // PCRE2_ZERO_TERMINATED
                pcre2_options(flags),
                &mut errorcode,
                &mut erroroffset,
                cctx,
            )
        };
        if !cctx.is_null() {
            unsafe { pcre2_compile_context_free_8(cctx) };
        }
        // php-src rejects \C under UTF mode even when an in-pattern verb enabled it.
        if !code.is_null() {
            let mut has_backslash_c: u32 = 0;
            let mut all_options: u32 = 0;
            let reject = unsafe {
                pcre2_pattern_info_8(code, PCRE2_INFO_HASBACKSLASHC, &mut has_backslash_c as *mut u32 as *mut c_void) >= 0
                    && has_backslash_c != 0
                    && pcre2_pattern_info_8(code, PCRE2_INFO_ALLOPTIONS, &mut all_options as *mut u32 as *mut c_void) >= 0
                    && all_options & PCRE2_UTF != 0
            };
            if reject {
                unsafe { pcre2_code_free_8(code) };
                return REG_BADPAT;
            }
        }
        if code.is_null() {
            return REG_BADPAT;
        }
        if JIT_ENABLED.with(|cell| cell.get()) {
            // A JIT failure just leaves the interpreter path, like php-src without JIT.
            unsafe { pcre2_jit_compile_8(code, 1) };
        }
        let mut capture_count: u32 = 0;
        unsafe {
            pcre2_pattern_info_8(code, PCRE2_INFO_CAPTURECOUNT, &mut capture_count as *mut u32 as *mut c_void)
        };
        regex.re_pcre2_code = code;
        regex.re_match_data = unsafe {
            pcre2_match_data_create_8(capture_count.wrapping_add(1), std::ptr::null_mut())
        };
        if regex.re_match_data.is_null() {
            unsafe { pcre2_code_free_8(code) };
            return REG_ESPACE;
        }
        regex.re_nsub = usize::try_from(capture_count).unwrap_or(0);
        regex.re_cflags = flags as c_int;
        let Some(slots) = regex.re_nsub.checked_add(1) else {
            unsafe { pcre2_match_data_free_8(regex.re_match_data) };
            unsafe { pcre2_code_free_8(code) };
            return REG_ESPACE;
        };
        let Ok(slots_u64) = u64::try_from(slots) else {
            unsafe { pcre2_match_data_free_8(regex.re_match_data) };
            unsafe { pcre2_code_free_8(code) };
            return REG_ESPACE;
        };
        let handle = Box::new(TestRegexHandle { regex, slots });
        unsafe {
            *slot_count_out = slots_u64;
            *handle_out = Box::into_raw(handle).cast();
        }
        0
    }

    /// Executes one test regex with the managed shim's fixed offset-pair ABI.
    unsafe extern "C" fn exec(
        opaque_handle: *mut c_void,
        subject: *const c_char,
        requested_slots: u64,
        offset_pairs: *mut i64,
        flags: u32,
    ) -> i32 {
        if opaque_handle.is_null()
            || subject.is_null()
            || (requested_slots != 0 && offset_pairs.is_null())
            || flags > c_int::MAX as u32
        {
            return REG_BADPAT;
        }
        let Ok(requested_slots) = usize::try_from(requested_slots) else {
            return REG_ESPACE;
        };
        if requested_slots > usize::MAX / 2 {
            return REG_ESPACE;
        }
        let mut mctx = MatchContextGuard {
            mctx: unsafe { pcre2_match_context_create_8(std::ptr::null_mut()) },
            jit_stack: std::ptr::null_mut(),
        };
        if !mctx.mctx.is_null() {
            unsafe {
                pcre2_set_match_limit_8(mctx.mctx, MATCH_LIMIT.with(|cell| cell.get()) as u32);
                pcre2_set_depth_limit_8(mctx.mctx, DEPTH_LIMIT.with(|cell| cell.get()) as u32);
            }
        }
        // php-src assigns a 32 KiB-512 KiB JIT stack per request when pcre.jit is on.
        if JIT_ENABLED.with(|cell| cell.get()) && !mctx.mctx.is_null() {
            let stack = unsafe { pcre2_jit_stack_create_8(32 * 1024, 512 * 1024, std::ptr::null_mut()) };
            if !stack.is_null() {
                unsafe { pcre2_jit_stack_assign_8(mctx.mctx, std::ptr::null_mut(), stack) };
                mctx.jit_stack = stack;
            }
        }
        let handle = unsafe { &mut *opaque_handle.cast::<TestRegexHandle>() };
        let effective_slots = requested_slots.min(handle.slots);
        let input_range = if flags & REG_STARTEND != 0 && requested_slots > 0 {
            Some(unsafe { (*offset_pairs, *offset_pairs.add(1)) })
        } else {
            None
        };
        for index in 0..requested_slots.saturating_mul(2) {
            unsafe { *offset_pairs.add(index) = -1 };
        }
        if let Some((start, end)) = input_range {
            let (Ok(mut start), Ok(end)) = (usize::try_from(start), usize::try_from(end)) else {
                return REG_BADPAT;
            };
            if start > end { return REG_BADPAT; }
            let mut options = 0;
            if flags & ELEPHC_PCRE2_GLOBAL_NEXT != 0 {
                let vector = unsafe { pcre2_get_ovector_pointer_8(handle.regex.re_match_data) };
                let (previous_start, previous_end) = unsafe { (*vector, *vector.add(1)) };
                start = previous_end;
                if previous_start == previous_end {
                    if start >= end { return SHIM_NOMATCH; }
                    options = PCRE2_NOTEMPTY_ATSTART;
                }
            }
            let result = unsafe { pcre2_match_8(handle.regex.re_pcre2_code, subject.cast(), end,
                start, options, handle.regex.re_match_data, mctx.mctx) };
            if result < 0 { return shim_exec_status(result); }
            let vector = unsafe { pcre2_get_ovector_pointer_8(handle.regex.re_match_data) };
            let returned = if result == 0 { handle.slots } else { result as usize };
            for index in 0..returned.min(effective_slots) {
                unsafe {
                    let start = *vector.add(index * 2);
                    let end = *vector.add(index * 2 + 1);
                    *offset_pairs.add(index * 2) = if start == usize::MAX { -1 } else { start as i64 };
                    *offset_pairs.add(index * 2 + 1) = if end == usize::MAX { -1 } else { end as i64 };
                }
            }
            return 0;
        }
        // Without REG_STARTEND the whole NUL-terminated subject is the range; the engine
        // always passes REG_STARTEND, so this mirrors the managed shim's direct match.
        let end = unsafe { libc::strlen(subject) };
        let result = unsafe {
            pcre2_match_8(
                handle.regex.re_pcre2_code,
                subject.cast(),
                end,
                0,
                0,
                handle.regex.re_match_data,
                mctx.mctx,
            )
        };
        if result < 0 {
            return shim_exec_status(result);
        }
        let vector = unsafe { pcre2_get_ovector_pointer_8(handle.regex.re_match_data) };
        let returned = if result == 0 { handle.slots } else { result as usize };
        for index in 0..returned.min(effective_slots) {
            unsafe {
                let start = *vector.add(index * 2);
                let end = *vector.add(index * 2 + 1);
                *offset_pairs.add(index * 2) = if start == usize::MAX { -1 } else { start as i64 };
                *offset_pairs.add(index * 2 + 1) = if end == usize::MAX { -1 } else { end as i64 };
            }
        }
        0
    }

    /// Releases one test regex handle and its PCRE2 allocation.
    unsafe extern "C" fn free(opaque_handle: *mut c_void) {
        if opaque_handle.is_null() {
            return;
        }
        let handle = unsafe { Box::from_raw(opaque_handle.cast::<TestRegexHandle>()) };
        unsafe {
            pcre2_code_free_8(handle.regex.re_pcre2_code);
            pcre2_match_data_free_8(handle.regex.re_match_data);
        }
    }
}
