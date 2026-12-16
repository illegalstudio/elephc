//! Purpose:
//! Synthetic `DateTimeZone` constructors, accessors, and introspection methods.
//!
//! Called from:
//! - DateTime declaration injection.
//!
//! Key details:
//! - Introspection methods are injected only when the timezone bridge is available.

use super::*;
use crate::synthetic_class::e_bool;

/// `DateTimeZone::__construct(string $timezone = "UTC")` — stores the identifier verbatim.
pub(super) fn datetime_zone_constructor() -> ClassMethod {
    method(
        "__construct",
        vec![(
            "timezone".to_string(),
            Some(TypeExpr::Str),
            Some(Expr::new(ExprKind::StringLiteral("UTC".to_string()), dummy())),
            false,
        )],
        None,
        {
            let var = |n: &str| Expr::new(ExprKind::Variable(n.to_string()), dummy());
            let int = |v: i64| Expr::new(ExprKind::IntLiteral(v), dummy());
            let strlit = |v: &str| Expr::new(ExprKind::StringLiteral(v.to_string()), dummy());
            let binop = |l: Expr, op: BinOp, r: Expr| {
                Expr::new(ExprKind::BinaryOp { left: Box::new(l), op, right: Box::new(r) }, dummy())
            };
            let call = |name: &str, args: Vec<Expr>| {
                Expr::new(ExprKind::FunctionCall { name: Name::unqualified(name), args }, dummy())
            };
            let byte_at = |index: i64| {
                Expr::new(ExprKind::ArrayAccess {
                    array: Box::new(var("__name")),
                    index: Box::new(int(index)),
                }, dummy())
            };
            let throw_bad_zone = || Stmt::new(
                StmtKind::Throw(Expr::new(
                    ExprKind::NewObject {
                        class_name: Name::unqualified("DateInvalidTimeZoneException"),
                        args: vec![binop(
                            binop(
                                strlit("DateTimeZone::__construct(): Unknown or bad timezone ("),
                                BinOp::Concat,
                                var("__name"),
                            ),
                            BinOp::Concat,
                            strlit(")"),
                        )],
                    },
                    dummy(),
                )),
                dummy(),
            );
            vec![
                // PHP normalises `GMT+04:05` to `+04:05`; the offset spelling is the zone name.
                Stmt::assign("__name", var("timezone")),
                // `UTC` never carries a numeric offset in a DateTimeZone identifier, even though
                // the datetime parser accepts `UTC+03:00` as plain UTC.
                Stmt::new(
                    StmtKind::If {
                        condition: binop(
                            binop(
                                binop(
                                    call("strtoupper", vec![call(
                                        "substr",
                                        vec![var("__name"), int(0), int(3)],
                                    )]),
                                    BinOp::StrictEq,
                                    strlit("UTC"),
                                ),
                                BinOp::And,
                                binop(
                                    call("strlen", vec![var("__name")]),
                                    BinOp::Gt,
                                    int(3),
                                ),
                            ),
                            BinOp::And,
                            binop(
                                binop(byte_at(3), BinOp::StrictEq, strlit("+")),
                                BinOp::Or,
                                binop(byte_at(3), BinOp::StrictEq, strlit("-")),
                            ),
                        ),
                        then_body: vec![throw_bad_zone()],
                        elseif_clauses: Vec::new(),
                        else_body: None,
                    },
                    dummy(),
                ),
                Stmt::new(
                    StmtKind::If {
                        condition: binop(
                            binop(
                                call("strlen", vec![var("__name")]),
                                BinOp::Gt,
                                int(3),
                            ),
                            BinOp::And,
                            binop(
                                binop(
                                    call("substr", vec![var("__name"), int(0), int(3)]),
                                    BinOp::StrictEq,
                                    strlit("GMT"),
                                ),
                                BinOp::And,
                                binop(
                                    binop(byte_at(3), BinOp::StrictEq, strlit("+")),
                                    BinOp::Or,
                                    binop(byte_at(3), BinOp::StrictEq, strlit("-")),
                                ),
                            ),
                        ),
                        then_body: vec![Stmt::assign(
                            "__name",
                            call("substr", vec![var("__name"), int(3)]),
                        )],
                        elseif_clauses: Vec::new(),
                        else_body: None,
                    },
                    dummy(),
                ),
                Stmt::new(
                    StmtKind::If {
                        condition: binop(var("__name"), BinOp::StrictEq, strlit("Etc/Unknown")),
                        then_body: vec![Stmt::new(
                            StmtKind::Throw(Expr::new(
                                ExprKind::NewObject {
                                    class_name: Name::unqualified("DateInvalidTimeZoneException"),
                                    args: vec![strlit(
                                        "DateTimeZone::__construct(): Unknown or bad timezone (Etc/Unknown)",
                                    )],
                                },
                                dummy(),
                            )),
                            dummy(),
                        )],
                        elseif_clauses: Vec::new(),
                        else_body: None,
                    },
                    dummy(),
                ),
                // A tzdb abbreviation or numeric offset keeps its fixed offset on the zone:
                // PHP's `CET` is +01:00 even in August, and libc's `TZ` cannot express it.
                Stmt::assign(
                    "__token",
                    crate::synthetic_class::e_static_call(
                        "DateTime",
                        "__elephc_parse_zone_token",
                        vec![var("__name"), e_bool(true)],
                    ),
                ),
                // Unknown identifiers, empty strings, and malformed offsets are rejected here;
                // `DateTime`'s trailing-zone parser stays permissive because it must keep the
                // timestamp semantics of `UTC+03:00` in a datetime string.
                Stmt::new(
                    StmtKind::If {
                        condition: binop(
                            var("__token"),
                            BinOp::StrictEq,
                            Expr::new(ExprKind::BoolLiteral(false), dummy()),
                        ),
                        then_body: vec![throw_bad_zone()],
                        elseif_clauses: Vec::new(),
                        else_body: None,
                    },
                    dummy(),
                ),
                Stmt::new(
                    StmtKind::If {
                        condition: binop(
                            binop(var("__token"), BinOp::StrictNotEq, Expr::new(ExprKind::BoolLiteral(false), dummy())),
                            BinOp::And,
                            binop(
                                Expr::new(ExprKind::ArrayAccess {
                                    array: Box::new(var("__token")),
                                    index: Box::new(int(2)),
                                }, dummy()),
                                BinOp::StrictEq,
                                int(0),
                            ),
                        ),
                        then_body: vec![
                            Stmt::assign(
                                "__name",
                                Expr::new(ExprKind::ArrayAccess {
                                    array: Box::new(var("__token")),
                                    index: Box::new(int(0)),
                                }, dummy()),
                            ),
                            assign_this_property("__elephc_fixed", Expr::new(ExprKind::BoolLiteral(true), dummy())),
                            assign_this_property(
                                "__elephc_fixed_offset",
                                Expr::new(ExprKind::ArrayAccess {
                                    array: Box::new(var("__token")),
                                    index: Box::new(int(1)),
                                }, dummy()),
                            ),
                        ],
                        elseif_clauses: Vec::new(),
                        else_body: None,
                    },
                    dummy(),
                ),
                assign_this_property("name", var("__name")),
            ]
        },
    )
}

/// `DateTimeZone::__elephc_from_parts(string $name, int $offset, bool $fixed): DateTimeZone`.
///
/// Rebuilds the zone carried by a `DateTime` without re-parsing the name, so abbreviation and
/// fixed-offset zones keep their PHP-visible offset even when libc cannot reproduce it.
pub(super) fn datetime_zone_from_parts() -> ClassMethod {
    let var = |n: &str| Expr::new(ExprKind::Variable(n.to_string()), dummy());
    let assign_prop = |object: Expr, name: &str, value: Expr| {
        Stmt::new(
            StmtKind::PropertyAssign {
                object: Box::new(object),
                property: name.to_string(),
                value,
            },
            dummy(),
        )
    };
    let mut built = method(
        "__elephc_from_parts",
        vec![
            ("name".to_string(), Some(TypeExpr::Str), None, false),
            ("offset".to_string(), Some(TypeExpr::Int), None, false),
            ("fixed".to_string(), Some(TypeExpr::Bool), None, false),
        ],
        Some(TypeExpr::Named(Name::unqualified("DateTimeZone"))),
        vec![
            Stmt::assign(
                "__zone",
                Expr::new(
                    ExprKind::NewObject {
                        class_name: Name::unqualified("DateTimeZone"),
                        args: vec![var("name")],
                    },
                    dummy(),
                ),
            ),
            assign_prop(var("__zone"), "__elephc_fixed", var("fixed")),
            assign_prop(var("__zone"), "__elephc_fixed_offset", var("offset")),
            return_expr(var("__zone")),
        ],
    );
    built.is_static = true;
    built
}

/// `DateTimeZone::getName(): string` — returns the stored identifier.
pub(super) fn datetime_zone_get_name() -> ClassMethod {
    method("getName", Vec::new(), Some(TypeExpr::Str), vec![return_expr(this_property("name"))])
}

/// `DateTimeZone::getOffset(DateTimeInterface $datetime): int` — UTC offset (seconds) of this zone
/// at the given instant.
///
/// Temporarily applies this zone via `date_default_timezone_set`, reads the offset with the `date()`
/// `Z` specifier for `$datetime->getTimestamp()` (so it is daylight-saving correct), then restores
/// the previous default. Returns a positive value east of UTC, negative west.
pub(super) fn datetime_zone_get_offset() -> ClassMethod {
    let call = |name: &str, args: Vec<Expr>| {
        Expr::new(ExprKind::FunctionCall { name: Name::unqualified(name), args }, dummy())
    };
    let var = |n: &str| Expr::new(ExprKind::Variable(n.to_string()), dummy());
    let int = |v: i64| Expr::new(ExprKind::IntLiteral(v), dummy());
    let strlit = |v: &str| Expr::new(ExprKind::StringLiteral(v.to_string()), dummy());
    let binop = |l: Expr, op: BinOp, r: Expr| {
        Expr::new(ExprKind::BinaryOp { left: Box::new(l), op, right: Box::new(r) }, dummy())
    };
    let expr_stmt = |e: Expr| Stmt::new(StmtKind::ExprStmt(e), dummy());
    // $datetime->getTimestamp()
    let dt_ts = Expr::new(
        ExprKind::MethodCall {
            object: Box::new(var("datetime")),
            method: "getTimestamp".to_string(),
            args: Vec::new(),
        },
        dummy(),
    );
    let z_spec = Expr::new(ExprKind::StringLiteral("Z".to_string()), dummy());
    method(
        "getOffset",
        vec![(
            "datetime".to_string(),
            Some(TypeExpr::Named(Name::unqualified("DateTimeInterface"))),
            None,
            false,
        )],
        Some(TypeExpr::Int),
        vec![
            // Abbreviation/fixed-offset zones carry their offset; the `TZ` switch below would
            // otherwise reinterpret `CET` as Europe/Berlin DST or invert `+03:40`.
            Stmt::new(
                StmtKind::If {
                    condition: this_property("__elephc_fixed"),
                    then_body: vec![return_expr(this_property("__elephc_fixed_offset"))],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                dummy(),
            ),
            // Fixed-offset zones (`+04:05`, `GMT+04:05`) are valid DateTimeZone identifiers
            // but are not IANA names the date runtime's `TZ` switch understands. Parse them
            // directly instead of falling back to the process default.
            Stmt::assign("__name", this_property("name")),
            // if (substr($__name, 0, 3) === "GMT") { $__name = substr($__name, 3); }
            Stmt::new(
                StmtKind::If {
                    condition: binop(
                        call("substr", vec![var("__name"), int(0), int(3)]),
                        BinOp::StrictEq,
                        strlit("GMT"),
                    ),
                    then_body: vec![Stmt::assign(
                        "__name",
                        call("substr", vec![var("__name"), int(3)]),
                    )],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                dummy(),
            ),
            // if (strlen($__name) >= 6 && ($__name[0] === "+" || $__name[0] === "-")) { ... }
            Stmt::new(
                StmtKind::If {
                    condition: binop(
                        binop(call("strlen", vec![var("__name")]), BinOp::GtEq, int(6)),
                        BinOp::And,
                        binop(
                            binop(
                                Expr::new(ExprKind::ArrayAccess {
                                    array: Box::new(var("__name")),
                                    index: Box::new(int(0)),
                                }, dummy()),
                                BinOp::StrictEq,
                                strlit("+"),
                            ),
                            BinOp::Or,
                            binop(
                                Expr::new(ExprKind::ArrayAccess {
                                    array: Box::new(var("__name")),
                                    index: Box::new(int(0)),
                                }, dummy()),
                                BinOp::StrictEq,
                                strlit("-"),
                            ),
                        ),
                    ),
                    then_body: vec![
                        Stmt::assign(
                            "__sign",
                            Expr::new(ExprKind::Ternary {
                                condition: Box::new(binop(
                                    Expr::new(ExprKind::ArrayAccess {
                                        array: Box::new(var("__name")),
                                        index: Box::new(int(0)),
                                    }, dummy()),
                                    BinOp::StrictEq,
                                    strlit("+"),
                                )),
                                then_expr: Box::new(int(1)),
                                else_expr: Box::new(int(-1)),
                            }, dummy()),
                        ),
                        Stmt::assign(
                            "__hours",
                            call("intval", vec![call("substr", vec![var("__name"), int(1), int(2)])]),
                        ),
                        Stmt::assign(
                            "__minutes",
                            call("intval", vec![call("substr", vec![var("__name"), int(4), int(2)])]),
                        ),
                        return_expr(binop(
                            var("__sign"),
                            BinOp::Mul,
                            binop(
                                binop(var("__hours"), BinOp::Mul, int(3600)),
                                BinOp::Add,
                                binop(var("__minutes"), BinOp::Mul, int(60)),
                            ),
                        )),
                    ],
                    elseif_clauses: Vec::new(),
                    else_body: None,
                },
                dummy(),
            ),
            // $__saved = date_default_timezone_get();
            Stmt::assign("__saved", call("date_default_timezone_get", Vec::new())),
            // date_default_timezone_set($__name);
            expr_stmt(call("date_default_timezone_set", vec![var("__name")])),
            // $__off = intval(date("Z", $datetime->getTimestamp()));
            Stmt::assign("__off", call("intval", vec![call("date", vec![z_spec, dt_ts])])),
            // date_default_timezone_set($__saved);  (restore the previous default)
            expr_stmt(call("date_default_timezone_set", vec![var("__saved")])),
            return_expr(var("__off")),
        ],
    )
}

/// `DateTimeZone::listIdentifiers(int $timezoneGroup = DateTimeZone::ALL, ?string $countryCode = null): array`
/// — returns the embedded IANA timezone identifier list. The body is a parsed `return [ ... ];`
/// over the identifiers in `timezone_ids::TIMEZONE_IDENTIFIERS_ARRAY` (captured from PHP).
///
/// The `$timezoneGroup`/`$countryCode` filter parameters are declared for signature parity (so
/// reflection reports PHP's real signature), but the body is only reached through reflection:
/// real calls are desugared by the name resolver to the injected `__elephc_list_identifiers()`
/// free function (which performs the group/country filter). The body still distinguishes the
/// `ALL_WITH_BC` bit because `DateTime::__elephc_tz_identifier()` calls it to validate
/// backwards-compatible identifiers without a second baked table.
pub(super) fn datetime_zone_list_identifiers() -> ClassMethod {
    // Built straight from the identifier slice. This body used to be assembled as PHP text and
    // handed back to the tokenizer and parser — 419 string literals formatted into a `return [];`
    // only to be read back into the same array literal this builds directly.
    let body = super::bodies::list_identifiers_grouped(
        super::timezone_ids::TIMEZONE_IDENTIFIERS,
        super::timezone_ids::TIMEZONE_IDENTIFIERS_WITH_BC,
    );
    ClassMethod {
        type_params: Vec::new(),
        name: "listIdentifiers".to_string(),
        visibility: Visibility::Public,
        is_static: true,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: vec![
            (
                "timezoneGroup".to_string(),
                Some(TypeExpr::Int),
                // `DateTimeZone::ALL` (2047) as a literal: referencing the class's own constant in a
                // default triggers a circular-inheritance error, so the literal value is used.
                Some(Expr::new(ExprKind::IntLiteral(2047), dummy())),
                false,
            ),
            (
                "countryCode".to_string(),
                Some(TypeExpr::Nullable(Box::new(TypeExpr::Str))),
                Some(Expr::new(ExprKind::Null, dummy())),
                false,
            ),
        ],
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(TypeExpr::Named(Name::unqualified("array"))),
        by_ref_return: false,
        body,
        span: dummy(),
        attributes: Vec::new(),
    }
}

/// The PHP the introspection bodies used to be parsed from.
///
/// They return array literals directly, which is the only shape a synthetic method's inferred
/// (`None`) return type resolves element types for — a call to a prelude helper would infer as a
/// scalar. Test-only: the compilation path builds them with `bodies::tz_*`, and the oracle checks
/// each build against the PHP below.
#[cfg(test)]
pub(super) const GET_LOCATION_SRC: &str = r#"<?php
$raw = elephc_tz_location($this->name);
if ($raw === "") {
    return false;
}
$f = explode("\t", $raw);
return [
    "country_code" => $f[0],
    "latitude" => (float) $f[1],
    "longitude" => (float) $f[2],
    "comments" => $f[3],
];
"#;

/// Test-only: the compilation path builds this body; the oracle checks the two agree.
#[cfg(test)]
pub(super) const GET_TRANSITIONS_SRC: &str = r#"<?php
$raw = elephc_tz_transitions($this->name);
if ($raw === "") {
    return false;
}
$lines = explode("\n", $raw);
$all = [];
foreach ($lines as $line) {
    $g = explode("\t", $line);
    $all[] = [
        "ts" => (int) $g[0],
        "offset" => (int) $g[1],
        "isdst" => $g[2] === "1",
        "abbr" => $g[3],
        "time" => $g[4],
    ];
}
$n = count($all);
$result = [];
$active = -1;
for ($i = 0; $i < $n; $i++) {
    if ($all[$i]["ts"] <= $timestampBegin) {
        $active = $i;
    }
}
if ($active >= 0) {
    $a = $all[$active];
    // (int) unboxes the boxed array element to a plain int so the comparison with
    // the int param is reliable (a boxed element compared directly mis-evaluates).
    // $ats <= $timestampBegin by construction; when they are equal (the
    // PHP_INT_MIN default lands on row 0, or begin hits a transition exactly),
    // reuse the bridge's ts/time rather than formatting an extreme begin with
    // gmdate — gmdate(PHP_INT_MIN) exhausts the heap.
    $ats = (int) $a["ts"];
    if ($timestampBegin <= $ats) {
        // begin coincides with this transition (the PHP_INT_MIN default lands on
        // row 0): the synthetic row IS this row, so reuse it verbatim. This also
        // avoids rebuilding an array literal carrying a PHP_INT_MIN value, which the
        // array machinery mishandles.
        $result[] = $a;
    } else {
        $result[] = [
            "ts" => $timestampBegin,
            "time" => gmdate("Y-m-d\TH:i:sP", $timestampBegin),
            "offset" => $a["offset"],
            "isdst" => $a["isdst"],
            "abbr" => $a["abbr"],
        ];
    }
}
for ($i = 0; $i < $n; $i++) {
    if ($all[$i]["ts"] > $timestampBegin && $all[$i]["ts"] <= $timestampEnd) {
        $r = $all[$i];
        $result[] = [
            "ts" => $r["ts"],
            "time" => $r["time"],
            "offset" => $r["offset"],
            "isdst" => $r["isdst"],
            "abbr" => $r["abbr"],
        ];
    }
}
return $result;
"#;

/// Test-only: the compilation path builds this body; the oracle checks the two agree.
#[cfg(test)]
pub(super) const LIST_ABBREVIATIONS_SRC: &str = r#"<?php
$raw = elephc_tz_abbreviations();
$lines = explode("\n", $raw);
$result = [];
foreach ($lines as $line) {
    $parts = explode("\t", $line);
    $abbr = $parts[0];
    $rows = explode(";", $parts[1]);
    $arr = [];
    foreach ($rows as $row) {
        $c = explode(":", $row);
        $id = $c[2];
        $arr[] = [
            "dst" => $c[0] === "1",
            "offset" => (int) $c[1],
            "timezone_id" => ($id === "NULL" ? null : $id),
        ];
    }
    $result[$abbr] = $arr;
}
return $result;
"#;


/// `DateTimeZone::getLocation(): array|false` — returns the zone's country code,
/// latitude, longitude, and comments (or `false` for the few zones without a
/// location). Calls the `elephc_tz` bridge directly and marshals the tab-joined
/// result into an array literal so inference resolves the return shape. Only added
/// to `DateTimeZone` when the introspection prelude is injected.
pub(super) fn datetime_zone_get_location() -> ClassMethod {
    method(
        "getLocation",
        Vec::new(),
        Some(TypeExpr::Named(Name::unqualified("mixed"))),
        super::bodies::tz_get_location(),
    )
}

/// `DateTimeZone::getTransitions(int $timestampBegin = PHP_INT_MIN, int $timestampEnd = PHP_INT_MAX): array|false`
/// — returns the DST transition rows in the window. The defaults reproduce PHP's
/// full no-arg list: the synthetic first row coincides with the bridge's row 0, so
/// its precomputed `time` is reused rather than asking `gmdate` to format
/// `PHP_INT_MIN`.
pub(super) fn datetime_zone_get_transitions() -> ClassMethod {
    // PHP's defaults are PHP_INT_MIN/PHP_INT_MAX. They are materialized as integer
    // literals (a `ConstRef` default is not evaluated when the method is called
    // with no args), and `i64::MIN` is exactly the bridge's row-0 timestamp, so the
    // no-arg call reproduces the full transition list.
    let int_literal = |v: i64| Expr::new(ExprKind::IntLiteral(v), dummy());
    method(
        "getTransitions",
        vec![
            (
                "timestampBegin".to_string(),
                Some(TypeExpr::Int),
                Some(int_literal(i64::MIN)),
                false,
            ),
            (
                "timestampEnd".to_string(),
                Some(TypeExpr::Int),
                Some(int_literal(i64::MAX)),
                false,
            ),
        ],
        Some(TypeExpr::Named(Name::unqualified("mixed"))),
        super::bodies::tz_get_transitions(),
    )
}

/// `DateTimeZone::listAbbreviations(): array` — returns PHP's static
/// abbreviation→offset/DST/zone table. Static method; calls the `elephc_tz` bridge
/// directly and marshals the result into the nested array literal.
pub(super) fn datetime_zone_list_abbreviations() -> ClassMethod {
    ClassMethod {
        type_params: Vec::new(),
        name: "listAbbreviations".to_string(),
        visibility: Visibility::Public,
        is_static: true,
        is_abstract: false,
        is_final: false,
        has_body: true,
        params: Vec::new(),
        param_attributes: Vec::new(),
        variadic: None,
        variadic_by_ref: false,
        variadic_type: None,
        return_type: Some(TypeExpr::Named(Name::unqualified("mixed"))),
        by_ref_return: false,
        body: super::bodies::tz_list_abbreviations(),
        span: dummy(),
        attributes: Vec::new(),
    }
}
