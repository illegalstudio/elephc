//! Purpose:
//! The PHP form of the `ext/ftp` prelude: the `FTP\Connection` class, its session
//! owner, and the 36 `ftp_*` functions, kept as the parse-parity oracle for the built
//! declarations in `crate::ftp_prelude::build` and as the readable reference for the
//! PHP surface.
//!
//! Called from:
//! - `crate::ftp_prelude::oracle_tests` and the transcription driver
//!   (`synthetic_class::transcribe::tests::dump_prelude_on_request`).
//!
//! Key details:
//! - NOT compiled into the prelude: `build.rs` carries the same declarations as AST.
//!   When this text changes, re-transcribe and update the builders, or the oracle fails.
//! - This file is PHP source under `cfg(test)`, not Rust builder code; the compiler
//!   itself never tokenizes it.
//! - Every public function mirrors its `PHP_FUNCTION` in php-src's `php_ftp.c`: the
//!   order of argument checks, bridge calls, warnings and return values is php-src's.
//!   The protocol itself lives in the `elephc_ftp` bridge.
//! - The bridge never touches a PHP stream, so every transfer is a loop here: the
//!   bridge receives or sends one chunk and `fwrite()` / `fread()` does the stream I/O.
//!   That is what lets stream wrappers and filters run, and re-enter `ftp_*` functions,
//!   in the middle of a transfer.
//! - Warnings php-src raises inside `ftp.c` are queued by the bridge and replayed by
//!   `__elephc_ftp_warnings` under the calling function's name.
//! - Cleanup after a transfer is written with `try`/`finally`, never by storing a
//!   caught exception in a nullable local and rethrowing it later.

/// The complete ftp prelude as PHP source.
pub(super) const SRC: &str = r##"<?php

// -- elephc_ftp bridge --
extern "elephc_ftp" {
    function elephc_ftp_connect(string $host, int $host_len, int $port, int $timeout, int $ssl, int $php_version): int;
    function elephc_ftp_close(int $handle): void;
    function elephc_ftp_quit(int $handle): int;
    function elephc_ftp_login(int $handle, string $user, int $user_len, string $pass, int $pass_len): int;
    function elephc_ftp_pwd(int $handle): int;
    function elephc_ftp_cdup(int $handle): int;
    function elephc_ftp_chdir(int $handle, string $dir, int $dir_len): int;
    function elephc_ftp_exec(int $handle, string $cmd, int $cmd_len): int;
    function elephc_ftp_raw(int $handle, string $cmd, int $cmd_len): int;
    function elephc_ftp_mkdir(int $handle, string $dir, int $dir_len): int;
    function elephc_ftp_rmdir(int $handle, string $dir, int $dir_len): int;
    function elephc_ftp_chmod(int $handle, int $mode, string $filename, int $filename_len): int;
    function elephc_ftp_alloc(int $handle, int $size): int;
    function elephc_ftp_list(int $handle, int $kind, string $path, int $path_len): int;
    function elephc_ftp_list_item(int $index): int;
    function elephc_ftp_systype(int $handle): int;
    function elephc_ftp_pasv(int $handle, int $enable): int;
    function elephc_ftp_size(int $handle, string $path, int $path_len): int;
    function elephc_ftp_mdtm(int $handle, string $path, int $path_len): int;
    function elephc_ftp_rename(int $handle, string $source, int $source_len, string $destination, int $destination_len): int;
    function elephc_ftp_delete(int $handle, string $path, int $path_len): int;
    function elephc_ftp_site(int $handle, string $cmd, int $cmd_len): int;
    function elephc_ftp_state(int $handle, int $field): int;
    function elephc_ftp_set_option(int $handle, int $field, int $value): void;
    function elephc_ftp_response(int $handle): int;
    function elephc_ftp_get_open(int $handle, string $path, int $path_len, int $transfer_type, int $resumepos): int;
    function elephc_ftp_get_read(int $handle, int $mode): int;
    function elephc_ftp_get_close(int $handle): int;
    function elephc_ftp_transfer_bail(int $handle): void;
    function elephc_ftp_put_open(int $handle, int $append, string $path, int $path_len, int $transfer_type, int $startpos): int;
    function elephc_ftp_data_send(int $handle, string $data, int $data_len): int;
    function elephc_ftp_put_close(int $handle): int;
    function elephc_ftp_nb_get_open(int $handle, string $path, int $path_len, int $transfer_type, int $resumepos): int;
    function elephc_ftp_nb_read_step(int $handle): int;
    function elephc_ftp_nb_read_commit(int $handle, int $written): int;
    function elephc_ftp_nb_read_finish(int $handle): int;
    function elephc_ftp_nb_put_open(int $handle, string $path, int $path_len, int $transfer_type, int $startpos): int;
    function elephc_ftp_nb_write_begin(int $handle): int;
    function elephc_ftp_nb_write_end(int $handle, int $sent, int $end_of_stream): int;
    function elephc_ftp_unlink(string $path, int $path_len): void;
    function elephc_ftp_open_error(string $path, int $path_len, int $mode): int;
    function elephc_ftp_out_ptr(): ptr;
    function elephc_ftp_out_len(): int;
    function elephc_ftp_warning_next(): int;
    function elephc_ftp_warnings_clear(): void;
}

extern function elephc_stream_path_has_user_wrapper(string $path, int $path_len): int;
extern function elephc_runtime_has_warning_handler(): int;

/**
 * Owns one bridge session and the state php-src keeps beside it in ftpbuf_t.
 *
 * The session lives in its own object rather than in FTP\Connection so that it is
 * closed exactly once, when the last reference goes away: a refused `clone` leaves a
 * shallow copy behind that shares this owner instead of a second copy of the handle.
 */
final class __elephc_ftp_session
{
    // The bridge session, 0 once the connection is closed.
    private int $handle = 0;
    // php-src's ftp->stream, ftp->direction and ftp->closestream: the PHP stream of the
    // non-blocking transfer in progress, whether it is an upload, and whether the
    // extension opened the stream itself and must close it.
    private mixed $stream = null;
    private bool $direction = false;
    private bool $closestream = false;

    private function __construct(int $handle)
    {
        $this->handle = $handle;
    }

    public function __destruct()
    {
        try {
            $this->release();
        } finally {
            elephc_ftp_warnings_clear();
        }
    }

    // php-src's ftp_close(): closes the data connection, the stream of an unfinished
    // non-blocking transfer the extension opened itself, and the control connection.
    private function release(): void
    {
        $_handle = $this->handle;
        if ($_handle === 0) {
            return;
        }
        $this->handle = 0;
        $_stream = $this->stream;
        $this->stream = null;
        try {
            if ($this->closestream && is_resource($_stream)) {
                fclose($_stream);
            }
        } finally {
            elephc_ftp_close($_handle);
        }
    }
}

namespace FTP {
    /**
     * One FTP connection. php-src gives the class no methods and no constructor:
     * objects come from ftp_connect() / ftp_ssl_connect() only, cannot be cloned or
     * serialized, and take no dynamic properties.
     */
    final class Connection
    {
        private static bool $__elephc_minting = false;

        private \__elephc_ftp_session $__elephc_session;

        public function __construct()
        {
            if (!self::$__elephc_minting) {
                throw new \Error("Cannot directly construct FTP\\Connection, use ftp_connect() or ftp_ssl_connect() instead");
            }
        }

        public function __debugInfo(): array
        {
            return [];
        }

        public function __set(string $name, mixed $value): void
        {
            $_unused = $value;
            throw new \Error("Cannot create dynamic property FTP\\Connection::$" . $name);
        }

        private static function __elephc_create(int $handle): Connection
        {
            self::$__elephc_minting = true;
            $_connection = new self();
            self::$__elephc_minting = false;
            $_connection->__elephc_session = new \__elephc_ftp_session($handle);
            return $_connection;
        }
    }
}

/**
 * Copies $length bytes of the bridge's thread-local output buffer into a PHP string.
 * A negative length is a failed bridge call and reads as the empty string.
 */
function __elephc_ftp_out(int $length): string
{
    if ($length <= 0) {
        return "";
    }
    return __elephc_ptr_read_string(elephc_ftp_out_ptr(), $length);
}

/**
 * Raises every warning the bridge queued, the ones php-src raises inside ftp.c,
 * under the PHP function the program called.
 */
function __elephc_ftp_warnings(string $function): void
{
    $_length = elephc_ftp_warning_next();
    while ($_length >= 0) {
        __elephc_builtin_warning($function . "(): " . __elephc_ftp_out($_length));
        $_length = elephc_ftp_warning_next();
    }
}

/**
 * php-src's `if (*ftp->inbuf) php_error_docref(NULL, E_WARNING, "%s", ftp->inbuf)`:
 * the server's last reply text becomes the warning of a failed call.
 */
function __elephc_ftp_reply_warning(int $handle, string $function, bool $during_exception = false, bool $warn_on_empty = false): void
{
    $_length = elephc_ftp_response($handle);
    if (($_length > 0 || $warn_on_empty) && (!$during_exception || elephc_runtime_has_warning_handler() === 0)) {
        __elephc_builtin_warning($function . "(): " . __elephc_ftp_out($_length));
    }
}

/** Closes a local stream, optionally removes a failed download, and reports the reply. */
function __elephc_ftp_finish_local_transfer(mixed $stream, int $handle, string $function, bool $warn, ?string $remove_path, bool $warn_on_empty): void
{
    try {
        try {
            if (is_resource($stream)) {
                fclose($stream);
            }
        } finally {
            if ($remove_path !== null) {
                elephc_ftp_unlink($remove_path, strlen($remove_path));
            }
        }
    } catch (\Throwable $_close_error) {
        if ($warn) {
            __elephc_ftp_reply_warning($handle, $function, true, $warn_on_empty);
        }
        throw $_close_error;
    }
    if ($warn) {
        __elephc_ftp_reply_warning($handle, $function, false, $warn_on_empty);
    }
}

/**
 * Finishes a command whose bridge status is 1 on success: replays queued warnings,
 * and on failure raises the reply text.
 */
function __elephc_ftp_result(int $handle, string $function, int $status): bool
{
    __elephc_ftp_warnings($function);
    if ($status === 1) {
        return true;
    }
    __elephc_ftp_reply_warning($handle, $function);
    return false;
}

/**
 * Finishes a command that left a string of $length bytes in the output buffer, or
 * returned a negative length on failure.
 */
function __elephc_ftp_string_result(int $handle, string $function, int $length): string|false
{
    $_value = __elephc_ftp_out($length);
    __elephc_ftp_warnings($function);
    if ($length < 0) {
        __elephc_ftp_reply_warning($handle, $function);
        return false;
    }
    return $_value;
}

/**
 * Spells a value the way zend_zval_value_name() does in an argument TypeError.
 * PHP 8.3 started naming the two boolean values instead of their type.
 */
function __elephc_ftp_type_name(mixed $value): string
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
    if (is_object($value)) {
        return get_class($value);
    }
    if (is_resource($value)) {
        return "resource";
    }
    return gettype($value);
}

/**
 * Checks the $ftp argument: php-src's "O" parameter of class FTP\Connection.
 */
function __elephc_ftp_connection(mixed $ftp, string $function): \FTP\Connection
{
    if (!($ftp instanceof \FTP\Connection)) {
        throw new TypeError($function . '(): Argument #1 ($ftp) must be of type FTP\Connection, ' . __elephc_ftp_type_name($ftp) . ' given');
    }
    return $ftp;
}

/**
 * php-src's GET_FTPBUF: the session of an open connection.
 */
function __elephc_ftp_live_session(mixed $ftp, string $function): \__elephc_ftp_session
{
    $_connection = __elephc_ftp_connection($ftp, $function);
    $_session = $_connection->__elephc_session;
    if ($_session->handle === 0) {
        throw new ValueError("FTP\\Connection is already closed");
    }
    return $_session;
}

/**
 * php-src's GET_FTPBUF, for the functions that only need the bridge handle.
 */
function __elephc_ftp_handle(mixed $ftp, string $function): int
{
    return __elephc_ftp_live_session($ftp, $function)->handle;
}

/**
 * php-src's "p" parameter: a path must not contain a NUL byte.
 */
function __elephc_ftp_path(string $value, string $function, int $argument, string $name): void
{
    if (strpos($value, "\0") !== false) {
        throw new ValueError($function . "(): Argument #" . $argument . " ($" . $name . ") must not contain any null bytes");
    }
}

/**
 * php-src's XTYPE: the transfer mode is always reported as argument 4.
 */
function __elephc_ftp_mode(int $mode, string $function): void
{
    if ($mode !== FTP_ASCII && $mode !== FTP_BINARY) {
        throw new ValueError($function . '(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY');
    }
}

/**
 * php-src's PHP_Z_PARAM_STREAM: the argument must be an open stream resource.
 */
function __elephc_ftp_stream(mixed $stream, string $function, int $argument): void
{
    if (!is_resource($stream)) {
        throw new TypeError($function . "(): Argument #" . $argument . ' ($stream) must be of type resource, ' . __elephc_ftp_type_name($stream) . ' given');
    }
    if (get_resource_type($stream) !== "stream") {
        throw new TypeError($function . "(): supplied resource is not a valid stream resource");
    }
}

/**
 * Opens through PHP streams. Let user wrappers report their own warnings and
 * emit the outer open failure under the FTP function's name.
 */
function __elephc_ftp_open_local(string $path, string $mode, string $function): mixed
{
    $_update = $mode === "rb+" || $mode === "rt+";
    if (elephc_stream_path_has_user_wrapper($path, strlen($path)) === 1) {
        $_stream = fopen($path, $mode);
    } else {
        // The native opener currently needs the plus immediately after the mode letter.
        $_native_mode = $_update ? "r+b" : $mode;
        $_stream = @fopen($path, $_native_mode);
    }
    if (is_resource($_stream)) {
        return $_stream;
    }
    $_reason = "operation failed";
    if (strpos($path, "://") === false) {
        $_probe_mode = $_update ? 2 : ($mode === "rb" || $mode === "rt" ? 0 : 1);
        $_length = elephc_ftp_open_error($path, strlen($path), $_probe_mode);
        if ($_length >= 0) {
            $_reason = __elephc_ftp_out($_length);
        }
    }
    $_origin = $function . "(" . $path . ")";
    if (PHP_VERSION_ID >= 80600) {
        $_origin = $function . "()";
    }
    __elephc_builtin_warning($_origin . ": Failed to open stream: " . $_reason);
    return false;
}

/**
 * Collects the $count lines the bridge left in its list buffer.
 */
function __elephc_ftp_lines(int $count): array
{
    $_lines = [];
    for ($_index = 0; $_index < $count; $_index++) {
        $_lines[] = __elephc_ftp_out(elephc_ftp_list_item($_index));
    }
    return $_lines;
}

/**
 * php-src's ftp_mlsd_parse_line(): one MLSD line as facts keyed by name, with the
 * pathname under "name". A malformed line warns and is skipped (false).
 */
function __elephc_ftp_mlsd_line(string $line): array|false
{
    $_space = strpos($line, " ");
    if ($_space === false) {
        __elephc_builtin_warning("ftp_mlsd(): Missing pathname in MLSD response");
        return false;
    }
    $_entry = ["name" => substr($line, $_space + 1)];
    $_position = 0;
    while ($_position < $_space) {
        $_semicolon = strpos($line, ";", $_position);
        if ($_semicolon === false || $_semicolon >= $_space) {
            __elephc_builtin_warning("ftp_mlsd(): Malformed fact in MLSD response");
            return false;
        }
        $_fact = substr($line, $_position, $_semicolon - $_position);
        $_equals = strpos($_fact, "=");
        if ($_equals === false) {
            __elephc_builtin_warning("ftp_mlsd(): Malformed fact in MLSD response");
            return false;
        }
        $_entry[substr($_fact, 0, $_equals)] = substr($_fact, $_equals + 1);
        $_position = $_semicolon + 1;
    }
    return $_entry;
}

/**
 * Opens a control connection for ftp_connect() ($ssl 0) or ftp_ssl_connect() ($ssl 1).
 */
function __elephc_ftp_open(string $function, string $hostname, int $port, int $timeout, int $ssl): mixed
{
    if ($timeout <= 0) {
        throw new ValueError($function . '(): Argument #3 ($timeout) must be greater than 0');
    }
    if ($timeout >= 18446744073709 && (PHP_VERSION_ID >= 80400 || (PHP_VERSION_ID >= 80300 && $ssl === 0))) {
        throw new ValueError($function . '(): Argument #3 ($timeout) must be less than 18446744073709');
    }
    $_handle = elephc_ftp_connect($hostname, strlen($hostname), $port, $timeout, $ssl, PHP_VERSION_ID);
    __elephc_ftp_warnings($function);
    if ($_handle === 0) {
        return false;
    }
    return \FTP\Connection::__elephc_create($_handle);
}

/**
 * Closes a connection for ftp_close() and its alias ftp_quit().
 */
function __elephc_ftp_shutdown(mixed $ftp, string $function): bool
{
    $_connection = __elephc_ftp_connection($ftp, $function);
    $_session = $_connection->__elephc_session;
    $_handle = $_session->handle;
    if ($_handle === 0) {
        return true;
    }
    if (PHP_VERSION_ID >= 80400 && elephc_ftp_state($_handle, 0) === 1) {
        throw new Error("Cannot close FTP\\Connection while a transfer is in progress");
    }
    $_status = elephc_ftp_quit($_handle);
    __elephc_ftp_warnings($function);
    $_session->release();
    __elephc_ftp_warnings($function);
    return $_status === 1;
}

/**
 * php-src's handling of the $offset of a download into an open stream: honours
 * FTP_AUTOSEEK and FTP_AUTORESUME and returns the restart position to request.
 */
function __elephc_ftp_seek_download(int $handle, mixed $stream, int $offset): int
{
    $_autoseek = elephc_ftp_state($handle, 3) === 1;
    if (!$_autoseek && $offset === FTP_AUTORESUME) {
        return 0;
    }
    if ($_autoseek && $offset !== 0) {
        if ($offset === FTP_AUTORESUME) {
            fseek($stream, 0, SEEK_END);
            $_position = ftell($stream);
            return is_int($_position) ? $_position : -1;
        }
        fseek($stream, $offset, SEEK_SET);
    }
    return $offset;
}

/**
 * php-src's handling of the $offset of an upload: FTP_AUTORESUME asks the server for
 * the size already stored, and the input stream is moved to the restart position.
 */
function __elephc_ftp_seek_upload(int $handle, string $function, mixed $stream, string $remote, int $offset): int
{
    $_autoseek = elephc_ftp_state($handle, 3) === 1;
    if (!$_autoseek && $offset === FTP_AUTORESUME) {
        return 0;
    }
    if ($_autoseek && $offset !== 0) {
        if ($offset === FTP_AUTORESUME) {
            $offset = elephc_ftp_size($handle, $remote, strlen($remote));
            __elephc_ftp_warnings($function);
            if ($offset < 0) {
                $offset = 0;
            }
        }
        if ($offset !== 0) {
            fseek($stream, $offset, SEEK_SET);
        }
    }
    return $offset;
}

/**
 * Opens the local file of ftp_get() / ftp_nb_get() the way php-src does: for a
 * resumed download it tries to open the existing file for update first, and falls
 * back to creating it. Returns [stream|false, restart position].
 */
function __elephc_ftp_open_download(int $handle, string $function, string $local, int $mode, int $offset): array
{
    $_autoseek = elephc_ftp_state($handle, 3) === 1;
    if (!$_autoseek && $offset === FTP_AUTORESUME) {
        $offset = 0;
    }
    $_write_mode = $mode === FTP_ASCII ? "wt" : "wb";
    if ($_autoseek && $offset !== 0) {
        $_stream = __elephc_ftp_open_local($local, $mode === FTP_ASCII ? "rt+" : "rb+", $function);
        if (!is_resource($_stream)) {
            $_stream = __elephc_ftp_open_local($local, $_write_mode, $function);
        }
        if (is_resource($_stream)) {
            if ($offset === FTP_AUTORESUME) {
                fseek($_stream, 0, SEEK_END);
                $_position = ftell($_stream);
                $offset = is_int($_position) ? $_position : -1;
            } else {
                fseek($_stream, $offset, SEEK_SET);
            }
        }
        return [$_stream, $offset];
    }
    return [__elephc_ftp_open_local($local, $_write_mode, $function), $offset];
}

/**
 * php-src's ftp_get(): downloads $remote into $stream. The bridge receives and
 * translates each chunk; the write happens here so stream wrappers and filters run,
 * and may re-enter ftp functions while the connection is marked in use.
 */
function __elephc_ftp_download(int $handle, string $function, mixed $stream, string $remote, int $mode, int $offset): bool
{
    $_status = elephc_ftp_get_open($handle, $remote, strlen($remote), $mode, $offset);
    __elephc_ftp_warnings($function);
    if ($_status !== 1) {
        return false;
    }
    $_translation = 0;
    if ($mode === FTP_ASCII) {
        $_translation = PHP_VERSION_ID >= 80600 ? 2 : 1;
    }
    while (true) {
        $_length = elephc_ftp_get_read($handle, $_translation);
        if ($_length === -2) {
            __elephc_ftp_warnings($function);
            return false;
        }
        if ($_length === -1) {
            $_length = elephc_ftp_out_len();
            try {
                if ($_length > 0) {
                    $_tail = __elephc_ftp_out($_length);
                    fwrite($stream, $_tail);
                }
            } finally {
                $_status = elephc_ftp_get_close($handle);
            }
            __elephc_ftp_warnings($function);
            return $_status === 1;
        }
        if ($_length === 0) {
            continue;
        }
        $_chunk = __elephc_ftp_out($_length);
        $_complete = false;
        try {
            $_complete = fwrite($stream, $_chunk) === $_length;
        } catch (\Throwable $_error) {
            elephc_ftp_transfer_bail($handle);
            __elephc_ftp_warnings($function);
            throw $_error;
        }
        if ($_translation === 0 && !$_complete) {
            elephc_ftp_transfer_bail($handle);
            __elephc_ftp_warnings($function);
            return false;
        }
    }
}

/**
 * php-src's ftp_send_stream_to_data_socket(): reads $stream and sends it on the data
 * connection. ASCII mode turns each LF into CR LF and, like php-src's line reader,
 * keeps reading until a 4096-byte buffer is full or the stream ends. With $once it
 * stops after one buffer, which is one step of a non-blocking upload.
 */
function __elephc_ftp_send_stream(int $handle, mixed $stream, int $mode, bool $once): bool
{
    if ($mode === FTP_ASCII) {
        $_buffer = "";
        while (!feof($stream)) {
            // Each input byte may expand to two bytes. Read only what fits so
            // the next non-blocking step starts at the correct stream position.
            $_chunk = fread($stream, intdiv(4096 - strlen($_buffer), 2));
            if (!is_string($_chunk) || $_chunk === "") {
                break;
            }
            $_buffer = $_buffer . str_replace("\n", "\r\n", $_chunk);
            if (strlen($_buffer) >= 4095) {
                if (elephc_ftp_data_send($handle, $_buffer, strlen($_buffer)) !== 1) {
                    return false;
                }
                $_buffer = "";
                if ($once) {
                    break;
                }
            }
        }
        if ($_buffer !== "") {
            if (elephc_ftp_data_send($handle, $_buffer, strlen($_buffer)) !== 1) {
                return false;
            }
        }
        return true;
    }
    while (!feof($stream)) {
        $_chunk = fread($stream, 4096);
        if (!is_string($_chunk)) {
            return false;
        }
        if ($_chunk === "") {
            break;
        }
        if (elephc_ftp_data_send($handle, $_chunk, strlen($_chunk)) !== 1) {
            return false;
        }
        if ($once) {
            break;
        }
    }
    return true;
}

/**
 * php-src's ftp_put() and ftp_append(): uploads $stream to $remote.
 */
function __elephc_ftp_upload(int $handle, string $function, bool $append, mixed $stream, string $remote, int $mode, int $offset): bool
{
    $_status = elephc_ftp_put_open($handle, $append ? 1 : 0, $remote, strlen($remote), $mode, $offset);
    __elephc_ftp_warnings($function);
    if ($_status !== 1) {
        return false;
    }
    try {
        $_sent = __elephc_ftp_send_stream($handle, $stream, $mode, false);
    } catch (\Throwable $_error) {
        elephc_ftp_transfer_bail($handle);
        __elephc_ftp_warnings($function);
        throw $_error;
    }
    __elephc_ftp_warnings($function);
    if (!$_sent) {
        elephc_ftp_transfer_bail($handle);
        __elephc_ftp_warnings($function);
        return false;
    }
    $_status = elephc_ftp_put_close($handle);
    __elephc_ftp_warnings($function);
    return $_status === 1;
}

/**
 * php-src's ftp_nb_continue_read(): one step of a non-blocking download.
 */
function __elephc_ftp_nb_read(\__elephc_ftp_session $session, string $function): int
{
    $_handle = $session->handle;
    $_step = elephc_ftp_nb_read_step($_handle);
    $_length = elephc_ftp_out_len();
    $_chunk = "";
    if ($_step === 2 || $_step === 3) {
        $_chunk = __elephc_ftp_out($_length);
    }
    __elephc_ftp_warnings($function);
    if ($_step === 1) {
        return FTP_MOREDATA;
    }
    if ($_step !== 2 && $_step !== 3) {
        return FTP_FAILED;
    }
    $_stream = $session->stream;
    if ($_step === 2) {
        $_complete = false;
        try {
            $_complete = fwrite($_stream, $_chunk) === $_length;
        } catch (\Throwable $_error) {
            elephc_ftp_nb_read_commit($_handle, 0);
            __elephc_ftp_warnings($function);
            throw $_error;
        }
        if (elephc_ftp_state($_handle, 5) === FTP_ASCII) {
            $_complete = true;
        }
        $_status = elephc_ftp_nb_read_commit($_handle, $_complete ? 1 : 0);
        __elephc_ftp_warnings($function);
        return $_status;
    }
    try {
        if ($_length > 0) {
            fwrite($_stream, $_chunk);
        }
    } finally {
        $_status = elephc_ftp_nb_read_finish($_handle);
    }
    __elephc_ftp_warnings($function);
    return $_status;
}

/**
 * php-src's ftp_nb_get(): starts a non-blocking download and runs its first step.
 */
function __elephc_ftp_nb_download(\__elephc_ftp_session $session, string $function, mixed $stream, string $remote, int $mode, int $offset): int
{
    $_status = elephc_ftp_nb_get_open($session->handle, $remote, strlen($remote), $mode, $offset);
    __elephc_ftp_warnings($function);
    if ($_status !== 1) {
        return FTP_FAILED;
    }
    $session->stream = $stream;
    return __elephc_ftp_nb_read($session, $function);
}

/**
 * php-src's ftp_nb_continue_write(): one step of a non-blocking upload.
 */
function __elephc_ftp_nb_write(\__elephc_ftp_session $session, string $function): int
{
    $_handle = $session->handle;
    $_step = elephc_ftp_nb_write_begin($_handle);
    __elephc_ftp_warnings($function);
    if ($_step === 1) {
        return FTP_MOREDATA;
    }
    if ($_step !== 2) {
        return FTP_FAILED;
    }
    $_stream = $session->stream;
    $_sent = false;
    $_finished = false;
    try {
        $_sent = __elephc_ftp_send_stream($_handle, $_stream, elephc_ftp_state($_handle, 5), true);
        $_finished = feof($_stream);
    } catch (\Throwable $_error) {
        elephc_ftp_nb_write_end($_handle, 0, 0);
        __elephc_ftp_warnings($function);
        throw $_error;
    }
    __elephc_ftp_warnings($function);
    $_status = elephc_ftp_nb_write_end($_handle, $_sent ? 1 : 0, $_finished ? 1 : 0);
    __elephc_ftp_warnings($function);
    return $_status;
}

/**
 * php-src's ftp_nb_put(): starts a non-blocking upload and runs its first step.
 */
function __elephc_ftp_nb_upload(\__elephc_ftp_session $session, string $function, mixed $stream, string $remote, int $mode, int $offset): int
{
    $_status = elephc_ftp_nb_put_open($session->handle, $remote, strlen($remote), $mode, $offset);
    __elephc_ftp_warnings($function);
    if ($_status !== 1) {
        return FTP_FAILED;
    }
    $session->stream = $stream;
    return __elephc_ftp_nb_write($session, $function);
}

/**
 * The guard of the four ftp_nb_* starters against a transfer already running on the
 * connection. PHP 8.6 turned the warning into an Error.
 */
function __elephc_ftp_nb_busy(int $handle, string $function): bool
{
    if (PHP_VERSION_ID < 80400 || elephc_ftp_state($handle, 0) !== 1) {
        return false;
    }
    if (PHP_VERSION_ID >= 80600) {
        throw new Error("Cannot start a transfer while another transfer is in progress");
    }
    __elephc_builtin_warning($function . "(): FTP\\Connection is already in use");
    return true;
}

function ftp_connect(string $hostname, int $port = 21, int $timeout = 90): mixed
{
    return __elephc_ftp_open("ftp_connect", $hostname, $port, $timeout, 0);
}

function ftp_ssl_connect(string $hostname, int $port = 21, int $timeout = 90): mixed
{
    return __elephc_ftp_open("ftp_ssl_connect", $hostname, $port, $timeout, 1);
}

function ftp_login(mixed $ftp, string $username, string $password): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_login");
    return __elephc_ftp_result($_handle, "ftp_login", elephc_ftp_login($_handle, $username, strlen($username), $password, strlen($password)));
}

function ftp_pwd(mixed $ftp): string|false
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_pwd");
    return __elephc_ftp_string_result($_handle, "ftp_pwd", elephc_ftp_pwd($_handle));
}

function ftp_cdup(mixed $ftp): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_cdup");
    return __elephc_ftp_result($_handle, "ftp_cdup", elephc_ftp_cdup($_handle));
}

function ftp_chdir(mixed $ftp, string $directory): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_chdir");
    return __elephc_ftp_result($_handle, "ftp_chdir", elephc_ftp_chdir($_handle, $directory, strlen($directory)));
}

function ftp_exec(mixed $ftp, string $command): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_exec");
    return __elephc_ftp_result($_handle, "ftp_exec", elephc_ftp_exec($_handle, $command, strlen($command)));
}

function ftp_raw(mixed $ftp, string $command): ?array
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_raw");
    $_count = elephc_ftp_raw($_handle, $command, strlen($command));
    $_lines = __elephc_ftp_lines($_count);
    __elephc_ftp_warnings("ftp_raw");
    if ($_count < 0) {
        return null;
    }
    return $_lines;
}

function ftp_mkdir(mixed $ftp, string $directory): string|false
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_mkdir");
    return __elephc_ftp_string_result($_handle, "ftp_mkdir", elephc_ftp_mkdir($_handle, $directory, strlen($directory)));
}

function ftp_rmdir(mixed $ftp, string $directory): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_rmdir");
    return __elephc_ftp_result($_handle, "ftp_rmdir", elephc_ftp_rmdir($_handle, $directory, strlen($directory)));
}

function ftp_chmod(mixed $ftp, int $permissions, string $filename): int|false
{
    __elephc_ftp_connection($ftp, "ftp_chmod");
    __elephc_ftp_path($filename, "ftp_chmod", 3, "filename");
    $_handle = __elephc_ftp_handle($ftp, "ftp_chmod");
    if (!__elephc_ftp_result($_handle, "ftp_chmod", elephc_ftp_chmod($_handle, $permissions, $filename, strlen($filename)))) {
        return false;
    }
    return $permissions;
}

function ftp_alloc(mixed $ftp, int $size, mixed &$response = null): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_alloc");
    $_status = elephc_ftp_alloc($_handle, $size);
    $_replied = ($_status & 2) === 2;
    $_text = "";
    if ($_replied) {
        $_text = __elephc_ftp_out(elephc_ftp_out_len());
    }
    __elephc_ftp_warnings("ftp_alloc");
    if ($_replied) {
        $response = $_text;
    }
    return ($_status & 1) === 1;
}

function ftp_nlist(mixed $ftp, string $directory): array|false
{
    __elephc_ftp_connection($ftp, "ftp_nlist");
    __elephc_ftp_path($directory, "ftp_nlist", 2, "directory");
    $_handle = __elephc_ftp_handle($ftp, "ftp_nlist");
    $_count = elephc_ftp_list($_handle, 0, $directory, strlen($directory));
    $_lines = __elephc_ftp_lines($_count);
    __elephc_ftp_warnings("ftp_nlist");
    if ($_count < 0) {
        return false;
    }
    return $_lines;
}

function ftp_rawlist(mixed $ftp, string $directory, bool $recursive = false): array|false
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_rawlist");
    $_count = elephc_ftp_list($_handle, $recursive ? 2 : 1, $directory, strlen($directory));
    $_lines = __elephc_ftp_lines($_count);
    __elephc_ftp_warnings("ftp_rawlist");
    if ($_count < 0) {
        return false;
    }
    return $_lines;
}

function ftp_mlsd(mixed $ftp, string $directory): array|false
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_mlsd");
    $_count = elephc_ftp_list($_handle, 3, $directory, strlen($directory));
    $_lines = __elephc_ftp_lines($_count);
    __elephc_ftp_warnings("ftp_mlsd");
    if ($_count < 0) {
        return false;
    }
    $_entries = [];
    foreach ($_lines as $_line) {
        $_entry = __elephc_ftp_mlsd_line($_line);
        if (is_array($_entry)) {
            $_entries[] = $_entry;
        }
    }
    return $_entries;
}

function ftp_systype(mixed $ftp): string|false
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_systype");
    return __elephc_ftp_string_result($_handle, "ftp_systype", elephc_ftp_systype($_handle));
}

function ftp_fget(mixed $ftp, $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool
{
    __elephc_ftp_connection($ftp, "ftp_fget");
    __elephc_ftp_stream($stream, "ftp_fget", 2);
    $_handle = __elephc_ftp_handle($ftp, "ftp_fget");
    __elephc_ftp_mode($mode, "ftp_fget");
    $_offset = __elephc_ftp_seek_download($_handle, $stream, $offset);
    $_done = __elephc_ftp_download($_handle, "ftp_fget", $stream, $remote_filename, $mode, $_offset);
    if (!$_done) {
        __elephc_ftp_reply_warning($_handle, "ftp_fget");
    }
    return $_done;
}

function ftp_nb_fget(mixed $ftp, $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int|false
{
    __elephc_ftp_connection($ftp, "ftp_nb_fget");
    __elephc_ftp_stream($stream, "ftp_nb_fget", 2);
    $_session = __elephc_ftp_live_session($ftp, "ftp_nb_fget");
    $_handle = $_session->handle;
    __elephc_ftp_mode($mode, "ftp_nb_fget");
    $_offset = __elephc_ftp_seek_download($_handle, $stream, $offset);
    if (__elephc_ftp_nb_busy($_handle, "ftp_nb_fget")) {
        return false;
    }
    $_session->direction = false;
    $_session->closestream = false;
    $_status = __elephc_ftp_nb_download($_session, "ftp_nb_fget", $stream, $remote_filename, $mode, $_offset);
    if ($_status === FTP_FAILED) {
        __elephc_ftp_reply_warning($_handle, "ftp_nb_fget");
    }
    return $_status;
}

function ftp_pasv(mixed $ftp, bool $enable): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_pasv");
    $_status = elephc_ftp_pasv($_handle, $enable ? 1 : 0);
    __elephc_ftp_warnings("ftp_pasv");
    return $_status === 1;
}

function ftp_get(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool
{
    __elephc_ftp_connection($ftp, "ftp_get");
    __elephc_ftp_path($local_filename, "ftp_get", 2, "local_filename");
    __elephc_ftp_path($remote_filename, "ftp_get", 3, "remote_filename");
    $_handle = __elephc_ftp_handle($ftp, "ftp_get");
    __elephc_ftp_mode($mode, "ftp_get");
    $_opened = __elephc_ftp_open_download($_handle, "ftp_get", $local_filename, $mode, $offset);
    $_stream = $_opened[0];
    $_offset = (int) $_opened[1];
    if (!is_resource($_stream)) {
        __elephc_builtin_warning("ftp_get(): Error opening " . $local_filename);
        return false;
    }
    $_done = false;
    $_failed = false;
    try {
        $_done = __elephc_ftp_download($_handle, "ftp_get", $_stream, $remote_filename, $mode, $_offset);
        $_failed = !$_done;
    } finally {
        __elephc_ftp_finish_local_transfer($_stream, $_handle, "ftp_get", $_failed, !$_done ? $local_filename : null, false);
    }
    return $_done;
}

function ftp_nb_get(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int|false
{
    $_session = __elephc_ftp_live_session($ftp, "ftp_nb_get");
    $_handle = $_session->handle;
    if (__elephc_ftp_nb_busy($_handle, "ftp_nb_get")) {
        return false;
    }
    __elephc_ftp_mode($mode, "ftp_nb_get");
    $_opened = __elephc_ftp_open_download($_handle, "ftp_nb_get", $local_filename, $mode, $offset);
    $_stream = $_opened[0];
    $_offset = (int) $_opened[1];
    if (!is_resource($_stream)) {
        __elephc_builtin_warning("ftp_nb_get(): Error opening " . $local_filename);
        return false;
    }
    $_session->direction = false;
    $_session->closestream = true;
    $_status = FTP_FAILED;
    $_failed = false;
    try {
        $_status = __elephc_ftp_nb_download($_session, "ftp_nb_get", $_stream, $remote_filename, $mode, $_offset);
        $_failed = $_status === FTP_FAILED;
    } finally {
        if ($_status !== FTP_MOREDATA) {
            $_session->stream = null;
            __elephc_ftp_finish_local_transfer($_stream, $_handle, "ftp_nb_get", $_failed, $_status === FTP_FAILED ? $local_filename : null, false);
        }
    }
    return $_status;
}

function ftp_nb_continue(mixed $ftp): int
{
    $_session = __elephc_ftp_live_session($ftp, "ftp_nb_continue");
    $_handle = $_session->handle;
    if (elephc_ftp_state($_handle, 1) !== 1) {
        __elephc_builtin_warning("ftp_nb_continue(): No non-blocking transfer to continue");
        return FTP_FAILED;
    }
    $_status = FTP_FAILED;
    $_failed = false;
    try {
        if ($_session->direction) {
            $_status = __elephc_ftp_nb_write($_session, "ftp_nb_continue");
        } else {
            $_status = __elephc_ftp_nb_read($_session, "ftp_nb_continue");
        }
        $_failed = $_status === FTP_FAILED;
    } finally {
        if ($_status !== FTP_MOREDATA) {
            $_stream = null;
            if ($_session->closestream) {
                $_stream = $_session->stream;
                $_session->stream = null;
            }
            __elephc_ftp_finish_local_transfer($_stream, $_handle, "ftp_nb_continue", $_failed, null, true);
        }
    }
    return $_status;
}

function ftp_fput(mixed $ftp, string $remote_filename, $stream, int $mode = FTP_BINARY, int $offset = 0): bool
{
    __elephc_ftp_connection($ftp, "ftp_fput");
    __elephc_ftp_stream($stream, "ftp_fput", 3);
    $_handle = __elephc_ftp_handle($ftp, "ftp_fput");
    __elephc_ftp_mode($mode, "ftp_fput");
    $_offset = __elephc_ftp_seek_upload($_handle, "ftp_fput", $stream, $remote_filename, $offset);
    $_done = false;
    try {
        $_done = __elephc_ftp_upload($_handle, "ftp_fput", false, $stream, $remote_filename, $mode, $_offset);
    } finally {
        if (!$_done) {
            __elephc_ftp_reply_warning($_handle, "ftp_fput");
        }
    }
    return $_done;
}

function ftp_nb_fput(mixed $ftp, string $remote_filename, $stream, int $mode = FTP_BINARY, int $offset = 0): int|false
{
    __elephc_ftp_connection($ftp, "ftp_nb_fput");
    __elephc_ftp_stream($stream, "ftp_nb_fput", 3);
    $_session = __elephc_ftp_live_session($ftp, "ftp_nb_fput");
    $_handle = $_session->handle;
    __elephc_ftp_mode($mode, "ftp_nb_fput");
    $_offset = __elephc_ftp_seek_upload($_handle, "ftp_nb_fput", $stream, $remote_filename, $offset);
    if (__elephc_ftp_nb_busy($_handle, "ftp_nb_fput")) {
        return false;
    }
    $_session->direction = true;
    $_session->closestream = false;
    $_status = FTP_FAILED;
    try {
        $_status = __elephc_ftp_nb_upload($_session, "ftp_nb_fput", $stream, $remote_filename, $mode, $_offset);
    } finally {
        if ($_status === FTP_FAILED) {
            __elephc_ftp_reply_warning($_handle, "ftp_nb_fput");
        }
    }
    return $_status;
}

function ftp_put(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): bool
{
    __elephc_ftp_connection($ftp, "ftp_put");
    __elephc_ftp_path($remote_filename, "ftp_put", 2, "remote_filename");
    __elephc_ftp_path($local_filename, "ftp_put", 3, "local_filename");
    $_handle = __elephc_ftp_handle($ftp, "ftp_put");
    __elephc_ftp_mode($mode, "ftp_put");
    $_stream = __elephc_ftp_open_local($local_filename, $mode === FTP_ASCII ? "rt" : "rb", "ftp_put");
    if (!is_resource($_stream)) {
        return false;
    }
    $_done = false;
    try {
        $_offset = __elephc_ftp_seek_upload($_handle, "ftp_put", $_stream, $remote_filename, $offset);
        $_done = __elephc_ftp_upload($_handle, "ftp_put", false, $_stream, $remote_filename, $mode, $_offset);
    } finally {
        __elephc_ftp_finish_local_transfer($_stream, $_handle, "ftp_put", !$_done, null, false);
    }
    return $_done;
}

function ftp_append(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY): bool
{
    __elephc_ftp_connection($ftp, "ftp_append");
    __elephc_ftp_path($remote_filename, "ftp_append", 2, "remote_filename");
    __elephc_ftp_path($local_filename, "ftp_append", 3, "local_filename");
    $_handle = __elephc_ftp_handle($ftp, "ftp_append");
    __elephc_ftp_mode($mode, "ftp_append");
    $_stream = __elephc_ftp_open_local($local_filename, $mode === FTP_ASCII ? "rt" : "rb", "ftp_append");
    if (!is_resource($_stream)) {
        return false;
    }
    $_done = false;
    try {
        $_done = __elephc_ftp_upload($_handle, "ftp_append", true, $_stream, $remote_filename, $mode, 0);
    } finally {
        __elephc_ftp_finish_local_transfer($_stream, $_handle, "ftp_append", !$_done, null, false);
    }
    return $_done;
}

function ftp_nb_put(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): int|false
{
    __elephc_ftp_connection($ftp, "ftp_nb_put");
    __elephc_ftp_path($remote_filename, "ftp_nb_put", 2, "remote_filename");
    __elephc_ftp_path($local_filename, "ftp_nb_put", 3, "local_filename");
    $_session = __elephc_ftp_live_session($ftp, "ftp_nb_put");
    $_handle = $_session->handle;
    __elephc_ftp_mode($mode, "ftp_nb_put");
    $_stream = __elephc_ftp_open_local($local_filename, $mode === FTP_ASCII ? "rt" : "rb", "ftp_nb_put");
    if (!is_resource($_stream)) {
        return false;
    }
    $_status = FTP_FAILED;
    $_started = false;
    try {
        $_offset = __elephc_ftp_seek_upload($_handle, "ftp_nb_put", $_stream, $remote_filename, $offset);
        if (__elephc_ftp_nb_busy($_handle, "ftp_nb_put")) {
            return false;
        }
        $_session->direction = true;
        $_session->closestream = true;
        $_started = true;
        $_status = __elephc_ftp_nb_upload($_session, "ftp_nb_put", $_stream, $remote_filename, $mode, $_offset);
    } finally {
        if (!$_started) {
            fclose($_stream);
        } elseif ($_status !== FTP_MOREDATA) {
            $_session->stream = null;
            __elephc_ftp_finish_local_transfer($_stream, $_handle, "ftp_nb_put", $_status === FTP_FAILED, null, true);
        }
    }
    return $_status;
}

function ftp_size(mixed $ftp, string $filename): int
{
    __elephc_ftp_connection($ftp, "ftp_size");
    __elephc_ftp_path($filename, "ftp_size", 2, "filename");
    $_handle = __elephc_ftp_handle($ftp, "ftp_size");
    $_size = elephc_ftp_size($_handle, $filename, strlen($filename));
    __elephc_ftp_warnings("ftp_size");
    return $_size;
}

function ftp_mdtm(mixed $ftp, string $filename): int
{
    __elephc_ftp_connection($ftp, "ftp_mdtm");
    __elephc_ftp_path($filename, "ftp_mdtm", 2, "filename");
    $_handle = __elephc_ftp_handle($ftp, "ftp_mdtm");
    $_time = elephc_ftp_mdtm($_handle, $filename, strlen($filename));
    __elephc_ftp_warnings("ftp_mdtm");
    return $_time;
}

function ftp_rename(mixed $ftp, string $from, string $to): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_rename");
    return __elephc_ftp_result($_handle, "ftp_rename", elephc_ftp_rename($_handle, $from, strlen($from), $to, strlen($to)));
}

function ftp_delete(mixed $ftp, string $filename): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_delete");
    return __elephc_ftp_result($_handle, "ftp_delete", elephc_ftp_delete($_handle, $filename, strlen($filename)));
}

function ftp_site(mixed $ftp, string $command): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_site");
    return __elephc_ftp_result($_handle, "ftp_site", elephc_ftp_site($_handle, $command, strlen($command)));
}

function ftp_close(mixed $ftp): bool
{
    return __elephc_ftp_shutdown($ftp, "ftp_close");
}

function ftp_quit(mixed $ftp): bool
{
    return __elephc_ftp_shutdown($ftp, "ftp_quit");
}

function ftp_set_option(mixed $ftp, int $option, $value): bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_set_option");
    if ($option === FTP_TIMEOUT_SEC) {
        if (!is_int($value)) {
            throw new TypeError('ftp_set_option(): Argument #3 ($value) must be of type int for the FTP_TIMEOUT_SEC option, ' . __elephc_ftp_type_name($value) . ' given');
        }
        if ($value <= 0) {
            throw new ValueError('ftp_set_option(): Argument #3 ($value) must be greater than 0 for the FTP_TIMEOUT_SEC option');
        }
        if (PHP_VERSION_ID >= 80400 && $value >= 18446744073709) {
            throw new ValueError('ftp_set_option(): Argument #3 ($value) must be less than 18446744073709 for the FTP_TIMEOUT_SEC option');
        }
        elephc_ftp_set_option($_handle, 2, $value);
        return true;
    }
    if ($option === FTP_AUTOSEEK) {
        if (!is_bool($value)) {
            throw new TypeError('ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_AUTOSEEK option, ' . __elephc_ftp_type_name($value) . ' given');
        }
        elephc_ftp_set_option($_handle, 3, $value ? 1 : 0);
        return true;
    }
    if ($option === FTP_USEPASVADDRESS) {
        if (!is_bool($value)) {
            throw new TypeError('ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_USEPASVADDRESS option, ' . __elephc_ftp_type_name($value) . ' given');
        }
        elephc_ftp_set_option($_handle, 4, $value ? 1 : 0);
        return true;
    }
    throw new ValueError('ftp_set_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS');
}

function ftp_get_option(mixed $ftp, int $option): int|bool
{
    $_handle = __elephc_ftp_handle($ftp, "ftp_get_option");
    if ($option === FTP_TIMEOUT_SEC) {
        return elephc_ftp_state($_handle, 2);
    }
    if ($option === FTP_AUTOSEEK) {
        return elephc_ftp_state($_handle, 3) === 1;
    }
    if ($option === FTP_USEPASVADDRESS) {
        return elephc_ftp_state($_handle, 4) === 1;
    }
    throw new ValueError('ftp_get_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS');
}
"##;
