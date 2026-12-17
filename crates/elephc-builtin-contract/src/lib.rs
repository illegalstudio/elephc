//! Purpose:
//! Dependency-neutral PHP builtin identities and surface contracts shared by
//! the elephc compiler and the Magician runtime interpreter.
//!
//! Called from:
//! - `elephc::builtins` when joining compiler-specific checker/EIR semantics.
//! - `elephc_magician::interpreter::builtins` when joining eval dispatch hooks.
//!
//! Key details:
//! - This crate must remain independent of compiler AST, EIR, codegen, EvalIR,
//!   target ABI, and runtime-cell implementations.
//! - Builtin identities are derived from canonical lowercase PHP names and are
//!   validated for uniqueness by catalog consumers.

mod aot_profile;
mod callback_parameters;
mod class_spec;
mod ctype_classes;
mod constant_spec;
mod constant_deprecation;
mod catalog_classes;
mod catalog_constants;
mod catalog_constants_locale;
mod catalog_constants_tokenizer;
mod catalog_constants_curl;
mod catalog_data;
mod catalog_locale;
mod catalog_filter;
mod catalog_ftp;
mod catalog_gmp;
mod catalog_intl;
mod catalog_data_additional;
mod catalog_mbstring;
mod catalog_password;
mod catalog_pcntl;
mod catalog_proc;
mod catalog_readline;
mod catalog_sodium;
mod catalog_tidy;
mod catalog_xml;
/// Resource subtype stamps, literal labels and PHP type names shared by AOT and eval.
pub const PGSQL_LEGACY_RESOURCE_TYPES: [(i64, &str, &str); 4] = [
    (11, "_resource_type_pg_link", "pgsql link"),
    (12, "_resource_type_pg_persistent", "pgsql link persistent"),
    (13, "_resource_type_pg_result", "pgsql result"),
    (14, "_resource_type_pg_lob", "pgsql large object"),
];
mod catalog_pgsql;
mod pgsql_signature;
pub use pgsql_signature::{pgsql_signature, PgsqlSignature};
pub use catalog_pgsql::{pgsql_function, pgsql_functions};
mod catalog_sysv;
mod catalog_zip;
#[cfg(feature = "curl")]
mod catalog_curl;
mod catalog_surfaces;
mod core_functions;
mod core_constants;
mod core_attributes;
mod eval_profile;
mod extensions;
mod id;
mod internal_final;
mod module;
mod object_operators;
mod path_arguments;
mod php_version;
mod registry;
mod requirements;
mod runtime_id;
/// Named character references and the keep rule for `htmlspecialchars(…, double_encode: false)`.
pub mod html_entities;
mod spec;
mod type_spec;
pub mod mbstring_abi;
pub mod output_abi;
pub mod pcre_errors;
pub mod phpinfo;
pub mod stream_wrapper_names;
pub mod string_literal;
pub mod reflection_format;
pub mod reflection_methods;
pub mod reflection_inheritance;
mod support;
mod symbol_registry;

pub use aot_profile::{
    aot_signature, aot_signature_profile, AotSignatureOverrideReason, AotSignatureProfile,
};
pub use eval_profile::{
    eval_signature, eval_signature_profile, EvalSignatureOverrideReason, EvalSignatureProfile,
};
pub use class_spec::{interface_is_php_visible, ClassContract, ClassKind, ClassRoute};
pub use extensions::{complete_surface_modules, module_php_functions, php_registration_rank};
pub use ctype_classes::{ctype_class_bits, ctype_class_of};
pub use constant_spec::{ConstType, ConstValue, ConstantContract, ConstantRoute};
pub use constant_deprecation::{
    class_constant_deprecation, global_constant_deprecation, is_deprecated_class_constant_name,
    ConstantDeprecation,
};
pub use id::BuiltinId;
pub use internal_final::{
    internal_class_forbids_dynamic_properties, is_internal_readonly_class, INTERNAL_FINAL_CLASSES, INTERNAL_READONLY_CLASSES,
};
pub use core_functions::CORE_FUNCTION_NAMES;
pub use core_constants::{core_environment_constant, EXECUTABLE_PATH_DEFAULT_KIND};
pub use core_attributes::{core_attribute_flags, CORE_ATTRIBUTE_CONSTANTS, CORE_ATTRIBUTE_IS_REPEATABLE, CORE_ATTRIBUTE_TARGET_ALL};
pub use module::PhpModule;
pub use object_operators::{
    ClassCasts, ClassOperators, ObjectArithmetic, ObjectArithmeticResult, ObjectBitwise,
    ObjectCast, ObjectDimension, ObjectOperandDispatch, ObjectOrdering, ObjectProperty, ObjectPropertyUpdate,
    ObjectShift, BCMATH_NUMBER_OPERATORS, FFI_CDATA_OPERATORS, FFI_OPERATORS, GMP_CASTS,
    GMP_OPERATORS, TIDY_CASTS, TIDY_OPERATORS,
};
pub use catalog_gmp::{FUNCTIONS as GMP_FUNCTIONS, GMP_VERSION};
pub use catalog_password::FUNCTIONS as PASSWORD_FUNCTIONS;
pub use catalog_proc::FUNCTIONS as PROC_FUNCTIONS;
pub use catalog_sodium::FUNCTIONS as SODIUM_FUNCTIONS;
pub use path_arguments::{path_nul_message, PathArgument, PathNulPolicy};
pub use php_version::PhpVersion;
pub use registry::{contracts, lookup, lookup_id};
pub use catalog_constants::{pgsql_constant_value, PGSQL_CONSTANTS};
pub use catalog_constants_tokenizer::token_const_id;
pub use symbol_registry::{
    canonical_constant_name, classes, constants, is_operator_class_name, lookup_class, lookup_constant,
};
pub use runtime_id::{runtime_builtin_id, RuntimeBuiltinId, RuntimeBuiltinStatus};
pub use spec::{
    Area, BuiltinContract, BuiltinDeprecation, BuiltinKind, BuiltinRequirement, BuiltinSignature, DefaultSpec,
    ParamSpec, PassingMode, TypeSpec,
};
pub use support::{
    aot_class_support, aot_constant_support, aot_support, backend_support, eval_class_support,
    eval_constant_support, eval_execution, eval_runtime_bridge_names, eval_support,
    BackendImplementation,
    BackendSupport, BuiltinBackend, EvalAdapterReason, EvalExecution, UnsupportedReason,
};

/// Terminal diagnostic shared by native and eval debug hook exception boundaries.
pub const NATIVE_DEBUG_INFO_FATAL: &str = "Fatal error: __debuginfo() must return an array\n";
