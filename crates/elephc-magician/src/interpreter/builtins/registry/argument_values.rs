//! Purpose:
//! Refuses builtin arguments of the right type whose value PHP does not accept.
//!
//! Called from:
//! - `eval_declared_builtin_values_call_from_scope()`, once the argument types are settled.
//!
//! Key details:
//! - One table row states one PHP rule, so the messages read the same as php-src's.
//! - A handler keeps its own checks for values only it can judge (a DSN, a date, a pattern).
//! - The builtins with overloaded signatures (`implode()`, `strtr()`) refuse a type here, since
//!   the type of one argument decides what the other one may be.
//! - Omitted optional arguments are not checked: their defaults are always accepted.

use super::super::super::*;

/// The values PHP accepts for one parameter.
#[derive(Clone, Copy)]
enum ValueRule {
    /// A string or array that holds something; the text is PHP's wording of the refusal.
    NotEmpty(&'static str),
    /// An integer no smaller than the bound; the text is PHP's wording of the bound.
    AtLeast(i64, &'static str),
    /// An integer inside inclusive bounds; the text is PHP's wording of the range.
    Within(i64, i64, &'static str),
    /// A string without the given text; the second text is PHP's wording of the refusal.
    Without(&'static str, &'static str),
    /// A float above zero.
    PositiveFloat,
    /// An offset, counted from either end, that stays inside the first argument.
    OffsetInFirst,
}

use ValueRule::{AtLeast, NotEmpty, OffsetInFirst, PositiveFloat, Within, Without};

const NOT_EMPTY: ValueRule = NotEmpty("must not be empty");
const NOT_NEGATIVE: ValueRule = AtLeast(0, "must be greater than or equal to 0");
const POSITIVE: ValueRule = AtLeast(1, "must be greater than 0");
const BASE: ValueRule = Within(2, 36, "must be between 2 and 36 (inclusive)");

/// Function, zero-based position, parameter name, and the rule its value must satisfy.
const VALUE_RULES: &[(&str, usize, &str, ValueRule)] = &[
    ("array_fill", 1, "count", NOT_NEGATIVE),
    ("array_rand", 0, "array", NOT_EMPTY),
    ("base_convert", 1, "from_base", BASE),
    ("base_convert", 2, "to_base", BASE),
    ("chunk_split", 1, "length", POSITIVE),
    ("define", 0, "constant_name", Without("::", "cannot be a class constant")),
    ("dirname", 1, "levels", AtLeast(1, "must be greater than or equal to 1")),
    ("explode", 0, "separator", NOT_EMPTY),
    ("fread", 1, "length", POSITIVE),
    ("json_decode", 2, "depth", POSITIVE),
    ("log", 1, "base", PositiveFloat),
    ("scandir", 0, "directory", NOT_EMPTY),
    ("sleep", 0, "seconds", NOT_NEGATIVE),
    ("str_pad", 2, "pad_string", NotEmpty("must be a non-empty string")),
    ("str_pad", 3, "pad_type", Within(0, 2, "must be STR_PAD_LEFT, STR_PAD_RIGHT, or STR_PAD_BOTH")),
    ("str_repeat", 1, "times", NOT_NEGATIVE),
    ("str_split", 1, "length", POSITIVE),
    ("stripos", 2, "offset", OffsetInFirst),
    ("strncasecmp", 2, "length", NOT_NEGATIVE),
    ("strncmp", 2, "length", NOT_NEGATIVE),
    ("strpos", 2, "offset", OffsetInFirst),
    ("strripos", 2, "offset", OffsetInFirst),
    ("strrpos", 2, "offset", OffsetInFirst),
    ("substr_count", 1, "needle", NOT_EMPTY),
    ("substr_count", 2, "offset", OffsetInFirst),
    ("usleep", 0, "microseconds", NOT_NEGATIVE),
    ("wordwrap", 2, "break", NOT_EMPTY),
];

/// Returns whether `str_pad()` has anything to add: its length exceeds its string's.
fn needs_padding(arguments: &[RuntimeCellHandle], values: &mut impl RuntimeValueOps) -> Result<bool, EvalStatus> {
    let [string, length, ..] = arguments else { return Ok(false) };
    let length = eval_int_value(*length, values)?;
    Ok(usize::try_from(length).is_ok_and(|length| length > 0) && length as u64 > values.string_bytes(*string)?.len() as u64)
}

/// Throws the `ValueError` or arithmetic error PHP raises for a refused argument value.
pub(in crate::interpreter) fn eval_check_builtin_argument_values(
    name: &str,
    arguments: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let first_rule = VALUE_RULES.partition_point(|(function, ..)| *function < name);
    let rules = VALUE_RULES[first_rule..].iter().take_while(|(function, ..)| *function == name);
    for (_, index, parameter, rule) in rules {
        // PHP returns a string that needs no padding before looking at how to pad it.
        if name == "str_pad" && !needs_padding(arguments, values)? {
            break;
        }
        let Some(&value) = arguments.get(*index) else { continue };
        if let Some(refusal) = refused_value(*rule, value, arguments[0], values)? {
            let message = format!("{name}(): Argument #{} (${parameter}) {refusal}", index + 1);
            return eval_throw_builtin_exception("ValueError", &message, context, values);
        }
    }
    if let Some(refusal) = overload_refusal(name, arguments, context, values)? {
        return eval_throw_type_error(&format!("{name}(): {refusal}"), context, values);
    }
    let keyed = name == "hash_hmac";
    if (keyed || name == "hash") && !hash_algorithm_is_known(arguments[0], keyed, values)? {
        let kind = if keyed { "cryptographic hashing" } else { "hashing" };
        let message = format!("{name}(): Argument #1 ($algo) must be a valid {kind} algorithm");
        return eval_throw_builtin_exception("ValueError", &message, context, values);
    }
    if matches!(name, "file" | "file_get_contents" | "file_put_contents" | "fopen" | "readfile")
        && values.type_tag(arguments[0])? == EVAL_TAG_STRING
        && values.string_bytes(arguments[0])?.is_empty()
    {
        return eval_throw_builtin_exception("ValueError", "Path must not be empty", context, values);
    }
    eval_check_related_argument_values(name, arguments, context, values)
}

/// Returns PHP's refusal of a type that an overloaded signature rules out.
fn overload_refusal(
    name: &str,
    arguments: &[RuntimeCellHandle],
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    if !matches!(
        name,
        "implode" | "join" | "strtr" | "get_parent_class" | "method_exists" | "property_exists"
    ) {
        return Ok(None);
    }
    let mut tags = [None; 3];
    for (tag, &value) in tags.iter_mut().zip(arguments) {
        *tag = Some(values.type_tag(value)?);
    }
    let is_array = |tag: Option<u64>| matches!(tag, Some(EVAL_TAG_ARRAY | EVAL_TAG_ASSOC));
    // An explicit `null` as `strtr()`'s third argument selects the replacement-pair form.
    let strtr_pairs = name == "strtr"
        && match arguments.get(2) {
            Some(&to) => values.is_null(to)?,
            None => true,
        };
    let (refused, parameter) = match name {
        "implode" | "join" if is_array(tags[0]) && is_array(tags[1]) => {
            (0, "#1 ($separator) must be of type string")
        }
        "strtr" if !strtr_pairs && is_array(tags[1]) => (1, "#2 ($from) must be of type string"),
        "strtr" if strtr_pairs && !is_array(tags[1]) => (1, "#2 ($from) must be of type array"),
        "get_parent_class" if !matches!(tags[0], None | Some(EVAL_TAG_OBJECT | EVAL_TAG_STRING | EVAL_TAG_CALLABLE)) => {
            (0, "#1 ($object_or_class) must be an object or a valid class name")
        }
        "method_exists" | "property_exists"
            if !matches!(tags[0], Some(EVAL_TAG_OBJECT | EVAL_TAG_STRING | EVAL_TAG_CALLABLE)) =>
        {
            (0, "#1 ($object_or_class) must be of type object|string")
        }
        _ => return Ok(None),
    };
    let given = eval_given_type_name(arguments[refused], context, values)?;
    Ok(Some(format!("Argument {parameter}, {given} given")))
}

/// Tells whether the crypto library implements the named digest, in any letter case.
/// A keyed digest (`hash_hmac()`) also needs a cryptographic one.
fn hash_algorithm_is_known(
    name: RuntimeCellHandle,
    keyed: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let name = values.string_bytes(name)?;
    if keyed {
        return Ok(std::str::from_utf8(&name).is_ok_and(|name| {
            elephc_crypto::is_cryptographic(&name.to_ascii_lowercase())
        }));
    }
    Ok(eval_crypto_hash(&name, b"").is_ok())
}

/// Returns PHP's wording when `value` breaks `rule`.
fn refused_value(
    rule: ValueRule,
    value: RuntimeCellHandle,
    first: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<&'static str>, EvalStatus> {
    let (accepted, refusal) = match rule {
        NotEmpty(refusal) => {
            let empty = match values.type_tag(value)? {
                EVAL_TAG_STRING => values.string_bytes(value)?.is_empty(),
                EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => values.array_len(value)? == 0,
                _ => false,
            };
            (!empty, refusal)
        }
        Without(text, refusal) => {
            let found = values.type_tag(value)? == EVAL_TAG_STRING
                && values.string_bytes(value)?.windows(text.len()).any(|part| part == text.as_bytes());
            (!found, refusal)
        }
        PositiveFloat => {
            // PHP refuses `base <= 0`, which a `NAN` base does not satisfy.
            let accepted = values.type_tag(value)? != EVAL_TAG_FLOAT || {
                let base = f64::from_bits(values.raw_value_word(value)?);
                base.is_nan() || base > 0.0
            };
            (accepted, "must be greater than 0")
        }
        AtLeast(minimum, refusal) => {
            (int_argument(value, values)?.is_none_or(|value| value >= minimum), refusal)
        }
        Within(minimum, maximum, refusal) => {
            let accepted = int_argument(value, values)?
                .is_none_or(|value| (minimum..=maximum).contains(&value));
            (accepted, refusal)
        }
        OffsetInFirst => {
            let accepted = match int_argument(value, values)? {
                Some(offset) => offset.unsigned_abs() <= values.string_bytes(first)?.len() as u64,
                None => true,
            };
            (accepted, "must be contained in argument #1 ($haystack)")
        }
    };
    Ok((!accepted).then_some(refusal))
}

/// Reads an argument when it is an integer; `null` and other accepted types have no bound.
fn int_argument(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<i64>, EvalStatus> {
    Ok(if values.type_tag(value)? == EVAL_TAG_INT { Some(values.raw_value_word(value)? as i64) } else { None })
}

/// Checks the builtins whose accepted values depend on more than one argument.
fn eval_check_related_argument_values(
    name: &str,
    arguments: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if !matches!(name, "array_rand" | "intdiv" | "mt_rand" | "random_int" | "range" | "wordwrap") {
        return Ok(());
    }
    let mut ints = [None; 4];
    for (slot, &value) in ints.iter_mut().zip(arguments) {
        *slot = int_argument(value, values)?;
    }
    let refusal = match (name, ints) {
        ("intdiv", [_, Some(0), ..]) => {
            return eval_throw_builtin_exception("DivisionByZeroError", "Division by zero", context, values);
        }
        ("intdiv", [Some(i64::MIN), Some(-1), ..]) => {
            return eval_throw_builtin_exception(
                "ArithmeticError", "Division of PHP_INT_MIN by -1 is not an integer", context, values,
            );
        }
        ("random_int", [Some(minimum), Some(maximum), ..]) if minimum > maximum => {
            "Argument #1 ($min) must be less than or equal to argument #2 ($max)"
        }
        ("mt_rand", [Some(minimum), Some(maximum), ..]) if minimum > maximum => {
            "Argument #2 ($max) must be greater than or equal to argument #1 ($min)"
        }
        ("range", [_, _, Some(0), _]) => "Argument #3 ($step) cannot be 0",
        ("range", [Some(start), Some(end), Some(step), _]) if start < end && step < 0 => {
            "Argument #3 ($step) must be greater than 0 for increasing ranges"
        }
        ("range", [Some(start), Some(end), Some(step), _])
            if start != end && step.unsigned_abs() > start.abs_diff(end) =>
        {
            "Argument #3 ($step) must be less than the range spanned by argument #1 ($start) and argument #2 ($end)"
        }
        ("array_rand", [_, Some(count), ..])
            if count < 1 || count as u64 > values.array_len(arguments[0])? as u64 =>
        {
            "Argument #2 ($num) must be between 1 and the number of elements in argument #1 ($array)"
        }
        ("wordwrap", [_, Some(0), ..])
            if arguments.get(3).is_some_and(|cut| values.truthy(*cut).unwrap_or(false)) =>
        {
            "Argument #4 ($cut_long_words) cannot be true when argument #2 ($width) is 0"
        }
        _ => return Ok(()),
    };
    eval_throw_builtin_exception("ValueError", &format!("{name}(): {refusal}"), context, values)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rules are found by binary search, so a function's rows must stay sorted by name.
    #[test]
    fn value_rules_are_sorted_by_function() {
        assert!(VALUE_RULES.windows(2).all(|rows| rows[0].0 <= rows[1].0));
    }

    /// Every rule names a parameter the builtin really declares at that position.
    #[test]
    fn value_rules_name_declared_parameters() {
        for (function, index, parameter, _) in VALUE_RULES {
            let contract = elephc_builtin_contract::lookup(function).expect(function);
            assert_eq!(contract.params[*index].name, *parameter, "{function} parameter {index}");
        }
    }
}
