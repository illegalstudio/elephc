//! Purpose:
//! Owns target-aware builtin emitters plus the small set of PHP language constructs
//! represented by EIR `LanguageConstructCall` instructions.
//!
//! Called from:
//! - `crate::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Runtime conversions reuse existing target-aware helpers instead of duplicating parsing logic.
//! - Selected Mixed predicates inspect the boxed runtime tag through shared predicate lowering.

use std::collections::BTreeSet;

use crate::abi;
use crate::platform::Arch;
use elephc_core::data_section::DataWord;
use elephc_ir::{Immediate, Instruction, Op, PhpTypePredicate, ValueDef, ValueId};
use elephc_chopper::syntax::names::{define_seen_symbol, ir_global_symbol, php_symbol_key};
use elephc_chopper::syntax::parser::ast::Visibility;
use elephc_types::checker::builtins::{
    is_php_visible_builtin_function_for_profile, is_php_visible_builtin_function_for_target,
    supported_builtin_function_names_for_target,
};
use elephc_types::{ClassInfo, PhpType};

use super::super::context::FunctionContext;
use super::{
    class_implements_interface, exceptions, expect_data, expect_operand,
    instruction_strict_php_profile, load_value_to_first_int_arg,
    lower_instance_runtime_intrinsic, lower_runtime_object_method_call,
    object_name_satisfies_interface, predicates, runtime_backed_instance_intrinsic,
    store_if_result,
};
use crate::{CodegenIrError, Result};

pub mod attributes;
pub mod arrays;
pub mod bcmath;
pub mod buffers;
pub mod class_relations;
pub mod clone_with;
pub mod ctype;
pub mod curl;
pub mod debug;
pub mod getopt;
pub mod eval;
/// Installing the compiled OPcache configuration is a STARTUP concern rather than an eval
/// one, so `crate::frame` reaches it from the prologue. Re-exported here because
/// `frame` sits a level above this module's parent, which `pub(super)` does not reach.
pub use eval::configure_eval_opcache;
pub mod eval_facade;
pub mod iconv;
pub mod io;
pub mod isset;
pub mod count_empty;
pub mod function_queries;
pub mod member_queries;
pub mod scalar_metadata;
pub mod shared;
pub mod type_predicates;
pub mod is_numeric;
pub mod json;
pub mod math;
pub mod memory;
pub mod object_props;
pub mod opcache_runtime;
pub mod reflection_class_build;
pub mod openssl;
pub mod output_buffering;
pub mod pcntl;
pub mod pcntl_exec;
pub mod pcntl_signal_values;
pub mod pcntl_signals;
pub mod pcntl_handlers;
pub mod pointers;
pub mod posix;
pub mod regex;
pub mod regex_compiled;
pub mod regex_errors;
pub mod setlocale;
pub mod regex_match_window;
pub mod round_mode;
pub mod serialize;
pub mod spl;
pub mod system;
pub mod ini_config;
pub mod parse_ini;
pub mod highlight;
pub mod time_limit;
pub mod assert;
pub mod strings;
pub mod tokenizer;
pub mod types;

pub use count_empty::*;
pub use eval_facade::*;
// The eval inventory helper lives at the `codegen` level, so the facade entry
// point that reaches the eval registration body has to be visible there too.
pub use eval_facade::register_eval_inventory;
pub use eval_facade::emit_eval_status_helper_body;
pub use function_queries::*;
pub use member_queries::*;
pub use scalar_metadata::*;
pub use shared::*;
pub use type_predicates::*;

const DEFINE_ALREADY_DEFINED_WARNING: &str =
    "Warning: define(): Constant already defined\n";

/// Lowers one compiler-resident PHP language construct by its canonical name.
pub fn lower_language_construct_call(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = ctx.function_name_data(expect_data(inst)?)?;
    let key = php_symbol_key(name.trim_start_matches('\\'));
    match key.as_str() {
        "eval" => eval::lower_eval(ctx, inst),
        "empty" => lower_empty(ctx, inst),
        "unset" => types::lower_unset_builtin(ctx, inst),
        "isset" => isset::lower_isset(ctx, inst),
        "exit" | "die" => system::lower_exit(ctx, inst),
        _ => Err(CodegenIrError::unsupported(format!("language construct {}", name))),
    }
}

/// Lowers an EIR native indexed-array `isset($array[$offset])` probe.
pub fn lower_array_isset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    isset::lower_array_isset(ctx, inst)
}

/// Lowers an EIR native associative-array `isset($hash[$key])` probe.
pub fn lower_hash_isset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    isset::lower_hash_isset(ctx, inst)
}
