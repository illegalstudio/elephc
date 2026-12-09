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
    /// PHP-visible Magician implementation whose AOT counterpart has not landed.
    ///
    /// The mirror of `EvalImplementationPending`. The interpreter can grow a surface the compiler
    /// has no machinery for at all -- `declare(ticks=N)` needs a per-statement hook the AOT
    /// backend does not emit -- and the registry gate demands that every `Function` contract have
    /// an AOT binding, so the absence has to be declared rather than left to panic.
    AotImplementationPending,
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
    if is_aot_implementation_pending(contract.id) {
        return BackendSupport::Unsupported(UnsupportedReason::AotImplementationPending);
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

/// Prelude-provided surfaces outside `ext/curl` that Magician binds with its own eval homes.
///
/// Every entry is a prelude surface INTERPRETED CODE CANNOT REACH: a compiler prelude is injected
/// into the compiled program, and an `eval()` fragment never runs through it. Each therefore has
/// a real interpreter implementation rather than a forward. The list grew from three surfaces
/// (`var_export`, which Symfony's interpreted routing dumper calls, `levenshtein` and `file`)
/// to the families below, each with its interpreter home under `interpreter::builtins`:
/// `sodium_crypto_box_*` (Symfony's `SodiumVault` calls `elephc_crypto::sodium` directly),
/// the `array_*` comparator and edge helpers, `password_*`, `proc_*`, `preg_filter`,
/// `preg_replace_callback_array`, `strtok`, `parse_str`, `version_compare` and the rest, plus the
/// locale prelude's `setlocale` and `nl_langinfo` (forwarding eval homes).
/// Leaving one out is not a quiet loss of coverage —
/// `spec.rs` asserts every binding has an execution route, so the interpreter aborts at startup.
const EVAL_IMPLEMENTED_PRELUDE_SURFACES: &[&str] = &[
    "addcslashes",
    "array_change_key_case",
    "array_diff_uassoc",
    "array_diff_ukey",
    "array_find_key",
    "array_first",
    "array_intersect_uassoc",
    "array_intersect_ukey",
    "array_last",
    "array_udiff_assoc",
    "array_udiff_uassoc",
    "array_uintersect_assoc",
    "array_uintersect_uassoc",
    "file",
    "finfo_buffer",
    "finfo_close",
    "finfo_file",
    "finfo_open",
    "finfo_set_flags",
    "hash_copy",
    "hash_final",
    "hash_init",
    "hash_hkdf",
    "hash_hmac_algos",
    "hash_hmac_file",
    "hash_pbkdf2",
    "hash_update",
    "hash_update_file",
    "hash_update_stream",
    "levenshtein",
    "md5_file",
    "mhash",
    "mhash_count",
    "mhash_get_block_size",
    "mhash_get_hash_name",
    "mhash_keygen_s2k",
    "sha1_file",
    "nl_langinfo",
    "mime_content_type",
    "parse_ini_file",
    "parse_ini_string",
    "parse_str",
    "password_algos",
    "password_get_info",
    "password_hash",
    "password_needs_rehash",
    "password_verify",
    "proc_close",
    "proc_get_status",
    "proc_nice",
    "proc_open",
    "proc_terminate",
    "preg_filter",
    "preg_grep",
    "preg_replace_callback_array",
    "setlocale",
    "sodium_crypto_box_keypair",
    "sodium_crypto_box_publickey",
    "sodium_crypto_box_seal",
    "sodium_crypto_box_seal_open",
    "strtok",
    "token_get_all",
    "token_name",
    "var_export",
    "version_compare",
    "socket_set_timeout",
    "zend_version",
];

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
        // `headers_sent` joins them for its two by-reference out-parameters, which the boxed-cell
        // ABI cannot carry: the no-argument form is the shared helper, the others an adapter.
        // `serialize` / `unserialize` never take the shared helper from eval: an object of an
        // eval-declared class (its `__serialize`, `__sleep`, `Serializable`, back-references and
        // hydration) exists only in the interpreter, which the compiled runtime helper cannot see.
        if matches!(runtime_builtin, RuntimeBuiltinId::Serialize | RuntimeBuiltinId::Unserialize) {
            return Some(EvalExecution::Adapter {
                runtime_builtin: None,
                reason: EvalAdapterReason::DynamicObjectCoercion,
            });
        }
        return Some(if matches!(
            runtime_builtin,
            RuntimeBuiltinId::Intval | RuntimeBuiltinId::Round | RuntimeBuiltinId::HeadersSent
                | RuntimeBuiltinId::MemoryGetUsage | RuntimeBuiltinId::MemoryGetPeakUsage
                | RuntimeBuiltinId::Header | RuntimeBuiltinId::HttpResponseCode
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

/// Returns whether a function contract is intentionally available only in Magician.
fn is_aot_implementation_pending(id: BuiltinId) -> bool {
    AOT_IMPLEMENTATION_PENDING
        .iter()
        .any(|name| id == BuiltinId::from_canonical_name(name))
}

/// PHP-visible Magician contracts with no AOT implementation yet.
///
/// Empty after merging main's compiled `declare(ticks=N)` lowering: `register_tick_function`
/// and `unregister_tick_function` have registry bindings on both backends.
const AOT_IMPLEMENTATION_PENDING: &[&str] = &[];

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
    "assert",
    "assert_options",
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
    "set_time_limit",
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
///
/// EVERY NAME HERE IS A LATENT WORKER-KILLER, not a cosmetic gap. A call that compiles and runs
/// in AOT code is an UNCATCHABLE `call to undefined function` the moment the same call is reached
/// through an `eval()` fragment — which under `--web` means the worker dies before it flushes and
/// the client sees an empty reply, not an error page. That is exactly how `memory_get_usage()`
/// blanked every route of the Symfony example in its default environment.
///
/// Measured against the Symfony example's `vendor/` (call sites intersected with the files a real
/// request actually loads, via `get_included_files()`), these are reached on the served request
/// path: `array_is_list` (12 sites), `unpack` (11), `array_key_first` (7), `array_key_last` (5),
/// `header_remove` (2); and on the dev/debug path: `setlocale` (4), `dechex` (2). `join` was on
/// that list too and is now bound, because it is php's documented alias of `implode` and the
/// implementation already existed. `header_remove` is bound too now, through the shared runtime
/// builtin that edits the same web bridge list the compiled `header()` fills.
const EVAL_IMPLEMENTATION_PENDING: &[&str] = &[
    "array_multisort",
    "debug_zval_dump",
    // getopt() writes `$rest_index` through a by-reference output Magician cannot bind yet.
    "getopt",
    // `register_shutdown_function` is AOT-only: its compiled lowering owns the shutdown list.
    "register_shutdown_function",
    "zval_free",
    "zval_pack",
    "zval_type",
    "zval_unpack",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{contracts, lookup};

    // Gates on the backend partition. Floors and the ceiling move only when a change
    // deliberately removes surface or adds eval debt: a change that just adds builtins
    // edits none of them, so sibling Pull Requests never collide here. All four hold
    // without the `curl` feature, which only adds eval-bound contracts.

    /// Fewest ordinary AOT registry builtins the catalog may declare.
    const AOT_REGISTRY_FLOOR: usize = 1106;
    /// Fewest contracts eval may bind through its own registry.
    const EVAL_REGISTRY_FLOOR: usize = 1118;
    /// Fewest eval bindings that may run on the shared boxed-runtime dispatcher.
    const SHARED_RUNTIME_FLOOR: usize = 91;
    /// Most PHP-visible contracts that may lack an eval implementation.
    const EVAL_PENDING_CEILING: usize = 598;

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
        let mut aot_unsupported = 0;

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
                BackendSupport::Unsupported(UnsupportedReason::AotImplementationPending) => {
                    aot_unsupported += 1;
                }
                other => panic!("unexpected AOT support for {}: {other:?}", contract.name),
            }
        }

        // Every contract landed in exactly one bucket per backend: an unexpected route
        // panics above. The totals below are cross-checks between independent sources, not
        // snapshots, so a change that adds builtins does not edit them.
        assert_eq!(eval_runtime_bridge, EVAL_RUNTIME_BRIDGE.len());
        assert_eq!(
            aot_registry + aot_external + aot_unsupported,
            contracts().len()
        );
        // The two tick registrars are implemented on both backends after merging main's
        // compiled lowering with the branch's eval homes.
        assert_eq!(aot_unsupported, 0);
        assert_eq!(
            eval_registry + eval_native_prelude + eval_runtime_bridge + eval_internal + eval_pending,
            contracts().len()
        );
        // The ordinary registries are the surface both backends actually bind.
        assert!(aot_registry >= AOT_REGISTRY_FLOOR, "AOT registry shrank to {aot_registry}");
        assert!(eval_registry >= EVAL_REGISTRY_FLOOR, "eval registry shrank to {eval_registry}");
        // PHP-visible contracts eval cannot run are debt. Adding one is a decision, so the
        // change that does it raises the ceiling; everything else leaves it alone.
        assert!(
            eval_pending <= EVAL_PENDING_CEILING,
            "{eval_pending} PHP-visible contracts have no eval implementation, above the \
             ceiling of {EVAL_PENDING_CEILING}: give the new builtin an eval home, or raise \
             EVAL_PENDING_CEILING in this change if the gap is intended"
        );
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
            eval_support(lookup("array_multisort").expect("array_multisort contract")),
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
                BackendSupport::Implemented(BackendImplementation::RuntimeBridge)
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

        // An execution route exists exactly for the contracts eval binds itself (registry
        // or native prelude); runtime-bridge, internal and pending contracts have none.
        let mut bound = 0;
        for contract in contracts() {
            if matches!(
                eval_support(contract),
                BackendSupport::Implemented(
                    BackendImplementation::Registry | BackendImplementation::Prelude
                )
            ) {
                bound += 1;
            }
        }
        assert_eq!(shared_runtime + hybrid_adapter + interpreter_adapter, bound);
        assert_eq!(unsupported, contracts().len() - bound);
        // Shared runtime helpers are the route new eval bindings should prefer.
        assert!(shared_runtime >= SHARED_RUNTIME_FLOOR, "shared runtime routes shrank to {shared_runtime}");
        assert_eq!(
            eval_execution(lookup("strval").expect("strval contract")),
            Some(EvalExecution::Adapter {
                runtime_builtin: None,
                reason: EvalAdapterReason::DynamicObjectCoercion,
            })
        );
    }
}
