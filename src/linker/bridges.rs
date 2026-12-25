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

use crate::codegen::platform::Platform;
use crate::link_plan::{LinkItem, LinkOrigin, LinkPlan};

use super::locator::{self, BridgeLocator};
use super::LinkError;

/// A Rust `staticlib` bridge that can be linked into generated programs.
pub(super) struct BridgeStaticlib {
    /// Linker library name without the `lib` prefix or archive extension.
    pub(super) lib_name: &'static str,
    /// Environment override pointing at the directory containing the archive.
    pub(super) env_var: &'static str,
    /// Cargo package that produces the archive in a source checkout.
    pub(super) crate_name: &'static str,
    /// User-facing suffix accepted by `--with-<flag_name>`.
    pub(super) flag_name: &'static str,
    /// Whether link-time side effects require the whole archive by default.
    pub(super) whole_archive: bool,
    /// Apple frameworks required by this bridge's transitive dependencies.
    pub(super) apple_frameworks: &'static [&'static str],
    /// System libraries linked by name (`-l<name>`) on Apple targets only, right where
    /// `apple_frameworks` are appended. Linux never sees them: the one entry so far,
    /// `iconv` for the libxml2-backed xml bridge, is part of glibc there, while every
    /// Apple SDK (macOS, iOS device, iOS Simulator) ships it as a separate `libiconv.tbd`.
    pub(super) apple_libraries: &'static [&'static str],
    /// Whether the Linux link needs the dynamic loader library.
    pub(super) needs_libdl: bool,
    /// Canonical PHP extensions reported when this bridge alone identifies their surfaces.
    pub(super) php_extensions: &'static [&'static str],
    /// Required monitoring decision for work crossing this bridge boundary.
    pub(super) monitoring: MonitoringPolicy,
}

/// Every Elephc bridge known to discovery and CLI flag validation.
pub(super) const BRIDGES: &[BridgeStaticlib] = &[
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
        lib_name: "elephc_pcre2",
        env_var: "ELEPHC_PCRE2_LIB_DIR",
        crate_name: "elephc-pcre2",
        flag_name: "pcre2",
        // PCRE2 POSIX-wrapper compatibility shim over libpcre2-8: no link-time
        // side effects, so a plain `-l elephc_pcre2` is sufficient.
        whole_archive: false,
        apple_frameworks: &[],
        apple_libraries: &[],
        needs_libdl: true,
        php_extensions: &["pcre"],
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
pub(super) fn locate_archive(lib_name: &str) -> Result<PathBuf, LinkError> {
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
pub(super) struct BridgeResolution {
    /// Plan with located bridges converted to exact archive paths.
    pub(super) plan: LinkPlan,
    /// Whether any requested bridge needs `libdl` on Linux.
    pub(super) needs_libdl: bool,
}

/// Resolves a `--with-<flag>` name to its bridge linker library name.
pub(super) fn bridge_lib_for_flag(flag: &str) -> Option<&'static str> {
    BRIDGES
        .iter()
        .find(|bridge| bridge.flag_name == flag)
        .map(|bridge| bridge.lib_name)
}

/// Applies normal source freshness rules to a bridge retained by the REPL executable cache.
pub(super) fn cached_archive_is_current(name: &str, archive: &Path) -> bool {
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
pub(super) fn crate_flag_names() -> Vec<&'static str> {
    BRIDGES.iter().map(|bridge| bridge.flag_name).collect()
}

/// Maps a `--with-<flag>` suffix to the archive filename it resolves to.
///
/// Exists so a shipped compiler can name the archives it needs without anyone
/// writing that list down a second time: `--print-capabilities` reports this
/// projection of the table, and the release probe checks the tarball against
/// what the binary inside it says. A bridge added to `BRIDGES` is therefore
/// carried into the packaging check by the same edit that declares it.
pub(super) fn archive_filename_for_flag(flag: &str) -> Option<String> {
    BRIDGES
        .iter()
        .find(|bridge| bridge.flag_name == flag)
        .map(BridgeStaticlib::archive_filename)
}

/// Returns bridge library/flag pairs present in one planned named-library set.
pub(super) fn bridges_in(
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
pub(super) fn php_extensions_for_lib(lib_name: &str) -> &'static [&'static str] {
    bridge_for_library(lib_name).map_or(&[], |bridge| bridge.php_extensions)
}

/// Replaces located named bridge libraries with exact archive items and adds metadata.
///
/// `platform` decides whether the table's `apple_libraries` are appended: they are Apple
/// SDK libraries (`-liconv` for the xml bridge) that a Linux link must never see.
pub(super) fn resolve(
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
fn plan_requires_library(plan: &LinkPlan, library: &str) -> bool {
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
fn resolve_with<F>(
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
struct BridgeLinkMetadata {
    /// Platform being linked; decides whether `apple_libraries` are emitted at all.
    platform: Platform,
    /// Whether any requested bridge needs `libdl` on Linux.
    needs_libdl: bool,
    /// Apple frameworks, in first-seen table order, without duplicates.
    frameworks: Vec<LinkItem>,
    /// Apple frameworks already recorded.
    seen_frameworks: HashSet<&'static str>,
    /// Apple-only `-l<name>` system libraries, in first-seen table order, without duplicates.
    apple_libraries: Vec<LinkItem>,
    /// Apple-only system libraries already recorded.
    seen_apple_libraries: HashSet<&'static str>,
}

impl BridgeLinkMetadata {
    /// Starts an empty accumulator for one link on `platform`.
    fn new(platform: Platform) -> Self {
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
    fn record(&mut self, bridge: &BridgeStaticlib) {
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
fn validate_archive_path(name: &str, archive: PathBuf) -> Result<PathBuf, LinkError> {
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

#[cfg(test)]
thread_local! {
    /// Directories `archive_search_dirs()` answers on the current test thread instead of the
    /// executable- and environment-derived list, so discovery tests drive the production path
    /// against directories they own without mutating process-wide state other tests read.
    /// While it is installed, `override_dir()` also ignores an inherited `ELEPHC_<NAME>_LIB_DIR`.
    static TEST_ARCHIVE_SEARCH_DIRS: std::cell::RefCell<Option<Vec<PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

/// Returns the current test thread's replacement search directories, if a test installed one.
#[cfg(test)]
fn test_archive_search_dirs() -> Option<Vec<PathBuf>> {
    TEST_ARCHIVE_SEARCH_DIRS.with(|directories| directories.borrow().clone())
}

/// Production builds always search the executable- and environment-derived directories.
#[cfg(not(test))]
fn test_archive_search_dirs() -> Option<Vec<PathBuf>> {
    None
}

/// Returns bridge metadata for one linker library name.
fn bridge_for_library(name: &str) -> Option<&'static BridgeStaticlib> {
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
fn any_file_newer_than(directory: &Path, instant: std::time::SystemTime) -> bool {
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
fn path_dependency_dirs(crate_dir: &Path, workspace: &Path, inherited: Option<&toml::Table>) -> Vec<PathBuf> {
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
    dirs.extend(crate::bridge_sources::external_source_crates(&parsed, crate_dir));
    // Files the sources embed from `shared/` are inputs no dependency names.
    dirs.extend(crate::bridge_sources::declared_inputs(&parsed, crate_dir));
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
fn workspace_dependencies(workspace: &Path) -> Option<toml::Table> {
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
    pub(super) fn archive_filename(&self) -> String {
        format!("lib{}.a", self.lib_name)
    }

    /// Locates this bridge archive, auto-building it in a source checkout if needed.
    fn archive_path(&self) -> Result<PathBuf, LinkError> {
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
    pub(super) fn magician_curl_archive_filename(&self) -> String {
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
    fn magician_curl_destination_dir(&self, workspace: &Path, release: bool) -> PathBuf {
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
    fn validate_archive(&self, archive: PathBuf) -> Result<PathBuf, LinkError> {
        validate_archive_path(self.lib_name, archive.clone())
            .map_err(|_| self.invalid_discovered_archive_error(&archive))
    }

    /// Names the invalid archive and only the fallback directories reached before finding it.
    fn invalid_discovered_archive_error(&self, archive: &Path) -> LinkError {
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
    fn missing_error(&self) -> LinkError {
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
    fn validate_override_archive(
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
    fn override_dir(&self) -> Option<String> {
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
    fn archive_search_dirs(&self) -> Vec<PathBuf> {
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
    fn find_archive(&self) -> Option<PathBuf> {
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
                crate::errors::sink::emit_line(
                    crate::errors::sink::LineSeverity::Warning,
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
    fn sources_are_newer_than(&self, workspace: &Path, archive: &Path) -> bool {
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
    fn find_workspace(&self) -> Option<PathBuf> {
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
    fn ancestor_carrying(start: &Path, manifest: &str) -> Option<PathBuf> {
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
    fn staticlib_command(&self, workspace: &Path) -> Command {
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
fn run_bridge_cargo(command: &mut Command) -> std::io::Result<bool> {
    let (status, output) = super::command::status_capturing_when_collecting(command)?;
    if !status.success() && !output.is_empty() {
        crate::errors::sink::emit_line(crate::errors::sink::LineSeverity::Warning, output);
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
fn rebuild_once(key: &'static str, rebuild: impl FnOnce()) -> bool {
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
fn rebuild_output_dir(workspace: &Path) -> PathBuf {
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
pub(super) fn cargo_output_dir(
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
fn rebuild_replaces(archive: &Path, output_dir: &Path) -> bool {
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
fn rebuild_supersedes(archive: &Path, output_dir: &Path, searched: &[PathBuf]) -> bool {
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
fn publish_archive(built: &Path, destination: &Path) -> std::io::Result<()> {
    let name = destination.file_name().unwrap_or_default().to_string_lossy();
    let partial = destination.with_file_name(format!(".{name}.{}.partial", std::process::id()));
    let published = std::fs::copy(built, &partial).and_then(|_| std::fs::rename(&partial, destination));
    if published.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    published
}

/// Returns whether an FFI archive carries the test-only `php-src-fixtures` symbols.
fn ffi_archive_has_fixture_symbol(path: &Path) -> bool {
    const MARKER: &[u8] = b"elephc_ffi_bug79096";
    std::fs::read(path)
        .map(|bytes| bytes.windows(MARKER.len()).any(|window| window == MARKER))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every bridge must be built and archived by CI, or its shards cannot link.
    ///
    /// A shard runs from a nextest archive with no source tree, so a bridge missing from
    /// either list fails at link time on CI while passing locally, where the compiler
    /// builds bridges on demand.
    #[test]
    fn every_bridge_is_built_and_archived_by_ci() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workflow = std::fs::read_to_string(root.join(".github/workflows/ci.yml"))
            .expect("read ci workflow");
        let archive = std::fs::read_to_string(root.join(".config/nextest.toml"))
            .expect("read nextest config");
        for bridge in BRIDGES {
            assert!(
                workflow.contains(&format!("-p {}", bridge.crate_name)),
                "{} is missing from BRIDGE_CRATES in .github/workflows/ci.yml",
                bridge.crate_name
            );
            assert!(
                archive.contains(&format!("debug/lib{}.a", bridge.lib_name)),
                "lib{}.a is missing from the archive include list in .config/nextest.toml",
                bridge.lib_name
            );
        }
    }

    /// The stale FFI archive guard recognizes the test-only fixture symbol in an archive.
    #[test]
    fn ffi_archive_fixture_marker_is_detected() {
        let dir = scratch("ffi_fixture_marker");
        let with = dir.join("with.a");
        let without = dir.join("without.a");
        std::fs::write(&with, b"prefix elephc_ffi_bug79096 suffix").expect("write marker archive");
        std::fs::write(&without, b"ordinary archive").expect("write clean archive");
        assert!(ffi_archive_has_fixture_symbol(&with));
        assert!(!ffi_archive_has_fixture_symbol(&without));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Creates an empty directory unique across parallel test threads.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "elephc_bridges_{}_{}_{:?}",
            name,
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Restores the command line's locator on this test thread when dropped.
    struct ActiveLocator;

    impl ActiveLocator {
        /// Installs `locator` for the rest of the test.
        fn install(locator: BridgeLocator) -> Self {
            locator::set_active(locator);
            Self
        }
    }

    impl Drop for ActiveLocator {
        /// Puts back the command line's discovery.
        fn drop(&mut self) {
            locator::set_active(BridgeLocator::Discover);
        }
    }

    /// Explicit directories replace discovery: the first one holding the archive answers, and a
    /// missing archive is reported with exactly those directories and no override advice.
    #[test]
    fn explicit_bridge_directories_replace_discovery() {
        let root = scratch("explicit_directories");
        let (first, second) = (root.join("first"), root.join("second"));
        std::fs::create_dir_all(&first).expect("create first");
        std::fs::create_dir_all(&second).expect("create second");
        let archive = second.join("libelephc_crypto.a");
        std::fs::write(&archive, b"!<arch>\n").expect("write archive");
        let _locator = ActiveLocator::install(BridgeLocator::Directories(vec![first.clone(), second.clone()]));

        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        assert_eq!(crypto.archive_path().expect("found in the second directory"), archive);

        let tls = bridge_for_library("elephc_tls").expect("tls bridge");
        let error = tls.archive_path().expect_err("tls is in neither directory");
        let LinkError::MissingBridge { archive, env_var, searched, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(archive.as_deref(), Some("libelephc_tls.a"));
        assert!(env_var.is_none(), "a library compilation has no environment override to suggest");
        assert_eq!(searched, &vec![first.display().to_string(), second.display().to_string()]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// With bridges unavailable every lookup fails without searching, naming the archive.
    #[test]
    fn unavailable_bridges_fail_without_searching() {
        let _locator = ActiveLocator::install(BridgeLocator::Unavailable);
        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        let error = crypto.archive_path().expect_err("bridges are unavailable");
        let LinkError::MissingBridge { archive, searched, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(archive.as_deref(), Some("libelephc_crypto.a"));
        assert!(searched.is_empty());
    }

    /// The source-tree locator searches only the compiler's own Cargo output directories and
    /// ignores the per-bridge environment override. Those directories follow
    /// `CARGO_TARGET_DIR`, which may lie outside the tree, so they are compared with the
    /// locator's own list rather than with the tree's path; only the library's build directory
    /// is always inside it.
    #[test]
    fn source_tree_locator_searches_only_the_compiler_tree() {
        let _locator = ActiveLocator::install(BridgeLocator::SourceTree);
        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        assert!(crypto.override_dir().is_none());
        let tree = locator::compiler_source_tree();
        let searched = crypto.archive_search_dirs();
        assert_eq!(searched, locator::source_tree_output_dirs(&tree));
        assert!(searched[0].starts_with(locator::library_bridge_target_dir(&tree)));
        assert_eq!(crypto.find_workspace(), Some(tree));
    }

    /// The checkout root is found from a nested starting point, and absent trees answer `None`.
    ///
    /// This is what lets an elephc invoked from a temp directory — every integration test —
    /// still locate the crates it was built from, by asking its own executable path.
    #[test]
    fn ancestor_carrying_finds_the_checkout_root() {
        let root = scratch("workspace");
        let manifest = "crates/elephc-magician/Cargo.toml";
        std::fs::create_dir_all(root.join("crates/elephc-magician")).expect("create crate dir");
        std::fs::write(root.join(manifest), "[package]").expect("write manifest");
        let nested = root.join("deep/deeper");
        std::fs::create_dir_all(&nested).expect("create nested dir");

        assert_eq!(
            BridgeStaticlib::ancestor_carrying(&nested, manifest).as_deref(),
            Some(root.as_path())
        );
        assert!(BridgeStaticlib::ancestor_carrying(&scratch("bare"), manifest).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Verifies shared Cargo target directories cannot redirect bridge discovery to another worktree.
    #[test]
    fn bridge_workspace_prefers_the_compiler_manifest_checkout() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        assert_eq!(
            bridge.find_workspace().as_deref(),
            Some(Path::new(env!("CARGO_MANIFEST_DIR")))
        );
    }

    /// Staleness is decided by modification time, and a nested `target/` never counts.
    ///
    /// The `target/` exclusion is what keeps the check from seeing the bridge's own build
    /// output as a reason to rebuild it, which would make every link rebuild forever.
    #[test]
    fn any_file_newer_than_ignores_build_output() {
        let root = scratch("staleness");
        std::fs::write(root.join("lib.rs"), "// source").expect("write source");
        let source_time = std::fs::metadata(root.join("lib.rs"))
            .and_then(|meta| meta.modified())
            .expect("read source mtime");

        assert!(any_file_newer_than(&root, std::time::SystemTime::UNIX_EPOCH));
        assert!(!any_file_newer_than(&root, source_time));

        let output = scratch("staleness_output");
        std::fs::create_dir_all(output.join("target")).expect("create target dir");
        std::fs::write(output.join("target/libx.a"), "archive").expect("write archive");
        assert!(!any_file_newer_than(
            &output,
            std::time::SystemTime::UNIX_EPOCH
        ));

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&output);
    }

    /// A shared crate the bridge depends on by path counts as one of the bridge's own sources.
    ///
    /// Regression for issue #1204. `ksort()` gained its `$flags` parameter in the SHARED
    /// builtin contract; the magician's eval dispatch is generated from that contract but
    /// nothing under `crates/elephc-magician` changed. Walking only the bridge's own directory
    /// therefore called a pre-change `libelephc_magician.a` fresh, linked it, and the compiled
    /// program answered `Fatal error: eval() runtime failed` for a two-argument `ksort()`
    /// inside `eval()`.
    ///
    /// The edited source receives an explicit later timestamp because some CI overlay
    /// filesystems assign the same timestamp to consecutive writes.
    #[test]
    fn staleness_follows_the_bridges_path_dependencies() {
        let bridge = bridge_for_library("elephc_magician").expect("magician bridge");
        let workspace = scratch("staleness_path_deps");
        let bridge_dir = workspace.join("crates").join(bridge.crate_name);
        let shared_dir = workspace.join("crates/elephc-builtin-contract");
        let shared_source = shared_dir.join("src/lib.rs");
        std::fs::create_dir_all(bridge_dir.join("src")).expect("create bridge crate");
        std::fs::create_dir_all(shared_dir.join("src")).expect("create shared crate");
        std::fs::write(
            bridge_dir.join("Cargo.toml"),
            "[package]\nname = \"elephc-magician\"\n\n\
             [dependencies]\nelephc-builtin-contract = { path = \"../elephc-builtin-contract\" }\n",
        )
        .expect("write bridge manifest");
        std::fs::write(bridge_dir.join("src/lib.rs"), "// bridge").expect("write bridge source");
        std::fs::write(&shared_source, "// shared").expect("write shared source");

        // Written last, so nothing in either crate is newer than the archive yet.
        let archive = workspace.join("libelephc_magician.a");
        std::fs::write(&archive, "archive").expect("write archive");
        let archive_time = std::fs::metadata(&archive)
            .and_then(|metadata| metadata.modified())
            .expect("read archive mtime");
        assert!(
            !bridge.sources_are_newer_than(&workspace, &archive),
            "an archive newer than every source must not be called stale"
        );

        std::fs::write(&shared_source, "// shared, edited").expect("rewrite shared source");
        std::fs::File::options()
            .write(true)
            .open(&shared_source)
            .and_then(|source| {
                source.set_times(
                    std::fs::FileTimes::new()
                        .set_modified(archive_time + std::time::Duration::from_secs(1)),
                )
            })
            .expect("set edited source mtime");
        assert!(
            bridge.sources_are_newer_than(&workspace, &archive),
            "an edit to a path dependency must make the archive stale"
        );

        let _ = std::fs::remove_dir_all(&workspace);
    }

    /// Only an archive in the directory the rebuild writes to is ever rebuilt.
    ///
    /// Regression for CI shards, which link the bridges unpacked beside the archived compiler
    /// while their fresh checkout makes every source look newer. Each shard's first link of a
    /// bridge started a from-scratch `cargo build` into the checkout's empty `target/` that
    /// could never refresh the archive actually linked; once the dev profile was optimized,
    /// that build outlasted the slow-test limit on macOS runners and every retry restarted it.
    #[test]
    fn a_rebuild_only_answers_for_the_archive_it_would_replace() {
        let workspace = scratch("rebuild_target");
        let output_dir = workspace.join("target/debug");
        let unpacked_dir = scratch("rebuild_unpacked").join("target/debug");
        std::fs::create_dir_all(&output_dir).expect("create output dir");
        std::fs::create_dir_all(&unpacked_dir).expect("create unpacked dir");

        assert!(rebuild_replaces(&output_dir.join("libelephc_magician.a"), &output_dir));
        assert!(rebuild_replaces(
            &workspace.join("target/debug/../debug/libelephc_magician.a"),
            &output_dir
        ));
        assert!(!rebuild_replaces(&unpacked_dir.join("libelephc_magician.a"), &output_dir));
        assert!(!rebuild_replaces(
            &output_dir.join("libelephc_magician.a"),
            &workspace.join("target/absent")
        ));

        let _ = std::fs::remove_dir_all(&workspace);
        let _ = std::fs::remove_dir_all(unpacked_dir.parent().and_then(Path::parent).unwrap());
    }

    /// A source-tree compilation copies the curl-aware magician it builds into a directory its
    /// own lookup searches, rather than beside the embedding executable it never looks in.
    #[test]
    fn source_tree_curl_magician_is_copied_where_it_is_looked_for() {
        let _locator = ActiveLocator::install(BridgeLocator::SourceTree);
        let magician = BRIDGES
            .iter()
            .find(|bridge| bridge.lib_name == "elephc_magician")
            .expect("the magician bridge is in the table");
        let destination = magician.magician_curl_destination_dir(Path::new("/elsewhere"), false);
        assert_eq!(destination, magician.archive_search_dirs()[0]);
    }

    /// A library compilation builds a bridge in its own target directory, searched first and
    /// written by the rebuild, so a `build.rs` calling the library never runs a nested `cargo
    /// build` that waits for the lock its own build holds. The command line keeps Cargo's
    /// inherited target directory.
    #[test]
    fn library_compilations_build_bridges_in_their_own_target_dir() {
        let crypto = BRIDGES
            .iter()
            .find(|bridge| bridge.lib_name == "elephc_crypto")
            .expect("the crypto bridge is in the table");
        let tree = locator::compiler_source_tree();
        let library = locator::library_bridge_target_dir(&tree);
        let arguments = |command: &Command| -> Vec<String> {
            command.get_args().map(|argument| argument.to_string_lossy().into_owned()).collect()
        };

        let source_tree = ActiveLocator::install(BridgeLocator::SourceTree);
        let command = crypto.staticlib_command(&tree);
        let built = arguments(&command);
        let position = built.iter().position(|argument| argument == "--target-dir")
            .expect("a library build names its target directory");
        assert_eq!(Path::new(&built[position + 1]), library);
        assert!(rebuild_output_dir(&tree).starts_with(&library));
        assert_eq!(crypto.archive_search_dirs()[0], rebuild_output_dir(&tree));
        drop(source_tree);

        let _discover = ActiveLocator::install(BridgeLocator::Discover);
        assert!(!arguments(&crypto.staticlib_command(&tree)).iter().any(|argument| argument == "--target-dir"));
        assert!(!rebuild_output_dir(&tree).starts_with(&library));
    }

    /// A compilation that needs an archive another thread is rebuilding waits for that rebuild,
    /// and does not start a second one.
    #[test]
    fn concurrent_compilations_wait_for_a_running_rebuild() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Barrier};
        let finished = Arc::new(AtomicBool::new(false));
        let inside = Arc::new(Barrier::new(2));
        let first = {
            let (finished, inside) = (Arc::clone(&finished), Arc::clone(&inside));
            std::thread::spawn(move || {
                rebuild_once("test-concurrent-rebuild", || {
                    inside.wait();
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    finished.store(true, Ordering::SeqCst);
                })
            })
        };
        inside.wait();
        let ran_again = rebuild_once("test-concurrent-rebuild", || panic!("the rebuild runs once"));
        assert!(!ran_again);
        assert!(finished.load(Ordering::SeqCst), "returned before the running rebuild finished");
        assert!(first.join().expect("the rebuilding thread finishes"));
    }

    /// Under the library collector a failed bridge build's cargo text becomes a diagnostic, and a
    /// successful build's text is dropped.
    #[test]
    fn bridge_cargo_output_joins_the_library_diagnostics() {
        let guard = crate::errors::sink::begin_collecting();
        let failed = run_bridge_cargo(Command::new("sh").args(["-c", "echo compiling; echo 'error: boom' >&2; exit 3"]))
            .expect("sh runs");
        assert!(!failed);
        let succeeded = run_bridge_cargo(Command::new("sh").args(["-c", "echo finished"])).expect("sh runs");
        assert!(succeeded);
        let collected = guard.take();
        assert_eq!(collected.len(), 1, "{collected:?}");
        match &collected[0] {
            crate::errors::sink::Collected::Line { text, .. } => {
                assert!(text.contains("compiling") && text.contains("error: boom"), "{text}");
            }
            other => panic!("expected cargo's text as a line, got {other:?}"),
        }
    }

    /// A rebuild supersedes an archive it replaces, or one found in a directory searched after
    /// the rebuild's own, even before the rebuild has created that directory; an archive found
    /// before the rebuild's directory, or where the rebuild never writes, is left alone.
    #[test]
    fn rebuild_supersedes_archives_found_after_its_output() {
        let root = scratch("supersedes");
        let (debug, release) = (root.join("target/debug"), root.join("target/release"));
        std::fs::create_dir_all(&release).expect("release dir");
        let archive = release.join("libelephc_crypto.a");
        std::fs::write(&archive, b"!<arch>\n").expect("archive");
        let searched = vec![debug.clone(), release.clone()];
        assert!(rebuild_supersedes(&archive, &debug, &searched), "debug output is searched first");
        assert!(rebuild_supersedes(&archive, &release, &searched), "the rebuild replaces it");
        let reversed = vec![release.clone(), debug.clone()];
        assert!(!rebuild_supersedes(&archive, &debug, &reversed), "the release archive is still found first");
        assert!(!rebuild_supersedes(&archive, &root.join("elsewhere"), &searched), "the rebuild writes elsewhere");

        // A library compilation's output sits two levels below `target/` and does not exist
        // until its first rebuild, yet it is searched before the checkout's own output.
        let library = root.join("target/elephc-library-bridges/debug");
        std::fs::create_dir_all(&debug).expect("debug dir");
        let checkout_archive = debug.join("libelephc_crypto.a");
        std::fs::write(&checkout_archive, b"!<arch>\n").expect("archive");
        let library_first = vec![library.clone(), debug.clone(), release.clone()];
        assert!(
            rebuild_supersedes(&checkout_archive, &library, &library_first),
            "the library output the rebuild creates is searched first"
        );
        let vendored = root.join("vendor");
        std::fs::create_dir_all(&vendored).expect("vendor dir");
        let outside = vendored.join("libelephc_crypto.a");
        std::fs::write(&outside, b"!<arch>\n").expect("archive");
        assert!(
            !rebuild_supersedes(&outside, &library, &library_first),
            "an archive outside the searched directories is left alone"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Publishing an archive replaces the destination by rename, not by rewriting it in place, and
    /// leaves no temporary file; a failed copy leaves the previous archive untouched.
    #[cfg(unix)]
    #[test]
    fn archives_are_published_by_rename() {
        use std::os::unix::fs::MetadataExt;
        let root = scratch("publish");
        let (built, destination) = (root.join("built.a"), root.join("libelephc_magician_curl.a"));
        std::fs::write(&built, b"new archive").expect("built");
        std::fs::write(&destination, b"old archive").expect("previous");
        let previous = std::fs::metadata(&destination).expect("previous metadata").ino();
        assert!(publish_archive(&root.join("absent.a"), &destination).is_err());
        assert_eq!(std::fs::read(&destination).expect("previous survives"), b"old archive");
        publish_archive(&built, &destination).expect("publish");
        assert_eq!(std::fs::read(&destination).expect("published"), b"new archive");
        assert_ne!(std::fs::metadata(&destination).expect("metadata").ino(), previous, "replaced by rename");
        let leftovers: Vec<_> = std::fs::read_dir(&root)
            .expect("list")
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(".partial"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The rebuild targets Cargo's own output directory for a build run in the workspace.
    ///
    /// `CARGO_BUILD_TARGET` is inherited by the rebuild, so leaving its directory out made a
    /// stale bridge look like one the rebuild could not refresh, and link unrebuilt.
    #[test]
    fn the_rebuild_output_dir_follows_cargo() {
        for (target_dir, build_target, release, expected) in [
            ("", "", false, "/checkout/target/debug"),
            ("", "", true, "/checkout/target/release"),
            ("out", "", false, "/checkout/out/debug"),
            ("/shared", "", true, "/shared/release"),
            ("", "aarch64-apple-darwin", false, "/checkout/target/aarch64-apple-darwin/debug"),
            ("/shared", "x86_64-unknown-linux-gnu", true, "/shared/x86_64-unknown-linux-gnu/release"),
            ("", "specs/custom.json", false, "/checkout/target/custom/debug"),
        ] {
            assert_eq!(
                cargo_output_dir(
                    Path::new("/checkout"),
                    Some(OsStr::new(target_dir)),
                    Some(OsStr::new(build_target)),
                    release,
                ),
                Path::new(expected)
            );
        }
        assert_eq!(
            cargo_output_dir(Path::new("/checkout"), None, None, false),
            Path::new("/checkout/target/debug")
        );
    }

    /// The manifest walk reads the three dependency kinds and ignores registry dependencies.
    #[test]
    fn path_dependency_dirs_reads_only_path_dependencies() {
        let crate_dir = scratch("path_deps");
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"x\"\n\n\
             [dependencies]\nlibc = \"0.2\"\na = { path = \"../a\" }\n\n\
             [dev-dependencies]\nb = { path = \"../b\" }\n\n\
             [build-dependencies]\nc = { path = \"../c\" }\n\n\
             [target.'cfg(unix)'.dependencies]\nd = { path = \"../d\" }\n",
        )
        .expect("write manifest");

        let mut found: Vec<String> = path_dependency_dirs(&crate_dir, &crate_dir, None)
            .iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
            .collect();
        found.sort();
        assert_eq!(found, vec!["a", "b", "c", "d"]);

        let _ = std::fs::remove_dir_all(&crate_dir);
    }

    /// The directories a bridge declares as embedded inputs are walked like its dependencies.
    #[test]
    fn path_dependency_dirs_includes_declared_inputs() {
        let crate_dir = scratch("declared_inputs");
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"x\"\n\n[package.metadata.elephc]\ninputs = [\"../../shared/tz\"]\n",
        )
        .expect("write manifest");
        assert_eq!(path_dependency_dirs(&crate_dir, &crate_dir, None), vec![crate_dir.join("../../shared/tz")]);
        let _ = std::fs::remove_dir_all(&crate_dir);
    }

    /// A `{ workspace = true }` dependency resolves to the path the workspace root declares,
    /// relative to that root; an inherited registry dependency, or one the root does not
    /// declare, contributes nothing.
    #[test]
    fn path_dependency_dirs_resolves_workspace_dependencies() {
        let root = scratch("workspace_deps");
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/w\"]\n\n\
             [workspace.dependencies]\ne = { path = \"crates/e\", version = \"1.0.0\" }\n\
             serde = \"1\"\n",
        )
        .expect("write workspace manifest");
        let crate_dir = root.join("crates").join("w");
        std::fs::create_dir_all(&crate_dir).expect("member dir");
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"w\"\n\n\
             [dependencies]\ne = { workspace = true }\nserde = { workspace = true }\n\
             missing = { workspace = true }\n",
        )
        .expect("write member manifest");
        let inherited = workspace_dependencies(&root);
        assert_eq!(
            path_dependency_dirs(&crate_dir, &root, inherited.as_ref()),
            vec![root.join("crates/e")]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The pcntl bridge reaches `elephc-process-context` only through `{ workspace = true }`,
    /// so an edit there must reach the walk that decides whether its archive is stale.
    #[test]
    fn bridge_walk_follows_the_repository_workspace_dependencies() {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"));
        let inherited = workspace_dependencies(workspace);
        let dirs = path_dependency_dirs(&workspace.join("crates/elephc-pcntl"), workspace, inherited.as_ref());
        assert!(dirs.contains(&workspace.join("crates/elephc-process-context")), "{dirs:?}");
    }

    /// A wrapper crate that compiles another crate's `[lib].path` source is watched too.
    ///
    /// Changes to a source reached through `[lib].path` invalidate the wrapper archive
    /// the same way as changes to a declared path dependency.
    #[test]
    fn path_dependency_dirs_follows_an_external_lib_path() {
        let root = scratch("external_lib_path");
        std::fs::create_dir_all(root.join("shared/src")).expect("shared src dir");
        std::fs::write(
            root.join("shared/Cargo.toml"),
            "[package]\nname = \"shared\"\nversion = \"0.1.0\"\n",
        )
        .expect("write shared manifest");
        std::fs::write(root.join("shared/src/lib.rs"), "").expect("write shared lib");
        std::fs::create_dir_all(root.join("wrapper")).expect("wrapper dir");
        std::fs::write(
            root.join("wrapper/Cargo.toml"),
            "[package]\nname = \"wrapper\"\nversion = \"0.1.0\"\n\n\
             [lib]\npath = \"../shared/src/lib.rs\"\n",
        )
        .expect("write wrapper manifest");

        let found: Vec<String> = path_dependency_dirs(&root.join("wrapper"), &root, None)
            .iter()
            .filter_map(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()))
            .collect();
        assert_eq!(found, vec!["shared"]);

        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every bridge crate must appear in the lists CI, the Docker scripts and the
    /// release and nightly workflows build.
    ///
    /// The archives are produced by explicit `cargo build -p …` lists that live
    /// outside Rust, and `cargo test` alone never emits a staticlib. So a bridge
    /// added to the table above but not to those lists compiles fine, passes
    /// review, and then fails only in CI with `required Elephc bridge X could not be
    /// found` — which is exactly how `elephc-instr` and `elephc-probe` shipped
    /// unbuildable. Deriving the expectation from the table is the point: the next
    /// bridge is covered without anyone remembering this test exists.
    ///
    /// `release.yml` was the list nobody checked, and it is the one users meet:
    /// it built eight of eleven, so every published tarball carried a compiler
    /// that refused `--with-monitoring`. `nightly.yml` ships to users too, and
    /// nobody watches an unattended 03:00 build, so it is held to the same list.
    #[test]
    fn every_bridge_crate_is_in_the_build_lists() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let lists = [
            ".github/workflows/ci-build-host.yml",
            ".github/actions/build-release-artifacts/action.yml",
            "scripts/test-linux-arm64.sh",
            "scripts/test-linux-x86_64.sh",
        ];
        for rel in [".github/workflows/release.yml", ".github/workflows/nightly.yml"] {
            let body = std::fs::read_to_string(root.join(rel)).expect("read publishing workflow");
            assert!(body.contains("/.github/actions/build-release-artifacts"),
                "{rel} must use the shared release build producer");
        }
        for rel in lists {
            let path = root.join(rel);
            let Ok(body) = std::fs::read_to_string(&path) else {
                panic!("cannot read {rel}; the build lists moved");
            };
            for bridge in BRIDGES {
                assert!(
                    body.contains(&format!("-p {}", bridge.crate_name)),
                    "{rel} never builds `{}`, so linking with --{} fails there",
                    bridge.crate_name,
                    bridge.flag_name
                );
            }
        }
    }

    /// Every bridge's staticlib must also be listed in the nextest archive.
    ///
    /// Building a bridge and shipping it to the machine that runs the tests are
    /// two different lists, and having the first without the second is the worse
    /// half: the archive job goes green, and the failure lands in a sharded test
    /// job as `required Elephc bridge X could not be found` — nowhere near the
    /// file that forgot it. That is exactly how `elephc_instr` reached CI:
    /// present in `BRIDGE_CRATES`, absent from the archive, so every shard that
    /// compiled a monitored program failed on a platform-shaped error message
    /// for a config-shaped mistake.
    ///
    /// Derived from `BRIDGES` rather than pinned, so a twelfth bridge cannot be
    /// half-registered.
    #[test]
    fn every_bridge_staticlib_is_in_the_nextest_archive() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".config/nextest.toml";
        let Ok(body) = std::fs::read_to_string(root.join(rel)) else {
            panic!("cannot read {rel}; the archive list moved");
        };
        for bridge in BRIDGES {
            let entry = format!("debug/{}", bridge.archive_filename());
            assert!(
                body.contains(&entry),
                "{rel} never archives `{}`, so a sharded run compiling with --{} \
                 fails with `required Elephc bridge {} could not be found`",
                bridge.archive_filename(),
                bridge.flag_name,
                bridge.lib_name
            );
        }
    }

    /// Every bridge's staticlib must be PACKED into both shipping channels.
    ///
    /// Building it and shipping it are two lists again, and here the second one
    /// is what a user receives: the archive is resolved from the directory the
    /// compiler lives in (or its sibling `lib/`, which is the Homebrew layout),
    /// so an installed elephc finds only what was packed. Eight of eleven were —
    /// `elephc_probe`, `elephc_instr` and `elephc_magician` were in none of the
    /// three lists — so every published release answered `elephc
    /// --with-monitoring app.php` with `required Elephc bridge elephc_instr could
    /// not be found`: a whole feature that worked in every checkout and
    /// throughout CI, and in no release at all. `elephc_magician` had been
    /// missing since before v0.26.4.
    ///
    /// Nothing that runs inside this repository can notice that, because the
    /// archives are always present in `target/`. Only the shipped artifact is
    /// short, so the packing lists themselves are what have to be checked — and
    /// checked SEPARATELY: the tarball and the Homebrew formula are two lists in
    /// one file, and a name present in one reads as present to any test that
    /// searches the whole file.
    #[test]
    fn every_bridge_staticlib_ships_in_the_release_tarball() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".github/workflows/release.yml";
        let Ok(body) = std::fs::read_to_string(root.join(rel)) else {
            panic!("cannot read {rel}; the release packaging moved");
        };
        let marker = "Update Homebrew tap";
        let split = body
            .find(marker)
            .unwrap_or_else(|| panic!("{rel} no longer has an `{marker}` step to split on"));
        let (tarball, formula) = body.split_at(split);
        for bridge in BRIDGES {
            let archive = bridge.archive_filename();
            assert!(
                tarball.contains(&archive),
                "{rel} never packs `{archive}` into the tarball, so an elephc \
                 installed from a release fails --{} with `required Elephc bridge \
                 {} could not be found`",
                bridge.flag_name,
                bridge.lib_name
            );
            assert!(
                formula.contains(&format!("lib.install \"{archive}\"")),
                "{rel} never installs `{archive}` in the Homebrew formula, so an \
                 elephc installed with brew fails --{} with `required Elephc \
                 bridge {} could not be found`",
                bridge.flag_name,
                bridge.lib_name
            );
        }
    }

    /// Every bridge cross-built by `ci-build-ios.yml` must also be published in its
    /// artifact file list; a bridge can compile successfully and still be missing from
    /// every restored iOS link job.
    #[test]
    fn every_ios_bridge_build_is_published_in_the_artifact() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".github/workflows/ci-build-ios.yml";
        let body = std::fs::read_to_string(root.join(rel)).expect("read ci-build-ios workflow");
        let build_start = body
            .find("cargo build --locked --profile \"$cargo_profile\" --target \"$triple\"")
            .unwrap_or_else(|| panic!("{rel} has no cross-target bridge build"));
        let build_tail = &body[build_start..];
        let build_end = build_tail
            .find("echo \"triple=")
            .unwrap_or_else(|| panic!("{rel} bridge build has no closing echo"));
        let build = &build_tail[..build_end];
        let files_start = body
            .find("files: |")
            .unwrap_or_else(|| panic!("{rel} has no iOS artifact file list"));
        let files = &body[files_start..];
        for bridge in BRIDGES {
            if build.contains(&format!("-p {}", bridge.crate_name)) {
                let archive = format!("lib{}.a", bridge.lib_name);
                assert!(
                    files.contains(&archive),
                    "{rel} builds {} but never publishes `{archive}`",
                    bridge.crate_name
                );
            }
        }
    }

    /// The workflows that publish an artifact must actually run the packaging probe.
    ///
    /// Every other packaging test here checks one list against the bridge
    /// table, and all of them pass on a tarball nobody ever unpacks: they prove
    /// the packing list NAMES each archive, not that the archive arrived beside
    /// the binary. `scripts/verify-release-artifact.sh` is what closes that —
    /// it unpacks the tarball, asks the compiler inside it for its capabilities
    /// and holds it to them — and it closes nothing if the step that runs it is
    /// dropped from the workflow that publishes.
    #[test]
    fn the_publishing_workflows_run_the_packaging_probe() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let probe = "scripts/verify-release-artifact.sh";
        assert!(
            root.join(probe).is_file(),
            "{probe} is missing; the shipped artifact is checked by nothing"
        );
        for rel in [
            ".github/workflows/release.yml",
            ".github/workflows/nightly.yml",
        ] {
            let Ok(body) = std::fs::read_to_string(root.join(rel)) else {
                panic!("cannot read {rel}; the publishing workflows moved");
            };
            assert!(
                body.contains(probe),
                "{rel} publishes an artifact without running {probe}, so a \
                 bridge missing from the tarball ships unnoticed again"
            );
            assert!(
                body.contains("uses: actions/cache@")
                    && body.contains("path: ${{ runner.temp }}/verify-native"),
                "{rel} runs {probe} without caching managed native packages, so \
                 a cold native add curl rebuilds openssl/libcurl from source \
                 on every nightly instead of reusing a verified cache"
            );
            assert!(
                body.contains("ELEPHC_NATIVE_CACHE=$RUNNER_TEMP/verify-native"),
                "{rel} caches native packages outside the execution image's shared cache"
            );
        }
        let script = std::fs::read_to_string(root.join(probe))
            .unwrap_or_else(|_| panic!("cannot read {probe}"));
        // The packages come from the packaged binary's own `native:` fields
        // (`crate::linker::native_packages`), never from a list in the script.
        let native_fields = script.find("native:*) native_packages=")
            .unwrap_or_else(|| panic!("{probe} must read native packages from --print-capabilities"));
        let native_loop = script.find("for native_package in $native_packages")
            .unwrap_or_else(|| panic!("{probe} must iterate the reported managed native packages"));
        let native_add = script.find("native add \"$native_package\"")
            .unwrap_or_else(|| panic!("{probe} must install each reported managed native package"));
        let bridge_compile = script.find("\"--with-$name\" probe.php")
            .unwrap_or_else(|| panic!("{probe} must compile each packed bridge probe"));
        assert!(native_fields < native_loop && native_loop < native_add && native_add < bridge_compile,
            "{probe} must read, install, then compile each bridge's packages in that order");
        for (bridge, package) in [("curl", "curl"), ("xml", "libxml2"), ("openssl", "openssl-crypto")] {
            assert!(
                !script.contains(&format!("{bridge}) native_packages="))
                    && !script.contains(&format!("native add {package}"))
                    && !script.contains(&format!("[ \"$name\" = \"{bridge}\" ]")),
                "{probe} hard-codes {bridge}'s native package again; the binary reports it"
            );
        }
        assert!(
            !script.contains("missing_native_package")
                && !script.contains("requires managed native package")
                && !script.contains("after native add"),
            "{probe} must not retry from a compiler FAIL / recovery line"
        );
        assert!(
            script.contains("needs no archive from this tarball"),
            "{probe} must keep the empty-archive skip for regex/mysqli"
        );
    }

    /// Verifies release artifacts also ship the curl-aware Magician variant.
    ///
    /// The ordinary bridge table names only `libelephc_magician.a`, but a program that
    /// combines eval with curl resolves Magician to the separately feature-built
    /// `libelephc_magician_curl.a`. Both the tarball and Homebrew layout must carry it.
    #[test]
    fn curl_aware_magician_staticlib_ships_in_both_release_channels() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = ".github/workflows/release.yml";
        let body = std::fs::read_to_string(root.join(rel)).expect("read release workflow");
        let marker = "Update Homebrew tap";
        let split = body
            .find(marker)
            .unwrap_or_else(|| panic!("{rel} no longer has an `{marker}` step to split on"));
        let (tarball, formula) = body.split_at(split);

        let producer = std::fs::read_to_string(root.join(".github/actions/build-release-artifacts/action.yml"))
            .expect("read shared release producer");
        assert!(
            tarball.contains("uses: ./.github/actions/build-release-artifacts")
                && producer.contains("-p elephc-magician --features curl")
                && tarball.contains("libelephc_magician_curl.a"),
            "{rel} must build and pack the curl-aware Magician archive"
        );
        assert!(
            formula.contains("lib.install \"libelephc_magician_curl.a\""),
            "{rel} must install the curl-aware Magician archive with Homebrew"
        );
    }

    /// Verifies every bridge flag maps back to the table's linker library name.
    #[test]
    fn crate_flags_map_back_to_bridge_names() {
        for bridge in BRIDGES {
            assert_eq!(bridge_lib_for_flag(bridge.flag_name), Some(bridge.lib_name));
        }
        assert_eq!(bridge_lib_for_flag("bogus"), None);
        assert_eq!(crate_flag_names().len(), BRIDGES.len());
        assert_eq!(bridge_lib_for_flag("reference"), Some("elephc_reference"));
        assert_eq!(archive_filename_for_flag("reference").as_deref(), Some("libelephc_reference.a"));
        assert!(php_extensions_for_lib("elephc_reference").is_empty());
    }

    /// Verifies adding a bridge requires an explicit, machine-audited monitoring decision.
    #[test]
    fn every_bridge_declares_a_monitoring_policy() {
        for bridge in BRIDGES {
            assert!(
                bridge.monitoring.is_reviewed(),
                "{} has no monitoring policy",
                bridge.lib_name
            );
            if let MonitoringPolicy::Infrastructure { reason } = bridge.monitoring {
                assert!(
                    !reason.trim().is_empty(),
                    "{} has an empty monitoring-policy reason",
                    bridge.lib_name
                );
            }
        }

        let pdo = bridge_for_library("elephc_pdo").expect("PDO bridge");
        assert!(matches!(
            pdo.monitoring,
            MonitoringPolicy::Io {
                kind: IoKind::Database,
                wait: WaitPolicy::Measured,
                trace_context: TraceContextPolicy::NotApplicable,
            }
        ));
        let curl = bridge_for_library("elephc_curl").expect("curl bridge");
        assert!(matches!(
            curl.monitoring,
            MonitoringPolicy::Io {
                kind: IoKind::Network,
                wait: WaitPolicy::Measured,
                trace_context: TraceContextPolicy::Automatic,
            }
        ));
    }

    /// Verifies representative bridge metadata and archive naming remain registered.
    #[test]
    fn representative_bridge_metadata_is_preserved() {
        let tls = bridge_for_library("elephc_tls").expect("TLS bridge");
        assert!(!tls.whole_archive);

        let crypto = bridge_for_library("elephc_crypto").expect("crypto bridge");
        assert_eq!(crypto.crate_name, "elephc-crypto");
        assert_eq!(crypto.env_var, "ELEPHC_CRYPTO_LIB_DIR");
        assert_eq!(crypto.archive_filename(), "libelephc_crypto.a");
        assert!(!crypto.whole_archive);

        let pdo = bridge_for_library("elephc_pdo").expect("pdo bridge");
        assert_eq!(
            pdo.apple_frameworks,
            &["CoreFoundation", "SystemConfiguration"]
        );
        assert!(pdo.apple_libraries.is_empty());

        // The xml bridge's parser is the managed `libxml2` package (spliced in by
        // `pipeline::backend`, never by this table), and libxml2's encoding handlers
        // reference iconv — libc on glibc, a separate `libiconv.tbd` in every Apple SDK.
        let xml = bridge_for_library("elephc_xml").expect("xml bridge");
        assert_eq!(xml.crate_name, "elephc-xml");
        assert_eq!(xml.env_var, "ELEPHC_XML_LIB_DIR");
        assert_eq!(xml.archive_filename(), "libelephc_xml.a");
        assert!(!xml.whole_archive);
        assert!(xml.apple_frameworks.is_empty());
        assert_eq!(xml.apple_libraries, &["iconv"]);
        assert_eq!(xml.php_extensions, &["xml", "xmlwriter", "SimpleXML"]);

        let magician = bridge_for_library("elephc_magician").expect("eval bridge");
        assert_eq!(magician.crate_name, "elephc-magician");
        assert_eq!(magician.env_var, "ELEPHC_MAGICIAN_LIB_DIR");
        assert_eq!(magician.archive_filename(), "libelephc_magician.a");
        assert!(!magician.whole_archive);

        // `--with-curl` force-links the whole archive: a program that names no
        // `curl_*` function/class/constant (the ordinary pay-for-use detection path,
        // `src/curl_prelude/detect.rs`) but is compiled with the flag anyway references
        // no `elephc_curl_*` symbol at all, so a selective (non-whole-archive) link
        // would pull in nothing from the archive. The Apple link also needs the same
        // framework set as the crate's gated native tests (`crates/elephc-curl/build.rs`):
        // Security/CoreFoundation/CoreServices mirror curl 8.21's upstream
        // `APPLE_SECTRUST_LDFLAGS`, while SystemConfiguration satisfies macOS's
        // `SCDynamicStoreCopyProxies` reference (and is harmless on iOS, where that
        // source path is compiled out).
        let curl = bridge_for_library("elephc_curl").expect("curl bridge");
        assert_eq!(curl.crate_name, "elephc-curl");
        assert_eq!(curl.env_var, "ELEPHC_CURL_LIB_DIR");
        assert_eq!(curl.archive_filename(), "libelephc_curl.a");
        assert!(curl.whole_archive);
        assert!(curl.needs_libdl);
        assert_eq!(
            curl.apple_frameworks,
            &[
                "Security",
                "CoreFoundation",
                "CoreServices",
                "SystemConfiguration"
            ]
        );
        assert!(curl.apple_libraries.is_empty());
    }

    /// `apple_libraries` are bare linker names: no `-l`, no `lib` prefix, no extension.
    /// Anything else would render as `-l-liconv` or `-llibiconv.tbd` and fail the Apple
    /// link with a message that blames the SDK.
    #[test]
    fn apple_libraries_are_bare_linker_names() {
        for bridge in BRIDGES {
            for library in bridge.apple_libraries {
                assert!(
                    !library.is_empty()
                        && !library.starts_with("-l")
                        && !library.starts_with("lib")
                        && !library.contains('.')
                        && !library.contains('/'),
                    "{} declares a malformed Apple library `{library}`",
                    bridge.lib_name
                );
            }
        }
    }

    /// The xml bridge's `-liconv` is emitted on Apple targets only, AFTER the archives,
    /// and never on Linux — where glibc already carries iconv and a `-liconv` would fail
    /// the link outright (there is no such library to find).
    #[test]
    fn xml_bridge_apple_libraries_follow_the_archives_on_apple_only() {
        let executable = std::env::current_exe().expect("test executable path");
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("elephc_xml"),
            LinkItem::managed_archive("/cache/libxml2/lib/libelephc_libxml2_shim.a", "libxml2"),
            LinkItem::managed_archive("/cache/libxml2/lib/libxml2.a", "libxml2"),
        ]);

        let apple = resolve_with(&plan, &[], Platform::MacOS, |_| Ok(executable.clone()))
            .expect("xml bridge must resolve on Apple");
        let items = apple.plan.items();
        let iconv = items
            .iter()
            .position(|item| {
                matches!(item, LinkItem::NamedLibrary { name, origin: LinkOrigin::Runtime } if name == "iconv")
            })
            .expect("Apple link must name iconv");
        let last_archive = items
            .iter()
            .rposition(|item| matches!(item, LinkItem::StaticArchive { .. }))
            .expect("resolved plan carries archives");
        assert!(iconv > last_archive, "-liconv must trail every archive: {items:?}");
        assert_eq!(
            items
                .iter()
                .filter(|item| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "iconv"))
                .count(),
            1,
            "iconv must be named exactly once"
        );

        let linux = resolve_with(&plan, &[], Platform::Linux, |_| Ok(executable.clone()))
            .expect("xml bridge must resolve on Linux");
        assert!(
            !linux
                .plan
                .items()
                .iter()
                .any(|item| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "iconv")),
            "Linux must never link -liconv: {:?}",
            linux.plan.items()
        );
        assert!(linux.needs_libdl);
    }

    /// Two requested bridges declaring the same Apple library name it once, exactly like
    /// frameworks are deduplicated, so a future second `iconv` user cannot double-link.
    #[test]
    fn apple_libraries_are_deduplicated_across_bridges() {
        let mut metadata = BridgeLinkMetadata::new(Platform::MacOS);
        let xml = bridge_for_library("elephc_xml").expect("xml bridge");
        metadata.record(xml);
        metadata.record(xml);
        assert_eq!(metadata.apple_libraries, vec![LinkItem::named_runtime("iconv")]);

        let mut linux = BridgeLinkMetadata::new(Platform::Linux);
        linux.record(xml);
        assert!(linux.apple_libraries.is_empty());
        assert!(linux.needs_libdl);
    }

    /// A library the plan already names is not named again by a bridge declaring it.
    ///
    /// The checker requires `iconv` for every `eval()` program, and the magician bridge
    /// declares it too, so each such program linked `-liconv` twice and `ld` warned
    /// "ignoring duplicate libraries". The one kept is the bridge's, after the archives.
    #[test]
    fn a_library_the_plan_names_is_not_named_again_by_a_bridge() {
        let archive = std::env::current_exe().expect("test executable path");
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("iconv"),
            LinkItem::named_runtime("elephc_magician"),
        ]);
        let resolution = resolve_with(&plan, &[], Platform::MacOS, |_| Ok(archive.clone()))
            .expect("magician bridge must resolve on Apple");
        let items = resolution.plan.items();
        let named: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item, LinkItem::NamedLibrary { name, .. } if name == "iconv"))
            .map(|(index, _)| index)
            .collect();
        assert_eq!(named.len(), 1, "iconv must be named exactly once: {items:?}");
        let last_archive = items
            .iter()
            .rposition(|item| matches!(item, LinkItem::StaticArchive { .. }))
            .expect("resolved plan carries the magician archive");
        assert!(named[0] > last_archive, "-liconv must trail every archive: {items:?}");
    }

    /// Verifies automatic TLS linking stays lazy while `--with-tls` force-loads the archive.
    #[test]
    fn tls_whole_archive_is_reserved_for_explicit_forcing() {
        let archive = std::env::current_exe().expect("test executable path");
        let plan = LinkPlan::from_items(vec![LinkItem::named_runtime("elephc_tls")]);

        for (forced, expected_whole_archive) in [(&[][..], false), (&["elephc_tls".to_string()][..], true)] {
            let resolution = resolve_with(&plan, forced, Platform::MacOS, |_| Ok(archive.clone()))
                .expect("TLS bridge must resolve");
            assert!(resolution.plan.items().iter().any(|item| matches!(
                item,
                LinkItem::StaticArchive {
                    whole_archive,
                    origin: LinkOrigin::Bridge { name },
                    ..
                } if name == "elephc_tls" && *whole_archive == expected_whole_archive
            )));
        }
    }

    /// Verifies bridge progress selection and PHP extension reporting share the bridge table.
    #[test]
    fn bridge_reporting_metadata_matches_php_surface() {
        let libraries = vec![
            "pthread".to_string(),
            "elephc_tls".to_string(),
            "elephc_magician".to_string(),
        ];
        assert_eq!(
            bridges_in(&libraries),
            vec![("elephc_tls", "tls"), ("elephc_magician", "eval")]
        );
        assert_eq!(php_extensions_for_lib("elephc_tls"), ["openssl"]);
        // elephc_pdo backs two PHP surfaces (PDO, mysqli); reporting is
        // surface-based via `linked_php_surfaces`, never archive-based.
        assert!(php_extensions_for_lib("elephc_pdo").is_empty());
        assert_eq!(php_extensions_for_lib("elephc_crypto"), ["hash"]);
        assert_eq!(php_extensions_for_lib("elephc_bcmath"), ["bcmath"]);
        assert_eq!(php_extensions_for_lib("elephc_gmp"), ["gmp"]);
        assert_eq!(bridge_lib_for_flag("sysv"), Some("elephc_sysv"));
        assert_eq!(php_extensions_for_lib("elephc_sysv"), ["sysvmsg", "sysvsem", "sysvshm"]);
        assert_eq!(php_extensions_for_lib("elephc_random"), ["random"]);
        assert_eq!(php_extensions_for_lib("elephc_phar"), ["Phar"]);
        assert_eq!(php_extensions_for_lib("elephc_image"), ["gd"]);
        assert_eq!(php_extensions_for_lib("elephc_web"), ["session"]);
        assert_eq!(
            php_extensions_for_lib("elephc_pcntl"),
            ["pcntl", "posix"]
        );
        assert!(php_extensions_for_lib("elephc_tz").is_empty());
        assert!(php_extensions_for_lib("elephc_magician").is_empty());
        assert_eq!(php_extensions_for_lib("elephc_curl"), ["curl"]);
        assert!(php_extensions_for_lib("elephc_bogus").is_empty());
    }

    /// Verifies an already-resolved bridge archive still receives libdl and framework metadata.
    #[test]
    fn exact_bridge_archive_retains_table_driven_metadata() {
        let executable = std::env::current_exe().expect("test executable path");
        let archive = LinkItem::bridge_archive(executable, "elephc_pdo", false);
        let resolution = resolve_with(
            &LinkPlan::from_items(vec![archive.clone()]),
            &[],
            Platform::MacOS,
            |_| panic!("an exact bridge archive must not trigger discovery"),
        )
        .expect("exact bridge metadata must resolve");

        assert!(resolution.needs_libdl);
        assert_eq!(resolution.plan.items()[0], archive);
        assert!(resolution
            .plan
            .items()
            .contains(&LinkItem::Framework("CoreFoundation".to_string())));
        assert!(resolution
            .plan
            .items()
            .contains(&LinkItem::Framework("SystemConfiguration".to_string())));
    }

    /// Verifies bridge resolution keeps Magician as the sole provider of its embedded crates.
    #[test]
    fn magician_replaces_standalone_embedded_bridge_archives() {
        let plan = LinkPlan::from_items(vec![
            LinkItem::named_runtime("elephc_crypto"),
            LinkItem::named_runtime("elephc_phar"),
            LinkItem::named_runtime("elephc_magician"),
        ]);
        let executable = std::env::current_exe().expect("test executable path");
        let resolution = resolve_with(&plan, &[], Platform::MacOS, |_| Ok(executable.clone()))
            .expect("embedded bridge plan must resolve");
        let bridge_names: Vec<&str> = resolution
            .plan
            .items()
            .iter()
            .filter_map(|item| match item {
                LinkItem::StaticArchive {
                    origin: LinkOrigin::Bridge { name },
                    ..
                } => Some(name.as_str()),
                LinkItem::StaticArchive { .. }
                | LinkItem::NamedLibrary { .. }
                | LinkItem::SearchPath(_)
                | LinkItem::Framework(_)
                | LinkItem::UndefinedSymbol { .. } => None,
            })
            .collect();

        assert_eq!(bridge_names, vec!["elephc_magician"]);
    }

    /// Verifies a missing named bridge returns a structured error instead of a `-l` fallback.
    #[test]
    fn missing_named_bridge_is_structured_error() {
        let plan = LinkPlan::from_items(vec![LinkItem::named_runtime("elephc_tls")]);
        let error = resolve_with(&plan, &[], Platform::Linux, |bridge| Err(bridge.missing_error()))
            .expect_err("missing bridge must fail before command rendering");

        assert_eq!(
            error,
            bridge_for_library("elephc_tls")
                .expect("tls bridge")
                .missing_error()
        );
    }

    /// Verifies exact archive paths report the path without unvisited fallback locations.
    #[test]
    fn invalid_archive_reports_exact_path_without_fallbacks() {
        let nonexistent = std::env::temp_dir().join(format!(
            "elephc-missing-bridge-{}/libelephc_tls.a",
            std::process::id()
        ));
        let missing = validate_archive_path("elephc_tls", nonexistent.clone()).unwrap_err().to_string();
        assert!(missing.contains(&nonexistent.display().to_string()));
        assert!(!missing.contains("looked in:"));
        assert!(!missing.contains("ELEPHC_TLS_LIB_DIR"));

        let directory = std::env::temp_dir();
        let invalid = validate_archive_path("elephc_tls", directory.clone()).unwrap_err().to_string();
        assert!(invalid.contains(&directory.display().to_string()));
        assert!(!invalid.contains("looked in:"));
    }

    /// A fallback-discovered bad archive retains its path, reached directories, and repair hint.
    #[test]
    fn invalid_discovered_archive_retains_reached_search_context() {
        let bridge = bridge_for_library("elephc_tls").expect("tls bridge");
        let directories = bridge.archive_search_dirs();
        let archive = directories[1].join(bridge.archive_filename());
        let error = bridge.invalid_discovered_archive_error(&archive);
        let LinkError::MissingBridge { searched, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(
            searched,
            &directories[..=1]
                .iter()
                .map(|directory| directory.display().to_string())
                .collect::<Vec<_>>()
        );
        let rendered = error.to_string();
        assert!(rendered.contains(&format!("needs: {}", archive.display())));
        assert!(rendered.contains(&format!("\n    {}", directories[0].display())));
        assert!(rendered.contains(&format!("\n    {}", directories[1].display())));
        // The directories after the match were never consulted, so none may be listed
        // (#1419): the full search list would otherwise pass the checks above.
        for later in directories[2..].iter().filter(|later| !directories[..=1].contains(later)) {
            let line = format!("    {}", later.display());
            assert!(
                !rendered.lines().any(|rendered_line| rendered_line == line),
                "a directory after the match must not be listed as searched, found {}:\n{}",
                later.display(),
                rendered
            );
        }
        assert!(rendered.contains("Replace invalid archive"));
        assert!(rendered.contains("ELEPHC_TLS_LIB_DIR"));

        let invalid_path = std::env::temp_dir();
        let invalid = bridge.validate_archive(invalid_path.clone()).unwrap_err().to_string();
        assert!(invalid.contains(&invalid_path.display().to_string()));
        assert!(invalid.contains("Replace invalid archive"));
    }

    /// Issue #517: the diagnostic has to say how to fix it, not just which bridge is gone.
    ///
    /// A binary copied out of its build tree fails here, and the archives simply have to
    /// travel with it — a fact the bare `required Elephc bridge \`elephc_web\`` line gave a
    /// user no way to discover. The message now names the archive, every directory that was
    /// actually consulted, and the override variable.
    ///
    /// The searched list is asserted to BE the one `find_archive` walks rather than a second
    /// copy of it: both read `archive_search_dirs`, so a candidate added to discovery cannot
    /// go unreported.
    #[test]
    fn missing_bridge_message_names_the_archive_the_search_and_the_override() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        let rendered = bridge.missing_error().to_string();

        assert!(rendered.contains("required Elephc bridge `elephc_web`"));
        assert!(rendered.contains("needs: libelephc_web.a"));
        assert!(rendered.contains("ELEPHC_WEB_LIB_DIR"));
        assert!(rendered.contains("--print-capabilities"));
        for directory in bridge.archive_search_dirs() {
            assert!(
                rendered.contains(&directory.display().to_string()),
                "the message must list every directory discovery checks, missing {}:\n{}",
                directory.display(),
                rendered
            );
        }
    }

    /// An override that short-circuited discovery must not be reported as a search that ran.
    ///
    /// `archive_path` returns on a non-empty `ELEPHC_<NAME>_LIB_DIR` BEFORE any fallback is
    /// consulted. Listing the fallbacks under "looked in" would claim a search that never
    /// happened, and the generic advice ("keep the archives next to the elephc binary") names
    /// a location this run will not read while the variable stays set — so someone with a
    /// perfectly good archive beside the binary follows the message and stays broken.
    #[test]
    fn invalid_override_message_names_the_override_and_not_the_untried_fallbacks() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        let directory = std::env::temp_dir().join(format!(
            "elephc-override-miss-{}",
            std::process::id()
        ));
        let error = bridge
            .validate_override_archive("libelephc_web.a", &directory)
            .expect_err("an override directory without the archive must fail");
        let rendered = error.to_string();

        assert!(rendered.contains("needs: libelephc_web.a"));
        assert!(rendered.contains(&directory.display().to_string()));
        assert!(
            rendered.contains("takes priority over every other location"),
            "the message must say the override is what stopped the search:\n{rendered}"
        );
        assert!(
            rendered.contains("unset ELEPHC_WEB_LIB_DIR"),
            "the message must offer unsetting the override as a way out:\n{rendered}"
        );
        assert!(
            !rendered.contains("keep the bridge archives next to the elephc binary"),
            "advice that the override would ignore must not be offered:\n{rendered}"
        );
        for fallback in bridge.archive_search_dirs() {
            assert!(
                !rendered.contains(&fallback.display().to_string()),
                "an untried fallback must not be reported as searched, found {}:\n{}",
                fallback.display(),
                rendered
            );
        }
    }

    /// An override entry that exists but is not a usable archive is reported as that
    /// invalid file, not as a missing one (#1418).
    ///
    /// An empty file, a directory, or a symbolic link (dangling or not) at
    /// `$ELEPHC_WEB_LIB_DIR/libelephc_web.a` rendered the missing-file advice, telling the
    /// user to put the archive where an entry already was.
    #[test]
    fn invalid_override_entry_is_reported_as_the_invalid_file() {
        let bridge = bridge_for_library("elephc_web").expect("web bridge");
        let filename = bridge.archive_filename();
        let base = std::env::temp_dir().join(format!(
            "elephc-override-invalid-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let target = base.join("real.a");
        let cases = ["empty", "directory", "dangling-link", "link"];
        for case in cases {
            std::fs::create_dir_all(base.join(case)).expect("create override fixture");
        }
        std::fs::write(&target, b"!<arch>\n").expect("create link target");
        std::fs::write(base.join("empty").join(&filename), b"").expect("create empty entry");
        std::fs::create_dir(base.join("directory").join(&filename)).expect("create directory entry");
        std::os::unix::fs::symlink(base.join("nowhere.a"), base.join("dangling-link").join(&filename))
            .expect("create dangling link entry");
        std::os::unix::fs::symlink(&target, base.join("link").join(&filename))
            .expect("create link entry");

        for case in cases {
            let directory = base.join(case);
            let archive = directory.join(&filename);
            let error = bridge
                .validate_override_archive(&filename, &directory)
                .expect_err("an invalid override entry must fail");
            let LinkError::MissingBridge { archive: reported, .. } = &error else {
                panic!("expected a missing-bridge error, got {error}");
            };
            assert_eq!(reported.as_deref(), Some(archive.display().to_string().as_str()), "{case}");
            let rendered = error.to_string();
            assert!(rendered.contains(&format!("needs: {}", archive.display())), "{case}:\n{rendered}");
            assert!(rendered.contains("Replace invalid archive"), "{case}:\n{rendered}");
            assert!(rendered.contains("unset ELEPHC_WEB_LIB_DIR"), "{case}:\n{rendered}");
            assert!(
                !rendered.contains(&format!("Put {filename} in")),
                "an existing entry must not be reported as missing, {case}:\n{rendered}"
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Installs replacement search directories for the current test thread, clearing them on
    /// drop so a panicking test cannot leak them into the next test run on the same thread.
    struct TestArchiveSearchDirs;

    impl TestArchiveSearchDirs {
        /// Makes `archive_search_dirs()` answer `directories` until the guard is dropped.
        fn install(directories: Vec<PathBuf>) -> Self {
            TEST_ARCHIVE_SEARCH_DIRS.with(|slot| *slot.borrow_mut() = Some(directories));
            Self
        }
    }

    impl Drop for TestArchiveSearchDirs {
        /// Restores the executable- and environment-derived search directories.
        fn drop(&mut self) {
            TEST_ARCHIVE_SEARCH_DIRS.with(|slot| *slot.borrow_mut() = None);
        }
    }

    /// A dangling symbolic link where an archive belongs stops production discovery and is
    /// reported as an invalid file at that path, with the directories reached so far (#1420).
    ///
    /// `Path::exists()` follows the link and answers false for a dangling one, so discovery
    /// skipped it and linked the valid archive a later directory holds, never reaching
    /// `validate_archive`. This drives `archive_path()` itself, the entry point linking uses,
    /// so the search, the validation and the `looked in:` context all come from the same
    /// `archive_search_dirs()` list: the directories up to the match are listed, the one after
    /// it is not. The installed directories also set aside an inherited `ELEPHC_TLS_LIB_DIR`,
    /// so the test checks discovery whatever the developer's shell exports.
    #[test]
    fn dangling_archive_link_stops_production_discovery_with_its_search_context() {
        let bridge = bridge_for_library("elephc_tls").expect("tls bridge");
        let filename = bridge.archive_filename();
        let base = std::env::temp_dir().join(format!(
            "elephc-dangling-archive-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let directories: Vec<PathBuf> =
            ["first", "second", "third"].iter().map(|name| base.join(name)).collect();
        for directory in &directories {
            std::fs::create_dir_all(directory).expect("create search directory");
        }
        let dangling = directories[1].join(&filename);
        std::os::unix::fs::symlink(base.join("nowhere.a"), &dangling).expect("create dangling link");
        std::fs::write(directories[2].join(&filename), b"!<arch>\n").expect("create later archive");

        let error = {
            let _search = TestArchiveSearchDirs::install(directories.clone());
            assert_eq!(bridge.find_archive().as_deref(), Some(dangling.as_path()));
            bridge
                .archive_path()
                .expect_err("a dangling link must stop discovery, not fall through to a later archive")
        };
        let _ = std::fs::remove_dir_all(&base);

        let LinkError::MissingBridge { archive, searched, override_dir, .. } = &error else {
            panic!("expected a missing-bridge error, got {error}");
        };
        assert_eq!(archive.as_deref(), Some(dangling.display().to_string().as_str()));
        assert_eq!(
            searched,
            &directories[..=1]
                .iter()
                .map(|directory| directory.display().to_string())
                .collect::<Vec<_>>()
        );
        assert_eq!(override_dir, &None);
        let rendered = error.to_string();
        assert!(rendered.contains(&format!("needs: {}", dangling.display())), "{rendered}");
        for reached in &directories[..=1] {
            let line = format!("    {}", reached.display());
            assert!(rendered.lines().any(|rendered_line| rendered_line == line), "{rendered}");
        }
        let later = format!("    {}", directories[2].display());
        assert!(
            !rendered.lines().any(|rendered_line| rendered_line == later),
            "a directory after the match must not be listed as searched:\n{rendered}"
        );
        assert!(rendered.contains("Replace invalid archive"), "{rendered}");
        assert!(rendered.contains("ELEPHC_TLS_LIB_DIR"), "{rendered}");
    }

    /// The override error names the archive that was actually wanted.
    ///
    /// `ELEPHC_MAGICIAN_LIB_DIR` resolves TWO archives — the plain `libelephc_magician.a` and
    /// the curl-aware `libelephc_magician_curl.a`. Reporting the plain one for a missing
    /// curl-aware build sends someone looking for a file that is present and fine.
    #[test]
    fn invalid_override_message_names_the_curl_aware_archive_when_that_is_the_one_missing() {
        let bridge = bridge_for_library("elephc_magician").expect("magician bridge");
        let directory = std::env::temp_dir().join(format!(
            "elephc-override-curl-miss-{}",
            std::process::id()
        ));
        let rendered = bridge
            .validate_override_archive(&bridge.magician_curl_archive_filename(), &directory)
            .expect_err("an override directory without the archive must fail")
            .to_string();

        assert!(rendered.contains("needs: libelephc_magician_curl.a"));
        assert!(!rendered.contains("needs: libelephc_magician.a"));
    }

    /// An unknown named bridge has no archive or search metadata, so only its name is rendered.
    #[test]
    fn missing_bridge_outside_the_table_renders_only_its_name() {
        let error = LinkError::MissingBridge {
            name: "elephc_not_a_bridge".to_string(),
            archive: None,
            env_var: None,
            searched: Vec::new(),
            override_dir: None,
        };
        assert_eq!(
            error.to_string(),
            "required Elephc bridge `elephc_not_a_bridge` could not be found"
        );

        let path = std::env::temp_dir();
        let plan = LinkPlan::from_items(vec![LinkItem::bridge_archive(
            &path,
            "elephc_not_a_bridge",
            false,
        )]);
        let rendered = resolve_with(&plan, &[], Platform::Linux, |_| {
            panic!("an exact path must not invoke discovery")
        })
        .expect_err("an unknown bridge with a missing exact archive must fail")
        .to_string();
        assert!(rendered.contains(&format!("needs: {}", path.display())));
        assert!(!rendered.contains("looked in:"));
    }

    /// Verifies exact bridge items reject empty files and symbolic links before rendering.
    #[test]
    fn exact_bridge_requires_nonempty_regular_nonsymlink_file() {
        let base = std::env::temp_dir().join(format!(
            "elephc-linker-bridge-validation-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&base).expect("create bridge validation fixture");
        let empty = base.join("empty.a");
        std::fs::write(&empty, b"").expect("create empty archive fixture");
        let empty_plan = LinkPlan::from_items(vec![LinkItem::bridge_archive(
            &empty,
            "elephc_tls",
            false,
        )]);
        let invalid = resolve_with(&empty_plan, &[], Platform::Linux, |_| {
            panic!("exact path must not invoke locator")
        })
        .expect_err("empty exact-path archive must fail");
        assert!(invalid.to_string().contains(&empty.display().to_string()));
        assert!(!invalid.to_string().contains("looked in:"));

        let symlink = base.join("symlink.a");
        let _ = std::fs::remove_file(&symlink);
        std::os::unix::fs::symlink(std::env::current_exe().expect("test executable"), &symlink)
            .expect("create archive symlink fixture");
        let invalid = validate_archive_path("elephc_tls", symlink.clone())
            .expect_err("a symlink is not a regular archive")
            .to_string();
        assert!(invalid.contains(&symlink.display().to_string()));
        assert!(!invalid.contains("looked in:"));

        let _ = std::fs::remove_file(empty);
        let _ = std::fs::remove_file(symlink);
        let _ = std::fs::remove_dir(base);
    }

    /// `resolve()` only chooses the curl-aware `elephc_magician` locator when the SAME
    /// plan also names `elephc_curl` — an eval-only plan (no curl anywhere in it) must
    /// keep resolving the plain `libelephc_magician.a` slot, so a curl-free program never
    /// pays any curl-aware-build cost.
    #[test]
    fn plan_requires_library_finds_named_and_resolved_curl_bridge() {
        let magician_only = LinkPlan::from_items(vec![LinkItem::NamedLibrary {
            name: "elephc_magician".to_string(),
            origin: LinkOrigin::Runtime,
        }]);
        assert!(!plan_requires_library(&magician_only, "elephc_curl"));

        let both_named = LinkPlan::from_items(vec![
            LinkItem::NamedLibrary {
                name: "elephc_magician".to_string(),
                origin: LinkOrigin::Runtime,
            },
            LinkItem::NamedLibrary {
                name: "elephc_curl".to_string(),
                origin: LinkOrigin::Runtime,
            },
        ]);
        assert!(plan_requires_library(&both_named, "elephc_curl"));

        // A test harness that hands `resolve()` an already-located `StaticArchive` (rather
        // than a `NamedLibrary` still waiting on bridge resolution) must be recognized too.
        let already_resolved = LinkPlan::from_items(vec![LinkItem::bridge_archive(
            PathBuf::from("/tmp/libelephc_curl.a"),
            "elephc_curl",
            true,
        )]);
        assert!(plan_requires_library(&already_resolved, "elephc_curl"));
    }

    /// The curl-aware magician archive is a DISTINCT filename from the plain one — this is
    /// the invariant `magician_curl_archive_path`'s doc comment depends on: the two builds
    /// must never share (and therefore never clobber) one file on disk.
    #[test]
    fn magician_curl_archive_filename_is_distinct_from_the_plain_one() {
        let magician = bridge_for_library("elephc_magician").expect("magician bridge");
        assert_eq!(magician.archive_filename(), "libelephc_magician.a");
        assert_eq!(
            magician.magician_curl_archive_filename(),
            "libelephc_magician_curl.a"
        );
        assert_ne!(
            magician.archive_filename(),
            magician.magician_curl_archive_filename()
        );
    }

    /// The exact routing decision `resolve()` makes (per-bridge, once per plan): the
    /// `elephc_magician` bridge resolves to a `_curl`-suffixed archive only when the SAME
    /// plan also names `elephc_curl`; every other bridge, and a magician-only plan, must
    /// keep resolving to the plain archive. Exercised through `resolve_with`'s injected
    /// locator (mirroring `resolve()`'s own closure shape exactly) with sentinel paths, so
    /// this needs no real bridge archives on disk — only `plan_requires_library`'s real
    /// (already separately tested) answer drives which branch each fake locator call
    /// takes.
    #[test]
    fn resolve_routes_magician_to_the_curl_aware_locator_only_when_the_plan_needs_curl() {
        /// Resolves a plan with sentinel archives while preserving the real routing decision.
        fn resolve_with_fake_locators(plan: &LinkPlan) -> BridgeResolution {
            let needs_curl = plan_requires_library(plan, "elephc_curl");
            resolve_with(plan, &[], Platform::Linux, |bridge| {
                if bridge.lib_name == "elephc_magician" && needs_curl {
                    Ok(PathBuf::from("/fake/libelephc_magician_curl.a"))
                } else {
                    Ok(PathBuf::from(format!("/fake/lib{}.a", bridge.lib_name)))
                }
            })
            .expect("fake locators never fail")
        }

        /// Extracts the resolved Magician archive path from a synthetic link plan.
        fn magician_archive_path(resolution: &BridgeResolution) -> PathBuf {
            resolution
                .plan
                .items()
                .iter()
                .find_map(|item| match item {
                    LinkItem::StaticArchive {
                        path,
                        origin: LinkOrigin::Bridge { name },
                        ..
                    } if name == "elephc_magician" => Some(path.clone()),
                    _ => None,
                })
                .expect("elephc_magician resolved to a static archive")
        }

        let magician_and_curl = LinkPlan::from_items(vec![
            LinkItem::NamedLibrary {
                name: "elephc_magician".to_string(),
                origin: LinkOrigin::Runtime,
            },
            LinkItem::NamedLibrary {
                name: "elephc_curl".to_string(),
                origin: LinkOrigin::Runtime,
            },
        ]);
        let resolution = resolve_with_fake_locators(&magician_and_curl);
        assert_eq!(
            magician_archive_path(&resolution),
            PathBuf::from("/fake/libelephc_magician_curl.a")
        );

        let magician_only = LinkPlan::from_items(vec![LinkItem::NamedLibrary {
            name: "elephc_magician".to_string(),
            origin: LinkOrigin::Runtime,
        }]);
        let resolution = resolve_with_fake_locators(&magician_only);
        assert_eq!(
            magician_archive_path(&resolution),
            PathBuf::from("/fake/libelephc_magician.a")
        );
    }
}
