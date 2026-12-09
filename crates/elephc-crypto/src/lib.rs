//! Purpose:
//! Pure-Rust hashing/HMAC and symmetric-cipher bridge staticlib for elephc.
//! Exposes C ABIs of raw-digest and AES cipher functions keyed by algorithm
//! name, consumed by compiled PHP binaries via function-pointer slots.
//! Also exposes an incremental streaming ABI: `init`/`init_spec`/`init_hmac`/`update`/`final`/`clone`/`free`,
//! and the key-derivation and mhash entry points of `prelude_abi`.
//!
//! Called from:
//! - Compiled PHP program assembly through the `_elephc_crypto_*_fn` slots.
//! - `cargo test -p elephc-crypto` (the rlib) for in-isolation validation.
//!
//! Key details:
//! - All ABI functions are `#[no_mangle] pub extern "C"`; raw digests are written
//!   into a caller-provided 64-byte buffer, while cipher calls use sized buffers
//!   and stable negative status codes.
//! - `ctx` handles are thin pointers to a boxed `HashCtx`. The boxed `Mixed`
//!   resource cell owns the handle for its whole lifetime: `free` is the sole
//!   destructor (driven by compiler scope-cleanup), while `final` finalizes a
//!   *clone* and leaves the original handle live. This keeps a context that is
//!   finalized and then dropped at scope exit a single, safe free.
//! - `final` also RECORDS the finalization on the handle, and
//!   `elephc_crypto_is_finalized` reports it. PHP 8 rejects `hash_update()`,
//!   `hash_final()` and `hash_copy()` on an already-finalized context with a
//!   `TypeError`; the compiled runtime asks this flag and raises that TypeError
//!   before it ever reaches `update`/`final`/`clone`. The flag is deliberately
//!   only a REPORT here, not an enforcement: this ABI keeps returning the same
//!   digest it always did so the policy lives in exactly one place (the runtime
//!   guard) instead of being split across two layers with different failure
//!   modes.
//! - `init_spec` opens the contexts a plain algorithm name cannot describe (HMAC, a
//!   seed, an xxh3 secret) from a private spec string that only the compiled hash
//!   prelude builds, after it has validated the algorithm and the options itself.

mod algos;
mod cipher;
mod hmac;
mod incremental;
pub mod kdf;
mod legacy;
pub mod mhash;
mod murmur;
mod prelude_abi;
mod xxh3_secret;
pub mod password;
pub mod sodium;
// The crate's own test binary links no compiled runtime, so the memory-limit host symbols
// the key derivations charge through resolve to the contract crate's fake host.
#[cfg(test)]
elephc_memory_contract::test_host!();
#[cfg(test)]
mod incremental_tests;
#[cfg(test)]
mod incremental_vectors;

pub use algos::{
    canonical, digest_size, is_cryptographic, make_with, HashOptions, HashState, ALGOS,
    XXH3_SECRET_MIN,
};
pub use prelude_abi::{
    elephc_crypto_algo_kind, elephc_crypto_algo_name, elephc_crypto_algo_size,
    elephc_crypto_hkdf, elephc_crypto_mhash_algo, elephc_crypto_mhash_count,
    elephc_crypto_mhash_name, elephc_crypto_mhash_s2k, elephc_crypto_open_error,
    elephc_crypto_operand, elephc_crypto_out_ptr, elephc_crypto_pbkdf2, PRELUDE_ERR_INVALID,
};
pub use cipher::{
    elephc_crypto_cipher_iv_length, elephc_crypto_cipher_methods, elephc_crypto_decrypt,
    elephc_crypto_encrypt, CIPHER_ERR_BAD_IV, CIPHER_ERR_BAD_KEY,
    CIPHER_ERR_BAD_PLAINTEXT_LENGTH, CIPHER_ERR_BAD_TAG_LENGTH, CIPHER_ERR_DECRYPT_FAILED,
    CIPHER_ERR_INVALID_ARGUMENT, CIPHER_ERR_OUTPUT_TOO_SMALL, CIPHER_ERR_UNKNOWN, CIPHER_METHODS,
    CIPHER_OK,
};
use algos::make;
use std::os::raw::c_void;

/// Builds a byte slice from a possibly-null/zero-length C pointer pair.
unsafe fn slice<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len)
    }
}

/// Reads a UTF-8 algorithm name from a C pointer pair (lossy on invalid UTF-8,
/// which simply fails to match any known algorithm), lowercased: php looks every
/// hash algorithm up case-insensitively, so `hash('SHA256', ...)` is `sha256`.
unsafe fn name_str<'a>(ptr: *const u8, len: usize) -> std::borrow::Cow<'a, str> {
    std::borrow::Cow::Owned(String::from_utf8_lossy(slice(ptr, len)).to_ascii_lowercase())
}

/// Returns the digest size of a cryptographic hash algorithm usable for HMAC, or
/// None for an unknown algorithm or a non-crypto checksum. The name is matched
/// case-insensitively, as php does.
pub fn hmac_digest_size(algo: &str) -> Option<usize> {
    hmac::hmac(&algo.to_ascii_lowercase(), b"", b"").map(|digest| digest.len())
}

/// PBKDF2 (RFC 8018) over HMAC, as php's `hash_pbkdf2()` derives it: `length`
/// raw bytes of key, or the digest size when `length` is 0. Returns None for an
/// unknown algorithm or a non-crypto checksum; `iterations` must be positive.
pub fn pbkdf2(
    algo: &str,
    password: &[u8],
    salt: &[u8],
    iterations: u64,
    length: usize,
) -> Option<Vec<u8>> {
    let algo = algo.to_ascii_lowercase();
    let digest_size = hmac_digest_size(&algo)?;
    let length = if length == 0 { digest_size } else { length };
    let blocks = length.div_ceil(digest_size);
    let mut derived = Vec::with_capacity(blocks * digest_size);
    for block in 1..=blocks {
        let mut first = salt.to_vec();
        first.extend_from_slice(&(block as u32).to_be_bytes());
        let mut round = hmac::hmac(&algo, password, &first)?;
        let mut sum = round.clone();
        for _ in 1..iterations {
            round = hmac::hmac(&algo, password, &round)?;
            for (acc, byte) in sum.iter_mut().zip(&round) {
                *acc ^= byte;
            }
        }
        derived.extend_from_slice(&sum);
    }
    derived.truncate(length);
    Some(derived)
}

/// Computes a one-shot raw HMAC of `data` keyed by `key` under `name`, writing
/// the digest to `out` (64-byte buffer). Returns the digest length, or -1 for an
/// unknown algorithm or a non-crypto checksum (which PHP rejects for HMAC).
///
/// # Safety
/// All pointers must be valid for their stated lengths; `out` must hold 64 bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_hmac(
    name_ptr: *const u8,
    name_len: usize,
    key_ptr: *const u8,
    key_len: usize,
    data_ptr: *const u8,
    data_len: usize,
    out_ptr: *mut u8,
) -> isize {
    let name = name_str(name_ptr, name_len);
    let digest = match hmac::hmac(&name, slice(key_ptr, key_len), slice(data_ptr, data_len)) {
        Some(d) => d,
        None => return -1,
    };
    std::ptr::copy_nonoverlapping(digest.as_ptr(), out_ptr, digest.len());
    digest.len() as isize
}

/// Computes a one-shot raw digest of `data` under `name`, writing the bytes to
/// `out` (caller guarantees a 64-byte buffer). Returns the digest length, or -1
/// for an unknown algorithm.
///
/// # Safety
/// All pointers must be valid for their stated lengths; `out` must hold 64 bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_hash(
    name_ptr: *const u8,
    name_len: usize,
    data_ptr: *const u8,
    data_len: usize,
    out_ptr: *mut u8,
) -> isize {
    let name = name_str(name_ptr, name_len);
    let mut st = match make(&name) {
        Some(s) => s,
        None => return -1,
    };
    st.update(slice(data_ptr, data_len));
    let digest = st.finalize_box();
    std::ptr::copy_nonoverlapping(digest.as_ptr(), out_ptr, digest.len());
    digest.len() as isize
}

/// Heap context behind a `HashContext` handle: either a plain running digest or
/// an HMAC-streaming state (the inner digest already primed with K'⊕ipad).
enum HashCtx {
    Plain(Box<dyn HashState>),
    /// `opad_material` stores K'⊕0x5c (the outer-padding material), not the raw key.
    Hmac { algo: String, opad_material: Vec<u8>, inner: Box<dyn HashState> },
}

impl HashCtx {
    /// Feeds more input into the running context.
    fn update(&mut self, data: &[u8]) {
        match self {
            HashCtx::Plain(s) => s.update(data),
            HashCtx::Hmac { inner, .. } => inner.update(data),
        }
    }

    /// Finalizes the context into its raw digest, consuming it.
    fn finalize(self) -> Vec<u8> {
        match self {
            HashCtx::Plain(s) => s.finalize_box(),
            HashCtx::Hmac { algo, opad_material, inner } => {
                let inner_digest = inner.finalize_box();
                // constructively unreachable: make() is a static table and this algo was accepted
                // just above; note a panic here would abort across the extern "C" boundary.
                let mut outer = make(&algo).expect("hmac algo was validated at init");
                outer.update(&opad_material);
                outer.update(&inner_digest);
                outer.finalize_box()
            }
        }
    }

    /// Deep-clones the running context (backs hash_copy / `clone $ctx`).
    fn clone_box(&self) -> HashCtx {
        match self {
            HashCtx::Plain(s) => HashCtx::Plain(s.box_clone()),
            HashCtx::Hmac { algo, opad_material, inner } => HashCtx::Hmac {
                algo: algo.clone(),
                opad_material: opad_material.clone(),
                inner: inner.box_clone(),
            },
        }
    }
}

/// What a `HashContext` handle actually points at: the running digest state plus
/// the PHP-visible "has this context already been finalized?" bit.
///
/// The bit exists because PHP 8 makes finalization a one-way door — after
/// `hash_final()` the context is dead to `hash_update()`, `hash_final()` and
/// `hash_copy()` alike — while this ABI deliberately keeps the handle ALIVE so
/// scope cleanup can free it exactly once. Recording the transition is what lets
/// the runtime tell "live context" from "spent context" without reintroducing the
/// use-after-free that freeing inside `final` would cause.
struct Ctx {
    /// The running digest (plain or HMAC-streaming) behind this handle.
    state: HashCtx,
    /// Set once `elephc_crypto_final` has produced this context's digest.
    finalized: bool,
}

/// Creates a plain hashing context for `name`. Returns a `HashContext` handle,
/// or null for an unknown algorithm.
///
/// # Safety
/// `name_ptr` must be valid for `name_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_init(name_ptr: *const u8, name_len: usize) -> *mut c_void {
    let name = name_str(name_ptr, name_len);
    into_handle(make(&name).map(HashCtx::Plain))
}

/// Builds the HMAC-streaming state for `name` keyed by `key`: the inner digest primed
/// with K' ^ ipad plus the outer-padding material. Returns None for an unknown
/// algorithm or a non-crypto checksum (block_key rejects block_size == 0, matching
/// PHP's ValueError).
fn hmac_ctx(name: &str, key: &[u8]) -> Option<HashCtx> {
    let k = hmac::block_key(name, key)?;
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad_material: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    let mut inner = make(name)?;
    inner.update(&ipad);
    Some(HashCtx::Hmac { algo: name.to_owned(), opad_material, inner })
}

/// Boxes a context state as a fresh, not-yet-finalized `HashContext` handle; a state
/// that could not be built becomes the null handle.
fn into_handle(state: Option<HashCtx>) -> *mut c_void {
    match state {
        Some(state) => Box::into_raw(Box::new(Ctx { state, finalized: false })) as *mut c_void,
        None => std::ptr::null_mut(),
    }
}

/// Creates an HMAC-streaming context (PHP `hash_init($algo, HASH_HMAC, $key)`).
/// Returns a handle, or null for an unknown algorithm or a non-crypto checksum.
///
/// # Safety
/// `name_ptr`/`key_ptr` must be valid for their stated lengths.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_init_hmac(
    name_ptr: *const u8,
    name_len: usize,
    key_ptr: *const u8,
    key_len: usize,
) -> *mut c_void {
    let name = name_str(name_ptr, name_len);
    into_handle(hmac_ctx(&name, slice(key_ptr, key_len)))
}

/// Separates the algorithm name from the option of a context spec.
pub const SPEC_SEPARATOR: u8 = 0;

/// Spec option tag: the payload is the raw HMAC key.
pub const SPEC_HMAC_KEY: u8 = b'K';

/// Spec option tag: the payload is the seed as a signed decimal integer.
pub const SPEC_SEED: u8 = b'S';

/// Spec option tag: the payload is the raw xxh3/xxh128 secret.
pub const SPEC_SECRET: u8 = b'X';

/// Parses a context spec into its running state.
///
/// A spec is an algorithm name, optionally followed by `SPEC_SEPARATOR`, one option
/// tag and that option's payload:
///
/// - `sha256`: a plain context, exactly what `elephc_crypto_init` opens;
/// - `sha256\0K<key>`: an HMAC context keyed by the raw bytes after the tag;
/// - `xxh64\0S<decimal>`: a context seeded with PHP's `seed` option;
/// - `xxh3\0X<secret>`: a context keyed with PHP's `secret` option.
///
/// Algorithm names never contain a NUL byte, so the first one always ends the name.
/// Returns None for an unknown algorithm, an unknown tag, a malformed seed, or an
/// option the algorithm refuses (HMAC over a checksum, a too-short secret).
fn spec_ctx(spec: &[u8]) -> Option<HashCtx> {
    let (name, option) = match spec.iter().position(|byte| *byte == SPEC_SEPARATOR) {
        Some(end) => (&spec[..end], Some(&spec[end + 1..])),
        None => (spec, None),
    };
    let name = std::str::from_utf8(name).ok()?;
    let Some(option) = option else {
        return make(name).map(HashCtx::Plain);
    };
    let (tag, payload) = option.split_first()?;
    match *tag {
        SPEC_HMAC_KEY => hmac_ctx(name, payload),
        SPEC_SEED => {
            let seed: i64 = std::str::from_utf8(payload).ok()?.parse().ok()?;
            let options = HashOptions { seed: Some(seed as u64), secret: None };
            make_with(name, &options).map(HashCtx::Plain)
        }
        SPEC_SECRET => {
            let options = HashOptions { seed: None, secret: Some(payload.to_vec()) };
            make_with(name, &options).map(HashCtx::Plain)
        }
        _ => None,
    }
}

/// Creates a context from a context spec (see `spec_ctx` for the format). This is the
/// entry the compiled hash prelude reaches through the `_elephc_crypto_init_fn` slot, so
/// one runtime helper opens plain, HMAC, seeded and secret-keyed contexts alike.
/// Returns a handle, or null when the spec does not describe a context.
///
/// # Safety
/// `spec_ptr` must be valid for `spec_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_init_spec(
    spec_ptr: *const u8,
    spec_len: usize,
) -> *mut c_void {
    into_handle(spec_ctx(slice(spec_ptr, spec_len)))
}

/// Feeds `data` into the context.
///
/// # Safety
/// `ctx` must be a live handle from init/init_hmac/clone; `data_ptr` valid for `data_len`.
/// The caller must hold exclusive access to `*ctx` for the duration of the call — no other
/// live reference (shared or mutable) to the same handle may exist.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_update(
    ctx: *mut c_void,
    data_ptr: *const u8,
    data_len: usize,
) {
    if ctx.is_null() {
        return;
    }
    let ctx = &mut *(ctx as *mut Ctx);
    ctx.state.update(slice(data_ptr, data_len));
}

/// Finalizes a *clone* of the context into `out`, leaving the original handle
/// live and owned by its boxed `Mixed` resource cell. Returns the digest length,
/// or -1 for a null handle.
///
/// The handle is intentionally NOT freed here: ownership stays with the boxed
/// resource cell, whose scope-cleanup destructor calls `elephc_crypto_free`
/// exactly once when the box is released. Finalizing a clone keeps the handle
/// valid afterwards, so a redundant `hash_final()`/`hash_update()` on the same
/// handle (which PHP rejects) stays memory-safe instead of being a use-after-free
/// or a double-free against scope cleanup.
///
/// Finalizing also flips the handle's `finalized` bit, which is what
/// `elephc_crypto_is_finalized` reports and what the compiled runtime turns into
/// PHP 8's `TypeError` on the next `hash_update`/`hash_final`/`hash_copy`.
///
/// # Safety
/// `ctx` must be a live handle; `out` must hold 64 bytes.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_final(ctx: *mut c_void, out_ptr: *mut u8) -> isize {
    if ctx.is_null() {
        return -1;
    }
    let ctx = &mut *(ctx as *mut Ctx);
    let digest = ctx.state.clone_box().finalize();
    ctx.finalized = true;
    std::ptr::copy_nonoverlapping(digest.as_ptr(), out_ptr, digest.len());
    digest.len() as isize
}

/// Reports whether `ctx` has already produced its digest through
/// `elephc_crypto_final`. Returns 1 for a finalized context AND for a null
/// handle, 0 for a context that is still accepting input.
///
/// Null maps to 1 on purpose: the single caller is the runtime guard for PHP's
/// "must be a valid, non-finalized HashContext" `TypeError`, and a null handle is
/// exactly the "not valid" half of that message. Folding both into one answer
/// keeps the guard a single branch and makes the failure mode fail-closed.
///
/// # Safety
/// `ctx` must be null or a live handle from init/init_hmac/clone.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_is_finalized(ctx: *mut c_void) -> i32 {
    if ctx.is_null() {
        return 1;
    }
    i32::from((*(ctx as *mut Ctx)).finalized)
}

/// Deep-clones a context, returning a new independent handle (null if input null).
///
/// # Safety
/// `ctx` must be a live handle.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_clone(ctx: *mut c_void) -> *mut c_void {
    if ctx.is_null() {
        return std::ptr::null_mut();
    }
    let ctx = &*(ctx as *mut Ctx);
    Box::into_raw(Box::new(Ctx { state: ctx.state.clone_box(), finalized: ctx.finalized }))
        as *mut c_void
}

/// Frees a context (scope-exit / error cleanup) without finalizing.
///
/// This is the single owner that frees a `HashContext`: the compiler's Resource
/// scope-cleanup boxes the handle as a `Mixed` resource cell (tag 9, kind 2) and
/// releases it here through `__rt_mixed_free_deep` → `__rt_hash_ctx_free` when the
/// owning variable leaves scope. Because `elephc_crypto_final` no longer frees,
/// finalizing a context and then dropping it at scope exit is a single free with
/// no double-free.
///
/// # Safety
/// `ctx` must be a live handle and must not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn elephc_crypto_free(ctx: *mut c_void) {
    if ctx.is_null() {
        return;
    }
    drop(Box::from_raw(ctx as *mut Ctx));
}
