//! Purpose:
//! Derives the runtime helper families a compiled program can reference.
//! Keeps runtime object generation aligned with user assembly so optional
//! helper groups do not force unrelated native link dependencies.
//!
//! Called from:
//! - `crate::pipeline::compile()` before runtime-cache preparation.
//! - `crate::cli::capability_report` for the native packages a forced capability needs.
//!
//! Key details:
//! - Direct `preg_*` calls and emitted regex iterator classes both enable regex
//!   helpers because generated SPL methods can call them.
//! - Lowered mbstring calls enable the shared encoding bridge. Dynamic eval uses
//!   the same archive, so settings and caches have a single owner.
//! - Emitted stream/archive classes enable PHAR bridge libraries because their
//!   generated methods route dynamic paths through `__rt_*_maybe_phar` helpers.
//! - The dynamic builtin dispatcher (descriptor invoker) emits per-builtin
//!   wrappers — including md5/sha1/hash — that reference the `elephc_crypto`
//!   staticlib, so its detection forces that crate to link.
//! - `eval()` keeps the dynamic bridge feature separate from scope-only helpers
//!   so AOT fragments can shed bridge-only runtime/link dependencies incrementally.

use crate::names::php_symbol_key;
use crate::parser::ast::{
    CallableTarget, Expr, ExprKind, InstanceOfTarget, Program, StaticReceiver, Stmt, StmtKind,
};
use crate::types::ClassInfo;

use super::program_usage::collect_required_class_names;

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
    /// True when non-literal constant or enum queries need no-interpreter tables.
    pub const_introspection: bool,
    /// True when non-literal class/interface/trait queries need no-interpreter tables.
    pub class_introspection: bool,
    /// True when dynamic class relation queries need per-class payload tables.
    pub class_relation_introspection: bool,
    /// True when dynamic class-member queries need method/property payload tables.
    pub class_methods_introspection: bool,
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
    /// True when the program compiles the PHP function `__elephc_diag_render`, the entry
    /// `__rt_diag_warning` uses to offer an engine-raised diagnostic to a `set_error_handler`
    /// callback before displaying it.
    ///
    /// Gated because the call is a HARD REFERENCE from the runtime object to a symbol only the
    /// program object defines: a binary compiled without the dispatch prelude (every non-`--web`
    /// build today) would fail to link. When false, `__rt_diag_warning` keeps its original
    /// shape — suppression depth, then `write(2)` — and no diagnostic buffer is emitted.
    pub diag_user_handler: bool,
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
    /// True when the program can hold a user stream context, i.e. when its EIR calls
    /// `RuntimeFnId::StreamContextCreate` — the only producer of resource kind 10 whose payload
    /// is a heap record. Scope cleanup frees that record through `__rt_stream_context_free`.
    pub stream_context_resource: bool,
}

/// Every `RuntimeFeatures` field is a `bool`, so the struct is exactly one byte per feature and
/// `size_of` counts its fields. Tying that count to `RuntimeFeatures::CACHE_KEY_BIT_COUNT` is what
/// makes "every feature reaches the runtime cache key" true BY CONSTRUCTION rather than by a
/// hand-kept list: a feature added to the struct fails this assertion until it is given a bit in
/// `cache_key_bits` and a variant in `single_feature_variants`.
const _: () = assert!(
    std::mem::size_of::<RuntimeFeatures>() == RuntimeFeatures::CACHE_KEY_BIT_COUNT as usize,
    "every RuntimeFeatures field must own a cache-key bit",
);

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
            // The four introspection switches gate emission in
            // `codegen_support::runtime::emitters` exactly the way `regex` does, but were absent
            // from this key: a program that needs `__rt_class_exists` and one that does not named
            // the SAME cache entry, so whichever compiled first published its runtime object and
            // the other one linked it. Missing symbol or dead weight depending on which way round
            // the cache was filled.
            | ((self.const_introspection as u64) << 12)
            | ((self.class_introspection as u64) << 13)
            | ((self.class_relation_introspection as u64) << 14)
            | ((self.class_methods_introspection as u64) << 15)
            | ((self.diag_user_handler as u64) << 16)
            // Main's switches, numbered after ours so no existing bit moves.
            | ((self.handler_state as u64) << 17)
            | ((self.object_clone as u64) << 18)
            | ((self.mbregex as u64) << 19)
            | ((self.mbstring_mime as u64) << 20)
            | ((self.native_reference_validation as u64) << 21)
            | ((self.filter as u64) << 22)
            | ((self.addcslashes as u64) << 23)
            | ((self.user_stream_wrapper as u64) << 24)
            | ((self.stream_context_resource as u64) << 25)
            // Main's later switches, numbered after the ones above so no existing bit moves.
            | ((self.sodium as u64) << 26)
            | ((self.pgsql_legacy_resources as u64) << 27)
            | ((self.ffi as u64) << 28)
            | ((self.mb_case as u64) << 29)
    }

    /// Number of feature bits `cache_key_bits` packs, which is also the number of fields.
    ///
    /// `runtime_cache::identity` puts the relocation and library-boundary modes in bits 62/63,
    /// so appending features here stays free until bit 62.
    pub const CACHE_KEY_BIT_COUNT: u32 = 30;

    /// Returns one variant per field, each with exactly that field set and every other clear.
    ///
    /// The list cannot silently fall behind the struct: its length is `CACHE_KEY_BIT_COUNT`,
    /// which the assertion below pins to `size_of::<RuntimeFeatures>()`. Every field is a
    /// `bool`, so the struct is one byte per feature and its size IS its field count — adding a
    /// feature fails the build until it is given a bit in `cache_key_bits` and a variant here.
    #[cfg(test)]
    pub(crate) fn single_feature_variants(
    ) -> [(&'static str, Self); Self::CACHE_KEY_BIT_COUNT as usize] {
        [
            ("regex", Self { regex: true, ..Self::none() }),
            ("mbstring", Self { mbstring: true, ..Self::none() }),
            ("phar_archive", Self { phar_archive: true, ..Self::none() }),
            ("descriptor_invoker", Self { descriptor_invoker: true, ..Self::none() }),
            ("eval_bridge", Self { eval_bridge: true, ..Self::none() }),
            ("eval_scope", Self { eval_scope: true, ..Self::none() }),
            ("web", Self { web: true, ..Self::none() }),
            ("pdo_udf", Self { pdo_udf: true, ..Self::none() }),
            ("fiber", Self { fiber: true, ..Self::none() }),
            ("generator", Self { generator: true, ..Self::none() }),
            ("popen_resource", Self { popen_resource: true, ..Self::none() }),
            ("directory_resource", Self { directory_resource: true, ..Self::none() }),
            ("const_introspection", Self { const_introspection: true, ..Self::none() }),
            ("class_introspection", Self { class_introspection: true, ..Self::none() }),
            (
                "class_relation_introspection",
                Self { class_relation_introspection: true, ..Self::none() },
            ),
            (
                "class_methods_introspection",
                Self { class_methods_introspection: true, ..Self::none() },
            ),
            ("diag_user_handler", Self { diag_user_handler: true, ..Self::none() }),
            ("mbregex", Self { mbregex: true, ..Self::none() }),
            ("mbstring_mime", Self { mbstring_mime: true, ..Self::none() }),
            ("handler_state", Self { handler_state: true, ..Self::none() }),
            ("object_clone", Self { object_clone: true, ..Self::none() }),
            (
                "native_reference_validation",
                Self { native_reference_validation: true, ..Self::none() },
            ),
            ("filter", Self { filter: true, ..Self::none() }),
            ("addcslashes", Self { addcslashes: true, ..Self::none() }),
            ("user_stream_wrapper", Self { user_stream_wrapper: true, ..Self::none() }),
            ("stream_context_resource", Self { stream_context_resource: true, ..Self::none() }),
            ("sodium", Self { sodium: true, ..Self::none() }),
            ("pgsql_legacy_resources", Self { pgsql_legacy_resources: true, ..Self::none() }),
            ("ffi", Self { ffi: true, ..Self::none() }),
            ("mb_case", Self { mb_case: true, ..Self::none() }),
        ]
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
            const_introspection: false,
            class_introspection: false,
            class_relation_introspection: false,
            class_methods_introspection: false,
            pdo_udf: false,
            fiber: false,
            generator: false,
            popen_resource: false,
            pgsql_legacy_resources: false,
            directory_resource: false,
            diag_user_handler: false,
            handler_state: false,
            object_clone: false,
            native_reference_validation: false,
            filter: false,
            addcslashes: false,
            user_stream_wrapper: false,
            ffi: false,
            mb_case: false,
            stream_context_resource: false,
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
            const_introspection: true,
            class_introspection: true,
            class_relation_introspection: true,
            class_methods_introspection: true,
            pdo_udf: true,
            fiber: true,
            generator: true,
            popen_resource: true,
            pgsql_legacy_resources: true,
            directory_resource: true,
            diag_user_handler: true,
            handler_state: true,
            object_clone: true,
            native_reference_validation: true,
            filter: true,
            addcslashes: true,
            user_stream_wrapper: true,
            ffi: true,
            mb_case: true,
            stream_context_resource: true,
        }
    }
}

/// Returns the optional runtime features referenced by the given optimized program.
#[cfg(test)]
fn runtime_features_for_program(program: &Program) -> RuntimeFeatures {
    runtime_features_for_program_and_classes_opt(program, None)
}

/// Returns optional runtime features referenced by the program and emitted class metadata.
pub fn runtime_features_for_program_and_classes(
    program: &Program,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> RuntimeFeatures {
    runtime_features_for_program_and_classes_opt(program, Some(classes))
}

/// Turns on the runtime features a `--with-<flag>` capability forces.
///
/// Dynamic source is opaque to AOT feature detection, so these flags enable the
/// runtime families and their native requirements explicitly: `regex` the PCRE2
/// runtime (which eval setup then registers with Magician), and `mbstring` the
/// multibyte, `mb_ereg*`, and MIME families. Bridge-only flags change nothing
/// here. The backend applies this to compiled programs and `--print-capabilities`
/// applies it to report each flag's managed native packages.
pub fn force_runtime_features_for_flag(features: &mut RuntimeFeatures, flag: &str) {
    match flag {
        "regex" => features.regex = true,
        "mbstring" => {
            features.mbstring = true;
            features.mbregex = true;
            features.mbstring_mime = true;
        }
        _ => {}
    }
}

/// Returns typed final-link requirements for the selected optional runtime features.
pub fn link_requirements_for_runtime_features(features: RuntimeFeatures) -> Vec<LinkRequirement> {
    let mut requirements = Vec::new();
    if features.regex || features.mbstring_mime {
        requirements.push(LinkRequirement::NativePackage("pcre2"));
    }
    if features.mbregex { requirements.push(LinkRequirement::NativePackage("oniguruma")); }
    if features.phar_archive {
        if !features.eval_bridge {
            // Magician already embeds the PHAR implementation. Adding the standalone
            // archive beside it duplicates the exported C ABI symbols on macOS.
            requirements.push(LinkRequirement::Bridge("elephc_phar"));
        }
        requirements.push(LinkRequirement::SystemLibrary("z".to_string()));
        requirements.push(LinkRequirement::SystemLibrary("bz2".to_string()));
    }
    if features.descriptor_invoker && !features.eval_bridge {
        // The dynamic builtin dispatcher emits md5/sha1/hash wrappers that reference
        // `elephc_crypto_hash`; force the crate to link when Magician is absent. The
        // Magician staticlib already carries its crypto dependency, and adding the
        // standalone archive beside it produces duplicate C exports on macOS.
        requirements.push(LinkRequirement::Bridge("elephc_crypto"));
    }
    if features.descriptor_invoker && !features.phar_archive {
        // The same dispatcher also wraps the stream builtins, and `fopen`/`file_put_contents`
        // publish the PHAR bridge entry points so a `phar://` URL resolves at run time. Their
        // libraries were only requested when the program NAMED one of those builtins, so a
        // program that merely reaches them through a descriptor — `$container->getService(...)`
        // stored in a `\Closure` property and invoked, which is how Symfony's generated container
        // works — emitted the references and then failed to link with undefined
        // `_elephc_phar_*`, `_inflate*` and `_BZ2_*`. `phar_archive` covers the named case and
        // pushes the identical set, so this arm only fills the gap it leaves.
        if !features.eval_bridge {
            // Magician already embeds the PHAR implementation; a standalone archive beside it
            // duplicates the exported C ABI symbols on macOS.
            requirements.push(LinkRequirement::Bridge("elephc_phar"));
        }
        requirements.push(LinkRequirement::SystemLibrary("z".to_string()));
        requirements.push(LinkRequirement::SystemLibrary("bz2".to_string()));
    }
    if features.eval_bridge {
        // The interpreter remains an ordinary table-driven Elephc bridge. Its BCMath
        // registry calls the standalone C ABI so AOT and eval share one process scale
        // instead of embedding a second staticlib copy. Keep bcmath after magician so
        // eval-only links resolve the archive's newly introduced references.
        // Regex is a separate optional capability registered only when enabled.
        requirements.push(LinkRequirement::Bridge("elephc_magician"));
        requirements.push(LinkRequirement::Bridge("elephc_bcmath"));
        // The eval catalog registers the callable wrapper of every runtime-bridge builtin,
        // and a wrapper references the bridge its builtin calls (`str_shuffle` and the
        // Mt19937 state) whether or not the AOT source names that builtin.
        for library in crate::builtins::registry::eval_runtime_bridge_libraries() {
            requirements.push(LinkRequirement::Bridge(library));
        }
    }
    if features.native_reference_validation {
        requirements.push(LinkRequirement::Bridge("elephc_reference"));
    }
    if features.mbstring || features.mbregex || features.eval_bridge {
        requirements.push(LinkRequirement::Bridge("elephc_mbstring"));
    }
    requirements
}

/// Builds the optional runtime feature set, using class metadata when codegen has it.
fn runtime_features_for_program_and_classes_opt(
    program: &Program,
    classes: Option<&crate::fast_hash::FastMap<String, ClassInfo>>,
) -> RuntimeFeatures {
    let mut features = RuntimeFeatures::none();
    features.regex = program_requires_regex(program, classes)
        || filter_default_selects_regexp();
    features.phar_archive = class_emission_can_reference_phar_archive(program, classes);
    features.descriptor_invoker = program_requires_descriptor_invoker(program);
    features
}

/// Returns true when the configured `filter.default` selects `validate_regexp`.
fn filter_default_selects_regexp() -> bool {
    let overrides = crate::codegen_support::ini_overrides();
    crate::filter_prelude::request::config_from_overrides(&overrides).name == "validate_regexp"
        || overrides.iter().any(|(name, value)| {
            name == "filter.default"
                && value.trim().parse::<i64>().ok() == Some(272)
        })
}

/// Returns true when user code or emitted builtin class methods can call regex helpers.
fn program_requires_regex(program: &Program, classes: Option<&crate::fast_hash::FastMap<String, ClassInfo>>) -> bool {
    body_has_regex_call(program) || class_emission_can_reference_regex(program, classes)
}

/// Returns true when class method emission can reference RegexIterator methods.
fn class_emission_can_reference_regex(
    program: &Program,
    classes: Option<&crate::fast_hash::FastMap<String, ClassInfo>>,
) -> bool {
    match classes {
        Some(classes) => emitted_classes_include_regex_iterators(program, classes),
        None => required_classes_include_regex_iterators(program),
    }
}

/// Returns true when the actual emitted class set includes regex iterator classes.
fn emitted_classes_include_regex_iterators(
    program: &Program,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> bool {
    super::collect_emitted_class_names(program, classes)
        .iter()
        .any(|name| is_regex_iterator_name(name))
}

/// Returns true when required class metadata includes regex iterator classes.
fn required_classes_include_regex_iterators(program: &Program) -> bool {
    collect_required_class_names(program)
        .iter()
        .any(|name| is_regex_iterator_name(name))
}

/// Returns true when a canonical class name denotes a regex iterator class.
pub(crate) fn is_regex_iterator_name(name: &str) -> bool {
    matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "regexiterator" | "recursiveregexiterator"
    )
}

/// Returns true when class method emission can reference PHAR bridge helpers.
fn class_emission_can_reference_phar_archive(
    program: &Program,
    classes: Option<&crate::fast_hash::FastMap<String, ClassInfo>>,
) -> bool {
    match classes {
        Some(classes) => emitted_classes_include_phar_archive_helpers(program, classes),
        None => required_classes_include_phar_archive_helpers(program),
    }
}

/// Returns true when the actual emitted class set includes stream/archive helpers.
fn emitted_classes_include_phar_archive_helpers(
    program: &Program,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
) -> bool {
    super::collect_emitted_class_names(program, classes)
        .iter()
        .any(|name| is_phar_archive_helper_class_name(name))
}

/// Returns true when required class metadata includes stream/archive helpers.
fn required_classes_include_phar_archive_helpers(program: &Program) -> bool {
    collect_required_class_names(program)
        .iter()
        .any(|name| is_phar_archive_helper_class_name(name))
}

/// Returns true when a class belongs to the optional PHAR bridge surface.
///
/// Those method bodies call `elephc_phar_*` entry points, so they may only be emitted when
/// `phar_archive` is enabled and the bridge is linked. `SplFileObject` and
/// `SplTempFileObject` are core SPL classes and stay available without the bridge.
pub(crate) fn is_phar_bridge_backed_class_name(name: &str) -> bool {
    matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "phar" | "phardata" | "pharfileinfo"
    )
}

/// Returns true when a class has generated methods that publish PHAR bridge pointers.
fn is_phar_archive_helper_class_name(name: &str) -> bool {
    is_phar_bridge_backed_class_name(name)
}

/// Returns true when a statement body contains a direct regex builtin call.
fn body_has_regex_call(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_has_regex_call)
}

/// Returns true when a statement contains a direct regex builtin call.
fn stmt_has_regex_call(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::Return(Some(expr))
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::PropertyAssign { value: expr, .. }
        | StmtKind::PropertyRefAssign { source: expr, .. }
        | StmtKind::PropertyArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. }
        | StmtKind::Include { path: expr, .. } => expr_has_regex_call(expr),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_has_regex_call(index) || expr_has_regex_call(value)
        }
        StmtKind::StaticPropertyElementRefAssign { index, source, .. } => {
            expr_has_regex_call(index) || expr_has_regex_call(source)
        }
        StmtKind::DynamicStaticPropertyWrite {
            property,
            index,
            value,
            ..
        } => {
            expr_has_regex_call(property)
                || index.as_ref().is_some_and(expr_has_regex_call)
                || expr_has_regex_call(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_has_regex_call(target) || expr_has_regex_call(value)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_has_regex_call(condition)
                || body_has_regex_call(then_body)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_has_regex_call(condition) || body_has_regex_call(body)
                })
                || else_body.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            body_has_regex_call(then_body) || else_body.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            expr_has_regex_call(condition) || body_has_regex_call(body)
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_has_regex_call)
                || condition.as_ref().is_some_and(expr_has_regex_call)
                || update.as_deref().is_some_and(stmt_has_regex_call)
                || body_has_regex_call(body)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_has_regex_call(array) || body_has_regex_call(body)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_has_regex_call(subject)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(expr_has_regex_call) || body_has_regex_call(body)
                })
                || default.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => body_has_regex_call(body),
        // The injected filter helpers pass the caller's filter id through variables;
        // scanning their bodies would turn every filter program into a PCRE2 user.
        // The public call site that reaches the helper is scanned instead.
        StmtKind::FunctionDecl { name, body, .. }
            if php_symbol_key(name.trim_start_matches('\\')).starts_with("__elephc_filter_") =>
        {
            false
        }
        StmtKind::FunctionDecl { body, .. } => body_has_regex_call(body),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. } => methods
            .iter()
            .any(|method| body_has_regex_call(&method.body)),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            body_has_regex_call(try_body)
                || catches.iter().any(|catch| body_has_regex_call(&catch.body))
                || finally_body.as_deref().is_some_and(body_has_regex_call)
        }
        StmtKind::Return(None)
        | StmtKind::RefAssign { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        | StmtKind::ClassLikeActivate { .. } => false,
    }
}

/// Returns true when an expression contains a direct regex builtin call.
fn expr_has_regex_call(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Runtime(runtime) => runtime.exprs().any(expr_has_regex_call),
        ExprKind::Reference(inner) => expr_has_regex_call(inner),
        // `IncludeValue` is a transient parser node fully expanded by the resolver;
        // it can never reach this pass.
        ExprKind::IncludeValue { .. } => {
            unreachable!("ExprKind::IncludeValue must be expanded by the resolver")
        }
        ExprKind::FunctionCall { name, args } => {
            is_regex_builtin_name(name.as_str())
                || regex_callback_dispatch_call(name.as_str(), args)
                || filter_call_selects_regexp(name.as_str(), args)
                || args.iter().any(expr_has_regex_call)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            expr_has_regex_call(left) || expr_has_regex_call(right)
        }
        ExprKind::InstanceOf { value, target } => {
            expr_has_regex_call(value)
                || match target {
                    InstanceOfTarget::Name(_) => false,
                    InstanceOfTarget::Generic(_) => false,
                    // A dynamic class target only reads its expression; the regex iterator
                    // classes stay out of the dynamic-lookup metadata unless regex is enabled.
                    InstanceOfTarget::Expr(target) => expr_has_regex_call(target),
                }
        }
        ExprKind::Negate(expr)
        | ExprKind::ArrayReference(expr)
        | ExprKind::Not(expr)
        | ExprKind::BitNot(expr)
        | ExprKind::Throw(expr)
        | ExprKind::Clone(expr)
        | ExprKind::ErrorSuppress(expr)
        | ExprKind::Print(expr)
        | ExprKind::Spread(expr)
        | ExprKind::Cast { expr, .. }
        | ExprKind::PtrCast { expr, .. }
        | ExprKind::YieldFrom(expr) => expr_has_regex_call(expr),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe {
            value,
            callable: default,
        } => expr_has_regex_call(value) || expr_has_regex_call(default),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            body_has_regex_call(prelude)
                || expr_has_regex_call(target)
                || expr_has_regex_call(value)
                || result_target.as_deref().is_some_and(expr_has_regex_call)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_has_regex_call),
        ExprKind::ArrayLiteralAssoc(items) => items
            .iter()
            .any(|(key, value)| expr_has_regex_call(key) || expr_has_regex_call(value)),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_has_regex_call),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_has_regex_call(subject)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(expr_has_regex_call) || expr_has_regex_call(value)
                })
                || default.as_deref().is_some_and(expr_has_regex_call)
        }
        ExprKind::ArrayAccess { array, index } => {
            expr_has_regex_call(array) || expr_has_regex_call(index)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            expr_has_regex_call(condition)
                || expr_has_regex_call(then_expr)
                || expr_has_regex_call(else_expr)
        }
        ExprKind::Closure { body, .. } => body_has_regex_call(body),
        ExprKind::NamedArg { value, .. } => expr_has_regex_call(value),
        ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => args.iter().any(expr_has_regex_call),
        ExprKind::NewDynamicObject {
            class_name,
            fallback_class,
            required_parent,
            args,
        } => {
            is_regex_iterator_name(fallback_class.as_str())
                || is_regex_iterator_name(required_parent.as_str())
                || expr_has_regex_call(class_name)
                || args.iter().any(expr_has_regex_call)
        }
        ExprKind::ExprCall { callee, args } => {
            expr_has_regex_call(callee) || args.iter().any(expr_has_regex_call)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_has_regex_call(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_has_regex_call(object) || expr_has_regex_call(property)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_has_regex_call(object) || args.iter().any(expr_has_regex_call)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_has_regex_call(object)
                || expr_has_regex_call(method)
                || args.iter().any(expr_has_regex_call)
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => {
            expr_has_regex_call(object)
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            is_regex_builtin_name(name.as_str())
        }
        ExprKind::FirstClassCallable(CallableTarget::StaticMethod { .. }) => false,
        ExprKind::ObjectClassName { object } => expr_has_regex_call(object),
        ExprKind::DynamicStaticPropertyAccess { property, .. } => expr_has_regex_call(property),
        ExprKind::StaticPropertyAccess { receiver, .. }
        | ExprKind::ClassConstant { receiver }
        | ExprKind::ScopedConstantAccess { receiver, .. } => {
            static_receiver_has_regex_call(receiver)
        }
        ExprKind::BufferNew { len, .. } => expr_has_regex_call(len),
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => expr_has_regex_call(receiver),
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(expr_has_regex_call)
                || value.as_deref().is_some_and(expr_has_regex_call)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_has_regex_call(name_expr) || args.iter().any(expr_has_regex_call)
        }
        // FILTER_VALIDATE_REGEXP selects the filter bridge's PCRE2 diagnostic path. The
        // constant is the only link-time marker the user program carries for it; the filter
        // switch itself uses the numeric id.
        ExprKind::ConstRef(name) => name
            .as_str()
            .trim_start_matches('\\')
            .eq_ignore_ascii_case("FILTER_VALIDATE_REGEXP"),
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::This
        | ExprKind::MagicConstant(_) => false,
    }
}

/// Returns true when a filter call can select `FILTER_VALIDATE_REGEXP`.
///
/// A literal filter id or a literal array specification is decided exactly. A computed id
/// (including `filter_id('validate_regexp')` and a runtime variable) is conservatively
/// treated as selecting the regexp filter, because the managed PCRE2 path is the only one
/// that matches php-src's byte-exact semantics. The filter prelude's own dispatch helper is
/// not a user selection: without a selecting call the bridge uses its negative stubs and
/// the Rust fallback, so a simple `FILTER_VALIDATE_INT` program never needs PCRE2.
fn filter_call_selects_regexp(name: &str, args: &[Expr]) -> bool {
    let name = php_symbol_key(name.trim_start_matches('\\'));
    match name.as_str() {
        "filter_var" | "__elephc_filter_var_strict" => {
            filter_argument_may_select_regexp(args.get(1))
        }
        "filter_input" | "__elephc_filter_input_strict" => {
            filter_argument_may_select_regexp(args.get(2))
        }
        "filter_var_array"
        | "filter_input_array"
        | "__elephc_filter_var_array_strict"
        | "__elephc_filter_input_array_strict" => {
            filter_argument_may_select_regexp(args.get(1))
        }
        "call_user_func" | "forward_static_call" => dispatcher_may_select_regexp(args),
        "call_user_func_array" | "forward_static_call_array" => {
            dispatcher_array_may_select_regexp(args)
        }
        _ => false,
    }
}

/// Returns whether an optional filter argument may select `FILTER_VALIDATE_REGEXP`.
fn filter_argument_may_select_regexp(arg: Option<&Expr>) -> bool {
    // An omitted filter uses FILTER_DEFAULT/FILTER_UNSAFE_RAW, never regexp.
    arg.is_some_and(|arg| regexp_filter_id(arg) != Some(false))
}

/// Returns `Some(true)` for the regexp filter id, `Some(false)` for a literal non-regexp id
/// or a literal spec that cannot reach it, and `None` when the value is runtime-dependent.
fn regexp_filter_id(expr: &Expr) -> Option<bool> {
    match &expr.kind {
        ExprKind::IntLiteral(272) => Some(true),
        ExprKind::IntLiteral(_) => Some(false),
        ExprKind::ConstRef(name) => Some(
            name.as_str()
                .trim_start_matches('\\')
                .eq_ignore_ascii_case("FILTER_VALIDATE_REGEXP"),
        ),
        ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) => regexp_filter_id(value),
        ExprKind::ArrayLiteral(items) => array_may_select_regexp(items.iter()),
        ExprKind::ArrayLiteralAssoc(entries) => {
            array_may_select_regexp(entries.iter().map(|(_, value)| value))
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            array_may_select_regexp(entries.iter().filter_map(|entry| match entry {
                crate::parser::ast::ArrayEntry::Keyed(_, value)
                | crate::parser::ast::ArrayEntry::KeyReference(_, value)
                | crate::parser::ast::ArrayEntry::Value(value)
                | crate::parser::ast::ArrayEntry::Reference(value) => Some(value),
                crate::parser::ast::ArrayEntry::Spread(_) => None,
            }))
        }
        _ => None,
    }
}

/// Combines literal spec entries without weakening a literal non-regexp result.
fn array_may_select_regexp<'a>(items: impl Iterator<Item = &'a Expr>) -> Option<bool> {
    let mut dynamic = false;
    for item in items {
        match regexp_filter_id(item) {
            Some(true) => return Some(true),
            Some(false) => {}
            None => dynamic = true,
        }
    }
    if dynamic { None } else { Some(false) }
}

/// Returns whether a `call_user_func()` callback and its arguments may select regexp.
fn dispatcher_may_select_regexp(args: &[Expr]) -> bool {
    let Some(callback) = args.first().and_then(literal_callback_name) else {
        return false;
    };
    match callback.as_str() {
        "filter_var" => filter_argument_may_select_regexp(args.get(2)),
        "filter_input" => filter_argument_may_select_regexp(args.get(3)),
        "filter_var_array" | "filter_input_array" => {
            filter_argument_may_select_regexp(args.get(2))
        }
        _ => false,
    }
}

/// Returns whether a `call_user_func_array()` literal argument list may select regexp.
fn dispatcher_array_may_select_regexp(args: &[Expr]) -> bool {
    let Some(callback) = args.first().and_then(literal_callback_name) else {
        return false;
    };
    let Some(array) = args.get(1) else { return false };
    match callback.as_str() {
        "filter_var" => call_array_element(array, 1).is_none_or(|arg| regexp_filter_id(arg) != Some(false)),
        "filter_input" => call_array_element(array, 2).is_none_or(|arg| regexp_filter_id(arg) != Some(false)),
        "filter_var_array" | "filter_input_array" => {
            call_array_element(array, 1).is_none_or(|arg| regexp_filter_id(arg) != Some(false))
        }
        _ => false,
    }
}

/// Returns the literal callback name of a dispatcher's first argument.
fn literal_callback_name(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::StringLiteral(name) => Some(php_symbol_key(name.trim_start_matches('\\'))),
        ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) => {
            literal_callback_name(value)
        }
        _ => None,
    }
}

/// Returns one element of a literal `call_user_func_array()` argument array.
fn call_array_element<'a>(array: &'a Expr, index: usize) -> Option<&'a Expr> {
    match &array.kind {
        ExprKind::ArrayLiteral(items) => items.get(index),
        ExprKind::ArrayLiteralAssoc(entries) => entries.get(index).map(|(_, value)| value),
        ExprKind::ArrayLiteralMixed(entries) => {
            let values = entries
                .iter()
                .filter_map(|entry| match entry {
                    crate::parser::ast::ArrayEntry::Keyed(_, value)
                    | crate::parser::ast::ArrayEntry::KeyReference(_, value)
                    | crate::parser::ast::ArrayEntry::Value(value)
                    | crate::parser::ast::ArrayEntry::Reference(value) => Some(value),
                    crate::parser::ast::ArrayEntry::Spread(_) => None,
                })
                .collect::<Vec<_>>();
            values.get(index).copied()
        }
        _ => None,
    }
}

/// Returns true when a dispatcher builtin directly targets a regex builtin by string.
fn regex_callback_dispatch_call(name: &str, args: &[Expr]) -> bool {
    if !matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "call_user_func" | "call_user_func_array" | "forward_static_call" | "forward_static_call_array"
    ) {
        return false;
    }
    args.first().is_some_and(expr_is_regex_callback_string)
}

/// Returns true when an expression is a literal callback name for a regex builtin.
fn expr_is_regex_callback_string(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::StringLiteral(name) => is_regex_builtin_name(name),
        ExprKind::NamedArg { value, .. } => expr_is_regex_callback_string(value),
        _ => false,
    }
}

/// Returns true when a static receiver expression can contain a regex call.
fn static_receiver_has_regex_call(receiver: &StaticReceiver) -> bool {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(_)
        | StaticReceiver::Self_
        | StaticReceiver::Static
        | StaticReceiver::Parent
        | StaticReceiver::Dynamic(_) => false,
    }
}

/// Returns true when a function name is one of the runtime regex builtins.
fn is_regex_builtin_name(name: &str) -> bool {
    matches!(
        php_symbol_key(name.trim_start_matches('\\')).as_str(),
        "preg_match"
            | "preg_match_all"
            | "preg_replace"
            | "preg_replace_callback"
            | "preg_split"
            | "preg_grep"
            | "mb_ereg_match"
            | "__elephc_preg_compile"
            | "__elephc_preg_match_compiled"
            | "__elephc_preg_free"
    )
}

/// Returns true when codegen can emit the runtime callable dispatcher for this program.
///
/// The dispatcher (descriptor invoker / `runtime_callable_cases`) is emitted whenever a
/// dynamic or runtime-string callable must be dispatched by name to a builtin/user/extern
/// entry. Because that case table builds md5/sha1/hash wrappers referencing the
/// `elephc_crypto` staticlib, this scan is a conservative SUPERSET of the emission paths:
/// over-detecting only links the small crate needlessly, while under-detecting would
/// re-introduce the `_elephc_crypto_hash` link failure.
fn program_requires_descriptor_invoker(program: &Program) -> bool {
    body_needs_descriptor_invoker(program)
}

/// Returns true when any statement in a body can trigger descriptor-invoker emission.
fn body_needs_descriptor_invoker(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_needs_descriptor_invoker)
}

/// Returns true when a statement can trigger descriptor-invoker emission.
fn stmt_needs_descriptor_invoker(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::Return(Some(expr))
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::PropertyAssign { value: expr, .. }
        | StmtKind::PropertyRefAssign { source: expr, .. }
        | StmtKind::PropertyArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. }
        | StmtKind::Include { path: expr, .. } => expr_needs_descriptor_invoker(expr),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            expr_needs_descriptor_invoker(index) || expr_needs_descriptor_invoker(value)
        }
        StmtKind::StaticPropertyElementRefAssign { index, source, .. } => {
            expr_needs_descriptor_invoker(index) || expr_needs_descriptor_invoker(source)
        }
        StmtKind::DynamicStaticPropertyWrite {
            property,
            index,
            value,
            ..
        } => {
            expr_needs_descriptor_invoker(property)
                || index.as_ref().is_some_and(expr_needs_descriptor_invoker)
                || expr_needs_descriptor_invoker(value)
        }
        StmtKind::NestedArrayAssign { target, value } => {
            expr_needs_descriptor_invoker(target) || expr_needs_descriptor_invoker(value)
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            expr_needs_descriptor_invoker(condition)
                || body_needs_descriptor_invoker(then_body)
                || elseif_clauses.iter().any(|(condition, body)| {
                    expr_needs_descriptor_invoker(condition) || body_needs_descriptor_invoker(body)
                })
                || else_body
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            body_needs_descriptor_invoker(then_body)
                || else_body
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            expr_needs_descriptor_invoker(condition) || body_needs_descriptor_invoker(body)
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            init.as_deref().is_some_and(stmt_needs_descriptor_invoker)
                || condition
                    .as_ref()
                    .is_some_and(expr_needs_descriptor_invoker)
                || update.as_deref().is_some_and(stmt_needs_descriptor_invoker)
                || body_needs_descriptor_invoker(body)
        }
        StmtKind::Foreach { array, body, .. } => {
            expr_needs_descriptor_invoker(array) || body_needs_descriptor_invoker(body)
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            expr_needs_descriptor_invoker(subject)
                || cases.iter().any(|(patterns, body)| {
                    patterns.iter().any(expr_needs_descriptor_invoker)
                        || body_needs_descriptor_invoker(body)
                })
                || default
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::FunctionDecl { body, .. } => body_needs_descriptor_invoker(body),
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::InterfaceDecl { methods, .. } => methods
            .iter()
            .any(|method| body_needs_descriptor_invoker(&method.body)),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            body_needs_descriptor_invoker(try_body)
                || catches
                    .iter()
                    .any(|catch| body_needs_descriptor_invoker(&catch.body))
                || finally_body
                    .as_deref()
                    .is_some_and(body_needs_descriptor_invoker)
        }
        StmtKind::Return(None)
        | StmtKind::RefAssign { .. }
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::NamespaceDecl { .. }
        | StmtKind::UseDecl { .. }
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. }
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::Global { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        | StmtKind::ClassLikeActivate { .. } => false,
    }
}

/// Returns true when an expression can trigger descriptor-invoker emission.
fn expr_needs_descriptor_invoker(expr: &Expr) -> bool {
    if expr_is_descriptor_invoker_trigger(expr) {
        return true;
    }
    match &expr.kind {
        ExprKind::Runtime(_) => true,
        ExprKind::Reference(inner) => expr_needs_descriptor_invoker(inner),
        // `IncludeValue` is a transient parser node fully expanded by the resolver;
        // it can never reach this pass.
        ExprKind::IncludeValue { .. } => {
            unreachable!("ExprKind::IncludeValue must be expanded by the resolver")
        }
        // A direct dynamic call on an arbitrary callee (e.g. `$callback(...)`) lowers
        // through runtime callable dispatch when the callee resolves to a string name.
        ExprKind::ExprCall { callee, args } => {
            expr_needs_descriptor_invoker(callee) || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::FunctionCall { args, .. } => args.iter().any(expr_needs_descriptor_invoker),
        ExprKind::BinaryOp { left, right, .. } => {
            expr_needs_descriptor_invoker(left) || expr_needs_descriptor_invoker(right)
        }
        ExprKind::InstanceOf { value, .. } => expr_needs_descriptor_invoker(value),
        ExprKind::Negate(expr)
        | ExprKind::ArrayReference(expr)
        | ExprKind::Not(expr)
        | ExprKind::BitNot(expr)
        | ExprKind::Throw(expr)
        | ExprKind::Clone(expr)
        | ExprKind::ErrorSuppress(expr)
        | ExprKind::Print(expr)
        | ExprKind::Spread(expr)
        | ExprKind::Cast { expr, .. }
        | ExprKind::PtrCast { expr, .. }
        | ExprKind::YieldFrom(expr) => expr_needs_descriptor_invoker(expr),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default }
        | ExprKind::Pipe {
            value,
            callable: default,
        } => expr_needs_descriptor_invoker(value) || expr_needs_descriptor_invoker(default),
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            body_needs_descriptor_invoker(prelude)
                || expr_needs_descriptor_invoker(target)
                || expr_needs_descriptor_invoker(value)
                || result_target
                    .as_deref()
                    .is_some_and(expr_needs_descriptor_invoker)
        }
        ExprKind::ArrayLiteral(items) => items.iter().any(expr_needs_descriptor_invoker),
        ExprKind::ArrayLiteralAssoc(items) => items.iter().any(|(key, value)| {
            expr_needs_descriptor_invoker(key) || expr_needs_descriptor_invoker(value)
        }),
        ExprKind::ArrayLiteralMixed(entries) => entries
            .iter()
            .flat_map(|entry| entry.exprs())
            .any(expr_needs_descriptor_invoker),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            expr_needs_descriptor_invoker(subject)
                || arms.iter().any(|(patterns, value)| {
                    patterns.iter().any(expr_needs_descriptor_invoker)
                        || expr_needs_descriptor_invoker(value)
                })
                || default
                    .as_deref()
                    .is_some_and(expr_needs_descriptor_invoker)
        }
        ExprKind::ArrayAccess { array, index } => {
            expr_needs_descriptor_invoker(array) || expr_needs_descriptor_invoker(index)
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            expr_needs_descriptor_invoker(condition)
                || expr_needs_descriptor_invoker(then_expr)
                || expr_needs_descriptor_invoker(else_expr)
        }
        ExprKind::Closure { body, .. } => body_needs_descriptor_invoker(body),
        ExprKind::NamedArg { value, .. } => expr_needs_descriptor_invoker(value),
        ExprKind::ClosureCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. } => args.iter().any(expr_needs_descriptor_invoker),
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            expr_needs_descriptor_invoker(class_name)
                || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. } => expr_needs_descriptor_invoker(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            expr_needs_descriptor_invoker(object) || expr_needs_descriptor_invoker(property)
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            expr_needs_descriptor_invoker(object) || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            expr_needs_descriptor_invoker(object)
                || expr_needs_descriptor_invoker(method)
                || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, .. }) => {
            expr_needs_descriptor_invoker(object)
        }
        ExprKind::FirstClassCallable(_) => false,
        ExprKind::ObjectClassName { object } => expr_needs_descriptor_invoker(object),
        ExprKind::DynamicStaticPropertyAccess { property, .. } => {
            expr_needs_descriptor_invoker(property)
        }
        ExprKind::StaticPropertyAccess { .. }
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. } => false,
        ExprKind::BufferNew { len, .. } => expr_needs_descriptor_invoker(len),
        ExprKind::DynamicScopedConstantAccess { receiver, .. } => {
            expr_needs_descriptor_invoker(receiver)
        }
        ExprKind::Yield { key, value } => {
            key.as_deref().is_some_and(expr_needs_descriptor_invoker)
                || value.as_deref().is_some_and(expr_needs_descriptor_invoker)
        }
        ExprKind::NewDynamic { name_expr, args } => {
            expr_needs_descriptor_invoker(name_expr)
                || args.iter().any(expr_needs_descriptor_invoker)
        }
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::This
        | ExprKind::MagicConstant(_) => false,
    }
}

/// Returns true when this expression node itself is a descriptor-invoker emission trigger.
///
/// Triggers (conservative superset of the codegen `runtime_callable_cases` paths):
/// - any direct dynamic call `ExprCall` whose callee may be a runtime string name;
/// - `call_user_func`/`call_user_func_array` whose callback is not a statically resolved
///   form (closure / first-class callable / array literal);
/// - `iterator_apply` whose callback is not a statically resolved form;
/// - `preg_replace_callback`, whose raw match array always crosses a descriptor adapter;
/// - `new Fiber($cb)` whose callback is not a statically resolved form.
fn expr_is_descriptor_invoker_trigger(expr: &Expr) -> bool {
    match &expr.kind {
        // `$callback(...)` — a direct call on a variable or complex callee can dispatch a
        // runtime string name through the descriptor case table. `ClosureCall` covers the
        // simple-variable form (`$cb(...)`); `ExprCall` covers complex callee expressions.
        ExprKind::ClosureCall { .. } | ExprKind::ExprCall { .. } => true,
        ExprKind::FunctionCall { name, args } => {
            let function_name = php_symbol_key(name.as_str().trim_start_matches('\\'));
            if function_name == "session_set_save_handler" || function_name == "eval" {
                return true;
            }
            if matches!(function_name.as_str(), "function_exists" | "is_callable")
                && args.first().is_some_and(|arg| {
                    matches!(
                        &arg.kind,
                        ExprKind::StringLiteral(value)
                            if php_symbol_key(value.trim_start_matches('\\'))
                                == "session_set_save_handler"
                    )
                })
            {
                return true;
            }
            function_call_needs_descriptor_invoker(name.as_str(), args)
        }
        // `new Fiber($cb)` selects a runtime callable descriptor by name. Unlike the
        // call_user_func family, the Fiber path treats any string-typed callback — including
        // string literals — as runtime dispatch, so this uses the broader predicate.
        ExprKind::NewObject { class_name, args } => {
            is_fiber_class_name(class_name.as_str())
                && args
                    .first()
                    .is_some_and(fiber_callback_may_be_runtime_dispatch)
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            php_symbol_key(name.as_str().trim_start_matches('\\')) == "session_set_save_handler"
        }
        _ => false,
    }
}

/// Returns true when a dispatcher builtin call can route a runtime callable by name.
///
/// The callback argument position differs by builtin: `call_user_func`/
/// `call_user_func_array` and `array_map` take it first, while the array
/// filter/reduce/walk/sort helpers, `iterator_apply`, and `preg_replace_callback`
/// take it second (after the source array, pattern, or iterator).
fn function_call_needs_descriptor_invoker(name: &str, args: &[Expr]) -> bool {
    let callback = match php_symbol_key(name.trim_start_matches('\\')).as_str() {
        // Literal function names also need argument adaptation: a declared PHP `array`
        // parameter is boxed and cannot receive the regex runtime's raw match array.
        "preg_replace_callback" => return true,
        "call_user_func" | "call_user_func_array" | "forward_static_call"
        | "forward_static_call_array" | "array_map" | "register_shutdown_function"
        | "register_tick_function" | "unregister_tick_function" => args.first(),
        "array_filter" | "array_walk" | "array_walk_recursive" | "array_reduce" | "usort"
        | "uasort" | "uksort" | "iterator_apply" | "array_find" | "array_find_key"
        | "array_any" | "array_all" => args.get(1),
        "array_udiff" | "array_uintersect" | "array_diff_ukey" | "array_intersect_ukey"
        | "array_diff_uassoc" | "array_intersect_uassoc" | "array_udiff_assoc"
        | "array_uintersect_assoc" => args.get(2),
        // Two comparators: either one may be a runtime callable.
        "array_udiff_uassoc" | "array_uintersect_uassoc" => {
            return args
                .iter()
                .skip(2)
                .take(2)
                .any(callback_arg_may_be_runtime_dispatch);
        }
        _ => return false,
    };
    callback.is_some_and(callback_arg_may_be_runtime_dispatch)
}

/// Returns true when a callback argument may resolve to a runtime callable dispatch.
///
/// Statically resolved callback forms never go through the builtin string-name case table,
/// so they are excluded: closures, first-class callables, `[obj, "m"]` callable arrays, and
/// constant string-literal names (codegen resolves a literal callback name at compile time;
/// `callback_is_runtime_string` excludes string literals for the same reason). Everything
/// else (variables, concatenations, property reads, ternaries, calls) is conservatively
/// treated as a possible runtime-string dispatch.
fn callback_arg_may_be_runtime_dispatch(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => callback_arg_may_be_runtime_dispatch(value),
        ExprKind::Closure { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::ArrayLiteral(_)
        | ExprKind::ArrayLiteralAssoc(_)
        | ExprKind::ArrayLiteralMixed(_)
        | ExprKind::StringLiteral(_) => false,
        _ => true,
    }
}

/// Returns true when a `new Fiber($cb)` callback may resolve to a runtime callable dispatch.
///
/// The Fiber callable lowering selects a descriptor by runtime string name for any callback
/// whose contextual type is a string, so a string-literal callback (`new Fiber("strlen")`)
/// also uses the case table. Only closures, first-class callables, and callable arrays are
/// excluded because those build descriptors without consulting the string-name table.
fn fiber_callback_may_be_runtime_dispatch(arg: &Expr) -> bool {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => fiber_callback_may_be_runtime_dispatch(value),
        ExprKind::Closure { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::ArrayLiteral(_)
        | ExprKind::ArrayLiteralAssoc(_) => false,
        _ => true,
    }
}

/// Returns true when a constructed class name denotes a `Fiber`.
fn is_fiber_class_name(name: &str) -> bool {
    php_symbol_key(name.trim_start_matches('\\')) == "fiber"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses a source string and returns the runtime features discovered after name resolution.
    fn features_for(source: &str) -> RuntimeFeatures {
        let tokens = crate::lexer::tokenize(source).expect("tokenize failed");
        let ast = crate::parser::parse(&tokens).expect("parse failed");
        let ast = crate::name_resolver::resolve(ast).expect("name resolve failed");
        runtime_features_for_program(&ast)
    }

    /// Type-checks a source string and returns class-aware runtime features.
    fn checked_features_for(source: &str) -> RuntimeFeatures {
        let tokens = crate::lexer::tokenize(source).expect("tokenize failed");
        let ast = crate::parser::parse(&tokens).expect("parse failed");
        let ast = crate::name_resolver::resolve(ast).expect("name resolve failed");
        let check_result =
            crate::types::check_with_target(&ast, crate::codegen_support::platform::Target::detect_host())
                .expect("typecheck failed");
        runtime_features_for_program_and_classes(&ast, &check_result.classes)
    }

    /// Verifies ordinary programs do not require the optional regex runtime helpers.
    #[test]
    fn test_runtime_features_omit_regex_for_plain_program() {
        assert_eq!(
            features_for("<?php echo \"plain\";"),
            RuntimeFeatures::none()
        );
        assert_eq!(
            checked_features_for("<?php echo \"plain\";"),
            RuntimeFeatures::none()
        );
    }

    /// Verifies direct preg builtin calls enable regex runtime helpers.
    #[test]
    fn test_runtime_features_include_regex_for_preg_call() {
        assert_eq!(
            features_for("<?php echo preg_match(\"/a/\", \"cat\");"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies regex features emit one managed PCRE2 requirement without raw library names.
    #[test]
    fn test_regex_runtime_features_require_managed_pcre2() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }),
            vec![LinkRequirement::NativePackage("pcre2")]
        );
        assert!(link_requirements_for_runtime_features(RuntimeFeatures::none()).is_empty());
    }

    /// Verifies eval requests Magician, the runtime-bridge libraries (`elephc_random`) and the
    /// shared scalar bridges without an unused MIME provider.
    #[test]
    fn test_eval_runtime_features_require_magician_and_bcmath_bridges() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                eval_bridge: true,
                ..RuntimeFeatures::none()
            }),
            vec![
                LinkRequirement::Bridge("elephc_magician"),
                LinkRequirement::Bridge("elephc_bcmath"),
                LinkRequirement::Bridge("elephc_random"),
                LinkRequirement::Bridge("elephc_mbstring")
            ]
        );
    }

    /// Native reference coordination links its Rust owner without enabling the eval runtime.
    #[test]
    fn test_native_reference_validation_selects_an_independent_bridge_and_cache_bit() {
        let features = RuntimeFeatures { native_reference_validation: true, ..RuntimeFeatures::none() };
        assert!(!features.eval_bridge);
        assert_eq!(features.cache_key_bits(), 1 << 21);
        let expected = vec![LinkRequirement::Bridge("elephc_reference")];
        assert_eq!(link_requirements_for_runtime_features(features), expected);
        assert_eq!(link_requirements_for_runtime_features(RuntimeFeatures {
            descriptor_invoker: true, ..features
        }), vec![
            LinkRequirement::Bridge("elephc_crypto"),
            // A descriptor invoker also wraps the stream builtins, which publish the PHAR bridge
            // entry points (Symfony's generated container; the branch's link set).
            LinkRequirement::Bridge("elephc_phar"),
            LinkRequirement::SystemLibrary("z".to_string()),
            LinkRequirement::SystemLibrary("bz2".to_string()),
            LinkRequirement::Bridge("elephc_reference"),
        ], "native coordination does not carry the interpreter's crypto dependency");
        let combined = link_requirements_for_runtime_features(RuntimeFeatures {
            eval_bridge: true, ..features
        });
        assert_eq!(combined.iter().filter(|entry| **entry == LinkRequirement::Bridge("elephc_reference")).count(), 1);
    }

    /// Verifies eval plus regex requests PCRE2, the eval bridge archives and the runtime-bridge
    /// libraries.
    #[test]
    fn test_eval_with_regex_requires_managed_pcre2_and_magician_bridge() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                regex: true,
                eval_bridge: true,
                ..RuntimeFeatures::none()
            }),
            vec![
                LinkRequirement::NativePackage("pcre2"),
                LinkRequirement::Bridge("elephc_magician"),
                LinkRequirement::Bridge("elephc_bcmath"),
                LinkRequirement::Bridge("elephc_random"),
                LinkRequirement::Bridge("elephc_mbstring")
            ]
        );
    }

    /// Verifies eval scope-only support no longer pulls the dynamic eval bridge libraries.
    #[test]
    fn test_eval_scope_runtime_features_omit_bridge_libraries() {
        assert!(link_requirements_for_runtime_features(RuntimeFeatures {
            eval_scope: true,
            ..RuntimeFeatures::none()
        })
        .is_empty());
    }

    /// Verifies literal callback dispatch to preg builtins enables regex helpers.
    #[test]
    fn test_runtime_features_include_regex_for_call_user_func_literal() {
        assert_eq!(
            features_for("<?php echo call_user_func(\"preg_match\", \"/a/\", \"cat\");"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
        assert_eq!(
            features_for("<?php echo call_user_func_array(\"preg_split\", [\"/,/\", \"a,b\"]);"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies first-class callable references to regex builtins enable regex helpers.
    #[test]
    fn test_runtime_features_include_regex_for_first_class_callable() {
        assert_eq!(
            features_for("<?php $cb = preg_replace_callback(...);"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies a dynamic class target alone does not pull in the regex runtime: the metadata it
    /// keeps skips the regex iterator classes unless the program uses them.
    #[test]
    fn test_runtime_features_exclude_regex_for_dynamic_instanceof() {
        assert_eq!(
            features_for("<?php echo $value instanceof $className;"),
            RuntimeFeatures::none()
        );
    }

    /// Verifies RegexIterator usage enables regex helpers for generated SPL methods.
    #[test]
    fn test_runtime_features_include_regex_for_regex_iterator() {
        assert_eq!(
            features_for("<?php $it = new RegexIterator(new ArrayIterator([\"a\"]), \"/a/\");"),
            RuntimeFeatures {
                regex: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies class-aware filesystem emission requests PHAR libraries without regex helpers.
    #[test]
    fn test_runtime_features_include_phar_for_spl_filesystem_class_expansion() {
        assert_eq!(
            checked_features_for("<?php $file = new SplTempFileObject();"),
            RuntimeFeatures {
                phar_archive: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies class-aware PHAR emission requests the PHAR bridge libraries.
    #[test]
    fn test_runtime_features_include_phar_for_phar_class_expansion() {
        assert_eq!(
            checked_features_for("<?php $phar = new Phar(\"archive.phar\");"),
            RuntimeFeatures {
                phar_archive: true,
                ..RuntimeFeatures::none()
            }
        );
    }

    /// Verifies plain programs do not request the dynamic builtin dispatcher.
    #[test]
    fn test_runtime_features_omit_descriptor_invoker_for_plain_program() {
        assert!(!features_for("<?php echo \"hi\";").descriptor_invoker);
    }

    /// Verifies a dynamic `call_user_func()` callback requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_dynamic_call_user_func() {
        assert!(
            features_for("<?php $cb = \"strlen\"; echo call_user_func($cb, \"hi\");")
                .descriptor_invoker
        );
    }

    /// Verifies a direct dynamic string call requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_direct_dynamic_call() {
        assert!(features_for("<?php $cb = \"strlen\"; echo $cb(\"hi\");").descriptor_invoker);
    }

    /// Verifies `new Fiber($cb)` with a dynamic callable requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_fiber_dynamic_callable() {
        assert!(features_for("<?php $cb = \"job\"; $f = new Fiber($cb);").descriptor_invoker);
    }

    /// Verifies `iterator_apply()` with a dynamic callback requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_iterator_apply() {
        assert!(
            features_for("<?php $cb = \"cb\"; iterator_apply(new ArrayIterator([1]), $cb);")
                .descriptor_invoker
        );
    }

    /// Verifies `preg_replace_callback()` with a runtime string callback requests the dispatcher.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_preg_replace_callback_runtime_string() {
        assert!(
            features_for("<?php $cb = \"cb\"; echo preg_replace_callback(\"/a/\", $cb, \"a\");")
                .descriptor_invoker
        );
    }

    /// Literal regex callbacks still need the dispatcher that adapts their declared array parameter.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_preg_replace_callback_literal() {
        assert!(features_for(
            "<?php function replace_match(array $matches): string { return 'x'; } echo preg_replace_callback('/a/', 'replace_match', 'a');"
        ).descriptor_invoker);
    }

    /// Verifies every static reference form for the custom session-handler API keeps
    /// the runtime callable dispatcher needed by its callback methods.
    #[test]
    fn test_runtime_features_include_descriptor_invoker_for_session_save_handler_references() {
        assert!(
            features_for("<?php session_set_save_handler('o', 'c', 'r', 'w', 'd', 'g');")
                .descriptor_invoker
        );
        assert!(
            features_for("<?php echo function_exists('session_set_save_handler');")
                .descriptor_invoker
        );
        assert!(
            features_for("<?php $setter = session_set_save_handler(...);").descriptor_invoker
        );
    }

    /// Verifies the dynamic dispatcher feature requests the typed crypto bridge.
    #[test]
    fn test_descriptor_invoker_runtime_features_require_elephc_crypto_bridge() {
        assert!(link_requirements_for_runtime_features(RuntimeFeatures {
            descriptor_invoker: true,
            ..RuntimeFeatures::none()
        })
        .iter()
        .any(|requirement| requirement == &LinkRequirement::Bridge("elephc_crypto")));
        assert!(!link_requirements_for_runtime_features(RuntimeFeatures::none())
            .iter()
            .any(|requirement| requirement == &LinkRequirement::Bridge("elephc_crypto")));
    }

    /// Verifies Magician supplies its embedded crypto dependency without a duplicate archive.
    #[test]
    fn test_eval_descriptor_invoker_omits_standalone_crypto_bridge() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                descriptor_invoker: true,
                eval_bridge: true,
                ..RuntimeFeatures::none()
            }),
            vec![
                // A descriptor invoker wraps the stream builtins, which publish the PHAR entry
                // points, so their system libraries link even without a named phar function.
                LinkRequirement::SystemLibrary("z".to_string()),
                LinkRequirement::SystemLibrary("bz2".to_string()),
                LinkRequirement::Bridge("elephc_magician"),
                LinkRequirement::Bridge("elephc_bcmath"),
                LinkRequirement::Bridge("elephc_mbstring")
            ]
        );
    }

    /// Verifies Magician supplies PHAR symbols while retaining their system libraries.
    #[test]
    fn test_eval_phar_runtime_features_omit_standalone_phar_bridge() {
        assert_eq!(
            link_requirements_for_runtime_features(RuntimeFeatures {
                phar_archive: true,
                eval_bridge: true,
                ..RuntimeFeatures::none()
            }),
            vec![
                LinkRequirement::SystemLibrary("z".to_string()),
                LinkRequirement::SystemLibrary("bz2".to_string()),
                LinkRequirement::Bridge("elephc_magician"),
                LinkRequirement::Bridge("elephc_bcmath"),
                LinkRequirement::Bridge("elephc_random"),
                LinkRequirement::Bridge("elephc_mbstring")
            ]
        );
    }

    /// Keeps ordinary mbstring independent while MIME output requests its dedicated provider.
    #[test]
    fn test_mbstring_runtime_features_require_mime_provider() {
        let features = RuntimeFeatures { mbstring: true, ..RuntimeFeatures::none() };
        assert_eq!(link_requirements_for_runtime_features(features), vec![
            LinkRequirement::Bridge("elephc_mbstring"),
        ]);
        assert!(!features.regex);
        assert_eq!(link_requirements_for_runtime_features(RuntimeFeatures {
            mbstring: true,
            mbstring_mime: true,
            ..RuntimeFeatures::none()
        }), vec![
            LinkRequirement::NativePackage("pcre2"), LinkRequirement::Bridge("elephc_mbstring"),
        ]);
    }
}
