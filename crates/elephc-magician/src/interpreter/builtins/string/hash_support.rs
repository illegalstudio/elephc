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

/// Builds the spec of an unkeyed context, applying php-src's `seed` and `secret`
/// options. Only MurmurHash3 and xxHash read them; every other algorithm ignores them.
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
    if !values.is_array_like(options)? {
        return Ok(spec);
    }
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
            eval_hash_deprecated(
                &format!("{function}(): Passing a seed of a type other than int is deprecated because it is the same as setting the seed to 0"),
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
        // The handle is created, fed and consumed inside this block; `final` frees it.
        let handle = elephc_crypto::elephc_crypto_init_spec(spec.as_ptr(), spec.len());
        if handle.is_null() {
            return Err(EvalStatus::RuntimeFatal);
        }
        elephc_crypto::elephc_crypto_update(handle, data.as_ptr(), data.len());
        elephc_crypto::elephc_crypto_final(handle, output.as_mut_ptr())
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

/// Reads the local file named by `filename` for a hashing function.
///
/// Throws php-src's `ValueError` for a NUL byte (reported against `argument`) and for
/// an empty path. A file that does not open raises the "Failed to open stream" warning
/// under `function` and yields `None`, which the caller turns into `false`.
pub(in crate::interpreter) fn eval_hash_read_file(
    function: &str,
    argument: usize,
    filename: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Vec<u8>>, EvalStatus> {
    let raw = values.string_bytes(filename)?;
    if raw.contains(&0) {
        return eval_throw_builtin_value_error(
            &format!("{function}(): Argument #{argument} ($filename) must not contain any null bytes"),
            context,
            values,
        );
    }
    if raw.is_empty() {
        return eval_throw_builtin_value_error("Path must not be empty", context, values);
    }
    let path = String::from_utf8_lossy(&raw).into_owned();
    match std::fs::read(&path) {
        Ok(data) => Ok(Some(data)),
        Err(error) => {
            let text = error.to_string();
            let reason = text.split(" (os error ").next().unwrap_or(&text);
            // PHP 8.6 dropped the path from the origin of stream-open warnings.
            let origin = if crate::eval_php_profile::eval_php_version_id() >= 80_600 {
                format!("{function}()")
            } else {
                format!("{function}({path})")
            };
            values.warning(&format!("{origin}: Failed to open stream: {reason}"))?;
            Ok(None)
        }
    }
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
