//! Purpose:
//! Raises the catchable errors PHP throws when an argument cannot be bound to a parameter, and
//! applies the weak-mode scalar conversions that decide whether a value is refused.
//!
//! Called from:
//! - The user-callable, compiled-function and compiled-method argument binders.
//! - Declared return and typed property checks, for the scalar conversions.
//!
//! Key details:
//! - A user callable refuses an argument from inside its own frame: the error is located at the
//!   declaration, the message names the calling line, and the trace holds the refused call.
//! - An internal function refuses it from the calling line, without a suffix.
//! - A callback started by the engine (`array_map()`, `usort()`, ...) has no calling line.

use super::*;
use crate::context::EvalFunctionArgsFrame;
use crate::interpreter::builtins::{eval_dispatch_php_error, E_DEPRECATED};

/// Where a user callable is declared and how PHP shows a call to it in a backtrace.
#[derive(Clone, Copy)]
pub(in crate::interpreter) struct EvalCalleeDeclaration<'a> {
    pub(in crate::interpreter) file: Option<&'static str>,
    pub(in crate::interpreter) line: i64,
    pub(in crate::interpreter) class: Option<&'a str>,
    pub(in crate::interpreter) object: Option<RuntimeCellHandle>,
    pub(in crate::interpreter) is_static: bool,
}

/// How PHP words the calling line of a refused call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EvalCallOrigin {
    /// The callee is an internal function: its errors never name the calling line.
    Internal,
    /// PHP code called a user function or method.
    PhpCode,
    /// The engine called a user callback, so there is no calling line to name.
    Engine,
}

/// The callable an argument is bound for, as its argument errors describe it.
#[derive(Clone, Copy)]
pub(in crate::interpreter) struct EvalCallee<'a> {
    name: &'a str,
    origin: EvalCallOrigin,
    declaration: Option<EvalCalleeDeclaration<'a>>,
    passed: &'a [RuntimeCellHandle],
}

impl<'a> From<&'a str> for EvalCallee<'a> {
    /// Describes an internal function or method.
    fn from(name: &'a str) -> Self {
        Self { name, origin: EvalCallOrigin::Internal, declaration: None, passed: &[] }
    }
}

impl<'a> EvalCallee<'a> {
    /// Describes a callable declared by interpreted code.
    pub(in crate::interpreter) fn declared(name: &'a str, declaration: EvalCalleeDeclaration<'a>) -> Self {
        Self { name, origin: EvalCallOrigin::PhpCode, declaration: Some(declaration), passed: &[] }
    }

    /// Describes a compiled function or method of the program, whose declaration line is unknown.
    pub(in crate::interpreter) fn compiled(name: &'a str) -> Self {
        Self { name, origin: EvalCallOrigin::PhpCode, declaration: None, passed: &[] }
    }

    /// Describes a registered compiled function: internal, or one of the program's own.
    pub(in crate::interpreter) fn native_function(function: &'a NativeFunction) -> Self {
        if function.is_internal() { Self::from(function.name()) } else { Self::compiled(function.name()) }
    }

    /// Describes a registered compiled method (`Class::method`) by the kind of its class.
    pub(in crate::interpreter) fn native_method(name: &'a str) -> Self {
        if native_method_is_internal(name) { Self::from(name) } else { Self::compiled(name) }
    }

    /// Marks a call the engine makes itself, such as an `array_map()` callback.
    pub(in crate::interpreter) fn called_by_engine(mut self, engine: bool) -> Self {
        if engine && self.origin == EvalCallOrigin::PhpCode {
            self.origin = EvalCallOrigin::Engine;
        }
        self
    }

    /// Attaches the arguments of the call, which the error's trace shows.
    pub(in crate::interpreter) fn passing(mut self, passed: &'a [RuntimeCellHandle]) -> Self {
        self.passed = passed;
        self
    }

    /// Returns the PHP-visible name.
    pub(in crate::interpreter) fn name(&self) -> &'a str {
        self.name
    }

    /// Enters the callee's declaration, where PHP converts the arguments of a call to PHP code.
    pub(in crate::interpreter) fn enter_declaration(&self) -> Option<SiteGuard> {
        self.declaration.map(|declaration| SiteGuard::enter(declaration.file, declaration.line))
    }

    /// Returns the file and line of the call when PHP names them.
    fn calling_site(&self, context: &ElephcEvalContext) -> Option<(String, i64)> {
        (self.origin == EvalCallOrigin::PhpCode)
            .then(|| context.diagnostic_site())
            .filter(|(file, _)| !file.is_empty())
    }

    /// Throws `class_name` from the callee's declaration, with the refused call in its trace.
    fn throw<T>(
        &self,
        class_name: &str,
        message: &str,
        context: &mut ElephcEvalContext,
        values: &mut impl RuntimeValueOps,
    ) -> Result<T, EvalStatus> {
        // A compiled callable's declaration comes from what the program registered.
        let compiled = (self.declaration.is_none() && self.origin != EvalCallOrigin::Internal)
            .then(|| context.native_declaration_site(self.name))
            .flatten();
        let declaration = self.declaration.or_else(|| {
            compiled.map(|site| EvalCalleeDeclaration {
                file: Some(site.file),
                line: site.line,
                class: site.name.split_once("::").map(|(class, _)| class),
                object: None,
                is_static: site.is_static,
            })
        });
        let Some(declaration) = declaration else {
            return eval_throw_builtin_exception(class_name, message, context, values);
        };
        // The frame reads its arguments as surplus values, so an empty scope is enough. They
        // stay borrowed from the caller, which is why the popped cells are not released.
        let scope = ElephcEvalScope::new();
        let mut frame = EvalFunctionArgsFrame::new(Vec::new(), self.passed.len(), self.passed.to_vec());
        frame.bind_scope(&scope);
        // The frame takes its function name from the context, which a compiled callee has not set.
        if let Some(site) = compiled {
            context.push_function(site.name);
        }
        context.push_function_args_with_backtrace(
            frame,
            declaration.class.map(|class| class.trim_start_matches('\\').to_string()),
            declaration.object,
            declaration.is_static,
        );
        let site = SiteGuard::enter(declaration.file, declaration.line);
        let result = eval_throw_builtin_exception(class_name, message, context, values);
        drop(site);
        let _borrowed = context.pop_function_args();
        if compiled.is_some() {
            context.pop_function();
        }
        result
    }
}

/// Reports whether `name` is a cookie function, whose parameters PHP declares non-nullable.
pub(in crate::interpreter) fn is_cookie_function(name: &str) -> bool {
    ["setcookie", "setrawcookie"].iter().any(|cookie| name.eq_ignore_ascii_case(cookie))
}

/// Returns the type PHP declares for a parameter of a provided function.
///
/// The cookie functions and `ob_gzhandler()` declare their parameters nullable to reproduce the
/// deprecated coercion of `null`, which PHP's own declaration does not spell out.
fn php_declared_type(name: &str, declared: String) -> String {
    if !is_cookie_function(name) && !name.eq_ignore_ascii_case("ob_gzhandler") {
        return declared;
    }
    declared
        .trim_start_matches('?')
        .split('|')
        .filter(|member| !matches!(*member, "null" | "void"))
        .collect::<Vec<_>>()
        .join("|")
}

/// Raises PHP's catchable `TypeError` for an argument its declared type refuses.
pub(in crate::interpreter) fn eval_throw_argument_type_error<'a, T>(
    callee: impl Into<EvalCallee<'a>>,
    number: usize,
    parameter: Option<&str>,
    ty: &EvalParameterType,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let callee = callee.into();
    let name = eval_boundary_callable_label(callee.name, context);
    let parameter = parameter.map(|name| format!(" (${name})")).unwrap_or_default();
    let expected = php_declared_type(callee.name, eval_boundary_type_label(ty, None, None, context)?);
    let given = eval_given_type_name(value, context, values)?;
    let called = callee
        .calling_site(context)
        .map(|(file, line)| format!(", called in {file} on line {line}"))
        .unwrap_or_default();
    callee.throw(
        "TypeError",
        &format!("{name}(): Argument #{number}{parameter} must be of type {expected}, {given} given{called}"),
        context,
        values,
    )
}

/// Raises PHP's `ArgumentCountError` for a user callable missing a required argument.
///
/// A named call names the first unbound slot (`f(): Argument #1 ($a) not passed`) and is refused
/// by the caller; a positional call reports the counts from inside the callee.
pub(in crate::interpreter) fn eval_throw_missing_argument<'a, T>(
    callee: impl Into<EvalCallee<'a>>,
    named_hole: Option<(usize, &str)>,
    passed: usize,
    required: usize,
    regular: usize,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let callee = callee.into();
    let name = eval_boundary_callable_label(callee.name, context);
    if let Some((position, parameter)) = named_hole {
        let message = format!("{name}(): Argument #{} (${parameter}) not passed", position + 1);
        return eval_throw_argument_count_error(&message, context, values);
    }
    let called = callee
        .calling_site(context)
        .map(|(file, line)| format!(" in {file} on line {line}"))
        .unwrap_or_default();
    let kind = if required == regular { "exactly" } else { "at least" };
    callee.throw(
        "ArgumentCountError",
        &format!("Too few arguments to function {name}(), {passed} passed{called} and {kind} {required} expected"),
        context,
        values,
    )
}

/// Refuses a call to a compiled callable that leaves a required parameter unbound.
///
/// `max` is `None` for a variadic one. An internal callable counts its arguments the way PHP's
/// parameter parser words it (`strcoll() expects exactly 2 arguments, 1 given`).
pub(in crate::interpreter) fn eval_throw_missing_native_argument<T>(
    callee: EvalCallee<'_>,
    named_hole: Option<(usize, &str)>,
    passed: usize,
    required: usize,
    regular: usize,
    max: Option<usize>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    if callee.origin == EvalCallOrigin::Internal && named_hole.is_none() {
        if let Some(message) = eval_internal_arity_refusal(callee.name, required, max, passed) {
            return eval_throw_argument_count_error(&message, context, values);
        }
    }
    eval_throw_missing_argument(callee, named_hole, passed, required, regular, context, values)
}

/// Tells a compiled method of a PHP class from one of a class the program declares.
pub(in crate::interpreter) fn native_method_is_internal(name: &str) -> bool {
    name.rsplit_once("::").is_some_and(|(class, _)| eval_reflection_class_like_is_internal(class))
}

/// Refuses a named argument that no parameter declares.
pub(in crate::interpreter) fn eval_throw_unknown_named_argument<T>(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_error(&format!("Unknown named parameter ${name}"), context, values)
}

/// Refuses a named argument whose parameter already received one.
pub(in crate::interpreter) fn eval_throw_overwritten_argument<T>(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_error(
        &format!("Named parameter ${name} overwrites previous argument"),
        context,
        values,
    )
}

/// Refuses a value passed where a by-reference parameter needs a variable.
pub(in crate::interpreter) fn eval_throw_unreferenceable_argument<T>(
    callee: &str,
    number: usize,
    parameter: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let name = eval_boundary_callable_label(callee, context);
    let parameter = parameter.map(|name| format!(" (${name})")).unwrap_or_default();
    eval_throw_error(
        &format!("{name}(): Argument #{number}{parameter} could not be passed by reference"),
        context,
        values,
    )
}

/// Converts a scalar for a declared type the way PHP's weak mode does, or refuses it.
///
/// The order is PHP's, whatever order the union was written in: `int`, `float`, `string`, then
/// `bool`. A numeric string given to `int|float` keeps the kind it spells. `null` is never
/// converted here. Returns `None` when no member of the type accepts the value.
pub(in crate::interpreter) fn eval_weak_scalar_conversion(
    variants: &[EvalParameterTypeVariant],
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let accepts = |wanted: &EvalParameterTypeVariant| variants.contains(wanted);
    let accepts_float = accepts(&EvalParameterTypeVariant::Float);
    let tag = values.type_tag(value)?;
    if tag == EVAL_TAG_OBJECT {
        if accepts(&EvalParameterTypeVariant::String) && eval_object_has_to_string(value, context, values)? {
            return eval_string_context_value(value, context, values).map(Some);
        }
        return Ok(None);
    }
    if !matches!(tag, EVAL_TAG_INT | EVAL_TAG_FLOAT | EVAL_TAG_STRING | EVAL_TAG_BOOL) {
        return Ok(None);
    }
    let text = if tag == EVAL_TAG_STRING { Some(values.string_bytes(value)?) } else { None };
    let number = match &text {
        Some(bytes) => eval_numeric_text(bytes),
        None if tag == EVAL_TAG_FLOAT => {
            Some(EvalNumericText::Float(f64::from_bits(values.raw_value_word(value)?)))
        }
        None => None,
    };
    if accepts(&EvalParameterTypeVariant::Int) {
        match number {
            Some(EvalNumericText::Int(integer)) => return values.int(integer).map(Some),
            Some(EvalNumericText::Float(float)) if !accepts_float && float_fits_php_int(float) => {
                if float.trunc() != float
                    && crate::eval_php_profile::eval_reports_conversion_deprecations()
                {
                    let source = match &text {
                        Some(bytes) => format!("float-string \"{}\"", String::from_utf8_lossy(bytes)),
                        None => format!("float {}", String::from_utf8_lossy(&values.string_bytes(value)?)),
                    };
                    eval_dispatch_php_error(
                        &format!("Implicit conversion from {source} to int loses precision"),
                        E_DEPRECATED,
                        context,
                        values,
                    )?;
                }
                return values.int(float.trunc() as i64).map(Some);
            }
            None if tag == EVAL_TAG_BOOL => return values.cast_int(value).map(Some),
            _ => {}
        }
    }
    if accepts_float {
        match number {
            Some(EvalNumericText::Int(integer)) => return values.float(integer as f64).map(Some),
            Some(EvalNumericText::Float(float)) => return values.float(float).map(Some),
            None if tag != EVAL_TAG_STRING => return values.cast_float(value).map(Some),
            None => {}
        }
    }
    if accepts(&EvalParameterTypeVariant::String) {
        return eval_scalar_to_string(value, context, values).map(Some);
    }
    if accepts(&EvalParameterTypeVariant::Bool) {
        return eval_scalar_to_bool(value, context, values).map(Some);
    }
    Ok(None)
}

/// Casts a value to string, raising the `NAN` warning where an error handler may throw.
pub(in crate::interpreter) fn eval_scalar_to_string(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if eval_warned_about_nan(value, "string", context, values)? {
        return values.string("NAN");
    }
    values.cast_string(value)
}

/// Casts a value to bool, raising the `NAN` warning where an error handler may throw.
pub(in crate::interpreter) fn eval_scalar_to_bool(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if eval_warned_about_nan(value, "bool", context, values)? {
        return values.bool_value(true);
    }
    values.cast_bool(value)
}

/// Tests a condition, raising the `NAN` warning where an error handler may throw.
pub(in crate::interpreter) fn eval_truthy(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(eval_warned_about_nan(value, "bool", context, values)? || values.truthy(value)?)
}

/// Reports PHP 8.5's coercion warning when the value is `NAN`, and returns whether it did.
///
/// The compiled runtime warns too, but an exception thrown by an error handler it calls
/// would cross the interpreter's frames, where no `catch` of the fragment can see it.
pub(in crate::interpreter) fn eval_warned_about_nan(
    value: RuntimeCellHandle,
    target: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if crate::eval_php_profile::eval_php_version_id() < 80_500
        || values.type_tag(value)? != EVAL_TAG_FLOAT
        || !f64::from_bits(values.raw_value_word(value)?).is_nan()
    {
        return Ok(false);
    }
    eval_dispatch_php_error(
        &format!("unexpected NAN value was coerced to {target}"),
        E_WARNING,
        context,
        values,
    )?;
    Ok(true)
}

/// The number a PHP numeric string spells.
#[derive(Debug, PartialEq)]
enum EvalNumericText {
    Int(i64),
    Float(f64),
}

/// Reads a whole numeric string, or returns `None` for one PHP refuses as an argument.
fn eval_numeric_text(bytes: &[u8]) -> Option<EvalNumericText> {
    let float = numeric_text_float(bytes)?;
    let integer = std::str::from_utf8(bytes).ok().and_then(|text| {
        text.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}')).parse().ok()
    });
    Some(integer.map_or(EvalNumericText::Float(float), EvalNumericText::Int))
}

/// Mirrors Zend's inclusive lower bound and exclusive rounded upper bound for doubles.
fn float_fits_php_int(value: f64) -> bool {
    value.is_finite() && value >= i64::MIN as f64 && value < -(i64::MIN as f64)
}

/// Takes the marker left by an engine-made call, so nested calls are not mistaken for one.
pub(in crate::interpreter) fn take_engine_call(context: &mut ElephcEvalContext) -> bool {
    context.set_engine_call(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A numeric string keeps its integer or float spelling, and trailing text is refused.
    #[test]
    fn numeric_text_keeps_its_kind() {
        assert_eq!(eval_numeric_text(b" 12 "), Some(EvalNumericText::Int(12)));
        assert_eq!(eval_numeric_text(b"1e3"), Some(EvalNumericText::Float(1000.0)));
        assert_eq!(eval_numeric_text(b"1.5"), Some(EvalNumericText::Float(1.5)));
        assert_eq!(eval_numeric_text(b"12abc"), None);
        assert_eq!(eval_numeric_text(b""), None);
    }

    /// Doubles outside the integer range, infinities and NaN never convert to `int`.
    #[test]
    fn only_representable_doubles_fit_an_int() {
        assert!(float_fits_php_int(-9_223_372_036_854_775_808.0));
        assert!(!float_fits_php_int(9_223_372_036_854_775_808.0));
        assert!(!float_fits_php_int(f64::NAN));
        assert!(!float_fits_php_int(f64::INFINITY));
    }
}
