//! Purpose:
//! Shared helpers for the eval homes of PHP's `ext/hash` functions: algorithm
//! validation, context specs with the `seed` / `secret` options, spec-driven digests,
//! local file reads with php-src's open-failure warning, and the `mhash*` deprecation.
//!
//! Called from:
//! - The `hash*`, `md5_file`, `sha1_file` and `mhash*` leaves in
//!   `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - A context is opened from the same SPEC the compiled hash prelude builds
//!   (`elephc_crypto::elephc_crypto_init_spec`): the canonical algorithm name, then
//!   optionally a NUL byte and a tagged HMAC key, seed or XXH3 secret. Every spec is
//!   built here after the algorithm name was validated, so user bytes never reach the
//!   name part.
//! - Messages and their order mirror php-src's `ext/hash/hash.c`, like the compiled
//!   prelude in `elephc::hash_prelude`.
//! - Files are read from the local filesystem, like eval's `hash_file()`.
//! - A finalized context is one the stream table no longer holds; every function that
//!   takes a context reports it with PHP's `TypeError` (`eval_hash_live_context`).

use super::super::super::*;
use super::super::*;

/// First PHP profile that deprecates a non-int `seed` and a non-string `secret`.
const OPTION_TYPE_DEPRECATION: u32 = 80_400;

/// Longest XXH3 secret php-src keeps; the rest is discarded with a warning.
const XXH3_SECRET_MAX: usize = 256;

/// Resolves an algorithm name to PHP's canonical lowercase spelling, or throws the
/// `ValueError` `function` reports for an unknown name (or, when `cryptographic`, for a
/// checksum that cannot key an HMAC).
pub(in crate::interpreter) fn eval_hash_algo(
    function: &str,
    algo: &[u8],
    cryptographic: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<&'static str, EvalStatus> {
    let known = std::str::from_utf8(algo).ok().and_then(elephc_crypto::canonical);
    match known {
        Some(name) if !cryptographic || elephc_crypto::is_cryptographic(name) => Ok(name),
        _ => {
            let kind = if cryptographic { "cryptographic hashing" } else { "hashing" };
            eval_throw_builtin_value_error(
                &format!("{function}(): Argument #1 ($algo) must be a valid {kind} algorithm"),
                context,
                values,
            )
        }
    }
}

/// Builds the spec of an HMAC context keyed by `key`.
pub(in crate::interpreter) fn eval_hash_hmac_spec(name: &str, key: &[u8]) -> Vec<u8> {
    let mut spec = name.as_bytes().to_vec();
    spec.push(elephc_crypto::SPEC_SEPARATOR);
    spec.push(elephc_crypto::SPEC_HMAC_KEY);
    spec.extend_from_slice(key);
    spec
}

/// Refuses an `$options` argument that is not an array with PHP's `TypeError`.
///
/// PHP checks the type while parsing the arguments, before the algorithm is looked at
/// and whether or not the algorithm reads options, so the callers run this first.
/// `position` is the 1-based position of `$options` in the function's signature.
pub(in crate::interpreter) fn eval_hash_options_type(
    function: &str,
    position: usize,
    options: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(options) = options else {
        return Ok(());
    };
    if values.is_array_like(options)? {
        return Ok(());
    }
    let given = eval_given_type_name(options, context, values)?;
    eval_throw_type_error(
        &format!(
            "{function}(): Argument #{position} ($options) must be of type array, {given} given"
        ),
        context,
        values,
    )
}

/// Builds the spec of an unkeyed context, applying php-src's `seed` and `secret`
/// options. Only MurmurHash3 and xxHash read them; every other algorithm ignores them.
/// `options` is an array: `eval_hash_options_type` refused anything else.
pub(in crate::interpreter) fn eval_hash_spec(
    function: &str,
    name: &str,
    options: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    let mut spec = name.as_bytes().to_vec();
    let keyed = matches!(name, "xxh3" | "xxh128");
    let seeded = keyed || matches!(name, "murmur3a" | "murmur3c" | "murmur3f" | "xxh32" | "xxh64");
    let Some(options) = options.filter(|_| seeded) else {
        return Ok(spec);
    };
    let seed = eval_hash_option(options, "seed", values)?;
    let secret = if keyed { eval_hash_option(options, "secret", values)? } else { None };
    if seed.is_some() && secret.is_some() {
        return eval_throw_error(
            &format!("{name}: Only one of seed or secret is to be passed for initialization"),
            context,
            values,
        );
    }
    let deprecates = crate::eval_php_profile::eval_php_version_id() >= OPTION_TYPE_DEPRECATION;
    if let Some(seed) = seed {
        if values.type_tag(seed)? == EVAL_TAG_INT {
            spec.push(elephc_crypto::SPEC_SEPARATOR);
            spec.push(elephc_crypto::SPEC_SEED);
            spec.extend_from_slice(eval_int_value(seed, values)?.to_string().as_bytes());
        } else if deprecates {
            // php-src words it per family: XXH3 ignores the value, the others seed with 0.
            let why = if keyed { "it is ignored" } else { "it is the same as setting the seed to 0" };
            eval_hash_deprecated(
                &format!("{function}(): Passing a seed of a type other than int is deprecated because {why}"),
                context,
                values,
            )?;
        }
        return Ok(spec);
    }
    let Some(secret) = secret else {
        return Ok(spec);
    };
    if values.type_tag(secret)? != EVAL_TAG_STRING && deprecates {
        eval_hash_deprecated(
            &format!("{function}(): Passing a secret of a type other than string is deprecated because it implicitly converts to a string, potentially hiding bugs"),
            context,
            values,
        )?;
    }
    let text = values.cast_string(secret)?;
    let mut bytes = values.string_bytes(text)?;
    if bytes.len() < elephc_crypto::XXH3_SECRET_MIN {
        return eval_throw_error(
            &format!(
                "{name}: Secret length must be >= {} bytes, {} bytes passed",
                elephc_crypto::XXH3_SECRET_MIN,
                bytes.len()
            ),
            context,
            values,
        );
    }
    if bytes.len() > XXH3_SECRET_MAX {
        values.warning(&format!(
            "{function}(): {name}: Secret content exceeding {XXH3_SECRET_MAX} bytes discarded"
        ))?;
        bytes.truncate(XXH3_SECRET_MAX);
    }
    spec.push(elephc_crypto::SPEC_SEPARATOR);
    spec.push(elephc_crypto::SPEC_SECRET);
    spec.extend_from_slice(&bytes);
    Ok(spec)
}

/// Raises one `E_DEPRECATED` notice unless the surrounding evaluation silences them.
fn eval_hash_deprecated(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if !context.deprecations_silenced() {
        eval_dispatch_php_error(message, E_DEPRECATED, context, values)?;
    }
    Ok(())
}

/// Returns the value stored under a string key of an options array, when present.
fn eval_hash_option(
    options: RuntimeCellHandle,
    key: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let key = values.string(key)?;
    let exists = values.array_key_exists(key, options)?;
    if !values.truthy(exists)? {
        return Ok(None);
    }
    values.array_get(options, key).map(Some)
}

/// Digests `data` under a context spec and returns the raw digest bytes.
pub(in crate::interpreter) fn eval_hash_spec_digest(
    spec: &[u8],
    data: &[u8],
) -> Result<Vec<u8>, EvalStatus> {
    let mut output = [0_u8; 64];
    let len = unsafe {
        // The handle is created, fed, digested and freed inside this block.
        // `elephc_crypto_final` digests a clone and leaves the handle to its owner, so
        // the free is this function's to make.
        let handle = elephc_crypto::elephc_crypto_init_spec(spec.as_ptr(), spec.len());
        if handle.is_null() {
            return Err(EvalStatus::RuntimeFatal);
        }
        elephc_crypto::elephc_crypto_update(handle, data.as_ptr(), data.len());
        let len = elephc_crypto::elephc_crypto_final(handle, output.as_mut_ptr());
        elephc_crypto::elephc_crypto_free(handle);
        len
    };
    super::hash::eval_crypto_digest_bytes(len, &output)
}

/// Resolves `hash_context` to the id of a live context, or throws the `TypeError` PHP
/// raises when `function` is handed a context that `hash_final()` already consumed.
pub(in crate::interpreter) fn eval_hash_live_context(
    function: &str,
    hash_context: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let id = super::hash_init::eval_hash_context_resource_id(hash_context, values)?;
    if context.stream_resources().has_hash_context(id) {
        return Ok(id);
    }
    eval_throw_type_error(
        &format!("{function}(): Argument #1 ($context) must be a valid, non-finalized HashContext"),
        context,
        values,
    )
}

/// Returns whether `path` is a directory the process can open for reading.
///
/// PHP opens such a directory and fails its first read (EISDIR). One it cannot read does
/// not open at all, and reports "Permission denied" like any other failed open.
pub(in crate::interpreter) fn eval_hash_is_readable_directory(path: &std::path::Path) -> bool {
    path.is_dir() && std::fs::File::open(path).is_ok()
}

/// Turns PHP path bytes into the filesystem path they name, byte for byte on Unix, so a
/// name that is not valid UTF-8 opens that file and never a lossily renamed one.
pub(in crate::interpreter) fn eval_hash_os_path(bytes: &[u8]) -> std::path::PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        std::path::PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
    }
    #[cfg(not(unix))]
    {
        std::path::PathBuf::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Size of each read when a hashing function streams a file.
const EVAL_HASH_CHUNK: usize = 64 * 1024;

/// Reads `file` in bounded chunks, handing each to `sink`. Returns `false` when a read
/// fails (a directory, an I/O error); the bytes before the failure were already sunk.
pub(in crate::interpreter) fn eval_hash_pump(
    file: &mut std::fs::File,
    mut sink: impl FnMut(&[u8]),
) -> bool {
    use std::io::Read;
    let mut chunk = vec![0_u8; EVAL_HASH_CHUNK];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return true,
            Ok(read) => sink(&chunk[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
}

/// Digests the rest of `file` under a context spec, streaming it through the
/// incremental hash state. Returns the raw digest of the bytes read and whether the read
/// reached end of file (`false` after a read failure).
pub(in crate::interpreter) fn eval_hash_spec_digest_file(
    spec: &[u8],
    file: &mut std::fs::File,
) -> Result<(Vec<u8>, bool), EvalStatus> {
    let mut output = [0_u8; 64];
    let (len, complete) = unsafe {
        // Same ownership as `eval_hash_spec_digest`: created, fed, digested and freed here.
        let handle = elephc_crypto::elephc_crypto_init_spec(spec.as_ptr(), spec.len());
        if handle.is_null() {
            return Err(EvalStatus::RuntimeFatal);
        }
        let complete = eval_hash_pump(file, |chunk| {
            elephc_crypto::elephc_crypto_update(handle, chunk.as_ptr(), chunk.len());
        });
        let len = elephc_crypto::elephc_crypto_final(handle, output.as_mut_ptr());
        elephc_crypto::elephc_crypto_free(handle);
        (len, complete)
    };
    let digest = super::hash::eval_crypto_digest_bytes(len, &output)?;
    Ok((digest, complete))
}

/// Outcome of opening a file for a hashing function; the bytes are streamed from the
/// open handle by the caller, never loaded whole.
pub(in crate::interpreter) enum EvalHashFile {
    /// The open file, positioned at its start.
    Open(std::fs::File),
    /// The path did not open; the "Failed to open stream" warning was raised.
    OpenFailed,
    /// The path opened and its first read failed, which for a local path means a
    /// directory. The caller raises `eval_hash_read_failed` and picks the return value.
    ReadFailed,
}

/// Applies php-src's `CHECK_NULL_PATH` to a filename argument and returns its bytes, or
/// throws the `ValueError` reported against `argument`.
pub(in crate::interpreter) fn eval_hash_path(
    function: &str,
    argument: usize,
    filename: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    let raw = values.string_bytes(filename)?;
    if raw.contains(&0) {
        return eval_throw_builtin_value_error(
            &format!("{function}(): Argument #{argument} ($filename) must not contain any null bytes"),
            context,
            values,
        );
    }
    Ok(raw)
}

/// Returns the local path a filename names, or `None` for a `file://` URL with a remote
/// host, which PHP refuses.
///
/// php-src's `php_stream_locate_url_wrapper`: nothing or a slash after the scheme, or
/// the host `localhost` and a slash, is a local path (an empty one is the filesystem
/// root, the directory `fopen("file://")` opens). Any other filename is returned unchanged.
pub(in crate::interpreter) fn eval_hash_local_path(given: &[u8]) -> Option<&[u8]> {
    let rest = match given.get(..7) {
        Some(scheme) if scheme.eq_ignore_ascii_case(b"file://") => &given[7..],
        _ => return Some(given),
    };
    if rest.get(..10).is_some_and(|host| host.eq_ignore_ascii_case(b"localhost/")) {
        Some(&rest[9..])
    } else if rest.is_empty() {
        Some(b"/")
    } else if rest.starts_with(b"/") {
        Some(rest)
    } else {
        None
    }
}

/// Reads the local file named by `raw`, a path `eval_hash_path` accepted.
///
/// Throws php-src's `ValueError` for an empty path. A `file://` URL is resolved by
/// `eval_hash_local_path`; a remote host raises PHP's two warnings and does not open.
/// A path that does not open raises the "Failed to open stream" warning under
/// `function`, a directory without read permission included; a readable directory is
/// reported as `ReadFailed` without a diagnostic, because PHP opens it and the caller may
/// still have argument errors to raise before the read.
pub(in crate::interpreter) fn eval_hash_read_path(
    function: &str,
    raw: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalHashFile, EvalStatus> {
    if raw.is_empty() {
        return eval_throw_builtin_value_error("Path must not be empty", context, values);
    }
    let given = String::from_utf8_lossy(raw).into_owned();
    // PHP 8.6 dropped the path from the origin of stream-open warnings.
    let origin = if crate::eval_php_profile::eval_php_version_id() >= 80_600 {
        format!("{function}()")
    } else {
        format!("{function}({given})")
    };
    let Some(path) = eval_hash_local_path(raw) else {
        values.warning(&format!("{function}(): Remote host file access not supported, {given}"))?;
        values.warning(&format!(
            "{origin}: Failed to open stream: no suitable wrapper could be found"
        ))?;
        return Ok(EvalHashFile::OpenFailed);
    };
    // The exact bytes named are opened; `given` is only the lossy text of the warnings.
    let path = eval_hash_os_path(path);
    if eval_hash_is_readable_directory(&path) {
        return Ok(EvalHashFile::ReadFailed);
    }
    match std::fs::File::open(&path) {
        Ok(file) => Ok(EvalHashFile::Open(file)),
        Err(error) => {
            let text = error.to_string();
            let reason = text.split(" (os error ").next().unwrap_or(&text);
            values.warning(&format!("{origin}: Failed to open stream: {reason}"))?;
            Ok(EvalHashFile::OpenFailed)
        }
    }
}

/// Checks and reads a filename argument: `eval_hash_path`, then `eval_hash_read_path`.
pub(in crate::interpreter) fn eval_hash_read_file(
    function: &str,
    argument: usize,
    filename: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalHashFile, EvalStatus> {
    let raw = eval_hash_path(function, argument, filename, context, values)?;
    eval_hash_read_path(function, &raw, context, values)
}

/// Displays php-src's read notice for a call that is already going to throw.
///
/// The spec of `hash_file()` can throw after a directory was opened, and
/// `hash_update_file()` reads after refusing its `$stream_context`; php-src goes on to
/// the read with the exception pending, so the notice is shown before the error
/// surfaces. No user error handler is run here: PHP cannot call one with an exception
/// pending (it then shows nothing, a difference this accepts), and running PHP code in
/// that state is not safe.
pub(in crate::interpreter) fn eval_hash_read_failed_while_throwing(
    function: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let message = format!("{function}(): Read of 8192 bytes failed with errno=21 Is a directory");
    eval_display_php_error(&message, E_NOTICE, context, values)
}

/// Raises php-src's notice for a file that opened and could not be read.
pub(in crate::interpreter) fn eval_hash_read_failed(
    function: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let message = format!("{function}(): Read of 8192 bytes failed with errno=21 Is a directory");
    eval_dispatch_php_error(&message, E_NOTICE, context, values)?;
    Ok(())
}

/// Raises the deprecation every `mhash*()` call reports since PHP 8.1. PHP 8.4 added
/// the `since 8.1` suffix with the `#[\Deprecated]` attribute.
pub(in crate::interpreter) fn eval_mhash_deprecation(
    function: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let version = crate::eval_php_profile::eval_php_version_id();
    if version < 80_100 {
        return Ok(());
    }
    let message = if version >= 80_400 {
        format!("Function {function}() is deprecated since 8.1")
    } else {
        format!("Function {function}() is deprecated")
    };
    eval_hash_deprecated(&message, context, values)
}

/// Evaluates the arguments of an `ext/hash` call and dispatches it by name.
pub(in crate::interpreter) fn eval_builtin_hash_extended(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(arg, context, scope, values)?);
    }
    eval_hash_extended_values_result(name, &evaluated_args, context, values)
}

/// Dispatches an `ext/hash` call over already evaluated arguments.
pub(in crate::interpreter) fn eval_hash_extended_values_result(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match name {
        "hash_hkdf" => eval_hash_hkdf_result(evaluated_args, context, values),
        "hash_hmac_algos" => eval_hash_hmac_algos_result(evaluated_args, values),
        "hash_hmac_file" => eval_hash_hmac_file_result(evaluated_args, context, values),
        "hash_pbkdf2" => eval_hash_pbkdf2_result(evaluated_args, context, values),
        "hash_update_file" => eval_hash_update_file_result(evaluated_args, context, values),
        "hash_update_stream" => eval_hash_update_stream_result(evaluated_args, context, values),
        "md5_file" => eval_md5_file_result(evaluated_args, context, values),
        "mhash" => eval_mhash_result(evaluated_args, context, values),
        "mhash_count" => eval_mhash_count_result(evaluated_args, context, values),
        "mhash_get_block_size" => eval_mhash_get_block_size_result(evaluated_args, context, values),
        "mhash_get_hash_name" => eval_mhash_get_hash_name_result(evaluated_args, context, values),
        "mhash_keygen_s2k" => eval_mhash_keygen_s2k_result(evaluated_args, context, values),
        "sha1_file" => eval_sha1_file_result(evaluated_args, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

#[cfg(all(test, unix))]
mod path_tests {
    use super::{eval_hash_local_path, eval_hash_os_path};
    use std::os::unix::ffi::OsStrExt;

    /// The path helpers keep non-UTF-8 bytes (the old code lossily replaced them with
    /// `U+FFFD`, naming a different file) and resolve `file://` forms on raw bytes.
    #[test]
    fn path_bytes_are_preserved_exactly() {
        let raw = b"/tmp/name\xff.txt";
        assert_eq!(eval_hash_os_path(raw).as_os_str().as_bytes(), raw);
        assert_ne!(
            eval_hash_os_path(raw).as_os_str().as_bytes(),
            "/tmp/name\u{FFFD}.txt".as_bytes()
        );
        assert_eq!(eval_hash_local_path(b"file:///tmp/a\xfe"), Some(&b"/tmp/a\xfe"[..]));
        assert_eq!(eval_hash_local_path(b"FILE://localhost/tmp/x"), Some(&b"/tmp/x"[..]));
        assert_eq!(eval_hash_local_path(b"file://"), Some(&b"/"[..]));
        assert_eq!(eval_hash_local_path(b"file://remote/x"), None);
        assert_eq!(eval_hash_local_path(b"plain\xff"), Some(&b"plain\xff"[..]));
    }
}
