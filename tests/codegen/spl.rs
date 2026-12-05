//! Purpose:
//! Integration tests for SPL foundation codegen coverage.
//! Wires the SPL test submodules into the codegen test harness.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through Rust's test harness.
//!
//! Key details:
//! - Submodules cover AOT autoloading, builtin interfaces, SPL redirects, and SPL exceptions.

#[path = "spl/autoload.rs"]
mod autoload;
#[path = "spl/autoload_span_identity.rs"]
mod autoload_span_identity;
#[path = "spl/classes.rs"]
mod classes;
#[path = "spl/file_object_iteration_php86.rs"]
mod file_object_iteration_php86;
#[path = "spl/iterator_types_php86.rs"]
mod iterator_types_php86;
#[path = "spl/object_storage_php86.rs"]
mod object_storage_php86;
#[path = "spl/decorators.rs"]
mod decorators;
#[path = "spl/interfaces.rs"]
mod interfaces;
#[path = "spl/introspection.rs"]
mod introspection;
#[path = "spl/iterator_helpers.rs"]
mod iterator_helpers;
#[path = "spl/heaps.rs"]
mod heaps;
#[path = "spl/intrinsics.rs"]
mod intrinsics;
#[path = "spl/redirects.rs"]
mod redirects;
#[path = "spl/exceptions.rs"]
mod exceptions;
#[path = "spl/filesystem.rs"]
mod filesystem;
#[path = "spl/recursive.rs"]
mod recursive;
#[path = "spl/regex.rs"]
mod regex;
#[path = "spl/storage.rs"]
mod storage;
#[path = "spl/object_identity.rs"]
mod object_identity;

/// Large offset TypeError message ownership regressions.
mod offset_errors;
