//! Purpose:
//! The PHP form of the hash prelude: the `HashContext` class, the incremental
//! `hash_*` functions, the key-derivation and file-digest functions, and the deprecated
//! `mhash*` family, kept as the parse-parity oracle for the built declarations in
//! `crate::hash_prelude::build` and as the readable reference for the PHP surface.
//!
//! Called from:
//! - `crate::hash_prelude::oracle_tests` and the transcription driver
//!   (`synthetic_class::transcribe::tests::dump_prelude_on_request`).
//!
//! Key details:
//! - NOT compiled into the prelude: `build` carries the same declarations as AST. When
//!   this text changes, re-transcribe and update the builders, or the oracle fails.
//! - This file is PHP source under `cfg(test)`, not Rust builder code; the compiler
//!   itself never tokenizes it.
//! - Every public function mirrors its `PHP_FUNCTION` in php-src's `ext/hash/hash.c`
//!   (`md5_file` and `sha1_file` mirror `ext/standard`): the order of argument checks,
//!   warnings and return values is php-src's.
//! - A context is opened from a SPEC STRING: the canonical algorithm name, optionally
//!   followed by a NUL byte and one tagged option (`K` + HMAC key, `S` + decimal seed,
//!   `X` + XXH3 secret). `elephc_crypto_init_spec` parses it, so the one runtime helper
//!   behind `__elephc_hash_ctx_init` opens every kind of context. A spec is built only
//!   after `__elephc_hash_algo` accepted the name, so user bytes never reach the name
//!   part.
//! - Byte strings cross to the bridge as a pointer and a length. Inputs that may contain
//!   NUL bytes and do not fit a call's register arguments are staged with
//!   `elephc_crypto_operand`; a result is read back with `__elephc_hash_out`.
//! - Files are read through PHP streams (`fopen` / `fread`), so stream wrappers and
//!   filters apply exactly as they do to `hash_file()`. A directory, which PHP opens and
//!   then fails to read, is reported with php-src's read notice: `md5_file()` still
//!   returns the digest of the nothing it read, the other functions return `false`.
//! - Every wrapper binds `$context->__elephc_ctx` to a local before passing it on; see
//!   `crate::hash_prelude` for the codegen leak that rule avoids.

/// The complete hash prelude as PHP source.
pub(super) const SRC: &str = r##"<?php

// -- elephc_crypto bridge --
extern "elephc_crypto" {
    function elephc_crypto_operand(int $index, string $bytes, int $length): void;
    function elephc_crypto_out_ptr(): ptr;
    function elephc_crypto_algo_kind(string $algo, int $algo_len): int;
    function elephc_crypto_algo_name(int $index): int;
    function elephc_crypto_algo_size(string $algo, int $algo_len): int;
    function elephc_crypto_pbkdf2(string $algo, int $algo_len, int $iterations, int $length, int $binary): int;
    function elephc_crypto_hkdf(string $algo, int $algo_len, int $length): int;
    function elephc_crypto_mhash_count(): int;
    function elephc_crypto_mhash_algo(int $id): int;
    function elephc_crypto_mhash_name(int $id): int;
    function elephc_crypto_mhash_s2k(int $id, int $length): int;
    function elephc_crypto_open_error(string $path, int $path_len): int;
}

final class HashContext
{
    public string $algo = "";
    public mixed $__elephc_ctx = null;
    public bool $__elephc_finalized = false;

    private function __construct()
    {
    }

    public static function __elephc_wrap(string $algo, mixed $raw): HashContext
    {
        $ctx = new self();
        $ctx->algo = $algo;
        $ctx->__elephc_ctx = $raw;
        return $ctx;
    }

    public function __clone()
    {
        if ($this->__elephc_finalized) {
            throw new \ValueError("Cannot clone a finalized HashContext");
        }
        $_raw = $this->__elephc_ctx;
        $this->__elephc_ctx = __elephc_hash_ctx_copy($_raw);
    }

    public function __debugInfo(): array
    {
        return ["algo" => $this->algo];
    }

    public function __serialize(): array
    {
        throw new \Exception("Serialization of 'HashContext' is not supported: the native hashing state cannot be captured");
    }
}

/**
 * Reads the bridge's result buffer.
 */
function __elephc_hash_out(int $length): string
{
    if ($length <= 0) {
        return "";
    }
    return __elephc_ptr_read_string(elephc_crypto_out_ptr(), $length);
}

/**
 * php-src's zend_zval_value_name for a rejected argument. Spelled out with the is_*()
 * predicates instead of get_debug_type(), which a later prelude provides: this one
 * must not depend on what is injected after it.
 */
function __elephc_hash_type_name(mixed $value): string
{
    if (is_null($value)) {
        return "null";
    }
    if (is_bool($value)) {
        if (PHP_VERSION_ID >= 80300) {
            return $value ? "true" : "false";
        }
        return "bool";
    }
    if (is_object($value)) {
        return get_class($value);
    }
    if (is_int($value)) {
        return "int";
    }
    if (is_float($value)) {
        return "float";
    }
    if (is_string($value)) {
        return "string";
    }
    if (is_array($value)) {
        return "array";
    }
    return "resource";
}

/**
 * Resolves an algorithm name to PHP's canonical lowercase spelling. Unknown names
 * are refused, and so are the checksums when the caller needs HMAC.
 */
function __elephc_hash_algo(string $function, string $algo, bool $cryptographic): string
{
    $_kind = elephc_crypto_algo_kind($algo, strlen($algo));
    if ($_kind < 0 || ($cryptographic && $_kind === 0)) {
        $_what = $cryptographic ? "cryptographic hashing algorithm" : "hashing algorithm";
        throw new ValueError($function . '(): Argument #1 ($algo) must be a valid ' . $_what);
    }
    return strtolower($algo);
}

/**
 * Builds the spec of an unkeyed context, applying php-src's `seed` and `secret`
 * options. Only MurmurHash3 and xxHash read them; every other algorithm ignores them.
 * $options is always an array; it is declared mixed because the checker does not
 * narrow a mixed value to an array parameter, and hash() may hand over such a value.
 */
function __elephc_hash_spec(string $function, string $name, mixed $options): string
{
    $_keyed = $name === "xxh3" || $name === "xxh128";
    $_seeded = $_keyed || $name === "murmur3a" || $name === "murmur3c" || $name === "murmur3f" || $name === "xxh32" || $name === "xxh64";
    if (!$_seeded) {
        return $name;
    }
    $_has_seed = array_key_exists("seed", $options);
    $_has_secret = $_keyed && array_key_exists("secret", $options);
    if ($_has_seed && $_has_secret) {
        throw new Error($name . ": Only one of seed or secret is to be passed for initialization");
    }
    if ($_has_seed) {
        $_seed = $options["seed"];
        if (is_int($_seed)) {
            return $name . "\0S" . $_seed;
        }
        if (PHP_VERSION_ID >= 80400) {
            $_why = $_keyed ? "it is ignored" : "it is the same as setting the seed to 0";
            __elephc_builtin_deprecated($function . "(): Passing a seed of a type other than int is deprecated because " . $_why);
        }
        return $name;
    }
    if ($_has_secret) {
        $_secret = $options["secret"];
        if (!is_string($_secret)) {
            if (PHP_VERSION_ID >= 80400) {
                __elephc_builtin_deprecated($function . "(): Passing a secret of a type other than string is deprecated because it implicitly converts to a string, potentially hiding bugs");
            }
            $_secret = (string) $_secret;
        }
        $_length = strlen($_secret);
        if ($_length < 136) {
            throw new Error($name . ": Secret length must be >= 136 bytes, " . $_length . " bytes passed");
        }
        if ($_length > 256) {
            __elephc_builtin_warning($function . "(): " . $name . ": Secret content exceeding 256 bytes discarded");
            $_secret = substr($_secret, 0, 256);
        }
        return $name . "\0X" . $_secret;
    }
    return $name;
}

/**
 * php-src's CHECK_NULL_PATH for a filename argument.
 */
function __elephc_hash_path(string $function, int $argument, string $filename): void
{
    if (strpos($filename, "\0") !== false) {
        throw new ValueError($function . "(): Argument #" . $argument . ' ($filename) must not contain any null bytes');
    }
}

/**
 * Opens $filename for reading through PHP streams. Returns the stream, false when it
 * does not open (after php-src's warning under the calling function's name), or true
 * for a directory.
 *
 * PHP opens a directory the process may read, and only its first read fails (EISDIR),
 * which the callers report with __elephc_hash_read_failed. fopen() here refuses a
 * directory, so a readable one is recognized before the open and handed back as
 * "opened, unreadable". A directory without read permission does not open in PHP
 * either: it takes the ordinary failure path and reports "Permission denied".
 *
 * A "file://" URL follows php-src's php_stream_locate_url_wrapper: nothing or a slash
 * after the scheme, or the host "localhost" and a slash, names a local path, which is
 * opened, and whose failure is explained, by that path (nothing after the scheme is the
 * filesystem root, as fopen("file://") is); any other host is refused with PHP's two
 * warnings. Only a local path is probed: a wrapper URL sees nothing but its
 * open.
 */
function __elephc_hash_open(string $function, string $filename, mixed $context): mixed
{
    if ($filename === "") {
        throw new ValueError("Path must not be empty");
    }
    $_origin = $function . "(" . $filename . ")";
    if (PHP_VERSION_ID >= 80600) {
        $_origin = $function . "()";
    }
    $_path = $filename;
    if (stripos($filename, "file://") === 0) {
        $_path = substr($filename, 7);
        if (stripos($_path, "localhost/") === 0) {
            $_path = substr($_path, 9);
        } elseif ($_path === "") {
            $_path = "/";
        } elseif (substr($_path, 0, 1) !== "/") {
            __elephc_builtin_warning($function . "(): Remote host file access not supported, " . $filename);
            __elephc_builtin_warning($_origin . ": Failed to open stream: no suitable wrapper could be found");
            return false;
        }
    }
    $_local = strpos($_path, "://") === false;
    if ($_local && is_dir($_path) && is_readable($_path)) {
        return true;
    }
    // fopen()'s own warning is an implementation detail: PHP raises one warning, under
    // the caller's name. `@` hides its display and still runs a user error handler, so
    // for a local path, where no user code can run, the handler is set aside as well.
    // A URL keeps it: a userspace wrapper's stream_open() may raise errors of its own.
    if ($_local) {
        set_error_handler(null);
    }
    if ($context === null) {
        $_stream = @fopen($_path, "rb");
    } else {
        $_stream = @fopen($_path, "rb", false, $context);
    }
    if ($_local) {
        restore_error_handler();
    }
    if (is_resource($_stream)) {
        return $_stream;
    }
    $_reason = "operation failed";
    if ($_local) {
        $_length = elephc_crypto_open_error($_path, strlen($_path));
        if ($_length >= 0) {
            $_reason = __elephc_hash_out($_length);
        }
    }
    __elephc_builtin_warning($_origin . ": Failed to open stream: " . $_reason);
    return false;
}

/**
 * php-src's notice for a stream that opened and whose read failed, which for a local
 * path means a directory. The caller decides what the function returns.
 */
function __elephc_hash_read_failed(string $function): void
{
    __elephc_builtin_notice($function . "(): Read of 8192 bytes failed with errno=21 Is a directory");
}

/**
 * The same notice for a call that is already going to throw. PHP raises it with the
 * exception pending, when no user error handler can run, so the handler is set aside
 * while the notice is raised: it is displayed, never handled.
 */
function __elephc_hash_read_failed_throwing(string $function): void
{
    set_error_handler(null);
    __elephc_hash_read_failed($function);
    restore_error_handler();
}

/**
 * Feeds $stream into a raw context, up to $limit bytes or to end of file when $limit
 * is negative, and returns the number of bytes consumed.
 */
function __elephc_hash_feed(mixed $raw, mixed $stream, int $limit): int
{
    $_total = 0;
    while ($limit < 0 || $_total < $limit) {
        $_want = 8192;
        if ($limit >= 0 && $limit - $_total < $_want) {
            $_want = $limit - $_total;
        }
        $_chunk = fread($stream, $_want);
        if ($_chunk === false || $_chunk === "") {
            break;
        }
        __elephc_hash_ctx_update($raw, $_chunk);
        $_total += strlen($_chunk);
    }
    return $_total;
}

/**
 * Digests the rest of $stream under a context spec and closes the stream.
 */
function __elephc_hash_stream_digest(string $spec, mixed $stream, bool $binary): string
{
    $_raw = __elephc_hash_ctx_init($spec);
    __elephc_hash_feed($_raw, $stream, -1);
    fclose($stream);
    return __elephc_hash_ctx_final($_raw, $binary);
}

/**
 * php-src's PHP_HASHCONTEXT_VERIFY: a finalized context accepts no more data.
 */
function __elephc_hash_live(string $function, HashContext $context): void
{
    if ($context->__elephc_finalized) {
        throw new TypeError($function . '(): Argument #1 ($context) must be a valid, non-finalized HashContext');
    }
}

/**
 * PHP's argument count errors for hash() and hash_file(), under the public name.
 *
 * A call that spreads an array reaches the options helpers whatever its length, which
 * is only known at run time. The helpers therefore default every parameter and read
 * func_num_args(), which also makes them keep surplus arguments instead of having the
 * call refused, and this reports what PHP's own argument parser would. The count is the
 * extent of the call: a named or string-keyed argument for a later parameter makes it
 * reach past a required one that was left out, which __elephc_hash_unset detects.
 */
function __elephc_hash_arity(string $function, int $count): void
{
    if ($count < 2) {
        throw new ArgumentCountError($function . "() expects at least 2 arguments, " . $count . " given");
    }
    if ($count > 4) {
        throw new ArgumentCountError($function . "() expects at most 4 arguments, " . $count . " given");
    }
}

/**
 * Whether a required parameter of the options helpers still holds its default, that is,
 * the call did not pass it. The default is an array with a key no program writes: an
 * array is never a valid argument for these string parameters, so no call PHP accepts
 * is mistaken for an omission, and an explicit "" or null stays what it is.
 */
function __elephc_hash_unset(mixed $value): bool
{
    return is_array($value) && isset($value["\0elephc_hash_unset"]);
}

/**
 * PHP's coercion of an argument to a string parameter of $function. The helpers
 * declare $algo, $data and $filename mixed so a value of another type reaches PHP's
 * own TypeError under the public name instead of a refusal that names the helper.
 */
function __elephc_hash_string(string $function, int $position, string $name, mixed $value): string
{
    if (is_string($value)) {
        return $value;
    }
    if (is_int($value) || is_float($value) || is_bool($value)) {
        return (string) $value;
    }
    if (is_null($value)) {
        if (PHP_VERSION_ID >= 80100) {
            __elephc_builtin_deprecated($function . "(): Passing null to parameter #" . $position . ' ($' . $name . ") of type string is deprecated");
        }
        return "";
    }
    if ($value instanceof Stringable) {
        return $value->__toString();
    }
    throw new TypeError($function . "(): Argument #" . $position . ' ($' . $name . ") must be of type string, " . __elephc_hash_type_name($value) . " given");
}

/**
 * PHP's coercion of an argument to the bool parameter $binary of $function. The
 * helpers declare it mixed so the elements of a spread array, whatever their type,
 * reach this instead of a compile-time refusal.
 */
function __elephc_hash_binary(string $function, mixed $binary): bool
{
    if (is_bool($binary)) {
        return $binary;
    }
    if (is_int($binary) || is_float($binary) || is_string($binary)) {
        return (bool) $binary;
    }
    if (is_null($binary)) {
        if (PHP_VERSION_ID >= 80100) {
            __elephc_builtin_deprecated($function . '(): Passing null to parameter #3 ($binary) of type bool is deprecated');
        }
        return false;
    }
    throw new TypeError($function . '(): Argument #3 ($binary) must be of type bool, ' . __elephc_hash_type_name($binary) . " given");
}

/**
 * hash() called with its $options argument, or with a spread. Every parameter is
 * declared mixed so a value whose type is only known at run time reaches PHP's own
 * TypeError instead of a compile-time refusal; the native three-argument hash() takes
 * any value too. The checks run in the order of PHP's argument parser: the count, a
 * required parameter that was not passed, then each type from left to right.
 */
function __elephc_hash_opts(mixed $algo = ["\0elephc_hash_unset" => 1], mixed $data = ["\0elephc_hash_unset" => 1], mixed $binary = false, mixed $options = []): string
{
    $_count = func_num_args();
    __elephc_hash_arity("hash", $_count);
    if (__elephc_hash_unset($algo)) {
        throw new ArgumentCountError('hash(): Argument #1 ($algo) not passed');
    }
    if (__elephc_hash_unset($data)) {
        throw new ArgumentCountError('hash(): Argument #2 ($data) not passed');
    }
    $_algo = __elephc_hash_string("hash", 1, "algo", $algo);
    $_data = __elephc_hash_string("hash", 2, "data", $data);
    $_binary = __elephc_hash_binary("hash", $binary);
    if (!is_array($options)) {
        throw new TypeError('hash(): Argument #4 ($options) must be of type array, ' . __elephc_hash_type_name($options) . " given");
    }
    $_name = __elephc_hash_algo("hash", $_algo, false);
    $_raw = __elephc_hash_ctx_init(__elephc_hash_spec("hash", $_name, $options));
    __elephc_hash_ctx_update($_raw, $_data);
    return __elephc_hash_ctx_final($_raw, $_binary);
}

/**
 * hash_file() called with its $options argument, or with a spread.
 */
function __elephc_hash_file_opts(mixed $algo = ["\0elephc_hash_unset" => 1], mixed $filename = ["\0elephc_hash_unset" => 1], mixed $binary = false, mixed $options = []): string|false
{
    $_count = func_num_args();
    __elephc_hash_arity("hash_file", $_count);
    if (__elephc_hash_unset($algo)) {
        throw new ArgumentCountError('hash_file(): Argument #1 ($algo) not passed');
    }
    if (__elephc_hash_unset($filename)) {
        throw new ArgumentCountError('hash_file(): Argument #2 ($filename) not passed');
    }
    $_algo = __elephc_hash_string("hash_file", 1, "algo", $algo);
    $_filename = __elephc_hash_string("hash_file", 2, "filename", $filename);
    $_binary = __elephc_hash_binary("hash_file", $binary);
    if (!is_array($options)) {
        throw new TypeError('hash_file(): Argument #4 ($options) must be of type array, ' . __elephc_hash_type_name($options) . " given");
    }
    $_name = __elephc_hash_algo("hash_file", $_algo, false);
    __elephc_hash_path("hash_file", 2, $_filename);
    $_stream = __elephc_hash_open("hash_file", $_filename, null);
    if ($_stream === false) {
        return false;
    }
    try {
        $_spec = __elephc_hash_spec("hash_file", $_name, $options);
    } catch (Throwable $_error) {
        // php-src goes on to the read with the exception pending, so a directory still
        // reports its notice before the error surfaces.
        if ($_stream === true) {
            __elephc_hash_read_failed_throwing("hash_file");
        } else {
            fclose($_stream);
        }
        throw $_error;
    }
    if ($_stream === true) {
        __elephc_hash_read_failed("hash_file");
        return false;
    }
    return __elephc_hash_stream_digest($_spec, $_stream, $_binary);
}

function hash_init(string $algo, int $flags = 0, string $key = "", array $options = []): HashContext
{
    $_kind = elephc_crypto_algo_kind($algo, strlen($algo));
    if ($_kind < 0) {
        throw new ValueError('hash_init(): Argument #1 ($algo) must be a valid hashing algorithm');
    }
    $_name = strtolower($algo);
    if (($flags & 1) !== 0) {
        if ($_kind === 0) {
            throw new ValueError('hash_init(): Argument #1 ($algo) must be a cryptographic hashing algorithm if HMAC is requested');
        }
        if ($key === "") {
            throw new ValueError('hash_init(): Argument #3 ($key) must not be empty when HMAC is requested');
        }
        return HashContext::__elephc_wrap($_name, __elephc_hash_ctx_init($_name . "\0K" . $key));
    }
    $_spec = __elephc_hash_spec("hash_init", $_name, $options);
    return HashContext::__elephc_wrap($_name, __elephc_hash_ctx_init($_spec));
}

function hash_update(HashContext $context, string $data): bool
{
    $raw = $context->__elephc_ctx;
    return __elephc_hash_ctx_update($raw, $data);
}

function hash_update_file(HashContext $context, string $filename, $stream_context = null): bool
{
    __elephc_hash_path("hash_update_file", 2, $filename);
    // A closed resource is still a resource to PHP's argument parser, which is_resource()
    // denies; the type name tells the two apart.
    if ($stream_context !== null && __elephc_hash_type_name($stream_context) !== "resource") {
        throw new TypeError('hash_update_file(): Argument #3 ($stream_context) must be of type resource or null, ' . __elephc_hash_type_name($stream_context) . " given");
    }
    __elephc_hash_live("hash_update_file", $context);
    // php-src raises the TypeError for a resource that is not a stream context and
    // goes on without one: the file is still fed into the context, the open warning is
    // lost to the pending exception (neither displayed nor handed to a user error
    // handler), and the error surfaces when the call returns.
    $_refused = $stream_context !== null && get_resource_type($stream_context) !== "stream-context";
    if ($_refused) {
        set_error_handler(null);
        try {
            $_stream = @__elephc_hash_open("hash_update_file", $filename, null);
        } finally {
            restore_error_handler();
        }
    } else {
        $_stream = __elephc_hash_open("hash_update_file", $filename, $stream_context);
    }
    $_raw = $context->__elephc_ctx;
    $_fed = false;
    if ($_stream === true) {
        if ($_refused) {
            __elephc_hash_read_failed_throwing("hash_update_file");
        } else {
            __elephc_hash_read_failed("hash_update_file");
        }
    } elseif ($_stream !== false) {
        __elephc_hash_feed($_raw, $_stream, -1);
        fclose($_stream);
        $_fed = true;
    }
    if ($_refused) {
        throw new TypeError("hash_update_file(): supplied resource is not a valid Stream-Context resource");
    }
    return $_fed;
}

function hash_update_stream(HashContext $context, $stream, int $length = -1): int
{
    if (__elephc_hash_type_name($stream) !== "resource") {
        throw new TypeError('hash_update_stream(): Argument #2 ($stream) must be of type resource, ' . __elephc_hash_type_name($stream) . " given");
    }
    $_is_stream = get_resource_type($stream) === "stream";
    if (PHP_VERSION_ID >= 80500 && !$_is_stream) {
        throw new TypeError('hash_update_stream(): Argument #2 ($stream) must be an open stream resource');
    }
    __elephc_hash_live("hash_update_stream", $context);
    if (!$_is_stream) {
        throw new TypeError("hash_update_stream(): supplied resource is not a valid stream resource");
    }
    $_raw = $context->__elephc_ctx;
    return __elephc_hash_feed($_raw, $stream, $length);
}

function hash_final(HashContext $context, bool $binary = false): string
{
    $raw = $context->__elephc_ctx;
    $_digest = __elephc_hash_ctx_final($raw, $binary);
    $context->__elephc_finalized = true;
    return $_digest;
}

function hash_copy(HashContext $context): HashContext
{
    $raw = $context->__elephc_ctx;
    return HashContext::__elephc_wrap($context->algo, __elephc_hash_ctx_copy($raw));
}

function hash_hmac_algos(): array
{
    $_names = [];
    $_index = 0;
    $_length = elephc_crypto_algo_name($_index);
    while ($_length >= 0) {
        $_name = __elephc_hash_out($_length);
        if (elephc_crypto_algo_kind($_name, strlen($_name)) === 1) {
            $_names[] = $_name;
        }
        $_index++;
        $_length = elephc_crypto_algo_name($_index);
    }
    return $_names;
}

function hash_hmac_file(string $algo, string $filename, string $key, bool $binary = false): string|false
{
    $_name = __elephc_hash_algo("hash_hmac_file", $algo, true);
    __elephc_hash_path("hash_hmac_file", 2, $filename);
    $_stream = __elephc_hash_open("hash_hmac_file", $filename, null);
    if ($_stream === false) {
        return false;
    }
    if ($_stream === true) {
        __elephc_hash_read_failed("hash_hmac_file");
        return false;
    }
    return __elephc_hash_stream_digest($_name . "\0K" . $key, $_stream, $binary);
}

function hash_pbkdf2(string $algo, string $password, string $salt, int $iterations, int $length = 0, bool $binary = false, array $options = []): string
{
    $_unused = $options;
    $_name = __elephc_hash_algo("hash_pbkdf2", $algo, true);
    if ($iterations <= 0) {
        throw new ValueError('hash_pbkdf2(): Argument #4 ($iterations) must be greater than 0');
    }
    if ($length < 0) {
        throw new ValueError('hash_pbkdf2(): Argument #5 ($length) must be greater than or equal to 0');
    }
    elephc_crypto_operand(0, $password, strlen($password));
    elephc_crypto_operand(1, $salt, strlen($salt));
    $_length = elephc_crypto_pbkdf2($_name, strlen($_name), $iterations, $length, $binary ? 1 : 0);
    if ($_length < 0) {
        throw new ValueError('hash_pbkdf2(): Argument #5 ($length) is too large');
    }
    return __elephc_hash_out($_length);
}

function hash_hkdf(string $algo, string $key, int $length = 0, string $info = "", string $salt = ""): string
{
    $_name = __elephc_hash_algo("hash_hkdf", $algo, true);
    if ($key === "") {
        throw new ValueError('hash_hkdf(): Argument #2 ($key) must not be empty');
    }
    if ($length < 0) {
        throw new ValueError('hash_hkdf(): Argument #3 ($length) must be greater than or equal to 0');
    }
    $_limit = elephc_crypto_algo_size($_name, strlen($_name)) * 255;
    if ($length > $_limit) {
        throw new ValueError('hash_hkdf(): Argument #3 ($length) must be less than or equal to ' . $_limit);
    }
    elephc_crypto_operand(0, $key, strlen($key));
    elephc_crypto_operand(1, $info, strlen($info));
    elephc_crypto_operand(2, $salt, strlen($salt));
    return __elephc_hash_out(elephc_crypto_hkdf($_name, strlen($_name), $length));
}

function md5_file(string $filename, bool $binary = false): string|false
{
    __elephc_hash_path("md5_file", 1, $filename);
    $_stream = __elephc_hash_open("md5_file", $filename, null);
    if ($_stream === false) {
        return false;
    }
    if ($_stream === true) {
        __elephc_hash_read_failed("md5_file");
        $_raw = __elephc_hash_ctx_init("md5");
        return __elephc_hash_ctx_final($_raw, $binary);
    }
    return __elephc_hash_stream_digest("md5", $_stream, $binary);
}

function sha1_file(string $filename, bool $binary = false): string|false
{
    __elephc_hash_path("sha1_file", 1, $filename);
    $_stream = __elephc_hash_open("sha1_file", $filename, null);
    if ($_stream === false) {
        return false;
    }
    if ($_stream === true) {
        __elephc_hash_read_failed("sha1_file");
        return false;
    }
    return __elephc_hash_stream_digest("sha1", $_stream, $binary);
}

function mhash_count(): int
{
    if (PHP_VERSION_ID >= 80100) {
        __elephc_builtin_deprecated(PHP_VERSION_ID >= 80400 ? "Function mhash_count() is deprecated since 8.1" : "Function mhash_count() is deprecated");
    }
    return elephc_crypto_mhash_count();
}

function mhash_get_block_size(int $algo): int|false
{
    if (PHP_VERSION_ID >= 80100) {
        __elephc_builtin_deprecated(PHP_VERSION_ID >= 80400 ? "Function mhash_get_block_size() is deprecated since 8.1" : "Function mhash_get_block_size() is deprecated");
    }
    $_length = elephc_crypto_mhash_algo($algo);
    if ($_length < 0) {
        return false;
    }
    $_name = __elephc_hash_out($_length);
    return elephc_crypto_algo_size($_name, strlen($_name));
}

function mhash_get_hash_name(int $algo): string|false
{
    if (PHP_VERSION_ID >= 80100) {
        __elephc_builtin_deprecated(PHP_VERSION_ID >= 80400 ? "Function mhash_get_hash_name() is deprecated since 8.1" : "Function mhash_get_hash_name() is deprecated");
    }
    $_length = elephc_crypto_mhash_name($algo);
    if ($_length < 0) {
        return false;
    }
    return __elephc_hash_out($_length);
}

function mhash_keygen_s2k(int $algo, string $password, string $salt, int $length): string|false
{
    if (PHP_VERSION_ID >= 80100) {
        __elephc_builtin_deprecated(PHP_VERSION_ID >= 80400 ? "Function mhash_keygen_s2k() is deprecated since 8.1" : "Function mhash_keygen_s2k() is deprecated");
    }
    // php-src narrows the length to a C int before testing it.
    $_bytes = (($length & 0xFFFFFFFF) ^ 0x80000000) - 0x80000000;
    if ($_bytes <= 0) {
        throw new ValueError('mhash_keygen_s2k(): Argument #4 ($length) must be a greater than 0');
    }
    elephc_crypto_operand(0, $password, strlen($password));
    elephc_crypto_operand(1, $salt, strlen($salt));
    $_length = elephc_crypto_mhash_s2k($algo, $_bytes);
    if ($_length < 0) {
        return false;
    }
    return __elephc_hash_out($_length);
}

function mhash(int $algo, string $data, ?string $key = null): string|false
{
    if (PHP_VERSION_ID >= 80100) {
        __elephc_builtin_deprecated(PHP_VERSION_ID >= 80400 ? "Function mhash() is deprecated since 8.1" : "Function mhash() is deprecated");
    }
    $_length = elephc_crypto_mhash_algo($algo);
    if ($_length < 0) {
        return false;
    }
    $_name = __elephc_hash_out($_length);
    $_spec = $_name;
    if ($key !== null) {
        if (elephc_crypto_algo_kind($_name, strlen($_name)) !== 1) {
            throw new ValueError('mhash(): Argument #1 ($algo) must be a valid cryptographic hashing algorithm');
        }
        $_spec = $_name . "\0K" . $key;
    }
    $_raw = __elephc_hash_ctx_init($_spec);
    __elephc_hash_ctx_update($_raw, $data);
    return __elephc_hash_ctx_final($_raw, true);
}
"##;
