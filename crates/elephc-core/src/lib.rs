//! Leaf foundations shared across the elephc compiler crates: error/diagnostic
//! types and terminal reporting, source spans (re-exported from chopper), terminal
//! styling, the fast hash, the PHP version, and the timezone table.
//!
//! Extracted from the root `elephc` crate as step 1 of the layered split
//! (docs/internals/crate-splitting.md). The root crate re-exports these modules,
//! so `crate::errors::…` and friends keep working there unchanged.

extern crate self as elephc_core;
pub mod fn_decl;
pub mod check_result;
pub mod return_alias;
pub mod schema;
pub mod signatures;
pub mod method_order;
pub mod builtin_classes;
pub mod array_keys;
pub mod array_storage;
pub mod ffi;
pub mod defined;
pub mod dynamic_params;
pub mod object_operators;
pub mod param_binding;
pub mod warnings;
pub mod call_args;
pub mod asm_escape;
pub mod bridge_sources;
pub mod conditional;
pub mod date_time_zone;
pub mod debug_info;
pub mod docblock;
pub mod global_decls;
pub mod goto_lowering;
pub mod emit;
pub mod errors;
pub mod fast_hash;
pub mod native_deps;
pub mod ast_probe;
pub mod numeric_string;
pub mod php_version;
pub mod terminal_style;
pub mod timings;
pub mod probe_key;
pub mod progress;
pub mod project_ini;
pub mod value_model;
pub mod ffi_types;
pub mod null_repr;
pub mod builtin_semantics;
pub mod opcache;
pub mod platform;
pub mod data_section;
pub mod mbstring_startup;
pub mod linux_transform;
pub mod magic_constants;
pub mod runtime_features;
pub mod sapi;
pub mod scope_names;
pub mod source_map;
pub mod strict_php;
pub mod superglobals;
pub mod exports;
pub mod compile_context;
pub mod compilation_context;
pub mod hooks;
pub mod iconv_constants;
pub mod pcntl_constants;
pub mod predefined_constants;
pub mod autoloaded_functions;
pub mod include_once;
pub mod prelude_inventory;
pub mod intrinsics;
pub mod diagnostic_names;
pub mod return_boundary;
pub mod object_boundary;
pub mod reflection_properties;
pub mod termination;
pub mod phpcredits_text;
pub mod func_args;
pub mod ini_overrides;
pub mod abi_consts;
pub mod ir_ops;
pub mod builtin_names;
pub mod class_schema;

pub use elephc_chopper::syntax::span;
