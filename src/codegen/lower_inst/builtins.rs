//! Purpose:
//! Owns target-aware builtin emitters plus the small set of PHP language constructs
//! represented by EIR `LanguageConstructCall` instructions.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Runtime conversions reuse existing target-aware helpers instead of duplicating parsing logic.
//! - Selected Mixed predicates inspect the boxed runtime tag through shared predicate lowering.

use std::collections::BTreeSet;

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen_support::data_section::DataWord;
use crate::ir::{Immediate, Instruction, Op, PhpTypePredicate, ValueDef, ValueId};
use crate::names::{define_seen_symbol, ir_global_symbol, php_symbol_key};
use crate::parser::ast::Visibility;
use crate::types::checker::builtins::{
    is_php_visible_builtin_function_for_profile, is_php_visible_builtin_function_for_target,
    supported_builtin_function_names_for_target,
};
use crate::types::{ClassInfo, PhpType};

use super::super::context::FunctionContext;
use super::{
    class_implements_interface, exceptions, expect_data, expect_operand,
    instruction_strict_php_profile, load_value_to_first_int_arg,
    lower_instance_runtime_intrinsic, lower_narrowed_interface_method_call_or_type_error,
    lower_runtime_object_method_call, object_name_satisfies_interface, predicates,
    runtime_backed_instance_intrinsic, store_if_result,
};
use crate::codegen::{CodegenIrError, Result};

pub(crate) mod attributes;
pub(crate) mod arrays;
pub(crate) mod bcmath;
pub(crate) mod buffers;
pub(crate) mod class_relations;
pub(crate) mod get_class_methods;
pub(crate) mod clone_with;
pub(crate) mod ctype;
pub(crate) mod curl;
pub(crate) mod internal_warning;
pub(crate) mod debug;
pub(crate) mod eval;
/// Installing the compiled OPcache configuration is a STARTUP concern rather than an eval
/// one, so `crate::codegen::frame` reaches it from the prologue. Re-exported here because
/// `frame` sits a level above this module's parent, which `pub(super)` does not reach.
pub(crate) use eval::configure_eval_opcache;
mod eval_facade;
mod filter;
pub(crate) mod iconv;
pub(crate) mod io;
mod isset;
mod count_empty;
mod function_queries;
mod member_exists;
mod member_queries;
mod scalar_metadata;
mod shared;
pub(in crate::codegen::lower_inst) mod type_predicates;
pub(crate) mod is_numeric;
pub(crate) mod json;
pub(crate) mod math;
pub(crate) mod memory;
pub(crate) mod object_props;
pub(crate) mod opcache_runtime;
pub(crate) mod reflection_class_build;
pub(crate) mod openssl;
pub(crate) mod by_ref_outputs;
pub(crate) mod output_buffering;
pub(crate) mod pcntl;
pub(crate) mod pcntl_exec;
pub(crate) mod pcntl_signal_values;
pub(crate) mod pcntl_signals;
pub(crate) mod pcntl_handlers;
pub(crate) mod pointers;
pub(crate) mod posix;
pub(crate) mod regex;
pub(crate) mod regex_compiled;
pub(crate) mod regex_errors;
pub(crate) mod setlocale;
mod regex_match_window;
pub(crate) mod round_mode;
pub(crate) mod serialize;
pub(crate) mod spl;
pub(crate) mod system;
pub(crate) mod strings;
pub(crate) mod tokenizer;
pub(crate) mod types;
pub(crate) mod unpack;

pub(crate) use count_empty::*;
pub(in crate::codegen::lower_inst) use eval_facade::*;
// The eval inventory helper lives at the `codegen` level, so the facade entry
// point that reaches the eval registration body has to be visible there too.
pub(in crate::codegen) use eval_facade::register_eval_inventory;
pub(in crate::codegen) use eval_facade::emit_eval_status_helper_body;
pub(crate) use function_queries::*;
pub(crate) use member_queries::*;
pub(crate) use scalar_metadata::*;
pub(in crate::codegen::lower_inst) use shared::*;
pub(crate) use type_predicates::*;

const DEFINE_ALREADY_DEFINED_WARNING: &str =
    "Warning: define(): Constant already defined\n";

/// Lowers one compiler-resident PHP language construct by its canonical name.
pub(super) fn lower_language_construct_call(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = ctx.function_name_data(expect_data(inst)?)?;
    let key = php_symbol_key(name.trim_start_matches('\\'));
    match key.as_str() {
        "eval" => eval::lower_eval(ctx, inst),
        "empty" => lower_empty(ctx, inst),
        "unset" => types::lower_unset_builtin(ctx, inst),
        "isset" => isset::lower_isset(ctx, inst),
        "exit" | "die" => system::lower_exit(ctx, inst),
        "filter_var$default" => filter::lower_filter_var_default(ctx, inst, false),
        "filter_var$default_nof" => filter::lower_filter_var_default(ctx, inst, true),
        "filter_var$int" => filter::lower_filter_var_int(ctx, inst, false),
        "filter_var$int_nof" => filter::lower_filter_var_int(ctx, inst, true),
        "filter_var$int_range" => filter::lower_filter_var_int_range(ctx, inst, false),
        "filter_var$int_range_nof" => filter::lower_filter_var_int_range(ctx, inst, true),
        "filter_var$float" => filter::lower_filter_var_float(ctx, inst, false),
        "filter_var$float_nof" => filter::lower_filter_var_float(ctx, inst, true),
        "filter_var$bool" => filter::lower_filter_var_bool(ctx, inst, false),
        "filter_var$bool_nof" => filter::lower_filter_var_bool(ctx, inst, true),
        "filter_var$ip" => filter::lower_filter_var_ip(ctx, inst, false),
        "filter_var$ip_nof" => filter::lower_filter_var_ip(ctx, inst, true),
        "filter_var$ip4" => filter::lower_filter_var_ip4(ctx, inst, false),
        "filter_var$ip4_nof" => filter::lower_filter_var_ip4(ctx, inst, true),
        "filter_var$ip6" => filter::lower_filter_var_ip6(ctx, inst, false),
        "filter_var$ip6_nof" => filter::lower_filter_var_ip6(ctx, inst, true),
        _ => Err(CodegenIrError::unsupported(format!("language construct {}", name))),
    }
}

/// Lowers an EIR native indexed-array `isset($array[$offset])` probe.
pub(super) fn lower_array_isset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    isset::lower_array_isset(ctx, inst)
}

/// Lowers an EIR native associative-array `isset($hash[$key])` probe.
pub(super) fn lower_hash_isset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    isset::lower_hash_isset(ctx, inst)
}
