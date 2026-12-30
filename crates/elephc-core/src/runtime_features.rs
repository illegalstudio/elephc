//! Pure runtime-feature value types shared by codegen, ir and ir_lower.
//! Extracted from the root crate (split step 14) so `elephc-ir` can depend on
//! `elephc-core` instead of on `codegen_support`.

/// A logical final-link requirement selected by compiler/runtime feature detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkRequirement {
    /// A curated project-native package resolved to exact verified archives.
    NativePackage(&'static str),
    /// An Elephc Rust bridge resolved by the authoritative bridge table.
    Bridge(&'static str),
    /// A conventional platform library resolved by the system linker.
    SystemLibrary(String),
}

/// Runtime helper families that can be emitted independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RuntimeFeatures {
    pub regex: bool,
    /// True when lowered code can call the optional mbstring bridge.
    pub mbstring: bool,
    /// True when matching operations require the managed Oniguruma provider.
    pub mbregex: bool,
    /// True when output conversion or startup validation requires the managed PCRE2 MIME provider.
    pub mbstring_mime: bool,
    pub phar_archive: bool,
    /// True when codegen can emit the runtime callable dispatcher (descriptor
    /// invoker) that builds per-builtin wrappers referencing `elephc_crypto`.
    pub descriptor_invoker: bool,
    /// True when codegen can call the optional eval interpreter bridge staticlib.
    pub eval_bridge: bool,
    /// True when codegen can use materialized eval-scope helper symbols without
    /// the interpreter bridge. Scope-only helpers are emitted by the core runtime
    /// when the dynamic eval bridge is not otherwise required.
    pub eval_scope: bool,
    /// True when compiling a `--web` program. Selects the output-capture variant
    /// of `__rt_stdout_write`, which checks the `_elephc_web_capture` flag and may
    /// tail-call `elephc_web_write` (a symbol only linked into `--web` binaries).
    /// Non-web runtimes must leave this false so they never reference that symbol.
    pub web: bool,
    /// True when the program lowers a `__elephc_pdo_adapter_addr` call (the PDO
    /// Tier-D prelude decomposing a callback into descriptor + adapter pointers),
    /// which takes the address of a `__rt_pdo_*` adapter. Emitting the adapter under
    /// this bit keeps the address-of reference resolvable without pulling the body
    /// into non-PDO programs.
    pub pdo_udf: bool,
    /// True when the program links the ext/sodium prelude and needs its zeroization helper.
    pub sodium: bool,
    /// True when the program registers the builtin `Fiber` class, and therefore when a Fiber
    /// object can exist to be collected.
    ///
    /// `__rt_object_free_deep` releases a fiber's 256 KB stack through `__rt_fiber_free_stack`,
    /// which calls `munmap`. That arm was emitted unconditionally, so every binary imported
    /// `munmap` to free a stack it could never have allocated. The condition is a fact, not an
    /// analysis: a Fiber object cannot exist without the class, and `builtin_class_gate` decides
    /// the class. When false the arm is absent and a receiver falls through to the ordinary
    /// struct-free path, which is what a non-Fiber receiver already did.
    pub fiber: bool,
    /// True when the program registers the builtin `Generator` class.
    ///
    /// A Generator is a fiber-shaped coroutine and releases its stack through the SAME
    /// `__rt_fiber_free_stack` helper, so gating the Fiber arm alone moved nothing — measured:
    /// `_munmap` still imported, binary unchanged at 52 064 bytes. Both arms have to go for the
    /// helper to become unreferenced and collectable.
    pub generator: bool,
    /// True when the program uses `FFI`: selects the output writer that honors the
    /// replaceable `zend_write` hook owned by the `elephc_ffi` bridge.
    pub ffi: bool,
    /// True when the program can hold a `popen()` pipe resource, i.e. when its EIR calls
    /// `RuntimeFnId::Popen` — the only producer of resource kind 3.
    ///
    /// Scope cleanup reaps such a pipe through `__rt_pclose`, and that reference was the only
    /// thing keeping `__rt_pclose` alive in every binary, which imported `pclose`.
    pub popen_resource: bool,
    /// PHP 8.0 registers the four PostgreSQL resource type names.
    pub pgsql_legacy_resources: bool,
    /// True when the program can hold an `opendir()` directory resource, i.e. when its EIR calls
    /// `RuntimeFnId::Opendir` — the only producer of resource kind 4.
    ///
    /// Scope cleanup releases such a handle through `__rt_closedir`, whose two paths (libc `DIR*`
    /// and the `glob://` handle minted by `__rt_opendir_glob`) between them imported `closedir`,
    /// `globfree` and `close`. Those three plus `pclose` were every libc import a trivial program
    /// had apart from the `getrlimit` stack probe.
    pub directory_resource: bool,
    /// True when native code can push, pop, inspect, or restore a PHP error or exception
    /// handler registration. The linked-stack helpers are otherwise omitted from the runtime.
    pub handler_state: bool,
    /// True when lowered native code can clone an object. The boxed clone adapter is also
    /// required by the full eval bridge, which exposes the same operation to Magician.
    pub object_clone: bool,
    /// True when native property publishers use the weak source registry and validation coordinator.
    pub native_reference_validation: bool,
    /// True when the program injects the ext/filter prelude and therefore links
    /// `elephc_filter`, whose regexp object references the `__rt_filter_*` helpers.
    pub filter: bool,
    /// True when lowered EIR can call `addcslashes()`, either directly or through the
    /// descriptor invoker's builtin table.
    pub addcslashes: bool,
    /// True when the program can register or reach a user-space stream wrapper.
    ///
    /// The zip prelude's `zip://` and `elephc-zip-memory://` wrappers, PDO's blob
    /// wrappers, SimpleXML's wrapper, and any direct `stream_wrapper_register()` call
    /// all route through `__rt_fopen` and the synthetic-wrapper metadata tables. When
    /// false those helpers and their ~74 KiB of `.bss` are omitted.
    pub user_stream_wrapper: bool,
    /// True when the program answers UTF-8 case mapping (`mb_strtolower()`, `mb_strtoupper()`,
    /// `mb_convert_case()`, `mb_stripos()`, `mb_strripos()`) in the native runtime instead of
    /// the mbstring bridge. Selects `__rt_mb_case_utf8`, `__rt_mb_stripos_utf8` and the
    /// Unicode case tables they read, about 58 KiB of data.
    pub mb_case: bool,
}

impl RuntimeFeatures {
    /// Packs the feature set into the bits that identify one runtime object.
    ///
    /// The emitted runtime is a pure function of `(heap size, target, features, pic)`, so the
    /// cache can be keyed on those inputs instead of on a hash of the OUTPUT. Hashing the output
    /// meant generating 1.31 MB of assembly on every compile — cache hit included — only to look
    /// up a file that was already on disk.
    ///
    /// `runtime_cache::identity` consumes this rather than re-packing the fields, so a feature
    /// added here reaches the cache key by construction. A feature that gates emission but is
    /// missing from the key names two different runtime objects with one key, and the compile
    /// links a stale runtime with nothing to say so; `runtime_cache_key_covers_every_runtime_feature_and_pic_mode`
    /// is the test that would go red.
    ///
    /// Bit positions are part of the on-disk cache key. Appending a feature is safe; reordering
    /// them or reusing a retired bit is not, and would serve one feature set's object for another.
    pub const fn cache_key_bits(&self) -> u64 {
        (self.regex as u64)
            | ((self.mbstring as u64) << 1)
            | ((self.phar_archive as u64) << 2)
            | ((self.descriptor_invoker as u64) << 3)
            | ((self.eval_bridge as u64) << 4)
            | ((self.eval_scope as u64) << 5)
            | ((self.web as u64) << 6)
            | ((self.pdo_udf as u64) << 7)
            | ((self.fiber as u64) << 8)
            | ((self.generator as u64) << 9)
            | ((self.popen_resource as u64) << 10)
            | ((self.directory_resource as u64) << 11)
            | ((self.handler_state as u64) << 12)
            | ((self.object_clone as u64) << 13)
            | ((self.mbregex as u64) << 14)
            | ((self.mbstring_mime as u64) << 15)
            | ((self.native_reference_validation as u64) << 16)
            | ((self.filter as u64) << 17)
            | ((self.addcslashes as u64) << 18)
            | ((self.user_stream_wrapper as u64) << 19)
            | ((self.sodium as u64) << 20)
            | ((self.pgsql_legacy_resources as u64) << 21)
            | ((self.ffi as u64) << 22)
            | ((self.mb_case as u64) << 23)
    }

    /// Returns an empty feature set for programs that need only the base runtime.
    pub const fn none() -> Self {
        Self {
            regex: false,
            mbstring: false,
            mbregex: false,
            mbstring_mime: false,
            phar_archive: false,
            sodium: false,
            descriptor_invoker: false,
            eval_bridge: false,
            eval_scope: false,
            web: false,
            pdo_udf: false,
            fiber: false,
            generator: false,
            popen_resource: false,
            pgsql_legacy_resources: false,
            directory_resource: false,
            handler_state: false,
            object_clone: false,
            native_reference_validation: false,
            filter: false,
            addcslashes: false,
            user_stream_wrapper: false,
            ffi: false,
            mb_case: false,
        }
    }

    /// Returns every optional runtime feature for callers that need a full feature set.
    #[allow(dead_code)]
    pub const fn all() -> Self {
        Self {
            regex: true,
            mbstring: true,
            mbregex: true,
            mbstring_mime: true,
            phar_archive: true,
            sodium: true,
            descriptor_invoker: true,
            eval_bridge: true,
            eval_scope: true,
            web: true,
            pdo_udf: true,
            fiber: true,
            generator: true,
            popen_resource: true,
            pgsql_legacy_resources: true,
            directory_resource: true,
            handler_state: true,
            object_clone: true,
            native_reference_validation: true,
            filter: true,
            addcslashes: true,
            user_stream_wrapper: true,
            ffi: true,
            mb_case: true,
        }
    }
}
