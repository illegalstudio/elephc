//! Purpose:
//! PHP's `ext/hash` surface that is written in elephc-PHP: the `HashContext` class, the
//! incremental `hash_init` / `hash_update` / `hash_update_file` / `hash_update_stream` /
//! `hash_final` / `hash_copy` functions, `hash_hmac_algos`, `hash_hmac_file`, the key
//! derivation functions `hash_pbkdf2` and `hash_hkdf`, `md5_file` / `sha1_file`, the
//! deprecated `mhash*` family, and the helpers behind the `$options` argument of `hash()`
//! and `hash_file()`. Declared in Rust through `crate::synthetic_class` on top of the
//! internal `__elephc_hash_ctx_*` builtins and the `elephc_crypto` bridge.
//! PHP 8 migrated the incremental context from a resource to an object (the same
//! migration GD made with `GdImage`), and this prelude is what makes `hash_init()` return
//! a real object that `is_object`, `get_class`, `instanceof`, and `var_dump` all agree
//! about.
//!
//! Called from:
//! - `crate::pipeline::compile()` and focused test harnesses via `inject_if_used`, and again
//!   after autoload expansion via `inject_late_if_used`.
//!
//! Key details:
//! - WHY A PRELUDE AND NOT A NATIVE CLASS. Every hash-context `RuntimeFnId` declares
//!   `BuiltinRequirement::Bridge("elephc_crypto")` (`crate::ir::runtime_fn`), so the
//!   surface is bridge-gated: a program that never hashes must neither declare
//!   `HashContext` nor link `-lelephc_crypto`. Injecting only on demand preserves that,
//!   and the whole feature then compiles through the ordinary class/function pipeline
//!   with NO new assembly — so both architectures get it at the same time.
//! - WHY IT IS BUILT, NOT PARSED. `build` constructs the declaration nodes directly, so
//!   the pipeline sees ordinary class and function declarations (collected, checked,
//!   lowered and emitted like user code) while the compiler carries no PHP program in a
//!   string literal. The readable PHP form lives in `fragments` under `cfg(test)`, and
//!   `oracle_tests` pins the builders to its parse, node for node.
//! - ONE RUNTIME HELPER OPENS EVERY CONTEXT. `__elephc_hash_ctx_init` receives a context
//!   SPEC: the canonical algorithm name, optionally followed by a NUL byte and a tagged
//!   HMAC key, seed or XXH3 secret. `elephc_crypto_init_spec` parses it, which is how
//!   HMAC streaming and the `seed` / `secret` options arrived with no new assembly. The
//!   prelude validates the algorithm name before it builds a spec.
//! - `hash()` AND `hash_file()` STAY NATIVE BUILTINS. Only a call that passes `$options`
//!   (a fourth positional argument, a named `options:` argument, or a spread) is renamed
//!   by the name resolver to `__elephc_hash_opts` / `__elephc_hash_file_opts`.
//!   `call_passes_options` is the one predicate `detect` and the name resolver share, so
//!   the helper is always declared when a call is routed to it.
//!   The helpers default every parameter and count the arguments they received, so a
//!   spread of the wrong length raises PHP's `ArgumentCountError` under the public name
//!   and a spread without `$options` behaves like the plain call.
//! - WHY THE BUILTINS WERE RENAMED. A prelude function cannot shadow a builtin of the
//!   same name (`Cannot redeclare built-in function`), so the four raw builtins became
//!   `internal: true` `__elephc_hash_ctx_*` (see
//!   `crate::builtins::string::__elephc_hash_ctx_init`) and the PHP names are these
//!   wrappers.
//! - OWNERSHIP: the object holds the Mixed context cell in `$__elephc_ctx` and adds NO
//!   retain/release of its own. That cell already owns the native `elephc_crypto`
//!   context: the standard object-free path (`__rt_heap_free` → `object_free_deep`)
//!   releases property storage, which reaches `__rt_mixed_free_deep` and thence
//!   `__rt_hash_ctx_free`. `hash_copy()` boxes a *fresh* native context into a *fresh*
//!   cell in a *fresh* object, so each object frees exactly one context. There is
//!   deliberately no `__destruct`: adding one would introduce a second free path.
//! - `$__elephc_ctx` is public for the same reason `GdImage::$handle` is — the free
//!   functions read it — but it is hidden from `var_dump` because `__debugInfo()` below
//!   projects only `algo`, exactly as php-src's `HashContext` does.
//! - EVERY wrapper BINDS `$context->__elephc_ctx` TO A LOCAL (`$raw`) BEFORE CALLING.
//!   This is not style. Passing a `mixed` object property *inline* as a call argument
//!   trips a pre-existing codegen leak: the boxed temporary produced by the property
//!   read is never released, costing one heap block per call. It is not hash-specific
//!   and reproduces with no hashing at all —
//!   `class R { public mixed $m = null; } function f(R $r): string { return gettype($r->m); }`
//!   leaks one block per `f()` call under `--heap-debug`, while the identical body with
//!   `$v = $r->m;` first is `allocs == frees`. Binding to a local sidesteps it, so these
//!   wrappers are leak-free today; if that codegen bug is ever fixed the locals become
//!   redundant but stay harmless. `tests/codegen/runtime_gc/resource_scope_cleanup.rs`
//!   pins the clean-heap property so a careless "simplification" back to the inline form
//!   fails a test instead of silently leaking.
//! - `HashContext::$__elephc_finalized` mirrors the native context's finalized state for
//!   the checks php-src makes before it touches a file or a stream (`hash_update_file`,
//!   `hash_update_stream`, `clone`). `hash_final()` is the only writer.
//! - `__serialize()` THROWS rather than returning a reduced array. PHP's `HashContext`
//!   really is serializable — it emits its full internal digest state
//!   (`O:11:"HashContext":5:{...}`) and round-trips — and elephc cannot reproduce that
//!   from the opaque bridge handle. Emitting a plausible-looking but state-free
//!   `O:11:"HashContext":1:{s:4:"algo";...}` would be the worst outcome: it looks like
//!   a serialized context and silently is not one. Failing loudly is the honest
//!   divergence, and `tests/resource_id_and_hash_context_tests.rs` pins it as a
//!   divergence rather than as parity.

mod build;
mod detect;
#[cfg(test)]
mod fragments;

use crate::parser::ast::{Expr, ExprKind, Program, Stmt};

/// The prelude function `hash()` is renamed to when a call passes `$options`.
pub(crate) const HASH_OPTIONS_HELPER: &str = "__elephc_hash_opts";

/// The prelude function `hash_file()` is renamed to when a call passes `$options`.
pub(crate) const HASH_FILE_OPTIONS_HELPER: &str = "__elephc_hash_file_opts";

/// Position of `$options` in `hash()` and `hash_file()`; both take it fourth.
const OPTIONS_POSITION: usize = 3;

/// Number of parameters PHP declares for `hash()` and `hash_file()`.
pub(crate) const HASH_PARAM_COUNT: usize = OPTIONS_POSITION + 1;

/// Builds the hash surface declarations.
pub(crate) fn hash_declarations() -> Program {
    build::hash_declarations()
}

/// Returns the helper implementing the `$options` form of `name` (`hash` or `hash_file`,
/// any letter case, no namespace), or `None` for every other function.
pub(crate) fn options_helper(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("hash") {
        Some(HASH_OPTIONS_HELPER)
    } else if name.eq_ignore_ascii_case("hash_file") {
        Some(HASH_FILE_OPTIONS_HELPER)
    } else {
        None
    }
}

/// Returns whether a `hash()` / `hash_file()` argument list passes, or may pass,
/// `$options`: a fourth positional argument, a named `options:` argument, or a spread
/// whose length is only known at run time.
///
/// Shared by `detect` (which injects the prelude) and the name resolver (which renames
/// the call), so a call is only ever routed to a helper that was declared.
pub(crate) fn call_passes_options(args: &[Expr]) -> bool {
    args.len() > OPTIONS_POSITION
        || args.iter().any(|arg| match &arg.kind {
            ExprKind::Spread(_) => true,
            ExprKind::NamedArg { name, .. } => name == "options",
            _ => false,
        })
}

/// Parses the PHP form of the prelude; the oracle's reference side.
#[cfg(test)]
pub(crate) fn parsed_prelude() -> Program {
    let tokens = crate::lexer::tokenize(fragments::SRC).expect("hash prelude PHP must tokenize");
    crate::parser::parse_internal(&tokens).expect("hash prelude PHP must parse")
}

/// Whether `program` uses this prelude's surface: the same test `inject_if_used` applies.
///
/// Also run by `crate::autoload::prelude_probe` over the autoload closure, whose files are only
/// loaded after this prelude has been decided.
pub(crate) fn program_uses_surface(program: &[Stmt]) -> bool {
    detect::program_uses_hash_surface(program)
}

/// Injects the hash prelude when the program references its surface, leaving every other
/// program untouched.
///
/// `force` comes from an explicit opt-in (the codegen harness); otherwise the
/// decision is `detect::program_uses_hash_surface`. The prelude carries only
/// declarations, so prepending it is order-independent: PHP hoists them.
///
/// Runs under `crate::compiler_stack::with_compiler_stack` (issue #1149): its usage scan walks the
/// whole program, so an embedder calling it without the CLI driver's wrapper gets the same stack
/// budget.
pub fn inject_if_used(
    program: Program,
    force: bool,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    crate::compiler_stack::with_compiler_stack(|| {
        if !force && !detect::program_uses_hash_surface(&program) {
            return program;
        }
        let mut combined = hash_declarations();
        inventory.record_program("hash", &combined);
        combined.extend(program);
        combined
    })
}

#[cfg(test)]
mod oracle_tests {
    //! Purpose:
    //! Parse-parity oracle for the built hash surface: `build::hash_declarations` must
    //! equal the parse of the PHP form, declaration by declaration.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - Spans are stripped because a built node has none and a parsed one does;
    //!   everything else (order, types, nesting, name qualification) must match.
    //! - Every diverging declaration is reported, and `ELEPHC_HASH_ORACLE_DUMP=<dir>`
    //!   writes both renderings of each.

    use super::*;
    use crate::parser::ast::StmtKind;

    /// The built declarations are the parse of the PHP form, node for node.
    #[test]
    fn built_declarations_match_the_php() {
        let parsed = parsed_prelude();
        let built = build::hash_declarations();
        assert_eq!(
            built.len(),
            parsed.len(),
            "declaration count differs: built {} vs parsed {}",
            built.len(),
            parsed.len()
        );
        let mut differing = Vec::new();
        for (built_stmt, parsed_stmt) in built.iter().zip(parsed.iter()) {
            let decl = declaration_label(parsed_stmt);
            let left = strip_spans(&format!("{built_stmt:?}"));
            let right = strip_spans(&format!("{parsed_stmt:?}"));
            if left == right {
                continue;
            }
            if let Ok(dir) = std::env::var("ELEPHC_HASH_ORACLE_DUMP") {
                std::fs::write(format!("{dir}/built_{decl}.txt"), left.replace("}, ", "},\n"))
                    .expect("dump built");
                std::fs::write(format!("{dir}/parsed_{decl}.txt"), right.replace("}, ", "},\n"))
                    .expect("dump parsed");
            }
            differing.push(decl);
        }
        assert!(
            differing.is_empty(),
            "built declarations differ from their PHP form: {differing:?}"
        );
    }

    /// Names one declaration for the oracle's failure message.
    fn declaration_label(stmt: &Stmt) -> String {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. }
            | StmtKind::ClassDecl { name, .. }
            | StmtKind::ExternFunctionDecl { name, .. } => name.clone(),
            _ => "other".to_string(),
        }
    }

    /// Removes span payloads so a synthetic node and a parsed node compare on structure.
    fn strip_spans(rendered: &str) -> String {
        let mut cleaned = String::with_capacity(rendered.len());
        let mut rest = rendered;
        while let Some(at) = rest.find("Span {") {
            cleaned.push_str(&rest[..at]);
            cleaned.push_str("Span");
            let after = &rest[at..];
            let close = after.find('}').map(|end| end + 1).unwrap_or(after.len());
            rest = &after[close..];
        }
        cleaned.push_str(rest);
        cleaned
    }
}

/// Injects the hash prelude after autoload expansion when only an autoloaded file uses it.
///
/// The early gate in the pipeline scans the program before Composer/PSR-4 class files are
/// spliced in, so a `hash_init()` that only an autoloaded class calls saw no declarations: the
/// call compiled as a runtime lookup and died with `Call to undefined function hash_init()`.
/// This second gate reads the complete program and is a no-op whenever the early one fired.
/// The declarations carry only global names, so no name resolution is needed this late.
pub fn inject_late_if_used(
    program: crate::parser::ast::Program,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> crate::parser::ast::Program {
    if inventory.groups.contains_key("hash") {
        return program;
    }
    inject_if_used(program, false, inventory)
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Structural checks for the hash prelude declarations.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The public function set is compared with the shared builtin catalog, so a
    //!   prelude-provided contract without a prelude function (or the reverse) fails here.
    //! - The extern block is compared with the bridge's exported symbols by name.

    use super::*;
    use crate::parser::ast::StmtKind;
    use elephc_builtin_contract::{contracts, BuiltinKind, PhpModule};

    /// The top-level PHP function names the prelude declares.
    fn declared_functions() -> Vec<String> {
        hash_declarations()
            .into_iter()
            .filter_map(|stmt| match stmt.kind {
                StmtKind::FunctionDecl { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    }

    /// Every prelude-provided hash contract, plus `md5_file` and `sha1_file`, has exactly
    /// one public function here, and the prelude declares no other public name.
    #[test]
    fn public_functions_match_the_catalog() {
        let mut expected: Vec<&str> = contracts()
            .iter()
            .filter(|contract| {
                contract.kind == BuiltinKind::PreludeProvided
                    && !contract.internal
                    && (contract.module == PhpModule::Hash
                        || matches!(contract.name, "md5_file" | "sha1_file"))
            })
            .map(|contract| contract.name)
            .collect();
        expected.sort_unstable();
        let mut declared: Vec<String> = declared_functions()
            .into_iter()
            .filter(|name| !name.starts_with("__elephc_"))
            .collect();
        declared.sort_unstable();
        assert_eq!(declared, expected);
        assert_eq!(declared.len(), 17);
    }

    /// The option helpers the name resolver routes to are declared under their constants.
    #[test]
    fn option_helpers_are_declared() {
        let declared = declared_functions();
        for helper in [HASH_OPTIONS_HELPER, HASH_FILE_OPTIONS_HELPER] {
            assert!(declared.iter().any(|name| name == helper), "{helper}");
        }
        assert_eq!(options_helper("HASH"), Some(HASH_OPTIONS_HELPER));
        assert_eq!(options_helper("hash_file"), Some(HASH_FILE_OPTIONS_HELPER));
        assert_eq!(options_helper("hash_hmac"), None);
    }

    /// Every extern is an `elephc_crypto` entry point the bridge crate exports.
    #[test]
    fn externs_name_bridge_exports() {
        let bridge = include_str!("../crates/elephc-crypto/src/prelude_abi.rs");
        let mut count = 0;
        for stmt in hash_declarations() {
            let StmtKind::ExternFunctionDecl { name, library, .. } = stmt.kind else {
                continue;
            };
            assert_eq!(library.as_deref(), Some("elephc_crypto"), "{name}");
            assert!(
                bridge.contains(&format!("extern \"C\" fn {name}(")),
                "{name} is not exported by crates/elephc-crypto/src/prelude_abi.rs"
            );
            count += 1;
        }
        assert_eq!(count, 12);
    }

    /// A function that takes a `HashContext` binds `$context->__elephc_ctx` to a LOCAL
    /// before passing it on. Passing the `mixed` property inline leaks one heap block per
    /// call (see the module header), so the read must be the whole right side of an
    /// assignment, never a call argument.
    #[test]
    fn the_context_property_is_never_passed_inline() {
        for stmt in hash_declarations() {
            let StmtKind::FunctionDecl { name, body, .. } = &stmt.kind else {
                continue;
            };
            let rendered = format!("{body:?}");
            let reads = rendered.matches("property: \"__elephc_ctx\"").count();
            let bound = body
                .iter()
                .filter(|stmt| {
                    matches!(&stmt.kind, StmtKind::Assign { value, .. }
                        if matches!(&value.kind, ExprKind::PropertyAccess { property, .. } if property == "__elephc_ctx"))
                })
                .count();
            assert_eq!(reads, bound, "{name} passes $context->__elephc_ctx inline");
        }
    }

    /// The constructor is private: a context is minted by `hash_init()`, never by `new`.
    #[test]
    fn the_constructor_is_private() {
        let class_decl = hash_declarations()
            .into_iter()
            .find(|stmt| matches!(&stmt.kind, StmtKind::ClassDecl { name, .. } if name == "HashContext"))
            .expect("HashContext must be declared");
        let StmtKind::ClassDecl { methods, is_final, .. } = &class_decl.kind else {
            unreachable!("filtered above");
        };
        assert!(*is_final, "HashContext is final");
        let ctor = methods
            .iter()
            .find(|m| m.name == "__construct")
            .expect("HashContext must declare a constructor");
        assert_eq!(ctor.visibility, crate::parser::ast::Visibility::Private);
    }

    /// `$options` reaches the helpers as a fourth argument, a named argument or a spread.
    #[test]
    fn option_forms_are_recognized() {
        let args = |source: &str| {
            let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
            let program = crate::parser::parse(&tokens).expect("fixture must parse");
            let StmtKind::ExprStmt(expr) = &program[0].kind else {
                panic!("fixture must be one expression statement");
            };
            let ExprKind::FunctionCall { args, .. } = &expr.kind else {
                panic!("fixture must be one call");
            };
            args.clone()
        };
        assert!(!call_passes_options(&args("<?php hash('md5', 'a');")));
        assert!(!call_passes_options(&args("<?php hash('md5', 'a', true);")));
        assert!(!call_passes_options(&args("<?php hash('md5', 'a', binary: true);")));
        assert!(call_passes_options(&args("<?php hash('xxh32', 'a', false, ['seed' => 1]);")));
        assert!(call_passes_options(&args("<?php hash('xxh32', 'a', options: ['seed' => 1]);")));
        assert!(call_passes_options(&args("<?php hash(...$arguments);")));
    }
}
