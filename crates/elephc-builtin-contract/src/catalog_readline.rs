//! Purpose:
//! Canonical contracts for PHP's `ext/readline` function surface.
//!
//! Called from:
//! - `crate::registry` when assembling the complete shared contract catalog.
//!
//! Key details:
//! - Every entry is `BuiltinKind::PreludeProvided`: the injected readline prelude
//!   declares the PHP-visible wrappers over the `elephc_readline` bridge externs.
//! - Parameter names, order and defaults spell PHP 8.5's `readline.stub.php` for a
//!   GNU Readline build, which has every function (the history list, the callback
//!   interface and `readline_on_new_line()`). Callables are `Mixed`, as elsewhere in
//!   the catalog, and `readline_info()`'s untyped `$value` is `Untyped`.

use crate::{Area, BuiltinContract, BuiltinId, BuiltinKind, DefaultSpec, ParamSpec, PhpModule, TypeSpec};

/// Builds one parameter, optionally with a default.
macro_rules! param {
    ($name:literal, $ty:expr) => {
        ParamSpec {
            name: $name,
            ty: $ty,
            default: None,
            by_ref: false,
            writes: None,
        }
    };
    ($name:literal, $ty:expr, $default:expr) => {
        ParamSpec {
            name: $name,
            ty: $ty,
            default: Some($default),
            by_ref: false,
            writes: None,
        }
    };
}

/// Builds one readline contract.
macro_rules! readline_contract {
    (
        $name:literal,
        [$($param:expr),* $(,)?], $returns:expr, $summary:literal
        $(,)?
    ) => {
        BuiltinContract {
            id: BuiltinId::from_canonical_name($name),
            name: $name,
            area: Area::Io,
            module: PhpModule::Readline,
            since: None,
            kind: BuiltinKind::PreludeProvided,
            params: &[$($param),*],
            variadic: None,
            variadic_by_ref: false,
            min_args: None,
            max_args: None,
            arity_error: None,
            returns: $returns,
            by_ref_return: false,
            summary: $summary,
            examples: &[],
            php_manual: None,
            deprecation: None,
            extension: false,
            internal: false,
            requirements: &[],
            variadic_writes: None,
        }
    };
}

/// The optional `?string` argument of `readline()` and the history file functions.
const OPTIONAL_STRING: TypeSpec = TypeSpec::Nullable(&TypeSpec::Str);

/// The `ext/readline` function contracts, in PHP stub order.
pub(crate) static CONTRACTS: &[BuiltinContract] = &[
    readline_contract!(
        "readline",
        [param!("prompt", OPTIONAL_STRING, DefaultSpec::Null)],
        TypeSpec::Union(&[TypeSpec::Str, TypeSpec::False]),
        "Reads a line from the user, with line editing, history and completion on a terminal."
    ),
    readline_contract!(
        "readline_info",
        [
            param!("var_name", OPTIONAL_STRING, DefaultSpec::Null),
            param!("value", TypeSpec::Untyped, DefaultSpec::Null),
        ],
        TypeSpec::Mixed,
        "Gets or sets the line editor's internal variables."
    ),
    readline_contract!(
        "readline_add_history",
        [param!("prompt", TypeSpec::Str)],
        TypeSpec::Bool,
        "Adds a line to the history list."
    ),
    readline_contract!(
        "readline_clear_history",
        [],
        TypeSpec::Bool,
        "Removes every entry from the history list."
    ),
    readline_contract!(
        "readline_list_history",
        [],
        TypeSpec::Array,
        "Returns the history list."
    ),
    readline_contract!(
        "readline_read_history",
        [param!("filename", OPTIONAL_STRING, DefaultSpec::Null)],
        TypeSpec::Bool,
        "Appends the lines of a history file to the history list."
    ),
    readline_contract!(
        "readline_write_history",
        [param!("filename", OPTIONAL_STRING, DefaultSpec::Null)],
        TypeSpec::Bool,
        "Writes the history list to a file."
    ),
    readline_contract!(
        "readline_completion_function",
        [param!("callback", TypeSpec::Mixed)],
        TypeSpec::Bool,
        "Registers the function that returns completion candidates."
    ),
    readline_contract!(
        "readline_callback_handler_install",
        [param!("prompt", TypeSpec::Str), param!("callback", TypeSpec::Mixed)],
        TypeSpec::Bool,
        "Starts reading a line character by character and calls a handler with each finished line."
    ),
    readline_contract!(
        "readline_callback_read_char",
        [],
        TypeSpec::Void,
        "Reads one character for the callback interface and calls the handler when a line is complete."
    ),
    readline_contract!(
        "readline_callback_handler_remove",
        [],
        TypeSpec::Bool,
        "Removes the line handler and restores the terminal."
    ),
    readline_contract!(
        "readline_redisplay",
        [],
        TypeSpec::Void,
        "Redraws the prompt and the line being edited."
    ),
    readline_contract!(
        "readline_on_new_line",
        [],
        TypeSpec::Void,
        "Tells the line editor that the cursor has moved to a new line."
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The catalog covers the whole GNU-build surface of `ext/readline`.
    #[test]
    fn covers_every_readline_function() {
        let names: Vec<&str> = CONTRACTS.iter().map(|contract| contract.name).collect();
        assert_eq!(names.len(), 13);
        for required in [
            "readline",
            "readline_add_history",
            "readline_callback_handler_install",
            "readline_callback_handler_remove",
            "readline_callback_read_char",
            "readline_clear_history",
            "readline_completion_function",
            "readline_info",
            "readline_list_history",
            "readline_on_new_line",
            "readline_read_history",
            "readline_redisplay",
            "readline_write_history",
        ] {
            assert!(names.contains(&required), "missing {required}");
        }
    }

    /// Every contract belongs to `ext/readline` and is prelude-provided.
    #[test]
    fn every_contract_is_prelude_provided() {
        for contract in CONTRACTS {
            assert_eq!(contract.module, PhpModule::Readline);
            assert_eq!(contract.kind, BuiltinKind::PreludeProvided);
        }
    }
}
