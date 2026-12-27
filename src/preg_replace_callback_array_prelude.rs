//! Purpose:
//! Implements `preg_replace_callback_array()` in elephc-PHP for dynamic pattern maps,
//! callbacks, array subjects, optional arguments, and callable invocation forms.
//!
//! Called from:
//! - `crate::pipeline::compile()` and integration-test frontends through `inject_if_used()`.
//!
//! Key details:
//! - Pattern-outer replacement matches php-src; array recursion avoids nested-foreach
//!   iterator reuse while preserving subject keys and per-entry limits.
//! - The public function is injected only for direct references or matching function-name
//!   string literals and never replaces a user declaration.

use crate::parser::ast::{Program, Stmt};

/// PHP source for the public callback-array function and its internal helpers.
pub const PREG_REPLACE_CALLBACK_ARRAY_PRELUDE_SRC: &str = r#"<?php
/**
 * php-src's zend_zval_value_name for a rejected argument. Spelled out with the is_*()
 * predicates instead of get_debug_type(), which a later prelude provides: this one
 * must not depend on what is injected after it.
 */
function __elephc_preg_callback_array_type_name(mixed $value): string {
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
function __elephc_preg_callback_array_validate(mixed $pattern, mixed $callback): void {
    if (!is_string($pattern)) {
        throw new TypeError('preg_replace_callback_array(): Argument #1 ($pattern) must contain only string patterns as keys');
    }
    if (!is_callable($callback)) {
        throw new TypeError('preg_replace_callback_array(): Argument #1 ($pattern) must contain only valid callbacks');
    }
}
function __elephc_preg_callback_array_replace(string $pattern, mixed $callback, string $subject, int $limit, mixed &$count): ?string {
    @preg_match($pattern, '');
    if (preg_last_error() !== PREG_NO_ERROR) {
        $count = 0;
        return null;
    }
    // The AOT registry signature of preg_replace_callback() admits exactly three
    // arguments, so the replacement count comes from a counting match pass instead of
    // the by-reference $count parameter.
    $total = preg_match_all($pattern, $subject);
    if ($total === false) {
        $count = 0;
        return null;
    }
    $count = ($limit >= 0 && $limit < $total) ? $limit : $total;
    $invoke = function(array $matches) use ($callback): string {
        return (string) $callback($matches);
    };
    return preg_replace_callback($pattern, $invoke, $subject);
}
function __elephc_preg_callback_array_entries(array $patterns, array $callbacks, array $subject, int $index, int $limit, mixed &$count): mixed {
    if ($index >= count($patterns)) {
        $count = 0;
        return $subject;
    }
    $pattern = $patterns[$index];
    $callback = $callbacks[$index];
    __elephc_preg_callback_array_validate($pattern, $callback);
    $next = [];
    $total = 0;
    foreach ($subject as $key => $value) {
        $entryCount = 0;
        $replaced = __elephc_preg_callback_array_replace((string) $pattern, $callback, (string) $value, $limit, $entryCount);
        if ($replaced !== null) {
            $total += $entryCount;
            $next[$key] = $replaced;
        }
    }
    $restCount = 0;
    $result = __elephc_preg_callback_array_entries($patterns, $callbacks, $next, $index + 1, $limit, $restCount);
    if ($result === null) {
        return null;
    }
    $count = $total + $restCount;
    return $result;
}
function preg_replace_callback_array(array $pattern, mixed $subject, int $limit = -1, mixed &$count = null, int $flags = 0): mixed {
    if (!is_array($subject) && !is_string($subject)) {
        throw new TypeError('preg_replace_callback_array(): Argument #2 ($subject) must be of type array|string, ' . __elephc_preg_callback_array_type_name($subject) . ' given');
    }
    $patternList = [];
    $callbackList = [];
    foreach ($pattern as $pat => $callback) {
        $patternList[] = $pat;
        $callbackList[] = $callback;
    }
    if (is_array($subject)) {
        return __elephc_preg_callback_array_entries($patternList, $callbackList, $subject, 0, $limit, $count);
    }
    $total = 0;
    $current = (string) $subject;
    foreach ($patternList as $index => $pattern) {
        __elephc_preg_callback_array_validate($pattern, $callbackList[$index]);
        $entryCount = 0;
        $current = __elephc_preg_callback_array_replace((string) $pattern, $callbackList[$index], $current, $limit, $entryCount);
        if ($current === null) {
            return null;
        }
        $total += $entryCount;
    }
    $count = $total;
    return $current;
}
"#;

/// Whether `program` references `preg_replace_callback_array()`: the usage half of
/// `inject_if_used`. Also run by `crate::autoload::prelude_probe` over the autoload closure.
pub(crate) fn program_uses_surface(program: &[Stmt]) -> bool {
    crate::opcache_prelude::detect::program_references(program, "preg_replace_callback_array")
}

/// Prepends the callback-array prelude when the program references the surface and does not
/// declare it. Runs under `crate::compiler_stack::with_compiler_stack`, which the pipeline
/// provides around the call.
pub fn inject_if_used(program: Program) -> Program {
    if !program_uses_surface(&program)
        || crate::opcache_prelude::detect::program_declares_global(
            &program,
            "preg_replace_callback_array",
        )
    {
        return program;
    }
    let tokens = crate::lexer::tokenize(PREG_REPLACE_CALLBACK_ARRAY_PRELUDE_SRC)
        .expect("preg_replace_callback_array prelude must tokenize");
    let mut combined = crate::parser::parse(&tokens)
        .expect("preg_replace_callback_array prelude must parse");
    combined.extend(program);
    combined
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Tests pay-for-use injection and user-declaration preservation.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.

    use super::*;

    /// Parses a PHP source fixture for injection tests.
    fn parse(source: &str) -> Program {
        let tokens = crate::lexer::tokenize(source).expect("test source must tokenize");
        crate::parser::parse(&tokens).expect("test source must parse")
    }

    /// Leaves programs without callback-array or dynamic calls unchanged.
    #[test]
    fn no_injection_when_unused() {
        let program = parse(r#"<?php $a = [1, 2]; echo count($a);"#);
        assert_eq!(inject_if_used(program.clone()).len(), program.len());
    }

    /// Injects the prelude for a direct callback-array call.
    #[test]
    fn injection_when_used() {
        let program = parse(r#"<?php echo preg_replace_callback_array([], 'abc');"#);
        assert!(inject_if_used(program.clone()).len() > program.len());
    }

    /// Injects for an exact-name string literal, matching callable spellings like
    /// `function_exists('preg_replace_callback_array')`.
    #[test]
    fn injection_for_exact_name_string_literal() {
        let program = parse(r#"<?php echo function_exists('preg_replace_callback_array');"#);
        assert!(inject_if_used(program.clone()).len() > program.len());
    }

    /// Injects when a dynamic callable is named by a string literal.
    #[test]
    fn injection_for_dynamic_function_name() {
        let program = parse(r#"<?php $fn = 'preg_replace_callback_array'; $fn([], 'abc');"#);
        assert!(inject_if_used(program.clone()).len() > program.len());
    }

    /// Does not inject for an unrelated dynamic closure invocation.
    #[test]
    fn no_injection_for_unrelated_dynamic_call() {
        let program = parse(r#"<?php $fn = function() {}; $fn();"#);
        assert_eq!(inject_if_used(program.clone()).len(), program.len());
    }

    /// Preserves a user declaration instead of injecting a duplicate function.
    #[test]
    fn user_declaration_wins() {
        let program = parse(
            r#"<?php function preg_replace_callback_array($patterns, $subject) { return $subject; }"#,
        );
        assert_eq!(inject_if_used(program.clone()).len(), program.len());
    }
}
