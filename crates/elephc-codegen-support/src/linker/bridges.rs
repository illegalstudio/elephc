//! Purpose:
//! Owns Elephc bridge metadata, archive discovery, and source-checkout auto-builds.
//! Resolves named bridge requirements into exact typed archive inputs when available.
//!
//! Called from:
//! - `crate::linker` before target-specific linker command rendering.
//! - `crate::cli` and `crate::pipeline` for `--with-<bridge>` validation and forcing.
//!
//! Key details:
//! - The bridge table remains the single source for flags, archives, frameworks, Apple-only
//!   system libraries, and libdl needs.
//! - An unresolved, empty, non-file, or symlinked bridge fails before command rendering.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use elephc_monitoring_contract::{
    IoKind, MonitoringPolicy, TraceContextPolicy, WaitPolicy,
};

use elephc_core::platform::Platform;
use crate::link_plan::{LinkItem, LinkOrigin, LinkPlan};

use super::locator::{self, BridgeLocator};
use super::LinkError;

/// A Rust `staticlib` bridge that can be linked into generated programs.
pub struct BridgeStaticlib {
    /// Linker library name without the `lib` prefix or archive extension.
    pub lib_name: &'static str,
    /// Environment override pointing at the directory containing the archive.
    pub env_var: &'static str,
    /// Cargo package that produces the archive in a source checkout.
    pub crate_name: &'static str,
    /// User-facing suffix accepted by `--with-<flag_name>`.
    pub flag_name: &'static str,
    /// Whether link-time side effects require the whole archive by default.
    pub whole_archive: bool,
    /// Apple frameworks required by this bridge's transitive dependencies.
    pub apple_frameworks: &'static [&'static str],
    /// System libraries linked by name (`-l<name>`) on Apple targets only, right where
    /// `apple_frameworks` are appended. Linux never sees them: the one entry so far,
    /// `iconv` for the libxml2-backed xml bridge, is part of glibc there, while every
    /// Apple SDK (macOS, iOS device, iOS Simulator) ships it as a separate `libiconv.tbd`.
    pub apple_libraries: &'static [&'static str],
    /// Whether the Linux link needs the dynamic loader library.
    pub needs_libdl: bool,
    /// Canonical PHP extensions reported when this bridge alone identifies their surfaces.
    pub php_extensions: &'static [&'static str],
    /// Required monitoring decision for work crossing this bridge boundary.
    pub monitoring: MonitoringPolicy,
}

/// Every Elephc bridge known to discovery and CLI flag validation.
pub const BRIDGES: &[BridgeStaticlib] = &[
    BridgeStaticlib {
        lib_name: "elephc_sysv",
        env_var: "ELEPHC_SYSV_LIB_DIR",
        crate_name: "elephc-sysv",
        flag_name: "sysv",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["sysvmsg", "sysvsem", "sysvshm"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_intl",
        env_var: "ELEPHC_INTL_LIB_DIR",
        crate_name: "elephc-intl",
        flag_name: "intl",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["intl"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_tokenizer",
        env_var: "ELEPHC_TOKENIZER_LIB_DIR",
        crate_name: "elephc-tokenizer",
        flag_name: "tokenizer",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["tokenizer"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_fileinfo",
        env_var: "ELEPHC_FILEINFO_LIB_DIR",
        crate_name: "elephc-fileinfo",
        flag_name: "fileinfo",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["fileinfo"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_ftp",
        env_var: "ELEPHC_FTP_LIB_DIR",
        crate_name: "elephc-ftp",
        flag_name: "ftp",
        whole_archive: false,
        // Pure Rust: std sockets, libc and rustls with the ring provider. No framework,
        // no system library and no managed native package.
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["ftp"],
        // Every command and transfer step is outgoing network work. FTP has no header
        // that could carry a trace context.
        monitoring: MonitoringPolicy::Io {
            kind: IoKind::Network,
            wait: WaitPolicy::Measured,
            trace_context: TraceContextPolicy::NotApplicable,
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_readline",
        env_var: "ELEPHC_READLINE_LIB_DIR",
        crate_name: "elephc-readline",
        flag_name: "readline",
        whole_archive: false,
        // Pure Rust over libc's termios and signals. No framework, no system library and
        // no managed native package.
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["readline"],
        // Waiting for a key press is idle time at a terminal, not I/O worth a typed
        // event; the functions are timed like any other.
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_filter",
        env_var: "ELEPHC_FILTER_LIB_DIR",
        crate_name: "elephc-filter",
        flag_name: "filter",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["filter"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_tls",
        env_var: "ELEPHC_TLS_LIB_DIR",
        crate_name: "elephc-tls",
        flag_name: "tls",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The TLS bridge implements PHP's OpenSSL-backed stream crypto surface.
        php_extensions: &["openssl"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_pgsql",
        env_var: "ELEPHC_PGSQL_LIB_DIR",
        crate_name: "elephc-pgsql",
        flag_name: "pgsql",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["pgsql"],
        monitoring: MonitoringPolicy::Io {
            kind: IoKind::Database,
            wait: WaitPolicy::Measured,
            trace_context: TraceContextPolicy::NotApplicable,
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_pdo",
        env_var: "ELEPHC_PDO_LIB_DIR",
        crate_name: "elephc-pdo",
        flag_name: "pdo",
        whole_archive: false,
        apple_frameworks: &["CoreFoundation", "SystemConfiguration"],
        apple_libraries: &[],
        needs_libdl: true,
        // The archive backs MORE THAN ONE PHP surface (PDO and mysqli), so the
        // linked staticlib alone cannot identify a PHP extension. Reporting comes
        // from the injected PHP surface(s) instead: `pipeline::compile` passes
        // `linked_php_surfaces` ("PDO" / "mysqli") to the backend seeding.
        php_extensions: &[],
        monitoring: MonitoringPolicy::Io {
            kind: IoKind::Database,
            wait: WaitPolicy::Measured,
            trace_context: TraceContextPolicy::NotApplicable,
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_crypto",
        env_var: "ELEPHC_CRYPTO_LIB_DIR",
        crate_name: "elephc-crypto",
        flag_name: "crypto",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The crypto bridge implements PHP's digest/HMAC `hash` extension.
        php_extensions: &["hash"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_openssl",
        env_var: "ELEPHC_OPENSSL_BRIDGE_LIB_DIR",
        crate_name: "elephc-openssl",
        flag_name: "openssl",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The cipher bridge implements PHP's OpenSSL cipher catalog and EVP path.
        php_extensions: &["openssl"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_bcmath",
        env_var: "ELEPHC_BCMATH_LIB_DIR",
        crate_name: "elephc-bcmath",
        flag_name: "bcmath",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The decimal bridge implements PHP's procedural `bcmath` extension.
        php_extensions: &["bcmath"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_gmp",
        env_var: "ELEPHC_GMP_BRIDGE_DIR",
        crate_name: "elephc-gmp",
        flag_name: "gmp",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The bridge is a thin adapter over libgmp (the managed `gmp` catalog
        // package, spliced in by `src/pipeline/backend.rs` whenever this bridge is
        // planned). It owns PHP's `gmp` extension surface.
        php_extensions: &["gmp"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_random",
        env_var: "ELEPHC_RANDOM_LIB_DIR",
        crate_name: "elephc-random",
        flag_name: "random",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The random bridge implements PHP's always-compiled `random` extension.
        php_extensions: &["random"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_uri",
        env_var: "ELEPHC_URI_LIB_DIR",
        crate_name: "elephc-uri",
        flag_name: "uri",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The uri bridge implements PHP 8.5's always-compiled `uri` extension.
        php_extensions: &["uri"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_sodium",
        env_var: "ELEPHC_SODIUM_LIB_DIR",
        crate_name: "elephc-sodium",
        flag_name: "sodium",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The bridge is a thin adapter over libsodium (the managed `libsodium`
        // catalog package) and owns PHP's procedural `sodium` extension surface.
        php_extensions: &["sodium"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_password",
        env_var: "ELEPHC_PASSWORD_LIB_DIR",
        crate_name: "elephc-password",
        flag_name: "password",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // Core `password_*` bcrypt provider; no managed native package.
        php_extensions: &[],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_mbstring",
        env_var: "ELEPHC_MBSTRING_LIB_DIR",
        crate_name: "elephc-mbstring",
        flag_name: "mbstring",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["mbstring"],
        // This bridge-level capability covers MbSendMail; individual text operations
        // retain GenericTiming in RuntimeFnId::monitoring_policy().
        monitoring: MonitoringPolicy::Io {
            kind: IoKind::Network,
            wait: WaitPolicy::Measured,
            trace_context: TraceContextPolicy::NotApplicable,
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_iconv",
        env_var: "ELEPHC_ICONV_LIB_DIR",
        crate_name: "elephc-iconv",
        flag_name: "iconv",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The charset bridge implements PHP's procedural `iconv` extension.
        php_extensions: &["iconv"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_phar",
        env_var: "ELEPHC_PHAR_LIB_DIR",
        crate_name: "elephc-phar",
        flag_name: "phar",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The archive reader/writer is exposed by PHP as `Phar`.
        php_extensions: &["Phar"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_tz",
        env_var: "ELEPHC_TZ_LIB_DIR",
        crate_name: "elephc-tz",
        flag_name: "tz",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // Timezone support folds into the always-present `date` extension.
        php_extensions: &[],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_image",
        env_var: "ELEPHC_IMAGE_LIB_DIR",
        crate_name: "elephc-image",
        flag_name: "image",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The image codec/drawing surface maps to PHP's `gd` extension.
        php_extensions: &["gd"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_probe",
        env_var: "ELEPHC_PROBE_LIB_DIR",
        crate_name: "elephc-probe",
        flag_name: "probe",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The sampling probe is an elephc-native diagnostic, not a PHP extension.
        php_extensions: &[],
        monitoring: MonitoringPolicy::Infrastructure {
            reason: "sampling monitor implementation",
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_instr",
        env_var: "ELEPHC_INSTR_LIB_DIR",
        crate_name: "elephc-instr",
        flag_name: "instrument",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // Exact per-function instrumentation is an elephc-native diagnostic.
        php_extensions: &[],
        monitoring: MonitoringPolicy::Infrastructure {
            reason: "exact monitor implementation",
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_web",
        env_var: "ELEPHC_WEB_LIB_DIR",
        crate_name: "elephc-web",
        flag_name: "web",
        whole_archive: true,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The web bridge owns the PHP `session` extension surface.
        php_extensions: &["session"],
        monitoring: MonitoringPolicy::Infrastructure {
            reason: "request boundary already opens monitoring slices and trace context",
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_pcntl",
        env_var: "ELEPHC_PCNTL_LIB_DIR",
        crate_name: "elephc-pcntl",
        flag_name: "pcntl",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The process-control bridge implements PHP's `pcntl` and `posix` extensions.
        php_extensions: &["pcntl", "posix"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_proc",
        env_var: "ELEPHC_PROC_LIB_DIR",
        crate_name: "elephc-proc",
        flag_name: "proc",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: false,
        // `proc_open()` and its family belong to PHP's always-present `standard`
        // extension, so linking this bridge reports no extension of its own.
        php_extensions: &[],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_xml",
        env_var: "ELEPHC_XML_LIB_DIR",
        crate_name: "elephc-xml",
        flag_name: "xml",
        whole_archive: false,
        apple_frameworks: &[],
        // The bridge's parser IS libxml2 (the managed `libxml2` catalog package,
        // reached through the Elephc-owned `libelephc_libxml2_shim.a`;
        // `src/pipeline/backend.rs` splices that package in whenever this bridge is
        // planned). libxml2's encoding handlers call iconv, which glibc provides from
        // libc but every Apple SDK ships as a separate `libiconv.tbd`, so Apple links
        // add `-liconv` right after the managed archives.
        apple_libraries: &["iconv"],
        needs_libdl: true,
        // The libxml2-backed XML bridge implements PHP's `xml` (SAX parser) and
        // `xmlwriter` extensions; both surfaces are declared by the same injected prelude.
        php_extensions: &["xml", "xmlwriter", "SimpleXML"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_tidy",
        env_var: "ELEPHC_TIDY_LIB_DIR",
        crate_name: "elephc-tidy",
        flag_name: "tidy",
        whole_archive: false,
        apple_frameworks: &[],
        // The bridge's parser IS libtidy (the managed `libtidy` catalog package,
        // spliced in by `src/pipeline/backend.rs` whenever this bridge is planned).
        // libtidy is plain C and needs neither a framework nor iconv.
        apple_libraries: &[],
        needs_libdl: true,
        // The libtidy-backed bridge implements PHP's `tidy` extension.
        php_extensions: &["tidy"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_zip",
        env_var: "ELEPHC_ZIP_LIB_DIR",
        crate_name: "elephc-zip",
        flag_name: "zip",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The bridge is a thin FFI layer over libzip (the managed `libzip` catalog package,
        // whose bzip2/LZMA/zlib/OpenSSL archives `src/pipeline/backend.rs` splices in whenever
        // this bridge is planned).
        php_extensions: &["zip"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_magician",
        env_var: "ELEPHC_MAGICIAN_LIB_DIR",
        crate_name: "elephc-magician",
        flag_name: "eval",
        whole_archive: false,
        apple_frameworks: &[],
        // The interpreter's `mb_strlen` path calls `iconv` directly, so the archive
        // references `_iconv` whether or not the program uses the iconv EXTENSION. That went
        // unnoticed while the only way to link this archive was an `eval()` in the program:
        // the checker then required the library along the eval path anyway. A binary that
        // links the interpreter for the runtime script cache alone has no such path, and
        // failed at the linker with `_iconv` undefined.
        apple_libraries: &["iconv"],
        needs_libdl: true,
        // The eval interpreter is an internal compiler facility, not an extension.
        php_extensions: &[],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_reference",
        env_var: "ELEPHC_REFERENCE_LIB_DIR",
        crate_name: "elephc-reference",
        flag_name: "reference",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &[],
        monitoring: MonitoringPolicy::Infrastructure {
            reason: "native reference metadata and protected validation coordination",
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_curl",
        env_var: "ELEPHC_CURL_LIB_DIR",
        crate_name: "elephc-curl",
        flag_name: "curl",
        whole_archive: true,
        apple_frameworks: &[
            "Security",
            "CoreFoundation",
            "CoreServices",
            "SystemConfiguration",
        ],
        apple_libraries: &[],
        needs_libdl: true,
        // The curl bridge implements PHP's libcurl-backed `curl` extension surface.
        php_extensions: &["curl"],
        monitoring: MonitoringPolicy::Io {
            kind: IoKind::Network,
            wait: WaitPolicy::Measured,
            trace_context: TraceContextPolicy::Automatic,
        },
    },
    BridgeStaticlib {
        lib_name: "elephc_zend",
        env_var: "ELEPHC_ZEND_LIB_DIR",
        crate_name: "elephc-zend",
        flag_name: "zend",
        whole_archive: false,
        apple_frameworks: &[],
        // `php_iconv_string` uses the system iconv, its own library on Apple targets.
        apple_libraries: &["iconv"],
        needs_libdl: true,
        // The engine hosted PECL/PIE extensions run on; the extensions themselves
        // report their own names.
        php_extensions: &[],
        monitoring: MonitoringPolicy::GenericTiming,
    },
    BridgeStaticlib {
        lib_name: "elephc_ffi",
        env_var: "ELEPHC_FFI_LIB_DIR",
        crate_name: "elephc-ffi",
        flag_name: "ffi",
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        // The bridge implements PHP's ext/ffi declaration parser, CData/CType model,
        // and dynamic C calls; the libffi sources are compiled into the archive.
        php_extensions: &["ffi"],
        monitoring: MonitoringPolicy::GenericTiming,
    },
];

/// Locates (auto-building in a source checkout) the archive of the bridge
/// named `lib_name`, for links planned outside the named-library path.
pub fn locate_archive(lib_name: &str) -> Result<PathBuf, LinkError> {
    let bridge = bridge_for_library(lib_name).ok_or_else(|| LinkError::MissingBridge {
        name: lib_name.to_string(),
        archive: None,
        env_var: None,
        searched: Vec::new(),
        override_dir: None,
    })?;
    bridge.archive_path()
}

/// A typed plan after known bridge names have been resolved as far as possible.
#[derive(Debug)]
pub struct BridgeResolution {
    /// Plan with located bridges converted to exact archive paths.
    pub plan: LinkPlan,
    /// Whether any requested bridge needs `libdl` on Linux.
    pub needs_libdl: bool,
}

/// Resolves a `--with-<flag>` name to its bridge linker library name.
pub fn bridge_lib_for_flag(flag: &str) -> Option<&'static str> {
    BRIDGES
        .iter()
        .find(|bridge| bridge.flag_name == flag)
        .map(|bridge| bridge.lib_name)
}

/// Applies normal source freshness rules to a bridge retained by the REPL executable cache.
pub fn cached_archive_is_current(name: &str, archive: &Path) -> bool {
    let Some(bridge) = BRIDGES.iter().find(|bridge| bridge.lib_name == name) else {
        return false;
    };
    let Some(filename) = archive.file_name().and_then(|name| name.to_str()) else { return false; };
    if let Some(directory) = std::env::var_os(bridge.env_var) {
        return Path::new(&directory).join(filename) == archive;
    }
    if bridge.find_named_archive(filename).as_deref() != Some(archive) { return false; }
    bridge.find_workspace().is_none_or(|workspace| !bridge.sources_are_newer_than(&workspace, archive))
}

/// Returns all accepted `--with-<flag>` suffixes in stable table order.
pub fn crate_flag_names() -> Vec<&'static str> {
    BRIDGES.iter().map(|bridge| bridge.flag_name).collect()
}

/// Maps a `--with-<flag>` suffix to the archive filename it resolves to.
///
/// Exists so a shipped compiler can name the archives it needs without anyone
/// writing that list down a second time: `--print-capabilities` reports this
/// projection of the table, and the release probe checks the tarball against
/// what the binary inside it says. A bridge added to `BRIDGES` is therefore
/// carried into the packaging check by the same edit that declares it.
pub fn archive_filename_for_flag(flag: &str) -> Option<String> {
    BRIDGES
        .iter()
        .find(|bridge| bridge.flag_name == flag)
        .map(BridgeStaticlib::archive_filename)
}

/// Returns bridge library/flag pairs present in one planned named-library set.
pub fn bridges_in(
    link_libraries: &[String],
) -> Vec<(&'static str, &'static str)> {
    BRIDGES
        .iter()
        .filter(|bridge| {
            link_libraries
                .iter()
                .any(|library| library == bridge.lib_name)
        })
        .map(|bridge| (bridge.lib_name, bridge.flag_name))
        .collect()
}

/// Maps one bridge library name to the PHP extensions identified by linking that bridge.
pub fn php_extensions_for_lib(lib_name: &str) -> &'static [&'static str] {
    bridge_for_library(lib_name).map_or(&[], |bridge| bridge.php_extensions)
}

/// Replaces located named bridge libraries with exact archive items and adds metadata.
///
/// `platform` decides whether the table's `apple_libraries` are appended: they are Apple
/// SDK libraries (`-liconv` for the xml bridge) that a Linux link must never see.
pub fn resolve(
    plan: &LinkPlan,
    forced_whole_archive: &[String],
    platform: Platform,
) -> Result<BridgeResolution, LinkError> {
    // Computed ONCE, ahead of the per-bridge loop below: whether THIS program's link plan
    // needs `elephc_curl` at all, regardless of which bridge in the plan is being resolved
    // right now. Only `elephc_magician`'s locator branch below reads it — see
    // `BridgeStaticlib::magician_curl_archive_path`'s own doc for why linking `eval()`
    // together with curl needs a build of that bridge distinct from the plain one.
    let needs_curl = plan_requires_library(plan, "elephc_curl");
    resolve_with(plan, forced_whole_archive, platform, |bridge| {
        if bridge.lib_name == "elephc_magician" && needs_curl {
            bridge.magician_curl_archive_path()
        } else {
            bridge.archive_path()
        }
    })
}

/// Returns whether `plan` names `library` anywhere, as either an already-resolved
/// `StaticArchive` (a codegen test harness supplies these directly) or a `NamedLibrary`
/// still waiting on bridge resolution (the production compile path).
pub fn plan_requires_library(plan: &LinkPlan, library: &str) -> bool {
    plan.items().iter().any(|item| match item {
        LinkItem::NamedLibrary { name, .. } => name == library,
        LinkItem::StaticArchive {
            origin: LinkOrigin::Bridge { name },
            ..
        } => name == library,
        _ => false,
    })
}

/// Resolves bridges through an injected locator so missing-path behavior is deterministic in tests.
pub fn resolve_with<F>(
    plan: &LinkPlan,
    forced_whole_archive: &[String],
    platform: Platform,
    mut locate: F,
) -> Result<BridgeResolution, LinkError>
where
    F: FnMut(&BridgeStaticlib) -> Result<PathBuf, LinkError>,
{
    let plan = plan.without_redundant_embedded_bridges();
    let mut located: HashMap<&'static str, PathBuf> = HashMap::new();
    let mut bridge_paths = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut metadata = BridgeLinkMetadata::new(platform);
    let mut ordered = Vec::with_capacity(plan.items().len());

    for item in plan.items() {
        if let LinkItem::StaticArchive {
            path,
            origin: LinkOrigin::Bridge { name },
            ..
        } = item
        {
            if let Some(bridge) = bridge_for_library(name) {
                validate_archive_path(name, path.clone())?;
                metadata.record(bridge);
            } else {
                validate_archive_path(name, path.clone())?;
            }
            ordered.push(item.clone());
            continue;
        }
        let LinkItem::NamedLibrary { name, .. } = item else {
            ordered.push(item.clone());
            continue;
        };
        let Some(bridge) = bridge_for_library(name) else {
            ordered.push(item.clone());
            continue;
        };

        metadata.record(bridge);

        let archive = match located.get(bridge.lib_name) {
            Some(archive) => archive.clone(),
            None => {
                let archive = locate(bridge)?;
                located.insert(bridge.lib_name, archive.clone());
                archive
            }
        };
        if let Some(parent) = archive.parent() {
            let parent = parent.to_path_buf();
            if seen_paths.insert(parent.clone()) {
                bridge_paths.push(LinkItem::SearchPath(parent));
            }
        }
        let forced = forced_whole_archive
            .iter()
            .any(|forced| forced == bridge.lib_name);
        ordered.push(LinkItem::bridge_archive(
            archive,
            bridge.lib_name,
            bridge.whole_archive || forced,
        ));
    }

    // Apple system libraries first, then frameworks: both trail every archive in the
    // plan (bridge and managed alike) so a static `libxml2.a` member pulled in above
    // still finds `-liconv` to its right under a single left-to-right scan. A library the
    // plan already names (the checker requires `iconv` for `mb_*` and for `eval()`) is
    // dropped from its earlier position rather than named twice, which `ld` warns about;
    // the trailing position satisfies every archive the earlier one did.
    ordered.retain(|item| {
        !matches!(item, LinkItem::NamedLibrary { name, .. }
            if metadata.seen_apple_libraries.contains(name.as_str()))
    });
    ordered.extend(metadata.apple_libraries);
    ordered.extend(metadata.frameworks);
    let mut plan = LinkPlan::from_items(ordered);
    plan.prepend(bridge_paths);
    Ok(BridgeResolution {
        plan,
        needs_libdl: metadata.needs_libdl,
    })
}

/// Table-driven runtime, framework and Apple-library metadata accumulated across every
/// requested bridge while one plan is resolved.
pub struct BridgeLinkMetadata {
    /// Platform being linked; decides whether `apple_libraries` are emitted at all.
    pub platform: Platform,
    /// Whether any requested bridge needs `libdl` on Linux.
    pub needs_libdl: bool,
    /// Apple frameworks, in first-seen table order, without duplicates.
    pub frameworks: Vec<LinkItem>,
    /// Apple frameworks already recorded.
    pub seen_frameworks: HashSet<&'static str>,
    /// Apple-only `-l<name>` system libraries, in first-seen table order, without duplicates.
    pub apple_libraries: Vec<LinkItem>,
    /// Apple-only system libraries already recorded.
    pub seen_apple_libraries: HashSet<&'static str>,
}

impl BridgeLinkMetadata {
    /// Starts an empty accumulator for one link on `platform`.
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            needs_libdl: false,
            frameworks: Vec::new(),
            seen_frameworks: HashSet::new(),
            apple_libraries: Vec::new(),
            seen_apple_libraries: HashSet::new(),
        }
    }

    /// Accumulates one requested bridge's table metadata.
    ///
    /// Frameworks are recorded regardless of platform (the Linux renderer ignores
    /// `LinkItem::Framework`), but `apple_libraries` become `NamedLibrary` items — which
    /// every renderer emits as `-l<name>` — so they are recorded on Apple targets only.
    pub fn record(&mut self, bridge: &BridgeStaticlib) {
        self.needs_libdl |= bridge.needs_libdl;
        for framework in bridge.apple_frameworks {
            if self.seen_frameworks.insert(*framework) {
                self.frameworks
                    .push(LinkItem::Framework((*framework).to_string()));
            }
        }
        if self.platform != Platform::MacOS {
            return;
        }
        for library in bridge.apple_libraries {
            if self.seen_apple_libraries.insert(*library) {
                self.apple_libraries.push(LinkItem::named_runtime(*library));
            }
        }
    }
}

/// Accepts only non-empty regular archive files without following symbolic links.
/// Exact-path failures report that path without unrelated fallback search directories.
pub fn validate_archive_path(name: &str, archive: PathBuf) -> Result<PathBuf, LinkError> {
    let valid = std::fs::symlink_metadata(&archive)
        .map(|metadata| metadata.file_type().is_file() && metadata.len() > 0)
        .unwrap_or(false);
    if valid {
        Ok(archive)
    } else {
        Err(LinkError::MissingBridge {
            name: name.to_string(),
            archive: Some(archive.display().to_string()),
            env_var: None,
            searched: Vec::new(),
            override_dir: None,
        })
    }
}

/// The command line's search directories: the executable's directory and its sibling `lib/`,
/// then `CARGO_TARGET_DIR` and `target/`, debug before release.
fn command_line_search_dirs() -> Vec<PathBuf> {
    let Some(executable_dir) = std::env::current_exe()
        .ok()
        .and_then(|executable| executable.parent().map(Path::to_path_buf))
    else {
        return vec![PathBuf::from("target/debug"), PathBuf::from("target/release")];
    };
    let mut candidates = vec![
        executable_dir.clone(),
        executable_dir
            .parent()
            .map(|parent| parent.join("lib"))
            .unwrap_or_default(),
    ];
    if let Ok(target_dir) = std::env::var("CARGO_TARGET_DIR") {
        if !target_dir.is_empty() {
            candidates.push(PathBuf::from(&target_dir).join("debug"));
            candidates.push(PathBuf::from(target_dir).join("release"));
        }
    }
    candidates.push(PathBuf::from("target/debug"));
    candidates.push(PathBuf::from("target/release"));
    candidates
}

/// Returns the first `directory/filename` entry present in `directories`, in order.
///
/// Presence is the directory entry itself, read without following symbolic links, so a
/// dangling link stops the search and reaches `validate_archive_path` as the invalid file it
/// is, instead of being skipped the way `Path::exists()` would (#1420).
fn first_archive_candidate(
    directories: impl IntoIterator<Item = PathBuf>,
    filename: &str,
) -> Option<PathBuf> {
    directories
        .into_iter()
        .map(|directory| directory.join(filename))
        .find(|candidate| std::fs::symlink_metadata(candidate).is_ok())
}

thread_local! {
    /// Directories `archive_search_dirs()` answers on the current test thread instead of the
    /// executable- and environment-derived list, so discovery tests drive the production path
    /// against directories they own without mutating process-wide state other tests read.
    /// While it is installed, `override_dir()` also ignores an inherited `ELEPHC_<NAME>_LIB_DIR`.
    static TEST_ARCHIVE_SEARCH_DIRS: std::cell::RefCell<Option<Vec<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// Returns the current test thread's replacement search directories, if a test installed one.
fn test_archive_search_dirs() -> Option<Vec<PathBuf>> {
    TEST_ARCHIVE_SEARCH_DIRS.with(|directories| directories.borrow().clone())
}

/// Installs (or clears, with `None`) the current thread's replacement search directories.
/// Used by the root crate's oracle tests, which run in a binary where this crate is not
/// compiled with `cfg(test)`.
pub fn set_test_archive_search_dirs(directories: Option<Vec<PathBuf>>) {
    TEST_ARCHIVE_SEARCH_DIRS.with(|slot| *slot.borrow_mut() = directories);
}

/// Returns bridge metadata for one linker library name.
pub fn bridge_for_library(name: &str) -> Option<&'static BridgeStaticlib> {
    let bridge = BRIDGES.iter().find(|bridge| bridge.lib_name == name);
    if let Some(metadata) = bridge {
        assert!(
            metadata.monitoring.is_reviewed(),
            "{} reached linker resolution without a monitoring policy",
            metadata.lib_name
        );
    }
    bridge
}

/// Returns whether any file under `directory` was modified after `instant`.
///
/// Stops at the first one, so an up-to-date tree costs a full walk and a stale one usually
/// costs much less. An unreadable entry is skipped rather than treated as newer: this decides
/// whether to SPAWN CARGO, and a directory elephc cannot read is not evidence of an edit.
pub fn any_file_newer_than(directory: &Path, instant: std::time::SystemTime) -> bool {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        // A nested `target/` is this bridge's own build output, never its input.
        if metadata.is_dir() {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            if any_file_newer_than(&path, instant) {
                return true;
            }
        } else if metadata.modified().is_ok_and(|modified| modified > instant) {
            return true;
        }
    }
    false
}

/// Returns the directories of the sibling workspace crates `crate_dir` depends on by path.
///
/// Only `path` dependencies are followed, because a sibling crate changes every time someone
/// edits it while an ordinary registry dependency is a fixed download. A path is declared in
/// the crate's own manifest, relative to `crate_dir`, or inherited with `{ workspace = true }`
/// from `inherited` (the `[workspace.dependencies]` of `workspace`), relative to `workspace`.
///
/// Workspace-root registry patches are not resolved here.
///
/// Manifest sections that cannot be read, parsed, or understood contribute nothing: this
/// decides whether to SPAWN CARGO, and an unreadable manifest is not evidence of an edit.
pub fn path_dependency_dirs(crate_dir: &Path, workspace: &Path, inherited: Option<&toml::Table>) -> Vec<PathBuf> {
    let Ok(manifest) = std::fs::read_to_string(crate_dir.join("Cargo.toml")) else {
        return Vec::new();
    };
    let Ok(parsed) = manifest.parse::<toml::Table>() else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    let roots = DependencyRoots { crate_dir, workspace, inherited };
    collect_path_dependencies(&parsed, &roots, &mut dirs);
    // `[target.'cfg(...)'.dependencies]` nests one level deeper than the three plain kinds.
    if let Some(targets) = parsed.get("target").and_then(toml::Value::as_table) {
        for entry in targets.values().filter_map(toml::Value::as_table) {
            collect_path_dependencies(entry, &roots, &mut dirs);
        }
    }
    // A wrapper target may point to a sibling crate's library source.
    dirs.extend(elephc_core::bridge_sources::external_source_crates(&parsed, crate_dir));
    // Files the sources embed from `shared/` are inputs no dependency names.
    dirs.extend(elephc_core::bridge_sources::declared_inputs(&parsed, crate_dir));
    dirs
}

/// The directories a manifest's dependency paths are relative to, and the workspace's
/// `[workspace.dependencies]` that `{ workspace = true }` entries inherit from.
struct DependencyRoots<'a> {
    /// The crate whose manifest is read: its own `path` entries are relative to it.
    crate_dir: &'a Path,
    /// The workspace root: inherited `path` entries are relative to it.
    workspace: &'a Path,
    /// The workspace root's `[workspace.dependencies]`, when it could be read.
    inherited: Option<&'a toml::Table>,
}

/// Reads the `[workspace.dependencies]` table of the workspace manifest at `workspace`, or
/// `None` when the manifest cannot be read or has no such table.
pub fn workspace_dependencies(workspace: &Path) -> Option<toml::Table> {
    let manifest = std::fs::read_to_string(workspace.join("Cargo.toml")).ok()?;
    let parsed = manifest.parse::<toml::Table>().ok()?;
    parsed.get("workspace")?.get("dependencies")?.as_table().cloned()
}

/// Appends the `path` dependency directories declared by one manifest table, resolving
/// `{ workspace = true }` entries through the workspace's own declaration.
fn collect_path_dependencies(table: &toml::Table, roots: &DependencyRoots<'_>, dirs: &mut Vec<PathBuf>) {
    for kind in ["dependencies", "dev-dependencies", "build-dependencies"] {
        let Some(dependencies) = table.get(kind).and_then(toml::Value::as_table) else {
            continue;
        };
        for (name, dependency) in dependencies {
            let Some(dependency) = dependency.as_table() else {
                continue;
            };
            if let Some(path) = dependency.get("path").and_then(toml::Value::as_str) {
                dirs.push(roots.crate_dir.join(path));
            } else if dependency.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
                let path = roots
                    .inherited
                    .and_then(|inherited| inherited.get(name))
                    .and_then(|declared| declared.get("path"))
                    .and_then(toml::Value::as_str);
                if let Some(path) = path {
                    dirs.push(roots.workspace.join(path));
                }
            }
        }
    }
}

impl BridgeStaticlib {
    /// Returns the archive filename produced by this bridge's Cargo package.
    pub fn archive_filename(&self) -> String {
        format!("lib{}.a", self.lib_name)
    }

    /// Locates this bridge archive, auto-building it in a source checkout if needed.
    pub fn archive_path(&self) -> Result<PathBuf, LinkError> {
        if let Some(located) = self.locate_outside_discovery(&self.archive_filename()) {
            return located;
        }
        if let Some(env_dir) = self.override_dir() {
            return self.validate_override_archive(&self.archive_filename(), Path::new(&env_dir));
        }
        if let Some(archive) = self.find_archive() {
            // `cargo test` builds the FFI archive with the `php-src-fixtures` feature, and Cargo
            // writes both feature profiles to the same filename. A later ordinary compile in
            // this checkout would otherwise link the test-only `zend_test` shims into a user
            // binary. Rebuild without the feature unless this process is a test/CI run that
            // deliberately wants them.
            if self.lib_name == "elephc_ffi"
                && std::env::var_os("ELEPHC_TEST_PREBUILT_BRIDGES").is_none()
                && std::env::var_os("ELEPHC_FFI_FIXTURES").is_none()
                && ffi_archive_has_fixture_symbol(&archive)
            {
                if let Some(workspace) = self.find_workspace() {
                    self.build_staticlib(&workspace);
                    if let Some(rebuilt) = self.find_archive() {
                        return self.validate_archive(rebuilt);
                    }
                }
            }
            if self.lib_name == "elephc_pdo" && super::pdo::profile_selected() {
                if let Some(workspace) = self.find_workspace() {
                    if rebuild_once(self.crate_name, || self.build_staticlib(&workspace)) {
                        if let Some(rebuilt) = self.find_archive() {
                            return self.validate_archive(rebuilt);
                        }
                    }
                }
            }
            return self.validate_archive(self.refreshed_if_stale(archive));
        }
        if let Some(workspace) = self.find_workspace() {
            // Another compilation may be building it now: wait for that, and build only when
            // the archive is still missing.
            let built = with_rebuild_lock(self.crate_name, |_| {
                self.find_archive().or_else(|| {
                    self.build_staticlib(&workspace);
                    self.find_archive()
                })
            });
            if let Some(archive) = built {
                return self.validate_archive(archive);
            }
        }
        Err(self.missing_error())
    }

    /// Locates (auto-building if needed) a curl-aware `libelephc_magician_curl.a` — a
    /// SEPARATE archive file from the plain `libelephc_magician.a` the ordinary
    /// `archive_path()` above locates, never the same slot re-purposed. This is called
    /// ONLY for the `elephc_magician` bridge, and only when this compiled program's link
    /// plan requires BOTH `elephc_magician` (it calls `eval()`) and `elephc_curl` (it —
    /// outside eval, or via `--with-curl` — uses the curl surface); see
    /// `crate::interpreter::builtins::curl`'s module doc in `elephc-magician` (mirrored
    /// here) for why a curl-aware magician build cannot be the SAME artifact a curl-free
    /// program links.
    ///
    /// A DISTINCT FILENAME, NOT a rebuild-in-place of `libelephc_magician.a`, is load-
    /// bearing: `cargo build --features curl` overwrites the very same
    /// `target/<profile>/libelephc_magician.a` a plain `cargo build` produces (Cargo does
    /// not vary a staticlib's output filename by feature set), and this `elephc`
    /// invocation is not the only one that will ever run against this checkout/install —
    /// an EARLIER program that only used `eval()` may have left a curl-free archive in
    /// place, and a LATER one will expect it back. Reusing one slot for both would make
    /// whichever program compiled most recently silently pick the OTHER program's variant:
    /// a curl-free program picking up a stale curl-aware archive would fail to link (it
    /// references `elephc_curl_*` symbols its own plan never supplies `libelephc_curl.a`
    /// for); a curl-in-eval program picking up a stale curl-free archive would fail to
    /// link for the opposite reason. A second, separately named archive makes the two
    /// coexist on disk with no risk of clobbering each other.
    ///
    /// Honors `ELEPHC_MAGICIAN_LIB_DIR` exactly like `archive_path()` does, so an
    /// installed binary (no workspace checkout to build from) can still resolve the
    /// curl-aware archive from an operator-supplied directory — and, when no override is
    /// set and no workspace can be found either, fails with a message that names the
    /// curl-aware archive specifically (`libelephc_magician_curl.a`) rather than the
    /// generic "elephc_magician missing", which would misdirect anyone troubleshooting a
    /// build where the PLAIN magician archive is present and only the curl-aware one is
    /// not.
    fn magician_curl_archive_path(&self) -> Result<PathBuf, LinkError> {
        debug_assert_eq!(self.lib_name, "elephc_magician");
        let filename = self.magician_curl_archive_filename();
        if let Some(located) = self.locate_outside_discovery(&filename) {
            return located;
        }

        if let Some(env_dir) = self.override_dir() {
            return self.validate_override_archive(&filename, Path::new(&env_dir));
        }

        if let Some(archive) = self.find_named_archive(&filename) {
            // STALENESS, mirroring `refreshed_if_stale`: skip the `cargo build` spawn
            // entirely when the archive is already newer than every magician source file.
            // Without this check every `elephc` invocation that compiles an eval()+curl
            // program pays a full `cargo build -p elephc-magician --features curl`
            // subprocess, even when nothing changed since the last one.
            let Some(workspace) = self.find_workspace() else {
                return self.validate_archive(archive);
            };
            if !self.sources_are_newer_than(&workspace, &archive) {
                return self.validate_archive(archive);
            }
            // Once per process, as for the plain archive; a compilation that finds the rebuild
            // already running waits for it and links what it produced.
            let mut built = Ok(());
            rebuild_once(CURL_MAGICIAN_REBUILD, || {
                built = self.build_magician_curl_staticlib(&workspace, &filename);
            });
            built?;
            return self.validate_archive(self.magician_curl_missing_error_if_absent(&filename)?);
        }

        let Some(workspace) = self.find_workspace() else {
            return Err(self.magician_curl_missing_error());
        };
        let archive = with_rebuild_lock(CURL_MAGICIAN_REBUILD, |_| match self.find_named_archive(&filename) {
            Some(archive) => Ok(archive),
            None => {
                self.build_magician_curl_staticlib(&workspace, &filename)?;
                self.magician_curl_missing_error_if_absent(&filename)
            }
        })?;
        self.validate_archive(archive)
    }

    /// Resolves `filename` without the command line's discovery when the compilation's locator
    /// asks for that: from explicit directories, or as unavailable. `None` leaves the lookup to
    /// discovery (the command line, or the compiler's own source tree).
    fn locate_outside_discovery(&self, filename: &str) -> Option<Result<PathBuf, LinkError>> {
        match locator::active() {
            BridgeLocator::Discover | BridgeLocator::SourceTree => None,
            BridgeLocator::Directories(directories) => {
                Some(self.archive_in_directories(filename, &directories))
            }
            BridgeLocator::Bundle { target, settings } => {
                let carried = super::bundle_archives(target)
                    .iter()
                    .any(|archive| archive.file_name == filename);
                if !carried {
                    return Some(Err(LinkError::Bundle {
                        name: self.lib_name.to_string(),
                        message: format!(
                            "the {} bridge bundle does not carry {filename}: this bridge is not \
                             built for {}",
                            target.as_str(),
                            target.as_str()
                        ),
                        recovery: None,
                    }));
                }
                Some(match locator::bundle_lib_dir(target, &settings) {
                    Ok(lib_dir) => self.archive_in_directories(filename, &[lib_dir]),
                    Err(error) => Err(LinkError::Bundle {
                        name: self.lib_name.to_string(),
                        message: error.message,
                        recovery: error.recovery,
                    }),
                })
            }
            BridgeLocator::Unavailable => Some(Err(LinkError::MissingBridge {
                name: self.lib_name.to_string(),
                archive: Some(filename.to_string()),
                env_var: None,
                searched: Vec::new(),
                override_dir: None,
            })),
        }
    }

    /// Finds `filename` in the first of `directories` that has an entry for it, which must be a
    /// usable archive. No environment override, no auto-build: the directories are the answer.
    fn archive_in_directories(
        &self,
        filename: &str,
        directories: &[PathBuf],
    ) -> Result<PathBuf, LinkError> {
        let searched = |count: usize| -> Vec<String> {
            directories[..count]
                .iter()
                .map(|directory| directory.display().to_string())
                .collect()
        };
        let found = directories
            .iter()
            .position(|directory| std::fs::symlink_metadata(directory.join(filename)).is_ok());
        let Some(index) = found else {
            return Err(LinkError::MissingBridge {
                name: self.lib_name.to_string(),
                archive: Some(filename.to_string()),
                env_var: None,
                searched: searched(directories.len()),
                override_dir: None,
            });
        };
        let archive = directories[index].join(filename);
        validate_archive_path(self.lib_name, archive.clone()).map_err(|_| LinkError::MissingBridge {
            name: self.lib_name.to_string(),
            archive: Some(archive.display().to_string()),
            env_var: None,
            searched: searched(index + 1),
            override_dir: None,
        })
    }

    /// The curl-aware magician archive's own filename — distinct from
    /// `archive_filename()`'s plain `libelephc_magician.a`.
    pub fn magician_curl_archive_filename(&self) -> String {
        format!("lib{}_curl.a", self.lib_name)
    }

    /// A `LinkError` that names the curl-aware archive specifically, not just
    /// `elephc_magician` (which `missing_error()` would report, and which is misleading
    /// here: the PLAIN magician archive may be present and fine — only the curl-aware
    /// build is missing, so the message should say so and suggest the fix).
    fn magician_curl_missing_error(&self) -> LinkError {
        match self.missing_archive_error(&self.magician_curl_archive_filename()) {
            LinkError::MissingBridge {
                archive,
                env_var,
                searched,
                override_dir,
                ..
            } => LinkError::MissingBridge {
                name: format!(
                    "{} (curl-aware build for eval()+curl programs — run elephc from an elephc \
                     source checkout to have it built automatically)",
                    self.lib_name
                ),
                archive,
                env_var,
                searched,
                override_dir,
            },
            other => other,
        }
    }

    /// Re-locates `filename` after a build attempt, or returns the same accurate
    /// curl-aware-archive error `magician_curl_archive_path` uses everywhere else —
    /// never silently falling back to a stale/previous archive when the build (or the
    /// copy inside it) did not actually produce a fresh one at this path.
    fn magician_curl_missing_error_if_absent(&self, filename: &str) -> Result<PathBuf, LinkError> {
        self.find_named_archive(filename)
            .ok_or_else(|| self.magician_curl_missing_error())
    }

    /// `find_archive()`'s search, generalized to an arbitrary archive filename so the
    /// curl-aware variant can reuse the same candidate-directory list.
    fn find_named_archive(&self, filename: &str) -> Option<PathBuf> {
        first_archive_candidate(self.archive_search_dirs(), filename)
    }

    /// Returns the directory a curl-aware archive build should COPY its result into: the
    /// same directory `find_named_archive`'s (and `find_archive`'s) FIRST candidate
    /// checks, `current_exe()`'s own parent — the directory this running `elephc` binary
    /// itself lives in, which is where every other bridge archive it already resolved
    /// came from. Falling back to `CARGO_TARGET_DIR`/`<profile>` and then
    /// `workspace/target/<profile>` mirrors `find_named_archive`'s remaining candidates in
    /// the same priority order, so whatever this returns is always a location the SAME
    /// discovery function that will look for the result would actually find it at.
    ///
    /// A library compilation that builds from the compiler's source tree searches only that
    /// tree's Cargo output, so the copy goes to the directory of the profile it built there.
    pub fn magician_curl_destination_dir(&self, workspace: &Path, release: bool) -> PathBuf {
        if locator::active() == BridgeLocator::SourceTree {
            let tree = locator::compiler_source_tree();
            return cargo_output_dir(
                &tree,
                Some(locator::library_bridge_target_dir(&tree).as_os_str()),
                std::env::var_os("CARGO_BUILD_TARGET").as_deref(),
                release,
            );
        }
        if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
            return dir;
        }
        if let Ok(target_dir) = std::env::var("CARGO_TARGET_DIR") {
            if !target_dir.is_empty() {
                return PathBuf::from(target_dir).join(if release { "release" } else { "debug" });
            }
        }
        workspace.join(if release { "target/release" } else { "target/debug" })
    }

    /// Builds `elephc-magician` with `--features curl` and copies the resulting
    /// `libelephc_magician.a` to `filename` (the curl-aware archive's own name) in
    /// `magician_curl_destination_dir`'s directory. Cargo's own `libelephc_magician.a`
    /// output slot inside the ISOLATED `--target-dir` below is never the shared workspace
    /// one, so this never overwrites the plain archive `archive_path()` locates.
    ///
    /// SURFACES BOTH THE BUILD AND THE COPY AS ERRORS, never silently swallowed: an
    /// earlier version of this function discarded both (`let _ = command.status()`, `let _
    /// = fs::copy(...)`), which meant a failed `cargo build` OR a failed copy (e.g. the
    /// destination directory not existing, which it never created either) left
    /// `find_named_archive` reporting a generic, misleading `MissingBridge("elephc_magician")`
    /// for what was actually a link-preparation failure with a real, discoverable cause.
    fn build_magician_curl_staticlib(&self, workspace: &Path, filename: &str) -> Result<(), LinkError> {
        let release = compiler_runs_from_release_profile();
        // `--target-dir` ISOLATION IS LOAD-BEARING, not an optimization. Cargo names a
        // staticlib's output `lib<crate>.a` regardless of which features built it — it
        // does NOT vary the filename by feature set — so a PLAIN `cargo build -p
        // elephc-magician --features curl` run against the WORKSPACE's ordinary
        // `target/<profile>/` would overwrite the very same `libelephc_magician.a` a
        // curl-free consumer expects to keep finding there. An earlier version of this
        // function did exactly that (build into the shared target dir, then copy the
        // result aside) and left a curl-aware `libelephc_magician.a` behind as a side
        // effect: the NEXT `elephc` invocation for a curl-free eval program picked up
        // that contaminated archive, which references `elephc_curl_*` symbols its own
        // link plan never supplies — a link failure for a program that used to compile
        // cleanly. Building into a SEPARATE `target-dir` (this bridge's own, not the
        // shared one) means this command never writes to the shared
        // `target/<profile>/libelephc_magician.a` path at all, so the plain archive
        // `archive_path()` locates is never at risk from this build running at any point.
        let curl_target_dir = workspace.join("target/elephc-magician-curl-build");
        let mut command = Command::new("cargo");
        command.args([
            "build",
            "-p",
            self.crate_name,
            "--features",
            "curl",
            "--target-dir",
        ]);
        command.arg(&curl_target_dir);
        if release {
            command.arg("--release");
        }
        let succeeded = run_bridge_cargo(command.current_dir(workspace))
            .map_err(|_| self.magician_curl_missing_error())?;
        if !succeeded {
            return Err(self.magician_curl_missing_error());
        }
        // The inherited `CARGO_BUILD_TARGET` puts the product under the triple's directory.
        let profile_dir = cargo_output_dir(
            workspace,
            Some(curl_target_dir.as_os_str()),
            std::env::var_os("CARGO_BUILD_TARGET").as_deref(),
            release,
        );
        let built = profile_dir.join(self.archive_filename());
        let destination_dir = self.magician_curl_destination_dir(workspace, release);
        std::fs::create_dir_all(&destination_dir).map_err(|_| self.magician_curl_missing_error())?;
        publish_archive(&built, &destination_dir.join(filename))
            .map_err(|_| self.magician_curl_missing_error())?;
        Ok(())
    }

    /// Validates a fallback-discovered archive and retains the search context on failure.
    pub fn validate_archive(&self, archive: PathBuf) -> Result<PathBuf, LinkError> {
        validate_archive_path(self.lib_name, archive.clone())
            .map_err(|_| self.invalid_discovered_archive_error(&archive))
    }

    /// Names the invalid archive and only the fallback directories reached before finding it.
    pub fn invalid_discovered_archive_error(&self, archive: &Path) -> LinkError {
        let filename = archive.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        let directories = self.archive_search_dirs();
        let searched = directories
            .iter()
            .position(|directory| directory.join(filename).as_path() == archive)
            .map(|last| {
                directories[..=last]
                    .iter()
                    .map(|directory| directory.display().to_string())
                    .collect()
            })
            .unwrap_or_default();
        LinkError::MissingBridge {
            name: self.lib_name.to_string(),
            archive: Some(archive.display().to_string()),
            env_var: Some(self.env_var.to_string()),
            searched,
            override_dir: None,
        }
    }

    /// Creates the structured error used by discovery and invalid environment overrides.
    ///
    /// Carries the archive, the override variable and the directories actually consulted, so
    /// the diagnostic can say how to fix it. A binary copied out of its build tree used to
    /// fail here with only the bridge's linker name (issue #517).
    pub fn missing_error(&self) -> LinkError {
        self.missing_archive_error(&self.archive_filename())
    }

    /// [`Self::missing_error`] for an archive filename other than this bridge's default one —
    /// the curl-aware magician build, whose absence must not be reported as the plain
    /// archive's.
    fn missing_archive_error(&self, filename: &str) -> LinkError {
        LinkError::MissingBridge {
            name: self.lib_name.to_string(),
            archive: Some(filename.to_string()),
            env_var: Some(self.env_var.to_string()),
            searched: self
                .archive_search_dirs()
                .iter()
                .map(|directory| directory.display().to_string())
                .collect(),
            override_dir: None,
        }
    }

    /// The error for an override directory that does not hold `filename`.
    ///
    /// An override does not join the search, it REPLACES it: `archive_path` returns on the
    /// override before a single fallback is consulted. Reporting the fallbacks here would
    /// claim a search that never ran, and — worse — the generic advice ("keep the archives
    /// next to the elephc binary") names a location this run will not look at while the
    /// variable stays set. So the message lists the one directory that was actually read and
    /// says the override is what stopped the rest.
    fn missing_override_error(&self, filename: &str, directory: &Path) -> LinkError {
        LinkError::MissingBridge {
            name: self.lib_name.to_string(),
            archive: Some(filename.to_string()),
            env_var: Some(self.env_var.to_string()),
            searched: vec![directory.display().to_string()],
            override_dir: Some(directory.display().to_string()),
        }
    }

    /// The error for an override directory whose `filename` entry exists but is not a usable
    /// archive: an empty file, a directory, or a symbolic link, dangling or not.
    ///
    /// The entry's full path is the `archive`, which is what the message recognizes as an
    /// invalid file to replace rather than a missing one to put in place (#1418).
    fn invalid_override_error(&self, archive: &Path, directory: &Path) -> LinkError {
        LinkError::MissingBridge {
            name: self.lib_name.to_string(),
            archive: Some(archive.display().to_string()),
            env_var: Some(self.env_var.to_string()),
            searched: vec![directory.display().to_string()],
            override_dir: Some(directory.display().to_string()),
        }
    }

    /// Validates an archive named by the environment override, reporting the override.
    ///
    /// `filename` is passed rather than assumed: the curl-aware magician resolves a DIFFERENT
    /// archive through the same variable, and reporting the plain `libelephc_magician.a` for
    /// it would send someone looking for a file that is present and fine. An entry that is
    /// present but invalid is reported at its path, not as missing.
    pub fn validate_override_archive(
        &self,
        filename: &str,
        directory: &Path,
    ) -> Result<PathBuf, LinkError> {
        let archive = directory.join(filename);
        let present = std::fs::symlink_metadata(&archive).is_ok();
        validate_archive_path(self.lib_name, archive.clone()).map_err(|_| {
            if present {
                self.invalid_override_error(&archive, directory)
            } else {
                self.missing_override_error(filename, directory)
            }
        })
    }

    /// Returns this bridge's non-empty `ELEPHC_<NAME>_LIB_DIR` override directory, if set.
    ///
    /// A test that installed its own search directories on this thread gets `None`: it replaces
    /// the whole environment-derived lookup, so an override inherited from the developer's
    /// shell cannot short-circuit the discovery it sets up.
    pub fn override_dir(&self) -> Option<String> {
        if test_archive_search_dirs().is_some() || locator::active() == BridgeLocator::SourceTree {
            return None;
        }
        std::env::var(self.env_var).ok().filter(|directory| !directory.is_empty())
    }

    /// The directories an archive is looked for in, in the order they are tried.
    ///
    /// Shared by [`Self::find_archive`], [`Self::find_named_archive`] and
    /// [`Self::missing_error`], so the list the diagnostic prints is by construction the list
    /// that was searched, rather than a second copy that can drift from it.
    ///
    /// The environment override is deliberately NOT here: it short-circuits discovery in
    /// `archive_path` before any of these are consulted, and the message names it separately
    /// as the way out rather than as somewhere that was checked.
    pub fn archive_search_dirs(&self) -> Vec<PathBuf> {
        if let Some(directories) = test_archive_search_dirs() {
            return directories;
        }
        match locator::active() {
            BridgeLocator::SourceTree => {
                locator::source_tree_output_dirs(&locator::compiler_source_tree())
            }
            _ => {
                let mut directories = command_line_search_dirs();
                match locator::command_line_bundle() {
                    Some((lib_dir, true)) => directories.insert(0, lib_dir),
                    Some((lib_dir, false)) => directories.push(lib_dir),
                    None => {}
                }
                directories
            }
        }
    }

    /// Returns the first installed or source-tree candidate containing this archive.
    pub fn find_archive(&self) -> Option<PathBuf> {
        self.find_named_archive(&self.archive_filename())
    }

    /// Rebuilds `archive` when this checkout's sources have moved past it.
    ///
    /// An EXISTING archive used to be trusted unconditionally, so a bridge edited after the
    /// last `cargo build` was linked in its old form. That fails as `Undefined symbols` naming
    /// a symbol the source plainly defines — a message that accuses the code rather than the
    /// stale file, and `cargo test` never refreshes a staticlib because it only needs the
    /// crate's rlib.
    ///
    /// Cargo is the real staleness oracle, but asking it costs a process spawn on every link,
    /// and elephc is spawned once per compiled program. The mtime comparison is the cheap
    /// pre-filter that decides whether that spawn is worth making: it stays silent on the
    /// overwhelmingly common up-to-date path, and the rebuild it does trigger makes the
    /// archive newer than the sources, so the next link goes quiet again.
    ///
    /// Every failure here — no workspace, unreadable metadata, a build that does not help —
    /// falls through to the archive we already had. This can only improve on the old
    /// behaviour, never replace a working link with an error.
    /// The attempt is made AT MOST ONCE per process, and that bound is load-bearing rather
    /// than an optimisation. Cargo, not this check, decides whether to rebuild; when it
    /// declines, the archive keeps its old timestamp and still looks stale. Without the bound
    /// every link would spawn cargo again forever, turning a rare staleness into a permanent
    /// tax on a compiler's hot path.
    fn refreshed_if_stale(&self, archive: PathBuf) -> PathBuf {
        let Some(workspace) = self.find_workspace() else {
            return archive;
        };
        if !rebuild_supersedes(&archive, &rebuild_output_dir(&workspace), &self.archive_search_dirs()) {
            // The rebuild can only ever write Cargo's own output directory, so an archive
            // found anywhere else is one it cannot refresh. Two very different situations
            // reach this point and they must not be reported the same way:
            //
            // - A CI shard unpacks the bridges somewhere under the runner's temp directory and
            //   clones the checkout beside them, so every archive here looks stale. That is the
            //   case this skip exists for, and the tests on those shards assert an empty
            //   stderr, so saying anything breaks them.
            // - A `build.target-dir` in a Cargo config, or a custom profile, means Cargo writes
            //   somewhere this function does not guess, and a genuinely stale bridge would be
            //   linked without a word.
            //
            // They are indistinguishable without resolving Cargo's own configuration, so the
            // diagnostic is opt-in: silent by default, and available on request.
            if std::env::var_os(UNREBUILDABLE_BRIDGE_DIAGNOSTIC).is_some()
                && self.sources_are_newer_than(&workspace, &archive)
                && self.warn_once_about_unrebuildable_archive()
            {
                elephc_core::errors::sink::emit_line(
                    elephc_core::errors::sink::LineSeverity::Warning,
                    format!(
                        "warning: {} looks stale but sits outside this build's output directory ({}); \
                         cargo cannot refresh it there, so it is linked as-is",
                        archive.display(),
                        rebuild_output_dir(&workspace).display()
                    ),
                );
            }
            return archive;
        }
        if !self.sources_are_newer_than(&workspace, &archive) {
            return archive;
        }
        // Whether this compilation rebuilt it or waited for another one that did, the archive
        // on disk now is the one to link.
        rebuild_once(self.crate_name, || self.build_staticlib(&workspace));
        self.find_archive().unwrap_or(archive)
    }

    /// Returns true the first time this bridge reports an archive it cannot rebuild.
    ///
    /// Separate from [`rebuild_once`] so the diagnostic never consumes the
    /// once-per-process rebuild budget: the two answer different questions and a link that
    /// only warned must still be able to rebuild later.
    fn warn_once_about_unrebuildable_archive(&self) -> bool {
        static WARNED: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
        WARNED
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .is_ok_and(|mut warned| warned.insert(self.crate_name))
    }

    /// Returns whether any source this bridge's archive is built from is newer than `archive`.
    ///
    /// The whole crate directory is walked, not just `src`, because `Cargo.toml` and build
    /// scripts change what the archive contains too. The walk stops at the first newer file.
    ///
    /// It also follows the bridge's `path` dependencies on sibling workspace crates,
    /// transitively. Asking only about the bridge's own directory is what let issue #1204
    /// happen: `ksort()` gained a `$flags` parameter in the SHARED builtin contract, the
    /// magician's dispatch tables are generated from that contract, and nothing under
    /// `crates/elephc-magician` changed — so a cached `libelephc_magician.a` still looked
    /// fresh, was linked unrebuilt, and rejected the two-argument call with
    /// `Fatal error: eval() runtime failed`. CI never saw it because CI starts from an empty
    /// target directory.
    pub fn sources_are_newer_than(&self, workspace: &Path, archive: &Path) -> bool {
        let Ok(built_at) = std::fs::metadata(archive).and_then(|meta| meta.modified()) else {
            return false;
        };
        let inherited = workspace_dependencies(workspace);
        let mut pending = vec![workspace.join("crates").join(self.crate_name)];
        let mut visited: HashSet<PathBuf> = HashSet::new();
        while let Some(crate_dir) = pending.pop() {
            let identity = std::fs::canonicalize(&crate_dir).unwrap_or_else(|_| crate_dir.clone());
            if !visited.insert(identity) {
                continue;
            }
            if any_file_newer_than(&crate_dir, built_at) {
                return true;
            }
            pending.extend(path_dependency_dirs(&crate_dir, workspace, inherited.as_ref()));
        }
        false
    }

    /// Finds the checkout this elephc was built from, if it was built from one.
    ///
    /// The compile-time manifest directory identifies the exact checkout that produced this
    /// compiler, including worktrees whose Cargo target directory is shared with another
    /// checkout. The working directory and executable ancestry remain fallbacks for relocated
    /// or installed binaries where that original source tree no longer exists.
    ///
    /// An installed binary has neither, and correctly gets `None`: `/usr/local/bin/elephc` has
    /// no ancestor carrying elephc's crates, so nothing tries to run cargo on a user's machine.
    pub fn find_workspace(&self) -> Option<PathBuf> {
        let manifest = format!("crates/{}/Cargo.toml", self.crate_name);
        let compiled_from = locator::compiler_source_tree();
        if compiled_from.join(&manifest).exists() {
            return Some(compiled_from);
        }
        // A library compilation builds only from the tree it was compiled from: the working
        // directory and the executable belong to the program embedding the compiler.
        if locator::active() == BridgeLocator::SourceTree {
            return None;
        }
        let from_cwd = std::env::current_dir()
            .ok()
            .and_then(|cwd| Self::ancestor_carrying(&cwd, &manifest));
        if from_cwd.is_some() {
            return from_cwd;
        }
        let from_executable = std::env::current_exe()
            .ok()
            .and_then(|executable| Self::ancestor_carrying(&executable, &manifest));
        from_executable
    }

    /// Returns the nearest ancestor of `start` that carries `manifest`.
    pub fn ancestor_carrying(start: &Path, manifest: &str) -> Option<PathBuf> {
        start
            .ancestors()
            .find(|directory| directory.join(manifest).exists())
            .map(Path::to_path_buf)
    }

    /// Best-effort builds this bridge in the active debug or release profile.
    fn build_staticlib(&self, workspace: &Path) {
        // Best effort: a failed build leaves the lookup to report the missing archive, after
        // cargo's own explanation.
        let _ = run_bridge_cargo(&mut self.staticlib_command(workspace));
    }

    /// The `cargo build` that [`Self::build_staticlib`] runs in `workspace`.
    ///
    /// A library compilation builds in its own target directory, never the one a `build.rs`
    /// calling the library may be building in (see [`locator::library_bridge_target_dir`]).
    pub fn staticlib_command(&self, workspace: &Path) -> Command {
        let release = compiler_runs_from_release_profile();
        let mut command = Command::new("cargo");
        command.args(["build", "-p", self.crate_name]);
        if locator::active() == BridgeLocator::SourceTree {
            command.arg("--target-dir").arg(locator::library_bridge_target_dir(workspace));
        }
        if self.lib_name == "elephc_pdo" {
            let features = super::pdo::cargo_features();
            if !features.is_empty() {
                command.args(["--features", &features.join(",")]);
            }
        }
        if release {
            command.arg("--release");
        }
        command.current_dir(workspace);
        command
    }
}

/// Runs a bridge's `cargo build` and returns whether it succeeded.
///
/// From the command line cargo writes to the terminal as before. While the library API
/// collects output, cargo's text is captured instead: dropped on success, and on failure
/// kept as a diagnostic beside the missing-bridge error it explains.
pub fn run_bridge_cargo(command: &mut Command) -> std::io::Result<bool> {
    let (status, output) = super::command::status_capturing_when_collecting(command)?;
    if !status.success() && !output.is_empty() {
        elephc_core::errors::sink::emit_line(elephc_core::errors::sink::LineSeverity::Warning, output);
    }
    Ok(status.success())
}

/// Runs `rebuild` unless an earlier compilation in this process already ran it for `key`, and
/// returns whether it ran.
///
/// The key's lock is held for the whole rebuild, so a compilation on another thread that
/// needs the same archive waits for cargo to finish, then links the rebuilt file, instead of
/// linking the stale one or a file cargo is replacing. Once per process still bounds the
/// cargo spawns when cargo leaves the archive's timestamp unchanged.
pub fn rebuild_once(key: &'static str, rebuild: impl FnOnce()) -> bool {
    with_rebuild_lock(key, |attempted| {
        if *attempted {
            return false;
        }
        *attempted = true;
        rebuild();
        true
    })
}

/// Runs `work` holding `key`'s rebuild lock, with the flag that records whether a stale-archive
/// rebuild already ran for that key in this process.
///
/// A build of a missing archive takes the lock as well, so concurrent compilations that all
/// miss it run one cargo build and copy, and the others link its result.
fn with_rebuild_lock<T>(key: &'static str, work: impl FnOnce(&mut bool) -> T) -> T {
    static SLOTS: OnceLock<Mutex<HashMap<&'static str, std::sync::Arc<Mutex<bool>>>>> = OnceLock::new();
    let slot = {
        let mut slots = SLOTS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::sync::Arc::clone(slots.entry(key).or_default())
    };
    let mut attempted = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    work(&mut attempted)
}

/// The rebuild key of the curl-aware magician, which builds separately from the plain one.
const CURL_MAGICIAN_REBUILD: &str = "elephc-magician+curl";

/// Returns whether this compiler runs from a Cargo `release` output directory.
fn compiler_runs_from_release_profile() -> bool {
    // In the library the executable is the embedding program, whose profile says nothing
    // about which bridge build to use; the debug profile builds fastest.
    if locator::active() == BridgeLocator::SourceTree {
        return false;
    }
    std::env::current_exe()
        .ok()
        .and_then(|executable| executable.parent().map(Path::to_path_buf))
        .is_some_and(|directory| directory.file_name().is_some_and(|name| name == "release"))
}

/// Returns the directory `build_staticlib` writes its archive to.
///
/// That is Cargo's own choice for a `cargo build` run in `workspace`, which inherits this
/// process's environment, under the profile `build_staticlib` selects; a library compilation
/// names the target directory itself.
pub fn rebuild_output_dir(workspace: &Path) -> PathBuf {
    let library = (locator::active() == BridgeLocator::SourceTree)
        .then(|| locator::library_bridge_target_dir(workspace));
    let inherited = std::env::var_os("CARGO_TARGET_DIR");
    cargo_output_dir(
        workspace,
        library.as_deref().map(Path::as_os_str).or(inherited.as_deref()),
        std::env::var_os("CARGO_BUILD_TARGET").as_deref(),
        compiler_runs_from_release_profile(),
    )
}

/// Returns Cargo's output directory for a build run in `workspace`.
///
/// The root is `CARGO_TARGET_DIR` when set (relative to the workspace, where the build runs),
/// else `<workspace>/target`. `CARGO_BUILD_TARGET` adds a directory for the selected target,
/// even when it names the host; a custom target specification is named by its file stem.
pub fn cargo_output_dir(
    workspace: &Path,
    target_dir: Option<&OsStr>,
    build_target: Option<&OsStr>,
    release: bool,
) -> PathBuf {
    let mut output_dir = match target_dir.filter(|directory| !directory.is_empty()) {
        Some(directory) => workspace.join(directory),
        None => workspace.join("target"),
    };
    if let Some(target) = build_target.filter(|target| !target.is_empty()) {
        let specification = Path::new(target);
        if specification.extension().is_some_and(|extension| extension == "json") {
            output_dir.push(specification.file_stem().unwrap_or(target));
        } else {
            output_dir.push(target);
        }
    }
    output_dir.join(if release { "release" } else { "debug" })
}

/// Environment variable that makes a skipped bridge rebuild explain itself.
///
/// An archive found outside Cargo's output directory cannot be refreshed, which is normal on
/// a CI shard that unpacks the bridges into the runner's temp directory. It is ALSO what a
/// `build.target-dir` in a Cargo config or a custom profile looks like, where the skip hides
/// a genuinely stale bridge. The two are indistinguishable without resolving Cargo's own
/// configuration, and shard tests assert an empty stderr, so the explanation is opt-in.
const UNREBUILDABLE_BRIDGE_DIAGNOSTIC: &str = "ELEPHC_WARN_UNREBUILDABLE_BRIDGE";

/// Returns whether a rebuild writing into `output_dir` would replace `archive`.
///
/// An archive found anywhere else, such as beside a compiler unpacked from a nextest archive
/// on a CI shard, is one the rebuild cannot refresh: the compiler would keep linking it while
/// Cargo built a second copy from scratch. Its timestamps also say nothing about the checkout
/// beside it, which CI clones after the archive was built, so every shard used to start that
/// pointless build on its first link of each bridge and stall the tests waiting on it.
pub fn rebuild_replaces(archive: &Path, output_dir: &Path) -> bool {
    let Some(archive_dir) = archive.parent() else {
        return false;
    };
    match (std::fs::canonicalize(archive_dir), std::fs::canonicalize(output_dir)) {
        (Ok(archive_dir), Ok(output_dir)) => archive_dir == output_dir,
        _ => false,
    }
}

/// Returns whether a rebuild writing into `output_dir` makes the lookup link a fresh archive
/// instead of `archive`.
///
/// It does when the rebuild replaces `archive`, and also when `output_dir` is searched before
/// the directory `archive` was found in: a source-tree compilation builds debug archives, so
/// a stale release archive it found only because the debug one is missing is superseded by
/// the debug archive the rebuild produces. An output directory that does not exist yet is
/// compared through its nearest existing ancestor, since the rebuild creates it.
pub fn rebuild_supersedes(archive: &Path, output_dir: &Path, searched: &[PathBuf]) -> bool {
    if rebuild_replaces(archive, output_dir) {
        return true;
    }
    let (Some(archive_dir), Some(output_dir)) = (archive.parent().and_then(resolved_dir), resolved_dir(output_dir))
    else {
        return false;
    };
    let searched: Vec<Option<PathBuf>> = searched.iter().map(|directory| resolved_dir(directory)).collect();
    let position = |wanted: &PathBuf| searched.iter().position(|directory| directory.as_ref() == Some(wanted));
    matches!((position(&output_dir), position(&archive_dir)), (Some(output), Some(found)) if output < found)
}

/// Resolves `directory` through the file system. When it does not exist yet, its nearest
/// existing ancestor is resolved and the missing components are joined back: a library
/// compilation's output (`target/elephc-library-bridges/debug`) can lack two levels.
fn resolved_dir(directory: &Path) -> Option<PathBuf> {
    let mut existing = directory;
    let mut missing = Vec::new();
    loop {
        if let Ok(resolved) = std::fs::canonicalize(existing) {
            return Some(missing.iter().rev().fold(resolved, |path, name| path.join(name)));
        }
        missing.push(existing.file_name()?);
        existing = existing.parent()?;
    }
}

/// Copies a built archive to `destination` through a temporary file in the same directory,
/// renamed into place, so a compilation reading `destination` sees the previous archive or the
/// new one, never a partial copy, and a failed copy leaves the previous archive whole.
pub fn publish_archive(built: &Path, destination: &Path) -> std::io::Result<()> {
    let name = destination.file_name().unwrap_or_default().to_string_lossy();
    let partial = destination.with_file_name(format!(".{name}.{}.partial", std::process::id()));
    let published = std::fs::copy(built, &partial).and_then(|_| std::fs::rename(&partial, destination));
    if published.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    published
}

/// Returns whether an FFI archive carries the test-only `php-src-fixtures` symbols.
pub fn ffi_archive_has_fixture_symbol(path: &Path) -> bool {
    const MARKER: &[u8] = b"elephc_ffi_bug79096";
    std::fs::read(path)
        .map(|bytes| bytes.windows(MARKER.len()).any(|window| window == MARKER))
        .unwrap_or(false)
}


