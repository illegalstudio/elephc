//! Purpose:
//! Injects `preg_quote()` and `preg_filter()` as declared PHP functions.
//!
//! Called from:
//! - `crate::pipeline::compile()` through `inject_if_used()`.
//!
//! Key details:
//! - `preg_quote()` follows php-src: metacharacters, the optional delimiter, and NUL
//!   (`\000`) are escaped.
//! - `preg_filter()` follows php-src's `preg_replace_common` with `is_filter = true`:
//!   non-matching subjects are dropped (null for a string subject, omitted keys for an
//!   array subject). The AOT registry signature of `preg_replace()` admits exactly three
//!   arguments, so the replacement count comes from a `preg_match_all()` pass instead of
//!   the by-reference `$count` parameter.
//! - The public functions are injected only for direct references or matching function-name
//!   string literals and never replace a user declaration.

use crate::parser::ast::{Program, Stmt};

/// PHP source for the public functions and their internal helpers.
pub const PREG_QUOTE_FILTER_PRELUDE_SRC: &str = r#"<?php
function preg_quote(string $str, ?string $delimiter = null): string {
    $special = '.\\+*?[^]$(){}!=<>|:-#';
    $delim = ($delimiter === null || $delimiter === '') ? null : $delimiter[0];
    $result = '';
    $length = strlen($str);
    for ($i = 0; $i < $length; $i++) {
        $ch = $str[$i];
        if ($ch === "\0") {
            $result .= '\\000';
            continue;
        }
        if (strpos($special, $ch) !== false || ($delim !== null && $ch === $delim)) {
            $result .= '\\';
        }
        $result .= $ch;
    }
    return $result;
}
function __elephc_preg_filter_apply(array|string $pattern, array|string $replacement, string $subject, int $limit, ?int &$matched): ?string {
    $patterns = is_array($pattern) ? array_values($pattern) : [$pattern];
    $replacements = is_array($replacement) ? array_values($replacement) : null;
    $total = 0;
    $current = $subject;
    foreach ($patterns as $index => $pat) {
        $rep = $replacements !== null ? ($replacements[$index] ?? '') : $replacement;
        $found = preg_match_all($pat, $current);
        if ($found === false) {
            $matched = 0;
            return null;
        }
        $total += ($limit >= 0 && $limit < $found) ? $limit : $found;
        $current = preg_replace($pat, $rep, $current);
        if ($current === null) {
            $matched = 0;
            return null;
        }
    }
    $matched = $total;
    return $current;
}
function preg_filter(array|string $pattern, array|string $replacement, array|string $subject, int $limit = -1, mixed &$count = null): array|string|null {
    if (is_array($replacement) && !is_array($pattern)) {
        throw new TypeError('preg_filter(): Argument #1 ($pattern) must be of type array when argument #2 ($replacement) is an array, string given');
    }
    if (is_array($subject)) {
        $result = [];
        $total = 0;
        foreach ($subject as $key => $value) {
            $entryMatched = 0;
            $replaced = __elephc_preg_filter_apply($pattern, $replacement, (string) $value, $limit, $entryMatched);
            if ($replaced !== null && $entryMatched > 0) {
                $total += $entryMatched;
                $result[$key] = $replaced;
            }
        }
        $count = $total;
        return $result;
    }
    $matched = 0;
    $result = __elephc_preg_filter_apply($pattern, $replacement, (string) $subject, $limit, $matched);
    $count = $matched;
    if ($result === null || $matched === 0) {
        return null;
    }
    return $result;
}
"#;

/// Whether `program` references `preg_quote()` or `preg_filter()`.
pub(crate) fn program_uses_surface(program: &[Stmt]) -> bool {
    crate::opcache_prelude::detect::program_references(program, "preg_quote")
        || crate::opcache_prelude::detect::program_references(program, "preg_filter")
}

/// Whether `program` declares either public function globally.
fn program_declares_any(program: &[Stmt]) -> bool {
    crate::opcache_prelude::detect::program_declares_global(program, "preg_quote")
        || crate::opcache_prelude::detect::program_declares_global(program, "preg_filter")
}

/// Prepends the prelude when the program references either function and does not declare it.
/// Runs under `crate::compiler_stack::with_compiler_stack`, which the pipeline provides.
pub fn inject_if_used(program: Program) -> Program {
    if !program_uses_surface(&program) || program_declares_any(&program) {
        return program;
    }
    let tokens = crate::lexer::tokenize(PREG_QUOTE_FILTER_PRELUDE_SRC)
        .expect("preg_quote/preg_filter prelude must tokenize");
    let mut combined = crate::parser::parse(&tokens).expect("preg_quote/preg_filter prelude must parse");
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

    /// Leaves programs without preg_quote/preg_filter calls unchanged.
    #[test]
    fn no_injection_when_unused() {
        let program = parse(r#"<?php $a = [1, 2]; echo count($a);"#);
        assert_eq!(inject_if_used(program.clone()).len(), program.len());
    }

    /// Injects the prelude for a direct preg_quote() call.
    #[test]
    fn injection_when_preg_quote_used() {
        let program = parse(r#"<?php echo preg_quote('a.b');"#);
        assert!(inject_if_used(program.clone()).len() > program.len());
    }

    /// Injects the prelude for a direct preg_filter() call.
    #[test]
    fn injection_when_preg_filter_used() {
        let program = parse(r#"<?php var_dump(preg_filter('/a/', 'b', 'a'));"#);
        assert!(inject_if_used(program.clone()).len() > program.len());
    }

    /// Preserves a user declaration instead of injecting a duplicate function.
    #[test]
    fn user_declaration_wins() {
        let program = parse(r#"<?php function preg_quote($s) { return $s; }"#);
        assert_eq!(inject_if_used(program.clone()).len(), program.len());
    }
}
