//! Purpose:
//! Builds and patches checker metadata for PHP builtin exception types.
//! Supplies synthetic declarations or contract validation for classes and interfaces that user code may reference.
//!
//! Called from:
//! - `crate::types::checker::builtin_types`
//! - `crate::types::checker::driver::init`
//!
//! Key details:
//! - Dummy AST members carry type contracts only; runtime behavior is implemented elsewhere.

use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{
    ClassMethod, ClassProperty, Expr, ExprKind, PropertyHooks, Stmt, StmtKind, TypeExpr, Visibility,
};
use crate::types::PhpType;

use super::super::Checker;

/// Returns a synthetic `ClassProperty` AST node for PHP's protected Exception `$message` field.
pub(super) fn builtin_exception_message_property() -> ClassProperty {
    ClassProperty {
        name: "message".to_string(),
        visibility: Visibility::Protected,
        set_visibility: None,
        type_expr: None,
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(
            ExprKind::StringLiteral(String::new()),
            crate::span::Span::dummy(),
        )),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Builds the statements run before the native Throwable initialization of `class_name`'s constructor.
///
/// They read the argument count from the hidden collector, throw php's catchable
/// `ArgumentCountError` for a fourth argument, and bind `MESSAGE_GIVEN_PARAM` to whether any
/// argument was passed (the native initializer keeps the receiver's message when it was not).
fn constructor_prologue(class_name: &str) -> Vec<Stmt> {
    use crate::parser::ast::{BinOp, CastType};
    use crate::synthetic_class::{e_binop, e_call, e_cast, e_index, e_int, e_new_fq, e_str, e_var, s_assign, s_if, s_throw};
    let argc = "__elephc_ctor_argc#gen";
    vec![
        s_assign(argc, e_cast(CastType::Int, e_index(e_var(crate::func_args::HIDDEN_ARGS_PARAM), e_int(0)))),
        s_if(
            e_binop(e_var(argc), BinOp::Gt, e_int(3)),
            // One `sprintf` call, not a concat chain: each concat leaves a transient string whose
            // release is a `__rt_heap_kind` probe, which this body (emitted into every program)
            // would then carry.
            vec![s_throw(e_new_fq("ArgumentCountError", vec![e_call(
                "sprintf",
                vec![
                    e_str(&format!("{class_name}::__construct() expects at most 3 arguments, %d given")),
                    e_var(argc),
                ],
            )]))],
            vec![],
            None,
        ),
        s_assign(
            crate::codegen_support::throwable_layout::MESSAGE_GIVEN_PARAM,
            e_cast(CastType::Int, e_binop(e_var(argc), BinOp::Gt, e_int(0))),
        ),
    ]
}

/// Returns a synthetic `ClassMethod` AST node for the `__construct` method of builtin Exception classes.
/// Takes `message` (string, default `""`), `code` (int, default `0`), and `previous`
/// (`?Throwable`, default `null`) — matching PHP's `Exception::__construct` arity.
pub(super) fn builtin_exception_constructor_method(class_name: &str) -> ClassMethod {
    ClassMethod {
        type_params: Vec::new(),
        name: "__construct".to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![
            (
                "message".to_string(),
                Some(TypeExpr::Str),
                Some(Expr::new(
                    ExprKind::StringLiteral(String::new()),
                    crate::span::Span::dummy(),
                )),
                false,
            ),
            (
                "code".to_string(),
                Some(TypeExpr::Int),
                Some(Expr::new(
                    ExprKind::IntLiteral(0),
                    crate::span::Span::dummy(),
                )),
                false,
            ),
            (
                "previous".to_string(),
                Some(nullable_throwable_type()),
                Some(Expr::new(ExprKind::Null, crate::span::Span::dummy())),
                false,
            ),
        ],
        param_attributes: Vec::new(),
        // The hidden collector `func_get_args()` machinery uses: its first element is the number of
        // arguments the caller actually passed, which is how the body tells `new E` (keep a
        // redeclared `$message` default) from `new E("")` and enforces php's "at most 3 arguments".
        variadic: Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string()),
        variadic_by_ref: false,
        variadic_type: Some(crate::synthetic_class::t_mixed()),
        return_type: None,
        by_ref_return: false,
        body: constructor_prologue(class_name),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns the declared type of `getCode()`: `int` while every program value is an integer, and
/// `mixed` for a program that stores another value in `$code` (php's property is untyped).
fn code_type(mixed: bool) -> TypeExpr {
    if mixed {
        TypeExpr::Named(Name::unqualified("mixed"))
    } else {
        TypeExpr::Int
    }
}

/// Returns a synthetic `ClassProperty` AST node for PHP's protected Exception `$code` field.
/// The declaration stays untyped like php's; a program that stores a non-integer in it has the
/// slot widened to a boxed `mixed` in `patch_builtin_exception_signatures`.
pub(super) fn builtin_exception_code_property() -> ClassProperty {
    ClassProperty {
        name: "code".to_string(),
        visibility: Visibility::Protected,
        set_visibility: None,
        type_expr: None,
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(
            ExprKind::IntLiteral(0),
            crate::span::Span::dummy(),
        )),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns PHP's private cached Exception string representation field.
pub(super) fn builtin_exception_string_property() -> ClassProperty {
    ClassProperty {
        name: "string".to_string(),
        visibility: Visibility::Private,
        set_visibility: None,
        type_expr: Some(TypeExpr::Str),
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(
            ExprKind::StringLiteral(String::new()),
            crate::span::Span::dummy(),
        )),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns PHP's protected Exception source-file field.
pub(super) fn builtin_exception_file_property() -> ClassProperty {
    ClassProperty {
        name: "file".to_string(),
        visibility: Visibility::Protected,
        set_visibility: None,
        type_expr: Some(TypeExpr::Str),
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(
            ExprKind::StringLiteral(String::new()),
            crate::span::Span::dummy(),
        )),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns PHP's protected Exception source-line field.
pub(super) fn builtin_exception_line_property() -> ClassProperty {
    ClassProperty {
        name: "line".to_string(),
        visibility: Visibility::Protected,
        set_visibility: None,
        type_expr: Some(TypeExpr::Int),
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(ExprKind::IntLiteral(0), crate::span::Span::dummy())),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns PHP's private Exception backtrace field.
pub(super) fn builtin_exception_trace_property() -> ClassProperty {
    ClassProperty {
        name: "trace".to_string(),
        visibility: Visibility::Private,
        set_visibility: None,
        type_expr: Some(array_type()),
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(
            ExprKind::ArrayLiteral(Vec::new()),
            crate::span::Span::dummy(),
        )),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns a synthetic `ClassProperty` for PHP's `$previous` chain on builtin Exception classes.
///
/// Typed `?Throwable`, private, and defaulted to `null`.
pub(super) fn builtin_exception_previous_property() -> ClassProperty {
    ClassProperty {
        name: "previous".to_string(),
        visibility: Visibility::Private,
        set_visibility: None,
        type_expr: Some(nullable_throwable_type()),
        hooks: PropertyHooks::none(),
        readonly: false,
        is_final: false,
        is_static: false,
        is_abstract: false,
        by_ref: false,
        is_promoted: false,
        default: Some(Expr::new(ExprKind::Null, crate::span::Span::dummy())),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns a synthetic `ClassMethod` for `Exception::__wakeup()`.
/// php declares it on Exception and Error with no return type.
///
/// php's `__wakeup` drops an unserialized property whose type is wrong (`$message` must be a
/// string or null, ...): a later read warns `Undefined property` and answers the empty string.
/// Only a program whose `$message` slot is a boxed `mixed` can hold such a value, so only that
/// program's body checks. The body unsets the property; `getMessage()`'s boxed lowering reads the
/// unset marker, warns and answers the empty string.
pub(super) fn builtin_exception_wakeup_method(mixed_message: bool) -> ClassMethod {
    use crate::parser::ast::BinOp;
    use crate::synthetic_class::{e_binop, e_call, e_not, e_prop, e_this, s_expr, s_if};
    let body = if mixed_message {
        let message = || e_prop(e_this(), "message");
        vec![s_if(
            e_binop(
                e_not(e_call("is_null", vec![message()])),
                BinOp::And,
                e_not(e_call("is_string", vec![message()])),
            ),
            vec![s_expr(e_call("unset", vec![message()]))],
            Vec::new(),
            None,
        )]
    } else {
        Vec::new()
    };
    ClassMethod {
        type_params: Vec::new(),
        name: "__wakeup".to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: None,
        by_ref_return: false,
        body,
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns a synthetic `ClassMethod` for `Exception::getCode()`.
/// Body returns `$this->code` cast to `int`.
pub(super) fn builtin_exception_get_code_method(mixed: bool) -> ClassMethod {
    concrete_throwable_method(
        "getCode",
        code_type(mixed),
        Expr::new(
            ExprKind::PropertyAccess {
                object: Box::new(Expr::new(ExprKind::This, crate::span::Span::dummy())),
                property: "code".to_string(),
            },
            crate::span::Span::dummy(),
        ),
    )
}

/// Returns a synthetic `ClassMethod` for `Exception::getMessage()`.
/// Body returns `$this->message` as a `string`. php's method answers the string conversion of the
/// untyped slot (`5` stores read back `"5"`, an array reads back `"Array"` with its warning), so a
/// program whose slot is a boxed `mixed` (see `program_stores_non_string_throwable_message`) casts.
pub(super) fn builtin_exception_get_message_method(mixed_message: bool) -> ClassMethod {
    let read = Expr::new(
        ExprKind::PropertyAccess {
            object: Box::new(Expr::new(ExprKind::This, crate::span::Span::dummy())),
            property: "message".to_string(),
        },
        crate::span::Span::dummy(),
    );
    let value = if mixed_message {
        Expr::new(
            ExprKind::Cast {
                target: crate::parser::ast::CastType::String,
                expr: Box::new(read),
            },
            crate::span::Span::dummy(),
        )
    } else {
        read
    };
    concrete_throwable_method("getMessage", TypeExpr::Str, value)
}

/// Returns a synthetic `ClassMethod` for `Exception::getFile()`.
/// Body returns a dummy empty string; the real file path is injected at runtime by the compiler.
pub(super) fn builtin_exception_get_file_method() -> ClassMethod {
    concrete_throwable_method(
        "getFile",
        TypeExpr::Str,
        Expr::new(
            ExprKind::StringLiteral(String::new()),
            crate::span::Span::dummy(),
        ),
    )
}

/// Returns a synthetic `ClassMethod` for `Exception::getLine()`.
/// Body returns a dummy `0`; the real line number is injected at runtime by the compiler.
pub(super) fn builtin_exception_get_line_method() -> ClassMethod {
    concrete_throwable_method(
        "getLine",
        TypeExpr::Int,
        Expr::new(ExprKind::IntLiteral(0), crate::span::Span::dummy()),
    )
}

/// Returns a synthetic `ClassMethod` for `Exception::getTrace()`.
/// Body returns an empty array; Throwable trace getters currently expose no frames.
pub(super) fn builtin_exception_get_trace_method() -> ClassMethod {
    concrete_throwable_method(
        "getTrace",
        array_type(),
        Expr::new(
            ExprKind::ArrayLiteral(Vec::new()),
            crate::span::Span::dummy(),
        ),
    )
}

/// Returns a synthetic `ClassMethod` for `Exception::getTraceAsString()`.
///
/// A real body: it renders `$this->getTrace()` through `crate::throwable_string_prelude`, which
/// the pipeline always injects. Emitting it fills the vtable slot, so a boxed, interface-typed or
/// subclass receiver reaches php's listing instead of the `""` the old intrinsic answered.
pub(super) fn builtin_exception_get_trace_as_string_method() -> ClassMethod {
    concrete_throwable_method(
        "getTraceAsString",
        TypeExpr::Str,
        crate::synthetic_class::e_call(
            crate::throwable_string_prelude::TRACE_STRING_FN,
            vec![Expr::new(ExprKind::This, crate::span::Span::dummy())],
        ),
    )
}

/// Returns a synthetic `ClassMethod` for `Exception::getPrevious()`.
/// Return type is `?Throwable`; body returns `null` in the dummy AST.
pub(super) fn builtin_exception_get_previous_method() -> ClassMethod {
    concrete_throwable_method(
        "getPrevious",
        nullable_throwable_type(),
        Expr::new(ExprKind::Null, crate::span::Span::dummy()),
    )
}

/// Returns a synthetic `ClassMethod` for `Exception::__toString()`.
///
/// A real body rendering php's `Class: message in FILE:LINE`, the stack trace and the `Next`
/// chain through `crate::throwable_string_prelude`. It used to answer the bare message, and with
/// no emitted body an `echo $e` on a boxed Throwable jumped through an empty vtable slot.
pub(super) fn builtin_exception_to_string_method() -> ClassMethod {
    concrete_throwable_method(
        "__toString",
        TypeExpr::Str,
        crate::synthetic_class::e_call(
            crate::throwable_string_prelude::TO_STRING_FN,
            vec![Expr::new(ExprKind::This, crate::span::Span::dummy())],
        ),
    )
}

/// Returns a synthetic `ClassMethod` for `Exception::__clone()` / `Error::__clone()`.
///
/// php marks every Throwable uncloneable (`clone $e` throws `Error`, naming the runtime class)
/// instead of minting a second exception with the same trace, file and line. The body is the
/// guard the other uncloneable builtins (PDO, XMLWriter) use.
pub(super) fn builtin_exception_clone_method() -> ClassMethod {
    use crate::synthetic_class::{e_call, e_new_fq, e_str, e_this, s_throw};
    let mut method = concrete_throwable_method("__clone", TypeExpr::Void, e_str(""));
    // php declares it `private`, so `get_class_methods()` outside the class does not list it; the
    // clone hook dispatch treats a Throwable's hook as reachable from anywhere, because php's
    // answer to `clone $e` is the uncloneable `Error`, not a visibility `Error`.
    method.visibility = Visibility::Private;
    method.body = vec![s_throw(e_new_fq(
        "Error",
        // `sprintf`, not a concat: the concat's transient release is a `__rt_heap_kind` probe.
        vec![e_call(
            "sprintf",
            vec![
                e_str("Trying to clone an uncloneable object of class %s"),
                e_call("get_class", vec![e_this()]),
            ],
        )],
    ))];
    method
}

/// Returns the list of abstract `ClassMethod` nodes for the Throwable interface methods:
/// getMessage, getCode, getFile, getLine, getTrace, getPrevious, getTraceAsString, __toString.
pub(super) fn builtin_throwable_methods(mixed_code: bool) -> Vec<ClassMethod> {
    vec![
        abstract_throwable_method("getMessage", TypeExpr::Str),
        abstract_throwable_method("getCode", code_type(mixed_code)),
        abstract_throwable_method("getFile", TypeExpr::Str),
        abstract_throwable_method("getLine", TypeExpr::Int),
        abstract_throwable_method("getTrace", array_type()),
        abstract_throwable_method("getPrevious", nullable_throwable_type()),
        abstract_throwable_method("getTraceAsString", TypeExpr::Str),
        abstract_throwable_method("__toString", TypeExpr::Str),
    ]
}

/// Builds a concrete (body-bearing) throwable method with the given name, return type, and return value expression.
fn concrete_throwable_method(name: &str, return_type: TypeExpr, value: Expr) -> ClassMethod {
    ClassMethod {
        type_params: Vec::new(),
        name: name.to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: matches!(
            name,
            "getMessage"
                | "getCode"
                | "getFile"
                | "getLine"
                | "getTrace"
                | "getTraceAsString"
                | "getPrevious"
        ),
        has_body: true,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(return_type),
        by_ref_return: false,
        body: vec![Stmt::new(
            StmtKind::Return(Some(value)),
            crate::span::Span::dummy(),
        )],
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Builds an abstract method declaration for the Throwable interface with the given name and return type.
fn abstract_throwable_method(name: &str, return_type: TypeExpr) -> ClassMethod {
    ClassMethod {
        type_params: Vec::new(),
        name: name.to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: true,
        is_final: false,
        has_body: false,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(return_type),
        by_ref_return: false,
        body: Vec::new(),
        span: crate::span::Span::dummy(),
        attributes: Vec::new(),
    }
}

/// Returns a `TypeExpr::Named("array")` used as the return type for `getTrace()`.
fn array_type() -> TypeExpr {
    TypeExpr::Named(Name::unqualified("array"))
}

/// Returns a nullable `TypeExpr` wrapping `Throwable`; used as the return type for `getPrevious()`.
fn nullable_throwable_type() -> TypeExpr {
    TypeExpr::Nullable(Box::new(TypeExpr::Named(Name::unqualified("Throwable"))))
}

/// Widens the inherited `$code` slot of every Throwable class to a boxed `mixed`.
///
/// php's `Throwable::$code` is untyped, so a subclass may store any value in it (see
/// `program_stores_non_int_throwable_code`). `Exception` and `Error` declare `code` as their
/// second property, and every subclass inherits that physical slot unchanged, so the slot type is
/// patched by position on each class whose chain reaches one of the two roots. Native producers
/// and readers of the word consult `throwable_layout::code_slot_is_boxed` for the same fact.
fn widen_throwable_code_slots(checker: &mut Checker) {
    const CODE_SLOT: usize = 1;
    let names: Vec<String> = checker
        .classes
        .keys()
        .filter(|name| {
            matches!(name.as_str(), "Exception" | "Error")
                || checker.is_subclass_of(name, "Exception")
                || checker.is_subclass_of(name, "Error")
        })
        .cloned()
        .collect();
    for name in names {
        if let Some(info) = checker.classes.get_mut(&name) {
            if let Some((property, ty)) = info.properties.get_mut(CODE_SLOT) {
                if property == "code" {
                    *ty = PhpType::Mixed;
                }
            }
        }
    }
}

/// Widens the inherited `$message` slot of every Throwable class to a boxed `mixed`.
///
/// Same reasoning and mechanism as [`widen_throwable_code_slots`]: `Exception` and `Error` declare
/// `message` as their first property, every subclass inherits that physical slot, and native
/// producers and readers of the word consult `throwable_layout::message_slot_is_boxed`.
fn widen_throwable_message_slots(checker: &mut Checker) {
    const MESSAGE_SLOT: usize = 0;
    let names: Vec<String> = checker
        .classes
        .keys()
        .filter(|name| {
            matches!(name.as_str(), "Exception" | "Error")
                || checker.is_subclass_of(name, "Exception")
                || checker.is_subclass_of(name, "Error")
        })
        .cloned()
        .collect();
    for name in names {
        if let Some(info) = checker.classes.get_mut(&name) {
            if let Some((property, ty)) = info.properties.get_mut(MESSAGE_SLOT) {
                if property == "message" {
                    *ty = PhpType::Mixed;
                }
            }
        }
    }
}

/// Patches the checker metadata for the Throwable interface and all builtin exception classes.
/// Updates return types for getter methods and the `__construct` parameter types for Error, TypeError,
/// ArgumentCountError, ValueError, ArithmeticError, DivisionByZeroError, AssertionError,
/// UnhandledMatchError, Exception, RuntimeException, ReflectionException, JsonException,
/// and FiberError.
pub(crate) fn patch_builtin_exception_signatures(checker: &mut Checker, mixed_code: bool, mixed_message: bool) {
    let code_return = if mixed_code { PhpType::Mixed } else { PhpType::Int };
    if mixed_code {
        widen_throwable_code_slots(checker);
    }
    if mixed_message {
        widen_throwable_message_slots(checker);
    }
    let nullable_throwable = checker.normalize_union_type(vec![
        PhpType::Object("Throwable".to_string()),
        PhpType::Void,
    ]);
    if let Some(interface_info) = checker.interfaces.get_mut("Throwable") {
        if let Some(sig) = interface_info
            .methods
            .get_mut(&php_symbol_key("getMessage"))
        {
            sig.return_type = PhpType::Str;
        }
        if let Some(sig) = interface_info.methods.get_mut(&php_symbol_key("getCode")) {
            sig.return_type = code_return.clone();
        }
        if let Some(sig) = interface_info.methods.get_mut(&php_symbol_key("getFile")) {
            sig.return_type = PhpType::Str;
        }
        if let Some(sig) = interface_info.methods.get_mut(&php_symbol_key("getLine")) {
            sig.return_type = PhpType::Int;
        }
        if let Some(sig) = interface_info.methods.get_mut(&php_symbol_key("getTrace")) {
            sig.return_type = PhpType::Array(Box::new(PhpType::Mixed));
        }
        if let Some(sig) = interface_info
            .methods
            .get_mut(&php_symbol_key("getTraceAsString"))
        {
            sig.return_type = PhpType::Str;
        }
        if let Some(sig) = interface_info
            .methods
            .get_mut(&php_symbol_key("getPrevious"))
        {
            sig.return_type = nullable_throwable.clone();
        }
        if let Some(sig) = interface_info
            .methods
            .get_mut(&php_symbol_key("__toString"))
        {
            sig.return_type = PhpType::Str;
        }
    }
    for class_name in [
        "Error",
        "TypeError",
        "ArgumentCountError",
        "ValueError",
        "ArithmeticError",
        "DivisionByZeroError",
        "AssertionError",
        "UnhandledMatchError",
        "Exception",
        "RuntimeException",
        "ReflectionException",
        "JsonException",
        "FiberError",
    ] {
        if let Some(class_info) = checker.classes.get_mut(class_name) {
            if let Some(sig) = class_info.methods.get_mut("__construct") {
                if let Some(param) = sig.params.get_mut(0) {
                    param.1 = PhpType::Str;
                }
                if let Some(param) = sig.params.get_mut(1) {
                    param.1 = PhpType::Int;
                }
                if let Some(param) = sig.params.get_mut(2) {
                    param.1 = nullable_throwable.clone();
                }
                sig.return_type = PhpType::Void;
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getMessage")) {
                sig.return_type = PhpType::Str;
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getCode")) {
                sig.return_type = code_return.clone();
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getFile")) {
                sig.return_type = PhpType::Str;
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getLine")) {
                sig.return_type = PhpType::Int;
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getTrace")) {
                sig.return_type = PhpType::Array(Box::new(PhpType::Mixed));
            }
            if let Some(sig) = class_info
                .methods
                .get_mut(&php_symbol_key("getTraceAsString"))
            {
                sig.return_type = PhpType::Str;
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("getPrevious")) {
                sig.return_type = nullable_throwable.clone();
            }
            if let Some(sig) = class_info.methods.get_mut(&php_symbol_key("__toString")) {
                sig.return_type = PhpType::Str;
            }
        }
    }
}
