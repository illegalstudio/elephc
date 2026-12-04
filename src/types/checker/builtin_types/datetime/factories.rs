//! Purpose:
//! DateTime factory, cross-conversion, last-error, and ISO-week method construction.
//!
//! Called from:
//! - DateTime and DateTimeImmutable declaration injection.
//!
//! Key details:
//! - Concrete class names are substituted into self-contained AST-built method bodies; the
//!   `*_SRC` strings are test-only transcribed oracles.

use super::*;

/// PHP source backing `getLastErrors()` / `date_get_last_errors()`. Returns PHP's structured result
/// array; elephc tracks only whether the last `createFromFormat()` on this class failed
/// (`error_count` 0/1, no warnings), which covers the common
/// `if (DateTime::getLastErrors()['error_count'])` check after a parse.
#[cfg(test)]
pub(super) const GET_LAST_ERRORS_SRC: &str = r#"<?php
$ec = __GLE_CLASS__::$lastErrorCount;
$errs = [];
if ($ec > 0) { $errs = [0 => "The date string failed to match the format"]; }
return ["warning_count" => 0, "warnings" => [], "error_count" => $ec, "errors" => $errs];
"#;

/// Builds the static `getLastErrors(): array` method for `class_name`, reading the per-class
/// `lastErrorCount` static that `createFromFormat()` sets (1 on entry, cleared to 0 on success).
pub(super) fn datetime_get_last_errors(class_name: &str) -> ClassMethod {
    let body = super::bodies::get_last_errors(class_name);
    ClassMethod {
        type_params: Vec::new(),
        name: "getLastErrors".to_string(),
        visibility: Visibility::Public,
        is_static: true,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(TypeExpr::Named(Name::unqualified("mixed"))),
        by_ref_return: false,
        body,
        span: dummy(),
        attributes: Vec::new(),
    }
}

/// PHP source backing the cross-conversion factories (`createFromInterface`,
/// `createFromImmutable`, `createFromMutable`): copy the source object's instant and display
/// timezone into a fresh instance of the target class. `__TARGET__` is substituted with the
/// target class name.
#[cfg(test)]
pub(super) const CREATE_FROM_OBJECT_SRC: &str = r#"<?php
$d = new __TARGET__();
$d = $d->setTimestamp($object->getTimestamp());
$d = $d->setTimezone($object->getTimezone());
return $d;
"#;

/// Builds a cross-conversion factory (`createFromInterface` / `createFromImmutable` /
/// `createFromMutable`) returning a fresh `target_class` that carries the source object's
/// instant and timezone. Static; the body is built as AST by `bodies::create_from_object()`
/// (`CREATE_FROM_OBJECT_SRC` is its test-only transcribed oracle) and only needs interface methods. `$object` carries php's own type for each factory (`DateTimeImmutable` for
/// `createFromImmutable`, `DateTime` for `createFromMutable`, `DateTimeInterface` for
/// `createFromInterface`): it is the contract an overriding subclass is checked against, and the
/// common supertype refused an override with php's exact signature. The return type is declared
/// explicitly as `target_class` since synthetic builtin methods do not get body-driven return-type
/// inference.
pub(super) fn datetime_create_from_object(method_name: &str, target_class: &str) -> ClassMethod {
    let body = super::bodies::create_from_object(target_class);
    let object_class = match method_name {
        "createFromImmutable" => "DateTimeImmutable",
        "createFromMutable" => "DateTime",
        _ => "DateTimeInterface",
    };
    ClassMethod {
        type_params: Vec::new(),
        name: method_name.to_string(),
        visibility: Visibility::Public,
        is_static: true,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![(
            "object".to_string(),
            Some(TypeExpr::Named(Name::unqualified(object_class))),
            None,
            false,
        )],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(TypeExpr::Named(Name::unqualified(target_class))),
        by_ref_return: false,
        body,
        span: dummy(),
        attributes: Vec::new(),
    }
}

/// PHP source backing `createFromTimestamp(int|float $timestamp): static` (PHP 8.4): build a fresh
/// instance set to the given UNIX timestamp. `__CFT_CLASS__` is substituted with the class name.
#[cfg(test)]
pub(super) const CREATE_FROM_TIMESTAMP_SRC: &str = r#"<?php
$d = new __CFT_CLASS__();
$secs = intval(floor($timestamp));
$d = $d->setTimestamp($secs);
$d = $d->setMicrosecond(intval(round(($timestamp - $secs) * 1000000)));
return $d;
"#;

/// Builds the static `createFromTimestamp(int|float $timestamp): static` factory for `class_name`.
/// `$timestamp` carries php's own `int|float`: it is the contract an overriding subclass is checked
/// against, and `mixed` refused every narrower override php accepts (Carbon's
/// `float|int|string $timestamp`). The whole-second part uses `floor()` (so negative
/// fractional timestamps round toward -inf like PHP) and the remaining fraction becomes microseconds
/// via `setMicrosecond()`. Self-contained AST-built body; the return type is declared as
/// `class_name` since synthetic builtin methods get no body-driven return inference.
pub(super) fn datetime_create_from_timestamp(class_name: &str) -> ClassMethod {
    let body = super::bodies::create_from_timestamp(class_name);
    ClassMethod {
        type_params: Vec::new(),
        name: "createFromTimestamp".to_string(),
        visibility: Visibility::Public,
        is_static: true,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![(
            "timestamp".to_string(),
            Some(TypeExpr::Union(vec![TypeExpr::Int, TypeExpr::Float])),
            None,
            false,
        )],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(TypeExpr::Named(Name::unqualified(class_name))),
        by_ref_return: false,
        body,
        span: dummy(),
        attributes: Vec::new(),
    }
}

/// PHP source backing `setISODate()`. Computes the Gregorian date for an ISO 8601 week date
/// (year, week, day-of-week 1=Monday..7=Sunday), preserving the current time-of-day. ISO week 1
/// contains Jan 4, so the Monday of week 1 is `Jan 4 - (weekday(Jan 4) - 1)`; the target day is
/// that plus `(week - 1) * 7 + (dayOfWeek - 1)`, fed to `mktime()` which normalizes overflow
/// (e.g. week 53 of a 52-week year rolls into the next year). Delegates to `$this->setTimestamp()`
/// so the mutable/immutable result and timezone handling are shared with the other setters.
#[cfg(test)]
pub(super) const SET_ISODATE_SRC: &str = r#"<?php
$h = (int)date("H", $this->timestamp);
$mi = (int)date("i", $this->timestamp);
$se = (int)date("s", $this->timestamp);
$jan4 = __elephc_mktime_raw($h, $mi, $se, 1, 4, $year);
$dow = (int)date("N", $jan4);
$day = 4 - ($dow - 1) + ($week - 1) * 7 + ($dayOfWeek - 1);
$us = $this->microsecond;
$moved = $this->setTimestamp(__elephc_mktime_raw($h, $mi, $se, 1, $day, $year));
return $moved->setMicrosecond($us);
"#;

/// `setISODate(int $year, int $week, int $dayOfWeek = 1): static` — set the date from an ISO 8601
/// week date, keeping the time-of-day. The body is built as AST by `bodies::set_isodate()`
/// (`SET_ISODATE_SRC` is its test-only transcribed oracle); it returns what `setTimestamp()`
/// returns, so the return type is declared late-static `static` like that setter.
pub(super) fn datetime_set_isodate() -> ClassMethod {
    let body = super::bodies::set_isodate();
    ClassMethod {
        type_params: Vec::new(),
        name: "setISODate".to_string(),
        visibility: Visibility::Public,
        is_static: false,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![
            ("year".to_string(), Some(TypeExpr::Int), None, false),
            ("week".to_string(), Some(TypeExpr::Int), None, false),
            (
                "dayOfWeek".to_string(),
                Some(TypeExpr::Int),
                Some(Expr::new(ExprKind::IntLiteral(1), dummy())),
                false,
            ),
        ],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(late_static_return()),
        by_ref_return: false,
        body,
        span: dummy(),
        attributes: Vec::new(),
    }
}
