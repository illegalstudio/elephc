//! Purpose:
//! Demand-driven EIR lowering of the synthetic builtin date/time and calendar
//! class methods (`DateTime`, `DateTimeImmutable`, `DateTimeZone`, `DateInterval`,
//! `DatePeriod`). The checker injects these classes as ordinary PHP method bodies;
//! this module lowers only the methods a program actually references.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()` after `main` is lowered, alongside the
//!   builtin SPL method lowering.
//!
//! Key details:
//! - Mirrors the builtin SPL method lowering: scans already-lowered EIR for
//!   `ObjectNew` / `MethodCall` / `StaticMethodCall` referencing a date/time class
//!   and lowers the referenced method bodies, iterating to a fixpoint for
//!   transitive references (for example `DateTime::diff` returning a
//!   `DateInterval`, or the calendar functions that desugar to
//!   `DateTime::__elephc_*` static calls).
//! - Instantiating a class also forces lowering every interface method it
//!   exposes, because object allocation requires the full interface vtable symbol
//!   set (`DateTimeInterface`, and `Iterator` for `DatePeriod`).

use super::program::instruction_uses_eval;
use crate::fast_hash::FastSet as HashSet;

use crate::ir::{Function, Immediate, Module, Op, RuntimeCallTarget, RuntimeFnId};
use crate::ir_lower::function;
use crate::parser::ast::ExprKind;
use crate::types::{CheckResult, PhpType};

/// The synthetic builtin date/time classes injected by the checker.
const BUILTIN_DATETIME_CLASSES: &[&str] = &[
    "DateTime",
    "DateTimeImmutable",
    "DateTimeZone",
    "DateInterval",
    "DatePeriod",
];

/// Returns true when `name` is one of the synthetic builtin date/time classes.
fn is_builtin_datetime_class(name: &str) -> bool {
    let name = name.trim_start_matches('\\');
    BUILTIN_DATETIME_CLASSES
        .iter()
        // Compared in place: lowering both sides allocated twice per candidate per call.
        .any(|candidate| candidate.eq_ignore_ascii_case(name))
}

/// Whether the module declares a builtin date/time class or a class descending from one.
///
/// The `new static` factories of those classes add constructor sites after the first thunk sweep,
/// and a subclass's constructor thunk needs the builtin constructor body lowered after it.
pub(super) fn module_declares_builtin_datetime_class(module: &Module) -> bool {
    module
        .class_infos
        .keys()
        .any(|name| class_is_or_descends_from_builtin_datetime(module, name))
}

/// Returns the normalized builtin date/time class or descendant named by `ty`, if any.
///
/// Accepts a concrete `Object(Class)` receiver as well as nullable/union receivers such as
/// `?DateTimeZone` (`Union([Object("DateTimeZone"), Void])`), whose codegen representation
/// collapses to `Mixed`. This lets the reference scan discover date/time methods invoked on a
/// nullable date/time receiver — e.g. the constructor's internal `$timezone->getName()` — so they
/// are lowered instead of dispatching to an unemitted symbol at runtime.
fn builtin_datetime_class_in_type(module: &Module, ty: &PhpType) -> Option<String> {
    match ty {
        PhpType::Object(name) => {
            let normalized = name.trim_start_matches('\\');
            class_is_or_descends_from_builtin_datetime(module, normalized)
                .then(|| normalized.to_string())
        }
        PhpType::Union(members) => members
            .iter()
            .find_map(|member| builtin_datetime_class_in_type(module, member)),
        _ => None,
    }
}

/// Returns true when a canonical class lineage reaches a synthetic date/time class.
pub(in crate::ir_lower) fn class_is_or_descends_from_builtin_datetime(
    module: &Module,
    class_name: &str,
) -> bool {
    let name = class_name.trim_start_matches('\\');
    if is_builtin_datetime_class(name) {
        return true;
    }
    // The reference scan asks this for every class-typed value of every lowered function, so the
    // answer for the whole class table is computed once: walking each name's parent chain per
    // query -- with a case-insensitive scan of every class for each name the table does not hold
    // verbatim, like an interface -- was a sixth of lowering the Symfony app.
    let identity = (&module.class_infos as *const _ as usize, module.class_infos.len());
    DATETIME_DESCENDANTS.with(|cell| {
        let mut cell = cell.borrow_mut();
        if cell.as_ref().is_none_or(|(table, len, _)| (*table, *len) != identity) {
            let descendants = module
                .class_infos
                .keys()
                .filter(|candidate| walk_to_builtin_datetime(module, candidate))
                .map(|candidate| crate::names::php_symbol_key(candidate.trim_start_matches('\\')))
                .collect();
            *cell = Some((identity.0, identity.1, descendants));
        }
        cell.as_ref().is_some_and(|(_, _, descendants)| {
            !descendants.is_empty() && descendants.contains(&crate::names::php_symbol_key(name))
        })
    })
}

/// Per-module set of the lowercased classes that are or descend from a builtin date/time class,
/// tagged with the class table it was computed from.
type DatetimeDescendants = (usize, usize, crate::fast_hash::FastSet<String>);

thread_local! {
    static DATETIME_DESCENDANTS: std::cell::RefCell<Option<DatetimeDescendants>> =
        const { std::cell::RefCell::new(None) };
}

/// Forgets the descendant set; each program lowering starts from a fresh one (a later program's
/// class table could reuse an address and a size).
pub(crate) fn reset_datetime_descendants() {
    DATETIME_DESCENDANTS.with(|cell| *cell.borrow_mut() = None);
}

#[cfg(test)]
thread_local! {
    /// Parent-chain walks and case-insensitive class scans run while answering date/time descent
    /// questions, so a test can pin
    /// them to the class count instead of the number of questions.
    pub(crate) static DATETIME_CHAIN_WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// [`class_is_or_descends_from_builtin_datetime`] for one class, by walking its parent chain.
fn walk_to_builtin_datetime(module: &Module, class_name: &str) -> bool {
    #[cfg(test)]
    DATETIME_CHAIN_WALKS.with(|count| count.set(count.get() + 1));
    let mut current = Some(class_name.trim_start_matches('\\'));
    let mut seen = HashSet::default();
    while let Some(candidate) = current {
        let key = crate::names::php_symbol_key(candidate);
        if !seen.insert(key) {
            return false;
        }
        if is_builtin_datetime_class(candidate) {
            return true;
        }
        current = class_info_by_php_name(module, candidate)
            .and_then(|class_info| class_info.parent.as_deref())
            .map(|parent| parent.trim_start_matches('\\'));
    }
    false
}

/// Looks up class metadata using PHP's case-insensitive, leading-separator-neutral name rules.
fn class_info_by_php_name<'a>(
    module: &'a Module,
    class_name: &str,
) -> Option<&'a crate::types::ClassInfo> {
    let normalized = class_name.trim_start_matches('\\');
    module.class_infos.get(normalized).or_else(|| {
        let key = crate::names::php_symbol_key(normalized);
        module
            .class_infos
            .iter()
            .find(|(candidate, _)| {
                #[cfg(test)]
                DATETIME_CHAIN_WALKS.with(|count| count.set(count.get() + 1));
                crate::names::php_symbol_key(candidate) == key
            })
            .map(|(_, class_info)| class_info)
    })
}

/// Lowers every referenced synthetic date/time method into the EIR module.
///
/// Iterates to a fixpoint: each round scans all currently-lowered functions and
/// methods for references to a date/time class, lowers the newly-referenced
/// method bodies, and repeats until no further methods are discovered. The loop
/// terminates because the set of date/time methods is finite and each round
/// either appends at least one new method body or leaves the count unchanged.
pub(crate) fn lower_referenced_builtin_datetime_methods(
    module: &mut Module,
    check_result: &CheckResult,
    constants: &crate::fast_hash::FastMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &crate::fast_hash::FastMap<String, crate::types::FunctionSig>,
) {
    lower_eval_date_alias_methods_if_needed(module, check_result, constants, fiber_return_sigs);
    lower_unserialize_date_methods_if_needed(module, check_result, constants, fiber_return_sigs);
    // var_dump/print_r reach the synthetic `__debugInfo()` through the runtime
    // `_class_debuginfo_ptrs` table, which has no EIR call site for the demand scan to
    // discover. The runtime table carries an entry for every injected date class, so
    // both projections must be lowered whenever their classes are present even if only
    // one of DateTime/DateTimeImmutable is instantiated.
    let debug_key = php_method_key("__debugInfo");
    let before_debug = module.class_methods.len();
    for class_name in ["DateTime", "DateTimeImmutable"] {
        if check_result.classes.contains_key(class_name) {
            lower_builtin_datetime_method(
                class_name,
                &debug_key,
                module,
                check_result,
                constants,
                fiber_return_sigs,
            );
        }
    }
    for method in module.class_methods.iter_mut().skip(before_debug) {
        method.flags.is_synthetic = true;
    }
    loop {
        let mut methods = referenced_builtin_datetime_methods(module);
        methods.sort();
        methods.dedup();
        if methods.is_empty() {
            break;
        }

        let before = module.class_methods.len();
        for (class_name, method_key) in methods {
            lower_builtin_datetime_method(
                &class_name,
                &method_key,
                module,
                check_result,
                constants,
                fiber_return_sigs,
            );
        }
        for method in module.class_methods.iter_mut().skip(before) {
            method.flags.is_synthetic = true;
        }
        if module.class_methods.len() == before {
            break;
        }
    }
}

/// Whether any lowered body can hold a date/time object: it constructs or calls one, or it runs
/// eval, whose fragments can build one the module never names.
///
/// The ordering comparator asks this before it spends a branch on `DateTimeInterface`: that
/// branch calls `getTimestamp()`/`format()` on two untyped operands, and lowering such a call
/// demands the bodies of every class that declares the method (plus every `__call` class), which
/// is a whole SPL/date runtime for a program that merely compares two mixed integers.
pub(crate) fn module_may_hold_datetimes(module: &Module) -> bool {
    module_uses_eval(module) || !referenced_builtin_datetime_methods(module).is_empty()
}

/// Lowers DateTime-family methods that runtime eval aliases may call dynamically.
fn lower_eval_date_alias_methods_if_needed(
    module: &mut Module,
    check_result: &CheckResult,
    constants: &crate::fast_hash::FastMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &crate::fast_hash::FastMap<String, crate::types::FunctionSig>,
) {
    if !module_uses_eval(module) {
        return;
    }
    // THE AUTHORITY IS THE BRIDGE FLAG, and scanning for eval OPS alone was not it.
    // `required_runtime_features.eval_bridge` is what `lowered_runtime_features` sets for every
    // route into the interpreter: a bridge-requiring `eval`, `extract`, `spl_autoload_register`,
    // and — the case this echelon opened the date/time checker gate for — a
    // `RuntimeCall(DynamicInclude)`, an `include`/`require` whose path is not a literal.
    // `eval_fragments_may_reach_dates` matches `Op::Eval*` and the `eval` language construct, and
    // a runtime include is NEITHER: it lowers to `Op::RuntimeCall`. So a program whose only
    // bridge user was `include $path` answered false here even with the gate open, and the date
    // classes were registered and allocatable but had no constructor to run —
    // `codegen::eval_constructor_helpers` builds a dispatch slot only for a `__construct` that
    // reached EIR.
    //
    // Measured, `php -n` 8.5.6 as the oracle: a runtime-included file doing
    // `new DateTimeImmutable("2020-01-02 03:04:05")` then `new DateInterval("P1D")` printed
    // `Fatal error: eval() runtime failed` and exited 1, where PHP printed
    // `2020-01-02;2020-01-03;done`. Under `ELEPHC_EVAL_TRACE=1` the binary named the depth
    // exactly: `phase=native_constructor stage=signature class="DateTimeImmutable"
    // details=Some((2, 2, 0, true))` — the signature was known and bridge-supported — followed by
    // `phase=native_constructor_error stage=construct`. Signature present, body absent.
    if !module.required_runtime_features.eval_bridge && !eval_fragments_may_reach_dates(module) {
        return;
    }
    let mut methods = eval_date_alias_builtin_datetime_methods(module);
    methods.sort();
    methods.dedup();
    for (class_name, method_key) in methods {
        lower_builtin_datetime_method(
            &class_name,
            &method_key,
            module,
            check_result,
            constants,
            fiber_return_sigs,
        );
    }
}

/// Lowers the DateTime instance surface when `unserialize()` can hydrate one.
///
/// The receiver's runtime class is unknown at the call site, so mixed dispatch uses the
/// native vtable. Emitting every concrete instance method gives those slots real bodies;
/// without them the vtable stays empty and dynamic dispatch either crashes or reports a
/// spurious undefined-method Error for valid calls such as `modify()` or `setDate()`.
fn lower_unserialize_date_methods_if_needed(
    module: &mut Module,
    check_result: &CheckResult,
    constants: &crate::fast_hash::FastMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &crate::fast_hash::FastMap<String, crate::types::FunctionSig>,
) {
    if !module_hydrates_datetimes(module) {
        return;
    }
    let mut methods = Vec::new();
    for class_name in ["DateTime", "DateTimeImmutable"] {
        push_constructor_and_interface_methods(&mut methods, module, class_name);
        // Mixed dispatch can select any concrete instance method on the hydrated
        // receiver, not only DateTimeInterface. Emit the whole surface so the guard
        // never reports a defined method as undefined.
        if let Some(class_info) = check_result.classes.get(class_name) {
            for method in &class_info.method_decls {
                if method.has_body && !method.is_static {
                    methods.push((class_name.to_string(), php_method_key(&method.name)));
                }
            }
        }
        // The hydration hook is not part of DateTimeInterface, but the runtime
        // _class_unserialize_ptrs table dispatches to its symbol.
        methods.push((class_name.to_string(), php_method_key("__unserialize")));
    }
    methods.sort();
    methods.dedup();
    let before = module.class_methods.len();
    for (class_name, method_key) in methods {
        lower_builtin_datetime_method(
            &class_name,
            &method_key,
            module,
            check_result,
            constants,
            fiber_return_sigs,
        );
    }
    for method in module.class_methods.iter_mut().skip(before) {
        method.flags.is_synthetic = true;
    }
}

/// Returns whether the program can hydrate objects (`Module::can_hydrate_objects`, the one fact
/// the checker's property typing shares with lowering and codegen).
pub(in crate::ir_lower) fn module_uses_unserialize(module: &Module) -> bool {
    module.can_hydrate_objects()
}

/// Returns whether a lowered function can hydrate a date/time object through the unserializer.
///
/// The session library's own decoder unserializes too, but only a program that already names a
/// date/time method can hold such an object in `$_SESSION`: forcing the session group (a
/// callable the compiler cannot see) must not pull the whole DateTime surface into a program
/// that never mentions a date.
fn module_hydrates_datetimes(module: &Module) -> bool {
    if !module.can_hydrate_objects() {
        return false;
    }
    let mut compiler_owned_only = false;
    let mut user_visible = false;
    for function in module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
    {
        for inst in function.instructions.iter() {
            if matches!(
                inst.immediate,
                Some(Immediate::RuntimeCall(
                    RuntimeCallTarget::Function(RuntimeFnId::Unserialize)
                        | RuntimeCallTarget::ProfiledFunction {
                            target: RuntimeFnId::Unserialize,
                            ..
                        }
                ))
            ) {
                if is_compiler_owned_session_call(function, inst) {
                    compiler_owned_only = true;
                } else {
                    user_visible = true;
                }
            }
        }
    }
    user_visible
        || (!compiler_owned_only || !referenced_builtin_datetime_methods(module).is_empty())
}

/// Whether `inst` is a call the compiler-owned session library makes: written by the prelude, not
/// by the program (its span is synthetic).
pub(crate) fn is_compiler_owned_session_call(function: &Function, inst: &crate::ir::Instruction) -> bool {
    is_session_library_function(&function.name)
        && !inst.span.is_some_and(|span| span.is_from_source())
}

/// Whether `name` is a function or method of the compiler-owned session library.
fn is_session_library_function(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("__elephc_session_")
        || lower.starts_with("session_")
        || lower.starts_with("__elephccallablesessionhandler::")
}

/// Returns the builtin DateTime-family methods reachable from eval alias dispatch.
fn eval_date_alias_builtin_datetime_methods(module: &Module) -> Vec<(String, String)> {
    let mut methods = Vec::new();
    for class_name in ["DateTime", "DateTimeImmutable", "DateTimeZone", "DateInterval"] {
        push_constructor_and_interface_methods(&mut methods, module, class_name);
    }
    for method_name in EVAL_DATE_ALIAS_METHOD_NAMES {
        methods.push(("DateTime".to_string(), php_method_key(method_name)));
        methods.push(("DateTimeImmutable".to_string(), php_method_key(method_name)));
    }
    // `__serialize`/`__unserialize` too: interpreted `serialize()` calls the first, and a library
    // that saw `method_exists(DateInterval::class, '__unserialize')` calls the second.
    for method_name in ["createFromDateString", "format", "__serialize", "__unserialize"] {
        methods.push(("DateInterval".to_string(), php_method_key(method_name)));
    }
    for method_name in DATE_TIMEZONE_ALIAS_METHOD_NAMES {
        methods.push(("DateTimeZone".to_string(), php_method_key(method_name)));
    }
    methods
}

/// The `DateTime`/`DateTimeImmutable` methods an eval alias can dispatch to.
///
/// A CONSTANT rather than a literal inside the emitter so the set has ONE home. It is read by
/// `eval_date_alias_builtin_datetime_methods` alone; `eval_fragments_may_reach_dates` gates the
/// whole emitter on whether the module contains a non-literal `eval` at all and does not consult
/// the names, so widening this list cannot make a fragment look harmless.
///
/// MISSING A NAME IS SILENT AND WRONG. The checker still declares the method, so the call type
/// checks and the failure lands at run time as `Cannot call abstract method` — there is no
/// diagnostic pointing back here.
const EVAL_DATE_ALIAS_METHOD_NAMES: &[&str] = &[
    "createFromFormat",
    // The other three static factories. `createFromFormat` was here alone, so a computed name
    // reaching any of these answered `Cannot call abstract method` — the declaration is visible to
    // the checker, and only the BODY was missing from the eval alias set:
    //
    //     $m = "createFrom" . "Timestamp";
    //     eval("return DateTime::" . $m . "(0);")
    //     php    : 1970          elephc : Fatal error: Cannot call abstract method
    //
    // Each name is pushed for BOTH DateTime and DateTimeImmutable, and a class that does not
    // declare one is skipped by `lower_builtin_datetime_method`, so the pairs that do not exist
    // (`createFromImmutable` on the immutable class, `createFromMutable` on the mutable one) cost
    // nothing and keep this list about the FAMILY rather than one class.
    "createFromTimestamp",
    "createFromInterface",
    "createFromImmutable",
    "createFromMutable",
    "getLastErrors",
        "__elephc_date_create",
        "__elephc_date_parse_from_format",
        "__elephc_date_parse",
        "__elephc_date_sun_info",
        "__elephc_date_sunfunc",
        "__elephc_strptime",
        "__elephc_timezone_name_from_abbr",
        "__elephc_cal_to_jd",
        "__elephc_cal_from_jd",
        "__elephc_cal_days_in_month",
        "__elephc_cal_info",
        "__elephc_gregoriantojd",
        "__elephc_jdtogregorian",
        "__elephc_juliantojd",
        "__elephc_jdtojulian",
        "__elephc_frenchtojd",
        "__elephc_jdtofrench",
        "__elephc_jewishtojd",
        "__elephc_jdtojewish",
        "__elephc_jddayofweek",
        "__elephc_jdmonthname",
        "__elephc_jdtounix",
        "__elephc_unixtojd",
        "__elephc_easter_days",
        "__elephc_easter_date",
        "__elephc_gettimeofday",
        "__elephc_strftime",
        "diff",
        "format",
        "add",
        "sub",
        "modify",
        "getTimestamp",
        "setTimestamp",
        "getTimezone",
        "setTimezone",
        "getOffset",
        "setDate",
        "setISODate",
        "setTime",
];

/// The `DateTimeZone` methods an eval alias can dispatch to. Same reason as above.
const DATE_TIMEZONE_ALIAS_METHOD_NAMES: &[&str] = &[
    "getName",
    "getOffset",
    "listIdentifiers",
    "getLocation",
    "getTransitions",
    "listAbbreviations",
];

/// Returns true when this module's `eval` fragments could reach the date alias surface.
///
/// The surface above exists because `eval` resolves names at runtime: `eval('date_create()')`
/// reaches `DateTime::__construct` through a string, so every alias target has to be lowered in
/// advance. A fragment the AOT planner can compile does not do that: it becomes an ordinary EIR
/// function, lowered before this pass runs, so the reachability fixpoint below sees its calls the
/// way it sees any others. Only the fragments that still need the bridge count here, and
/// `eval_demand` asks `eval_literal_call_requires_bridge`, the same authority `runtime_features`
/// uses, to find them.
///
/// For those fragments the answer is what the SOURCE NAMES. A literal fragment that names a
/// date class or a date-shaped function (`date_create`, `strtotime`, `DateTime::createFromFormat`)
/// lowers the surface; `eval('echo 1;')` needs the bridge and leaves the 10 MB of DateTime
/// assembly out, which `test_literal_eval_leaves_unnamed_builtin_surfaces_out_of_the_binary` pins.
/// A fragment can also call a date method on an object the OUTER program built (`$d = new
/// DateTime(...)` inline, `$d->setDate(...)` in the fragment): the receiver's class is invisible
/// to the fragment scan, so an alias method name called on a receiver of unknown class counts
/// too, while the same name on a class the fragment spells does not (`names_wildcard_method`).
/// A runtime-sourced eval, an unparsable literal, or a dynamic hazard inside a
/// fragment (`include "d.php"`, `$f()`, a runtime callable) demands everything, as every eval
/// once did.
fn eval_fragments_may_reach_dates(module: &Module) -> bool {
    let demand = super::program::eval_demand(module);
    if demand.names_any(
        |class| matches!(class, "datetime" | "datetimeimmutable" | "datetimeinterface"
            | "datetimezone" | "dateinterval" | "dateperiod"),
        function_may_reach_date_surface,
    ) {
        return true;
    }
    demand.names_wildcard_method(|method| {
        EVAL_DATE_ALIAS_METHOD_NAMES
            .iter()
            .chain(DATE_TIMEZONE_ALIAS_METHOD_NAMES)
            .any(|name| crate::names::php_symbol_key(name) == method)
    })
}

/// Returns true when a case-folded function name is, or can dispatch into, the date surface.
///
/// Deliberately wide: every `date*`/`timezone*` function, the calendar family and the classic
/// date/time functions, because several of them are lowered as `DateTime` statics
/// (`__elephc_strftime`, `__elephc_date_parse_from_format`, `__elephc_cal_to_jd`, ...). Naming
/// one of them from a fragment must lower the alias set exactly as a runtime-sourced eval
/// would; naming none keeps the 10 MB of DateTime assembly out of the binary. `time()`,
/// `microtime()` and the sleep family are plain native builtins and stay out of the list.
fn function_may_reach_date_surface(name: &str) -> bool {
    name.starts_with("date")
        || name.starts_with("timezone")
        || name.starts_with("cal_")
        || name.starts_with("jd")
        || name.starts_with("easter_")
        || name.ends_with("tojd")
        || matches!(
            name,
            "gmdate" | "idate" | "strtotime" | "mktime" | "gmmktime" | "checkdate" | "strftime"
                | "gmstrftime" | "strptime" | "localtime" | "getdate" | "gettimeofday"
        )
}

/// Returns true when the lowered module has any dependency on the eval bridge.
fn module_uses_eval(module: &Module) -> bool {
    module.required_runtime_features.eval_bridge
        || module
            .functions
            .iter()
            .chain(module.class_methods.iter())
            .chain(module.closures.iter())
            .chain(module.fiber_wrappers.iter())
            .chain(module.callback_wrappers.iter())
            .chain(module.extern_callback_trampolines.iter())
            .chain(module.runtime_callable_invokers.iter())
            .any(|function| function_uses_eval(module, function))
}

/// Returns true when one lowered function contains an eval bridge instruction.
fn function_uses_eval(module: &Module, function: &Function) -> bool {
    function
        .instructions
        .iter()
        .any(|inst| instruction_uses_eval(module, inst))
}

/// Finds builtin date/time methods whose symbols are required by already-lowered EIR.
///
/// Returns `(class_name, method_key)` pairs for every `ObjectNew`,
/// `MethodCall`/`NullsafeMethodCall`, and `StaticMethodCall` that targets a
/// date/time class. `ObjectNew` additionally pulls in the constructor and the
/// full interface vtable required to allocate the object.
fn referenced_builtin_datetime_methods(module: &Module) -> Vec<(String, String)> {
    let mut methods = Vec::new();
    let mut dynamic_receiver_methods = HashSet::default();
    // A user class deriving from a date/time class inherits its STATIC methods, which a
    // `parent::createFromFormat()` inside an override, or the static callable tables listing the
    // subclass's inherited methods, reach by the builtin's symbol -- no `DateTime::...` call names
    // them. Carbon overrides `createFromFormat()` exactly this way.
    for (class_name, class_info) in &module.class_infos {
        if is_builtin_datetime_class(class_name.trim_start_matches('\\')) {
            continue;
        }
        let mut ancestor = class_info.parent.clone();
        while let Some(parent_name) = ancestor {
            let normalized = parent_name.trim_start_matches('\\');
            if is_builtin_datetime_class(normalized) {
                if let Some(parent_info) = module.class_infos.get(normalized) {
                    methods.extend(
                        parent_info
                            .static_methods
                            .keys()
                            .map(|method_key| (normalized.to_string(), method_key.clone())),
                    );
                    // An instance method the subclass OVERRIDES is reached only by the override's
                    // `parent::add(...)` (Carbon's `Units::add()`), which names `parent`, not the
                    // builtin, and by the builtin's own method table. Without a body the link
                    // failed on `_method_DateTime_add`.
                    methods.extend(
                        parent_info
                            .methods
                            .keys()
                            .filter(|method_key| {
                                class_info.method_impl_classes.get(*method_key).is_some_and(
                                    |owner| !is_builtin_datetime_class(owner.trim_start_matches('\\')),
                                )
                            })
                            .map(|method_key| (normalized.to_string(), method_key.clone())),
                    );
                }
                break;
            }
            ancestor = module
                .class_infos
                .get(normalized)
                .and_then(|info| info.parent.clone());
        }
    }
    for function in module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
    {
        for inst in &function.instructions {
            match inst.op {
                Op::ObjectNew => {
                    if let Some(class_name) = datetime_class_data_name(module, inst) {
                        push_constructor_and_interface_methods(&mut methods, module, class_name);
                    }
                }
                // A static factory of a builtin date/time class builds the CALLED class with
                // `new static`: the site picks a constructor at run time, so the owner's
                // constructor body has to exist even when nothing names `new DateTime`.
                Op::DynamicObjectNew => {
                    if let Some((owner, _)) = function.name.split_once("::") {
                        if is_builtin_datetime_class(owner) {
                            push_constructor_and_interface_methods(&mut methods, module, owner);
                        }
                    }
                }
                Op::MethodCall | Op::NullsafeMethodCall => {
                    let Some(receiver) = inst.operands.first().copied() else {
                        continue;
                    };
                    // Inspect the raw receiver type, not its codegen repr: a nullable date/time
                    // receiver such as a `?DateTimeZone` parameter collapses to `Mixed` under
                    // codegen_repr(), which would hide methods (e.g. the constructor's internal
                    // `$timezone->getName()`) and leave their symbols unemitted.
                    let receiver_type = function.value(receiver).map(|value| &value.php_type);
                    let Some(normalized) = receiver_type
                        .and_then(|ty| builtin_datetime_class_in_type(module, ty))
                    else {
                        // A receiver the checker could not pin to a class (a string parameter
                        // re-assigned from `createFromFormat()`, a `mixed` local) is dispatched
                        // through the class's vtable at run time. Its method name must be lowered
                        // on every live date/time class, or the slot stays 0 and the call jumps
                        // to null.
                        if receiver_type.is_some_and(|ty| receiver_may_be_datetime(module, ty)) {
                            if let Some(method_name) = string_data_name(module, inst) {
                                dynamic_receiver_methods.insert(php_method_key(method_name));
                            }
                        }
                        continue;
                    };
                    let Some(method_name) = string_data_name(module, inst) else {
                        continue;
                    };
                    let method_key = php_method_key(method_name);
                    let impl_class = method_impl_class(module, &normalized, &method_key);
                    methods.push((impl_class, method_key));
                }
                Op::StaticMethodCall => {
                    if let Some(name) = string_data_name(module, inst) {
                        if let Some((class_name, method_name)) = name.split_once("::") {
                            let normalized = class_name.trim_start_matches('\\');
                            if is_builtin_datetime_class(normalized) {
                                methods.push((normalized.to_string(), php_method_key(method_name)));
                            } else if let Some(target) =
                                lexical_static_call_class(module, function, normalized)
                            {
                                // `parent::modify()` in a user subclass reaches the synthetic
                                // body, which nothing else may reference.
                                let method_key = php_method_key(method_name);
                                let impl_class = method_impl_class(module, &target, &method_key);
                                if is_builtin_datetime_class(&impl_class) {
                                    methods.push((impl_class, method_key));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // Method names called on receivers of unknown class: lower each one on every date/time class
    // the program can already construct (its constructor is lowered), including the classes a
    // user subclass reaches through inheritance.
    if !dynamic_receiver_methods.is_empty() {
        for class_name in BUILTIN_DATETIME_CLASSES {
            let constructor_key = php_method_key("__construct");
            let constructed = class_method_already_lowered(module, class_name, &constructor_key, false)
                || module.class_infos.keys().any(|candidate| {
                    !is_builtin_datetime_class(candidate)
                        && walk_to_builtin_datetime(module, candidate)
                });
            let Some(class_info) = class_info_by_php_name(module, class_name) else {
                continue;
            };
            if !constructed {
                continue;
            }
            for method_key in &dynamic_receiver_methods {
                if class_info.methods.contains_key(method_key) {
                    let impl_class = method_impl_class(module, class_name, method_key);
                    if is_builtin_datetime_class(&impl_class) {
                        methods.push((impl_class, method_key.clone()));
                    }
                }
            }
        }
    }
    methods
}

/// Returns true when a receiver of type `ty` may hold a date/time object whose class is only known
/// at run time: `mixed`, a union holding one, or the `DateTimeInterface`/`object` supertypes.
fn receiver_may_be_datetime(module: &Module, ty: &PhpType) -> bool {
    match ty {
        PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().any(|member| receiver_may_be_datetime(module, member)),
        PhpType::Object(name) => {
            let name = name.trim_start_matches('\\');
            name.eq_ignore_ascii_case("object")
                || BUILTIN_DATETIME_CLASSES.iter().any(|builtin| {
                    class_info_by_php_name(module, builtin).is_some_and(|builtin_info| {
                        builtin_info
                            .interfaces
                            .iter()
                            .any(|interface| interface.trim_start_matches('\\').eq_ignore_ascii_case(name))
                    })
                })
        }
        _ => false,
    }
}

/// Resolves the class a `parent::` / `self::` / `static::` call names from inside `function`,
/// when that class is (or descends from) a synthetic date/time class.
fn lexical_static_call_class(module: &Module, function: &Function, receiver: &str) -> Option<String> {
    let lexical = function.lexical_class.as_deref()?;
    let target = match crate::names::php_symbol_key(receiver).as_str() {
        "parent" => class_info_by_php_name(module, lexical)?.parent.clone()?,
        "self" | "static" => lexical.to_string(),
        _ => return None,
    };
    class_is_or_descends_from_builtin_datetime(module, &target).then_some(target)
}

/// Enqueues a date/time class constructor plus every method its interfaces expose.
///
/// Object allocation requires the full interface vtable symbol set, so this walks
/// the class's interfaces (and their parents) and enqueues each declared method on
/// the date/time class that implements it.
fn push_constructor_and_interface_methods(
    methods: &mut Vec<(String, String)>,
    module: &Module,
    class_name: &str,
) {
    let constructor_key = php_method_key("__construct");
    let constructor_impl = method_impl_class(module, class_name, &constructor_key);
    if is_builtin_datetime_class(&constructor_impl) {
        methods.push((constructor_impl, constructor_key));
    }
    let Some(class_info) = class_info_by_php_name(module, class_name) else {
        return;
    };
    // Magic hooks run without a call naming them: `$period->start` dispatches `DatePeriod::__get`
    // through the class's table, and without a body the read jumped to a null entry. The
    // serialization protocol is the runtime's to call too (`serialize()`, `var_export()`), and
    // `parent::__unserialize()` in a subclass names `parent`, not the builtin (Carbon's
    // `CarbonPeriod` re-seeds itself that way).
    for hook in ["__get", "__set", "__isset", "__unset", "__serialize", "__unserialize"] {
        let hook_impl = method_impl_class(module, class_name, hook);
        if class_info.methods.contains_key(hook) && is_builtin_datetime_class(&hook_impl) {
            methods.push((hook_impl, hook.to_string()));
        }
    }
    let mut seen = HashSet::default();
    let mut stack = class_info
        .interfaces
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>();
    while let Some(interface_name) = stack.pop() {
        if !seen.insert(interface_name.to_string()) {
            continue;
        }
        let Some(interface_info) = module.interface_infos.get(interface_name) else {
            continue;
        };
        for method_key in &interface_info.method_order {
            let impl_class = method_impl_class(module, class_name, method_key);
            if is_builtin_datetime_class(&impl_class) {
                methods.push((impl_class, method_key.clone()));
            }
        }
        stack.extend(interface_info.parents.iter().map(String::as_str));
    }
}

/// Resolves which class actually implements `method_key` for `class_name`.
///
/// Falls back to `class_name` when no implementing-class metadata is recorded.
fn method_impl_class(module: &Module, class_name: &str, method_key: &str) -> String {
    class_info_by_php_name(module, class_name)
        .and_then(|class_info| class_info.method_impl_classes.get(method_key).cloned())
        .unwrap_or_else(|| class_name.to_string())
}

/// Lowers one synthetic date/time method body into `module.class_methods`.
///
/// No-op when the method is already lowered or has no synthetic body (so repeated
/// fixpoint rounds stay idempotent).
fn lower_builtin_datetime_method(
    class_name: &str,
    method_key: &str,
    module: &mut Module,
    check_result: &CheckResult,
    constants: &crate::fast_hash::FastMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &crate::fast_hash::FastMap<String, crate::types::FunctionSig>,
) {
    let Some(class_info) = check_result.classes.get(class_name) else {
        return;
    };
    let Some(method) = class_info
        .method_decls
        .iter()
        .find(|method| php_method_key(&method.name) == method_key && method.has_body)
    else {
        return;
    };
    if class_method_already_lowered(module, class_name, method_key, method.is_static) {
        return;
    }
    function::lower_class_method(
        class_name,
        &method.name,
        method.is_static,
        &method.params,
        method.return_type.as_ref(),
        &method.body,
        module,
        check_result,
        constants,
        fiber_return_sigs,
    );
}

/// Returns true when `module.class_methods` already contains a class-method body.
fn class_method_already_lowered(
    module: &Module,
    class_name: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    module.class_methods.iter().any(|function| {
        function.flags.is_static == is_static
            && function
                .name
                .rsplit_once("::")
                .is_some_and(|(candidate_class, candidate_method)| {
                    candidate_class == class_name && php_method_key(candidate_method) == method_key
                })
    })
}

/// Returns the class-name immediate attached to an `ObjectNew` instruction when it
/// names a builtin date/time class or one of its descendants.
fn datetime_class_data_name<'a>(
    module: &'a Module,
    inst: &crate::ir::Instruction,
) -> Option<&'a str> {
    let Some(Immediate::Data(data)) = inst.immediate else {
        return None;
    };
    let name = module.data.class_names.get(data.as_raw() as usize)?;
    class_is_or_descends_from_builtin_datetime(module, name).then_some(name.as_str())
}

/// Returns the string immediate attached to an instruction.
fn string_data_name<'a>(module: &'a Module, inst: &crate::ir::Instruction) -> Option<&'a str> {
    let Some(Immediate::Data(data)) = inst.immediate else {
        return None;
    };
    module
        .data
        .strings
        .get(data.as_raw() as usize)
        .map(String::as_str)
}

/// Normalizes a PHP method name for metadata lookups (PHP method names are
/// case-insensitive).
fn php_method_key(method_name: &str) -> String {
    crate::names::php_symbol_key(method_name)
}
