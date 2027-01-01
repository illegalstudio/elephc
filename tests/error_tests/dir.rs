//! Purpose:
//! Verifies the signature diagnostics of `dir()` and the redeclaration of its `Directory` class.
//!
//! Called from:
//! - The frontend error integration suite (`cargo test --test integration dir::`).
//!
//! Key details:
//! - PHP declares `dir(string $directory, $context = null): Directory|false`. A `$context` whose
//!   static type can be neither a resource nor null is refused with PHP's `TypeError` wording;
//!   `$directory` binds at run time, where a `Stringable` object converts.
//! - `Directory` is a built-in class whenever a program can reach it, so a top-level declaration
//!   of that name is refused, case-insensitively, while a namespaced one is a different class.

use super::*;

/// A missing or surplus argument fails before backend lowering, whatever the case of the name.
#[test]
fn test_dir_arity_errors() {
    for call in ["dir()", "DIR(\".\", null, 1)", "\\Dir(\".\", null, null)"] {
        let error = check_source(&format!("<?php {call};")).expect_err("a wrong argument count must fail");
        assert!(error.contains("dir() takes 1 or 2 arguments"), "{call}: {error}");
    }
}

/// Refuses a `$context` that PHP throws `TypeError` for when its type is known statically, naming
/// the parameter a named argument fills, and accepts only the canonical PHP parameter names.
#[test]
fn test_dir_argument_errors() {
    for (call, given) in [
        ("dir(\".\", 1)", "int"),
        ("dir(\".\", \"x\")", "string"),
        ("dir(context: 1.5, directory: \".\")", "float"),
        ("dir(\".\", [])", "array"),
        ("dir(\".\", false)", "false"),
    ] {
        let error = check_source(&format!("<?php {call};")).expect_err("php throws TypeError");
        let message = format!("dir(): Argument #2 ($context) must be of type resource or null, {given} given");
        assert!(error.contains(&message), "{call}: {error}");
    }
    let error = check_source("<?php dir(path: \".\");").expect_err("an unknown name must fail");
    assert!(error.contains("$path"), "{error}");
    assert!(check_source(
        "<?php dir(\".\"); dir(\".\", null); dir(\".\", stream_context_create()); $c = null; dir(\".\", $c); \
         $a = [\".\"]; dir(...$a); dir(directory: \".\", context: null); dir([]); dir(new stdClass()); \
         new Directory(1, 2);"
    )
    .is_ok());
}

/// A top-level `Directory` class collides with the built-in one in any case; a namespaced
/// `Directory` does not.
#[test]
fn test_dir_directory_class_redeclaration() {
    for source in ["<?php class Directory {}", "<?php class directory { public $path; }"] {
        let error = check_source(source).expect_err("the built-in class cannot be redeclared");
        assert!(error.contains("Cannot redeclare built-in class: Directory"), "{source}: {error}");
    }
    assert!(check_source("<?php namespace App; class Directory {} new Directory();").is_ok());
}
