//! Purpose:
//! Owns the trusted, compiled-in native package catalog and immutable recipes.
//!
//! Called from:
//! - Manifest validation, lock expansion, installation, and compilation resolution.
//!
//! Key details:
//! - Project files select only catalogued names and exact versions; they never supply executable data.
//! - A source may list extra HTTPS mirrors of the same bytes. The lock keeps the canonical URL and SHA-256.

use crate::codegen_support::platform::Target;

use super::error::{NativeError, NativeErrorKind};

/// Verified upstream source metadata embedded in the compiler.
///
/// `mirrors` lists extra HTTPS URLs for the same bytes. The canonical `https_url`,
/// `sha256`, and `exact_size` stay the lock identity; a mirror is used only after the
/// canonical host fails with a transport error, and its body is checked against the
/// same size and SHA-256.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceArchive {
    pub https_url: &'static str,
    pub sha256: &'static str,
    pub exact_size: u64,
    pub body_limit: u64,
    pub mirrors: &'static [&'static str],
}

/// Compressed tar flavour of one catalog source, derived from the trusted URL's suffix.
///
/// The format is explicit rather than sniffed from the downloaded bytes so the cache file name,
/// the decompressor, and the recipe all agree on what the verified SHA-256 identifies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFormat {
    /// gzip-compressed tar (`.tar.gz`), inflated by flate2's pure-Rust backend.
    TarGz,
    /// xz-compressed tar (`.tar.xz`), inflated by the pure-Rust `lzma-rs` decoder.
    TarXz,
}

impl ArchiveFormat {
    /// Returns the URL suffix and content-addressed cache extension of this format.
    pub fn extension(self) -> &'static str {
        match self {
            Self::TarGz => "tar.gz",
            Self::TarXz => "tar.xz",
        }
    }
}

impl SourceArchive {
    /// Derives the archive format from the catalog URL suffix, failing closed on any other suffix
    /// so an unrecognised container can never reach the extractor. Codeload URLs carry the
    /// compression as a path segment (`/tar.gz/refs/tags/...`) rather than a file suffix.
    pub fn format(&self) -> Result<ArchiveFormat, NativeError> {
        [ArchiveFormat::TarGz, ArchiveFormat::TarXz]
            .into_iter()
            .find(|format| {
                let extension = format.extension();
                self.https_url.ends_with(&format!(".{extension}"))
                    || self.https_url.contains(&format!("/{extension}/"))
                    // `.tgz` is the same gzip-compressed tar container as `.tar.gz`;
                    // upstream ICU's release assets use that spelling. The cache still
                    // keys on `tar.gz` so one decompressor describes both spellings.
                    || (*format == ArchiveFormat::TarGz
                        && (self.https_url.ends_with(".tgz")
                            || self.https_url.contains("/tgz/")))
            })
            .ok_or_else(|| {
                NativeError::new(
                    NativeErrorKind::Catalog,
                    format!(
                        "catalog source URL '{}' has no supported archive suffix (.tar.gz, .tgz, .tar.xz)",
                        self.https_url
                    ),
                )
            })
    }
}

/// One immutable version and recipe in the trusted catalog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageVersion {
    pub version: &'static str,
    pub source: SourceArchive,
    pub recipe_revision: u32,
    pub dependencies: &'static [&'static str],
    pub supported_targets: &'static [&'static str],
    pub ordered_link_outputs: &'static [&'static str],
    pub retained_headers: &'static [&'static str],
    pub provides: &'static [&'static str],
    /// Target-specific system ABI libraries appended after the managed archives.
    pub system_libraries: &'static [(&'static str, &'static [&'static str])],
}

/// A named package and its default exact version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PackageSpec {
    pub name: &'static str,
    pub default_version: &'static str,
    pub versions: &'static [PackageVersion],
}

/// Targets both catalogued packages build for.
///
/// pcre2 and zlib are plain autoconf/make projects with no host assumptions
/// beyond a working C compiler, so the iOS entries carry no per-package caveat.
/// They do require an SDK-aware compiler: `resolve_toolchain` already refuses
/// any cross target without explicit `ELEPHC_NATIVE_CC`/`AR`/`RANLIB`, and for
/// iOS those must carry `-target` and `-isysroot` or configure will silently
/// probe the host instead.
const TARGETS: &[&str] = &[
    "macos-aarch64",
    "ios-arm64",
    "ios-sim-arm64",
    "linux-aarch64",
    "linux-x86_64",
];
const PCRE2_ARCHIVES: &[&str] = &[
    "lib/libelephc_pcre2_shim.a",
    "lib/libpcre2-posix.a",
    "lib/libpcre2-8.a",
];
const PCRE2_HEADERS: &[&str] = &["include/pcre2.h", "include/pcre2posix.h"];
const ZLIB_ARCHIVES: &[&str] = &["lib/libz.a"];
const ZLIB_HEADERS: &[&str] = &["include/zlib.h", "include/zconf.h"];
/// libgmp's only public header (`gmp.h` is generated by configure from `gmp-h.in`) and
/// its single static archive.
const GMP_ARCHIVES: &[&str] = &["lib/libgmp.a"];
const GMP_HEADERS: &[&str] = &["include/gmp.h"];
const OPENSSL_ARCHIVES: &[&str] = &["lib/libssl.a", "lib/libcrypto.a"];
/// Every public OpenSSL 3.5.8 header curl's TLS backend and libzip's AES backend transitively
/// include: the static headers shipped in the release tarball plus the ones OpenSSL's own
/// `Configure`/`make build_libs` generates from `.h.in` templates. Verified against a real
/// `no-shared no-legacy` build (see `openssl_catalog_snapshot_is_exact`).
const OPENSSL_HEADERS: &[&str] = &[
    "include/openssl/aes.h", "include/openssl/asn1.h", "include/openssl/asn1err.h", "include/openssl/asn1t.h",
    "include/openssl/async.h", "include/openssl/asyncerr.h", "include/openssl/bio.h", "include/openssl/bioerr.h",
    "include/openssl/blowfish.h", "include/openssl/bn.h", "include/openssl/bnerr.h", "include/openssl/buffer.h",
    "include/openssl/buffererr.h", "include/openssl/byteorder.h", "include/openssl/camellia.h", "include/openssl/cast.h",
    "include/openssl/cmac.h", "include/openssl/cmp_util.h", "include/openssl/cmp.h", "include/openssl/cmperr.h",
    "include/openssl/cms.h", "include/openssl/cmserr.h", "include/openssl/comp.h", "include/openssl/comperr.h",
    "include/openssl/conf_api.h", "include/openssl/conf.h", "include/openssl/conferr.h", "include/openssl/configuration.h",
    "include/openssl/conftypes.h", "include/openssl/core_dispatch.h", "include/openssl/core_names.h", "include/openssl/core_object.h",
    "include/openssl/core.h", "include/openssl/crmf.h", "include/openssl/crmferr.h", "include/openssl/crypto.h",
    "include/openssl/cryptoerr_legacy.h", "include/openssl/cryptoerr.h", "include/openssl/ct.h", "include/openssl/cterr.h",
    "include/openssl/decoder.h", "include/openssl/decodererr.h", "include/openssl/des.h", "include/openssl/dh.h",
    "include/openssl/dherr.h", "include/openssl/dsa.h", "include/openssl/dsaerr.h", "include/openssl/dtls1.h",
    "include/openssl/e_os2.h", "include/openssl/e_ostime.h", "include/openssl/ebcdic.h", "include/openssl/ec.h",
    "include/openssl/ecdh.h", "include/openssl/ecdsa.h", "include/openssl/ecerr.h", "include/openssl/encoder.h",
    "include/openssl/encodererr.h", "include/openssl/engine.h", "include/openssl/engineerr.h", "include/openssl/err.h",
    "include/openssl/ess.h", "include/openssl/esserr.h", "include/openssl/evp.h", "include/openssl/evperr.h",
    "include/openssl/fips_names.h", "include/openssl/fipskey.h", "include/openssl/hmac.h", "include/openssl/hpke.h",
    "include/openssl/http.h", "include/openssl/httperr.h", "include/openssl/idea.h", "include/openssl/indicator.h",
    "include/openssl/kdf.h", "include/openssl/kdferr.h", "include/openssl/lhash.h", "include/openssl/macros.h",
    "include/openssl/md2.h", "include/openssl/md4.h", "include/openssl/md5.h", "include/openssl/mdc2.h",
    "include/openssl/ml_kem.h", "include/openssl/modes.h", "include/openssl/obj_mac.h", "include/openssl/objects.h",
    "include/openssl/objectserr.h", "include/openssl/ocsp.h", "include/openssl/ocsperr.h", "include/openssl/opensslconf.h",
    "include/openssl/opensslv.h", "include/openssl/ossl_typ.h", "include/openssl/param_build.h", "include/openssl/params.h",
    "include/openssl/pem.h", "include/openssl/pem2.h", "include/openssl/pemerr.h", "include/openssl/pkcs12.h",
    "include/openssl/pkcs12err.h", "include/openssl/pkcs7.h", "include/openssl/pkcs7err.h", "include/openssl/prov_ssl.h",
    "include/openssl/proverr.h", "include/openssl/provider.h", "include/openssl/quic.h", "include/openssl/rand.h",
    "include/openssl/randerr.h", "include/openssl/rc2.h", "include/openssl/rc4.h", "include/openssl/rc5.h",
    "include/openssl/ripemd.h", "include/openssl/rsa.h", "include/openssl/rsaerr.h", "include/openssl/safestack.h",
    "include/openssl/seed.h", "include/openssl/self_test.h", "include/openssl/sha.h", "include/openssl/srp.h",
    "include/openssl/srtp.h", "include/openssl/ssl.h", "include/openssl/ssl2.h", "include/openssl/ssl3.h",
    "include/openssl/sslerr_legacy.h", "include/openssl/sslerr.h", "include/openssl/stack.h", "include/openssl/store.h",
    "include/openssl/storeerr.h", "include/openssl/symhacks.h", "include/openssl/thread.h", "include/openssl/tls1.h",
    "include/openssl/trace.h", "include/openssl/ts.h", "include/openssl/tserr.h", "include/openssl/txt_db.h",
    "include/openssl/types.h", "include/openssl/ui.h", "include/openssl/uierr.h", "include/openssl/whrlpool.h",
    "include/openssl/x509_acert.h", "include/openssl/x509_vfy.h", "include/openssl/x509.h", "include/openssl/x509err.h",
    "include/openssl/x509v3.h", "include/openssl/x509v3err.h",
];
const NGHTTP2_ARCHIVES: &[&str] = &["lib/libnghttp2.a"];
const NGHTTP2_HEADERS: &[&str] =
    &["include/nghttp2/nghttp2.h", "include/nghttp2/nghttp2ver.h"];
const LIBSSH2_ARCHIVES: &[&str] = &["lib/libssh2.a"];
/// libssh2's three public headers. `libssh2.h` and `libssh2_sftp.h` are what curl's
/// `lib/vssh/libssh2.c` includes; `libssh2_publickey.h` is retained because `libssh2.h`
/// documents it as part of the installed interface and a header set that is a subset of
/// the upstream install is a trap for the next consumer.
const LIBSSH2_HEADERS: &[&str] = &[
    "include/libssh2.h",
    "include/libssh2_publickey.h",
    "include/libssh2_sftp.h",
];
/// The xml bridge's link inputs, shim first: `libelephc_libxml2_shim.a` reaches into libxml2's
/// parser-context and entity structs on the bridge's behalf, so it must precede `libxml2.a`.
const LIBXML2_ARCHIVES: &[&str] = &["lib/libelephc_libxml2_shim.a", "lib/libxml2.a"];
/// Every public libxml2 2.15.3 header: the 45 static `include/libxml/*.h` files shipped in the
/// release tarball plus `xmlversion.h`, which `configure` generates from `xmlversion.h.in` into
/// the build tree (see `recipes/libxml2.rs`). Retained in full, not just the parser subset the
/// shim includes, because the set is the installed interface future extensions (xmlwriter,
/// xmlreader, XPath, DOM) compile against.
const LIBXML2_HEADERS: &[&str] = &[
    "include/libxml/HTMLparser.h", "include/libxml/HTMLtree.h", "include/libxml/SAX.h", "include/libxml/SAX2.h",
    "include/libxml/c14n.h", "include/libxml/catalog.h", "include/libxml/chvalid.h", "include/libxml/debugXML.h",
    "include/libxml/dict.h", "include/libxml/encoding.h", "include/libxml/entities.h", "include/libxml/globals.h",
    "include/libxml/hash.h", "include/libxml/list.h", "include/libxml/nanoftp.h", "include/libxml/nanohttp.h",
    "include/libxml/parser.h", "include/libxml/parserInternals.h", "include/libxml/pattern.h", "include/libxml/relaxng.h",
    "include/libxml/schemasInternals.h", "include/libxml/schematron.h", "include/libxml/threads.h", "include/libxml/tree.h",
    "include/libxml/uri.h", "include/libxml/valid.h", "include/libxml/xinclude.h", "include/libxml/xlink.h",
    "include/libxml/xmlIO.h", "include/libxml/xmlautomata.h", "include/libxml/xmlerror.h", "include/libxml/xmlexports.h",
    "include/libxml/xmlmemory.h", "include/libxml/xmlmodule.h", "include/libxml/xmlreader.h", "include/libxml/xmlregexp.h",
    "include/libxml/xmlsave.h", "include/libxml/xmlschemas.h", "include/libxml/xmlschemastypes.h", "include/libxml/xmlstring.h",
    "include/libxml/xmlunicode.h", "include/libxml/xmlversion.h", "include/libxml/xmlwriter.h", "include/libxml/xpath.h",
    "include/libxml/xpathInternals.h", "include/libxml/xpointer.h",
];
const CURL_ARCHIVES: &[&str] = &["lib/libcurl.a"];
const CURL_HEADERS: &[&str] = &[
    "include/curl/curl.h",
    "include/curl/curlver.h",
    "include/curl/easy.h",
    "include/curl/header.h",
    "include/curl/mprintf.h",
    "include/curl/multi.h",
    "include/curl/options.h",
    "include/curl/stdcheaders.h",
    "include/curl/system.h",
    "include/curl/typecheck-gcc.h",
    "include/curl/urlapi.h",
    "include/curl/websockets.h",
];
const PCRE2_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "10.47",
    source: SourceArchive {
        https_url: "https://github.com/PCRE2Project/pcre2/releases/download/pcre2-10.47/pcre2-10.47.tar.gz",
        sha256: "c08ae2388ef333e8403e670ad70c0a11f1eed021fd88308d7e02f596fcd9dc16",
        exact_size: 2_792_969,
        body_limit: 32 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 15,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: PCRE2_ARCHIVES,
    retained_headers: PCRE2_HEADERS,
    provides: &["pcre2"],
    system_libraries: &[],
}];
const ZLIB_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "1.3.2",
    source: SourceArchive {
        https_url:
            "https://github.com/madler/zlib/releases/download/v1.3.2/zlib-1.3.2.tar.gz",
        sha256: "bb329a0a2cd0274d05519d61c667c062e06990d72e125ee2dfa8de64f0119d16",
        exact_size: 1_502_830,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 1,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: ZLIB_ARCHIVES,
    retained_headers: ZLIB_HEADERS,
    provides: &["zlib"],
    system_libraries: &[],
}];
/// Frozen source identity copied verbatim from `scripts/docs/curl_surface.json`. OpenSSL
/// is used only as libcurl's TLS backend; `openssl_encrypt`/`hash()` stay on `elephc-crypto`.
const OPENSSL_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "3.5.8",
    source: SourceArchive {
        https_url:
            "https://github.com/openssl/openssl/releases/download/openssl-3.5.8/openssl-3.5.8.tar.gz",
        sha256: "a8f84a39918ec6415ce765d9b429d313ba97b8143169c172e734b9514464f5b2",
        exact_size: 53_213_818,
        body_limit: 128 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 2,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: OPENSSL_ARCHIVES,
    retained_headers: OPENSSL_HEADERS,
    provides: &["openssl"],
    system_libraries: &[],
}];
/// The libcrypto-only OpenSSL build used by the cipher bridge. It is deliberately
/// separate from curl's 3.5.8 TLS pin: PHP 8.5's 135-cipher default-provider list
/// gained nine AES-CBC-HMAC-ETM entries in 3.6.4, and curl's TLS link must not be
/// forced onto that newer ABI by an unrelated cipher feature.
const OPENSSL_CRYPTO_ARCHIVES: &[&str] = &["lib/libcrypto.a"];
const OPENSSL_CRYPTO_HEADERS: &[&str] = &[
    "include/openssl/core_dispatch.h",
    "include/openssl/core_names.h",
    "include/openssl/crypto.h",
    "include/openssl/evp.h",
    "include/openssl/objects.h",
    "include/openssl/opensslv.h",
    "include/openssl/params.h",
    "include/openssl/provider.h",
    "include/openssl/types.h",
];
const OPENSSL_CRYPTO_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "3.6.4",
    source: SourceArchive {
        https_url:
            "https://github.com/openssl/openssl/releases/download/openssl-3.6.4/openssl-3.6.4.tar.gz",
        sha256: "9bffaa1ad1e07b354c21bd3324ec02fa15579f45a7d0494b3e74bc449b7333ef",
        exact_size: 55_003_802,
        body_limit: 128 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 2,
    dependencies: &["zlib"],
    supported_targets: TARGETS,
    ordered_link_outputs: OPENSSL_CRYPTO_ARCHIVES,
    retained_headers: OPENSSL_CRYPTO_HEADERS,
    provides: &["openssl-crypto"],
    system_libraries: &[],
}];
/// libcurl's HTTP/2 framing library. Built `--enable-lib-only`, which is why it has no
/// dependencies of its own: only nghttp2's *applications* need zlib/OpenSSL/libev/c-ares.
const NGHTTP2_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "1.70.0",
    source: SourceArchive {
        https_url:
            "https://github.com/nghttp2/nghttp2/releases/download/v1.70.0/nghttp2-1.70.0.tar.gz",
        sha256: "aa317e2cf9dca6afa0aed68f8fad6ff303ec6982e25a78c75c0b65e2b9b3ded5",
        exact_size: 3_104_002,
        body_limit: 32 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 2,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: NGHTTP2_ARCHIVES,
    retained_headers: NGHTTP2_HEADERS,
    provides: &["nghttp2"],
    system_libraries: &[],
}];
/// libcurl's SSH transport, backing the `scp://` and `sftp://` protocol handlers. Built
/// against the managed `openssl` (crypto backend) and `zlib` (SSH channel compression),
/// so it is the second catalog package with a non-empty `dependencies` list.
const LIBSSH2_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "1.11.1",
    source: SourceArchive {
        https_url:
            "https://github.com/libssh2/libssh2/releases/download/libssh2-1.11.1/libssh2-1.11.1.tar.gz",
        sha256: "d9ec76cbe34db98eec3539fe2c899d26b0c837cb3eb466a56b0f109cabf658f7",
        exact_size: 1_093_012,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 2,
    dependencies: &["openssl", "zlib"],
    supported_targets: TARGETS,
    ordered_link_outputs: LIBSSH2_ARCHIVES,
    retained_headers: LIBSSH2_HEADERS,
    provides: &["libssh2"],
    system_libraries: &[],
}];
/// Frozen source identity copied verbatim from `scripts/docs/curl_surface.json`. Statically
/// linked against the managed `openssl`, `zlib`, `nghttp2` and `libssh2` packages; never a
/// system libcurl/OpenSSL.
///
/// DEPENDENCY ORDER IS LINK ORDER. `resolver::resolve_for_compilation_with` walks this list
/// depth-first and splices each package's own dependencies in right behind it, so
/// `["libssh2", "nghttp2", "openssl", "zlib"]` resolves to
/// `curl, libssh2, openssl, zlib, nghttp2` — exactly the one-pass static link order the
/// archives require (`libcurl.a` needs libssh2 and nghttp2 symbols, `libssh2.a` needs
/// OpenSSL's and zlib's). Putting `openssl` first, as revision 1 did when nothing depended
/// on it, would leave `libssh2.a` after the archives that satisfy it.
const CURL_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "8.21.0",
    source: SourceArchive {
        https_url: "https://curl.se/download/curl-8.21.0.tar.gz",
        sha256: "d9b327997999045a24cda50f3983e69e51c516bd8be6ef9842fc7f99135e33bb",
        exact_size: 4_298_225,
        body_limit: 32 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 4,
    dependencies: &["libssh2", "nghttp2", "openssl", "zlib"],
    supported_targets: TARGETS,
    ordered_link_outputs: CURL_ARCHIVES,
    retained_headers: CURL_HEADERS,
    provides: &["curl"],
    system_libraries: &[],
}];
const ONIGURUMA_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: elephc_builtin_contract::mbstring_abi::regex::ONIGURUMA_VERSION,
    source: SourceArchive {
        https_url: "https://github.com/kkos/oniguruma/releases/download/v6.9.10/onig-6.9.10.tar.gz",
        sha256: "2a5cfc5ae259e4e97f86b68dfffc152cdaffe94e2060b770cb827238d769fc05",
        exact_size: 979_159,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 3,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: &["lib/libelephc_oniguruma_shim.a", "lib/libonig.a"],
    retained_headers: &["include/oniguruma.h", "include/oniggnu.h", "include/elephc_oniguruma.h"],
    provides: &["oniguruma"],
    system_libraries: &[],
}];

/// The XML parser behind the `elephc_xml` bridge (`xml_*` push parser, XMLWriter). The first
/// catalog source published only as `.tar.xz`, which is why the archive format is explicit.
/// Built with the platform's iconv and without zlib, ICU, Python, readline, or dynamic modules,
/// so it has no catalog dependencies and links against nothing the bridge does not already pull in.
const LIBXML2_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "2.15.3",
    source: SourceArchive {
        https_url: "https://download.gnome.org/sources/libxml2/2.15/libxml2-2.15.3.tar.xz",
        sha256: "78262a6e7ac170d6528ebfe2efccdf220191a5af6a6cd61ea4a9a9a5042c7a07",
        exact_size: 3_152_452,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 11,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: LIBXML2_ARCHIVES,
    retained_headers: LIBXML2_HEADERS,
    provides: &["libxml2"],
    system_libraries: &[],
}];
/// GNU MP 6.3.0 is the exact library PHP 8.5's GMP extension is exercised
/// against in this repository. It has no catalogued dependencies: the bridge
/// calls only libgmp's public C API, and every symbol it needs is in
/// `libgmp.a` itself.
const GMP_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "6.3.0",
    source: SourceArchive {
        https_url: "https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz",
        sha256: "a3c2b80201b89e68616f4ad30bc66aee4927c3ce50e33929ca819d5c43538898",
        exact_size: 2_094_196,
        body_limit: 16 * 1024 * 1024,
        mirrors: &["https://ftpmirror.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz"],
    },
    recipe_revision: 2,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: GMP_ARCHIVES,
    retained_headers: GMP_HEADERS,
    provides: &["gmp"],
    system_libraries: &[],
}];
/// libsodium's single static archive. The bridge calls only libsodium's public C API.
const SODIUM_ARCHIVES: &[&str] = &["lib/libsodium.a"];
/// Every public libsodium 1.0.22 header: the pristine source headers plus
/// `sodium/version.h`, which `configure` generates from `version.h.in`.
const SODIUM_HEADERS: &[&str] = &[
    "include/sodium.h",
    "include/sodium/core.h",
    "include/sodium/crypto_aead_aegis128l.h",
    "include/sodium/crypto_aead_aegis256.h",
    "include/sodium/crypto_aead_aes256gcm.h",
    "include/sodium/crypto_aead_chacha20poly1305.h",
    "include/sodium/crypto_aead_xchacha20poly1305.h",
    "include/sodium/crypto_auth.h",
    "include/sodium/crypto_auth_hmacsha256.h",
    "include/sodium/crypto_auth_hmacsha512.h",
    "include/sodium/crypto_auth_hmacsha512256.h",
    "include/sodium/crypto_box.h",
    "include/sodium/crypto_box_curve25519xchacha20poly1305.h",
    "include/sodium/crypto_box_curve25519xsalsa20poly1305.h",
    "include/sodium/crypto_core_ed25519.h",
    "include/sodium/crypto_core_hchacha20.h",
    "include/sodium/crypto_core_hsalsa20.h",
    "include/sodium/crypto_core_keccak1600.h",
    "include/sodium/crypto_core_ristretto255.h",
    "include/sodium/crypto_core_salsa20.h",
    "include/sodium/crypto_core_salsa2012.h",
    "include/sodium/crypto_core_salsa208.h",
    "include/sodium/crypto_generichash.h",
    "include/sodium/crypto_generichash_blake2b.h",
    "include/sodium/crypto_hash.h",
    "include/sodium/crypto_hash_sha256.h",
    "include/sodium/crypto_hash_sha3.h",
    "include/sodium/crypto_hash_sha512.h",
    "include/sodium/crypto_ipcrypt.h",
    "include/sodium/crypto_kdf.h",
    "include/sodium/crypto_kdf_blake2b.h",
    "include/sodium/crypto_kdf_hkdf_sha256.h",
    "include/sodium/crypto_kdf_hkdf_sha512.h",
    "include/sodium/crypto_kem.h",
    "include/sodium/crypto_kem_mlkem768.h",
    "include/sodium/crypto_kem_xwing.h",
    "include/sodium/crypto_kx.h",
    "include/sodium/crypto_onetimeauth.h",
    "include/sodium/crypto_onetimeauth_poly1305.h",
    "include/sodium/crypto_pwhash.h",
    "include/sodium/crypto_pwhash_argon2i.h",
    "include/sodium/crypto_pwhash_argon2id.h",
    "include/sodium/crypto_pwhash_scryptsalsa208sha256.h",
    "include/sodium/crypto_scalarmult.h",
    "include/sodium/crypto_scalarmult_curve25519.h",
    "include/sodium/crypto_scalarmult_ed25519.h",
    "include/sodium/crypto_scalarmult_ristretto255.h",
    "include/sodium/crypto_secretbox.h",
    "include/sodium/crypto_secretbox_xchacha20poly1305.h",
    "include/sodium/crypto_secretbox_xsalsa20poly1305.h",
    "include/sodium/crypto_secretstream_xchacha20poly1305.h",
    "include/sodium/crypto_shorthash.h",
    "include/sodium/crypto_shorthash_siphash24.h",
    "include/sodium/crypto_sign.h",
    "include/sodium/crypto_sign_ed25519.h",
    "include/sodium/crypto_sign_edwards25519sha512batch.h",
    "include/sodium/crypto_stream.h",
    "include/sodium/crypto_stream_chacha20.h",
    "include/sodium/crypto_stream_salsa20.h",
    "include/sodium/crypto_stream_salsa2012.h",
    "include/sodium/crypto_stream_salsa208.h",
    "include/sodium/crypto_stream_xchacha20.h",
    "include/sodium/crypto_stream_xsalsa20.h",
    "include/sodium/crypto_verify_16.h",
    "include/sodium/crypto_verify_32.h",
    "include/sodium/crypto_verify_64.h",
    "include/sodium/crypto_xof_shake128.h",
    "include/sodium/crypto_xof_shake256.h",
    "include/sodium/crypto_xof_turboshake128.h",
    "include/sodium/crypto_xof_turboshake256.h",
    "include/sodium/export.h",
    "include/sodium/private/asm_cet.h",
    "include/sodium/private/chacha20_ietf_ext.h",
    "include/sodium/private/common.h",
    "include/sodium/private/ed25519_ref10.h",
    "include/sodium/private/ed25519_ref10_fe_25_5.h",
    "include/sodium/private/ed25519_ref10_fe_51.h",
    "include/sodium/private/implementations.h",
    "include/sodium/private/mutex.h",
    "include/sodium/private/quirks.h",
    "include/sodium/private/softaes.h",
    "include/sodium/private/sse2_64_32.h",
    "include/sodium/randombytes.h",
    "include/sodium/randombytes_internal_random.h",
    "include/sodium/randombytes_sysrandom.h",
    "include/sodium/runtime.h",
    "include/sodium/utils.h",
    "include/sodium/version.h",
];
/// libsodium 1.0.22 is the exact library the PHP 8.5.10 oracle links, so every
/// `SODIUM_*` constant (including AEGIS availability and the version triple) matches.
const SODIUM_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "1.0.22",
    source: SourceArchive {
        https_url: "https://github.com/jedisct1/libsodium/releases/download/1.0.22-RELEASE/libsodium-1.0.22.tar.gz",
        sha256: "adbdd8f16149e81ac6078a03aca6fc03b592b89ef7b5ed83841c086191be3349",
        exact_size: 2_008_529,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 1,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: SODIUM_ARCHIVES,
    retained_headers: SODIUM_HEADERS,
    provides: &["libsodium"],
    system_libraries: &[],
}];

/// The tidy bridge's parser: HTML Tidy 5.8.0, the last stable libtidy release.
///
/// libtidy is a pure-C library with no catalogued dependencies. The bridge reaches it
/// through its public API only, so `libtidy.a` is the sole link output and the four
/// public headers are retained for future extensions. Upstream publishes only binary
/// installers as release assets, so the source comes from GitHub's codeload endpoint
/// (byte-identical to the tag archive); the release-asset fallback does not apply.
const LIBTIDY_ARCHIVES: &[&str] = &["lib/libtidy.a"];
/// Every public libtidy 5.8.0 header installed by the upstream build.
const LIBTIDY_HEADERS: &[&str] = &[
    "include/tidy.h",
    "include/tidybuffio.h",
    "include/tidyenum.h",
    "include/tidyplatform.h",
];
const LIBTIDY_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "5.8.0",
    source: SourceArchive {
        https_url: "https://codeload.github.com/htacg/tidy-html5/tar.gz/refs/tags/5.8.0",
        sha256: "59c86d5b2e452f63c5cdb29c866a12a4c55b1741d7025cf2f3ce0cde99b0660e",
        exact_size: 1_015_303,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 1,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: LIBTIDY_ARCHIVES,
    retained_headers: LIBTIDY_HEADERS,
    provides: &["libtidy"],
system_libraries: &[],
    }];
/// Pinned file/libmagic with a database embedded by the reviewed recipe.
const LIBMAGIC_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "5.46",
    source: SourceArchive {
        https_url: "https://astron.com/pub/file/file-5.46.tar.gz",
        sha256: "c9cc77c7c560c543135edc555af609d5619dbef011997e988ce40a3d75d86088",
        exact_size: 1_312_892,
        body_limit: 8 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 13,
    dependencies: &["pcre2"],
    supported_targets: TARGETS,
    ordered_link_outputs: &["lib/libelephc_magic_database.a", "lib/libmagic.a"],
    retained_headers: &["include/magic.h"],
    provides: &["libmagic"],
    system_libraries: &[],
}];
/// ICU's C ABI calls C++ implementation code; every target records its runtime.
///
/// The shim archive precedes the ICU archives because it references their symbols.
/// ICU ships its own full data archive (`libicudata.a`), so locale, timezone, and
/// rule-based data are self-contained at run time.
const ICU_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "78.3",
    source: SourceArchive {
        https_url: "https://github.com/unicode-org/icu/releases/download/release-78.3/icu4c-78.3-sources.tgz",
        mirrors: &[],
        sha256: "3a2e7a47604ba702f345878308e6fefeca612ee895cf4a5f222e7955fabfe0c0",
        exact_size: 27_977_255,
        body_limit: 64 * 1024 * 1024,
    },
    recipe_revision: 49,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: &[
        "lib/libelephc_icu_intl_shim.a",
        "lib/libicui18n.a",
        "lib/libicuuc.a",
        "lib/libicudata.a",
    ],
    retained_headers: &["include/elephc_icu_intl_shim.h"],
    provides: &["icu"],
    system_libraries: &[
        ("macos-aarch64", &["c++"]),
        ("ios-arm64", &["c++"]),
        ("ios-sim-arm64", &["c++"]),
        ("linux-aarch64", &["stdc++", "m", "dl", "pthread"]),
        ("linux-x86_64", &["stdc++", "m", "dl", "pthread"]),
    ],
}];
/// bzip2's single static archive and public header, used by libzip's `CM_BZIP2` backend.
const BZIP2_ARCHIVES: &[&str] = &["lib/libbz2.a"];
const BZIP2_HEADERS: &[&str] = &["include/bzlib.h"];
/// XZ Utils' single static archive and the complete public `lzma.h` header set.
const XZ_ARCHIVES: &[&str] = &["lib/liblzma.a"];
const XZ_HEADERS: &[&str] = &[
    "include/lzma.h",
    "include/lzma/base.h",
    "include/lzma/bcj.h",
    "include/lzma/block.h",
    "include/lzma/check.h",
    "include/lzma/container.h",
    "include/lzma/delta.h",
    "include/lzma/filter.h",
    "include/lzma/hardware.h",
    "include/lzma/index.h",
    "include/lzma/index_hash.h",
    "include/lzma/lzma12.h",
    "include/lzma/stream_flags.h",
    "include/lzma/version.h",
    "include/lzma/vli.h",
];
/// libzip's static archive and its two public headers (`zip.h` plus the generated
/// `zipconf.h`).
const LIBZIP_ARCHIVES: &[&str] = &["lib/libzip.a"];
const LIBZIP_HEADERS: &[&str] = &["include/zip.h", "include/zipconf.h"];
const BZIP2_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "1.0.8",
    source: SourceArchive {
        https_url: "https://sourceware.org/pub/bzip2/bzip2-1.0.8.tar.gz",
        sha256: "ab5a03176ee106d3f0fa90e381da478ddae405918153cca248e682cd0c4a2269",
        exact_size: 810_029,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 1,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: BZIP2_ARCHIVES,
    retained_headers: BZIP2_HEADERS,
    provides: &["bzip2"],
    system_libraries: &[],
}];
const XZ_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "5.8.1",
    source: SourceArchive {
        https_url: "https://github.com/tukaani-project/xz/releases/download/v5.8.1/xz-5.8.1.tar.gz",
        sha256: "507825b599356c10dca1cd720c9d0d0c9d5400b9de300af00e4d1ea150795543",
        exact_size: 2_587_189,
        body_limit: 32 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 1,
    dependencies: &[],
    supported_targets: TARGETS,
    ordered_link_outputs: XZ_ARCHIVES,
    retained_headers: XZ_HEADERS,
    provides: &["xz"],
    system_libraries: &[],
}];
/// libzip is the engine behind PHP's `ext/zip`. DEPENDENCY ORDER IS LINK ORDER: `libzip.a`
/// references bzip2, LZMA, zlib, and libcrypto, so each dependency's archive follows it in
/// the resolver's pre-order walk.
const LIBZIP_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "1.11.4",
    source: SourceArchive {
        https_url: "https://github.com/nih-at/libzip/releases/download/v1.11.4/libzip-1.11.4.tar.gz",
        sha256: "82e9f2f2421f9d7c2466bbc3173cd09595a88ea37db0d559a9d0a2dc60dc722e",
        exact_size: 1_301_153,
        body_limit: 16 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 1,
    dependencies: &["bzip2", "xz", "zlib", "openssl"],
    supported_targets: TARGETS,
    ordered_link_outputs: LIBZIP_ARCHIVES,
    retained_headers: LIBZIP_HEADERS,
    provides: &["libzip"],
    system_libraries: &[],
}];

/// PostgreSQL client and frontend support archives, in final static link order.
const LIBPQ_VERSIONS: &[PackageVersion] = &[PackageVersion {
    version: "18.7",
    source: SourceArchive {
        https_url: "https://ftp.postgresql.org/pub/source/v18.7/postgresql-18.7.tar.gz",
        sha256: "19c2dc7d8520e10532d082b43c36c4d2dcc6cd9e40506c6f598e7338f84bbde7",
        exact_size: 30_399_584,
        body_limit: 32 * 1024 * 1024,
        mirrors: &[],
    },
    recipe_revision: 2,
    dependencies: &["openssl"],
    supported_targets: TARGETS,
    ordered_link_outputs: &["lib/libpq.a", "lib/libpgcommon_shlib.a", "lib/libpgport_shlib.a"],
    retained_headers: &["include/libpq-fe.h", "include/libpq-events.h", "include/postgres_ext.h"],
    provides: &["libpq"],
    system_libraries: &[],
}];

const PACKAGES: &[PackageSpec] = &[
    PackageSpec { name: "libmagic", default_version: "5.46", versions: LIBMAGIC_VERSIONS },
    PackageSpec {
        name: "pcre2",
        default_version: "10.47",
        versions: PCRE2_VERSIONS,
    },
    PackageSpec {
        name: "zlib",
        default_version: "1.3.2",
        versions: ZLIB_VERSIONS,
    },
    PackageSpec {
        name: "openssl",
        default_version: "3.5.8",
        versions: OPENSSL_VERSIONS,
    },
    PackageSpec {
        name: "openssl-crypto",
        default_version: "3.6.4",
        versions: OPENSSL_CRYPTO_VERSIONS,
    },
    PackageSpec {
        name: "nghttp2",
        default_version: "1.70.0",
        versions: NGHTTP2_VERSIONS,
    },
    PackageSpec {
        name: "libssh2",
        default_version: "1.11.1",
        versions: LIBSSH2_VERSIONS,
    },
    PackageSpec {
        name: "curl",
        default_version: "8.21.0",
        versions: CURL_VERSIONS,
    },
    PackageSpec {
        name: "oniguruma",
        default_version: elephc_builtin_contract::mbstring_abi::regex::ONIGURUMA_VERSION,
        versions: ONIGURUMA_VERSIONS,
    },
    PackageSpec {
        name: "libxml2",
        default_version: "2.15.3",
        versions: LIBXML2_VERSIONS,
    },
    PackageSpec {
        name: "gmp",
        default_version: "6.3.0",
        versions: GMP_VERSIONS,
    },
    PackageSpec {
        name: "libsodium",
        default_version: "1.0.22",
        versions: SODIUM_VERSIONS,
    },
    PackageSpec {
        name: "icu",
        default_version: "78.3",
        versions: ICU_VERSIONS,
    },
    PackageSpec {
        name: "libtidy",
        default_version: "5.8.0",
        versions: LIBTIDY_VERSIONS,
    },
    PackageSpec {
        name: "bzip2",
        default_version: "1.0.8",
        versions: BZIP2_VERSIONS,
    },
    PackageSpec {
        name: "xz",
        default_version: "5.8.1",
        versions: XZ_VERSIONS,
    },
    PackageSpec {
        name: "libzip",
        default_version: "1.11.4",
        versions: LIBZIP_VERSIONS,
    },
    PackageSpec { name: "libpq", default_version: "18.7", versions: LIBPQ_VERSIONS },
];

/// Returns every package in deterministic catalog order.
pub fn packages() -> &'static [PackageSpec] {
    PACKAGES
}

/// Looks up a package and reports the complete known-name set on failure.
pub fn package(name: &str) -> Result<&'static PackageSpec, NativeError> {
    PACKAGES.iter().find(|package| package.name == name).ok_or_else(|| {
        NativeError::new(
            NativeErrorKind::Catalog,
            format!("unknown native package '{name}'; known packages: {}", known_names()),
        )
    })
}

/// Resolves an exact catalog version, using the package default when omitted.
pub fn version(name: &str, requested: Option<&str>) -> Result<&'static PackageVersion, NativeError> {
    let package = package(name)?;
    let selected = requested.unwrap_or(package.default_version);
    package.versions.iter().find(|version| version.version == selected).ok_or_else(|| {
        NativeError::new(
            NativeErrorKind::Catalog,
            format!("native package '{name}' has no catalogued exact version '{selected}'"),
        )
    })
}

/// Validates that a package recipe supports the selected compiler backend target.
pub fn ensure_target(version: &PackageVersion, target: Target) -> Result<(), NativeError> {
    if !target.supports_current_backend()
        || !version.supported_targets.iter().any(|candidate| *candidate == target.as_str())
    {
        return Err(NativeError::new(
            NativeErrorKind::Catalog,
            format!("native package does not support target '{}'", target.as_str()),
        ));
    }
    Ok(())
}

/// Returns catalog package names as a stable comma-separated diagnostic list.
pub fn known_names() -> String {
    PACKAGES.iter().map(|package| package.name).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pins the reviewed mbregex source, all target identities, and dependency-safe static archive order.
    #[test]
    fn oniguruma_catalog_snapshot_is_exact() {
        let entry = version("oniguruma", None).expect("catalogued Oniguruma");
        assert_eq!(entry.version, "6.9.10");
        assert_eq!(entry.source.exact_size, 979_159);
        assert_eq!(entry.source.sha256, "2a5cfc5ae259e4e97f86b68dfffc152cdaffe94e2060b770cb827238d769fc05");
        assert_eq!(entry.recipe_revision, 3);
        assert_eq!(entry.supported_targets, TARGETS);
        assert_eq!(entry.ordered_link_outputs, ["lib/libelephc_oniguruma_shim.a", "lib/libonig.a"]);
        assert_eq!(entry.retained_headers, ["include/oniguruma.h", "include/oniggnu.h", "include/elephc_oniguruma.h"]);
        assert!(entry.dependencies.is_empty());
    }

    /// Verifies the official PCRE2 source identity and immutable archive order.
    #[test]
    fn pcre2_catalog_snapshot_is_exact() {
        let version = version("pcre2", None).expect("catalogue entry");
        assert_eq!(version.version, "10.47");
        assert_eq!(version.recipe_revision, 15);
        assert_eq!(version.source.exact_size, 2_792_969);
        assert_eq!(version.source.sha256, "c08ae2388ef333e8403e670ad70c0a11f1eed021fd88308d7e02f596fcd9dc16");
        assert_eq!(version.ordered_link_outputs, PCRE2_ARCHIVES);
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// The PHP-visible `PCRE_VERSION` constants must describe the PCRE2 that is actually linked.
    ///
    /// A compiled binary has no shared libpcre2 to interrogate at run time, so
    /// `crates/elephc-builtin-contract/src/catalog_constants.rs` bakes the three PCRE constants in,
    /// and the only value that is not a fiction is the pinned tarball's. A program branching on
    /// the version -- `symfony/polyfill-intl-grapheme` selects `\X` at
    /// `(float) PCRE_VERSION >= 10.44` -- would otherwise be told about a library that is not in
    /// the binary. Bumping this catalogue entry without bumping the constants fails here.
    #[test]
    fn pcre_version_constant_matches_the_pinned_native_dependency() {
        let pinned = version("pcre2", None).expect("catalogue entry").version;
        let constant = elephc_builtin_contract::constants()
            .iter()
            .find(|constant| constant.name == "PCRE_VERSION")
            .expect("PCRE_VERSION is a predefined constant");
        let elephc_builtin_contract::ConstValue::Str(reported) = constant.value else {
            panic!("PCRE_VERSION must be a string, as php's is");
        };
        let (number, _date) = reported
            .split_once(' ')
            .unwrap_or_else(|| panic!("PCRE_VERSION {reported:?} has no release date"));
        assert_eq!(
            number, pinned,
            "PCRE_VERSION {reported:?} describes a different PCRE2 than the pinned {pinned}"
        );
    }

    /// Verifies the official zlib source identity and static archive contract.
    #[test]
    fn zlib_catalog_snapshot_is_exact() {
        let version = version("zlib", None).expect("catalogue entry");
        assert_eq!(version.version, "1.3.2");
        assert_eq!(version.source.exact_size, 1_502_830);
        assert_eq!(
            version.source.sha256,
            "bb329a0a2cd0274d05519d61c667c062e06990d72e125ee2dfa8de64f0119d16"
        );
        assert_eq!(version.ordered_link_outputs, ZLIB_ARCHIVES);
        assert_eq!(version.retained_headers, ZLIB_HEADERS);
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies both catalogued packages accept the iOS targets, and that the
    /// device and simulator entries are separate — they resolve to different
    /// artifact directories, so one must not stand in for the other.
    #[test]
    fn catalog_accepts_ios_targets() {
        use crate::codegen_support::platform::{AppleVariant, Arch};

        for name in ["pcre2", "zlib"] {
            let entry = version(name, None).expect("catalogue entry");
            for target in [
                Target::new_apple(Arch::AArch64, AppleVariant::IOS),
                Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            ] {
                ensure_target(entry, target).unwrap_or_else(|error| {
                    panic!("{name} must support {}: {error}", target.as_str())
                });
            }
            assert!(
                entry.supported_targets.contains(&"ios-arm64")
                    && entry.supported_targets.contains(&"ios-sim-arm64"),
                "{name} must list both iOS targets distinctly"
            );
        }
    }

    /// Verifies unknown package and version inputs fail closed.
    #[test]
    fn catalog_rejects_unknown_selection() {
        assert_eq!(
            package("libfoo").unwrap_err().to_string(),
            "native catalog error: unknown native package 'libfoo'; known packages: libmagic, pcre2, zlib, openssl, openssl-crypto, nghttp2, libssh2, curl, oniguruma, libxml2, gmp, libsodium, icu, libtidy, bzip2, xz, libzip, libpq"
        );
        assert!(version("pcre2", Some("10.46")).is_err());
    }

    /// Keeps all supported targets on the same audited static frontend and TLS package.
    #[test]
    fn pgsql_managed_client_catalog() {
        let client = version("libpq", None).unwrap();
        assert_eq!(client.version, "18.7");
        assert_eq!(client.dependencies, &["openssl"]);
        assert_eq!(client.supported_targets, TARGETS);
        assert_eq!(client.ordered_link_outputs, &["lib/libpq.a", "lib/libpgcommon_shlib.a", "lib/libpgport_shlib.a"]);
        assert!(client.retained_headers.contains(&"include/libpq-fe.h"));
    }

    /// Verifies the official OpenSSL source identity, TLS-only static archive contract, and the
    /// exact header set curl's build compiles against.
    #[test]
    fn openssl_catalog_snapshot_is_exact() {
        let version = version("openssl", None).expect("catalogue entry");
        assert_eq!(version.version, "3.5.8");
        assert_eq!(version.source.exact_size, 53_213_818);
        assert_eq!(
            version.source.sha256,
            "a8f84a39918ec6415ce765d9b429d313ba97b8143169c172e734b9514464f5b2"
        );
        assert_eq!(version.ordered_link_outputs, OPENSSL_ARCHIVES);
        assert_eq!(version.ordered_link_outputs, &["lib/libssl.a", "lib/libcrypto.a"]);
        assert_eq!(version.retained_headers.len(), 142);
        assert!(version.retained_headers.contains(&"include/openssl/ssl.h"));
        assert!(version.retained_headers.contains(&"include/openssl/crypto.h"));
        assert!(version.dependencies.is_empty());
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies the libcrypto-only OpenSSL 3.6.4 source identity and its exact
    /// `libcrypto.a` contract, including the zlib dependency used by its
    /// compression BIO paths.
    #[test]
    fn openssl_crypto_catalog_snapshot_is_exact() {
        let version = version("openssl-crypto", None).expect("catalogue entry");
        assert_eq!(version.version, "3.6.4");
        assert_eq!(version.recipe_revision, 2);
        assert_eq!(version.source.exact_size, 55_003_802);
        assert_eq!(
            version.source.sha256,
            "9bffaa1ad1e07b354c21bd3324ec02fa15579f45a7d0494b3e74bc449b7333ef"
        );
        assert_eq!(version.ordered_link_outputs, &["lib/libcrypto.a"]);
        assert_eq!(version.retained_headers, OPENSSL_CRYPTO_HEADERS);
        assert_eq!(version.dependencies, &["zlib"]);
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies the official nghttp2 source identity and its dependency-free static contract:
    /// the `--enable-lib-only` build links nothing, so an `openssl`/`zlib` entry appearing here
    /// would mean the recipe started building the applications too.
    #[test]
    fn nghttp2_catalog_snapshot_is_exact() {
        let version = version("nghttp2", None).expect("catalogue entry");
        assert_eq!(version.version, "1.70.0");
        assert_eq!(version.source.exact_size, 3_104_002);
        assert_eq!(
            version.source.sha256,
            "aa317e2cf9dca6afa0aed68f8fad6ff303ec6982e25a78c75c0b65e2b9b3ded5"
        );
        assert_eq!(version.ordered_link_outputs, &["lib/libnghttp2.a"]);
        assert_eq!(
            version.retained_headers,
            &["include/nghttp2/nghttp2.h", "include/nghttp2/nghttp2ver.h"]
        );
        assert_eq!(version.recipe_revision, 2);
        assert!(version.dependencies.is_empty());
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies the official libssh2 source identity, static archive contract, and that it
    /// declares the same managed crypto/compression chain curl does — libssh2 is compiled
    /// `--with-crypto=openssl`, so a missing dependency here would mean a system OpenSSL.
    #[test]
    fn libssh2_catalog_snapshot_is_exact() {
        let version = version("libssh2", None).expect("catalogue entry");
        assert_eq!(version.version, "1.11.1");
        assert_eq!(version.source.exact_size, 1_093_012);
        assert_eq!(
            version.source.sha256,
            "d9ec76cbe34db98eec3539fe2c899d26b0c837cb3eb466a56b0f109cabf658f7"
        );
        assert_eq!(version.ordered_link_outputs, &["lib/libssh2.a"]);
        assert_eq!(version.retained_headers, LIBSSH2_HEADERS);
        assert_eq!(version.recipe_revision, 2);
        assert_eq!(version.dependencies, &["openssl", "zlib"]);
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// The fileinfo package embeds its database before libmagic and supports every target.
    #[test]
    fn fileinfo_libmagic_catalog_is_pinned_and_target_complete() {
        let spec = version("libmagic", None).expect("fileinfo native package");
        assert_eq!(spec.version, "5.46");
        assert_eq!(spec.source.exact_size, 1_312_892);
        assert_eq!(spec.source.sha256, "c9cc77c7c560c543135edc555af609d5619dbef011997e988ce40a3d75d86088");
        assert_eq!(spec.supported_targets, TARGETS);
        assert_eq!(spec.ordered_link_outputs, &["lib/libelephc_magic_database.a", "lib/libmagic.a"]);
        assert_eq!(spec.dependencies, &["pcre2"]);
    }

    /// Verifies the pinned HTML Tidy 5.8.0 source identity and dependency-free static
    /// archive contract. libtidy is compiled from `src/*.c` by the reviewed recipe with
    /// no CMake and no system fallback.
    #[test]
    fn libtidy_catalog_snapshot_is_exact() {
        let version = version("libtidy", None).expect("catalogue entry");
        assert_eq!(version.version, "5.8.0");
        assert_eq!(version.source.exact_size, 1_015_303);
        assert_eq!(
            version.source.sha256,
            "59c86d5b2e452f63c5cdb29c866a12a4c55b1741d7025cf2f3ce0cde99b0660e"
        );
        assert_eq!(version.source.format().unwrap(), ArchiveFormat::TarGz);
        assert_eq!(version.ordered_link_outputs, LIBTIDY_ARCHIVES);
        assert_eq!(version.ordered_link_outputs, &["lib/libtidy.a"]);
        assert_eq!(version.retained_headers, LIBTIDY_HEADERS);
        assert_eq!(version.retained_headers.len(), 4);
        assert_eq!(version.recipe_revision, 1);
        assert!(version.dependencies.is_empty());
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies the official libxml2 source identity, the shim-first static archive contract, and
    /// the complete public header set (45 shipped plus the generated `xmlversion.h`). libxml2 is
    /// the first `.tar.xz` source, so the derived archive format is pinned here too.
    #[test]
    fn libxml2_catalog_snapshot_is_exact() {
        let version = version("libxml2", None).expect("catalogue entry");
        assert_eq!(version.version, "2.15.3");
        assert_eq!(version.source.exact_size, 3_152_452);
        assert_eq!(
            version.source.sha256,
            "78262a6e7ac170d6528ebfe2efccdf220191a5af6a6cd61ea4a9a9a5042c7a07"
        );
        assert_eq!(version.source.format().unwrap(), ArchiveFormat::TarXz);
        assert_eq!(version.ordered_link_outputs, LIBXML2_ARCHIVES);
        assert_eq!(
            version.ordered_link_outputs,
            &["lib/libelephc_libxml2_shim.a", "lib/libxml2.a"]
        );
        assert_eq!(version.retained_headers, LIBXML2_HEADERS);
        assert_eq!(version.retained_headers.len(), 46);
        assert!(version.retained_headers.contains(&"include/libxml/parser.h"));
        assert!(version.retained_headers.contains(&"include/libxml/xmlversion.h"));
        assert!(version.retained_headers.contains(&"include/libxml/xmlwriter.h"));
        assert!(version.retained_headers.iter().all(|header| header.starts_with("include/libxml/") && header.ends_with(".h")));
        assert_eq!(version.recipe_revision, 11);
        assert!(version.dependencies.is_empty());
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies GNU MP's official 6.3.0 source identity and its single-archive contract.
    /// `gmp.h` is configure-generated, so the recipe must retain the generated copy
    /// rather than a path from the source tree.
    #[test]
    fn gmp_catalog_snapshot_is_exact() {
        let version = version("gmp", None).expect("catalogue entry");
        assert_eq!(version.version, "6.3.0");
        assert_eq!(version.source.exact_size, 2_094_196);
        assert_eq!(
            version.source.sha256,
            "a3c2b80201b89e68616f4ad30bc66aee4927c3ce50e33929ca819d5c43538898"
        );
        assert_eq!(version.source.format().unwrap(), ArchiveFormat::TarXz);
        assert_eq!(version.ordered_link_outputs, GMP_ARCHIVES);
        assert_eq!(version.ordered_link_outputs, &["lib/libgmp.a"]);
        assert_eq!(version.retained_headers, GMP_HEADERS);
        assert_eq!(version.retained_headers, &["include/gmp.h"]);
        assert_eq!(version.recipe_revision, 2);
        assert!(version.dependencies.is_empty());
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies libzip's exact source identity, the bzip2/LZMA/zlib/OpenSSL dependency order,
    /// and the two retained public headers.
    #[test]
    fn libzip_catalog_snapshot_is_exact() {
        let version = version("libzip", None).expect("catalogue entry");
        assert_eq!(version.version, "1.11.4");
        assert_eq!(version.source.exact_size, 1_301_153);
        assert_eq!(
            version.source.sha256,
            "82e9f2f2421f9d7c2466bbc3173cd09595a88ea37db0d559a9d0a2dc60dc722e"
        );
        assert_eq!(version.ordered_link_outputs, LIBZIP_ARCHIVES);
        assert_eq!(version.retained_headers, LIBZIP_HEADERS);
        assert_eq!(version.dependencies, &["bzip2", "xz", "zlib", "openssl"]);
        assert_eq!(version.recipe_revision, 1);
        assert_eq!(version.supported_targets, TARGETS);
    }

    /// Verifies the bzip2 and XZ Utils source identities and their single-archive contracts.
    #[test]
    fn libzip_compression_dependency_snapshots_are_exact() {
        let bzip2 = version("bzip2", None).expect("bzip2 entry");
        assert_eq!(bzip2.version, "1.0.8");
        assert_eq!(bzip2.source.exact_size, 810_029);
        assert_eq!(
            bzip2.source.sha256,
            "ab5a03176ee106d3f0fa90e381da478ddae405918153cca248e682cd0c4a2269"
        );
        assert_eq!(bzip2.ordered_link_outputs, &["lib/libbz2.a"]);
        assert_eq!(bzip2.retained_headers, &["include/bzlib.h"]);
        assert!(bzip2.dependencies.is_empty());

        let xz = version("xz", None).expect("xz entry");
        assert_eq!(xz.version, "5.8.1");
        assert_eq!(xz.source.exact_size, 2_587_189);
        assert_eq!(
            xz.source.sha256,
            "507825b599356c10dca1cd720c9d0d0c9d5400b9de300af00e4d1ea150795543"
        );
        assert_eq!(xz.ordered_link_outputs, &["lib/liblzma.a"]);
        assert_eq!(xz.retained_headers, XZ_HEADERS);
        assert!(xz.retained_headers.contains(&"include/lzma.h"));
        assert!(xz.dependencies.is_empty());
    }

    /// Verifies every catalogued source carries a recognised archive suffix, so the cache name and
    /// the decompressor are always derivable, and that the derivation itself fails closed.
    #[test]
    fn every_catalog_source_has_a_supported_archive_format() {
        for package in packages() {
            for version in package.versions {
                let format = version.source.format().unwrap_or_else(|error| {
                    panic!("{} {}: {error}", package.name, version.version)
                });
                assert!(
                    version.source.https_url.ends_with(format.extension())
                        || version
                            .source
                            .https_url
                            .contains(&format!("/{}/", format.extension()))
                        || (format == ArchiveFormat::TarGz
                            && (version.source.https_url.ends_with(".tgz")
                                || version.source.https_url.contains("/tgz/")))
                );
            }
        }
        assert_eq!(version("zlib", None).unwrap().source.format().unwrap(), ArchiveFormat::TarGz);
        let codeload = SourceArchive {
            https_url: "https://codeload.github.com/htacg/tidy-html5/tar.gz/refs/tags/5.8.0",
            sha256: "",
            exact_size: 0,
            body_limit: 0,
            mirrors: &[],
        };
        assert_eq!(codeload.format().unwrap(), ArchiveFormat::TarGz);
        let unknown = SourceArchive { https_url: "https://example.invalid/source.zip", sha256: "", exact_size: 0, body_limit: 0, mirrors: &[] };
        let error = unknown.format().unwrap_err();
        assert_eq!(error.kind, NativeErrorKind::Catalog);
        assert!(error.to_string().contains("no supported archive suffix"));
    }

    /// GMP keeps its canonical GNU URL and SHA-256, and adds only the same-bytes FTP mirror.
    #[test]
    fn gmp_source_lists_the_gnu_mirror_without_changing_its_checksum() {
        let source = version("gmp", None).expect("gmp entry").source;
        assert_eq!(source.https_url, "https://ftp.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz");
        assert_eq!(source.sha256, "a3c2b80201b89e68616f4ad30bc66aee4927c3ce50e33929ca819d5c43538898");
        assert_eq!(source.exact_size, 2_094_196);
        assert_eq!(source.mirrors, &["https://ftpmirror.gnu.org/gnu/gmp/gmp-6.3.0.tar.xz"]);
        for package in packages() {
            for package_version in package.versions {
                if package.name == "gmp" {
                    continue;
                }
                assert!(package_version.source.mirrors.is_empty(), "{}", package.name);
            }
        }
    }

    /// Verifies the official curl source identity, static archive contract, and the transitive
    /// dependency declaration that `elephc native add curl` must materialize. THE ORDER OF
    /// `dependencies` IS THE STATIC LINK ORDER (see the constant's own doc comment), so this
    /// asserts the sequence, not just the set.
    #[test]
    fn curl_catalog_snapshot_is_exact() {
        let version = version("curl", None).expect("catalogue entry");
        assert_eq!(version.version, "8.21.0");
        assert_eq!(version.source.exact_size, 4_298_225);
        assert_eq!(
            version.source.sha256,
            "d9b327997999045a24cda50f3983e69e51c516bd8be6ef9842fc7f99135e33bb"
        );
        assert_eq!(version.ordered_link_outputs, CURL_ARCHIVES);
        assert_eq!(version.ordered_link_outputs, &["lib/libcurl.a"]);
        assert_eq!(version.retained_headers, CURL_HEADERS);
        assert_eq!(version.dependencies, &["libssh2", "nghttp2", "openssl", "zlib"]);
        assert_eq!(version.recipe_revision, 4);
        assert_eq!(version.supported_targets, TARGETS);
    }
}
