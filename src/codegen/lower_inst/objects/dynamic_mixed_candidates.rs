//! Purpose:
//! Dispatches Mixed class names across statically known dynamic-new candidates.
//!
//! Called from:
//! - The object lowering facade and sibling object support modules.
//!
//! Key details:
//! - Candidate matching, constructor calls, and runtime fallback preserve scratch state.

use super::*;
use crate::codegen::lower_inst::callable_guards;

/// Materializes the dynamic class name as a string result pair, branching for non-string Mixed.
pub(super) fn emit_generic_dynamic_new_class_string(
    ctx: &mut FunctionContext<'_>,
    class_name_value: ValueId,
    non_string_label: &str,
) -> Result<bool> {
    let class_ty = ctx.value_php_type(class_name_value)?.codegen_repr();
    match class_ty {
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            ctx.load_string_value_to_regs(class_name_value, ptr_reg, len_reg)?;
            Ok(true)
        }
        PhpType::Mixed | PhpType::Union(_) => {
            load_value_to_first_int_arg(ctx, class_name_value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction("cmp x0, #1");                      // require a boxed string class name for dynamic construction
                    ctx.emitter
                        .instruction(&format!("b.ne {}", non_string_label)); // non-string class names produce the runtime null fallback
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction("cmp rax, 1");                      // require a boxed string class name for dynamic construction
                    ctx.emitter
                        .instruction(&format!("jne {}", non_string_label)); // non-string class names produce the runtime null fallback
                    ctx.emitter.instruction("mov rax, rdi");                    // move the unboxed string pointer into the string result register
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Returns AOT dynamic-new candidates in stable class-id order.
pub(super) fn dynamic_new_mixed_candidates(
    ctx: &FunctionContext<'_>,
    arg_count: Option<usize>,
    inst: &Instruction,
    reflection_construction: bool,
) -> Result<Vec<DynamicNewCandidate>> {
    let mut candidates = Vec::new();
    let mut sorted_classes = ctx.module.class_infos.iter().collect::<Vec<_>>();
    sorted_classes.sort_by_key(|(_, class_info)| class_info.class_id);
    for (class_name, class_info) in sorted_classes {
        if !is_dynamic_new_mixed_aot_candidate(class_name) || is_internal_directory(class_name, class_info) {
            continue;
        }
        // Reflection has no lexical-scope privilege, so a non-public constructor is never a
        // candidate for `newInstance()` even inside the declaring class; the refusal arm below
        // raises the ReflectionException instead.
        if reflection_construction
            && reflection_constructor_visibility_refusal(ctx, class_name, class_info).is_some()
        {
            continue;
        }
        if let Some(candidate) =
            dynamic_new_candidate(ctx, class_name, class_info, arg_count, inst, false)?
        {
            candidates.push(candidate);
        }
    }
    Ok(candidates)
}

/// Returns AOT candidates that can be allocated without constructor dispatch.
pub(super) fn dynamic_new_without_constructor_mixed_candidates(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<Vec<DynamicNewCandidate>> {
    let mut candidates = Vec::new();
    let required_parent = ctx.module.constructorless_required_parent(inst);
    let mut sorted_classes = ctx.module.class_infos.iter().collect::<Vec<_>>();
    sorted_classes.sort_by_key(|(_, class_info)| class_info.class_id);
    for (class_name, class_info) in sorted_classes {
        if !is_dynamic_new_mixed_aot_candidate(class_name) {
            continue;
        }
        if required_parent.is_some_and(|parent| !class_is_same_or_descends_from(ctx, class_name, parent)) {
            continue;
        }
        if let Some(candidate) =
            dynamic_new_without_constructor_candidate(ctx, class_name, class_info, inst)?
        {
            candidates.push(candidate);
        }
    }
    Ok(candidates)
}

/// The collector type this site would have to fill and the thunk cannot convert to, if any.
///
/// THE ONE JUDGE of that question. Two callers need the answer and must not disagree:
/// `dynamic_factory::dynamic_new_candidate`, which must not build a candidate whose thunk was
/// never emitted, and `dynamic_new_mixed_refusals`, which turns the same condition into a ladder
/// arm that REPORTS. A second copy would let a class be neither constructed nor refused.
///
/// It asks about the DECLARATION, not about the site's argument types. Overflow arguments are
/// materialized as `Mixed` and the padding thunk casts them down in PHP, spelling out php's own
/// coercion rules, so a scalar collector takes whatever the site passes and raises a `TypeError`
/// itself for a value php would refuse. What no cast can express is a collector of objects or
/// arrays, and that is what this reports.
///
/// Answers `None` when nothing reaches the collector: the arity where the overflow is empty is
/// constructible whatever the collector declares.
pub(super) fn dynamic_new_uncastable_collector(
    constructor: &crate::types::FunctionSig,
    arg_count: usize,
) -> Option<PhpType> {
    let regular = crate::types::call_args::regular_param_count(constructor);
    if arg_count <= regular {
        return None;
    }
    let element = crate::types::call_args::variadic_element_type(constructor)?;
    match element.codegen_repr() {
        PhpType::Mixed | PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool => None,
        _ => Some(element),
    }
}

/// Returns true when `constructor` declares a real PHP variadic tail that accepts surplus args.
///
/// A hidden compiler collector is not a PHP variadic: it still declares a fixed upper bound.
fn constructor_accepts_surplus_arguments(constructor: &crate::types::FunctionSig) -> bool {
    constructor.variadic.is_some()
        && !crate::func_args::sig_collects_surplus_args(constructor)
}

/// Returns true when the constructor has a PHP-visible variadic parameter.
///
/// A compiler-added hidden collector (for `func_num_args()` or backtrace snapshots) is not
/// visible to PHP and does not make the constructor variadic for arity wording.
fn constructor_has_visible_variadic(constructor: &crate::types::FunctionSig) -> bool {
    constructor.variadic.is_some()
        && !crate::func_args::sig_collects_surplus_args(constructor)
}

/// Returns true when a builtin constructor must refuse this site's surplus arguments.
pub(super) fn constructor_rejects_surplus_arguments(
    classes: &std::collections::HashMap<String, crate::types::ClassInfo>,
    owner: &str,
    constructor: &crate::types::FunctionSig,
    arg_count: usize,
) -> bool {
    if constructor_accepts_surplus_arguments(constructor) {
        return false;
    }
    if arg_count <= crate::types::call_args::regular_param_count(constructor) {
        return false;
    }
    let declaring = classes.get(owner)
        .and_then(|info| info.method_impl_classes.get(&php_symbol_key("__construct")))
        .map_or(owner, String::as_str);
    if constructor_handles_own_surplus_arguments(declaring) {
        return false;
    }
    constructor_is_builtin(classes, owner)
}

/// Returns true when a prelude constructor implements its own PHP-visible surplus handling.
fn constructor_handles_own_surplus_arguments(declaring: &str) -> bool {
    // ErrorException::__construct() throws its own ArgumentCountError guard in a real constructor
    // frame; refusing it inline in the caller would erase that frame from an uncaught trace.
    // IntlGregorianCalendar::__construct() emits its own deprecation and "Too many arguments" error.
    matches!(
        php_symbol_key(declaring.trim_start_matches('\\')).as_str(),
        "errorexception" | "intlgregoriancalendar"
    )
}

/// Whether `class_name` is the checker-injected internal `Directory`, which only `dir()` builds.
fn is_internal_directory(class_name: &str, class_info: &ClassInfo) -> bool {
    class_info.is_internal && php_symbol_key(class_name.trim_start_matches('\\')) == "directory"
}

/// Classes a `new $c(...)` can NAME but cannot CONSTRUCT at this site's arity, with php's message.
///
/// A static `new C()` that passes too few arguments is a COMPILE error — the checker reports
/// `Constructor 'C::__construct' expects 1 to 2 arguments, got 0`. `new $c()` cannot be checked
/// that way, because the class is a value. Without this the site fell through to the runtime
/// fallback, which allocates by name through `__rt_new_by_name` and never runs a constructor, so
///
/// ```text
/// class K { public $v = "defaut"; function __construct($x) { $this->v = $x; } }
/// $c = $argv[1]; $o = new $c();
/// ```
///
/// answered `K v='defaut'` where php raises `ArgumentCountError`. The object came back built out
/// of its property defaults with the constructor SKIPPED — no diagnostic, wrong object.
///
/// PHP HAS TWO WORDINGS and picks by whether the class is internal, so both are reproduced:
///
/// ```text
/// IteratorIterator::__construct() expects at least 1 argument, 0 given
/// Too few arguments to function K::__construct(), 0 passed in FILE on line N and exactly 1 expected
/// ```
///
/// `exactly` when the constructor declares no optional parameter, `at least` otherwise; both
/// shapes agree on that. `known_dynamic_new_builtin_class_names` is the internal/user split.
///
/// ONLY CLASSES THE LADDER ALREADY OWNS are refused: same `is_dynamic_new_mixed_aot_candidate`
/// filter as the candidates, minus the names that matched as candidates. A class outside that set
/// reaches the fallback for reasons this function has not measured, and stays there.
pub(super) fn dynamic_new_mixed_refusals(
    ctx: &FunctionContext<'_>,
    arg_count: Option<usize>,
    line: u32,
    matched: &[String],
    reflection_construction: bool,
) -> Vec<DynamicNewRefusal> {
    let constructor_key = php_symbol_key("__construct");
    let mut sorted_classes = ctx.module.class_infos.iter().collect::<Vec<_>>();
    sorted_classes.sort_by_key(|(_, class_info)| class_info.class_id);
    let mut refusals = Vec::new();
    for (class_name, class_info) in sorted_classes {
        if is_internal_directory(class_name, class_info) {
            // php-src's `get_constructor` handler refuses it for `new` and `newInstance()`.
            refusals.push(DynamicNewRefusal {
                class_name: class_name.to_string(),
                class_id: class_info.class_id,
                message: crate::types::checker::builtin_directory::CONSTRUCTION_ERROR.to_string(),
                kind: DynamicNewRefusalKind::Error,
                resets_intl_error: false,
            });
            continue;
        }
        if !is_dynamic_new_mixed_aot_candidate(class_name)
            || matched.iter().any(|name| name == class_name)
        {
            continue;
        }
        let visibility_refusal = if reflection_construction {
            reflection_constructor_visibility_refusal(ctx, class_name, class_info)
        } else {
            constructor_visibility_refusal(ctx, class_name, class_info)
        };
        if let Some(refusal) = visibility_refusal {
            refusals.push(refusal);
            continue;
        }
        // A runtime argument container carries no constant arity, so only the
        // visibility question above can be settled at compile time.
        let Some(arg_count) = arg_count else { continue };
        // A descendant of a class with a private constructor carries no `__construct` entry of
        // its own, but PHP still runs the ancestor's. Resolve the owner here too, so an arity or
        // collector refusal names and measures the signature that will actually run.
        let Some((constructor_class_name, constructor_class_info)) =
            crate::types::constructor_owner(&ctx.module.class_infos, class_name)
        else {
            continue;
        };
        let Some(constructor) = constructor_class_info.methods.get(&constructor_key) else {
            continue;
        };
        let declaring = constructor_class_info.method_impl_classes.get(&constructor_key)
            .map_or(constructor_class_name, String::as_str);
        // SAME DEFINITION THE CHECKER USES for a static call — `checker::functions::
        // call_validation` — reusing its `regular_param_count` rather than restating it. Two
        // details make a hand-rolled count wrong, and both would REFUSE A CALL PHP ACCEPTS:
        // a variadic collector is the final parameter and carries no default, yet contributes
        // nothing to the minimum; and a required parameter can follow an optional one, so the
        // count is every defaultless slot, not the leading run of them.
        let regular = crate::types::call_args::regular_param_count(constructor);
        let required = constructor
            .defaults
            .iter()
            .take(regular)
            .filter(|default| default.is_none())
            .count();
        if arg_count < required {
            refusals.push(DynamicNewRefusal {
                class_name: class_name.to_string(),
                class_id: class_info.class_id,
                message: too_few_arguments_message(
                    constructor_class_name,
                    ctx.module.source_path.as_deref().unwrap_or(""),
                    line,
                    arg_count,
                    required,
                    required == regular && !constructor_has_visible_variadic(constructor),
                ),
                kind: DynamicNewRefusalKind::ArgumentCount,
                resets_intl_error: constructor_resets_intl_error(declaring),
            });
            continue;
        }
        // A builtin constructor counts its arguments like any internal function and refuses
        // surplus ones; a user-declared one ignores them (`dynamic_new_candidate`).
        if constructor_rejects_surplus_arguments(
            &ctx.module.class_infos,
            constructor_class_name,
            constructor,
            arg_count,
        ) {
            let exact = constructor_surplus_arity_is_exact(
                declaring,
                required,
                regular,
                constructor_has_visible_variadic(constructor),
            );
            let (kind, message) = surplus_argument_refusal(declaring, arg_count, regular, exact);
            refusals.push(DynamicNewRefusal {
                class_name: class_name.to_string(),
                class_id: class_info.class_id,
                message,
                kind,
                resets_intl_error: constructor_resets_intl_error(declaring),
            });
            continue;
        }
        // The arity is satisfiable, so the site can still be refused for what the collector
        // DECLARES. A scalar one is handled by the thunk, which casts in PHP and raises its own
        // `TypeError` for a value php would refuse; a collector of objects or arrays has no cast
        // that means what php means, and used to drop the class from the ladder in SILENCE — the
        // site then answered with a constructor-less object built from its property defaults.
        if let Some(element) = dynamic_new_uncastable_collector(constructor, arg_count) {
            refusals.push(DynamicNewRefusal {
                class_name: class_name.to_string(),
                class_id: class_info.class_id,
                message: cannot_coerce_message(constructor_class_name, regular + 1, &element),
                kind: DynamicNewRefusalKind::TypeError,
                resets_intl_error: constructor_resets_intl_error(declaring),
            });
        }
    }
    refusals
}

/// Returns the Error refusal for a constructor the current lexical scope cannot access.
///
/// PHP checks constructor visibility after resolving a dynamic class name. The AOT ladder has
/// already matched a known class at this point, so the check is a compile-time scope test and
/// the branch only has to raise the same `Error` php-src would.
pub(super) fn constructor_visibility_refusal(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    class_info: &ClassInfo,
) -> Option<DynamicNewRefusal> {
    let constructor_key = php_symbol_key("__construct");
    let (owner_name, owner_info) =
        crate::types::constructor_owner(&ctx.module.class_infos, class_name)?;
    let visibility = owner_info.method_visibilities.get(&constructor_key)?;
    let scope = ctx.lexical_class();
    let allowed = match visibility {
        Visibility::Public => true,
        Visibility::Private => scope.is_some_and(|scope| {
            php_symbol_key(scope) == php_symbol_key(owner_name)
        }),
        Visibility::Protected => scope.is_some_and(|scope| {
            scope_is_same_or_descendant(ctx, scope, owner_name)
                || scope_is_same_or_descendant(ctx, owner_name, scope)
        }),
    };
    if allowed {
        return None;
    }
    let label = match visibility {
        Visibility::Private => "private",
        Visibility::Protected => "protected",
        Visibility::Public => return None,
    };
    let scope = scope.map_or_else(
        || "from global scope".to_string(),
        |scope| format!("from scope {scope}"),
    );
    Some(DynamicNewRefusal {
        class_name: class_name.to_string(),
        class_id: class_info.class_id,
        message: format!("Call to {label} {owner_name}::__construct() {scope}"),
        kind: DynamicNewRefusalKind::Error,
        resets_intl_error: false,
    })
}

/// Returns the ReflectionException refusal for a constructor `ReflectionClass::newInstance()`
/// cannot call.
///
/// Reflection has no lexical-scope privilege: unlike `new $class` inside the declaring class,
/// it refuses every non-public constructor, matching php-src and the eval bridge.
pub(super) fn reflection_constructor_visibility_refusal(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    class_info: &ClassInfo,
) -> Option<DynamicNewRefusal> {
    let constructor_key = php_symbol_key("__construct");
    let (owner_name, owner_info) =
        crate::types::constructor_owner(&ctx.module.class_infos, class_name)?;
    let visibility = owner_info.method_visibilities.get(&constructor_key)?;
    if matches!(visibility, Visibility::Public) {
        return None;
    }
    // PHP does not inherit a private constructor: the descendant has none, so the ordinary
    // call reports `Call to private Owner::__construct() from scope Descendant` instead of
    // reflection's `Access to non-public constructor`.
    let owner_is_class = owner_name
        .trim_start_matches('\\')
        .eq_ignore_ascii_case(class_name.trim_start_matches('\\'));
    if !owner_is_class && matches!(visibility, Visibility::Private) {
        return Some(DynamicNewRefusal {
            class_name: class_name.to_string(),
            class_id: class_info.class_id,
            message: format!(
                "Call to private {}::__construct() from scope {}",
                owner_name.trim_start_matches('\\'),
                class_name.trim_start_matches('\\')
            ),
            kind: DynamicNewRefusalKind::Error,
            resets_intl_error: false,
        });
    }
    Some(DynamicNewRefusal {
        class_name: class_name.to_string(),
        class_id: class_info.class_id,
        message: format!(
            "Access to non-public constructor of class {}",
            class_name.trim_start_matches('\\')
        ),
        kind: DynamicNewRefusalKind::Reflection,
        resets_intl_error: false,
    })
}

/// Returns constructor refusals for classes under one dynamic-factory parent.
pub(super) fn dynamic_new_constrained_refusals(
    ctx: &FunctionContext<'_>,
    required_parent: &str,
    arg_count: usize,
    line: u32,
    matched: &[String],
) -> Vec<DynamicNewRefusal> {
    let constructor_key = php_symbol_key("__construct");
    let mut sorted_classes = ctx.module.class_infos.iter().collect::<Vec<_>>();
    sorted_classes.sort_by_key(|(_, class_info)| class_info.class_id);
    let mut refusals = Vec::new();
    for (class_name, class_info) in sorted_classes {
        if class_info.is_abstract
            || ctx.module.enum_infos.contains_key(class_name)
            || !class_is_same_or_descends_from(ctx, class_name, required_parent)
            || matched.iter().any(|name| name == class_name)
        {
            continue;
        }
        if let Some(refusal) = constructor_visibility_refusal(ctx, class_name, class_info) {
            refusals.push(refusal);
            continue;
        }
        let Some((constructor_class_name, constructor_class_info)) =
            crate::types::constructor_owner(&ctx.module.class_infos, class_name)
        else {
            continue;
        };
        let Some(constructor) = constructor_class_info.methods.get(&constructor_key) else {
            continue;
        };
        let declaring = constructor_class_info.method_impl_classes.get(&constructor_key)
            .map_or(constructor_class_name, String::as_str);
        let regular = crate::types::call_args::regular_param_count(constructor);
        let required = constructor
            .defaults
            .iter()
            .take(regular)
            .filter(|default| default.is_none())
            .count();
        if arg_count < required {
            refusals.push(DynamicNewRefusal {
                class_name: class_name.to_string(),
                class_id: class_info.class_id,
                message: too_few_arguments_message(
                    constructor_class_name,
                    ctx.module.source_path.as_deref().unwrap_or(""),
                    line,
                    arg_count,
                    required,
                    required == regular && !constructor_has_visible_variadic(constructor),
                ),
                kind: DynamicNewRefusalKind::ArgumentCount,
                resets_intl_error: constructor_resets_intl_error(declaring),
            });
            continue;
        }
        if constructor_rejects_surplus_arguments(
            &ctx.module.class_infos,
            constructor_class_name,
            constructor,
            arg_count,
        ) {
            let exact = constructor_surplus_arity_is_exact(
                declaring,
                required,
                regular,
                constructor_has_visible_variadic(constructor),
            );
            let (kind, message) = surplus_argument_refusal(declaring, arg_count, regular, exact);
            refusals.push(DynamicNewRefusal {
                class_name: class_name.to_string(),
                class_id: class_info.class_id,
                message,
                kind,
                resets_intl_error: constructor_resets_intl_error(declaring),
            });
            continue;
        }
        if let Some(element) = dynamic_new_uncastable_collector(constructor, arg_count) {
            refusals.push(DynamicNewRefusal {
                class_name: class_name.to_string(),
                class_id: class_info.class_id,
                message: cannot_coerce_message(constructor_class_name, regular + 1, &element),
                kind: DynamicNewRefusalKind::TypeError,
                resets_intl_error: constructor_resets_intl_error(declaring),
            });
        }
    }
    refusals
}

/// Whether a builtin constructor's PHP-visible signature has no optional parameter.
///
/// The prelude adapters for MessageFormatter and DateTimeZone add defaults that PHP does not have:
/// MessageFormatter declares both parameters with a null default for its `func_num_args()` guard,
/// and DateTimeZone supplies a synthetic `'UTC'` default even though PHP requires `$timezone`.
/// Keep PHP's exact-arity wording instead of reading those adapter defaults as optional PHP
/// parameters.
fn constructor_surplus_arity_is_exact(
    declaring: &str,
    required: usize,
    regular: usize,
    variadic: bool,
) -> bool {
    (required == regular && !variadic)
        || matches!(
            php_symbol_key(declaring.trim_start_matches('\\')).as_str(),
            "messageformatter" | "datetimezone"
        )
}

/// Returns true when `class_name` is `ancestor` or descends from it.
fn scope_is_same_or_descendant(ctx: &FunctionContext<'_>, class_name: &str, ancestor: &str) -> bool {
    let mut cursor = Some(class_name);
    while let Some(name) = cursor {
        if php_symbol_key(name.trim_start_matches('\\'))
            == php_symbol_key(ancestor.trim_start_matches('\\'))
        {
            return true;
        }
        cursor = ctx
            .module
            .class_infos
            .get(name)
            .and_then(|class_info| class_info.parent.as_deref());
    }
    false
}

/// One class a `new $c(...)` site NAMES but must refuse, and which throwable says why.
pub(super) struct DynamicNewRefusal {
    pub(super) class_name: String,
    pub(super) class_id: u64,
    pub(super) message: String,
    pub(super) kind: DynamicNewRefusalKind,
    pub(super) resets_intl_error: bool,
}

/// The throwable a dynamic-new refusal raises.
#[derive(Clone, Copy)]
pub(super) enum DynamicNewRefusalKind {
    /// Too few arguments to a user or internal constructor.
    ArgumentCount,
    /// An argument the constructor's collector cannot accept.
    TypeError,
    /// A constructor the current lexical scope cannot access.
    Error,
    /// A constructor `ReflectionClass::newInstance()` cannot access; PHP raises
    /// `ReflectionException` with the non-public-constructor message.
    Reflection,
}

/// php's wording for a constructor the site passes too few arguments to.
///
/// PHP HAS TWO SHAPES and picks by whether the class is internal, so both are reproduced.
/// `exactly` only when there is nothing further to pass — no optional parameter and no variadic
/// tail; php words those cases apart and so does this.
fn too_few_arguments_message(
    class_name: &str,
    source_path: &str,
    line: u32,
    given: usize,
    required: usize,
    exact: bool,
) -> String {
    let bound = if exact { "exactly" } else { "at least" };
    if known_dynamic_new_builtin_class_names().contains(&class_name) {
        let plural = if required == 1 { "argument" } else { "arguments" };
        return format!(
            "{}::__construct() expects {} {} {}, {} given",
            class_name, bound, required, plural, given
        );
    }
    format!(
        "Too few arguments to function {}::__construct(), {} passed in {} on line {} and {} {} expected",
        class_name, given, source_path, line, bound, required
    )
}

/// Returns true when a prelude constructor must run without a generic PHP arity bound.
fn constructor_is_compiler_only(declaring: &str) -> bool {
    // A PHP-visible constructor gets PHP's arity rules. A compiler-injected constructor is
    // an implementation adapter: the class exposes no PHP constructor, or the constructor
    // itself throws the direct-instantiation Error, so it must run without an arity bound.
    matches!(
        php_symbol_key(declaring.trim_start_matches('\\')).as_str(),
        "weakmap" | "domnodelist" | "weakreference" | "ziparchive" | "xmlparser"
            | "ftp\\connection" | "curlhandle" | "curlmultihandle" | "curlsharehandle"
            | "curlsharepersistenthandle" | "pgsql\\connection" | "pgsql\\result"
            | "pgsql\\lob" | "pdostatement" | "pdorow" | "gdimage" | "tidynode"
            // IntlBreakIterator exposes a public zero-parameter constructor only to throw
            // PHP's "Call to private IntlBreakIterator::__construct()" Error. Refusing
            // surplus arguments inline would report ArgumentCountError and clear the Intl
            // error state instead of running that guard.
            | "intlbreakiterator"
    )
}

/// Returns true when the constructor belongs to an Intl class whose prologue resets the global error.
fn constructor_resets_intl_error(declaring: &str) -> bool {
    matches!(
        php_symbol_key(declaring.trim_start_matches('\\')).as_str(),
        "intlchar"
            | "locale"
            | "normalizer"
            | "intldateformatter"
            | "transliterator"
            | "intldatepatterngenerator"
            | "uconverter"
            | "spoofchecker"
            | "intltimezone"
            | "intliterator"
            | "intlbreakiterator"
            | "intlrulebasedbreakiterator"
            | "intlcodepointbreakiterator"
            | "intlpartsiterator"
            | "intlcalendar"
            | "intlgregoriancalendar"
            | "collator"
            | "numberformatter"
            | "messageformatter"
            | "resourcebundle"
    )
}

/// Whether the constructor `owner` runs is a builtin class's (declared there or inherited from
/// one by a user subclass that does not redeclare it).
pub(super) fn constructor_is_builtin(
    classes: &std::collections::HashMap<String, crate::types::ClassInfo>,
    owner: &str,
) -> bool {
    let declaring = classes.get(owner)
        .and_then(|info| info.method_impl_classes.get(&php_symbol_key("__construct")))
        .map_or(owner, String::as_str);
    if constructor_is_compiler_only(declaring) {
        return false;
    }
    known_dynamic_new_builtin_class_names().contains(&declaring)
        || classes.get(declaring).is_some_and(|info| info.is_internal)
}

/// Overloaded builtin constructors report a TypeError listing their accepted signatures when
/// called with surplus arguments, instead of the generic fixed-arity ArgumentCountError.
fn surplus_argument_refusal(
    declaring: &str,
    arg_count: usize,
    regular: usize,
    exact: bool,
) -> (DynamicNewRefusalKind, String) {
    if php_symbol_key(declaring.trim_start_matches('\\')) == "dateperiod" {
        return (
            DynamicNewRefusalKind::TypeError,
            "DatePeriod::__construct() accepts (DateTimeInterface, DateInterval, int [, int]), \
             or (DateTimeInterface, DateInterval, DateTime [, int]), or (string [, int]) as arguments"
                .to_string(),
        );
    }
    (
        DynamicNewRefusalKind::ArgumentCount,
        too_many_arguments_message(
            php_visible_constructor_owner(declaring),
            arg_count,
            regular,
            exact,
        ),
    )
}

/// The class PHP names as the constructor's owner in arity diagnostics.
///
/// PDOException and mysqli_sql_exception have no PHP-visible constructor of their own:
/// PHP inherits Exception::__construct(), so `new $c(...)` with surplus arguments reports
/// `Exception::__construct() expects ...`, not the prelude adapter's class name.
fn php_visible_constructor_owner(declaring: &str) -> &str {
    match php_symbol_key(declaring.trim_start_matches('\\')).as_str() {
        "pdoexception" | "mysqli_sql_exception" => "Exception",
        // Driver subclasses inherit PDO's constructor in PHP; the prelude adapters
        // only add DSN checks, so arity diagnostics name PDO.
        "pdo\\dblib" | "pdo\\firebird" | "pdo\\odbc" | "pdo\\ibm" | "pdo\\sqlite"
        | "pdo\\mysql" | "pdo\\pgsql" => "PDO",
        _ => declaring,
    }
}

/// php's wording for a builtin constructor the site passes too many arguments to.
fn too_many_arguments_message(class_name: &str, given: usize, accepted: usize, exact: bool) -> String {
    let bound = if exact { "exactly" } else { "at most" };
    let plural = if accepted == 1 { "argument" } else { "arguments" };
    format!("{class_name}::__construct() expects {bound} {accepted} {plural}, {given} given")
}

/// elephc's wording for a collector no cast can fill.
///
/// This is NOT the scalar case: `int ...$r` takes `"7"` and `1.5` here exactly as php does,
/// because the padding thunk casts in PHP and raises php's own `TypeError` for a value php would
/// refuse. What is left is a collector of objects or arrays, where no cast means what php means,
/// so the site says so instead of building an object with its constructor skipped.
fn cannot_coerce_message(class_name: &str, argument: usize, expected: &PhpType) -> String {
    format!(
        "{}::__construct(): Argument #{} collects {:?}, which elephc cannot convert an argument \
         to at a parameter boundary; construct the value before passing it",
        class_name, argument, expected
    )
}

/// Returns true when a class can safely use the static allocation path for `new $name`.
pub(super) fn is_dynamic_new_mixed_aot_candidate(class_name: &str) -> bool {
    if class_name.starts_with("__Elephc") {
        return false;
    }
    if supported_dynamic_new_builtin_class_names().contains(&class_name) {
        return true;
    }
    !known_dynamic_new_builtin_class_names().contains(&class_name)
}

/// Builtin class names the MIXED dynamic-`new` path can allocate ahead of time.
///
/// NOT the same question as `codegen_support::dynamic_new::supported_dynamic_new_builtin_class_names`,
/// despite the near-identical name: that list is what a `new $c` can construct at all, and this
/// one is the subset whose allocation this path can emit statically. Widening this to the other
/// list makes `new $c("stdClass")` with `ReflectionClass` fail to compile —
/// `unsupported EIR backend feature: dynamic_object_new_mixed for default value of property
/// $__constants with PHP type Mixed` — so the difference is load-bearing, not drift.
pub(super) fn supported_dynamic_new_builtin_class_names() -> &'static [&'static str] {
    &[
        "ArgumentCountError",
        "ArrayIterator",
        "ArrayObject",
        "AssertionError",
        "ClosedGeneratorException",
        "CompileError",
        "ParseError",
        "RequestParseBodyException",
        "BadFunctionCallException",
        "BadMethodCallException",
        "CallbackFilterIterator",
        "DivisionByZeroError",
        "DomainException",
        "Error",
        "ArithmeticError",
        "Exception",
        "Fiber",
        "FiberError",
        "InvalidArgumentException",
        "IteratorIterator",
        "JsonException",
        "LengthException",
        "LogicException",
        "OutOfBoundsException",
        "OutOfRangeException",
        "OverflowException",
        "RangeException",
        "RecursiveArrayIterator",
        "RecursiveCallbackFilterIterator",
        "ReflectionException",
        "RuntimeException",
        "SplDoublyLinkedList",
        "SplFixedArray",
        "SplQueue",
        "SplStack",
        "TypeError",
        "UnderflowException",
        "UnexpectedValueException",
        "ValueError",
        "ArithmeticError",
        "stdClass",
    ]
}

/// Builtin class names that must not be mistaken for user-instantiable classes.
pub(super) fn known_dynamic_new_builtin_class_names() -> &'static [&'static str] {
    &[
        "AppendIterator",
        "ArgumentCountError",
        "ArrayIterator",
        "ArrayObject",
        "AssertionError",
        "ClosedGeneratorException",
        "CompileError",
        "ParseError",
        "RequestParseBodyException",
        "BadFunctionCallException",
        "BadMethodCallException",
        "CachingIterator",
        "CallbackFilterIterator",
        "DirectoryIterator",
        "DivisionByZeroError",
        "DomainException",
        "EmptyIterator",
        "Error",
        "Exception",
        "Fiber",
        "FiberError",
        "FilesystemIterator",
        "FilterIterator",
        "Generator",
        "GlobIterator",
        "InfiniteIterator",
        "InternalIterator",
        "InvalidArgumentException",
        "IteratorIterator",
        "JsonException",
        "LengthException",
        "LimitIterator",
        "LogicException",
        "MultipleIterator",
        "NoRewindIterator",
        "OutOfBoundsException",
        "OutOfRangeException",
        "OverflowException",
        "ParentIterator",
        "Phar",
        "PharData",
        "RangeException",
        "RecursiveArrayIterator",
        "RecursiveCachingIterator",
        "RecursiveCallbackFilterIterator",
        "RecursiveDirectoryIterator",
        "RecursiveFilterIterator",
        "RecursiveIteratorIterator",
        "RecursiveRegexIterator",
        "ReflectionAttribute",
        "ReflectionClass",
        "ReflectionObject",
        "ReflectionEnum",
        "ReflectionClassConstant",
        "ReflectionEnumBackedCase",
        "ReflectionEnumUnitCase",
        "ReflectionException",
        "ReflectionFunction",
        "ReflectionMethod",
        "ReflectionNamedType",
        "ReflectionParameter",
        "ReflectionProperty",
        "ReflectionUnionType",
        "ReflectionIntersectionType",
        "RegexIterator",
        "RuntimeException",
        "SplDoublyLinkedList",
        "SplFileInfo",
        "SplFileObject",
        "SplFixedArray",
        "SplHeap",
        "SplMaxHeap",
        "SplMinHeap",
        "SplObjectStorage",
        "SplPriorityQueue",
        "SplQueue",
        "SplStack",
        "SplTempFileObject",
        "TypeError",
        "UnderflowException",
        "UnexpectedValueException",
        "ValueError",
        "ArithmeticError",
        "stdClass",
    ]
}

/// Branches when the saved dynamic class-string matches one AOT candidate class.
///
/// A class that owns its PHP-visible name (`ClassInfo::owns_php_name`, an instantiation of a
/// PHPDoc template) also matches that name, so `new $name()` with the `get_class()` result runs
/// the constructor of the instantiation `__rt_new_by_name` would allocate.
pub(super) fn emit_branch_if_dynamic_new_mixed_class_name_matches(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    matched_label: &str,
) {
    emit_branch_if_saved_class_string_matches(ctx, class_name, matched_label);
    let php_name = ctx
        .module
        .class_infos
        .get(class_name)
        .filter(|info| info.owns_php_name)
        .and_then(|info| info.php_name.clone());
    if let Some(php_name) = php_name {
        emit_branch_if_saved_class_string_matches(ctx, &php_name, matched_label);
    }
}

/// Branches when the saved dynamic class-string matches `class_name` case-insensitively.
pub(super) fn emit_branch_if_saved_class_string_matches(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    matched_label: &str,
) {
    let (candidate_label, candidate_len) = ctx.data.add_string(class_name.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            abi::emit_symbol_address(ctx.emitter, "x3", &candidate_label);
            abi::emit_load_int_immediate(ctx.emitter, "x4", candidate_len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_strcasecmp");
            ctx.emitter.instruction("cmp x0, #0");                              // check whether the dynamic class-string matches this AOT class
            ctx.emitter.instruction(&format!("b.eq {}", matched_label));        // select this AOT allocation path on a class-name match
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 8);
            abi::emit_symbol_address(ctx.emitter, "rdx", &candidate_label);
            abi::emit_load_int_immediate(ctx.emitter, "rcx", candidate_len as i64);
            abi::emit_call_label(ctx.emitter, "__rt_strcasecmp");
            ctx.emitter.instruction("test rax, rax");                           // check whether the dynamic class-string matches this AOT class
            ctx.emitter.instruction(&format!("je {}", matched_label));          // select this AOT allocation path on a class-name match
        }
    }
}

/// Allocates one generic dynamic-new candidate, runs defaults/constructor, and boxes it as Mixed.
pub(super) fn emit_dynamic_new_mixed_candidate(
    ctx: &mut FunctionContext<'_>,
    candidate: &DynamicNewCandidate,
    constructor_args: &[ValueId],
    constructor_arg_container: Option<ValueId>,
    dummy_receiver_operand: ValueId,
    result: ValueId,
) -> Result<()> {
    if candidate.class_name == "SplFixedArray" && constructor_arg_container.is_none() {
        return emit_dynamic_new_mixed_spl_fixed_array_candidate(
            ctx,
            candidate.class_id,
            constructor_args,
            result,
        );
    }
    if is_spl_doubly_linked_list_family(&candidate.class_name)
        && constructor_arg_container.is_none()
    {
        return emit_dynamic_new_mixed_spl_dll_candidate(ctx, candidate.class_id, result);
    }
    emit_object_allocation(
        ctx,
        candidate.class_id,
        candidate.property_count,
        candidate.allow_dynamic_properties,
        &candidate.uninitialized_marker_offsets,
        &candidate.owned_reference_property_offsets,
    )?;
    let object_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, object_reg);
    let needs_construction_guard =
        candidate.constructor_impl.is_some() || candidate.property_initialization.uses_thunk();
    let construction_guard_bytes = if needs_construction_guard {
        callable_guards::begin_unconstructed_object(ctx.emitter)
    } else {
        0
    };
    emit_stacked_property_initialization(
        ctx,
        construction_guard_bytes,
        &candidate.property_initialization,
    )?;
    if super::super::is_throwable_like_class(ctx, &candidate.class_name) {
        abi::emit_load_temporary_stack_slot(ctx.emitter, object_reg, construction_guard_bytes);
        emit_regular_throwable_creation_line(ctx, result, object_reg, candidate.class_id);
    }
    if let Some(constructor) = &candidate.constructor_impl {
        if let Some(arg_container) = constructor_arg_container {
            emit_dynamic_new_mixed_constructor_container_call_at_offset(
                ctx,
                candidate,
                constructor,
                arg_container,
                construction_guard_bytes,
            )?;
        } else {
            emit_dynamic_new_mixed_constructor_call(
                ctx,
                candidate,
                constructor,
                constructor_args,
                dummy_receiver_operand,
                construction_guard_bytes,
            )?;
        }
    }
    if needs_construction_guard {
        callable_guards::end_unconstructed_object(ctx.emitter, construction_guard_bytes);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, object_reg, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::Object(candidate.class_name.clone()),
    );
    ctx.store_result_value(result)
}

/// Allocates one constructorless dynamic-new candidate and boxes it as Mixed.
pub(super) fn emit_dynamic_new_without_constructor_mixed_candidate(
    ctx: &mut FunctionContext<'_>,
    candidate: &DynamicNewCandidate,
    result: ValueId,
) -> Result<()> {
    emit_object_allocation(
        ctx,
        candidate.class_id,
        candidate.property_count,
        candidate.allow_dynamic_properties,
        &candidate.uninitialized_marker_offsets,
        &candidate.owned_reference_property_offsets,
    )?;
    let object_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, object_reg);
    let guard_bytes = if candidate.property_initialization.uses_thunk() {
        callable_guards::begin_unconstructed_object(ctx.emitter)
    } else {
        0
    };
    emit_stacked_property_initialization(ctx, guard_bytes, &candidate.property_initialization)?;
    if guard_bytes > 0 {
        callable_guards::end_unconstructed_object(ctx.emitter, guard_bytes);
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, object_reg, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::Object(candidate.class_name.clone()),
    );
    ctx.store_result_value(result)
}

/// Allocates a dynamic `SplFixedArray` candidate through its runtime storage constructor.
pub(super) fn emit_dynamic_new_mixed_spl_fixed_array_candidate(
    ctx: &mut FunctionContext<'_>,
    class_id: u64,
    constructor_args: &[ValueId],
    result: ValueId,
) -> Result<()> {
    if constructor_args.len() > 1 {
        return Err(CodegenIrError::unsupported(format!(
            "dynamic SplFixedArray constructor with {} EIR operands",
            constructor_args.len()
        )));
    }
    if let Some(size) = constructor_args.first().copied() {
        ctx.load_value_to_result(size)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            class_id as i64,
        );
        abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1));
    } else {
        abi::emit_load_int_immediate(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            class_id as i64,
        );
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), 0);
    }
    abi::emit_call_label(ctx.emitter, "__rt_spl_fixed_new");
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::Object("SplFixedArray".to_string()),
    );
    ctx.store_result_value(result)
}

/// Allocates a dynamic SPL doubly-linked-list-family candidate through runtime storage.
pub(super) fn emit_dynamic_new_mixed_spl_dll_candidate(
    ctx: &mut FunctionContext<'_>,
    class_id: u64,
    result: ValueId,
) -> Result<()> {
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        class_id as i64,
    );
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), 0);
    abi::emit_call_label(ctx.emitter, "__rt_spl_dll_new");
    emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Object(String::new()));
    ctx.store_result_value(result)
}

/// Calls the selected candidate constructor while the new object is parked on the temp stack.
pub(super) fn emit_dynamic_new_mixed_constructor_call(
    ctx: &mut FunctionContext<'_>,
    candidate: &DynamicNewCandidate,
    constructor: &ConstructorCallTarget,
    constructor_args: &[ValueId],
    dummy_receiver_operand: ValueId,
    object_stack_offset: usize,
) -> Result<()> {
    let object_reg = abi::nested_call_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, object_reg, object_stack_offset);
    let constructor_args = constructor.declared_args(constructor_args);
    let mut operands = Vec::with_capacity(constructor_args.len() + 1);
    operands.push(dummy_receiver_operand);
    operands.extend(constructor_args.iter().copied());
    let object_ty = PhpType::Object(candidate.class_name.clone());
    let mut param_types = Vec::with_capacity(constructor.param_types.len() + 1);
    param_types.push(object_ty.clone());
    param_types.extend_from_slice(&constructor.param_types);
    let mut ref_params = Vec::with_capacity(constructor.ref_params.len() + 1);
    ref_params.push(false);
    ref_params.extend_from_slice(&constructor.ref_params);
    let lifetime = super::super::constructor_ref_cell_lifetime(ctx, &candidate.class_name);
    let call_args = materialize_method_call_args_with_receiver_reg_and_refs(
        ctx,
        object_reg,
        &object_ty,
        &operands,
        &param_types,
        &ref_params,
        lifetime,
    )?;
    let caller_stack_pad_bytes = direct_call_stack_pad_bytes(ctx, call_args.overflow_bytes);
    abi::emit_reserve_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    // A padding thunk stands in for the constructor when the site passes fewer arguments than it
    // declares: it takes the same receiver and arguments, then supplies the declared defaults. It
    // is an ordinary module function, so it answers to `function_symbol`, not `method_symbol`.
    let call_symbol = match constructor.padding_thunk.as_deref() {
        Some(thunk) => crate::names::function_symbol(thunk),
        None => method_symbol(&constructor.impl_class, &php_symbol_key("__construct")),
    };
    abi::emit_call_label(ctx.emitter, &call_symbol);
    abi::emit_release_temporary_stack(ctx.emitter, caller_stack_pad_bytes);
    abi::emit_release_temporary_stack(ctx.emitter, call_args.overflow_bytes);
    super::super::emit_call_arg_temp_cleanups(ctx, &call_args, None)?;
    emit_ref_arg_writebacks(ctx, &call_args)
}

/// Invokes a selected dynamic constructor through its uniform descriptor invoker when PHP
/// supplied named arguments or one or more spread arrays.
pub(super) fn emit_dynamic_new_mixed_constructor_container_call(
    ctx: &mut FunctionContext<'_>,
    candidate: &DynamicNewCandidate,
    constructor: &ConstructorCallTarget,
    arg_container: ValueId,
) -> Result<()> {
    emit_dynamic_new_mixed_constructor_container_call_at_offset(
        ctx,
        candidate,
        constructor,
        arg_container,
        0,
    )
}

/// Invokes a dynamic constructor whose raw object may sit below an ownership guard.
fn emit_dynamic_new_mixed_constructor_container_call_at_offset(
    ctx: &mut FunctionContext<'_>,
    candidate: &DynamicNewCandidate,
    constructor: &ConstructorCallTarget,
    arg_container: ValueId,
    object_stack_offset: usize,
) -> Result<()> {
    let receiver_ty = PhpType::Object(candidate.class_name.clone());
    let captures = vec![("receiver".to_string(), receiver_ty.clone(), false)];
    let constructor_key = php_symbol_key("__construct");
    let entry_label = emit_instance_method_descriptor_entry_wrapper(
        ctx,
        &constructor.impl_class,
        &constructor_key,
        &constructor.sig,
    )?;
    // A constructor's defaults resolve in its own declaring class scope, not the caller's.
    let invoker_label = super::super::runtime_wrappers::emit_runtime_callable_invoker_in_class(
        ctx,
        &constructor.sig,
        &captures,
        false,
        true,
        Some(&constructor.impl_class),
    );
    let php_name = format!("{}::__construct", candidate.class_name);
    let descriptor_label = callable_descriptor::static_descriptor_with_optional_invoker_meta(
        ctx.data,
        &entry_label,
        Some(&php_name),
        callable_descriptor::CALLABLE_DESC_KIND_FIRST_CLASS,
        Some(&constructor.sig),
        &captures,
        &[],
        callable_descriptor::CallableDescriptorInvocation::method(
            callable_descriptor::CallableDescriptorShape::InstanceMethod,
            Some(candidate.class_name.clone()),
            "__construct",
        ),
        Some(&invoker_label),
    );

    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    let descriptor_reg = abi::nested_call_reg(ctx.emitter).to_string();
    let total_bytes = callable_descriptor::CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET + 16;
    abi::emit_load_temporary_stack_slot(ctx.emitter, &result_reg, object_stack_offset);
    abi::emit_incref_if_refcounted(ctx.emitter, &receiver_ty);
    abi::emit_push_reg(ctx.emitter, &result_reg);
    abi::emit_load_int_immediate(ctx.emitter, &result_reg, total_bytes as i64);
    abi::emit_call_label(ctx.emitter, "__rt_heap_alloc");
    ctx.emitter
        .instruction(&format!("mov {}, {}", descriptor_reg, result_reg)); // preserve the runtime constructor descriptor while copying its static header
    callable_descriptor::emit_copy_static_descriptor_to_runtime(
        ctx.emitter,
        &descriptor_reg,
        &descriptor_label,
    );
    abi::emit_pop_reg(ctx.emitter, &result_reg);
    callable_descriptor::emit_store_current_result_to_runtime_capture(
        ctx.emitter,
        &descriptor_reg,
        0,
        &receiver_ty,
    );
    callables::emit_descriptor_reg_invoker_mixed_result_with_arg_container(
        ctx,
        &descriptor_reg,
        arg_container,
        "dynamic_constructor",
        true,
        true,
    )?;
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    Ok(())
}

/// Invokes the runtime class-name registry fallback and boxes a matched object as Mixed.
pub(super) fn emit_dynamic_new_mixed_fallback(ctx: &mut FunctionContext<'_>) {
    let miss_label = ctx.next_label("dynamic_new_mixed_missing_class");
    let done_label = ctx.next_label("dynamic_new_mixed_fallback_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            abi::emit_call_label(ctx.emitter, "__rt_new_by_name");
            ctx.emitter.instruction(&format!("cbz x0, {}", miss_label));        // registry miss is PHP's class-not-found fatal for source-level dynamic construction
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Object(String::new()));
            ctx.emitter.instruction(&format!("b {}", done_label));              // skip the fatal path after a registry allocation
            ctx.emitter.label(&miss_label);
            emit_dynamic_new_class_not_found_fatal(ctx);
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdx", 8);
            abi::emit_call_label(ctx.emitter, "__rt_new_by_name");
            ctx.emitter.instruction("test rax, rax");                           // did the runtime class registry produce an object?
            ctx.emitter.instruction(&format!("jz {}", miss_label));             // registry miss is PHP's class-not-found fatal
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Object(String::new()));
            ctx.emitter.instruction(&format!("jmp {}", done_label));            // skip the fatal path after a registry allocation
            ctx.emitter.label(&miss_label);
            emit_dynamic_new_class_not_found_fatal(ctx);
            ctx.emitter.label(&done_label);
        }
    }
}
