//! Purpose:
//! Records expected AOT/eval backend coverage and the reason for every intentional
//! absence in the shared builtin catalog.
//!
//! Called from:
//! - Compiler and Magician registry audits after joining implementation bindings.
//! - Cross-backend parity tests that must not maintain independent name allowlists.
//!
//! Key details:
//! - Implemented registry entries are proven by backend inventory, not duplicated here.
//! - Only non-registry routes and intentional unsupported surfaces need explicit data.

use crate::{
    eval_signature, runtime_builtin_id, Area, BuiltinContract, BuiltinId, BuiltinKind,
    ClassContract, ClassRoute, ConstantContract, ConstantRoute, RuntimeBuiltinId,
};

/// Backend whose support contract is being queried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinBackend {
    /// Static compiler checker/EIR/codegen path.
    Aot,
    /// Magician dynamic eval path.
    Eval,
}

/// How a supported contract reaches one backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendImplementation {
    /// Backend-owned inventory binding joined by `BuiltinId`.
    Registry,
    /// Parser/checker/lowering path for a PHP language construct.
    LanguageConstruct,
    /// Dedicated syntax node rather than an ordinary function call.
    DedicatedSyntax,
    /// Compiler pass that rewrites a call using its enclosing lexical function frame.
    CompilerTransform,
    /// Injected elephc-PHP prelude backed by internal compiler builtins.
    Prelude,
    /// Synthetic declaration the type checker injects and runtime metadata materializes
    /// (builtin classes only).
    CheckerInjected,
    /// Engine-level type or predefined value the front end knows natively (builtin classes
    /// and predefined constants only).
    LanguageIntrinsic,
    /// Interpreter-owned surface: Magician provides the class-like or constant itself.
    Interpreter,
    /// Name-resolver rewrite onto a builtin class (the `date_*` / `cal_*` families).
    NameResolverRewrite,
    /// Compiled runtime routine Magician reaches through the native-function catalog: the
    /// eval host registers the builtin's callable wrapper, so both backends run one routine.
    RuntimeBridge,
}

/// Why a shared catalog surface is deliberately absent from one backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsupportedReason {
    /// Compiler-internal helper that is not part of Magician's PHP surface.
    InternalCompilerSurface,
    /// PHP-visible AOT implementation whose Magician implementation has not landed.
    EvalImplementationPending,
}

/// Expected support for one contract/backend pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendSupport {
    /// The backend must expose exactly one implementation through this route.
    Implemented(BackendImplementation),
    /// Absence is intentional and carries a machine-auditable reason.
    Unsupported(UnsupportedReason),
}

/// Why Magician must retain an interpreter-level adapter instead of using only
/// the versioned boxed-runtime dispatcher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvalAdapterReason {
    /// Caller-addressable storage, writeback, or lvalue evaluation is required.
    ByReferenceOrLvalue,
    /// Runtime callable resolution or class/member reflection is required.
    CallableOrReflection,
    /// Object conversion depends on declarations owned by the eval program.
    DynamicObjectCoercion,
    /// Language-construct, dedicated-syntax, or prelude behavior is eval-owned.
    DynamicLanguageSurface,
    /// Availability or behavior depends on an optional runtime capability.
    CapabilityDependent,
    /// Files, resources, process state, output state, or opaque handles are involved.
    RuntimeStateOrResource,
    /// The boxed-value algorithm remains an interpreter implementation rather than
    /// a generated-runtime helper with an equivalent ownership/error contract.
    InterpreterSpecificValueSemantics,
    /// A shared runtime helper covers only a strict subset of the PHP signature.
    AdditionalSignatureSemantics,
}

/// Expected Magician execution route after joining one implementation binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvalExecution {
    /// All supported arities dispatch through the versioned boxed-runtime ABI.
    SharedRuntime(RuntimeBuiltinId),
    /// Magician retains a documented adapter, optionally falling back from a
    /// shared runtime helper for unsupported signature variants.
    Adapter {
        /// Shared runtime subset used before the adapter, when one exists.
        runtime_builtin: Option<RuntimeBuiltinId>,
        /// Dynamic/interpreter-specific reason the adapter remains.
        reason: EvalAdapterReason,
    },
}

impl EvalExecution {
    /// Returns the typed runtime subset used by this execution route.
    pub const fn runtime_builtin(self) -> Option<RuntimeBuiltinId> {
        match self {
            Self::SharedRuntime(runtime_builtin) => Some(runtime_builtin),
            Self::Adapter {
                runtime_builtin, ..
            } => runtime_builtin,
        }
    }
}

/// Returns the expected support route for one shared contract and backend.
pub fn backend_support(contract: &BuiltinContract, backend: BuiltinBackend) -> BackendSupport {
    match backend {
        BuiltinBackend::Aot => aot_support(contract),
        BuiltinBackend::Eval => eval_support(contract),
    }
}

/// Returns the expected compiler route for one shared contract.
pub fn aot_support(contract: &BuiltinContract) -> BackendSupport {
    if matches!(contract.name, "func_get_arg" | "func_get_args" | "func_num_args") {
        return BackendSupport::Implemented(BackendImplementation::CompilerTransform);
    }
    let implementation = match contract.kind {
        BuiltinKind::Function => BackendImplementation::Registry,
        BuiltinKind::LanguageConstruct => BackendImplementation::LanguageConstruct,
        BuiltinKind::DedicatedSyntax => BackendImplementation::DedicatedSyntax,
        BuiltinKind::PreludeProvided => BackendImplementation::Prelude,
        BuiltinKind::NameResolverRewrite => BackendImplementation::NameResolverRewrite,
    };
    BackendSupport::Implemented(implementation)
}

/// Returns the expected Magician route for one shared contract.
pub fn eval_support(contract: &BuiltinContract) -> BackendSupport {
    if matches!(runtime_builtin_id(contract.id), Some(RuntimeBuiltinId::SharedIni | RuntimeBuiltinId::TokenizerErrorLocation)) {
        return BackendSupport::Implemented(BackendImplementation::Registry);
    }
    if contract.internal {
        return BackendSupport::Unsupported(UnsupportedReason::InternalCompilerSurface);
    }
    // The Intl surface runs through the managed ICU bridge and the synthetic class prelude,
    // neither of which Magician can reach from an `eval()` program.
    if matches!(contract.area, Area::Intl) {
        return BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending);
    }
    if EVAL_IMPLEMENTATION_PENDING
        .iter()
        .any(|name| contract.id == BuiltinId::from_canonical_name(name))
    {
        return BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending);
    }
    if EVAL_RUNTIME_BRIDGE.binary_search(&contract.name).is_ok() {
        return BackendSupport::Implemented(BackendImplementation::RuntimeBridge);
    }
    // Prelude-declared and name-resolver-rewritten functions exist in eval only where
    // Magician binds them: the whole `ext/curl` surface, the hash prelude, and the xml,
    // tidy, filter, ftp, pgsql and readline preludes (whose eval homes forward to the
    // compiled declarations through the native-function bridge). The sodium mutators are native prelude functions, not registry
    // bindings. The rest (mysqli, PDO, sessions, image, date/calendar procedural families,
    // and the core password provider) is an explicit, auditable absence rather than a missing
    // binding.
    if NATIVE_EVAL_PRELUDE_SURFACES.contains(&contract.name)
        || contract.requirements.contains(&crate::BuiltinRequirement::Bridge("elephc_sysv"))
    {
        return BackendSupport::Implemented(BackendImplementation::Prelude);
    }
    if matches!(
        contract.kind,
        BuiltinKind::PreludeProvided | BuiltinKind::NameResolverRewrite
    ) && !matches!(contract.area, Area::Curl | Area::Xml | Area::Tidy | Area::Filter | Area::Ftp)
        && contract.module != crate::PhpModule::Pgsql
        && contract.module != crate::PhpModule::Readline
        && !EVAL_IMPLEMENTED_PRELUDE_SURFACES.contains(&contract.name)
    {
        return BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending);
    }
    BackendSupport::Implemented(BackendImplementation::Registry)
}

/// Prelude-provided sodium mutators resolved by eval as native prelude functions.
///
/// They are not Magician registry bindings: eval calls the same synthetic PHP function the
/// AOT program calls, so named and dynamic calls keep the shared by-reference machinery.
const NATIVE_EVAL_PRELUDE_SURFACES: &[&str] = &[
    "sodium_add",
    "sodium_crypto_generichash_final",
    "sodium_crypto_generichash_update",
    "sodium_crypto_secretstream_xchacha20poly1305_pull",
    "sodium_crypto_secretstream_xchacha20poly1305_push",
    "sodium_crypto_secretstream_xchacha20poly1305_rekey",
    "sodium_increment",
    "sodium_memzero",
];

const EVAL_IMPLEMENTED_PRELUDE_SURFACES: &[&str] =
    &["hash_copy", "hash_final", "hash_hkdf", "hash_hmac_algos", "hash_hmac_file", "hash_init", "hash_pbkdf2", "hash_update", "hash_update_file", "hash_update_stream", "md5_file", "mhash", "mhash_count", "mhash_get_block_size", "mhash_get_hash_name", "mhash_keygen_s2k", "sha1_file", "token_get_all", "token_name", "zend_version", "preg_grep", "finfo_open", "finfo_close", "finfo_set_flags", "finfo_file", "finfo_buffer", "mime_content_type", "setlocale", "nl_langinfo", "socket_set_timeout"];

/// Returns the documented execution route for an eval-supported contract.
pub fn eval_execution(contract: &BuiltinContract) -> Option<EvalExecution> {
    if !matches!(
        eval_support(contract),
        BackendSupport::Implemented(
            BackendImplementation::Registry | BackendImplementation::Prelude
        )
    ) {
        return None;
    }

    if let Some(runtime_builtin) = runtime_builtin_id(contract.id) {
        return Some(if matches!(
            runtime_builtin,
            RuntimeBuiltinId::Intval | RuntimeBuiltinId::Round
                | RuntimeBuiltinId::MemoryGetUsage | RuntimeBuiltinId::MemoryGetPeakUsage
        ) {
            EvalExecution::Adapter {
                runtime_builtin: Some(runtime_builtin),
                reason: EvalAdapterReason::AdditionalSignatureSemantics,
            }
        } else {
            EvalExecution::SharedRuntime(runtime_builtin)
        });
    }

    let reason = if contract.name == "strval" {
        EvalAdapterReason::DynamicObjectCoercion
    } else if eval_signature(contract)
        .params
        .iter()
        .any(|param| param.by_ref)
    {
        EvalAdapterReason::ByReferenceOrLvalue
    } else if matches!(contract.area, Area::Callables | Area::Spl) {
        EvalAdapterReason::CallableOrReflection
    } else if !matches!(contract.kind, BuiltinKind::Function) {
        EvalAdapterReason::DynamicLanguageSurface
    } else if !contract.requirements.is_empty() {
        EvalAdapterReason::CapabilityDependent
    } else if matches!(contract.area, Area::Io | Area::System | Area::Pointers) {
        EvalAdapterReason::RuntimeStateOrResource
    } else {
        EvalAdapterReason::InterpreterSpecificValueSemantics
    };
    Some(EvalExecution::Adapter {
        runtime_builtin: None,
        reason,
    })
}

/// Returns the expected compiler route for one shared class-like contract.
pub fn aot_class_support(class: &ClassContract) -> BackendSupport {
    BackendSupport::Implemented(match class.aot {
        ClassRoute::CheckerInjected => BackendImplementation::CheckerInjected,
        ClassRoute::Prelude => BackendImplementation::Prelude,
        ClassRoute::LanguageIntrinsic => BackendImplementation::LanguageIntrinsic,
    })
}

/// Returns the expected Magician route for one shared class-like contract.
///
/// Magician does not declare builtin class-likes itself: `eval()` code sees the classes its
/// HOST program registered — the checker-injected surface through runtime metadata
/// (`Interpreter` route: the interpreter resolves them from that metadata) and prelude classes
/// through the injected prelude (`Prelude` route). Names the interpreter cannot reach even
/// when the host registers them are an explicit, auditable absence.
pub fn eval_class_support(class: &ClassContract) -> BackendSupport {
    if class.internal {
        return BackendSupport::Unsupported(UnsupportedReason::InternalCompilerSurface);
    }
    if EVAL_CLASS_IMPLEMENTATION_PENDING
        .iter()
        .any(|name| class.id == BuiltinId::from_canonical_name(&name.to_ascii_lowercase()))
    {
        return BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending);
    }
    // The compiler's curl prelude declares the curl handle classes in every build; Magician's
    // native-class fallback for them exists only with its `curl` feature (see
    // `crate::catalog_curl`'s module doc).
    if class.module == crate::PhpModule::Curl && !cfg!(feature = "curl") {
        return BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending);
    }
    BackendSupport::Implemented(match class.aot {
        ClassRoute::Prelude => BackendImplementation::Prelude,
        ClassRoute::CheckerInjected | ClassRoute::LanguageIntrinsic => {
            BackendImplementation::Interpreter
        }
    })
}

/// Returns the expected compiler route for one shared global constant contract.
pub fn aot_constant_support(constant: &ConstantContract) -> BackendSupport {
    BackendSupport::Implemented(match constant.route {
        ConstantRoute::Predefined => BackendImplementation::LanguageIntrinsic,
        ConstantRoute::Prelude => BackendImplementation::Prelude,
        ConstantRoute::Dynamic => BackendImplementation::LanguageIntrinsic,
    })
}

/// Returns the expected Magician route for one shared global constant contract.
///
/// Every predefined constant resolves in eval straight from the catalog value (target- and
/// profile-dependent ones through Magician's own computation under the catalogued name).
/// Prelude-declared and runtime-defined constants follow their owning mechanism, which eval
/// does not inject.
pub fn eval_constant_support(constant: &ConstantContract) -> BackendSupport {
    if constant.internal {
        return BackendSupport::Unsupported(UnsupportedReason::InternalCompilerSurface);
    }
    if matches!(constant.value, crate::ConstValue::StreamResource(_)) {
        // `STDIN` / `STDOUT` / `STDERR` are resources the interpreter does not model yet.
        return BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending);
    }
    match constant.route {
        ConstantRoute::Predefined => BackendSupport::Implemented(BackendImplementation::Interpreter),
        ConstantRoute::Prelude if constant.module == crate::PhpModule::Pgsql => {
            BackendSupport::Implemented(BackendImplementation::Prelude)
        }
        ConstantRoute::Prelude | ConstantRoute::Dynamic => {
            BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending)
        }
    }
}

/// PHP-visible AOT class-likes that Magician does not declare yet. Seeded by the eval-side
/// class audit; every name here fails `class_exists()` inside `eval()` today.
const EVAL_CLASS_IMPLEMENTATION_PENDING: &[&str] = &[];

/// PHP-visible registry builtins that eval runs on their compiled runtime routine.
///
/// Magician has no implementation of its own for these: the eval host registers each one's
/// callable wrapper in the native-function catalog, the same wrapper a compiled program uses
/// when the builtin is called through a callable. Keep the list sorted.
const EVAL_RUNTIME_BRIDGE: &[&str] = &[
    "array_change_key_case",
    "array_diff_uassoc",
    "array_diff_ukey",
    "array_find_key",
    "array_intersect_uassoc",
    "array_intersect_ukey",
    "array_udiff_assoc",
    "array_udiff_uassoc",
    "array_uintersect_assoc",
    "array_uintersect_uassoc",
    "convert_uudecode",
    "convert_uuencode",
    "dl",
    "error_clear_last",
    "error_get_last",
    "escapeshellarg",
    "escapeshellcmd",
    "get_cfg_var",
    "get_html_translation_table",
    "get_include_path",
    "hebrev",
    "htmlspecialchars_decode",
    "http_build_query",
    "ini_parse_quantity",
    "levenshtein",
    "metaphone",
    "php_ini_loaded_file",
    "php_ini_scanned_files",
    "quoted_printable_decode",
    "set_include_path",
    "similar_text",
    "soundex",
    "str_decrement",
    "str_increment",
    "str_shuffle",
    "strcoll",
    "strcspn",
    "stripcslashes",
    "strnatcasecmp",
    "strnatcmp",
    "strrchr",
    "strspn",
    "strtok",
    "substr_compare",
    "unpack",
    "utf8_decode",
    "utf8_encode",
    "version_compare",
];

/// Returns the builtins an eval host must register through the runtime bridge, sorted.
pub fn eval_runtime_bridge_names() -> &'static [&'static str] {
    EVAL_RUNTIME_BRIDGE
}

/// PHP-visible AOT contracts that do not yet have a Magician implementation binding.
const EVAL_IMPLEMENTATION_PENDING: &[&str] = &[
    "array_all",
    "array_any",
    "array_diff_assoc",
    "array_find",
    "array_first",
    "array_intersect_assoc",
    "array_is_list",
    "array_key_first",
    "array_key_last",
    "array_last",
    "array_merge_recursive",
    "array_multisort",
    "array_replace",
    "array_replace_recursive",
    "array_udiff",
    "array_uintersect",
    "array_walk_recursive",
    "bindec",
    "decbin",
    "dechex",
    "decoct",
    // The compiler serves `dir()` through the `Directory` class prelude, which eval does not
    // parse: the interpreter would need a Directory cell kind with property reads and method
    // dispatch of its own, the way `hash_init()` needed one for `HashContext`.
    "dir",
    // The `gz*` stream surface is a compiler-injected prelude, so `eval()` has no binding for
    // it: MEASURED, `eval('gzopen(...)')` in a program that never calls one itself reports
    // "eval() fragment uses an unsupported construct". `dir` above is the same case.
    "gzclose",
    "gzdecode",
    "gzencode",
    "gzeof",
    "gzfile",
    "gzgetc",
    "gzgets",
    "gzopen",
    "gzpassthru",
    "gzputs",
    "gzread",
    "gzrewind",
    "gzseek",
    "gztell",
    "gzwrite",
    "hexdec",
    // php 8.4's response-header pair reads engine state the interpreter does not own: the
    // compiler answers both from `_http_resp_header_end` / `_http_resp_buf`, which are
    // host-runtime symbols the eval value model has no cell kind for.
    "http_clear_last_response_headers",
    "http_get_last_response_headers",
    "octdec",
    // The proc_open() family is AOT-only for now (`.plans/proc-open.md`).
    "proc_close",
    "proc_get_status",
    "proc_nice",
    "proc_open",
    "proc_terminate",
    "register_shutdown_function",
    "readgzfile",
    "substr_count",
    "zlib_decode",
    "zlib_encode",
    "zlib_get_coding_type",
    "zval_free",
    "zval_pack",
    "zval_type",
    "zval_unpack",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{contracts, lookup};

    /// Verifies every catalog entry has one explicit support result per backend.
    #[test]
    fn every_contract_has_a_backend_support_record() {
        let mut eval_registry = 0;
        let mut eval_native_prelude = 0;
        let mut eval_runtime_bridge = 0;
        let mut eval_internal = 0;
        let mut eval_pending = 0;
        let mut aot_registry = 0;
        let mut aot_external = 0;

        for contract in contracts() {
            match eval_support(contract) {
                BackendSupport::Implemented(BackendImplementation::Registry) => {
                    eval_registry += 1;
                }
                BackendSupport::Implemented(BackendImplementation::Prelude) => {
                    eval_native_prelude += 1;
                }
                BackendSupport::Implemented(BackendImplementation::RuntimeBridge) => {
                    eval_runtime_bridge += 1;
                }
                BackendSupport::Unsupported(UnsupportedReason::InternalCompilerSurface) => {
                    eval_internal += 1;
                }
                BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending) => {
                    eval_pending += 1;
                }
                other => panic!("unexpected eval support for {}: {other:?}", contract.name),
            }
            match aot_support(contract) {
                BackendSupport::Implemented(BackendImplementation::Registry) => {
                    aot_registry += 1;
                }
                BackendSupport::Implemented(_) => aot_external += 1,
                other => panic!("unexpected AOT support for {}: {other:?}", contract.name),
            }
        }

        // The thirty-five prelude-provided `curl_*` contracts are published only
        // with the `curl` feature; see `crate::catalog_curl`'s module doc.
        let curl_surface = if cfg!(feature = "curl") { 35 } else { 0 };
        // The shared INI helper is internal but participates in both runtime registries.
        // The sixty-four `xml_*` / `xmlwriter_*` contracts, which eval binds
        // through forwarding homes (see `eval_support`), the twenty-four `tidy_*`
        // contracts, which forward to the compiled tidy prelude, and the fifty-one
        // `gmp_*` contracts, which forward to the compiled GMP prelude helpers.
        // Plus the four `ptr_read_f32`/`ptr_write_f32`/`ptr_read_f64`/`ptr_write_f64`
        // raw-memory builtins and `buffer_ptr`, bound in eval through their own registry homes.
        // The tokenizer location helper also uses the shared runtime registry.
        // Five native heap metric bindings share the boxed runtime dispatcher.
        // The seven additional ctype contracts join the eval registry, the locale
        // prelude exposes setlocale/nl_langinfo through forwarding eval homes,
        // `preg_grep`, `preg_last_error`, and `preg_last_error_msg` have eval homes,
        // the filter surface adds its seven forwarding homes, seven ext/posix bindings
        // run through the PCNTL interpreter adapter, the thirty-six `ftp_*` contracts
        // forward to the compiled ftp prelude, and so do the thirteen `readline*`
        // contracts (`readline` itself was already an eval registry builtin).
        // `str_getcsv()` adds its own eval home. The thirteen ext/hash functions beyond
        // the incremental four (key derivation, file and stream digests, `mhash*`) have
        // native eval homes.
        // The eleven ext/standard aliases forward to their targets through the alias hook.
        // `acosh`, `asinh`, `atanh`, `expm1`, `log1p` and `fpow` add six eval homes.
        assert_eq!(eval_registry, 997 + crate::catalog_pgsql::CONTRACTS.len() + curl_surface);
        // Both the sodium mutators and System V IPC resolve through native prelude declarations.
        assert_eq!(eval_native_prelude, 8 + crate::catalog_sysv::CONTRACTS.len());
        // 83 compiler-internal registry helpers plus the 17 `_`-prefixed helper functions the
        // image prelude declares for its own use, plus the ELEVEN
        // `__elephc_opcache_rt_*` runtime script-cache helpers this branch adds.
        //
        // Six REPORT on the cache: `_stat`, `_script_field` and `_script_path`, which the
        // injected `opcache_get_status()` body reads; `_blacklist_entry`, which
        // `opcache_get_configuration()` uses to list the resolved patterns; `_swap`, which
        // `ini_set()` uses to install a directive on the live cache; and `_reset`, which
        // `opcache_reset()` uses to schedule its restart.
        //
        // Five ACT on it, by path: `_is_cached`, `_discard`, `_soft_invalidate`, `_compile`
        // and `_in_file_cache`. They are what let the natively compiled bodies answer about
        // a dynamically included file, and about the on-disk cache, instead of only about
        // the manifest. `opcache_invalidate` needs TWO of them because php-src's predicate
        // differs by `$force` and the non-forced arm reads the cache's recorded mtime.
        //
        // None of the eleven is callable from eval'd code. Nor are the four internal aliases
        // the extension-hosting prelude calls (`__elephc_ptr_get`, `__elephc_zval_*`).
        // Also includes the SimpleXML allocation and diagnostic adapters,
        // `__elephc_reflection_class_build` / `__elephc_eval_reflection_class_build`, which
        // only compiled reflector getters call. The two internal libc setlocale helpers and
        // the internal nl_langinfo helper join the internal eval inventory, as does the
        // random prelude's `__elephc_call_strict_types` reader and the tokenizer prelude's
        // two line-aware diagnostic helpers, the internal memory limit setter, the
        // three compiled-pattern helpers the `preg_grep()` prelude calls, the internal
        // `parse_str()` query parser, the internal unserialize property store, the PHAR
        // validity probe, the internal `__elephc_str_zero` payload-wipe helper, and the
        // curl prelude's two handle helpers plus `__elephc_set_display_errors`. The proc
        // prelude's five resource helpers too, and `__elephc_ini_set_include_path`, which
        // only the injected ini wrappers call.
        assert_eq!(eval_internal, 172);
        // plus the PHP-visible prelude-provided and name-resolver-rewritten functions eval
        // does not reach (see `eval_support`); the ten deprecated `zip_*` procedures, `pack`,
        // the sodium procedures outside the eight by-reference mutators, and the five password
        // provider functions are part of that latter group. So are the version prelude's
        // `uniqid` and `get_debug_type`. `array_find_key` moved to the runtime bridge with the
        // other native ext/standard routines, so it no longer waits here with `array_find`.
        // The `ini_alter` alias of the injected `ini_set()` waits here too.
        assert_eq!(eval_pending, 616);
        // `array_change_key_case`, `array_find_key`, the eight keyed callback set operations,
        // the twenty-seven ext/standard string functions from `strrchr` to
        // `get_html_translation_table`, and `escapeshellarg` / `escapeshellcmd` run in eval on
        // their compiled runtime routine, and so do `error_get_last`, `error_clear_last` and `dl`,
        // and the six native ini configuration functions from `get_cfg_var` to
        // `set_include_path`.
        assert_eq!(eval_runtime_bridge, 48);
        assert_eq!(eval_runtime_bridge, EVAL_RUNTIME_BRIDGE.len());
        // The shared mbstring catalog adds sixty-four registry contracts, including
        // its internal INI helper, to the prior compiler registry surface; the eleven
        // `__elephc_opcache_rt_*` runtime script-cache helpers rolled through above add the rest.
        // The four float pointer builtins (`ptr_read_f32`, `ptr_write_f32`, `ptr_read_f64`,
        // `ptr_write_f64`) and `buffer_ptr` are ordinary registry builtins on both backends.
        // The tokenizer location helper is a typed ordinary registry operation.
        // Five native heap metric operations use the ordinary AOT registry, and so do the four
        // internal aliases the extension-hosting prelude calls.
        // The PHP 8.5 array value-edge pair adds two AOT-only registry entries, and the
        // compiled and eval `ReflectionClass` builder calls two more. The seven ctype
        // contracts, two internal setlocale helpers, the internal nl_langinfo helper, and
        // the random prelude's `__elephc_call_strict_types` reader join the AOT registry,
        // with two line-aware tokenizer helpers, two PCRE error readers,
        // `__elephc_set_memory_limit`, the `preg_grep()` prelude's three internal
        // compiled-pattern helpers, the internal `parse_str()` query parser, the internal
        // unserialize property store and PHAR validity probe, the seven ext/posix bridge
        // builtins as ordinary PCNTL registry operations, `__elephc_str_zero`, the
        // curl prelude's two handle helpers plus `__elephc_set_display_errors`,
        // `str_getcsv()`, the 13 readline* functions and the Intl catalog. Ten ext/standard aliases
        // are ordinary registry builtins sharing their target's semantics, and `acosh`,
        // `asinh`, `atanh`, `expm1`, `log1p` and `fpow` are six more, then `array_find_key`.
        // `array_change_key_case`, the eight keyed callback set operations and the
        // twenty-seven ext/standard string functions from `strrchr` to
        // `get_html_translation_table` are registry builtins on native runtime helpers, and
        // so are `escapeshellarg`, `escapeshellcmd`, `str_rot13`, `stristr`, `strpbrk`,
        // `error_get_last`, `error_clear_last` and `dl`, the six native ini configuration
        // functions from `get_cfg_var` to `set_include_path`, and the internal
        // `__elephc_ini_set_include_path` setter.
        assert_eq!(aot_registry, 1109);
        // Compiler transforms, constructs, dedicated syntax, preludes (now including
        // `preg_grep`, the filter surface, `pack`, the sodium and password surfaces,
        // the ten deprecated `zip_*` procedures, the 36 `ftp_*` functions, the 13
        // `readline*` functions, the Intl prelude and the ext/sysv prelude), and
        // name-resolver rewrites remain outside the ordinary AOT registry. The two
        // PHP-visible locale functions are also prelude-provided, and so are the version
        // prelude's `uniqid`, `get_debug_type` and `socket_set_timeout`.
        // +13: the ext/hash functions the hash prelude provides beyond the incremental four.
        // -4: `strspn`, `strcspn`, `strrchr` and `substr_compare` are registry builtins now.
        // +1: `ini_alter`, the ini prelude's alias of the injected `ini_set()`.
        // +20: the gz/zlib prelude contracts and `dir` added by this branch.
        assert_eq!(aot_external, 855 + crate::catalog_sysv::CONTRACTS.len() + curl_surface);
    }

    /// Verifies representative exceptional routes are attached to their contracts.
    #[test]
    fn exceptional_backend_routes_are_explicit() {
        assert_eq!(
            aot_support(lookup("hash_init").expect("hash_init contract")),
            BackendSupport::Implemented(BackendImplementation::Prelude)
        );
        assert_eq!(
            aot_support(lookup("get_object_vars").expect("get_object_vars contract")),
            BackendSupport::Implemented(BackendImplementation::Registry)
        );
        assert_eq!(
            eval_support(lookup("array_all").expect("array_all contract")),
            BackendSupport::Unsupported(UnsupportedReason::EvalImplementationPending)
        );
    }

    /// Verifies the bridge list is sorted, unique, and names only ordinary registry functions.
    #[test]
    fn runtime_bridge_names_are_sorted_registry_functions() {
        assert!(EVAL_RUNTIME_BRIDGE.windows(2).all(|pair| pair[0] < pair[1]));
        for name in eval_runtime_bridge_names() {
            let contract = lookup(name).unwrap_or_else(|| panic!("{name} has no contract"));
            assert!(!contract.internal, "{name} must be PHP-visible");
            assert_eq!(
                aot_support(contract),
                BackendSupport::Implemented(BackendImplementation::Registry),
                "{name} must be an ordinary registry builtin"
            );
            assert_eq!(
                eval_support(contract),
                BackendSupport::Implemented(BackendImplementation::RuntimeBridge),
                "{name} must have a runtime-bridge eval route"
            );
            assert!(eval_execution(contract).is_none(), "{name} has no interpreter binding");
        }
    }

    /// Verifies runtime-only, hybrid, and interpreter adapter routes cover all eval bindings.
    #[test]
    fn every_eval_binding_has_a_documented_execution_route() {
        let mut shared_runtime = 0;
        let mut hybrid_adapter = 0;
        let mut interpreter_adapter = 0;
        let mut unsupported = 0;

        for contract in contracts() {
            match eval_execution(contract) {
                Some(EvalExecution::SharedRuntime(_)) => shared_runtime += 1,
                Some(EvalExecution::Adapter {
                    runtime_builtin: Some(_),
                    reason: EvalAdapterReason::AdditionalSignatureSemantics,
                }) => hybrid_adapter += 1,
                Some(EvalExecution::Adapter {
                    runtime_builtin: None,
                    ..
                }) => interpreter_adapter += 1,
                Some(other) => panic!("invalid eval execution for {}: {other:?}", contract.name),
                None => unsupported += 1,
            }
        }

        let curl_surface = if cfg!(feature = "curl") { 35 } else { 0 };
        // Includes the internal tokenizer ParseError location operation.
        // Includes the five native heap metric operations.
        assert_eq!(shared_runtime, 91);
        // Heap usage queries keep a TypeError adapter for non-scalar flags.
        assert_eq!(hybrid_adapter, 4);
        // Includes the four float pointer builtins and `buffer_ptr`, which eval runs through
        // interpreter adapters, plus the GMP, SimpleXML, tidy, ctype, locale, filter, and ftp
        // forwarding homes, plus the `preg_grep` / `preg_last_error*` eval homes, plus the
        // readline forwarding homes. The seven ext/posix bridge builtins are served by the
        // PCNTL adapter. `str_getcsv()` runs through its interpreter adapter home.
        // The thirteen ext/hash functions added with key derivation, file digests and
        // `mhash*` run through interpreter adapters on the crypto bridge.
        // The eleven ext/standard aliases run through the forwarding alias adapter, and the
        // six libm functions (`acosh` ... `fpow`) through their own adapters.
        assert_eq!(interpreter_adapter, 910 + crate::catalog_pgsql::CONTRACTS.len() + crate::catalog_sysv::CONTRACTS.len() + curl_surface);
        // Includes the eleven `__elephc_opcache_rt_*` helpers: they lower to an eval-bridge
        // call from AOT code and have no eval execution route of their own. So do the four
        // internal aliases the extension-hosting prelude calls, the two setlocale helpers,
        // the internal nl_langinfo helper, the random prelude's
        // `__elephc_call_strict_types` reader, the tokenizer prelude's two line-aware
        // diagnostic helpers, `__elephc_set_memory_limit`, the `preg_grep()` prelude's
        // three internal compiled-pattern helpers, the internal `parse_str()` parser, the
        // internal unserialize property store and PHAR validity probe, the ten deprecated
        // `zip_*` procedures and `pack`, whose eval implementations do not exist, the sodium
        // procedures outside the eight mutators, the five password provider functions, and
        // the five `proc_*` functions with their five internal resource helpers.
        // The curl prelude's two internal handle helpers and `__elephc_set_display_errors`
        // have no eval execution route either. Nor do `uniqid`, `get_debug_type` and
        // `array_find_key`, nor `array_change_key_case`, the eight keyed callback set
        // operations, the twenty-seven ext/standard string functions from `strrchr` to
        // `get_html_translation_table`, `escapeshellarg` / `escapeshellcmd`, nor
        // `error_get_last`, `error_clear_last` and `dl`, nor `register_shutdown_function`.
        // Nor do the six native ini configuration functions from `get_cfg_var` to
        // `set_include_path`, the `ini_alter` prelude alias and the internal
        // `__elephc_ini_set_include_path` setter.
        // +24: the twenty gz/dir prelude contracts, the two http response-header
        // contracts, and the two internal registry helpers this branch adds have no route.
        assert_eq!(unsupported, 836);
        assert_eq!(
            eval_execution(lookup("strval").expect("strval contract")),
            Some(EvalExecution::Adapter {
                runtime_builtin: None,
                reason: EvalAdapterReason::DynamicObjectCoercion,
            })
        );
    }
}
