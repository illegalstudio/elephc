//! Purpose:
//! The PHP form of the `ext/readline` prelude: the 13 `readline*` functions over the
//! `elephc_readline` bridge, kept as the parse-parity oracle for the built declarations
//! in `crate::readline_prelude::build` and as the readable reference for the PHP surface.
//!
//! Called from:
//! - `crate::readline_prelude::oracle_tests` and the transcription driver
//!   (`synthetic_class::transcribe::tests::dump_prelude_on_request`).
//!
//! Key details:
//! - NOT compiled into the prelude: `build.rs` carries the same declarations as AST.
//!   When this text changes, re-transcribe and update the builders, or the oracle fails.
//! - This file is PHP source under `cfg(test)`, not Rust builder code; the compiler
//!   itself never tokenizes it.
//! - Every public function mirrors its `PHP_FUNCTION` in php-src's `ext/readline/readline.c`
//!   for a GNU Readline build. The editor itself is the bridge; it never calls PHP, so
//!   the completion callback and the line handler run here, between bridge calls.
//! - An exception thrown by the completion callback does not interrupt the line: php-src
//!   leaves it pending while GNU Readline goes on (falling back to filename completion,
//!   and skipping the callback while the exception is pending), and it surfaces when
//!   `readline()` or `readline_callback_read_char()` returns. The pending exception is
//!   kept in a function-static slot for that.
//!   A line finished while that exception is pending does not reach the line handler,
//!   as php-src's `call_user_function()` refuses to run with an exception in flight.
//! - The registered callables are kept in function-static slots too: the surface has no
//!   object to hang them on.

/// The complete readline prelude as PHP source.
pub(super) const SRC: &str = r##"<?php

// -- elephc_readline bridge --
extern "elephc_readline" {
    function elephc_readline_out_ptr(): ptr;
    function elephc_readline_out_len(): int;
    function elephc_readline_begin(string $prompt, int $prompt_len): int;
    function elephc_readline_step(): int;
    function elephc_readline_line(): int;
    function elephc_readline_completion_word(): int;
    function elephc_readline_completion_start(): int;
    function elephc_readline_completion_end(): int;
    function elephc_readline_completion_add(string $candidate, int $candidate_len): int;
    function elephc_readline_completion_finish(int $is_array): int;
    function elephc_readline_set_completion_function(): int;
    function elephc_readline_add_history(string $line, int $line_len): int;
    function elephc_readline_clear_history(): int;
    function elephc_readline_history_count(): int;
    function elephc_readline_history_entry(int $index): int;
    function elephc_readline_read_history(string $path, int $path_len, int $has_path): int;
    function elephc_readline_write_history(string $path, int $path_len, int $has_path): int;
    function elephc_readline_info_int(int $code): int;
    function elephc_readline_info_string(int $code): int;
    function elephc_readline_info_set_int(int $code, int $value): int;
    function elephc_readline_info_set_string(int $code, string $value, int $value_len): int;
    function elephc_readline_callback_install(string $prompt, int $prompt_len): int;
    function elephc_readline_callback_read(): int;
    function elephc_readline_callback_after(): int;
    function elephc_readline_callback_remove(): int;
    function elephc_readline_callback_installed(): int;
    function elephc_readline_redisplay(): int;
    function elephc_readline_on_new_line(): int;
    function elephc_readline_exit_hook(): void;
}

/**
 * Copies $length bytes of the bridge's output buffer into a PHP string.
 */
function __elephc_readline_out(int $length): string
{
    if ($length <= 0) {
        return "";
    }
    return __elephc_ptr_read_string(elephc_readline_out_ptr(), $length);
}

/**
 * The callable registered with readline_completion_function(); $store replaces it.
 */
function __elephc_readline_completer(bool $store = false, mixed $callback = null): mixed
{
    static $completer = null;
    if ($store) {
        $completer = $callback;
    }
    return $completer;
}

/**
 * The line handler of readline_callback_handler_install(); null when none is installed.
 */
function __elephc_readline_handler(bool $store = false, mixed $callback = null): mixed
{
    static $handler = null;
    if ($store) {
        $handler = $callback;
    }
    return $handler;
}

/**
 * The exception a completion callback threw while a line was being edited.
 */
function __elephc_readline_pending(bool $store = false, mixed $error = null): mixed
{
    static $pending = null;
    if ($store) {
        $pending = $error;
    }
    return $pending;
}

/**
 * Throws the exception left pending by a completion callback, once the line is over.
 */
function __elephc_readline_rethrow(): void
{
    $_error = __elephc_readline_pending();
    if ($_error instanceof \Throwable) {
        __elephc_readline_pending(true, null);
        throw $_error;
    }
}

/**
 * Raises php-src's parameter-parsing TypeError for an argument that is not callable,
 * with the reason `zend_is_callable_error()` gives.
 */
function __elephc_readline_check_callable(mixed $callback, string $function, int $position): void
{
    if (is_callable($callback)) {
        return;
    }
    $_prefix = $function . "(): Argument #" . $position . " (\$callback) must be a valid callback, ";
    if (is_string($callback)) {
        $_split = strpos($callback, "::");
        if ($_split !== false) {
            $_class = substr($callback, 0, $_split);
            if (!is_a($_class, $_class, true)) {
                throw new \TypeError($_prefix . "class \"" . $_class . "\" not found");
            }
            throw new \TypeError($_prefix . "class " . $_class . " does not have a method \"" . substr($callback, $_split + 2) . "\"");
        }
        throw new \TypeError($_prefix . "function \"" . $callback . "\" not found or invalid function name");
    }
    if (!is_array($callback)) {
        throw new \TypeError($_prefix . "no array or string given");
    }
    if (count($callback) !== 2) {
        throw new \TypeError($_prefix . "array callback must have exactly two members");
    }
    if (!array_key_exists(0, $callback) || !array_key_exists(1, $callback)) {
        throw new \TypeError($_prefix . "no array or string given");
    }
    $_target = $callback[0];
    $_method = $callback[1];
    if (!is_string($_method)) {
        throw new \TypeError($_prefix . "second array member is not a valid method");
    }
    if (is_object($_target)) {
        $_class = get_class($_target);
    } elseif (is_string($_target)) {
        if (!is_a($_target, $_target, true)) {
            throw new \TypeError($_prefix . "class \"" . $_target . "\" not found");
        }
        $_class = $_target;
    } else {
        throw new \TypeError($_prefix . "first array member is not a valid class name or object");
    }
    throw new \TypeError($_prefix . "class " . $_class . " does not have a method \"" . $_method . "\"");
}

/**
 * Runs the completion callback for the word the bridge reports and hands its answer
 * back. Returns the bridge's next event.
 */
function __elephc_readline_complete(): int
{
    if (__elephc_readline_pending() !== null) {
        return elephc_readline_completion_finish(0);
    }
    $_callback = __elephc_readline_completer();
    $_word = __elephc_readline_out(elephc_readline_completion_word());
    $_start = elephc_readline_completion_start();
    $_end = elephc_readline_completion_end();
    try {
        $_matches = call_user_func($_callback, $_word, $_start, $_end);
        if (!is_array($_matches)) {
            return elephc_readline_completion_finish(0);
        }
        foreach ($_matches as $_match) {
            $_text = (string) $_match;
            elephc_readline_completion_add($_text, strlen($_text));
        }
    } catch (\Throwable $_error) {
        __elephc_readline_pending(true, $_error);
        return elephc_readline_completion_finish(0);
    }
    return elephc_readline_completion_finish(1);
}

/**
 * Reads a line from the user, with line editing, history and completion on a terminal.
 */
function readline(?string $prompt = null): string|false
{
    $_prompt = $prompt ?? "";
    elephc_readline_begin($_prompt, strlen($_prompt));
    $_event = elephc_readline_step();
    while ($_event !== 1 && $_event !== 2) {
        if ($_event === 3) {
            $_event = __elephc_readline_complete();
        } else {
            $_event = elephc_readline_step();
        }
    }
    __elephc_readline_rethrow();
    if ($_event === 2) {
        return false;
    }
    return __elephc_readline_out(elephc_readline_line());
}

/**
 * Gets or sets the line editor's internal variables.
 */
function readline_info(?string $var_name = null, $value = null): mixed
{
    if ($var_name === null) {
        return [
            "line_buffer" => __elephc_readline_out(elephc_readline_info_string(0)),
            "point" => elephc_readline_info_int(1),
            "end" => elephc_readline_info_int(2),
            "mark" => elephc_readline_info_int(3),
            "done" => elephc_readline_info_int(4),
            "pending_input" => elephc_readline_info_int(5),
            "prompt" => __elephc_readline_out(elephc_readline_info_string(6)),
            "terminal_name" => __elephc_readline_out(elephc_readline_info_string(7)),
            "completion_append_character" => __elephc_readline_out(elephc_readline_info_string(8)),
            "completion_suppress_append" => elephc_readline_info_int(9) !== 0,
            "erase_empty_line" => elephc_readline_info_int(10),
            "library_version" => __elephc_readline_out(elephc_readline_info_string(11)),
            "readline_name" => __elephc_readline_out(elephc_readline_info_string(12)),
            "attempted_completion_over" => elephc_readline_info_int(13),
        ];
    }
    $_key = strtolower($var_name);
    if ($_key === "line_buffer" || $_key === "readline_name" || $_key === "completion_append_character") {
        $_code = $_key === "line_buffer" ? 0 : ($_key === "readline_name" ? 12 : 8);
        $_old_text = __elephc_readline_out(elephc_readline_info_string($_code));
        if ($value !== null) {
            $_text = (string) $value;
            elephc_readline_info_set_string($_code, $_text, strlen($_text));
        }
        return $_old_text;
    }
    if ($_key === "done" || $_key === "erase_empty_line" || $_key === "attempted_completion_over") {
        $_code = $_key === "done" ? 4 : ($_key === "erase_empty_line" ? 10 : 13);
        $_old_number = elephc_readline_info_int($_code);
        if ($value !== null) {
            elephc_readline_info_set_int($_code, (int) $value);
        }
        return $_old_number;
    }
    if ($_key === "pending_input") {
        $_old_number = elephc_readline_info_int(5);
        if ($value !== null) {
            $_text = (string) $value;
            elephc_readline_info_set_string(5, $_text, strlen($_text));
        }
        return $_old_number;
    }
    if ($_key === "completion_suppress_append") {
        $_old_flag = elephc_readline_info_int(9) !== 0;
        if ($value !== null) {
            elephc_readline_info_set_int(9, $value ? 1 : 0);
        }
        return $_old_flag;
    }
    if ($_key === "point") {
        return elephc_readline_info_int(1);
    }
    if ($_key === "end") {
        return elephc_readline_info_int(2);
    }
    if ($_key === "mark") {
        return elephc_readline_info_int(3);
    }
    if ($_key === "prompt") {
        return __elephc_readline_out(elephc_readline_info_string(6));
    }
    if ($_key === "terminal_name") {
        return __elephc_readline_out(elephc_readline_info_string(7));
    }
    if ($_key === "library_version") {
        return __elephc_readline_out(elephc_readline_info_string(11));
    }
    return null;
}

/**
 * Adds a line to the history list.
 */
function readline_add_history(string $prompt): bool
{
    elephc_readline_add_history($prompt, strlen($prompt));
    return true;
}

/**
 * Removes every entry from the history list.
 */
function readline_clear_history(): bool
{
    elephc_readline_clear_history();
    return true;
}

/**
 * Returns the history list.
 */
function readline_list_history(): array
{
    $_list = [];
    $_count = elephc_readline_history_count();
    for ($_index = 0; $_index < $_count; $_index++) {
        $_list[] = __elephc_readline_out(elephc_readline_history_entry($_index));
    }
    return $_list;
}

/**
 * Appends the lines of a history file (default ~/.history) to the history list.
 */
function readline_read_history(?string $filename = null): bool
{
    if ($filename === null) {
        return elephc_readline_read_history("", 0, 0) === 1;
    }
    if (str_contains($filename, "\0")) {
        throw new \ValueError("readline_read_history(): Argument #1 (\$filename) must not contain any null bytes");
    }
    return elephc_readline_read_history($filename, strlen($filename), 1) === 1;
}

/**
 * Writes the history list to a file (default ~/.history).
 */
function readline_write_history(?string $filename = null): bool
{
    if ($filename === null) {
        return elephc_readline_write_history("", 0, 0) === 1;
    }
    if (str_contains($filename, "\0")) {
        throw new \ValueError("readline_write_history(): Argument #1 (\$filename) must not contain any null bytes");
    }
    return elephc_readline_write_history($filename, strlen($filename), 1) === 1;
}

/**
 * Registers the function that returns completion candidates.
 */
function readline_completion_function(mixed $callback): bool
{
    __elephc_readline_check_callable($callback, "readline_completion_function", 1);
    __elephc_readline_completer(true, $callback);
    elephc_readline_set_completion_function();
    return true;
}

/**
 * Starts reading a line character by character and calls $callback with each line.
 */
function readline_callback_handler_install(string $prompt, mixed $callback): bool
{
    __elephc_readline_check_callable($callback, "readline_callback_handler_install", 2);
    __elephc_readline_handler(true, $callback);
    elephc_readline_callback_install($prompt, strlen($prompt));
    return true;
}

/**
 * Reads one character for the callback interface and calls the handler when a line is
 * complete (with null at end of input).
 */
function readline_callback_read_char(): void
{
    if (__elephc_readline_handler() === null) {
        return;
    }
    $_event = elephc_readline_callback_read();
    while ($_event === 3) {
        $_event = __elephc_readline_complete();
    }
    if ($_event === 1 || $_event === 2) {
        $_line = $_event === 1 ? __elephc_readline_out(elephc_readline_line()) : null;
        if (__elephc_readline_pending() === null) {
            try {
                call_user_func(__elephc_readline_handler(), $_line);
            } finally {
                elephc_readline_callback_after();
            }
        } else {
            elephc_readline_callback_after();
        }
    }
    __elephc_readline_rethrow();
}

/**
 * Removes the line handler and restores the terminal.
 */
function readline_callback_handler_remove(): bool
{
    if (__elephc_readline_handler() === null) {
        return false;
    }
    elephc_readline_callback_remove();
    __elephc_readline_handler(true, null);
    return true;
}

/**
 * Redraws the prompt and the line being edited.
 */
function readline_redisplay(): void
{
    elephc_readline_redisplay();
}

/**
 * Tells the line editor that the cursor has moved to a new line.
 */
function readline_on_new_line(): void
{
    elephc_readline_on_new_line();
}
"##;
