//! Purpose:
//! Infers syntactic type-system behavior.
//! Converts AST forms into `PhpType` facts used by validation, warnings, and codegen metadata.
//!
//! Called from:
//! - `crate::types::checker::inference`
//!
//! Key details:
//! - PHP compatibility matters for coercions, operator results, object access, and nullable/union handling.

use crate::parser::ast::{ArrayEntry, BinOp, CastType, Expr, ExprKind, Stmt, StmtKind};
use crate::termination::expr_guarantees_function_exit;
use crate::types::{
    is_unboxed_scalar_type, merge_array_key_types, normalized_array_key_type, PhpType,
};

/// Infer a function's return type by scanning its body for Return statements.
/// This is a syntactic/heuristic check — no full type inference.
/// Used for functions that are never called directly (only used as callbacks).
pub fn infer_return_type_syntactic(body: &[Stmt]) -> PhpType {
    if crate::types::checker::yield_validation::body_contains_yield(body) {
        return PhpType::Object("Generator".to_string());
    }

    let mut types = Vec::new();
    for stmt in body {
        collect_return_types_syntactic(stmt, &mut types);
    }
    if types.is_empty() {
        return PhpType::Int;
    }
    // Pick the widest type across all return statements
    let mut result = types[0].clone();
    for ty in &types[1..] {
        result = wider_type_syntactic(&result, ty);
    }
    result
}

/// Recursively collects `PhpType` values from all Return statements in a statement tree.
///
/// Used by `infer_return_type_syntactic` to gather return types from a function body.
/// Handles control-flow structures (if/else, while, try/catch, switch, match) by recursing
/// into their nested bodies. Skips declarations and other non-executable statements.
fn collect_return_types_syntactic(stmt: &Stmt, types: &mut Vec<PhpType>) {
    match &stmt.kind {
        StmtKind::NamespaceDecl { .. } | StmtKind::UseDecl { .. } => {}
        StmtKind::NamespaceBlock { body, .. } | StmtKind::Synthetic(body) => {
            for inner in body {
                collect_return_types_syntactic(inner, types);
            }
        }
        StmtKind::Return(Some(expr)) => {
            types.push(infer_expr_type_syntactic(expr));
        }
        StmtKind::Return(None) => {
            types.push(PhpType::Void);
        }
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            for s in then_body {
                collect_return_types_syntactic(s, types);
            }
            for (_, body) in elseif_clauses {
                for s in body {
                    collect_return_types_syntactic(s, types);
                }
            }
            if let Some(body) = else_body {
                for s in body {
                    collect_return_types_syntactic(s, types);
                }
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::Foreach { body, .. } => {
            for s in body {
                collect_return_types_syntactic(s, types);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            for s in try_body {
                collect_return_types_syntactic(s, types);
            }
            for catch_clause in catches {
                for s in &catch_clause.body {
                    collect_return_types_syntactic(s, types);
                }
            }
            if let Some(body) = finally_body {
                for s in body {
                    collect_return_types_syntactic(s, types);
                }
            }
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                for s in body {
                    collect_return_types_syntactic(s, types);
                }
            }
            if let Some(body) = default {
                for s in body {
                    collect_return_types_syntactic(s, types);
                }
            }
        }
        _ => {}
    }
}

/// Computes the wider of two `PhpType` values for union-type heuristics.
///
/// Takes two types and returns the more general type according to PHP coercion rules:
/// `Str` dominates numeric and void types; `Float` dominates `Int`; `Never` is identity;
/// `Void` passes through. Used when merging types from different branches (e.g., ternary,
/// match arms, coalesce defaults).
pub(crate) fn wider_type_syntactic(a: &PhpType, b: &PhpType) -> PhpType {
    if a == b {
        return a.clone();
    }
    if *a == PhpType::Never {
        return b.clone();
    }
    if *b == PhpType::Never {
        return a.clone();
    }
    if matches!((a, b), (PhpType::Bool, PhpType::False) | (PhpType::False, PhpType::Bool)) {
        return PhpType::Bool;
    }
    // Same rule as `Checker::wider_type`, which replaces this provisional answer once a method
    // body is checked: `string`/`float` absorb only scalars. Disagreeing here left every caller
    // checked before the method pass on `string` while the method returned a boxed array.
    let absorbed = |ty: &PhpType| {
        matches!(
            ty,
            PhpType::Int
                | PhpType::Bool
                | PhpType::False
                | PhpType::Str
                | PhpType::Float
                | PhpType::Void
        )
    };
    if matches!(a, PhpType::Str | PhpType::Float) && !absorbed(b)
        || matches!(b, PhpType::Str | PhpType::Float) && !absorbed(a)
    {
        return PhpType::Mixed;
    }
    if *a == PhpType::Str || *b == PhpType::Str {
        return PhpType::Str;
    }
    if *a == PhpType::Float || *b == PhpType::Float {
        return PhpType::Float;
    }
    if *a == PhpType::Void {
        return b.clone();
    }
    if *b == PhpType::Void {
        return a.clone();
    }
    a.clone()
}

/// Computes the result type of PHP's `??` / `??=` merge.
///
/// `??` performs **no coercion**: it yields the left operand verbatim when that operand is set
/// and non-null, otherwise the right operand verbatim. Folding the two arms with the general
/// [`wider_type_syntactic`] heuristic is therefore wrong here — that helper implements PHP's
/// *coercion* order, in which `Str` absorbs the other arm. Under it `["a" => true]["a"] ?? "M"`
/// typed as `string`, so the boolean hit came back stringified as `"1"`; the same collapse hit
/// `int`, `float`, `array` and `mixed` element reads. When the two arms are not the same type
/// the only honest static answer is `Mixed`, which is exactly what the IR-level merge
/// (`wider_type_for_merge` in `src/ir_lower/expr/mod.rs`) already materializes — this makes the
/// checker agree with the code that is actually emitted instead of relabelling one arm.
///
/// Containers merge element-wise rather than collapsing to `Mixed` so the pervasive
/// `$arr ?? []` idiom keeps its element type (an empty literal is `Array(Never)`).
///
/// A `null` default (checker `Void`) keeps a scalar value nullable: `$n ?? null` over `?int $n`
/// is `int|null`, as `$n ?: null` already is, and `$m[$k] ?? null` over an `array<float>` is
/// `float|null`, because the read can miss. An unboxed scalar slot has nowhere to put PHP null
/// (see [`is_unboxed_scalar_type`]), so typing the result as the bare scalar left the null arm
/// reading back as `9223372036854775806`, `true`, `0.0` or `""` (#1944, #1835). Containers,
/// objects and pointers keep their own type beside a null default: their pointer word carries
/// the null, so `$cfg["items"] ?? null` stays `array<int>` and still feeds `array_merge()`. A
/// default that never yields (`throw`, `exit`) reaches this merge as `Never` and leaves the
/// value type alone.
///
/// This is deliberately a dedicated helper and not a change to [`wider_type_syntactic`]: that
/// one is shared with closure return widening, match/ternary joins and array-element widening,
/// where PHP's coercion order is the right answer.
pub(crate) fn null_coalesce_merge_type(value_ty: &PhpType, default_ty: &PhpType) -> PhpType {
    if value_ty == default_ty {
        return value_ty.clone();
    }
    if matches!(value_ty, PhpType::Never | PhpType::Void) {
        return default_ty.clone();
    }
    if matches!(default_ty, PhpType::Never) {
        return value_ty.clone();
    }
    // `$map[$k] ?? null` is the value's type OR null. Dropping the null typed it as the bare
    // element type, whose storage cannot hold null: a missing int read as 0, a string as "", and
    // a callable as a null descriptor that is truthy and crashes when called -- Laravel's
    // `Connection::getResolver()` (`static::$resolvers[$driver] ?? null`) on every query.
    if matches!(default_ty, PhpType::Void) {
        return match value_ty {
            // The tagged scalar layouts carry the null member in their own representation.
            _ if is_unboxed_scalar_type(value_ty) => scalar_with_null_member(value_ty),
            PhpType::Mixed => PhpType::Mixed,
            // Arrays and objects are pointers whose null state is their own sentinel.
            PhpType::Array(_) | PhpType::Object(_) => value_ty.clone(),
            PhpType::Union(members) if members.contains(&PhpType::Void) => value_ty.clone(),
            PhpType::Union(members) => {
                let mut members = members.clone();
                members.push(PhpType::Void);
                PhpType::Union(members)
            }
            other => PhpType::Union(vec![other.clone(), PhpType::Void]),
        };
    }
    if matches!(
        (value_ty, default_ty),
        (PhpType::Bool, PhpType::False) | (PhpType::False, PhpType::Bool)
    ) {
        return PhpType::Bool;
    }
    match (value_ty, default_ty) {
        (PhpType::Array(left), PhpType::Array(right)) => {
            PhpType::Array(Box::new(null_coalesce_merge_type(left, right)))
        }
        (
            PhpType::AssocArray { key: left_key, value: left_value },
            PhpType::AssocArray { key: right_key, value: right_value },
        ) => PhpType::AssocArray {
            key: Box::new(merge_array_key_types(*left_key.clone(), *right_key.clone())),
            value: Box::new(null_coalesce_merge_type(left_value, right_value)),
        },
        _ => PhpType::Mixed,
    }
}

/// Adds the null member to an unboxed scalar type: `int` becomes `int|null` and `int|string`
/// becomes `int|string|null`. The caller has checked [`is_unboxed_scalar_type`], so the type
/// never holds null already.
fn scalar_with_null_member(scalar: &PhpType) -> PhpType {
    let mut members = match scalar {
        PhpType::Union(members) => members.clone(),
        other => vec![other.clone()],
    };
    members.push(PhpType::Void);
    PhpType::Union(members)
}

/// Computes the union of two array types when one operand is an empty indexed array literal.
///
/// Returns `Some(PhpType)` when a + b can be expressed as a single type (identical arrays,
/// identical assoc arrays, or indexed+assoc with merged key/value types). Returns `None`
/// when the union cannot be expressed syntactically (e.g., two different assoc arrays).
/// Called from binary-op type inference to handle `[] + $arr` PHP semantics.
fn array_union_type_syntactic(a: &PhpType, b: &PhpType) -> Option<PhpType> {
    match (a, b) {
        (PhpType::Array(left), PhpType::Array(right)) if left == right => {
            Some(PhpType::Array(left.clone()))
        }
        (
            PhpType::AssocArray {
                key: left_key,
                value: left_value,
            },
            PhpType::AssocArray {
                key: right_key,
                value: right_value,
            },
        ) => {
            let key = if left_key == right_key {
                left_key.clone()
            } else {
                Box::new(PhpType::Mixed)
            };
            let value = if left_value == right_value {
                left_value.clone()
            } else {
                Box::new(PhpType::Mixed)
            };
            Some(PhpType::AssocArray { key, value })
        }
        (PhpType::Array(left_value), PhpType::AssocArray { key, value }) => {
            Some(PhpType::AssocArray {
                key: Box::new(merge_array_key_types(PhpType::Int, *key.clone())),
                value: Box::new(array_union_value_type_syntactic(left_value, value)),
            })
        }
        (PhpType::AssocArray { key, value }, PhpType::Array(right_value)) => {
            Some(PhpType::AssocArray {
                key: Box::new(merge_array_key_types(*key.clone(), PhpType::Int)),
                value: Box::new(array_union_value_type_syntactic(value, right_value)),
            })
        }
        _ => None,
    }
}

/// Computes the union value type for array + assoc-array unions.
///
/// Takes the element type of an indexed array and the value type of an assoc array
/// and returns the merged value type: `Mixed` if they differ, otherwise the common type.
/// `Never` is treated as identity. Used only in `array_union_type_syntactic`.
fn array_union_value_type_syntactic(left: &PhpType, right: &PhpType) -> PhpType {
    if left == right {
        left.clone()
    } else if matches!(left, PhpType::Never) {
        right.clone()
    } else if matches!(right, PhpType::Never) {
        left.clone()
    } else {
        PhpType::Mixed
    }
}

/// Returns true if the expression is an empty `array(...)` literal.
///
/// Used to detect the PHP `[] + $arr` pattern in binary-op type inference, where an
/// empty indexed array on either side should return the other operand's type.
fn is_empty_indexed_array_literal(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::ArrayLiteral(elems) if elems.is_empty())
}

/// Returns `true` when `expr` is a compile-time integer literal.
/// Infers the `PhpType` of an expression from its syntactic form.
///
/// A best-effort syntactic heuristic — not full type inference. Handles literals,
/// casts, null-coalesce, ternary, match, array literals, binary operators, function calls,
/// and `new` expressions. Returns a conservative type for unrecognized constructs.
pub fn infer_expr_type_syntactic(expr: &Expr) -> PhpType {
    match &expr.kind {
        // A reference element carries the storage type of the place it aliases.
        ExprKind::Reference(inner) => infer_expr_type_syntactic(inner),
        ExprKind::StringLiteral(_) => PhpType::Str,
        ExprKind::IntLiteral(_) => PhpType::Int,
        ExprKind::FloatLiteral(_) => PhpType::Float,
        ExprKind::BoolLiteral(false) => PhpType::False,
        ExprKind::BoolLiteral(true) => PhpType::Bool,
        ExprKind::Null => PhpType::Void,
        ExprKind::Cast {
            target: CastType::String,
            ..
        } => PhpType::Str,
        ExprKind::Cast {
            target: CastType::Int,
            ..
        } => PhpType::Int,
        ExprKind::Cast {
            target: CastType::Float,
            ..
        } => PhpType::Float,
        ExprKind::Cast {
            target: CastType::Bool,
            ..
        } => PhpType::Bool,
        // Same classification as the checker. Without this arm the `_ => Int` fallback below
        // types `(array) "x"` as `int`, and an array literal that contains the cast stores the
        // array's truthiness instead of the array.
        ExprKind::Cast {
            target: CastType::Array,
            expr,
        } => crate::types::array_cast_result_type(&infer_expr_type_syntactic(expr)),
        ExprKind::Cast {
            target: CastType::Object,
            expr,
        } => match infer_expr_type_syntactic(expr) {
            object @ PhpType::Object(_) => object,
            _ => PhpType::Object("stdClass".to_string()),
        },
        ExprKind::FunctionCall { name, args } => match name.as_str() {
            "eval" => PhpType::Mixed,
            "substr" | "strtolower" | "strtoupper" | "trim" | "ltrim" | "rtrim" | "str_repeat"
            | "strrev" | "chr" | "str_replace" | "str_ireplace" | "ucfirst" | "lcfirst"
            | "ucwords" | "str_pad" | "implode" | "sprintf" | "vsprintf" | "nl2br" | "wordwrap" | "md5"
            | "sha1" | "hash" | "substr_replace" | "addslashes" | "stripslashes"
            | "htmlspecialchars" | "htmlentities" | "html_entity_decode" | "urlencode" | "urldecode"
            | "base64_encode" | "bin2hex" | "hex2bin" | "number_format"
            | "date" | "json_encode" | "json_decode" | "json_last_error_msg" | "gettype"
            | "chunk_split" | "quotemeta" | "base_convert"
            // `join` is `implode`'s alias, and dechex/decbin/decoct render integers as
            // strings. Without these arms an array literal such as `[dechex($n)]` would take
            // the `_ => PhpType::Int` fallback below, type the element `int`, and read the
            // string result registers as an integer — `["a"]` came out as `[0]`.
            | "join" | "dechex" | "decbin" | "decoct" => PhpType::Str,
            "strpos" | "strrpos" | "stripos" | "strripos"
            | "array_search" | "grapheme_strrev" | "fileatime"
            | "filectime" | "fileperms" | "fileowner" | "filegroup" | "fileinode"
            | "filetype" | "stat" | "lstat" | "fstat" | "fgetc" | "readfile"
            | "readlink" | "stream_get_contents" | "stream_copy_to_stream" | "clamp"
            // hexdec/bindec/octdec return `int|float`, whose shared codegen representation
            // is `Mixed`; the boxed cell must not be read back as a raw integer.
            | "hexdec" | "bindec" | "octdec"
            // `base64_decode()` returns `string|false` because `$strict = true` rejects a
            // character outside the Base64 alphabet with `false`. Its representation is the
            // same boxed `Mixed` cell, so it must not be read back as a string pair.
            | "base64_decode" => {
                PhpType::Mixed
            }
            "fopen" | "tmpfile" => PhpType::Union(vec![PhpType::stream_resource(), PhpType::False]),
            "strlen" | "ord" | "count" | "intval" | "abs" | "intdiv" | "printf"
            | "rand" | "time" | "fpassthru" | "linkinfo"
            // Listed explicitly rather than left to the `_ => PhpType::Int` fallback, so a
            // future change to that fallback cannot silently retype them.
            | "substr_compare" | "substr_count" | "strncmp" | "strncasecmp"
            // Both memory reporters answer a byte count from one allocator counter word.
            | "memory_get_usage" | "memory_get_peak_usage" => PhpType::Int,
            "floatval" | "floor" | "ceil" | "round" | "sqrt" | "pow" | "fmod" | "sin" | "cos"
            | "tan" | "asin" | "acos" | "atan" | "atan2" | "sinh" | "cosh" | "tanh" | "log"
            | "log2" | "log10" | "exp" | "hypot" | "pi" | "deg2rad" | "rad2deg" => PhpType::Float,
            "ptr" | "ptr_null" | "buffer_ptr" => PhpType::Pointer(None),
            "ptr_offset" => {
                if let Some(first_arg) = args.first() {
                    match infer_expr_type_syntactic(first_arg) {
                        PhpType::Pointer(tag) => PhpType::Pointer(tag),
                        _ => PhpType::Pointer(None),
                    }
                } else {
                    PhpType::Pointer(None)
                }
            }
            "ptr_is_null" | "__elephc_ptr_is_null" | "define" | "json_validate" | "flock" | "symlink"
            | "link" => PhpType::Bool,
            "ptr_sizeof" | "ptr_get" | "__elephc_ptr_get" | "ptr_read8" | "ptr_read32" => PhpType::Int,
            _ => PhpType::Mixed,
        },
        ExprKind::MethodCall { .. }
        | ExprKind::NullsafeMethodCall { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. }
        | ExprKind::StaticMethodCall { .. }
        | ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. } => PhpType::Mixed,
        ExprKind::Assignment { value, .. } => infer_expr_type_syntactic(value),
        ExprKind::NullCoalesce { value, default } => {
            let left_ty = infer_expr_type_syntactic(value);
            // A default that never yields (`throw`, `exit`) is not a null arm.
            let right_ty = if expr_guarantees_function_exit(default) {
                PhpType::Never
            } else {
                infer_expr_type_syntactic(default)
            };
            null_coalesce_merge_type(&left_ty, &right_ty)
        }
        ExprKind::ErrorSuppress(inner) => infer_expr_type_syntactic(inner),
        ExprKind::Print(_) => PhpType::Int,
        ExprKind::Throw(_) => PhpType::Void,
        ExprKind::Ternary {
            then_expr,
            else_expr,
            ..
        } => {
            let then_ty = infer_expr_type_syntactic(then_expr);
            let else_ty = infer_expr_type_syntactic(else_expr);
            if then_ty == else_ty {
                then_ty
            } else if then_ty == PhpType::Str || else_ty == PhpType::Str {
                PhpType::Str
            } else if then_ty == PhpType::Float || else_ty == PhpType::Float {
                PhpType::Float
            } else {
                then_ty
            }
        }
        ExprKind::ShortTernary { value, default } => {
            let value_ty = infer_expr_type_syntactic(value);
            let default_ty = infer_expr_type_syntactic(default);
            wider_type_syntactic(&value_ty, &default_ty)
        }
        ExprKind::Match { arms, default, .. } => {
            let mut result_ty = default
                .as_ref()
                .map(|expr| infer_expr_type_syntactic(expr))
                .unwrap_or(PhpType::Void);
            for (_, arm_expr) in arms {
                let arm_ty = infer_expr_type_syntactic(arm_expr);
                result_ty = wider_type_syntactic(&result_ty, &arm_ty);
            }
            result_ty
        }
        ExprKind::ArrayLiteral(elems) => {
            PhpType::Array(Box::new(array_literal_element_type_syntactic(elems)))
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            let mut key_ty: Option<PhpType> = None;
            let mut value_ty: Option<PhpType> = None;
            for (key, value) in entries {
                let next_key = normalized_array_key_type(key, infer_expr_type_syntactic(key));
                let next_value = infer_expr_type_syntactic(value);
                key_ty = Some(match key_ty {
                    Some(current) => merge_array_key_types(current, next_key),
                    None => next_key,
                });
                value_ty = Some(match value_ty {
                    Some(current) => {
                        merge_array_literal_element_type_syntactic(current, next_value)
                    }
                    None => next_value,
                });
            }
            PhpType::AssocArray {
                key: Box::new(key_ty.unwrap_or(PhpType::Mixed)),
                value: Box::new(value_ty.unwrap_or(PhpType::Mixed)),
            }
        }
        // A literal mixing keys with a spread is always a hash, and the spread renumbers the
        // integer keys it contributes, so only the value slot is worth naming: a spread entry
        // contributes its SOURCE's value type, exactly as the lowering merges it in.
        ExprKind::ArrayLiteralMixed(entries) => {
            let mut value_ty: Option<PhpType> = None;
            for entry in entries {
                let next_value = match entry {
                    // The entry holds the `...$source` node itself; the helper types the
                    // operand under it.
                    ArrayEntry::Spread(source) => {
                        let inner = match &source.kind {
                            ExprKind::Spread(inner) => inner.as_ref(),
                            _ => source,
                        };
                        assoc_spread_entry_types_syntactic(inner).1
                    }
                    ArrayEntry::Keyed(_, value) | ArrayEntry::Value(value)
                    | ArrayEntry::Reference(value) | ArrayEntry::KeyReference(_, value) => {
                        infer_expr_type_syntactic(value)
                    }
                };
                value_ty = Some(match value_ty {
                    Some(current) => {
                        merge_array_literal_element_type_syntactic(current, next_value)
                    }
                    None => next_value,
                });
            }
            PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(value_ty.unwrap_or(PhpType::Mixed)),
            }
        }
        ExprKind::NewObject { class_name, .. } => PhpType::Object(class_name.as_str().to_string()),
        ExprKind::NewDynamicObject { fallback_class, .. } => {
            PhpType::Object(fallback_class.as_str().to_string())
        }
        ExprKind::NewScopedObject { .. } => PhpType::Object(String::new()),
        // `new $class()` names its class at run time: an object of a class nothing here knows,
        // which the checker already types `Mixed`. Left to the `int` fallback, a closure whose
        // body is `fn ($class) => new $class()` was given an `int` return type and converted
        // every object it built to a number on the way out -- Doctrine DBAL's
        // `Type::createTypeRegistry()` maps its type classes exactly so.
        ExprKind::NewDynamic { .. } => PhpType::Mixed,
        // A catalogued global constant has its catalogued type: left to the `int` fallback,
        // `private string $algorithm = \PASSWORD_BCRYPT;` (Symfony's `NativePasswordHasher`) was
        // refused as "default expects Str, got Int", and with it the class.
        ExprKind::ConstRef(name) => {
            elephc_builtin_contract::lookup_constant(name.as_str())
                .map(|constant| crate::types::predefined_constants::php_type_of(constant.value))
                .unwrap_or(PhpType::Int)
        }
        ExprKind::ClassConstant { .. }
        | ExprKind::ObjectClassName { .. }
        | ExprKind::ScopedConstantAccess { .. } => PhpType::Str,
        ExprKind::DynamicScopedConstantAccess { .. } => PhpType::Mixed,
        ExprKind::This => PhpType::Object(String::new()),
        ExprKind::Closure { .. } | ExprKind::FirstClassCallable(_) => PhpType::Callable,
        ExprKind::PtrCast { target_type, .. } => PhpType::Pointer(Some(target_type.clone())),
        ExprKind::BinaryOp { left, op, right } => match op {
            BinOp::Add => {
                let lt = infer_expr_type_syntactic(left);
                let rt = infer_expr_type_syntactic(right);
                if matches!((&lt, &rt), (PhpType::Array(_), PhpType::Array(_)))
                    && is_empty_indexed_array_literal(left)
                {
                    rt
                } else if matches!((&lt, &rt), (PhpType::Array(_), PhpType::Array(_)))
                    && is_empty_indexed_array_literal(right)
                {
                    lt
                } else if let Some(ty) = array_union_type_syntactic(&lt, &rt) {
                    ty
                } else if lt == PhpType::Float || rt == PhpType::Float {
                    PhpType::Float
                } else if let Some(ty) = checked_literal_int_arithmetic_type(op, left, right) {
                    ty
                } else if int_arithmetic_identity_is_always_int(op, left, right) {
                    PhpType::Int
                } else {
                    PhpType::Mixed
                }
            }
            BinOp::Sub | BinOp::Mul | BinOp::Mod => {
                let lt = infer_expr_type_syntactic(left);
                let rt = infer_expr_type_syntactic(right);
                if *op == BinOp::Mod {
                    PhpType::Int
                } else if lt == PhpType::Float || rt == PhpType::Float {
                    PhpType::Float
                } else if matches!(op, BinOp::Sub | BinOp::Mul) {
                    if let Some(ty) = checked_literal_int_arithmetic_type(op, left, right) {
                        ty
                    } else if int_arithmetic_identity_is_always_int(op, left, right) {
                        PhpType::Int
                    } else {
                        PhpType::Mixed
                    }
                } else {
                    PhpType::Int
                }
            }
            // php's `int / int` is an `int` when exact; see `infer_binary_op_type`. Like `**`,
            // only lowering knows whether both operands really are integers, and it emits the
            // int-preserving `ICheckedDiv` for those alone.
            BinOp::Div => {
                let lt = infer_expr_type_syntactic(left);
                let rt = infer_expr_type_syntactic(right);
                if lt == PhpType::Float || rt == PhpType::Float {
                    PhpType::Float
                } else if let (Some(lhs), Some(rhs)) = (int_literal_value(left), int_literal_value(right)) {
                    if rhs != 0 && lhs.checked_rem(rhs) == Some(0) {
                        PhpType::Int
                    } else {
                        PhpType::Float
                    }
                } else {
                    PhpType::Mixed
                }
            }
            BinOp::Pow => {
                // PHP's `**` keeps an integer result when both operands are ints, the
                // exponent is non-negative and the value fits; otherwise it is a float.
                let lt = infer_expr_type_syntactic(left);
                let rt = infer_expr_type_syntactic(right);
                if lt == PhpType::Float || rt == PhpType::Float {
                    PhpType::Float
                } else if let Some(ty) = checked_literal_int_arithmetic_type(op, left, right) {
                    ty
                } else {
                    PhpType::Mixed
                }
            }
            BinOp::Eq
            | BinOp::NotEq
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::LtEq
            | BinOp::GtEq
            | BinOp::StrictEq
            | BinOp::StrictNotEq
            | BinOp::And
            | BinOp::Or
            | BinOp::Xor => PhpType::Bool,
            BinOp::Concat => PhpType::Str,
            _ => PhpType::Int,
        },
        ExprKind::InstanceOf { .. } => PhpType::Bool,
        // `!` always yields a bool, as the checker and `lower_not` type it; the `int` default
        // made a merge of `!$flag` with an int collapse into an int slot.
        ExprKind::Not(_) => PhpType::Bool,
        // A catalogued predefined constant has a known scalar type. Without this arm a string
        // constant such as `DATE_ATOM` in an untyped property default typed its slot `int`,
        // and the property initializer could not store the string.
        ExprKind::ConstRef(name) => predefined_scalar_constant_type(name.as_str()).unwrap_or(PhpType::Int),
        _ => PhpType::Int,
    }
}

/// Returns the scalar type of a predefined constant from the shared catalog, if it has one.
fn predefined_scalar_constant_type(name: &str) -> Option<PhpType> {
    let constant = elephc_builtin_contract::lookup_constant(name)?;
    if !crate::types::predefined_constants::is_registered_constant(name) {
        return None;
    }
    match constant.value.php_type() {
        elephc_builtin_contract::ConstType::Int => Some(PhpType::Int),
        elephc_builtin_contract::ConstType::Float => Some(PhpType::Float),
        elephc_builtin_contract::ConstType::Str => Some(PhpType::Str),
        elephc_builtin_contract::ConstType::Bool => Some(PhpType::Bool),
        elephc_builtin_contract::ConstType::Null => None,
    }
}

/// Returns the exact result type for literal-only checked integer arithmetic.
fn checked_literal_int_arithmetic_type(op: &BinOp, left: &Expr, right: &Expr) -> Option<PhpType> {
    let lhs = int_literal_value(left)?;
    let rhs = int_literal_value(right)?;
    let fits = match op {
        BinOp::Add => lhs.checked_add(rhs).is_some(),
        BinOp::Sub => lhs.checked_sub(rhs).is_some(),
        BinOp::Mul => lhs.checked_mul(rhs).is_some(),
        BinOp::Pow => int_pow_result_fits(lhs, rhs),
        _ => return None,
    };
    Some(if fits { PhpType::Int } else { PhpType::Float })
}

/// Returns whether PHP's `int ** int` keeps an integer result for these literals.
///
/// Mirrors `zend_pow_function_base` (and `crate::optimize::fold::ops::try_fold_int_pow`):
/// a negative exponent is always a double, `exp == 0` and `base == 0` answer immediately,
/// and otherwise the square-and-multiply loop reports the first `i64` multiplication that
/// would overflow — the exact point where PHP promotes the result to a double.
fn int_pow_result_fits(base: i64, exponent: i64) -> bool {
    if exponent < 0 {
        return false;
    }
    if exponent == 0 || base == 0 {
        return true;
    }
    let (mut accumulated, mut factor, mut remaining) = (1i64, base, exponent);
    while remaining >= 1 {
        if remaining % 2 == 1 {
            remaining -= 1;
            match accumulated.checked_mul(factor) {
                Some(product) => accumulated = product,
                None => return false,
            }
        } else {
            remaining /= 2;
            match factor.checked_mul(factor) {
                Some(product) => factor = product,
                None => return false,
            }
        }
        if remaining == 0 {
            return true;
        }
    }
    true
}

/// Returns `true` when an integer arithmetic expression cannot overflow.
fn int_arithmetic_identity_is_always_int(op: &BinOp, left: &Expr, right: &Expr) -> bool {
    match op {
        BinOp::Add => is_zero_int_literal(left) || is_zero_int_literal(right),
        BinOp::Sub => is_zero_int_literal(right),
        BinOp::Mul => {
            is_zero_int_literal(left)
                || is_zero_int_literal(right)
                || is_one_int_literal(left)
                || is_one_int_literal(right)
        }
        _ => false,
    }
}

/// Extracts an integer literal value from a literal expression.
pub(super) fn int_literal_value(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        _ => None,
    }
}

/// Returns `true` for the literal integer zero.
fn is_zero_int_literal(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::IntLiteral(0))
}

/// Returns `true` for the literal integer one.
fn is_one_int_literal(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::IntLiteral(1))
}

/// Infers the element type for an indexed array literal without scalar coercion widening.
fn array_literal_element_type_syntactic(elems: &[Expr]) -> PhpType {
    let mut elem_ty = elems
        .first()
        .map(infer_expr_type_syntactic)
        .unwrap_or(PhpType::Never);
    for elem in elems.iter().skip(1) {
        elem_ty = merge_array_literal_element_type_syntactic(
            elem_ty,
            infer_expr_type_syntactic(elem),
        );
    }
    elem_ty
}

/// Returns the `(key, value)` types one associative-literal spread entry contributes.
///
/// A spread merges its SOURCE's own keys and values into the literal, so an indexed source
/// contributes integer keys and a hash source contributes the source's key type. Anything this
/// syntactic pass cannot name stays `Mixed` on both slots rather than inheriting the generic
/// `PhpType::Int` fallback that `infer_expr_type_syntactic` ends with.
fn assoc_spread_entry_types_syntactic(inner: &Expr) -> (PhpType, PhpType) {
    match infer_expr_type_syntactic(inner) {
        PhpType::Array(elem) => (PhpType::Int, *elem),
        PhpType::AssocArray { key, value } => (*key, *value),
        _ => (PhpType::Mixed, PhpType::Mixed),
    }
}

/// Merges two indexed-array literal element types, using Mixed for heterogeneous slots.
fn merge_array_literal_element_type_syntactic(existing: PhpType, next: PhpType) -> PhpType {
    if existing == next {
        return existing;
    }
    if matches!(existing, PhpType::Never) {
        return next;
    }
    if matches!(next, PhpType::Never) {
        return existing;
    }
    PhpType::Mixed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::Name;
    use crate::parser::ast::StaticReceiver;
    use crate::span::Span;

    /// Verifies syntactic type inference treats eval as a runtime Mixed value.
    #[test]
    fn test_syntactic_eval_return_type_is_mixed() {
        let expr = Expr {
            kind: ExprKind::FunctionCall {
                name: Name::unqualified("eval"),
                args: vec![Expr {
                    kind: ExprKind::StringLiteral("return 1;".to_string()),
                    span: Span::dummy(),
                }],
            },
            span: Span::dummy(),
        };

        assert_eq!(infer_expr_type_syntactic(&expr), PhpType::Mixed);
    }

    /// Verifies an unresolved function call retains a dynamic result instead of inventing an
    /// integer contract that later chained operations cannot satisfy.
    #[test]
    fn test_syntactic_unknown_function_call_is_mixed() {
        let expr = Expr::new(
            ExprKind::FunctionCall {
                name: Name::unqualified("unknown_result"),
                args: Vec::new(),
            },
            Span::dummy(),
        );

        assert_eq!(infer_expr_type_syntactic(&expr), PhpType::Mixed);
    }

    /// Verifies a method call without semantic metadata keeps a dynamic syntactic result.
    #[test]
    fn test_syntactic_method_call_is_mixed() {
        let expr = Expr::new(
            ExprKind::MethodCall {
                object: Box::new(Expr::new(ExprKind::Variable("value".to_string()), Span::dummy())),
                method: "produce".to_string(),
                args: Vec::new(),
            },
            Span::dummy(),
        );

        assert_eq!(infer_expr_type_syntactic(&expr), PhpType::Mixed);
    }

    /// Verifies a static method call without semantic metadata keeps a dynamic syntactic result.
    #[test]
    fn test_syntactic_static_method_call_is_mixed() {
        let expr = Expr::new(
            ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Named(Name::unqualified("Factory")),
                method: "produce".to_string(),
                args: Vec::new(),
            },
            Span::dummy(),
        );

        assert_eq!(infer_expr_type_syntactic(&expr), PhpType::Mixed);
    }

    /// Verifies indirect callable syntax has no fabricated scalar return contract.
    #[test]
    fn test_syntactic_indirect_callable_calls_are_mixed() {
        let expr_call = Expr::new(
            ExprKind::ExprCall {
                callee: Box::new(Expr::new(ExprKind::Variable("callback".to_string()), Span::dummy())),
                args: Vec::new(),
            },
            Span::dummy(),
        );
        let closure_call = Expr::new(
            ExprKind::ClosureCall {
                var: "callback".to_string(),
                args: Vec::new(),
            },
            Span::dummy(),
        );

        assert_eq!(infer_expr_type_syntactic(&expr_call), PhpType::Mixed);
        assert_eq!(infer_expr_type_syntactic(&closure_call), PhpType::Mixed);
    }

    /// Verifies an assignment expression has the assigned value's syntactic result type.
    #[test]
    fn test_syntactic_assignment_uses_value_type() {
        let expr = Expr::new(
            ExprKind::Assignment {
                target: Box::new(Expr::new(
                    ExprKind::Variable("value".to_string()),
                    Span::dummy(),
                )),
                value: Box::new(Expr::float_lit(1.5)),
                result_target: None,
                prelude: Vec::new(),
                conditional_value_temp: None,
            },
            Span::dummy(),
        );

        assert_eq!(infer_expr_type_syntactic(&expr), PhpType::Float);
    }

    /// Verifies syntactic indexed plus assoc array union type.
    #[test]
    fn test_syntactic_indexed_plus_assoc_array_union_type() {
        let ty = array_union_type_syntactic(
            &PhpType::Array(Box::new(PhpType::Str)),
            &PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Str),
            },
        );

        assert_eq!(
            ty,
            Some(PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Str),
            })
        );
    }

    /// Verifies syntactic assoc plus indexed array union type.
    #[test]
    fn test_syntactic_assoc_plus_indexed_array_union_type() {
        let ty = array_union_type_syntactic(
            &PhpType::AssocArray {
                key: Box::new(PhpType::Int),
                value: Box::new(PhpType::Str),
            },
            &PhpType::Array(Box::new(PhpType::Int)),
        );

        assert_eq!(
            ty,
            Some(PhpType::AssocArray {
                key: Box::new(PhpType::Int),
                value: Box::new(PhpType::Mixed),
            })
        );
    }

    /// Builds an `ArrayLiteralAssoc` expression from `(key, value)` pairs for inference tests.
    fn assoc_literal(entries: Vec<(Expr, Expr)>) -> Expr {
        Expr::new(
            ExprKind::ArrayLiteralAssoc(entries),
            crate::span::Span::dummy(),
        )
    }

    /// Regression for issue #413: an associative literal with divergent value types must infer a
    /// `Mixed` value slot instead of widening `Int`+`Str` to `Str` (which rejected `prop_set`).
    #[test]
    fn test_syntactic_assoc_literal_heterogeneous_values_are_mixed() {
        let ty = infer_expr_type_syntactic(&assoc_literal(vec![
            (Expr::string_lit("n"), Expr::int_lit(1)),
            (Expr::string_lit("s"), Expr::string_lit("hi")),
        ]));

        assert_eq!(
            ty,
            PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            }
        );
    }

    /// Verifies that a homogeneous associative literal keeps its concrete value type rather than
    /// being widened to `Mixed`, so the fix does not over-box uniform payloads.
    #[test]
    fn test_syntactic_assoc_literal_homogeneous_values_stay_concrete() {
        let ty = infer_expr_type_syntactic(&assoc_literal(vec![
            (Expr::string_lit("a"), Expr::string_lit("x")),
            (Expr::string_lit("b"), Expr::string_lit("y")),
        ]));

        assert_eq!(
            ty,
            PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Str),
            }
        );
    }

    /// Verifies a spread entry of a mixed literal contributes its SOURCE's value type, while the
    /// key slot stays `Mixed` because the spread renumbers the integer keys it contributes.
    #[test]
    fn test_syntactic_mixed_literal_spread_entry_value_type_comes_from_the_source() {
        let source = assoc_literal(vec![(Expr::string_lit("b"), Expr::string_lit("y"))]);
        let ty = infer_expr_type_syntactic(&Expr::new(
            ExprKind::ArrayLiteralMixed(vec![
                ArrayEntry::Keyed(Expr::string_lit("a"), Expr::string_lit("x")),
                ArrayEntry::Spread(Expr::new(ExprKind::Spread(Box::new(source)), Span::dummy())),
            ]),
            Span::dummy(),
        ));

        assert_eq!(
            ty,
            PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Str),
            }
        );
    }

    /// Verifies a spread whose source this pass cannot name keeps the value slot `Mixed`.
    #[test]
    fn test_syntactic_mixed_literal_unknown_spread_source_widens_to_mixed() {
        let ty = infer_expr_type_syntactic(&Expr::new(
            ExprKind::ArrayLiteralMixed(vec![
                ArrayEntry::Keyed(Expr::string_lit("a"), Expr::string_lit("x")),
                ArrayEntry::Spread(Expr::new(
                    ExprKind::Spread(Box::new(Expr::var("extra"))),
                    Span::dummy(),
                )),
            ]),
            Span::dummy(),
        ));

        assert_eq!(
            ty,
            PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Mixed),
            }
        );
    }

    /// Builds an `(array)` cast so syntactic inference can be checked without a typed environment.
    fn array_cast(inner: Expr) -> Expr {
        Expr::new(
            ExprKind::Cast {
                target: CastType::Array,
                expr: Box::new(inner),
            },
            Span::dummy(),
        )
    }

    /// An `(array)` cast follows `ArrayCast`: scalars wrap, `null` is an empty array, and an
    /// array is returned unchanged. A literal that contains the cast must not fall through to `int`.
    #[test]
    fn test_syntactic_array_cast_matches_array_cast_classification() {
        assert_eq!(
            infer_expr_type_syntactic(&array_cast(Expr::string_lit("x"))),
            PhpType::Array(Box::new(PhpType::Str))
        );
        assert_eq!(
            infer_expr_type_syntactic(&array_cast(Expr::new(ExprKind::Null, Span::dummy()))),
            PhpType::Array(Box::new(PhpType::Never))
        );
        assert_eq!(
            infer_expr_type_syntactic(&array_cast(Expr::int_lit(1))),
            PhpType::Array(Box::new(PhpType::Int))
        );
        assert_eq!(
            infer_expr_type_syntactic(&array_cast(Expr::new(
                ExprKind::ArrayLiteral(vec![Expr::string_lit("x")]),
                Span::dummy(),
            ))),
            PhpType::Array(Box::new(PhpType::Str))
        );
        assert_eq!(
            infer_expr_type_syntactic(&Expr::new(
                ExprKind::ArrayLiteral(vec![array_cast(Expr::string_lit("x"))]),
                Span::dummy(),
            )),
            PhpType::Array(Box::new(PhpType::Array(Box::new(PhpType::Str))))
        );
        assert_eq!(
            infer_expr_type_syntactic(&assoc_literal(vec![(
                Expr::string_lit("k"),
                array_cast(Expr::int_lit(1)),
            )])),
            PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Array(Box::new(PhpType::Int))),
            }
        );
    }

    /// Verifies that three-way `Int`/`Str`/`Float` values collapse to `Mixed` instead of the
    /// scalar-coercion widening (`Int`+`Float` → `Float`) that would drop the string member.
    #[test]
    fn test_syntactic_assoc_literal_three_way_values_are_mixed() {
        let ty = infer_expr_type_syntactic(&assoc_literal(vec![
            (Expr::string_lit("a"), Expr::int_lit(1)),
            (Expr::string_lit("b"), Expr::string_lit("x")),
            (Expr::string_lit("c"), Expr::float_lit(1.5)),
        ]));

        assert_eq!(
            ty,
            PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            }
        );
    }

    /// A null default keeps an unboxed scalar nullable (issue #1944), while containers, objects
    /// and a `never` default keep the value type alone.
    #[test]
    fn test_null_coalesce_null_default_keeps_scalars_nullable() {
        assert_eq!(
            null_coalesce_merge_type(&PhpType::Int, &PhpType::Void),
            PhpType::Union(vec![PhpType::Int, PhpType::Void])
        );
        assert_eq!(
            null_coalesce_merge_type(&PhpType::Str, &PhpType::Void),
            PhpType::Union(vec![PhpType::Str, PhpType::Void])
        );
        assert_eq!(
            null_coalesce_merge_type(&PhpType::Union(vec![PhpType::Int, PhpType::Str]), &PhpType::Void),
            PhpType::Union(vec![PhpType::Int, PhpType::Str, PhpType::Void])
        );
        assert_eq!(null_coalesce_merge_type(&PhpType::Int, &PhpType::Never), PhpType::Int);
        assert_eq!(
            null_coalesce_merge_type(&PhpType::Array(Box::new(PhpType::Int)), &PhpType::Void),
            PhpType::Array(Box::new(PhpType::Int))
        );
        assert_eq!(
            null_coalesce_merge_type(&PhpType::Object("Item".to_string()), &PhpType::Void),
            PhpType::Object("Item".to_string())
        );
        assert_eq!(null_coalesce_merge_type(&PhpType::Mixed, &PhpType::Void), PhpType::Mixed);
        assert_eq!(null_coalesce_merge_type(&PhpType::Void, &PhpType::Int), PhpType::Int);
    }

    /// A `??` default that never yields is not a null arm: the syntactic type keeps the value.
    #[test]
    fn test_syntactic_null_coalesce_throw_default_keeps_value_type() {
        let expr = Expr {
            kind: ExprKind::NullCoalesce {
                value: Box::new(Expr::int_lit(1)),
                default: Box::new(Expr {
                    kind: ExprKind::Throw(Box::new(Expr::string_lit("none"))),
                    span: Span::dummy(),
                }),
            },
            span: Span::dummy(),
        };
        assert_eq!(infer_expr_type_syntactic(&expr), PhpType::Int);
        let nulled = Expr {
            kind: ExprKind::NullCoalesce {
                value: Box::new(Expr::int_lit(1)),
                default: Box::new(Expr { kind: ExprKind::Null, span: Span::dummy() }),
            },
            span: Span::dummy(),
        };
        assert_eq!(
            infer_expr_type_syntactic(&nulled),
            PhpType::Union(vec![PhpType::Int, PhpType::Void])
        );
    }
}
