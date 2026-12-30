//! Program-level probes for reachable builtin classes (moved from the root checker in split step 71).

use elephc_chopper::syntax::names::php_symbol_key;
use elephc_chopper::syntax::parser::ast::Stmt;

use crate::prelude_prune::usage::Usage;

/// Whether the program names `class_name` anywhere a class name can appear.
pub fn program_names(usage: &Usage, class_name: &str) -> bool {
    let key = php_symbol_key(class_name);
    usage.classes.contains(&key) || usage.literals.contains(&key)
}


/// Returns whether `program` can reach the builtin `Generator` class.
///
/// A `yield` or `yield from` makes its enclosing function a generator and materializes a
/// `Generator` object that no source line names — that is the case worth detecting, and the only
/// other route is spelling the type (`function f(): Generator`, `$g instanceof Generator`), which
/// the name scan covers. `new Generator` is not a route: PHP forbids constructing one directly,
/// and `Generator` is absent from `dynamic_new::supported_dynamic_new_builtin_class_names`, so
/// `new $c` cannot conjure one either.
///
/// A declared `Generator` return type does NOT make a function a generator — the `yield` token
/// is the whole rule, and a function that merely forwards someone else's generator declares that
/// type while holding none (issue #1086). It is still covered here, because declaring the type
/// spells the class and the name scan sees it.
///
/// When absent, `_generator_class_id` is emitted as `u64::MAX`, a value no object header carries,
/// so the runtime comparisons simply never match.
pub fn program_may_reference_generator(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.introspects || usage.uses_yield || program_names(&usage, "Generator")
}


/// Returns whether `program` can reach the builtin `Fiber` and `FiberError` classes.
///
/// Both are in `dynamic_new::supported_dynamic_new_builtin_class_names`, so a `new $c` with a
/// computed name has to widen here exactly as it does for the throwables.
///
/// `FiberError` follows `Fiber` rather than being asked about separately: the fiber runtime
/// raises it, and `codegen_support::emitted_classes` already seeds it on the same condition.
pub fn program_may_reference_fiber(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.introspects
        || usage.constructs_dynamic_class
        || program_names(&usage, "Fiber")
        || program_names(&usage, "FiberError")
}


/// Returns whether `program` can reach the builtin `php_user_filter` class.
///
/// PHP's only way to write a stream filter is a class that `extends php_user_filter`, which
/// spells the name. `stream_filter_register` is consulted as well because it is what makes such a
/// class reachable, and a program that calls it without extending the base is already broken in a
/// way this gate should not be the first to report.
pub fn program_may_reference_user_filter(program: &[Stmt]) -> bool {
    let usage = crate::prelude_prune::usage::collect(program);
    usage.introspects
        || program_names(&usage, "php_user_filter")
        || usage.references("stream_filter_register")
}

