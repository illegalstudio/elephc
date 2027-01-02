//! Purpose:
//! Injects the Reflection extension: ordinary PHP classes over compile-time declaration records.
//!
//! Called from:
//! - `crate::pipeline::compile()` and the test front ends through `inject_if_used`, after
//!   include resolution and before name resolution.
//!
//! Key details:
//! - Injection is pay-for-use: a program that never spells a reflector carries nothing, and
//!   declaration reachability drops the methods a program cannot call.
//! - The classes read `crate::ir_lower::reflection_metadata`, which writes the functions named
//!   with [`PLACEHOLDER_PREFIX`] once every declaration is lowered.
//! - Programs that reach `eval()` use the slot-populated classes of the checker instead, because
//!   interpreted code reads reflection objects through their slots.
//! - In those, attributes of a constant live on a hidden function named with
//!   [`CONSTANT_ATTRIBUTE_PREFIX`]; its metadata reports `Attribute::TARGET_CONSTANT`.

use crate::names::php_symbol_key;
use crate::parser::ast::{Attribute, AttributeGroup, ExprKind, Program, Stmt, StmtKind, TypeExpr};
use crate::synthetic_class::*;

pub(crate) mod arity;
mod constant;
mod generated;
mod lazy;
mod versions;

/// The prelude group id used by declaration reachability.
pub(crate) const PRELUDE_GROUP: &str = "reflection";

/// Names the hidden functions that carry the attributes of global constants.
pub(crate) const CONSTANT_ATTRIBUTE_PREFIX: &str = "__elephc_refl_constant_attributes_";

std::thread_local! {
    /// Whether the compile on this thread uses the PHP reflectors.
    static ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Returns whether this compile's reflectors are the prelude's PHP classes.
///
/// When false, the checker injects the older slot-populated classes, which programs that reach
/// the eval bridge still need: interpreted code reads reflection objects through their slots.
pub(crate) fn active() -> bool {
    ACTIVE.with(std::cell::Cell::get)
}

/// Selects the reflection model for the compile running on this thread.
pub(crate) fn set_active(active: bool) {
    ACTIVE.with(|cell| cell.set(active));
}

std::thread_local! {
    /// Whether the program can write a property through a reflector.
    static WRITES_PROPERTIES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Returns whether a reflector can store a value the checker does not see into a property.
///
/// Untyped properties then need storage that holds any PHP value.
pub(crate) fn writes_properties() -> bool {
    active() && WRITES_PROPERTIES.with(std::cell::Cell::get)
}

/// Records whether the program can call one of the reflector methods that write a property.
///
/// It names one, or it calls something whose name only the running program knows.
fn record_property_writes(usage: &crate::prelude_prune::usage::Usage) {
    let writes = ["setvalue", "setrawvalue", "setrawvaluewithoutlazyinitialization", "setstaticpropertyvalue"]
        .iter()
        .any(|name| usage.methods.contains(*name) || usage.literals.contains(*name));
    WRITES_PROPERTIES.with(|cell| cell.set(writes || usage.dynamic_function_call));
}

std::thread_local! {
    /// Whether the program can make an object lazy.
    static LAZY_OBJECTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The prelude function that decides what an access to a lazy object addresses.
pub(crate) const LAZY_TOUCH_FUNCTION: &str = "__elephc_lazy_touch";

/// Returns whether an object of this program can be lazy, which every access then checks.
pub(crate) fn lazy_objects() -> bool {
    active() && LAZY_OBJECTS.with(std::cell::Cell::get)
}

/// Records whether the program can call one of the methods that make an object lazy.
///
/// Only the names count: a program that builds the name of the method from parts is refused at
/// run time, like one that runs on a PHP version without lazy objects.
fn record_lazy_objects(usage: &crate::prelude_prune::usage::Usage, version: elephc_builtin_contract::PhpVersion) -> bool {
    let makes = version >= elephc_builtin_contract::PhpVersion::Php84
        && ["newLazyGhost", "newLazyProxy", "resetAsLazyGhost", "resetAsLazyProxy"].iter().any(|name| {
            usage.methods.contains(&php_symbol_key(name))
                || usage.literals.iter().any(|literal| literal.eq_ignore_ascii_case(name))
        });
    LAZY_OBJECTS.with(|cell| cell.set(makes));
    makes
}

/// Prefix of the prelude functions whose bodies EIR lowering generates from the declarations.
pub(crate) const PLACEHOLDER_PREFIX: &str = "__elephc_refl_x_";

/// Prefix of the prelude functions lowered in place to one EIR operation.
pub(crate) const PRIMITIVE_PREFIX: &str = "__elephc_refl_op_";

/// Returns whether `name` is a prelude function whose source body is only a stub.
pub(crate) fn is_placeholder(name: &str) -> bool {
    active() && (name.starts_with(PLACEHOLDER_PREFIX) || name.starts_with(PRIMITIVE_PREFIX))
}

/// Returns the `Class::method` a checker's callee description names when the prelude implements it.
///
/// PHP implements these methods in C, so a wrong call is an exception at run time.
pub(crate) fn engine_method(description: &str) -> Option<&str> {
    let method = description.rsplit(' ').next()?.trim_matches('\'');
    described_method(description).is_some_and(|(class, _)| is_engine_class(class)).then_some(method)
}

/// Splits the `Class::method` a callee description ends with.
pub(crate) fn described_method(description: &str) -> Option<(&str, &str)> {
    description.rsplit(' ').next()?.trim_matches('\'').split_once("::")
}

/// Returns whether `class` is one of the reflectors.
pub(crate) fn is_engine_class(class: &str) -> bool {
    active()
        && elephc_builtin_contract::lookup_class(class.trim_start_matches('\\'))
            .is_some_and(|class| class.module.registered_name() == "Reflection")
}

/// Returns whether the program wrote `stmt`, as opposed to a prelude parsed or built by the compiler.
pub(crate) fn is_program_source(stmt: &Stmt) -> bool {
    // Some preludes keep PHP's mode for their run-time checks and mark themselves with the
    // position of the opening tag, where no declaration can start.
    let opening_tag = (stmt.span.line, stmt.span.col) == (1, 1);
    stmt.source_mode != crate::source::SourceMode::Internal && stmt.span.is_from_source() && !opening_tag
}

/// Returns whether code outside the reflectors can run a function through one of them.
///
/// The reflectors' own bodies name `invoke()` and build a `ReflectionMethod` in every program
/// that reflects, so they say nothing about what the program does.
pub(crate) fn program_invokes_through_reflection(program: &[Stmt]) -> bool {
    let mut constructs = false;
    let mut invokes = false;
    for stmt in program {
        let name = match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } | StmtKind::ClassDecl { name, .. } => name.trim_start_matches('\\'),
            _ => "",
        };
        let own = active()
            && !is_program_source(stmt)
            && (name.starts_with("Reflect") || name.starts_with("__elephc_refl") || name == "__elephc_invoke");
        if !own {
            let hazards = crate::optimize::reachability::usage::scan_stmt(stmt).hazards;
            constructs |= hazards.reflection_callable_class;
            invokes |= hazards.reflection_invoke_name;
        }
    }
    constructs && invokes
}

/// Collects the names the program itself spells, leaving out compiler preludes.
pub(crate) fn user_usage(program: &[Stmt]) -> crate::prelude_prune::usage::Usage {
    let source: Vec<Stmt> = program.iter().filter(|stmt| is_program_source(stmt)).cloned().collect();
    crate::prelude_prune::usage::collect(&source)
}

/// Returns whether the program can reflect a builtin function it never names.
///
/// Either it lists them, or it hands a reflector a value only the running program knows.
pub(crate) fn reflects_any_function(usage: &crate::prelude_prune::usage::Usage) -> bool {
    let built_by_name = ["reflectionfunction", "reflectionparameter"]
        .iter()
        .any(|class| usage.literals.iter().any(|literal| literal.eq_ignore_ascii_case(class)));
    usage.functions.contains("get_defined_functions")
        || usage.reflects_unknown_function
        || (built_by_name
            && (usage.constructs_dynamic_class
                || ["newinstance", "newinstanceargs"].iter().any(|method| usage.methods.contains(*method))))
}

/// Folded names of the engine's attribute classes, which `newInstance()` reaches unnamed.
const ENGINE_ATTRIBUTES: [&str; 8] = [
    "allowdynamicproperties", "attribute", "delayedtargetvalidation", "deprecated", "nodiscard", "override",
    "returntypewillchange", "sensitiveparameter",
];

/// Returns the folded names of the class-likes a reflector of this program can be asked about.
///
/// Those are the ones the program declares, names or spells in a string; `None` stands for every
/// class-like, which a program that lists the declared classes can reach. Reflectors only used as
/// such are left out: reflecting them takes their name in a string or a `::class` read, or a
/// `ReflectionObject` over a reflector.
pub(crate) fn reflected_class_names(
    program: &[Stmt],
    usage: &crate::prelude_prune::usage::Usage,
) -> Option<std::collections::HashSet<String>> {
    let lists = ["get_declared_classes", "get_declared_interfaces"].iter().any(|name| usage.functions.contains(*name))
        || (usage.classes.contains("reflectionextension")
            && ["getclasses", "getclassnames", "__tostring"].iter().any(|name| usage.methods.contains(*name)));
    if lists {
        return None;
    }
    let mut names: std::collections::HashSet<String> =
        usage.literals.iter().map(|name| php_symbol_key(name)).collect();
    names.extend(
        usage
            .classes
            .iter()
            .map(|name| php_symbol_key(name))
            .filter(|name| usage.classes.contains("reflectionobject") || !name.starts_with("reflect")),
    );
    // An array cast makes a `stdClass` and a closure expression a `Closure`, both unnamed.
    names.extend(["stdclass", "closure"].map(str::to_string));
    if usage.methods.contains("newinstance") {
        names.extend(ENGINE_ATTRIBUTES.map(str::to_string));
    }
    collect_declared_classes(program, &mut names);
    Some(names)
}

/// Adds the folded names of the class-likes the program's own statements declare.
fn collect_declared_classes(program: &[Stmt], names: &mut std::collections::HashSet<String>) {
    for stmt in program {
        match &stmt.kind {
            StmtKind::ClassDecl { name, .. }
            | StmtKind::InterfaceDecl { name, .. }
            | StmtKind::TraitDecl { name, .. }
            | StmtKind::EnumDecl { name, .. } if is_program_source(stmt) => {
                names.insert(php_symbol_key(name.trim_start_matches('\\')));
            }
            StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body)
            | StmtKind::IncludeOnceGuard { body, .. } => collect_declared_classes(body, names),
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                collect_declared_classes(then_body, names);
                elseif_clauses.iter().for_each(|(_, body)| collect_declared_classes(body, names));
                else_body.iter().for_each(|body| collect_declared_classes(body, names));
            }
            _ => {}
        }
    }
}

/// Adds the folded names of the functions the program's own statements declare.
pub(crate) fn collect_declared_functions(program: &[Stmt], names: &mut std::collections::HashSet<String>) {
    for stmt in program {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } if is_program_source(stmt) => {
                names.insert(php_symbol_key(name.trim_start_matches('\\')));
            }
            StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body)
            | StmtKind::IncludeOnceGuard { body, .. } => collect_declared_functions(body, names),
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                collect_declared_functions(then_body, names);
                elseif_clauses.iter().for_each(|(_, body)| collect_declared_functions(body, names));
                else_body.iter().for_each(|body| collect_declared_functions(body, names));
            }
            _ => {}
        }
    }
}

/// One global constant the program declares with `const` or a literal `define()`.
#[derive(Clone, Debug)]
struct UserConstant {
    name: String,
    /// `None` is the entry script, whose path only the runtime knows.
    file: Option<String>,
    attributes: Vec<AttributeGroup>,
}

/// What a program asks of the reflectors, which decides whether it gets them and which parts.
#[derive(Debug, Default)]
pub struct Demand {
    usage: crate::prelude_prune::usage::Usage,
    names_reflection: bool,
    evaluates: bool,
    reflects_coroutines: bool,
    declares_constant_reflector: bool,
    constants: Vec<UserConstant>,
}

impl Demand {
    /// Collects the demand of `program`.
    pub(crate) fn scan(program: &[Stmt]) -> Self {
        let usage = crate::prelude_prune::usage::collect(program);
        let evaluates = crate::ir_lower::body_contains_eval_call(program);
        let mut constants = Vec::new();
        if evaluates {
            collect_constants(program, "", &mut constants);
        }
        Self {
            names_reflection: crate::types::checker::usage_names_reflection(&usage),
            evaluates,
            reflects_coroutines: reflects_coroutines(program, &usage),
            declares_constant_reflector: declares_class(program, "ReflectionConstant"),
            constants,
            usage,
        }
    }

    /// Adds the demand of the files the autoloader loads, which `other` was collected from.
    ///
    /// That program repeats this one's statements, so a constant already known is not added.
    fn include(&mut self, other: &Self) {
        self.names_reflection |= other.names_reflection;
        self.evaluates |= other.evaluates;
        self.reflects_coroutines |= other.reflects_coroutines;
        self.declares_constant_reflector |= other.declares_constant_reflector;
        for constant in &other.constants {
            if !self.constants.iter().any(|known| known.name == constant.name) {
                self.constants.push(constant.clone());
            }
        }
        let (usage, added) = (&mut self.usage, &other.usage);
        usage.functions.extend(added.functions.iter().cloned());
        usage.classes.extend(added.classes.iter().cloned());
        usage.methods.extend(added.methods.iter().cloned());
        usage.literals.extend(added.literals.iter().cloned());
        usage.reflected_functions.extend(added.reflected_functions.iter().cloned());
        usage.dynamic_function_call |= added.dynamic_function_call;
        usage.constructs_dynamic_class |= added.constructs_dynamic_class;
        usage.reflects_unknown_function |= added.reflects_unknown_function;
    }
}

/// Prepends the reflectors when `program` can name one, or returns it unchanged.
///
/// `autoloaded` is the demand of the class files the autoloader loads after this point. A program
/// with `eval()` keeps the slot-populated classes and only receives `ReflectionConstant`, which
/// those lack.
pub fn inject_if_used(
    program: Program,
    autoloaded: Option<&Demand>,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    set_active(false);
    crate::compiler_stack::with_compiler_stack(|| {
        let mut demand = Demand::scan(&program);
        if let Some(autoloaded) = autoloaded {
            demand.include(autoloaded);
        }
        let usage = &demand.usage;
        if !demand.evaluates {
            if !demand.names_reflection {
                return program;
            }
            let mut declarations = declarations();
            if !demand.reflects_coroutines {
                declarations = without_coroutines(declarations);
            }
            keep_named_builtin_runners(&mut declarations, usage);
            let version = crate::codegen_support::compile_php_version();
            if record_lazy_objects(usage, version) {
                lazy::install(&mut declarations);
            }
            versions::keep_surface_of(&mut declarations, version);
            drop_later_deprecations(&mut declarations, version);
            if crate::codegen_support::exception_ignore_args() {
                hide_trace_arguments(&mut declarations);
            }
            set_active(true);
            record_property_writes(usage);
            inventory.record_program(PRELUDE_GROUP, &declarations);
            declarations.extend(program);
            return declarations;
        }
        let key = php_symbol_key("ReflectionConstant");
        let named = usage.classes.contains(&key) || usage.literals.contains(&key);
        if !named || demand.declares_constant_reflector {
            return program;
        }
        let extensions = ["getextension", "getextensionname"].iter().any(|method| usage.methods.contains(*method))
            || usage.dynamic_function_call;
        let mut declarations =
            with_synthetic_spans(|| internal_declarations(|| constant::declarations(&demand.constants, extensions)));
        versions::keep_surface_of(&mut declarations, crate::codegen_support::compile_php_version());
        inventory.record_program(PRELUDE_GROUP, &declarations);
        declarations.extend(program);
        declarations
    })
}

/// Returns the reflectors, built once and copied into each program that uses them.
fn declarations() -> Program {
    static DECLARATIONS: std::sync::OnceLock<Program> = std::sync::OnceLock::new();
    DECLARATIONS.get_or_init(|| with_synthetic_spans(generated::declarations)).clone()
}

/// Builds the reflectors under the mode of ordinary PHP code.
///
/// They call methods on `mixed` values and pass `mixed` to typed parameters the way a program
/// does; the internal mode resolves both statically instead.
fn ordinary_declarations(build: impl FnOnce() -> Program) -> Program {
    use crate::source::{with_parse_mode, SourceMode, SourceProfile};
    let mut declarations = with_parse_mode(SourceProfile::new(SourceMode::Php), build);
    // A class without a position is one the checker built in, whose calls bind differently.
    for stmt in &mut declarations {
        stmt.span = crate::span::Span::synthetic();
    }
    declarations
}

/// Fits the table `ReflectionFunction::invoke()` runs builtins with to the ones the program names.
///
/// The prelude's own runners stay for those names only; pruning then drops the functions behind
/// the others. Every other builtin the program can run gets a closure over it, `name(...)`, which
/// is what links its implementation.
fn keep_named_builtin_runners(declarations: &mut Program, usage: &crate::prelude_prune::usage::Usage) {
    let keeps_all = reflects_any_function(usage) || usage.methods.contains("getfunctions");
    let runs = ["invoke", "invokeargs", "getclosure"].iter().any(|method| {
        usage.methods.contains(*method) || usage.literals.iter().any(|name| name.eq_ignore_ascii_case(method))
    });
    for stmt in declarations {
        let StmtKind::FunctionDecl { name, body, .. } = &mut stmt.kind else { continue };
        if name != "__elephc_refl_run" {
            continue;
        }
        for stmt in body {
            let StmtKind::Switch { cases, .. } = &mut stmt.kind else { continue };
            let mut own = std::collections::HashSet::new();
            cases.retain(|(labels, _)| {
                labels.iter().any(|label| {
                    let ExprKind::StringLiteral(name) = &label.kind else { return false };
                    own.insert(name.clone());
                    keeps_all || usage.literals.contains(name)
                })
            });
            if runs {
                let mut names: Vec<_> = linked_builtins(usage).into_iter().filter(|name| !own.contains(name)).collect();
                names.sort();
                cases.extend(names.into_iter().map(|name| {
                    (vec![e_str(&name)], vec![s_return(e_function_closure(&name))])
                }));
            }
        }
    }
}

/// Builtins whose closure, `name(...)`, gives PHP's result for arguments of any type known only
/// when the program runs, in byte order.
///
/// The backend lowers the others for a direct call, from the types or literals written there, so a
/// reflector refuses to run them instead of returning something else.
const RUNNABLE_BUILTINS: [&str; 249] = [
    "abs", "acos", "acosh", "addcslashes", "addslashes", "array_all", "array_any", "array_change_key_case",
    "array_find", "array_find_key", "array_first", "array_flip", "array_is_list", "array_key_exists",
    "array_key_first", "array_key_last", "array_keys", "array_last", "array_merge", "array_product",
    "array_rand", "array_reduce", "array_reverse", "array_search", "array_slice", "array_sum", "array_udiff",
    "array_udiff_assoc", "array_udiff_uassoc", "array_uintersect", "array_uintersect_assoc",
    "array_uintersect_uassoc", "array_values", "array_walk", "asin", "asinh", "atan", "atan2", "atanh",
    "base64_decode", "base64_encode", "base_convert", "basename", "bin2hex", "bindec", "boolval", "ceil",
    "checkdate", "chop", "chr", "chunk_split", "class_exists", "convert_uudecode", "convert_uuencode", "cos",
    "cosh", "crc32", "ctype_alnum", "ctype_alpha", "ctype_cntrl", "ctype_digit", "ctype_graph", "ctype_lower",
    "ctype_print", "ctype_punct", "ctype_space", "ctype_upper", "ctype_xdigit", "date",
    "date_default_timezone_get", "date_default_timezone_set", "decbin", "dechex", "decoct", "deg2rad",
    "dirname", "doubleval", "enum_exists", "escapeshellarg", "escapeshellcmd", "exp", "explode", "expm1",
    "extension_loaded", "fdiv", "file_exists", "floatval", "floor", "fmod", "fnmatch", "fpow",
    "function_exists", "gc_collect_cycles", "gc_enabled", "get_class", "get_parent_class", "getcwd", "getdate",
    "getenv", "gethostname", "gettype", "gmdate", "gmmktime", "hash", "hash_equals", "hash_file", "hash_hmac",
    "hebrev", "hex2bin", "hexdec", "html_entity_decode", "htmlentities", "htmlspecialchars",
    "htmlspecialchars_decode", "http_build_query", "hypot", "implode", "in_array", "intdiv", "interface_exists",
    "intval", "is_a", "is_array", "is_bool", "is_callable", "is_countable", "is_dir", "is_double",
    "is_executable", "is_file", "is_finite", "is_float", "is_infinite", "is_int", "is_integer", "is_iterable",
    "is_link", "is_long", "is_nan", "is_null", "is_numeric", "is_object", "is_readable", "is_resource",
    "is_scalar", "is_string", "is_subclass_of", "is_writable", "iterator_to_array", "json_decode",
    "json_encode", "json_last_error", "json_last_error_msg", "json_validate", "key_exists", "lcfirst",
    "levenshtein", "localtime", "log", "log10", "log1p", "long2ip", "ltrim", "md5", "metaphone", "mktime",
    "mt_rand", "nl2br", "number_format", "octdec", "ord", "parse_url", "php_uname", "pi", "print_r", "putenv",
    "quotemeta", "rad2deg", "rand", "random_int", "range", "rawurldecode", "rawurlencode", "round", "rtrim",
    "serialize", "sha1", "similar_text", "sin", "sinh", "sizeof", "soundex", "sqrt", "str_contains",
    "str_decrement", "str_ends_with", "str_increment", "str_ireplace", "str_pad", "str_repeat", "str_replace",
    "str_rot13", "str_split", "str_starts_with", "strcasecmp", "strchr", "strcmp", "strcoll", "strip_tags",
    "stripcslashes", "stripos", "stripslashes", "stristr", "strlen", "strnatcasecmp", "strnatcmp",
    "strncasecmp", "strncmp", "strpbrk", "strpos", "strrchr", "strrev", "strripos", "strrpos", "strstr",
    "strtolower", "strtotime", "strtoupper", "strtr", "strval", "substr", "substr_compare", "substr_count",
    "substr_replace", "sys_get_temp_dir", "tan", "tanh", "time", "trait_exists", "trim", "ucfirst", "ucwords",
    "unpack", "unserialize", "urldecode", "urlencode", "usleep", "version_compare", "wordwrap",
];

/// Returns the folded names of the builtins the program can run through a function reflector.
///
/// A name written in `new ReflectionFunction('md5')` is one for certain. Any other string may be
/// ordinary text, so it counts only when the program reflects a name computed at run time and
/// linking the builtin adds no library.
fn linked_builtins(usage: &crate::prelude_prune::usage::Usage) -> std::collections::HashSet<String> {
    use crate::builtins::registry;
    let callable = |name: &String| {
        RUNNABLE_BUILTINS.binary_search(&name.as_str()).is_ok() && registry::first_class_callable_sig(name).is_some()
    };
    let mut names: std::collections::HashSet<String> =
        usage.reflected_functions.iter().filter(|name| callable(name)).cloned().collect();
    if reflects_any_function(usage) {
        names.extend(usage.literals.iter().map(|name| php_symbol_key(name)).filter(|name| {
            callable(name)
                && registry::lookup(name).is_some_and(registry::builtin_requirements_are_empty)
                && registry::callable_wrapper_prelude_helpers(name).is_empty()
        }));
    }
    names
}

/// Removes `#[Deprecated]` from the methods PHP deprecated after `version`.
///
/// Their bodies compare `PHP_VERSION_ID` before they emit the notice.
fn drop_later_deprecations(declarations: &mut Program, version: elephc_builtin_contract::PhpVersion) {
    let is_later = |attribute: &Attribute| {
        attribute.name.as_str().trim_start_matches('\\') == "Deprecated"
            && attribute.args.iter().any(|argument| {
                matches!(&argument.kind, ExprKind::NamedArg { name, value } if name == "since"
                    && matches!(&value.kind, ExprKind::StringLiteral(since)
                        if elephc_builtin_contract::PhpVersion::parse(since).is_some_and(|since| since > version)))
            })
    };
    for stmt in declarations {
        let StmtKind::ClassDecl { methods, .. } = &mut stmt.kind else { continue };
        for method in methods {
            for group in &mut method.attributes {
                group.attributes.retain(|attribute| !is_later(attribute));
            }
            method.attributes.retain(|group| !group.attributes.is_empty());
        }
    }
}

/// Keeps argument values out of the frame a refused reflected call adds to its trace.
fn hide_trace_arguments(declarations: &mut Program) {
    for stmt in declarations {
        let StmtKind::FunctionDecl { name, body, .. } = &mut stmt.kind else { continue };
        if name == "__elephc_refl_ignore_args" {
            *body = vec![s_return(e_bool(true))];
        }
    }
}

/// Leaves out what only `ReflectionGenerator` and `ReflectionFiber` use.
fn without_coroutines(mut declarations: Program) -> Program {
    const PARTS: [&str; 5] = ["coroutine", "op_trace", "delegates", "generator", "entry_file"];
    declarations.retain(|stmt| match &stmt.kind {
        StmtKind::ClassDecl { name, .. } => name != "ReflectionGenerator" && name != "ReflectionFiber",
        StmtKind::FunctionDecl { name, .. } => !PARTS.iter().any(|part| name.contains(part)),
        _ => true,
    });
    declarations
}

/// Returns whether the program can reach `ReflectionGenerator` or `ReflectionFiber`.
///
/// Reading another stack's frames makes every function keep a snapshot of its arguments, so
/// other programs do not get the two classes at all.
fn reflects_coroutines(program: &[Stmt], usage: &crate::prelude_prune::usage::Usage) -> bool {
    ["reflectiongenerator", "reflectionfiber"]
        .iter()
        .any(|name| usage.classes.contains(*name) || usage.literals.iter().any(|literal| literal.eq_ignore_ascii_case(name)))
        || reflected_class_names(program, usage).is_none()
}

/// Returns whether the program itself declares the global class `name`.
fn declares_class(program: &[Stmt], name: &str) -> bool {
    program.iter().any(|stmt| match &stmt.kind {
        StmtKind::ClassDecl { name: declared, .. } => declared.eq_ignore_ascii_case(name),
        StmtKind::NamespaceBlock { name: None, body } => declares_class(body, name),
        StmtKind::IncludeOnceGuard { body, .. } | StmtKind::Synthetic(body) => declares_class(body, name),
        _ => false,
    })
}

/// Collects top-level constants, qualifying each with the namespace in force.
fn collect_constants(program: &[Stmt], namespace: &str, out: &mut Vec<UserConstant>) {
    let mut namespace = namespace.to_string();
    for stmt in program {
        match &stmt.kind {
            StmtKind::NamespaceDecl { name } => {
                namespace = name.as_ref().map(|name| name.as_canonical()).unwrap_or_default();
            }
            StmtKind::NamespaceBlock { name, body } => {
                let inner = name.as_ref().map(|name| name.as_canonical()).unwrap_or_default();
                collect_constants(body, &inner, out);
            }
            StmtKind::IncludeOnceGuard { body, .. } | StmtKind::Synthetic(body) => {
                collect_constants(body, &namespace, out);
            }
            StmtKind::ConstDecl { name, .. } => out.push(UserConstant {
                name: if namespace.is_empty() { name.clone() } else { format!("{namespace}\\{name}") },
                file: crate::source::canonical_span_source_path(stmt.span),
                attributes: stmt.attributes.clone(),
            }),
            StmtKind::ExprStmt(expr) => {
                if let ExprKind::FunctionCall { name, args } = &expr.kind {
                    if name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("define") {
                        if let Some(ExprKind::StringLiteral(constant)) = args.first().map(|arg| &arg.kind) {
                            out.push(UserConstant {
                                name: constant.trim_start_matches('\\').to_string(),
                                file: crate::source::canonical_span_source_path(stmt.span),
                                attributes: Vec::new(),
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeSet, HashMap};

    /// The runnable builtins stay sorted, which their lookup relies on, and exist in the registry.
    #[test]
    fn runnable_builtins_are_sorted_and_callable() {
        assert!(RUNNABLE_BUILTINS.is_sorted());
        for name in RUNNABLE_BUILTINS {
            assert!(crate::builtins::registry::first_class_callable_sig(name).is_some(), "{name}");
        }
    }

    /// Every private slot of a reflector, inherited or its own, is hidden from dumps and casts.
    #[test]
    fn the_catalog_hides_every_private_slot() {
        let program = declarations();
        let mut classes = HashMap::new();
        for stmt in &program {
            if let StmtKind::ClassDecl { name, extends, properties, .. } = &stmt.kind {
                let slots: Vec<&str> =
                    properties.iter().map(|property| property.name.as_str()).filter(|name| name.starts_with("__")).collect();
                classes.insert(name.as_str(), (extends.as_ref().map(|parent| parent.as_str()), slots));
            }
        }
        assert!(classes.len() > 20, "the prelude declares the whole family");
        for name in classes.keys() {
            let mut slots = BTreeSet::new();
            let mut current = Some(*name);
            while let Some((parent, own)) = current.and_then(|name| classes.get(name.trim_start_matches('\\'))) {
                slots.extend(own.iter().copied());
                current = *parent;
            }
            let hidden: BTreeSet<&str> = elephc_builtin_contract::lookup_class(name)
                .map(|contract| contract.hidden_properties.iter().copied().collect())
                .unwrap_or_default();
            assert_eq!(hidden, slots, "{name}");
        }
    }
}
