<?php
extern "elephc_tokenizer" {
    function elephc_tokenizer_scan(string $source, int $len, int $flags): ptr;
    function elephc_tokenizer_count(ptr $scan): int;
    function elephc_tokenizer_field(ptr $scan, int $index, int $field): int;
    function elephc_tokenizer_error(ptr $scan): string;
    function elephc_tokenizer_error_line(ptr $scan): int;
    function elephc_tokenizer_warning_count(ptr $scan): int;
    function elephc_tokenizer_warning_message(ptr $scan, int $index): string;
    function elephc_tokenizer_warning_line(ptr $scan, int $index): int;
    function elephc_tokenizer_warning_pos(ptr $scan, int $index): int;
    function elephc_tokenizer_warning_severity(ptr $scan, int $index): int;
    function elephc_tokenizer_release(ptr $scan): void;
    function elephc_tokenizer_name(int $id): string;
}

function __elephc_tokenizer_memory_limit(): int {
__ELEPHC_TOKENIZER_MEMORY_LIMIT_BODY__
}

function token_get_all(string $code, int $flags = 0): array {
    $scan = elephc_tokenizer_scan($code, strlen($code), $flags);
    try {
        $count = elephc_tokenizer_count($scan);
        if ($count < 0) {
            // PHP emits the warnings that precede a parse failure before throwing.
            $warningCount = elephc_tokenizer_warning_count($scan);
            for ($w = 0; $w < $warningCount; $w++) {
                $message = elephc_tokenizer_warning_message($scan, $w);
                if (elephc_tokenizer_warning_severity($scan, $w) === 2) {
                    __elephc_builtin_warning_at($message, elephc_tokenizer_warning_line($scan, $w));
                } else {
                    __elephc_builtin_deprecated_at($message, elephc_tokenizer_warning_line($scan, $w));
                }
            }
            $message = elephc_tokenizer_error($scan);
            // A nested __halt_compiler() is a CompileError. ParseError extends that class, so
            // catch (ParseError) must not observe it. The message is the only class selector.
            if ($message === '__HALT_COMPILER() can only be used from the outermost scope') {
                $error = new \CompileError($message);
            } else {
                $error = new \ParseError($message);
            }
            __elephc_tokenizer_error_location($error, elephc_tokenizer_error_line($scan));
            throw $error;
        }
        $limit = __elephc_tokenizer_memory_limit();
        // Approximation of PHP's token-array footprint: a flat per-token cost that covers the
        // array slot and one-character tokens. It is a guard, not an allocator.
        $need = strlen($code) + $count * 256;
        if ($limit >= 0 && $need > $limit) {
            $frames = debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS, 4);
            $origin = $frames[0] ?? [];
            foreach ($frames as $frame) {
                if (($frame['class'] ?? '') === 'PhpToken' && ($frame['function'] ?? '') === 'tokenize') {
                    $origin = $frame;
                    break;
                }
            }
            echo "Fatal error: Allowed memory size of ", $limit, " bytes exhausted (tried to allocate ", $need, " bytes) in ", ($origin['file'] ?? 'unknown'), " on line ", ($origin['line'] ?? 0), "\n";
            exit(255);
        }
        $warningCount = elephc_tokenizer_warning_count($scan);
        for ($w = 0; $w < $warningCount; $w++) {
            $message = elephc_tokenizer_warning_message($scan, $w);
            if (elephc_tokenizer_warning_severity($scan, $w) === 2) {
                __elephc_builtin_warning_at($message, elephc_tokenizer_warning_line($scan, $w));
            } else {
                __elephc_builtin_deprecated_at($message, elephc_tokenizer_warning_line($scan, $w));
            }
        }
        $result = [];
        for ($i = 0; $i < $count; $i++) {
            $id = elephc_tokenizer_field($scan, $i, 0);
            $pos = elephc_tokenizer_field($scan, $i, 1);
            $len = elephc_tokenizer_field($scan, $i, 2);
            $line = elephc_tokenizer_field($scan, $i, 3);
            $text = substr($code, $pos, $len);
            if ($id < 256) {
                $result[] = $text;
            } else {
                $result[] = [$id, $text, $line];
            }
        }
        return $result;
    } finally {
        elephc_tokenizer_release($scan);
    }
}

function token_name(int $id): string {
    return elephc_tokenizer_name($id);
}

class PhpToken implements \Stringable {
    public int $id;
    public string $text;
    public int $line;
    public int $pos;

    final public function __construct(int $id, string $text, int $line = -1, int $pos = -1) {
        $this->id = $id;
        $this->text = $text;
        $this->line = $line;
        $this->pos = $pos;
    }

    public function getTokenName(): ?string {
        $id = $this->id;
        if ($id < 256) { return chr($id); }
        $name = token_name($id);
        if ($name === "UNKNOWN") { return null; }
        return $name;
    }

    // Declared `mixed` so this prelude method can reproduce the internal
    // `Z_PARAM_ARRAY_OR_STR_OR_LONG` rejection of bool/float/null/object. A
    // userland union type would weakly coerce those values before the body ran.
    public function is(mixed $kind): bool {
        if (is_int($kind)) { return $this->id === $kind; }
        if (is_string($kind)) { return $this->text === $kind; }
        if (is_array($kind)) {
            foreach ($kind as $entry) {
                if (is_int($entry)) {
                    if ($this->id === $entry) { return true; }
                } elseif (is_string($entry)) {
                    if ($this->text === $entry) { return true; }
                } else {
                    throw new \TypeError('PhpToken::is(): Argument #1 ($kind) must only have elements of type string|int, ' . (is_object($entry) ? get_class($entry) : (is_bool($entry) ? ($entry ? "true" : "false") : str_replace("double", "float", strtolower(gettype($entry))))) . " given");
                }
            }
            return false;
        }
        throw new \TypeError('PhpToken::is(): Argument #1 ($kind) must be of type string|int|array, ' . (is_object($kind) ? get_class($kind) : (is_bool($kind) ? ($kind ? "true" : "false") : str_replace("double", "float", strtolower(gettype($kind))))) . " given");
    }

    public function isIgnorable(): bool {
        $id = $this->id;
        return $id === T_WHITESPACE || $id === T_COMMENT || $id === T_DOC_COMMENT || $id === T_OPEN_TAG;
    }

    public function __toString(): string { return $this->text; }

    public static function tokenize(string $code, int $flags = 0): array {
        $called = static::class;
        if (__elephc_class_is_abstract($called)) { throw new \Error("Cannot instantiate abstract class " . $called); }
        $tokens = token_get_all($code, $flags);
        $result = [];
        $line = 1;
        $pos = 0;
        foreach ($tokens as $token) {
            if (is_array($token)) {
                $id = (int)$token[0];
                $text = (string)$token[1];
                $line = (int)$token[2];
            } else {
                $text = (string)$token;
                $id = ord($text[strlen($text) - 1]);
            }
            $result[] = new static($id, $text, $line, $pos);
            $pos += strlen($text);
            $line += substr_count($text, "\n") + substr_count($text, "\r") - substr_count($text, "\r\n");
        }
        return $result;
    }
}
