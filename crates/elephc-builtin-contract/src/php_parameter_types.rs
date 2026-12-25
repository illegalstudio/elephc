//! Purpose:
//! Holds the PHP parameter declarations that `BuiltinContract::params` leaves open, declares
//! more narrowly, or does not list, for consumers that check arguments the way PHP does.
//!
//! Called from:
//! - Magician's builtin argument checks (`interpreter::builtins::registry::argument_types`).
//!
//! Key details:
//! - Compiled code checks these parameters its own way, so `params` keeps its own types.
//! - A union lists its members in the order PHP prints them.

use crate::TypeSpec;

const INT_OR_FLOAT: TypeSpec = TypeSpec::Union(&[TypeSpec::Int, TypeSpec::Float]);
const ARRAY_OR_STRING: TypeSpec = TypeSpec::Union(&[TypeSpec::Array, TypeSpec::Str]);
const STRING_OR_INT: TypeSpec = TypeSpec::Union(&[TypeSpec::Str, TypeSpec::Int]);
const STRING_INT_OR_NULL: TypeSpec =
    TypeSpec::Union(&[TypeSpec::Str, TypeSpec::Int, TypeSpec::Null]);
const NULLABLE_INT: TypeSpec = TypeSpec::Nullable(&TypeSpec::Int);
const NULLABLE_STRING: TypeSpec = TypeSpec::Nullable(&TypeSpec::Str);
const NULLABLE_ARRAY: TypeSpec = TypeSpec::Nullable(&TypeSpec::Array);
const NULLABLE_CALLABLE: TypeSpec = TypeSpec::Nullable(&TypeSpec::Callable);
const TRAVERSABLE_OR_ARRAY: TypeSpec =
    TypeSpec::Union(&[TypeSpec::Class("Traversable"), TypeSpec::Array]);
/// An array, or an object read as one: PHP names only the array when it refuses a value.
const ARRAY_LIKE: TypeSpec = TypeSpec::Class("array");
/// A stream or other resource, which has no declarable PHP type.
const RESOURCE: TypeSpec = TypeSpec::Class("resource");
const STRING_INT_OR_FLOAT: TypeSpec =
    TypeSpec::Union(&[TypeSpec::Str, TypeSpec::Int, TypeSpec::Float]);
const COUNTABLE_OR_ARRAY: TypeSpec =
    TypeSpec::Union(&[TypeSpec::Class("Countable"), TypeSpec::Array]);

/// The operand of most GMP functions.
const GMP_OPERAND: TypeSpec =
    TypeSpec::Union(&[TypeSpec::Class("GMP"), TypeSpec::Str, TypeSpec::Int]);

/// Names the class of a GMP parameter, which the shared contract declares as any object.
pub fn gmp_parameter_type(ty: TypeSpec) -> TypeSpec {
    match ty {
        TypeSpec::Object => TypeSpec::Class("GMP"),
        TypeSpec::Union(members) if members.contains(&TypeSpec::Object) => GMP_OPERAND,
        ty => ty,
    }
}

/// PHP's own type for parameters the shared contract leaves open or declares differently, as
/// `(builtin, one-based position)` lists. A union lists its members in the order PHP prints them.
const PHP_TYPES: &[(TypeSpec, &[(&str, usize)])] = &[
    (TypeSpec::Array, &[
        ("array_chunk", 1), ("array_column", 1), ("array_combine", 1), ("array_combine", 2),
        ("array_count_values", 1), ("array_diff", 1), ("array_diff_key", 1), ("array_fill_keys", 1),
        ("array_filter", 1), ("array_flip", 1), ("array_intersect", 1), ("array_intersect_key", 1),
        ("array_key_exists", 2), ("array_keys", 1), ("array_map", 2), ("array_pad", 1),
        ("array_pop", 1), ("array_product", 1), ("array_push", 1), ("array_reduce", 1),
        ("array_reverse", 1), ("array_search", 2), ("array_shift", 1), ("array_slice", 1),
        ("array_splice", 1), ("array_sum", 1), ("array_unique", 1), ("array_unshift", 1),
        ("array_values", 1), ("arsort", 1), ("asort", 1),
        ("call_user_func_array", 2), ("forward_static_call_array", 2),
        ("fputcsv", 2), ("iconv_mime_encode", 3), ("in_array", 2), ("key_exists", 2),
        ("krsort", 1), ("ksort", 1), ("natcasesort", 1), ("natsort", 1),
        ("pcntl_exec", 2), ("pcntl_exec", 3), ("pcntl_sigprocmask", 2), ("pcntl_sigtimedwait", 1),
        ("pcntl_sigwaitinfo", 1), ("rsort", 1),
        ("shuffle", 1), ("sort", 1), ("stream_context_set_default", 1),
        ("stream_context_set_params", 2), ("uasort", 1), ("uksort", 1), ("unserialize", 2),
        ("usort", 1), ("vfprintf", 3), ("vprintf", 2), ("vsprintf", 2),
    ]),
    (ARRAY_LIKE, &[
        ("array_walk", 1), ("current", 1), ("end", 1), ("key", 1), ("next", 1), ("pos", 1),
        ("prev", 1), ("reset", 1),
    ]),
    (RESOURCE, &[
        ("closedir", 1), ("fclose", 1), ("fdatasync", 1), ("feof", 1), ("fflush", 1), ("fgetc", 1),
        ("fgetcsv", 1), ("fgets", 1), ("flock", 1), ("fpassthru", 1), ("fprintf", 1),
        ("fputcsv", 1), ("fputs", 1), ("fread", 1), ("fscanf", 1), ("fseek", 1), ("fstat", 1),
        ("fsync", 1), ("ftell", 1), ("ftruncate", 1), ("fwrite", 1), ("get_resource_id", 1),
        ("get_resource_type", 1), ("pclose", 1), ("readdir", 1), ("rewind", 1), ("rewinddir", 1),
        ("set_file_buffer", 1), ("socket_get_status", 1), ("socket_set_blocking", 1),
        ("socket_set_timeout", 1), ("stream_bucket_new", 1), ("stream_context_get_options", 1),
        ("stream_context_get_params", 1), ("stream_context_set_option", 1),
        ("stream_context_set_params", 1), ("stream_copy_to_stream", 1),
        ("stream_copy_to_stream", 2), ("stream_filter_append", 1), ("stream_filter_prepend", 1),
        ("stream_filter_remove", 1), ("stream_get_contents", 1), ("stream_get_line", 1),
        ("stream_get_meta_data", 1), ("stream_isatty", 1),
        ("stream_set_blocking", 1), ("stream_set_chunk_size", 1), ("stream_set_read_buffer", 1),
        ("stream_set_timeout", 1), ("stream_set_write_buffer", 1), ("stream_socket_accept", 1),
        ("stream_socket_enable_crypto", 1), ("stream_socket_get_name", 1),
        ("stream_socket_recvfrom", 1), ("stream_socket_sendto", 1), ("stream_socket_shutdown", 1),
        ("stream_supports_lock", 1), ("vfprintf", 1),
    ]),
    (NULLABLE_INT, &[
        ("array_slice", 3), ("array_splice", 3), ("error_reporting", 1), ("fgets", 2),
        ("file_get_contents", 5), ("fputs", 3), ("fwrite", 3), ("gmmktime", 2), ("gmmktime", 3),
        ("gmmktime", 4), ("gmmktime", 5), ("gmmktime", 6), ("localtime", 1), ("mktime", 2),
        ("mktime", 3), ("mktime", 4), ("mktime", 5), ("mktime", 6), ("pcntl_getpriority", 1),
        ("pcntl_setpriority", 2), ("stream_socket_enable_crypto", 3),
    ]),
    (TypeSpec::Int, &[
        ("array_chunk", 2), ("array_fill", 1), ("array_fill", 2), ("array_pad", 2),
        ("array_slice", 2), ("array_unique", 2), ("arsort", 2), ("asort", 2), ("glob", 2),
        ("gmmktime", 1), ("gzcompress", 3), ("gzdeflate", 3), ("mktime", 1), ("preg_replace", 4),
        ("rsort", 2), ("scandir", 2), ("sort", 2), ("stream_socket_client", 5), ("stream_socket_server", 4),
    ]),
    (ARRAY_OR_STRING, &[
        ("implode", 1), ("join", 1), ("preg_replace", 1), ("preg_replace", 2), ("preg_replace", 3),
        ("preg_replace_callback", 1), ("preg_replace_callback", 3), ("str_ireplace", 1),
        ("str_ireplace", 2), ("str_ireplace", 3), ("str_replace", 1), ("str_replace", 2),
        ("str_replace", 3), ("substr_replace", 1), ("substr_replace", 2),
    ]),
    (TypeSpec::Mixed, &[
        ("array_key_exists", 1), ("file_put_contents", 2), ("fsockopen", 5), ("is_a", 1),
        ("pfsockopen", 5), ("pg_copy_from", 3), ("pow", 1), ("pow", 2),
        ("stream_context_set_option", 2),
    ]),
    (TypeSpec::Bool, &[
        ("array_keys", 3), ("define", 3), ("htmlentities", 4), ("htmlspecialchars", 4),
        ("is_callable", 2), ("nl2br", 2), ("readfile", 2),
    ]),
    (TypeSpec::Object, &[
        ("get_class", 1), ("get_mangled_object_vars", 1), ("get_object_vars", 1),
        ("spl_object_hash", 1), ("spl_object_id", 1), ("stream_bucket_append", 2),
        ("stream_bucket_prepend", 2),
    ]),
    (TypeSpec::Callable, &[
        ("array_reduce", 2), ("array_walk", 2), ("iterator_apply", 2),
        ("spl_autoload_unregister", 1), ("uasort", 2), ("uksort", 2), ("usort", 2),
    ]),
    (INT_OR_FLOAT, &[
        ("abs", 1), ("ceil", 1), ("floor", 1), ("number_format", 1), ("range", 3), ("round", 1),
    ]),
    (NULLABLE_STRING, &[
        ("htmlentities", 3), ("htmlspecialchars", 3), ("number_format", 3), ("number_format", 4),
        ("spl_autoload", 2), ("spl_autoload_extensions", 1),
    ]),
    (NULLABLE_ARRAY, &[
        ("implode", 2), ("iterator_apply", 3), ("join", 2), ("stream_context_create", 1),
        ("stream_context_create", 2), ("stream_context_get_default", 1),
    ]),
    (NULLABLE_CALLABLE, &[
        ("array_filter", 2), ("array_map", 1), ("set_error_handler", 1),
        ("set_exception_handler", 1), ("spl_autoload_register", 1),
    ]),
    (STRING_OR_INT, &[
        ("chgrp", 2), ("chown", 2), ("lchgrp", 2), ("lchown", 2),
    ]),
    (TypeSpec::Str, &[
        ("get_class_vars", 1), ("spl_autoload", 1), ("spl_autoload_call", 1),
    ]),
    (STRING_INT_OR_NULL, &[
        ("array_column", 2), ("array_column", 3),
    ]),
    (COUNTABLE_OR_ARRAY, &[
        ("count", 1), ("sizeof", 1),
    ]),
    (TRAVERSABLE_OR_ARRAY, &[
        ("iterator_count", 1), ("iterator_to_array", 1),
    ]),
    (STRING_INT_OR_FLOAT, &[
        ("range", 1), ("range", 2),
    ]),
    (TypeSpec::Class("Traversable"), &[
        ("iterator_apply", 1),
    ]),
    (TypeSpec::Nullable(&TypeSpec::Bool), &[
        ("pcntl_async_signals", 1),
    ]),
    (TypeSpec::Nullable(&TypeSpec::Float), &[
        ("stream_socket_accept", 2),
    ]),
    (TypeSpec::Union(&[TypeSpec::Array, TypeSpec::Int]), &[
        ("substr_replace", 3),
    ]),
    (TypeSpec::Union(&[TypeSpec::Array, TypeSpec::Int, TypeSpec::Null]), &[
        ("substr_replace", 4),
    ]),
    (TypeSpec::Union(&[TypeSpec::Str, TypeSpec::Array]), &[
        ("strtr", 2),
    ]),
];

/// Builtins whose arguments after the given count must all be arrays.
const ARRAY_TAILS: &[(&str, usize)] = &[
    ("array_diff", 0),
    ("array_diff_assoc", 0),
    ("array_diff_key", 0),
    ("array_intersect", 0),
    ("array_intersect_assoc", 0),
    ("array_intersect_key", 0),
    ("array_map", 2),
    ("array_merge", 0),
    ("array_merge_recursive", 0),
    ("array_replace", 0),
    ("array_replace_recursive", 0),
];

/// Names of the trailing parameters eval accepts beyond the shared contract's list.
const UNDECLARED_PARAMETERS: &[(&str, usize, &str)] = &[
    ("array_column", 3, "index_key"),
    ("array_keys", 3, "strict"),
    ("array_unique", 2, "flags"),
    ("arsort", 2, "flags"),
    ("asort", 2, "flags"),
    ("define", 3, "case_insensitive"),
    ("fgets", 2, "length"),
    ("fputs", 3, "length"),
    ("fwrite", 3, "length"),
    ("glob", 2, "flags"),
    ("gzcompress", 3, "encoding"),
    ("gzdeflate", 3, "encoding"),
    ("htmlentities", 4, "double_encode"),
    ("htmlspecialchars", 4, "double_encode"),
    ("is_callable", 2, "syntax_only"),
    ("nl2br", 2, "use_xhtml"),
    ("preg_replace", 4, "limit"),
    ("readfile", 2, "use_include_path"),
    ("rsort", 2, "flags"),
    ("scandir", 2, "sorting_order"),
    ("sort", 2, "flags"),
    ("stream_socket_client", 5, "flags"),
    ("stream_socket_server", 4, "flags"),
];

/// Returns the PHP type of each listed parameter of `builtin`, by one-based position.
pub fn php_parameter_types(builtin: &str) -> impl Iterator<Item = (usize, TypeSpec)> + '_ {
    PHP_TYPES
        .iter()
        .flat_map(|(ty, parameters)| parameters.iter().map(move |parameter| (*ty, parameter)))
        .filter(move |(_, (name, _))| *name == builtin)
        .map(|(ty, (_, number))| (*number, ty))
}

/// Returns the number of leading arguments after which every argument of `builtin` is an array.
pub fn php_array_tail(builtin: &str) -> Option<usize> {
    ARRAY_TAILS.iter().find(|(name, _)| *name == builtin).map(|(_, first)| *first)
}

/// Returns PHP's name for a trailing parameter of `builtin` that `params` does not list.
pub fn php_trailing_parameter_name(builtin: &str, number: usize) -> Option<&'static str> {
    UNDECLARED_PARAMETERS
        .iter()
        .find(|(name, at, _)| *name == builtin && *at == number)
        .map(|(_, _, parameter)| *parameter)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every listed parameter belongs to a known contract, once, and has a name to print.
    #[test]
    fn listed_parameters_are_known_and_unique() {
        let listed = PHP_TYPES.iter().flat_map(|(_, parameters)| parameters.iter()).collect::<Vec<_>>();
        for (position, (name, number)) in listed.iter().enumerate() {
            let contract = crate::lookup(name).unwrap_or_else(|| panic!("{name}"));
            assert!(!listed[..position].contains(&&(*name, *number)), "{name} #{number} is listed twice");
            assert!(
                contract.params.len() >= *number || php_trailing_parameter_name(name, *number).is_some(),
                "{name} #{number} has no parameter name"
            );
        }
        for (name, _) in ARRAY_TAILS {
            assert!(crate::lookup(name).is_some(), "{name}");
        }
    }
}
