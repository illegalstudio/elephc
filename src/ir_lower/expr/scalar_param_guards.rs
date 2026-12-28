//! Purpose:
//! Rejects a runtime-typed argument that a declared non-nullable scalar parameter refuses,
//! raising PHP's `f(): Argument #N ($name) must be of type T, U given, called in ...`.
//!
//! Called from:
//! - `call_arg_coercion::coerce_operands_to_params_guarded`, after every argument of the call
//!   was evaluated (positional, named and spread arguments alike), so a later argument's side
//!   effects precede the `TypeError` as in PHP.
//! - `call_arg_coercion::coerce_scalar_arg_to_param_storage`, at argument time, only for
//!   entries that do not normalize operands afterwards.
//! - `variadic_scalar_args`, for the arguments a declared scalar variadic collects.
//!
//! Key details:
//! - Only boxed `mixed`/union storage is checked; a statically typed argument emits nothing.
//!   The one exception is an array at a site the checker recorded: it is boxed first, so the
//!   check refuses it (`box_recorded_array_argument`).
//! - The check is one `Op::ScalarParamGuard` (no new basic block): codegen keeps the tag test
//!   inline and the `TypeError` construction in the function's out-of-line cold section. For
//!   `int`/`float` it also yields the converted value (PHP's numeric-string and float rules).
//! - The message reports the call's line (`LoweringContext::call_site_span`); an `int`
//!   binding's precision deprecation reports the parameter's declaration file and line, which
//!   the parser records per declaration (`install_param_decl_lines`).
//! - Coercive mode rejects every non-scalar (`null`, arrays, objects other than a `Stringable`
//!   bound to `string`, resources); `strict_types=1` additionally requires the exact scalar,
//!   with PHP's single `int`-to-`float` widening.
//! - User calls only (a `call_description` is set): builtins carry `declared_params: false`
//!   and extern calls clear `call_description`, so neither is ever guarded. Methods of the
//!   internal `ext/uri` prelude classes are skipped in coercive mode (PHP coerces `null` for
//!   them) and checked without a "called in" suffix under `strict_types=1`.
//! - PHP checks the parameter of the method selected at run time. A statically bound call
//!   (`A::m()`, `self::`, `parent::`, `new A`) names it exactly. For a virtual call (`$o->m()`,
//!   `static::m()`) every class the receiver can be is known at compile time: when an override
//!   binds the parameter differently (a wider type, or only another name in the message), the
//!   guard carries the receiver and a per-class table, read only on its cold path, so the
//!   inline tag test stays the same. A call whose selection is unknown (a bound callable) is
//!   left unchecked when an override differs.
//! - `?T`, unions, `mixed` and a `T $p = null` default stay accepting `null`.
//! - A collected argument ([`GuardSlot::Variadic`]) is reported by its number alone, without a
//!   parameter name, as PHP does.
//! - The checker records each such argument (`CheckResult::scalar_guard_arg_sites`) so the AST
//!   optimizer keeps the call `may_throw`; both sides share `types::param_binding`'s predicates.

use super::*;
use std::collections::HashMap;

thread_local! {
    /// Where each parameter of the program's functions and methods starts (its line, in the
    /// declaring file), keyed by the case-folded callee name the guard message uses (`f`,
    /// `C::m`); see [`install_param_decl_lines`].
    static PARAM_DECL_LINES: std::cell::RefCell<HashMap<String, Vec<Span>>> =
        std::cell::RefCell::new(HashMap::new());
    /// The PHP name of each include-variant function symbol, keyed by the case-folded symbol
    /// (`__elephc_include_variant_<hash>_f` -> `f`); see [`install_param_decl_lines`].
    static VARIANT_PUBLIC_NAMES: std::cell::RefCell<HashMap<String, String>> =
        std::cell::RefCell::new(HashMap::new());
}

/// Restores the previously installed parameter lines and variant names when dropped.
pub(crate) struct ParamDeclLinesScope {
    previous: Option<(HashMap<String, Vec<Span>>, HashMap<String, String>)>,
}

impl Drop for ParamDeclLinesScope {
    /// Reinstalls the tables that were active before this lowering run.
    fn drop(&mut self) {
        if let Some((lines, names)) = self.previous.take() {
            PARAM_DECL_LINES.with(|slot| slot.replace(lines));
            VARIANT_PUBLIC_NAMES.with(|slot| slot.replace(names));
        }
    }
}

/// Returns the PHP function name behind an include-variant symbol, as recorded by the
/// program's `FunctionVariantGroup`s (never parsed back out of the symbol's spelling).
pub(crate) fn variant_public_name(symbol: &str) -> Option<String> {
    VARIANT_PUBLIC_NAMES.with(|slot| slot.borrow().get(&crate::names::php_symbol_key(symbol)).cloned())
}

/// Installs, for one lowering run, where each declared parameter starts.
///
/// PHP raises the `int` precision deprecation ("Implicit conversion from float ... to int loses
/// precision") while binding the parameter, so it reports the PARAMETER's file and line, not
/// the call's. The AST keeps no span per parameter; the parser records the lines keyed by
/// declaration, and the declaration's span names its file (an included one too).
pub(crate) fn install_param_decl_lines(
    program: &[Stmt],
    classes: &HashMap<String, crate::types::ClassInfo>,
) -> ParamDeclLinesScope {
    let mut lines = HashMap::new();
    let mut groups = Vec::new();
    collect_param_decl_lines(program, classes, &mut lines, &mut groups);
    let names = groups.iter().flat_map(|(name, variants)| variants.iter()
        .map(|variant| (crate::names::php_symbol_key(variant), name.clone()))).collect();
    // A function an included file declares is lowered under a generated variant name, while
    // its guards name the PHP function: give that name the variant's sites when every
    // variant declares its parameters on the same lines of the same file.
    for (name, variants) in groups {
        let mut sites = variants.iter().map(|variant| lines.get(&crate::names::php_symbol_key(variant)));
        if let Some(Some(first)) = sites.next() {
            if sites.all(|other| other == Some(first)) {
                let first = first.clone();
                lines.insert(crate::names::php_symbol_key(&name), first);
            }
        }
    }
    ParamDeclLinesScope {
        previous: Some((
            PARAM_DECL_LINES.with(|slot| slot.replace(lines)),
            VARIANT_PUBLIC_NAMES.with(|slot| slot.replace(names)),
        )),
    }
}

/// Records the parameter sites of the declarations in `stmts`, including those an included
/// file, a namespace block or a conditional body declares.
///
/// A class's methods come from the checker's flattened declarations when it has them, so a
/// method a trait supplies is recorded under the using class (`C::m`), the name PHP reports.
fn collect_param_decl_lines(
    stmts: &[Stmt],
    classes: &HashMap<String, crate::types::ClassInfo>,
    lines: &mut HashMap<String, Vec<Span>>,
    groups: &mut Vec<(String, Vec<String>)>,
) {
    for stmt in stmts {
        match &stmt.kind {
            StmtKind::FunctionDecl { name, .. } => {
                if let Some(params) = param_sites(stmt.span) {
                    lines.insert(crate::names::php_symbol_key(name), params);
                }
            }
            StmtKind::ClassDecl { name, methods, .. } | StmtKind::EnumDecl { name, methods, .. } => {
                let methods = classes.get(name).map_or(methods.as_slice(), |info| info.method_decls.as_slice());
                for method in methods {
                    if let Some(params) = param_sites(method.span) {
                        lines.insert(
                            crate::names::php_symbol_key(&format!("{name}::{}", method.name)),
                            params,
                        );
                    }
                }
            }
            StmtKind::NamespaceBlock { body, .. } | StmtKind::Synthetic(body)
            | StmtKind::IncludeOnceGuard { body, .. } => collect_param_decl_lines(body, classes, lines, groups),
            StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
                collect_param_decl_lines(then_body, classes, lines, groups);
                for (_, body) in elseif_clauses {
                    collect_param_decl_lines(body, classes, lines, groups);
                }
                if let Some(body) = else_body {
                    collect_param_decl_lines(body, classes, lines, groups);
                }
            }
            StmtKind::FunctionVariantGroup { name, variants } => {
                groups.push((name.clone(), variants.clone()));
            }
            _ => {}
        }
    }
}

/// The start of each parameter of the declaration at `decl`, as spans in the declaring file.
fn param_sites(decl: Span) -> Option<Vec<Span>> {
    crate::parser::stmt::params::param_lines(decl).map(|lines| {
        lines.into_iter().map(|line| Span::new_in_source(line, decl.col, decl.source_id())).collect()
    })
}

/// Records the parameter lines of the closure at `span` under its PHP label, which is the
/// callee name its guards report (`{closure:file:line}`).
pub(super) fn register_closure_param_lines(display_name: &str, span: Span) {
    if let Some(sites) = param_sites(span) {
        PARAM_DECL_LINES.with(|slot| {
            slot.borrow_mut().insert(crate::names::php_symbol_key(display_name), sites);
        });
    }
}

/// Returns where parameter `index` of `callee` is declared, if known.
pub(super) fn param_decl_site(callee: &str, index: usize) -> Option<Span> {
    PARAM_DECL_LINES.with(|slot| {
        slot.borrow().get(&crate::names::php_symbol_key(callee)).and_then(|sites| sites.get(index).copied())
    })
}

/// Spells the callee of a parameter `TypeError`: an anonymous class's method is named by the
/// class alone (`class@anonymous`, `Parent@anonymous`), as PHP prints it, because the NUL in
/// the class's runtime name ends the string before `::method`.
pub(super) fn guard_callee_label(ctx: &LoweringContext<'_, '_>, callable: &str) -> String {
    match callable.split_once("::") {
        Some((class, _)) if crate::parser::is_anonymous_class_name(class) => ctx.php_class_label(class),
        _ => callable.to_string(),
    }
}

/// Names a method the way PHP's parameter `TypeError` does: `Declaring::method`, the class whose
/// body declares the implementation the receiver's class dispatches to (`A::m` for an inherited
/// `B::m`, the using class for a trait method), with the method's declared spelling. That is
/// also the key [`install_param_decl_lines`] records the parameter lines under.
pub(super) fn method_guard_description(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    method: &str,
    is_static: bool,
) -> String {
    let class_name = class_name.trim_start_matches('\\');
    let key = crate::names::php_symbol_key(method);
    let declaring = ctx.classes.get(class_name).and_then(|info| {
        // `is_static` describes the call form, not the method: `parent::m()` and `self::m()`
        // reach instance methods through the static form, so the other table is consulted
        // before the receiver class is taken for the declaring one.
        let (form, other) = if is_static {
            (&info.static_method_impl_classes, &info.method_impl_classes)
        } else {
            (&info.method_impl_classes, &info.static_method_impl_classes)
        };
        form.get(&key).or_else(|| other.get(&key))
    });
    let declaring = declaring.map(String::as_str).unwrap_or(class_name);
    let spelled = ctx.classes.get(declaring)
        .and_then(|info| info.method_decls.iter().find(|decl| crate::names::php_symbol_key(&decl.name) == key))
        .map_or(method, |decl| decl.name.as_str());
    format!("{declaring}::{spelled}")
}

/// Where the decision to guard one operand comes from.
#[derive(Clone, Copy, Debug)]
pub(super) enum GuardSource {
    /// The argument expression at this span: guarded only when the checker recorded it in
    /// `scalar_guard_arg_sites`, so a value the checker proved scalar costs nothing even when
    /// its storage widened to a boxed cell (a loop counter promoted for overflow, for example).
    Recorded(Span),
    /// An operand with no checker record of its own (a named argument, or an element of a
    /// spread): decided from the value's PHP type.
    Unrecorded,
    /// Never guarded (an omitted parameter's default, or a variadic tail).
    Skip,
    /// The caller already ran every check of the parameter, a scalar union's included.
    Checked,
}

/// Returns the declared scalar a runtime-typed argument must be checked against.
///
/// `None` means no guard is needed: the call is not a user call, the parameter accepts `null`
/// or is not a plain scalar (`param_binding::runtime_scalar_guard_param`), the value is not
/// boxed, or `source` says the value cannot hold a refused type.
pub(super) fn guarded_scalar_param(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: crate::ir::ValueId,
    source: GuardSource,
) -> Option<PhpType> {
    let description = ctx.call_description.as_deref()?;
    // The `ext/uri` classes are internal in PHP: in coercive mode a `null` argument is coerced
    // with a deprecation rather than refused, so their prelude methods keep the binding they
    // had before this guard existed. `strict_types=1` checks them like any callee.
    if is_internal_uri_callee(description) && !crate::source::current_strict_types() {
        return None;
    }
    let declared = crate::types::param_binding::runtime_scalar_guard_param(sig, index)?;
    if matches!(declared, PhpType::Union(_)) {
        // Scalar unions use the multi-member guard in call argument coercion, not the
        // single-scalar conversion instruction.
        return None;
    }
    // The check uses the signature lowering resolved from the receiver's static class, but PHP
    // binds the method the object selects at run time: an override may accept more.
    override_groups(ctx, description, sig, GuardSlot::Param(index), declared)?;
    if !matches!(
        ctx.builder.value_type(value),
        IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union)
    ) {
        return None;
    }
    let needed = match source {
        GuardSource::Recorded(span) if ctx.pipe_guard_arg_span != Some(span) => {
            ctx.scalar_guard_arg_sites.contains(&span)
        }
        GuardSource::Recorded(_) | GuardSource::Unrecorded => crate::types::param_binding::runtime_scalar_guard_needed(
            declared,
            &ctx.builder.value_php_type(value),
            crate::source::current_strict_types(),
        ),
        GuardSource::Skip | GuardSource::Checked => false,
    };
    needed.then(|| declared.clone())
}

/// Boxes an argument lowering knows to be an array when the checker recorded it for a runtime
/// scalar check, so that check runs and refuses it.
///
/// The checker types a local by everything stored into it on the paths that reach a join, while
/// lowering types each copy of the code after the join from the arm it was sunk into. An
/// argument the checker saw as `mixed` can therefore arrive here as a concrete array, on the
/// path where no other store ran: `$m = [1]; if ($c) { $m = $v; } f($m);` with a `string`
/// parameter. A statically typed argument emits no guard, so the array pointer used to be
/// passed as the declared scalar, and the callee read the array header as its value.
pub(super) fn box_recorded_array_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    arg: &Expr,
) -> LoweredValue {
    let is_array = matches!(value.ir_type, IrType::Heap(IrHeapKind::Array | IrHeapKind::Hash));
    if !is_array || ctx.call_description.is_none() || !ctx.scalar_guard_arg_sites.contains(&arg.span) {
        return value;
    }
    match crate::types::param_binding::runtime_scalar_guard_param(sig, index) {
        Some(declared) if !matches!(declared, PhpType::Union(_)) => {
            ctx.box_value_as_mixed(value, PhpType::Mixed, Some(arg.span))
        }
        _ => value,
    }
}

/// Returns whether `description` (`Class::method`) names a method of a class the compiler
/// injects as PHP-internal (`Exception`, SPL), whose `TypeError` ends at "given" in PHP.
pub(super) fn is_internal_class_callee(ctx: &LoweringContext<'_, '_>, description: &str) -> bool {
    description
        .rsplit_once("::")
        .is_some_and(|(class, _)| ctx.classes.get(class).is_some_and(|info| info.is_internal))
}

/// Returns whether `description` (`Class::method`) names a method of an internal URI class.
fn is_internal_uri_callee(description: &str) -> bool {
    description
        .rsplit_once("::")
        .is_some_and(|(class, _)| crate::uri_prelude::is_internal_uri_class(class))
}

/// How the method a call's scalar-parameter checks name is selected at run time; set beside
/// `LoweringContext::call_description` by the call lowering.
#[derive(Clone, Debug)]
pub(crate) enum GuardDispatch {
    /// The call names the method PHP runs: `A::m()`, `self::m()`, `parent::m()`, `new A()`.
    Exact,
    /// The receiver object's runtime class selects the method (`$o->m()`, `$o::s()`); `class`
    /// is the receiver's static class and `is_static` picks the static-method table.
    Receiver { receiver: crate::ir::ValueId, class: String, is_static: bool },
    /// The late-bound called class selects it (`static::s()`), within `class`'s subtree.
    LateStatic { class: String, is_static: bool },
}

/// What a guarded argument binds to.
#[derive(Clone, Copy, Debug)]
pub(super) enum GuardSlot {
    /// The regular parameter at this signature index.
    Param(usize),
    /// The declared scalar variadic; `argument` is the 1-based number PHP's message prints.
    Variadic { argument: usize },
}

impl GuardSlot {
    /// Returns the type `sig` checks this slot against, or `None` when it accepts more.
    fn declared(self, sig: &FunctionSig) -> Option<PhpType> {
        match self {
            Self::Param(index) => plain_scalar_guard_param(sig, index).cloned(),
            Self::Variadic { .. } => crate::types::param_binding::declared_scalar_variadic_element(sig),
        }
    }

    /// Returns the signature index of the parameter that takes the argument.
    fn param_index(self, sig: &FunctionSig) -> Option<usize> {
        match self {
            Self::Param(index) => Some(index),
            Self::Variadic { .. } => crate::types::signatures::variadic_param_index(sig),
        }
    }

    /// Returns the `TypeError` message up to the given value's type name.
    fn message_prefix(self, callee: &str, sig: &FunctionSig, declared: &PhpType) -> String {
        match self {
            Self::Param(index) => guard_message_prefix(callee, sig, index, declared),
            Self::Variadic { argument } => format!(
                "{callee}(): Argument #{argument} must be of type {}, ",
                crate::types::diagnostic_names::php_type_name(declared),
            ),
        }
    }

    /// Returns where the parameter of `callee` that takes the argument is declared, if known.
    fn decl_site(self, callee: &str, sig: &FunctionSig) -> Option<Span> {
        self.param_index(sig).and_then(|index| param_decl_site(callee, index))
    }
}

/// The receiver classes whose selected method binds a guarded parameter differently from the
/// method the call names: they accept the value as before this check existed (`accept`), or
/// refuse it with their own message and parameter line.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct OverrideGroup {
    accept: bool,
    classes: Vec<String>,
    prefix: String,
    site: Option<Span>,
}

/// The `TypeError` message up to the given value's type name for parameter `index` of `sig`,
/// named `callee` (`C::m(): Argument #1 ($s) must be of type string, `).
fn guard_message_prefix(callee: &str, sig: &FunctionSig, index: usize, declared: &PhpType) -> String {
    let argument = sig.params.iter().take(index).filter(|(name, _)| {
        name != crate::func_args::HIDDEN_ARGC_PARAM && name != crate::func_args::HIDDEN_ARGS_PARAM
    }).count() + 1;
    format!(
        "{callee}(): Argument #{argument} (${}) must be of type {}, ",
        sig.params[index].0,
        crate::types::diagnostic_names::php_type_name(declared),
    )
}

/// Returns the plain scalar (`int`, `float`, `string` or `bool`) parameter `index` of `sig` is
/// checked against by `Op::ScalarParamGuard`, or `None` when that instruction does not check it.
///
/// `param_binding::runtime_scalar_guard_param` also returns scalar unions (`?string`,
/// `int|string`), which call argument coercion checks with its multi-member guard instead. For
/// the override and dynamic-new decisions such a parameter is a wider one: it accepts values the
/// plain scalar refuses, as it did before unions were guarded at all.
pub(super) fn plain_scalar_guard_param(sig: &FunctionSig, index: usize) -> Option<&PhpType> {
    crate::types::param_binding::runtime_scalar_guard_param(sig, index)
        .filter(|declared| !matches!(declared, PhpType::Union(_)))
}

/// Decides how the check of `slot` follows the method PHP selects at run time.
///
/// `None` leaves the argument unchecked; `Some` with no group checks it as `description`
/// names it; each group lists the receiver classes whose selected method differs (see
/// [`GuardDispatch`]). A plain function (no `::`) has no overrides.
pub(super) fn override_groups(
    ctx: &LoweringContext<'_, '_>,
    description: &str,
    sig: &FunctionSig,
    slot: GuardSlot,
    declared: &PhpType,
) -> Option<Vec<OverrideGroup>> {
    if !description.contains("::") {
        return Some(Vec::new());
    }
    let (class, is_static) = match &ctx.call_guard_dispatch {
        Some(GuardDispatch::Exact) => return Some(Vec::new()),
        Some(GuardDispatch::Receiver { class, is_static, .. } | GuardDispatch::LateStatic { class, is_static }) => {
            (class.trim_start_matches('\\'), *is_static)
        }
        None => {
            return overrides_keep_scalar_param(ctx, description, slot, declared).then(Vec::new);
        }
    };
    let label = guard_callee_label(ctx, description);
    let default = OverrideGroup {
        accept: false,
        classes: Vec::new(),
        prefix: slot.message_prefix(&label, sig, declared),
        site: slot.decl_site(description, sig),
    };
    let mut groups: Vec<OverrideGroup> = Vec::new();
    for (name, selected, selected_description) in selectable_methods(ctx, description, class, is_static)? {
        let outcome = match slot.declared(selected) {
            // PHP requires an override's parameter to accept everything the overridden one
            // does, so a different guarded scalar cannot occur; stay unchecked if it does.
            Some(other) if other != *declared => return None,
            Some(_) => OverrideGroup {
                accept: false,
                classes: Vec::new(),
                prefix: slot.message_prefix(
                    &guard_callee_label(ctx, &selected_description),
                    selected,
                    declared,
                ),
                site: slot.decl_site(&selected_description, selected),
            },
            None => OverrideGroup { accept: true, classes: Vec::new(), prefix: String::new(), site: None },
        };
        add_override_group(&mut groups, &default, outcome, name);
    }
    // Only a receiver the guard can read selects a group at run time.
    if !groups.is_empty() && dispatch_receiver(ctx).is_none() {
        return None;
    }
    Some(groups)
}

/// Adds receiver class `class` to the group with `outcome`, unless it is the `default` one.
fn add_override_group(
    groups: &mut Vec<OverrideGroup>,
    default: &OverrideGroup,
    outcome: OverrideGroup,
    class: &str,
) {
    if outcome == *default {
        return;
    }
    match groups.iter_mut().find(|group| {
        group.accept == outcome.accept && group.prefix == outcome.prefix && group.site == outcome.site
    }) {
        Some(group) => group.classes.push(class.to_string()),
        None => groups.push(OverrideGroup { classes: vec![class.to_string()], ..outcome }),
    }
}

/// Lists, by class name, the receiver classes the current call can see at or below `class`,
/// each with the method PHP selects for it and that method's guard description. Empty when the
/// called method is private, `None` when `description` names no method.
fn selectable_methods<'c>(
    ctx: &'c LoweringContext<'_, '_>,
    description: &str,
    class: &str,
    is_static: bool,
) -> Option<Vec<(&'c String, &'c FunctionSig, String)>> {
    let (_, method) = description.rsplit_once("::")?;
    let method_key = crate::names::php_symbol_key(method);
    let class_key = crate::names::php_symbol_key(class);
    // `static::m()` on an instance method dispatches like `$this->m()`.
    let is_static = is_static
        && ctx.classes.get(class).is_none_or(|info| info.static_methods.contains_key(&method_key));
    // A private method is never overridden: a subclass's method of the same name is another
    // method, and the call runs the one its scope names. `static::m()` to a private static
    // method is the exception: php-src looks `m` up in the late-bound class, so a subclass's
    // redeclaration runs and its parameter is the one checked (`private_late_static_calls`).
    let late_static_lookup =
        is_static && matches!(ctx.call_guard_dispatch, Some(GuardDispatch::LateStatic { .. }));
    let (declaring, _) = description.rsplit_once("::")?;
    let private = !late_static_lookup && ctx.classes.get(declaring.trim_start_matches('\\')).is_some_and(|info| {
        let visibilities = if is_static { &info.static_method_visibilities } else { &info.method_visibilities };
        visibilities.get(&method_key) == Some(&crate::parser::ast::Visibility::Private)
    });
    if private {
        return Some(Vec::new());
    }
    let mut methods = Vec::new();
    let mut names = ctx.classes.keys().collect::<Vec<_>>();
    names.sort();
    for name in names {
        let info = &ctx.classes[name];
        let related = super::property_access::class_extends_class(ctx, name, class)
            || info.interfaces.iter().any(|interface| crate::names::php_symbol_key(interface) == class_key);
        // An abstract class has no instance of its own, but `static::` can name it.
        if !related || (info.is_abstract && !is_static) {
            continue;
        }
        let table = if is_static { &info.static_methods } else { &info.methods };
        let Some(selected) = table.get(&method_key) else {
            continue;
        };
        let selected_description = method_guard_description(ctx, name, method, is_static);
        methods.push((name, selected, selected_description));
    }
    Some(methods)
}

/// The receiver operand and table encoding of the current call's dispatch, if it has one.
fn dispatch_receiver(ctx: &LoweringContext<'_, '_>) -> Option<(char, Option<crate::ir::ValueId>)> {
    match &ctx.call_guard_dispatch {
        Some(GuardDispatch::Receiver { receiver, .. }) => Some(('o', Some(*receiver))),
        Some(GuardDispatch::LateStatic { .. }) => Some(('l', None)),
        _ => None,
    }
}

/// Encodes the per-class table after the message suffix: the receiver kind (`o`: the last
/// operand is the receiver object; `l`: the late-bound called class), then one record per
/// group (`a` accepts as an unchecked binding, `t` throws with its own prefix and line).
fn encode_override_groups(kind: char, groups: &[OverrideGroup]) -> String {
    let mut encoded = format!("\u{1e}{kind}");
    for group in groups {
        let site = group.site.map_or_else(String::new, |site| {
            format!("{}:{}:{}", site.line, site.col, site.source_id())
        });
        encoded.push_str(&format!(
            "\u{1d}{}\u{1c}{}\u{1c}{}\u{1c}{site}",
            if group.accept { 'a' } else { 't' },
            group.classes.join(","),
            group.prefix,
        ));
    }
    encoded
}

/// Returns whether the method `description` names (`Declaring::method`) is the one PHP binds
/// at run time for every receiver the call can see, so its parameter check is exact.
///
/// The check only knows the receiver's static class. When a subclass, or another class
/// implementing the interface, overrides the method, PHP checks the selected override instead:
/// a wider parameter (`mixed`, `?string`, a union) accepts values the declaring method refuses,
/// and even an identical one names its own class in the `TypeError`. Such a call is left
/// unchecked. A plain function (no `::`) has no overrides.
fn overrides_keep_scalar_param(
    ctx: &LoweringContext<'_, '_>,
    description: &str,
    slot: GuardSlot,
    declared: &PhpType,
) -> bool {
    let Some((declaring, method)) = description.rsplit_once("::") else {
        return true;
    };
    let declaring_key = crate::names::php_symbol_key(declaring);
    let method_key = crate::names::php_symbol_key(method);
    let is_declaring = |class: &str| crate::names::php_symbol_key(class) == declaring_key;
    ctx.classes.iter().all(|(class_name, info)| {
        let related = super::property_access::class_extends_class(ctx, class_name, declaring)
            || info.interfaces.iter().any(|interface| is_declaring(interface));
        if !related {
            return true;
        }
        let selected = [
            (info.methods.get(&method_key), info.method_impl_classes.get(&method_key)),
            (info.static_methods.get(&method_key), info.static_method_impl_classes.get(&method_key)),
        ];
        selected.into_iter().all(|(sig, implementation)| match sig {
            None => true,
            Some(sig) => implementation.map_or(is_declaring(class_name), |class| is_declaring(class))
                && slot.declared(sig).as_ref() == Some(declared),
        })
    })
}

/// Returns whether positional argument lowering at the current depth leaves guarded operands
/// boxed for `coerce_operands_to_params_guarded`, and with which source policy.
///
/// PHP evaluates every argument before the callee checks any parameter type, so a later
/// argument's side effects happen before the `TypeError`. Deferring the check (and the
/// `mixed`-to-`string` conversion it protects) to parameter-order normalization gives that
/// order; the flag is keyed by expression depth so nested calls inside an argument keep
/// their own policy.
pub(super) fn deferred_guard_source(ctx: &LoweringContext<'_, '_>, arg: &Expr) -> Option<GuardSource> {
    match ctx.scalar_guard_deferral {
        Some((depth, unrecorded)) if depth == ctx.expression_depth => Some(if unrecorded {
            GuardSource::Unrecorded
        } else {
            GuardSource::Recorded(arg.span)
        }),
        _ => None,
    }
}

/// Emits the runtime check for one argument as a single `Op::ScalarParamGuard`.
///
/// The instruction adds no basic block: codegen keeps the tag test inline and the rejection in
/// the function's cold section, which throws PHP's `TypeError` with the value's type name.
/// For an `int` or `float` parameter the instruction also yields the converted scalar, with
/// PHP's numeric-string rules, the lossy-conversion deprecation and the range check, and the
/// caller passes it instead of the box. For `string` and `bool` it yields nothing and the
/// existing conversion runs afterwards. Earlier arguments stay published when it throws; with
/// `release_on_refusal`, an owned operand that is not itself published is released before the
/// throw, together with `also_release`: the call's other unpublished owned operands, which no
/// cleanup root covers either (they become extra operands the refusal path releases).
pub(super) fn guard_scalar_param(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    index: usize,
    value: LoweredValue,
    source: GuardSource,
    span: Span,
    release_on_refusal: bool,
    also_release: &[crate::ir::ValueId],
) -> Option<LoweredValue> {
    let declared = guarded_scalar_param(ctx, sig, index, value.value, source)?;
    emit_slot_guard(
        ctx, sig, GuardSlot::Param(index), value, &declared, &declared, span, release_on_refusal,
        also_release,
    )
}

/// Emits the check of one boxed argument that `sig`'s declared scalar variadic collects.
///
/// `declared` is the variadic's `T` or `?T`; the caller binds a `null` for `?T` itself, so the
/// check is always against `T` while the message names the declaration. `argument` is the
/// 1-based number PHP reports. The caller keeps `value` published, so a refusal releases it
/// through the unwinder.
///
/// Returns `None` when the call has no PHP callee to name, or when the method PHP selects is
/// unknown: the caller then converts without a check. Otherwise the inner value is the
/// converted scalar for `int` and `float`, as in [`guard_scalar_param`].
pub(super) fn guard_variadic_argument(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: &PhpType,
    scalar: &PhpType,
    value: LoweredValue,
    argument: usize,
    span: Span,
) -> Option<Option<LoweredValue>> {
    let description = ctx.call_description.as_deref()?;
    if is_internal_uri_callee(description) && !crate::source::current_strict_types() {
        return None;
    }
    let slot = GuardSlot::Variadic { argument };
    override_groups(ctx, description, sig, slot, declared)?;
    Some(emit_slot_guard(ctx, sig, slot, value, declared, scalar, span, false, &[]))
}

/// Emits the `Op::ScalarParamGuard` of one call argument, with the message, call site and
/// per-class override table PHP's binding of `slot` needs.
///
/// `declared` is the type the message names and overrides are compared by, `scalar` the one the
/// value is checked against; they differ only for a `?T` variadic.
#[allow(clippy::too_many_arguments)]
fn emit_slot_guard(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    slot: GuardSlot,
    value: LoweredValue,
    declared: &PhpType,
    scalar: &PhpType,
    span: Span,
    release_on_refusal: bool,
    also_release: &[crate::ir::ValueId],
) -> Option<LoweredValue> {
    let callable = ctx.call_description.clone().unwrap_or_default();
    // A call whose receiver selects an override at run time carries the per-class table after
    // the suffix, and the receiver (if the table reads one) as the guard's last operand.
    let groups = override_groups(ctx, &callable, sig, slot, declared).unwrap_or_default();
    let (dispatch, dispatch_receiver) = match dispatch_receiver(ctx) {
        Some((kind, receiver)) if !groups.is_empty() => (encode_override_groups(kind, &groups), receiver),
        _ => (String::new(), None),
    };
    let source_path = ctx.source_path().unwrap_or("unknown").to_string();
    // PHP's "called in" names the line where the call starts, not the argument's line. An
    // internal method's refusal (`Exception::__construct()`, a URI method under
    // `strict_types=1`) has no such suffix.
    let line = ctx.call_site_span.map_or(span.line, |call| call.line);
    let prefix = slot.message_prefix(&guard_callee_label(ctx, &callable), sig, declared);
    let suffix = if is_internal_uri_callee(&callable) || is_internal_class_callee(ctx, &callable) {
        format!(" given{dispatch}")
    } else {
        format!(" given, called in {source_path} on line {line}{dispatch}")
    };
    // The instruction's span is the site its diagnostics report: an `int` binding's precision
    // deprecation names the parameter's declaration file and line, as in PHP.
    let diagnostic_span = match scalar {
        PhpType::Int => slot.decl_site(&callable, sig).unwrap_or(span),
        _ => span,
    };
    emit_scalar_guard(
        ctx, value, scalar, &prefix, &suffix, span,
        ScalarGuardEmit {
            release_on_refusal,
            also_release: also_release.to_vec(),
            diagnostic_span,
            complete: false,
            dispatch_receiver,
            position: None,
        },
    )
}

/// Emits the check of one element unpacked into the declared scalar variadic of `sig`.
///
/// `position` holds the element's 1-based argument number, which PHP's message prints without
/// a parameter name (`f(): Argument #3 must be of type int, string given`). The caller keeps
/// `value` published, so a refusal releases nothing here. Returns the converted scalar for
/// `int` and `float`; an accepted `string` or `bool` element still needs its conversion.
/// `declared` is the type the message names and `scalar` the one checked: for `?T` the caller
/// has already let `null` through.
pub(super) fn guard_variadic_element(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: &PhpType,
    scalar: &PhpType,
    value: LoweredValue,
    position: crate::ir::ValueId,
    span: Span,
) -> Option<LoweredValue> {
    let callable = ctx.call_description.clone().unwrap_or_default();
    let named = variadic_element_group(ctx, &callable, sig, declared);
    let groups = variadic_override_groups(ctx, sig, declared);
    let (dispatch, dispatch_receiver) = match dispatch_receiver(ctx) {
        Some((kind, receiver)) if !groups.is_empty() => (encode_override_groups(kind, &groups), receiver),
        _ => (String::new(), None),
    };
    let prefix = named.prefix;
    let suffix = format!(
        " given, called in {} on line {}{dispatch}",
        ctx.source_path().unwrap_or("unknown"),
        span.line,
    );
    let declaration = named.site.filter(|_| *scalar == PhpType::Int);
    emit_scalar_guard(
        ctx, value, scalar, &prefix, &suffix, span,
        ScalarGuardEmit {
            release_on_refusal: false,
            also_release: Vec::new(),
            diagnostic_span: declaration.unwrap_or(span),
            complete: false,
            dispatch_receiver,
            position: Some(position),
        },
    )
}

/// How a refused element of the scalar variadic of `sig` is reported when `callee` is called.
fn variadic_element_group(
    ctx: &LoweringContext<'_, '_>,
    callee: &str,
    sig: &FunctionSig,
    declared: &PhpType,
) -> OverrideGroup {
    OverrideGroup {
        accept: false,
        classes: Vec::new(),
        prefix: format!(
            "{}(): Argument #{} must be of type {}, ",
            guard_callee_label(ctx, callee),
            crate::ir::SCALAR_PARAM_GUARD_POSITION,
            crate::types::diagnostic_names::php_type_name(declared),
        ),
        site: crate::types::signatures::variadic_param_index(sig)
            .and_then(|index| param_decl_site(callee, index)),
    }
}

/// Groups the receiver classes whose selected method binds the elements of the scalar variadic
/// of `sig` differently from the method the call names: `accept` for one whose collector is
/// not declared the same (`mixed`, `?string` for `string`, undeclared), the others under their own name.
fn variadic_override_groups(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: &PhpType,
) -> Vec<OverrideGroup> {
    let (class, is_static) = match &ctx.call_guard_dispatch {
        Some(GuardDispatch::Receiver { class, is_static, .. } | GuardDispatch::LateStatic { class, is_static }) => {
            (class.trim_start_matches('\\'), *is_static)
        }
        _ => return Vec::new(),
    };
    let description = ctx.call_description.as_deref().unwrap_or_default();
    let default = variadic_element_group(ctx, description, sig, declared);
    let mut groups = Vec::new();
    for (name, selected, callee) in selectable_methods(ctx, description, class, is_static).unwrap_or_default() {
        let outcome = if crate::types::param_binding::runtime_scalar_variadic_element(selected).as_ref()
            == Some(declared)
        {
            variadic_element_group(ctx, &callee, selected, declared)
        } else {
            OverrideGroup { accept: true, classes: Vec::new(), prefix: String::new(), site: None }
        };
        add_override_group(&mut groups, &default, outcome, name);
    }
    groups
}

/// Selects how the elements of the scalar variadic `declared` bind when the receiver may run an
/// override that declares another one (`?string` or `mixed` over `string`).
///
/// Returns a slot and a list: the slot holds 0 for `declared`, or 1 + an index in the list, whose
/// entry is the scalar the override declares (`None` when it takes the elements unconverted).
/// `None` when every method the call can run declares the same scalar.
pub(super) fn select_variadic_override(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    declared: &PhpType,
    span: Span,
) -> Option<(String, Vec<Option<PhpType>>)> {
    let overrides = variadic_override_groups(ctx, sig, declared);
    if !overrides.iter().any(|group| group.accept) {
        return None;
    }
    let receiver = dispatch_receiver(ctx)?.1;
    let mut elements = Vec::new();
    let tests = variadic_override_tests(ctx, declared, receiver.is_some(), &mut elements);
    let zero = emit_i64_at_span(ctx, 0, span);
    let slot = ctx.declare_hidden_temp(PhpType::Int);
    ctx.store_local(&slot, zero, PhpType::Int, Some(span));
    for (class, choice) in tests {
        let selected = match receiver {
            Some(receiver) => {
                let class = ctx.intern_class_name(&class);
                ctx.emit_value(
                    Op::InstanceOf, vec![receiver], Some(Immediate::Data(class)), PhpType::Bool,
                    Op::InstanceOf.default_effects(), Some(span),
                )
            }
            None => lower_expr(ctx, &Expr::new(ExprKind::BinaryOp {
                left: Box::new(Expr::new(ExprKind::ClassConstant { receiver: StaticReceiver::Static }, span)),
                op: BinOp::StrictEq,
                right: Box::new(Expr::new(ExprKind::StringLiteral(class), span)),
            }, span)),
        };
        let matched = ctx.builder.create_named_block("variadic.override.match", Vec::new());
        let next = ctx.builder.create_named_block("variadic.override.next", Vec::new());
        super::dynamic_spreads::conditional(ctx, selected.value, matched, next);
        ctx.builder.position_at_end(matched);
        let choice = emit_i64_at_span(ctx, choice as i64, span);
        ctx.store_local(&slot, choice, PhpType::Int, Some(span));
        super::dynamic_spreads::branch(ctx, next);
        ctx.builder.position_at_end(next);
    }
    Some((slot, elements))
}

/// Lists the class tests that choose the override's binding, in the order they have to run, and
/// fills `elements` with the bindings that differ from `declared`.
///
/// `by_instance` tests use `instanceof`, which a subclass passes too: they go from the base
/// classes down, so the most derived match wins, and skip a class that binds as its parent does.
/// Otherwise each class is compared by name.
fn variadic_override_tests(
    ctx: &LoweringContext<'_, '_>,
    declared: &PhpType,
    by_instance: bool,
    elements: &mut Vec<Option<PhpType>>,
) -> Vec<(String, usize)> {
    let (class, is_static) = match &ctx.call_guard_dispatch {
        Some(GuardDispatch::Receiver { class, is_static, .. } | GuardDispatch::LateStatic { class, is_static }) => {
            (class.trim_start_matches('\\'), *is_static)
        }
        _ => return Vec::new(),
    };
    let description = ctx.call_description.as_deref().unwrap_or_default();
    let mut choices = Vec::new();
    for (name, selected, _) in selectable_methods(ctx, description, class, is_static).unwrap_or_default() {
        let element = crate::types::param_binding::runtime_scalar_variadic_element(selected);
        let choice = if element.as_ref() == Some(declared) {
            0
        } else {
            1 + elements.iter().position(|known| *known == element).unwrap_or_else(|| {
                elements.push(element);
                elements.len() - 1
            })
        };
        choices.push((name, choice));
    }
    if !by_instance {
        return choices.into_iter()
            .filter(|(_, choice)| *choice != 0)
            .map(|(name, choice)| (name.clone(), choice))
            .collect();
    }
    let parent = |name: &str| ctx.classes.get(name).and_then(|info| info.parent.as_deref());
    let depth = |name: &str| std::iter::successors(parent(name), |name| parent(name)).count();
    let inherited = |name: &str| parent(name)
        .and_then(|parent| choices.iter().find(|(known, _)| known.as_str() == parent))
        .map_or(0, |(_, choice)| *choice);
    let mut tests = choices.iter()
        .filter(|(name, choice)| *choice != inherited(name))
        .map(|(name, choice)| (depth(name), (*name).clone(), *choice))
        .collect::<Vec<_>>();
    tests.sort();
    tests.into_iter().map(|(_, name, choice)| (name, choice)).collect()
}

/// Per-site options of [`emit_scalar_guard`].
#[derive(Clone)]
pub(crate) struct ScalarGuardEmit {
    /// Release an owned operand no cleanup root covers when the check refuses it.
    pub(crate) release_on_refusal: bool,
    /// The call's other unpublished owned operands, also released when the check refuses.
    pub(crate) also_release: Vec<crate::ir::ValueId>,
    /// The span the instruction's diagnostics (the int precision deprecation) report.
    pub(crate) diagnostic_span: Span,
    /// `prefix` is the whole refusal message, thrown without the refused value's type name
    /// (a declared scalar local's `Typed local $t expects int`).
    pub(crate) complete: bool,
    /// The receiver a per-class override table in `suffix` reads, passed as the last operand.
    pub(crate) dispatch_receiver: Option<crate::ir::ValueId>,
    /// The argument number `prefix` prints at `SCALAR_PARAM_GUARD_POSITION` (a variadic element).
    pub(crate) position: Option<crate::ir::ValueId>,
}

/// Emits one `Op::ScalarParamGuard` checking `value` against the declared scalar `declared`
/// under the current file's `strict_types` mode; a refused value throws `TypeError` with
/// `prefix` + its PHP type name + `suffix`.
///
/// Shared by argument binding and declared return boundaries. For `int`/`float` it returns the
/// converted scalar and releases an owned temporary box, which has no reader left.
pub(crate) fn emit_scalar_guard(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    declared: &PhpType,
    prefix: &str,
    suffix: &str,
    span: Span,
    options: ScalarGuardEmit,
) -> Option<LoweredValue> {
    let declared = declared.clone();
    let mode = match declared {
        PhpType::Str => 's',
        PhpType::Int => 'i',
        PhpType::Float => 'f',
        _ => 'b',
    };
    let mode = if crate::source::current_strict_types() { mode.to_ascii_uppercase() } else { mode };
    // An owned operand no cleanup root covers is released by the refusal itself, so a
    // `TypeError` does not leak it (the accepting path keeps the ordinary ownership flow).
    let mut releases = Vec::new();
    if options.release_on_refusal && ctx.value_is_owning_temporary(value) {
        releases.push(value.value);
    }
    releases.extend(options.also_release.iter().copied());
    let release = if releases.is_empty() { "" } else { "r" };
    let complete = if options.complete { "c" } else { "" };
    let numbered = if options.position.is_some() { "p" } else { "" };
    // Operand 0 is the checked value, operand 1 the `p` flag's argument number; with the `r`
    // flag the rest are released on refusal, except a receiver the per-class table reads,
    // which comes last.
    let mut guard_operands = vec![value.value];
    guard_operands.extend(options.position);
    guard_operands.extend(releases);
    guard_operands.extend(options.dispatch_receiver);
    let encoded = format!("{mode}{release}{complete}{numbered}\u{1f}{prefix}\u{1f}{suffix}");
    let data = ctx.intern_string(&encoded);
    if matches!(declared, PhpType::Int | PhpType::Float) {
        let converted = ctx.emit_value(
            Op::ScalarParamGuard,
            guard_operands.clone(),
            Some(Immediate::Data(data)),
            declared,
            Op::ScalarParamGuard.default_effects(),
            Some(options.diagnostic_span),
        );
        // The scalar replaces the box, so an owned temporary box has no reader left; a box
        // rooted for a call (a borrow) retires with that call's owners.
        if ctx.value_is_owning_temporary(value) {
            crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
        }
        return Some(converted);
    }
    ctx.emit_void(
        Op::ScalarParamGuard,
        guard_operands,
        Some(Immediate::Data(data)),
        Op::ScalarParamGuard.default_effects(),
        Some(span),
    );
    None
}
