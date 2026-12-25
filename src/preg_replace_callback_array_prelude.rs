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

use crate::parser::ast::{Program, Stmt, StmtKind};

/// PHP source for the public callback-array function and its internal helpers.
pub const PREG_REPLACE_CALLBACK_ARRAY_PRELUDE_SRC: &str = r#"<?php
function __elephc_preg_callback_array_validate(mixed $pattern, mixed $callback): void {
    if (!is_string($pattern)) {
        throw new TypeError('preg_replace_callback_array(): Argument #1 ($pattern) must contain only string patterns as keys');
    }
    if (!is_callable($callback)) {
        throw new TypeError('preg_replace_callback_array(): Argument #1 ($pattern) must contain only valid callbacks');
    }
}
function __elephc_preg_callback_array_replace(string $pattern, mixed $callback, string $subject, int $limit, mixed &$count, int $flags): ?string {
    @preg_match($pattern, '');
    if (preg_last_error() !== PREG_NO_ERROR) {
        return null;
    }
    $invoke = function(array $matches) use ($callback): string {
        return (string) $callback($matches);
    };
    return preg_replace_callback($pattern, $invoke, $subject, $limit, $count, $flags);
}
function __elephc_preg_callback_array_entries(array $patterns, array $callbacks, array $subject, int $index, int $limit, mixed &$count, int $flags): mixed {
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
        $replaced = __elephc_preg_callback_array_replace((string) $pattern, $callback, (string) $value, $limit, $entryCount, $flags);
        if ($replaced !== null) {
            $total += $entryCount;
            $next[$key] = $replaced;
        }
    }
    $restCount = 0;
    $result = __elephc_preg_callback_array_entries($patterns, $callbacks, $next, $index + 1, $limit, $restCount, $flags);
    if ($result === null) {
        return null;
    }
    $count = $total + $restCount;
    return $result;
}
function preg_replace_callback_array(array $patterns, mixed $subject, int $limit = -1, mixed &$count = null, int $flags = 0): mixed {
    if (!is_array($subject) && !is_string($subject)) {
        throw new TypeError('preg_replace_callback_array(): Argument #2 ($subject) must be of type array|string, ' . get_debug_type($subject) . ' given');
    }
    $patternList = [];
    $callbackList = [];
    foreach ($patterns as $pattern => $callback) {
        $patternList[] = $pattern;
        $callbackList[] = $callback;
    }
    if (is_array($subject)) {
        return __elephc_preg_callback_array_entries($patternList, $callbackList, $subject, 0, $limit, $count, $flags);
    }
    $total = 0;
    $current = (string) $subject;
    foreach ($patternList as $index => $pattern) {
        __elephc_preg_callback_array_validate($pattern, $callbackList[$index]);
        $entryCount = 0;
        $current = __elephc_preg_callback_array_replace((string) $pattern, $callbackList[$index], $current, $limit, $entryCount, $flags);
        if ($current === null) {
            return null;
        }
        $total += $entryCount;
    }
    $count = $total;
    return $current;
}
"#;

/// Returns whether a statement tree declares the public function being injected.
fn declares_public_function(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::FunctionDecl { name, .. } => {
            name.eq_ignore_ascii_case("preg_replace_callback_array")
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => body.iter().any(declares_public_function),
        _ => false,
    }
}

/// Prepends the callback-array prelude for direct or function-name-literal usage.
pub fn inject_if_used(program: Program) -> Program {
    let usage = crate::ast_usage::collect(&program);
    if (!usage.references("preg_replace_callback_array")
        && !(usage.dynamic_function_call
            && usage.references_string_literal("preg_replace_callback_array")))
        || program.iter().any(declares_public_function)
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

    /// Does not inject for function-name data that is never invoked.
    #[test]
    fn no_injection_for_string_data() {
        let program = parse(r#"<?php echo 'preg_replace_callback_array';"#);
        assert_eq!(inject_if_used(program.clone()).len(), program.len());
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
