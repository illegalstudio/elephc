//! Purpose:
//! Exports eval context handle allocation and context metadata setters.
//! These functions manage process-level eval state and call-site/global/class
//! scope metadata used while executing fragments.
//!
//! Called from:
//! - Generated EIR backend assembly through `__elephc_eval_context_*` symbols.
//!
//! Key details:
//! - Context handles are opaque across the ABI.
//! - Call-site metadata is UTF-8 and is validated before storing.

use super::util::abi_name_to_string;
use crate::abi::{ElephcEvalContext, ElephcEvalScope, ABI_VERSION};
use crate::context::native_frame_called_class_override_bytes;
use crate::errors::EvalStatus;
use crate::value::RuntimeCellHandle;
use elephc_memoir::runtime_opaque_owner;
#[cfg(not(test))]
use crate::ffi::dynamic_destructors::install_dynamic_object_destructor_hook;
#[cfg(not(test))]
use crate::ffi::ob_handlers::install_ob_handler_hook;
use std::ptr;

/// Returns the ABI version expected by generated elephc eval call sites.
#[no_mangle]
pub extern "C" fn __elephc_eval_abi_version() -> u32 {
    ABI_VERSION
}

/// Allocates a process-level eval context handle for generated code.
#[no_mangle]
pub extern "C" fn __elephc_eval_context_new() -> *mut ElephcEvalContext {
    publish_eval_context(allocate_eval_context())
}

/// Publishes a stable ABI handle in the live request registry after context initialization.
pub(super) fn publish_eval_context(
    context: runtime_opaque_owner::OpaqueOwner<ElephcEvalContext>,
) -> *mut ElephcEvalContext {
    let context = runtime_opaque_owner::publish(context);
    crate::context::register_live_native_context(context);
    context
}

/// Allocates an owned context so initialization can finish before publishing its ABI handle.
pub(super) fn allocate_eval_context() -> runtime_opaque_owner::OpaqueOwner<ElephcEvalContext> {
    #[cfg(not(test))]
    install_dynamic_object_destructor_hook();
    #[cfg(not(test))]
    install_ob_handler_hook();
    runtime_opaque_owner::allocate(ElephcEvalContext::new())
}

/// Retains one heap eval context for a process-wide callback owner.
///
/// # Safety
/// `ctx` must be a live pointer returned by `__elephc_eval_context_new`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_retain(ctx: *mut ElephcEvalContext) -> i32 {
    let Some(context) = (unsafe { ctx.as_mut() }) else {
        return EvalStatus::RuntimeFatal.code();
    };
    match context.retain_abi_owner() {
        Ok(()) => EvalStatus::Ok.code(),
        Err(status) => status.code(),
    }
}

/// Marks this program's eval bridge as strict-PHP: extension builtins
/// (`ptr_*`, `buffer_*`, `class_attribute_*`) disappear from eval dispatch and
/// introspection, matching the PHP interpreter where those names do not exist.
///
/// Generated code emits this call while initializing the eval context, only in
/// binaries compiled with `elephc build --strict-php`. The flag is thread-local and
/// elephc programs run every eval on the initializing thread, so one call
/// covers the program lifetime.
#[no_mangle]
pub extern "C" fn __elephc_eval_set_strict_php(enabled: u8) {
    crate::strict_php_mode::set_strict_php_mode(enabled != 0);
}

/// Selects the PHP language profile eval reports, so that a binary compiled
/// `--php-version 8.2` answers `8.2.0` from inside `eval()` exactly as it does
/// natively.
///
/// Generated code emits this call before every runtime eval dispatch. Ids outside
/// the profiles elephc supports leave the active one untouched, which keeps every
/// consumer that links this archive without elephc's codegen — the test harnesses
/// in this crate included — on the default profile.
#[no_mangle]
pub extern "C" fn __elephc_eval_set_php_version_id(version_id: u32) {
    crate::eval_php_profile::set_eval_php_version_id(version_id);
}

/// Installs this binary's OPcache configuration, which governs the runtime script
/// cache for dynamically included files.
///
/// Generated code emits this call while initializing the eval context, carrying the
/// `--ini`-effective directive values the compiler resolved — the runtime cannot
/// derive them, because `--ini` is a compile-time flag with no runtime counterpart.
/// `enabled` is the master gate and mirrors `opcache_cache_enabled`, so a default CLI
/// binary (where `opcache.enable_cli` is off) installs a disabled cache and every
/// include keeps re-reading and re-parsing its file exactly as before.
///
/// The bridge defaults to DISABLED, so any consumer linking this archive without
/// elephc's codegen observes the pre-cache behaviour unchanged.
#[no_mangle]
pub extern "C" fn __elephc_eval_configure_opcache(
    enabled: u8,
    validate_timestamps: u8,
    revalidate_freq: u64,
    max_file_size: u64,
    memory_consumption: u64,
    max_accelerated_files: u64,
) {
    crate::script_cache::set_config(crate::script_cache::ScriptCacheConfig {
        enabled: enabled != 0,
        validate_timestamps: validate_timestamps != 0,
        revalidate_freq,
        max_file_size,
        memory_consumption: usize::try_from(memory_consumption).unwrap_or(usize::MAX),
        max_accelerated_files: usize::try_from(max_accelerated_files).unwrap_or(usize::MAX),
        // `opcache.file_update_protection` does not travel on this call — its argument
        // budget is full — so it keeps php-src's default until
        // `__elephc_eval_opcache_swap_directive` installs the compiled value, which
        // generated code emits immediately after this. A consumer linking this archive
        // without elephc's codegen therefore observes php-src's default rather than 0.
        ..crate::script_cache::ScriptCacheConfig::disabled()
    });
    // AFTER `set_config`, which clears it. The configure call IS the request boundary —
    // once in the CLI prologue, once per request under `--web` — so stamping here gives the
    // cache php-src's fixed `ZCG(request_time)` instead of a clock that moves under a long
    // request.
    crate::script_cache::stamp_request_time_now();
}

/// Installs the accelerator diagnostic channel and applies php-src's startup validation
/// of `opcache.file_cache` / `opcache.file_cache_read_only`.
///
/// This is a SECOND bridge call rather than four more parameters on the one above, and
/// that is an ABI constraint, not a style choice: `__elephc_eval_configure_opcache`
/// already spends all six integer argument registers the x86_64 SysV ABI provides, so a
/// seventh would have to be passed on the stack — which the emitter's
/// `int_arg_reg_name` cannot express. Splitting also leaves the existing, working call
/// byte-identical.
///
/// ORDER IS LOAD-BEARING: generated code emits this AFTER
/// `__elephc_eval_configure_opcache`, because the validation is gated on the cache being
/// enabled and reads that flag from the configuration the first call installed. The log
/// configuration is installed before the validation runs so that a fatal is written to
/// `opcache.error_log` when one is configured.
///
/// A fatal here TERMINATES THE PROCESS with status 254, exactly as reference PHP's
/// startup does — see `crate::script_cache::file_cache`.
///
/// # Safety
/// `file_cache_ptr` must be readable for `file_cache_len` bytes when `file_cache_len > 0`,
/// and `error_log_ptr` for `error_log_len` bytes when `error_log_len > 0`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_configure_opcache_file_cache(
    file_cache_ptr: *const u8,
    file_cache_len: u64,
    file_cache_read_only: u8,
    log_verbosity_level: i64,
    error_log_ptr: *const u8,
    error_log_len: u64,
) {
    // SAFETY: the caller guarantees each pointer is readable for its paired length.
    let file_cache = unsafe { borrow_configured_string(file_cache_ptr, file_cache_len) };
    // SAFETY: as above.
    let error_log = unsafe { borrow_configured_string(error_log_ptr, error_log_len) };
    crate::script_cache::set_accel_log_config(crate::script_cache::AccelLogConfig {
        verbosity: i32::try_from(log_verbosity_level).unwrap_or(i32::MAX),
        error_log,
    });
    let file_cache = crate::script_cache::FileCacheConfig {
        path: file_cache,
        read_only: file_cache_read_only != 0,
    };
    crate::script_cache::validate_file_cache_directives_at_startup(
        &file_cache,
        crate::script_cache::config().enabled,
    );
    // Kept after the validation, never before: only a directory php-src would have
    // accepted may go on to be read from or written to.
    crate::script_cache::set_file_cache_config(file_cache);
}

/// Loads `opcache.blacklist_filename`, the list of paths that RUN but are never cached.
///
/// Emitted at eval-context setup, which is elephc's analogue of php-src's `MINIT`: the
/// directive is `PHP_INI_SYSTEM`, so reference PHP reads the files once at startup and
/// never re-reads them. A separate symbol rather than another argument on the two
/// `configure` calls above, because both already spend all six integer argument registers
/// x86_64 provides.
///
/// ORDER MATTERS: generated code emits this AFTER
/// `__elephc_eval_configure_opcache_file_cache`, because a value matching no file logs
/// through the accelerator channel that call installs — without it the warning would be
/// written at the wrong verbosity and to the wrong place.
///
/// An empty value is "unset" and loads nothing.
///
/// # Safety
/// `value_ptr` must be readable for `value_len` bytes when `value_len > 0`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_opcache_load_blacklist(
    value_ptr: *const u8,
    value_len: u64,
) {
    // SAFETY: the caller guarantees the pointer is readable for the paired length.
    let value = unsafe { borrow_configured_string(value_ptr, value_len) };
    crate::script_cache::load_blacklist(&value);
}

/// Installs one runtime-cache directive by id, returning the value it replaced.
///
/// Two callers, one symbol, told apart by `as_override`. Generated code emits it with `0`
/// at eval-context setup to carry the COMPILED settings that did not fit the two configure
/// calls above — both of which already spend all six integer argument registers x86_64
/// provides — and `ini_set()` emits it with `1` at run time for the three directives
/// php-src registers as `PHP_INI_ALL`.
///
/// THE FLAG IS NOT COSMETIC. The compiled install runs when the eval context is first
/// built, which is the program's FIRST eval — after any `ini_set()` that precedes it. An
/// override is therefore kept in its own table and applied on read, so the later install
/// cannot clobber the earlier `ini_set()`. The runtime cache reads all three on every
/// lookup, so either write applies to the next include.
///
/// Returning the PREVIOUS value is what lets `ini_set()` answer with it, as PHP requires.
/// An unknown id writes nothing and answers `u64::MAX`.
///
/// See `crate::script_cache::config::swap_directive` for the id contract.
#[no_mangle]
pub extern "C" fn __elephc_eval_opcache_swap_directive(
    id: u64,
    value: u64,
    as_override: u8,
) -> u64 {
    crate::script_cache::swap_directive(id, value, as_override != 0)
}

/// Schedules a restart of the runtime script cache, as `opcache_reset()` does.
///
/// Answers `1` for the call that scheduled it and `0` for any later one in the same
/// request, matching php-src, whose `zend_accel_schedule_restart` clears the flag
/// `opcache_reset()`'s own guard tests.
///
/// SCHEDULES ONLY — the restart itself runs at the next request boundary, through
/// [`__elephc_eval_opcache_apply_restart`]. Generated code emits this from the natively
/// compiled `opcache_reset()`, which without it moved only the reported latch and left the
/// dynamic tier untouched.
#[no_mangle]
pub extern "C" fn __elephc_eval_opcache_schedule_restart() -> u64 {
    u64::from(crate::script_cache::schedule_restart())
}

/// Opens a `--web` request on the cache: drops last request's `ini_set()` overrides, then
/// performs a restart `opcache_reset()` scheduled in an earlier request, if any.
///
/// THE REQUEST BOUNDARY php-src restarts at. Generated code emits this at the top of the
/// `--web` handler, beside the other per-request resets, so the flush lands where reference
/// PHP's does: at the START of the request after the one that called `opcache_reset()`,
/// never inside it.
///
/// The override drop belongs here for the same reason and not merely for convenience: this is
/// the one symbol that runs once per request before any of the program's own code. An
/// `ini_set('opcache.validate_timestamps', '0')` in request 1 used to outlive it and turn a
/// per-request override into a permanent property of that worker — invisible under CLI, which
/// has no second request to observe it with.
///
/// A CLI program is a single request and never emits this call, which is also right —
/// reference PHP would restart at a next request that a CLI process does not have, so the
/// cache correctly keeps answering for that program's whole life, and its overrides with it.
///
/// Being that once-per-request entry, it also clears the eval `preg_last_error()` slot, which
/// would otherwise carry one request's eval regex error into the next request on the same
/// worker thread.
#[no_mangle]
pub extern "C" fn __elephc_eval_opcache_apply_restart() {
    crate::interpreter::reset_request_regex_state();
    crate::script_cache::clear_directive_overrides();
    crate::script_cache::apply_pending_restart();
}

/// Answers whether the runtime script cache holds a live entry for `path`.
///
/// THE POINT OF THESE THREE is that the natively compiled `opcache_*` bodies and the ones
/// reached from inside `eval()` give the same answer. Before them the native declarations
/// knew only the compile-time manifest, so `opcache_is_script_cached($dynamic)` answered
/// `false` for a file the cache was actively serving, `opcache_invalidate($dynamic, true)`
/// returned `true` and discarded nothing, and `opcache_compile_file()` refused every path
/// outside the manifest. One binary, one cache, and the answer depended on where in the
/// program the question was written.
///
/// A `0` length is the empty path, which is never cached.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len > 0`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_opcache_rt_is_cached(ptr: *const u8, len: u64) -> u64 {
    let path = unsafe { borrow_path(ptr, len) };
    if path.as_os_str().is_empty() {
        return 0;
    }
    u64::from(crate::script_cache::store::is_cached(&path))
}

/// Retires the runtime cache's entry for `path`, as a FORCED `opcache_invalidate()` does,
/// and answers whether anything was retired.
///
/// The in-memory entry keeps its slot and its accounted footprint, matching php-src holding
/// the shared-memory block until the next restart — so `num_cached_scripts` does not move.
/// THE ON-DISK ENTRY IS DIFFERENT and is removed: `accel_invalidate` calls
/// `zend_file_cache_invalidate`, and a surviving file-cache copy resurrects the script in
/// the next process, which is the one thing an invalidate must not allow.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len > 0`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_opcache_rt_discard(ptr: *const u8, len: u64) -> u64 {
    let path = unsafe { borrow_path(ptr, len) };
    if path.as_os_str().is_empty() {
        return 0;
    }
    u64::from(crate::script_cache::invalidate(&path, true))
}

/// The NON-FORCED `opcache_invalidate()`: retires `path` only when php-src's predicate says
/// to — `!validate_timestamps || the source has moved on`.
///
/// A SEPARATE ENTRY POINT RATHER THAN A FLAG, because the prelude cannot answer either half
/// of that predicate. `validate_timestamps` it could read, but the timestamp comparison
/// needs the mtime the ENTRY recorded when it was cached, which lives only in the cache.
/// Splitting by force keeps the whole predicate on this side and leaves the prelude with a
/// plain two-way branch, and it lets both spellings share the one-string-argument lowering
/// the rest of this family already uses.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len > 0`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_opcache_rt_soft_invalidate(
    ptr: *const u8,
    len: u64,
) -> u64 {
    let path = unsafe { borrow_path(ptr, len) };
    if path.as_os_str().is_empty() {
        return 0;
    }
    u64::from(crate::script_cache::invalidate(&path, false))
}

/// Reads and caches `path` WITHOUT executing it, as `opcache_compile_file()` does.
///
/// Answers whether the file could be read AND PARSED. php-src reports the compile, not the
/// store, so a file that parses but which the budget then refuses still answers `1`; a file
/// with a syntax error answers `0`, where reference throws a `ParseError` — see
/// `store::compile_file` for why the throw is out of reach of this signature.
///
/// A FILE IT CANNOT OPEN WARNS HERE, with the real `strerror` text, because only this side
/// holds the `io::Error`. The native prelude used to word the warning itself, from
/// `realpath()` failing, and so could only guess: it said "No such file or directory" for a
/// file under a directory without search permission, where reference says
/// `Permission denied`. MEASURED. The eval surface prints the same two lines through
/// `store::compile_open_failure_warnings`, so both spell them one way.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len > 0`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_opcache_rt_compile(ptr: *const u8, len: u64) -> u64 {
    let file = unsafe { borrow_path(ptr, len) };
    if file.as_os_str().is_empty() {
        return 0;
    }
    if crate::script_cache::store::compile_file(&file) {
        return 1;
    }
    if let Some(reason) = crate::script_cache::store::compile_open_failure(&file) {
        let shown = file.to_string_lossy();
        for warning in crate::script_cache::store::compile_open_failure_warnings(&shown, &reason) {
            eprint!("{warning}");
        }
    }
    0
}

/// Answers whether the ON-DISK `opcache.file_cache` holds a usable entry for `path`.
///
/// The fourth path-taking runtime-tier operation, and the one that was missing. Its native
/// prelude body was a hardcoded `return false`, written when elephc had no file cache — a
/// claim this branch makes false, since it ships `file_store`, `opcache.file_cache` and
/// `opcache.file_cache_read_only`. Widening the eval interception guard to all eight OPcache
/// names then made that stub authoritative inside `eval()` as well, so merely MENTIONING the
/// function in native code flipped the eval answer from correct to wrong.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len > 0`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_opcache_rt_in_file_cache(
    ptr: *const u8,
    len: u64,
) -> u64 {
    let path = unsafe { borrow_path(ptr, len) };
    if path.as_os_str().is_empty() {
        return 0;
    }
    u64::from(crate::script_cache::file_cache_contains(&path))
}

/// Copies one generated directive string out of the binary's read-only data.
///
/// A null pointer or a zero length is the EMPTY string, which both directives spell as
/// "unset". Invalid UTF-8 is replaced rather than refused: these are filesystem paths,
/// and losing the fatal a malformed one should raise would be the worse failure.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len > 0`.
unsafe fn borrow_configured_string(ptr: *const u8, len: u64) -> String {
    if ptr.is_null() || len == 0 {
        return String::new();
    }
    let Ok(len) = usize::try_from(len) else {
        return String::new();
    };
    // SAFETY: the caller guarantees `ptr` is readable for `len` bytes, and the slice is
    // copied into an owned `String` before this borrow ends.
    let Some(bytes) = (unsafe { elephc_memoir::runtime_bytes::borrow(ptr, len) }) else {
        return String::new();
    };
    String::from_utf8_lossy(bytes).into_owned()
}

/// Copies a runtime path argument out of generated code, byte for byte.
///
/// Unlike [`borrow_configured_string`], nothing is replaced: php-src takes these paths as
/// byte strings, and a lossy copy would turn `/p\xff` into `/p\u{FFFD}`, a different file.
/// The eval surface converts the same way (`eval_opcache_path_value`), so both surfaces
/// look up the same path for the same bytes. The empty path is returned empty.
///
/// # Safety
/// `ptr` must be readable for `len` bytes when `len > 0`.
unsafe fn borrow_path(ptr: *const u8, len: u64) -> std::path::PathBuf {
    if ptr.is_null() || len == 0 {
        return std::path::PathBuf::new();
    }
    let Ok(len) = usize::try_from(len) else {
        return std::path::PathBuf::new();
    };
    // SAFETY: the caller guarantees `ptr` is readable for `len` bytes, and the slice is
    // copied into an owned buffer before this borrow ends.
    let Some(bytes) = (unsafe { elephc_memoir::runtime_bytes::copy_borrowed(ptr, len) }) else {
        return std::path::PathBuf::new();
    };
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        std::path::PathBuf::from(std::ffi::OsString::from_vec(bytes))
    }
    #[cfg(not(unix))]
    {
        std::path::PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Consumes a context owner and returns any owned persistent-value destructor exception.
///
/// Generated code raises the returned Throwable after this Rust call returns. The final ABI
/// owner detaches all context and resource cell owners before invoking their release
/// callbacks. PCNTL registrations can still defer final reclamation.
///
/// This drain must run while the dynamic destructor registry is live. Any retained cell can
/// transitively reach an eval-declared object with `__destruct()`, whose dispatch still needs
/// `crate::ffi::dynamic_destructors::dynamic_object_owner_context` to resolve this context.
///
/// # Safety
/// `ctx` must be null or a pointer returned by `__elephc_eval_context_new`
/// that has not already been freed.
#[export_name = "__elephc_eval_context_free_v2"]
pub unsafe extern "C" fn __elephc_eval_context_free(ctx: *mut ElephcEvalContext) -> *mut crate::value::RuntimeCell {
    unsafe { release_eval_context(ctx, None) }
        .map_or(ptr::null_mut(), crate::value::RuntimeCellHandle::as_ptr)
}

/// Drains context-owned PHP cells while keeping eval destructor dispatch registered.
///
/// Generated terminal cleanup alternates this operation with native root retirement and cycle
/// collection until neither side can republish an owner. The primary ABI lease remains intact.
///
/// # Safety
/// `ctx` must be null or a live pointer returned by `__elephc_eval_context_new`.
#[export_name = "__elephc_eval_context_drain_owners_v1"]
pub unsafe extern "C" fn __elephc_eval_context_drain_owners(
    ctx: *mut ElephcEvalContext,
) -> *mut crate::value::RuntimeCell {
    let Some(context) = (unsafe { ctx.as_mut() }) else {
        return ptr::null_mut();
    };
    let pending = context.take_pending_throw();
    drain_eval_context(context, pending)
        .map_or(ptr::null_mut(), crate::value::RuntimeCellHandle::as_ptr)
}

/// Reports whether a live eval context still publishes any PHP runtime-cell owner.
///
/// # Safety
/// `ctx` must be null or a live pointer returned by `__elephc_eval_context_new`.
#[export_name = "__elephc_eval_context_has_owners_v1"]
pub unsafe extern "C" fn __elephc_eval_context_has_owners(
    ctx: *mut ElephcEvalContext,
) -> i64 {
    unsafe { ctx.as_ref() }
        .is_some_and(ElephcEvalContext::has_context_cell_owners)
        .into()
}

/// Drops one context lease, preserving a detached callback's exception through any final cleanup.
///
/// # Safety
/// A non-null context must be live and the caller must own one ABI lease.
pub(super) unsafe fn release_eval_context(
    ctx: *mut ElephcEvalContext,
    incoming: Option<crate::value::RuntimeCellHandle>,
) -> Option<crate::value::RuntimeCellHandle> {
    let Some(context) = (unsafe { ctx.as_mut() }) else {
        return incoming;
    };
    if !context.release_abi_owner() {
        return incoming;
    }
    unsafe { finish_eval_context(ctx, incoming) }
}

/// Detaches every context-owned and resource-owned PHP cell before cleanup can re-enter.
fn take_eval_context_cell_owners(
    context: &mut ElephcEvalContext,
) -> elephc_memoir::runtime_owners::RuntimeOwnerBatch {
    #[cfg(not(test))]
    if crate::context::pcntl_runtime::request_shutdown_started() {
        let mut values = crate::runtime_hooks::ElephcRuntimeOps::with_context(context);
        let _ = crate::interpreter::shutdown_default_directory(context, &mut values);
    }
    let mut cells = context.take_context_cell_owners();
    #[cfg(not(test))]
    let live = crate::ffi::resource_retirement::live_payloads(context);
    #[cfg(test)]
    let live = std::collections::HashSet::new();
    cells.extend(context.stream_resources_mut().take_php_cell_owners(&live));
    cells
}

/// Retires a detached PCNTL context after the last signal handler or active use releases it.
///
/// # Safety
/// The caller must own the retired PCNTL registration or active-use claim for this heap context.
pub(crate) unsafe fn drop_eval_context_now(ctx: *mut ElephcEvalContext) {
    let thrown = unsafe { retire_detached_pcntl_context(ctx, None) };
    #[cfg(not(test))]
    let _ = crate::runtime_hooks::release::release_native_cells(thrown, None);
    #[cfg(test)]
    let _ = thrown;
}

/// Finalizes an unpinned PCNTL context, returning any destructor exception to the caller.
///
/// # Safety
/// A non-null context must be live, and the caller must have claimed its detached registration.
pub(crate) unsafe fn retire_detached_pcntl_context(
    ctx: *mut ElephcEvalContext,
    pending: Option<RuntimeCellHandle>,
) -> Option<RuntimeCellHandle> {
    let Some(context) = (unsafe { ctx.as_mut() }) else { return pending; };
    if !context.teardown_active() {
        crate::context::pcntl_runtime::retain_for_request_shutdown(context);
    }
    unsafe { finish_eval_context(ctx, pending) }
}

/// Runs the same detached-owner drain for ordinary and PCNTL-deferred context release.
///
/// # Safety
/// A non-null pointer must refer to a live heap context. The caller must have retired its
/// ABI owner or claimed its detached PCNTL registration before entering.
unsafe fn finish_eval_context(
    ctx: *mut ElephcEvalContext,
    incoming: Option<RuntimeCellHandle>,
) -> Option<RuntimeCellHandle> {
    let Some(context) = (unsafe { ctx.as_mut() }) else { return incoming; };
    if context.has_abi_owners() || context.teardown_active() || defer_eval_context(ctx, context) {
        return incoming;
    }
    if !context.begin_teardown() {
        return incoming;
    }
    // The exclusive teardown owner keeps the allocation and destructor registries live.
    let Some(mut context) = (unsafe { runtime_opaque_owner::reclaim(ctx) }) else {
        return incoming;
    };
    let pending = incoming.or_else(|| context.take_pending_throw());
    let mut thrown = drain_eval_context(&mut context, pending);
    if !context.has_abi_owners() && !defer_eval_context(ctx, &mut context) {
        #[cfg(not(test))]
        {
            thrown = context.release_pcntl_foreign_callables(thrown, |callback, pending| {
                crate::runtime_hooks::release::release_native_cells([callback], pending)
            });
        }
        thrown = drain_eval_context(&mut context, thrown);
    }
    #[cfg(not(test))]
    let has_resources = crate::ffi::resource_retirement::has_live_cells(ctx);
    #[cfg(test)]
    let has_resources = false;
    if context.has_abi_owners() || defer_eval_context(ctx, &mut context) || has_resources {
        context.end_teardown();
        let _ = runtime_opaque_owner::publish(context);
    } else {
        context.unregister_dynamic_object_context();
        crate::context::untrack_reflection_identities_for_context(ctx);
        crate::context::unregister_live_native_context(ctx);
    }
    thrown
}

/// Preserves the context while PCNTL still references it and anchors its persistent PHP cells.
fn defer_eval_context(ctx: *mut ElephcEvalContext, context: &mut ElephcEvalContext) -> bool {
    if crate::context::pcntl_runtime::defer_context_free(ctx) {
        crate::context::pcntl_runtime::retain_for_request_shutdown(context);
        true
    } else {
        false
    }
}

/// Releases enough batches to account for owners published by destructor callbacks.
fn drain_eval_context(
    context: &mut ElephcEvalContext,
    pending: Option<RuntimeCellHandle>,
) -> Option<RuntimeCellHandle> {
    let mut thrown = elephc_memoir::runtime_owners::drain_owned_cell_batches(
        context,
        pending,
        take_eval_context_cell_owners,
        |cells, pending| {
            #[cfg(not(test))]
            {
                crate::runtime_hooks::release::release_native_owner_batch(cells, pending)
            }
            #[cfg(test)]
            {
                let _ = cells;
                pending
            }
        },
    );
    if let Some(pending) = context.take_pending_throw() {
        #[cfg(not(test))]
        {
            thrown = crate::runtime_hooks::release::release_native_cells(thrown, Some(pending));
        }
        #[cfg(test)]
        {
            thrown = Some(pending);
        }
    }
    thrown
}

/// Shuts down eval signal handlers and releases contexts kept alive by request-persistent cells.
///
/// The assembly adapter propagates any owned Throwable only after the Rust call returns.
#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn __elephc_eval_pcntl_shutdown_v2() -> *mut crate::value::RuntimeCell {
    use crate::context::{EvalPcntlSignalHandler, pcntl_runtime};
    use crate::runtime_hooks::release::release_native_cells;
    use elephc_pcntl::{PCNTL_SIGNAL_OWNER_EVAL, elephc_pcntl_signal, elephc_pcntl_signal_owner};

    if !pcntl_runtime::begin_request_shutdown() {
        return ptr::null_mut();
    }
    let mut thrown = None;
    loop {
        if let Some((signal, entry)) = pcntl_runtime::take_shutdown_handler() {
            // An AOT installer may already have replaced the eval disposition in the OS.
            if elephc_pcntl_signal_owner(signal) == PCNTL_SIGNAL_OWNER_EVAL {
                elephc_pcntl_signal(signal, 0, 1, PCNTL_SIGNAL_OWNER_EVAL);
            }
            if let EvalPcntlSignalHandler::Callable(callback) = entry.handler {
                thrown = release_native_cells([callback], thrown);
            }
            if pcntl_runtime::take_collectable_context(entry.context) {
                thrown = unsafe { finish_eval_context(entry.context, thrown) };
            }
        } else if let Some(context) = pcntl_runtime::take_request_owner() {
            thrown = unsafe { release_eval_context(context, thrown) };
        } else {
            break;
        }
    }
    thrown.map_or(ptr::null_mut(), RuntimeCellHandle::as_ptr)
}

/// Records source metadata for the next eval fragment executed in this context.
///
/// # Safety
/// `ctx` must be a valid eval context handle. `file_ptr` and `dir_ptr` must be
/// readable for their matching lengths when the length is greater than zero.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_set_call_site(
    ctx: *mut ElephcEvalContext,
    file_ptr: *const u8,
    file_len: u64,
    dir_ptr: *const u8,
    dir_len: u64,
    line: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_context_set_call_site_inner(ctx, file_ptr, file_len, dir_ptr, dir_len, line)
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Records the materialized program-global eval scope for `global` aliases.
///
/// # Safety
/// `ctx` and `scope` must be valid handles allocated by the eval bridge. The
/// context does not own `scope`; generated code must keep the scope alive for
/// as long as the context can execute eval fragments that reference globals.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_set_global_scope(
    ctx: *mut ElephcEvalContext,
    scope: *mut ElephcEvalScope,
) -> i32 {
    std::panic::catch_unwind(|| unsafe { eval_context_set_global_scope_inner(ctx, scope) })
        .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Enters a generated caller's class scope for the next eval fragment.
///
/// # Safety
/// `ctx` must be a valid eval context handle. Class name pointers must be
/// readable UTF-8 slices for their declared byte lengths.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_push_class_scope(
    ctx: *mut ElephcEvalContext,
    class_ptr: *const u8,
    class_len: u64,
    called_class_ptr: *const u8,
    called_class_len: u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_context_push_class_scope_inner(
            ctx,
            class_ptr,
            class_len,
            called_class_ptr,
            called_class_len,
        )
    })
    .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Leaves a generated caller class scope after an eval fragment returns.
///
/// # Safety
/// `ctx` must be a valid eval context handle previously passed to
/// `__elephc_eval_context_push_class_scope`.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_pop_class_scope(ctx: *mut ElephcEvalContext) -> i32 {
    std::panic::catch_unwind(|| unsafe { eval_context_pop_class_scope_inner(ctx) })
        .unwrap_or_else(|_| EvalStatus::RuntimeFatal.code())
}

/// Reads the late-static override currently installed for a generated/AOT frame.
///
/// # Safety
/// `class_ptr` must be a readable UTF-8 slice for `class_len` bytes. `out_ptr`
/// and `out_len` must be valid writable out-parameters. Returned bytes are
/// owned by eval thread-local state and remain valid until the native frame
/// override guard is dropped.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_native_frame_called_class_override(
    class_ptr: *const u8,
    class_len: u64,
    out_ptr: *mut *const u8,
    out_len: *mut u64,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        eval_native_frame_called_class_override_inner(class_ptr, class_len, out_ptr, out_len)
    })
    .unwrap_or(0)
}

/// Runs the call-site metadata setter ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_context_set_call_site`; callers must pass a valid
/// context and readable UTF-8 file/directory byte slices.
unsafe fn eval_context_set_call_site_inner(
    ctx: *mut ElephcEvalContext,
    file_ptr: *const u8,
    file_len: u64,
    dir_ptr: *const u8,
    dir_len: u64,
    line: u64,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    let Ok(file) = abi_name_to_string(file_ptr, file_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(dir) = abi_name_to_string(dir_ptr, dir_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(line) = i64::try_from(line) else {
        return EvalStatus::RuntimeFatal.code();
    };
    context.set_call_site(file, dir, line);
    EvalStatus::Ok.code()
}

/// Runs the global-scope setter ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_context_set_global_scope`; callers must pass valid
/// context and scope handles owned by generated code.
unsafe fn eval_context_set_global_scope_inner(
    ctx: *mut ElephcEvalContext,
    scope: *mut ElephcEvalScope,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    if !context.set_global_scope(scope) {
        return EvalStatus::RuntimeFatal.code();
    }
    EvalStatus::Ok.code()
}

/// Runs the class-scope push ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_context_push_class_scope`; callers must pass a valid
/// context and readable UTF-8 class-name byte slices.
unsafe fn eval_context_push_class_scope_inner(
    ctx: *mut ElephcEvalContext,
    class_ptr: *const u8,
    class_len: u64,
    called_class_ptr: *const u8,
    called_class_len: u64,
) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    let Ok(class_name) = abi_name_to_string(class_ptr, class_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let Ok(called_class_name) = abi_name_to_string(called_class_ptr, called_class_len) else {
        return EvalStatus::RuntimeFatal.code();
    };
    let class_name = class_name.trim_start_matches('\\').to_string();
    if class_name.is_empty() {
        return EvalStatus::RuntimeFatal.code();
    }
    let called_class_name = called_class_name.trim_start_matches('\\');
    let called_class_name = if called_class_name.is_empty() {
        class_name.clone()
    } else {
        called_class_name.to_string()
    };
    let called_class_name = context
        .native_frame_called_class_override(&class_name, &called_class_name)
        .unwrap_or(called_class_name);
    context.push_class_scope(class_name);
    context.push_called_class_scope(called_class_name);
    EvalStatus::Ok.code()
}

/// Runs the class-scope pop ABI body after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_context_pop_class_scope`; callers must pass a valid
/// context handle created by the eval bridge.
unsafe fn eval_context_pop_class_scope_inner(ctx: *mut ElephcEvalContext) -> i32 {
    let Some(context) = ctx.as_mut() else {
        return EvalStatus::RuntimeFatal.code();
    };
    if context.abi_version() != ABI_VERSION {
        return EvalStatus::AbiMismatch.code();
    }
    context.pop_called_class_scope();
    context.pop_class_scope();
    EvalStatus::Ok.code()
}

/// Runs the native-frame called-class lookup after installing a panic boundary.
///
/// # Safety
/// Mirrors `__elephc_eval_native_frame_called_class_override`; generated code
/// passes writable stack slots for both out-parameters.
unsafe fn eval_native_frame_called_class_override_inner(
    class_ptr: *const u8,
    class_len: u64,
    out_ptr: *mut *const u8,
    out_len: *mut u64,
) -> i32 {
    if out_ptr.is_null() || out_len.is_null() {
        return 0;
    }
    unsafe {
        *out_ptr = ptr::null();
        *out_len = 0;
    }
    let Ok(class_name) = abi_name_to_string(class_ptr, class_len) else {
        return 0;
    };
    let Some((called_ptr, called_len)) = native_frame_called_class_override_bytes(&class_name)
    else {
        return 0;
    };
    let Ok(called_len) = u64::try_from(called_len) else {
        return 0;
    };
    unsafe {
        *out_ptr = called_ptr;
        *out_len = called_len;
    }
    1
}
