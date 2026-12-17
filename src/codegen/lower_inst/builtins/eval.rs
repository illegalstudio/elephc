//! Purpose:
//! Lowers PHP `eval()` calls through internal EIR AOT functions or the optional
//! libelephc-magician bridge ABI. Materializes persistent eval scope state,
//! synchronizes visible locals, and reloads boxed Mixed cells after execution.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::lower_language_construct_call()`.
//!
//! Key details:
//! - Argument evaluation has already happened in PHP source order during EIR
//!   lowering; this module only materializes the bridge ABI call.
//! - The bridge is target-mangled like other C staticlib symbols.

use std::collections::BTreeSet;
use std::path::Path;

use crate::codegen::const_default_values;
use crate::codegen::eval_ref_arg_helpers::eval_signature_ref_params_supported;
use crate::codegen::platform::Arch;
use crate::codegen::runtime_callable_invoker::RuntimeCallableInvoker;
use crate::codegen::{
    abi, callable_descriptor, emit_box_current_value_as_mixed, CodegenIrError, Result,
};
use crate::ir::{Function, Immediate, Instruction, LocalKind, LocalSlotId, Module, Op, ValueId};
use crate::names::{function_symbol, ir_global_symbol, php_symbol_key};
use crate::parser::ast::{Expr, ExprKind, StaticReceiver, TypeExpr, Visibility};
use crate::types::{
    AttrArgEntry, AttrArgValue, AttrKey, ClassInfo, FunctionSig, InterfaceInfo, PhpType,
    PropertyHookContract,
};

use super::super::super::context::FunctionContext;
use super::super::{
    expect_data, expect_global_name, expect_operand, function_signature_from_eir, store_if_result,
};

const EVAL_STATUS_PARSE_ERROR: i64 = 1;
const EVAL_STATUS_RUNTIME_FATAL: i64 = 2;
const EVAL_STATUS_UNCAUGHT_THROWABLE: i64 = 3;
const EVAL_STATUS_UNSUPPORTED: i64 = 4;
const EVAL_STATUS_ESCAPING_PCNTL_CALLABLE: i64 = 6;
/// PHP's process exit status for a parse error, measured with `php -n` 8.5.6.
const EVAL_PARSE_ERROR_EXIT_STATUS: u32 = 255;
/// The status the bridge has always exited with for its two anonymous fatals.
///
/// Not PHP's 255: these are not PHP fatals but the interpreter reporting what it could not do,
/// and the wording that goes with them is written by `__elephc_eval_report_runtime_fatal` when
/// that reporter is linked at all.
const EVAL_RUNTIME_FATAL_EXIT_STATUS: u32 = 1;
/// The two anonymous fatals' wording, for programs that do not link the interpreter bridge.
///
/// A scope-only program runs its eval fragments natively and deliberately does NOT link
/// `libelephc-magician` (`runtime_features::link_requirements_for_runtime_features` asks for the
/// archive only when `eval_bridge` is set), so `__elephc_eval_report_runtime_fatal` does not
/// exist in its link. These are the exact strings that reporter falls back to when the
/// interpreter recorded no clause, which is always the case when there is no interpreter.
const EVAL_STATUS_USER_FATAL: i64 = 7;
const EVAL_STATUS_EXIT: i64 = 8;
const EVAL_UNSUPPORTED_MESSAGE: &str =
    "Fatal error: eval() fragment uses an unsupported construct\n";
/// The runtime-fatal wording, for programs that do not link the interpreter bridge.
const EVAL_RUNTIME_FATAL_MESSAGE: &str = "Fatal error: eval() runtime failed\n";
const EVAL_ESCAPING_PCNTL_CALLABLE_MESSAGE: &str =
    "Fatal error: PCNTL handler/closure cannot escape its eval context\n";
const EVAL_STACK_BYTES: usize = 96;
const EVAL_RESULT_VALUE_CELL_OFFSET: usize = 8;
const EVAL_RESULT_ERROR_OFFSET: usize = 16;
const EVAL_CONTEXT_HANDLE_OFFSET: usize = 24;
const EVAL_CONTEXT_HELPER_FRAME_SIZE: usize = 32;
const EVAL_CONTEXT_HELPER_LOCAL_OFFSET: usize = 16;
const EVAL_SCOPE_HANDLE_OFFSET: usize = 32;
const EVAL_TEMP_CELL_OFFSET: usize = 40;
const EVAL_CODE_PTR_OFFSET: usize = 48;
const EVAL_CODE_LEN_OFFSET: usize = 56;
const EVAL_GLOBAL_SCOPE_HANDLE_OFFSET: usize = 64;
const EVAL_CALLED_CLASS_PTR_OFFSET: usize = 72;
const EVAL_CALLED_CLASS_LEN_OFFSET: usize = 80;
/// Scratch slot that parks a bridge status across a second call that returns its own status.
///
/// It must be a slot no bridge operand can occupy. `EVAL_TEMP_CELL_OFFSET` is where a bridge
/// boxes its typed receiver, and that box is still owed a release AFTER the class scope is
/// popped, so parking the status there overwrites the only pointer to the boxed cell and turns
/// the pending `__rt_decref_mixed` into a decref of the status integer. The receiver's object
/// reference is then stranded and its destructor never runs.
const EVAL_STATUS_SAVE_OFFSET: usize = 88;
const EVAL_RELOAD_THROWABLE_OFFSET: usize = 88;
const EVAL_RELOAD_THROW_OWNER_OFFSET: usize = 96;
const EVAL_RELOAD_VALUE_OWNER_OFFSET: usize = 144;
const EVAL_SCOPE_ACCESS_MASK_OFFSET: usize = 192;
/// Whether catalog registration must resume before scope flush or before interpreter entry.
const EVAL_CATALOG_PHASE_OFFSET: usize = 200;
const EVAL_BRIDGE_STACK_BYTES: usize = 208;
const EVAL_SCOPE_FLAG_PRESENT: i64 = 1;
const EVAL_SCOPE_FLAG_OWNED: i64 = 1 << 4;
const EVAL_SCOPE_FLAG_NATIVE_SNAPSHOT: i64 = 1 << 5;
const EVAL_SCOPE_FLAG_NATIVE_DETACHED: i64 = 1 << 6;
const EVAL_CLASS_LOOKUP_GET_CLASS: i64 = 0;
const EVAL_CLASS_LOOKUP_GET_PARENT_CLASS: i64 = 1;
const EVAL_MEMBER_LOOKUP_METHOD_EXISTS: i64 = 0;
const EVAL_MEMBER_LOOKUP_PROPERTY_EXISTS: i64 = 1;
const EVAL_CLASS_RELATION_IMPLEMENTS: i64 = 0;
const EVAL_CLASS_RELATION_PARENTS: i64 = 1;
const EVAL_CLASS_RELATION_USES: i64 = 2;
const EVAL_CALLABLE_ARG_ARRAY_OFFSET: usize = EVAL_CODE_PTR_OFFSET;
const NATIVE_DEFAULT_NULL: i64 = const_default_values::CONST_DEFAULT_NULL;
/// Scalar-default ABI kind whose payload is a compiled `fn() -> Mixed*` helper address.
const NATIVE_DEFAULT_COMPILED: i64 = 5;
const NATIVE_GLOBAL_CONSTANT_NULL: i64 = 0;
const NATIVE_GLOBAL_CONSTANT_BOOL: i64 = 1;
const NATIVE_GLOBAL_CONSTANT_INT: i64 = 2;
const NATIVE_GLOBAL_CONSTANT_FLOAT: i64 = 3;
const NATIVE_GLOBAL_CONSTANT_STRING: i64 = 4;
const NATIVE_GLOBAL_CONSTANT_RESOURCE: i64 = 5;
const NATIVE_PROPERTY_REQUIRES_GET: i64 = 1;
const NATIVE_PROPERTY_REQUIRES_SET: i64 = 2;
/// The property's `get` contract is declared `&get` (returns by reference).
const NATIVE_PROPERTY_GET_BY_REF: i64 = 4;
const NATIVE_MEMBER_ATTRIBUTE_METHOD: u8 = 0;
const NATIVE_MEMBER_ATTRIBUTE_PROPERTY: u8 = 1;
const NATIVE_MEMBER_ATTRIBUTE_CLASS_CONSTANT: u8 = 2;
const NATIVE_MEMBER_ATTRIBUTE_CLASS: u8 = 3;
const NATIVE_MEMBER_ATTRIBUTE_FUNCTION: u8 = 4;
const NATIVE_ATTRIBUTE_ARGS_UNSUPPORTED: u8 = 0;
const NATIVE_ATTRIBUTE_ARGS_SUPPORTED: u8 = 1;
const NATIVE_ATTRIBUTE_ARG_NULL: u8 = 0;
const NATIVE_ATTRIBUTE_ARG_BOOL: u8 = 1;
const NATIVE_ATTRIBUTE_ARG_INT: u8 = 2;
const NATIVE_ATTRIBUTE_ARG_STRING: u8 = 3;
const NATIVE_ATTRIBUTE_ARG_NAMED: u8 = 4;
const NATIVE_ATTRIBUTE_ARG_FLOAT: u8 = 5;
const NATIVE_ATTRIBUTE_ARG_ARRAY: u8 = 6;
/// A global constant reference (`#[A(SOME_CONST)]`), folded by the interpreter when read.
const NATIVE_ATTRIBUTE_ARG_CONST: u8 = 7;
/// A class constant reference (`#[A(C::X)]`), folded by the interpreter when read.
const NATIVE_ATTRIBUTE_ARG_CLASS_CONST: u8 = 8;
const NATIVE_OBJECT_DEFAULT_ARG_SCALAR: u8 = 0;
const NATIVE_OBJECT_DEFAULT_ARG_STRING: u8 = 1;
const NATIVE_OBJECT_DEFAULT_ARG_OBJECT: u8 = 2;
const NATIVE_OBJECT_DEFAULT_ARG_NAMED: u8 = 3;
const NATIVE_OBJECT_DEFAULT_ARG_ARRAY: u8 = 4;
const NATIVE_ARRAY_DEFAULT_KEY_AUTO: u8 = 0;
const NATIVE_ARRAY_DEFAULT_KEY_INT: u8 = 1;
const NATIVE_ARRAY_DEFAULT_KEY_STRING: u8 = 2;
const MAX_NATIVE_DEFAULT_CONSTANT_DEPTH: usize = const_default_values::MAX_CONST_DEFAULT_DEPTH;

/// Local slot metadata needed for conservative eval scope synchronization.
#[derive(Clone)]
struct EvalSyncLocal {
    name: String,
    slot: LocalSlotId,
    ty: PhpType,
}

/// Program-global metadata synchronized with eval `global` aliases.
#[derive(Clone)]
struct EvalSyncGlobal {
    name: String,
    ty: PhpType,
}

/// Source location for one direct Mixed parameter passed into scope-read eval AOT.
enum EvalScopeReadParamSource {
    Local(EvalSyncLocal),
    Null,
}

/// Local-to-global alias metadata inherited by eval from the caller function scope.
#[derive(Clone)]
struct EvalGlobalAlias {
    name: String,
    global_name: String,
}

/// A module-local function that can be registered with the eval context.
struct EvalNativeFunctionRegistration {
    name: String,
    signature: FunctionSig,
    bridge_supported: bool,
    /// For a conditionally declared function registered under its public name: the module
    /// symbol of its "active variant" slot, which says whether php would see it declared yet.
    active_slot_symbol: Option<String>,
    is_internal: bool,
    /// The target is a compiled runtime builtin reached through its callable wrapper, not a
    /// function of this module.
    runtime_builtin: bool,
}

/// A module-local method signature that can be registered with the eval context.
struct EvalNativeMethodRegistration {
    class_name: String,
    method_name: String,
    is_static: bool,
    signature: FunctionSig,
    /// The return type exactly as written when it names PHP's late-bound `static`.
    ///
    /// `signature.return_type` holds `static` already resolved to one concrete class, which is a
    /// fabricated contract: an eval class overriding `negated(): static` was refused against
    /// `negated(): Int1` (brick/math's `BigNumber`).
    late_static_return: Option<TypeExpr>,
    bridge_supported: bool,
}

/// Returns true when a user function has a Magician registration that can bridge calls.
pub(crate) fn eval_native_function_bridge_supported(function: &Function) -> bool {
    function_has_eval_metadata(function) && function_signature_can_bridge_with_eval(function)
}

/// Returns true when an instance method has a Magician registration that can bridge calls.
pub(crate) fn eval_native_instance_method_bridge_supported(
    class_info: &ClassInfo,
    method_name: &str,
    signature: &FunctionSig,
) -> bool {
    class_method_visibility_bridge_supported(class_info, method_name)
        && method_signature_can_bridge_with_eval(signature)
}

/// Returns true when a static method has a Magician registration that can bridge calls.
pub(crate) fn eval_native_static_method_bridge_supported(
    class_info: &ClassInfo,
    method_name: &str,
    signature: &FunctionSig,
) -> bool {
    class_static_method_visibility_bridge_supported(class_info, method_name)
        && method_signature_can_bridge_with_eval(signature)
}

/// A module-local constructor signature that can be registered with the eval context.
struct EvalNativeConstructorRegistration {
    class_name: String,
    signature: FunctionSig,
    bridge_supported: bool,
}

/// Static metadata used while converting AOT defaults into eval bridge values.
struct EvalNativeDefaultContext<'a> {
    module: &'a Module,
    current_class: Option<&'a str>,
}

impl<'a> EvalNativeDefaultContext<'a> {
    /// Builds a default-materialization context for global function defaults.
    fn global(module: &'a Module) -> Self {
        Self {
            module,
            current_class: None,
        }
    }

    /// Builds a default-materialization context for class-like member defaults.
    fn for_class(module: &'a Module, class_name: &'a str) -> Self {
        Self {
            module,
            current_class: Some(class_name),
        }
    }
}

/// A module-local property type that can be registered with the eval context.
struct EvalNativePropertyTypeRegistration {
    class_name: String,
    property_name: String,
    type_spec: String,
}

/// A module-local interface property contract that can be registered with the eval context.
struct EvalNativeInterfacePropertyRegistration {
    interface_name: String,
    declaring_interface_name: String,
    property_name: String,
    type_spec: String,
    requires_get: bool,
    requires_set: bool,
    get_by_ref: bool,
}

/// A module-local abstract class property contract that can be registered with the eval context.
struct EvalNativeAbstractPropertyRegistration {
    class_name: String,
    declaring_class_name: String,
    property_name: String,
    type_spec: String,
    requires_get: bool,
    requires_set: bool,
    get_by_ref: bool,
}

/// A module-local property default that can be registered with the eval context.
struct EvalNativePropertyDefaultRegistration {
    class_name: String,
    property_name: String,
    default: EvalNativePropertyDefault,
}

/// Property default metadata separates stored values from deferred materialization failures.
enum EvalNativePropertyDefault {
    Value(EvalNativeCallableDefault),
    EnumCase(crate::codegen::const_default_values::EnumCaseDefault),
    DeferredError(String),
}

/// An array-valued class constant registered with the eval context.
///
/// The generated scalar constant helper (`eval_class_constant_helpers`) boxes scalars and enum
/// cases only; an array constant is handed over as a native default description instead, under
/// every class that can read it.
struct EvalNativeClassConstantDefaultRegistration {
    class_name: String,
    constant_name: String,
    declaring_class: String,
    visibility: Visibility,
    default: EvalNativeCallableDefault,
}

/// A module-local member attribute that can be registered with the eval context.
struct EvalNativeMemberAttributeRegistration {
    owner_kind: u8,
    class_name: String,
    member_name: String,
    attribute_name: String,
    attribute_args: Option<Vec<AttrArgEntry>>,
}

/// Native callable defaults registered with libelephc-magician are the SHARED resolved constant
/// values from `crate::codegen::const_default_values`. The descriptor invoker materializes the very
/// same tree, so there is one folder and one answer to what a representable default is.
use crate::codegen::const_default_values::{
    ConstDefaultArrayElement as EvalNativeCallableArrayDefaultElement,
    ConstDefaultArrayKey as EvalNativeCallableArrayDefaultKey,
    ConstDefaultObjectArg as EvalNativeCallableObjectDefaultArg,
    ConstDefaultValue as EvalNativeCallableDefault,
};


mod calls;
mod scope_access;
mod dynamic_calls;
mod outlined_owner_call;
mod native_object_construction;
mod extract;
mod introspection;
mod inventories;
mod symbol_queries;
mod argument_results;
mod associative_results;
mod context_registration;
mod context_initialization;
mod registration_collection;
mod member_collection;
mod signature_metadata;
pub(crate) use signature_metadata::eval_native_callable_param_type_specs;
mod default_expressions;
mod default_constants;
mod default_errors;
mod default_source;
mod user_constants;
mod function_registration;
mod runtime_bridge;
mod method_registration;
mod constructor_registration;
mod property_attribute_registration;
mod constructor_params;
mod function_params;
mod scope_context;
#[cfg(test)]
mod scope_native_snapshot_tests;
mod sync_inventory;
mod scope_io;
mod scope_reload;
mod native_scope;
use native_scope::*;
mod scope_reload_checks;
mod status;
mod interface_miss;

#[allow(unused_imports)]
use calls::*;
#[allow(unused_imports)]
use scope_access::*;
#[allow(unused_imports)]
use dynamic_calls::*;
#[allow(unused_imports)]
pub(in crate::codegen::lower_inst::builtins) use introspection::*;
pub(in crate::codegen::lower_inst) use introspection::lower_eval_highlight;
pub(super) use inventories::append_eval_inventory;
#[allow(unused_imports)]
use symbol_queries::*;
#[allow(unused_imports)]
use argument_results::*;
#[allow(unused_imports)]
use context_registration::*;
use context_initialization::*;
pub(in crate::codegen) use context_registration::emit_shared_eval_registration_helper;
pub(in crate::codegen) use status::emit_shared_eval_status_fail_cells_body;
pub(in crate::codegen) use scope_context::{emit_effective_scope_name, has_runtime_closure_scope};

/// Returns the hidden eval-context local of this function, when it has one.
///
/// A function only carries the slot when it can run eval itself; the boxed-callable ladder uses
/// it to hand an eval closure object to Magician instead of reporting it not callable.
pub(in crate::codegen::lower_inst) fn eval_context_local_slot(
    ctx: &FunctionContext<'_>,
) -> Option<crate::ir::LocalSlotId> {
    context_registration::eval_context_slot(ctx).ok()
}
#[allow(unused_imports)]
use registration_collection::*;
#[allow(unused_imports)]
use member_collection::*;
#[allow(unused_imports)]
use signature_metadata::*;
#[allow(unused_imports)]
use default_expressions::*;
#[allow(unused_imports)]
use default_constants::*;
use default_errors::*;
#[allow(unused_imports)]
use user_constants::*;
#[allow(unused_imports)]
use function_registration::*;
use runtime_bridge::*;
#[allow(unused_imports)]
use method_registration::*;
#[allow(unused_imports)]
use constructor_registration::*;
#[allow(unused_imports)]
use property_attribute_registration::*;
#[allow(unused_imports)]
use constructor_params::*;
#[allow(unused_imports)]
use function_params::*;
#[allow(unused_imports)]
use scope_context::*;
#[allow(unused_imports)]
use sync_inventory::*;
pub(in crate::codegen) use sync_inventory::eval_sync_global_types;
#[allow(unused_imports)]
use scope_io::*;
#[allow(unused_imports)]
use scope_reload::*;
#[allow(unused_imports)]
use status::*;
pub(in crate::codegen::lower_inst::builtins) use status::emit_eval_status_helper_body;

/// Installing the compiled OPcache configuration is a STARTUP concern, not an eval one, so
/// `crate::codegen::frame` reaches it directly from the prologue.
pub(crate) use context_registration::configure_eval_opcache;
pub(in crate::codegen::lower_inst::builtins) use context_registration::register_eval_inventory;
pub(super) use calls::{lower_dynamic_include, lower_eval};
pub(super) use extract::lower_extract;
pub(super) use dynamic_calls::{
    lower_eval_context_free_method_call,
    lower_eval_function_call, lower_eval_function_call_array, lower_eval_function_call_named,
    lower_eval_method_call, lower_eval_property_get,
    lower_eval_native_frame_static_method_call, lower_eval_native_frame_static_property_get,
    lower_eval_native_frame_static_property_set, lower_eval_object_new,
    lower_eval_object_new_dynamic_fallback,
    lower_eval_static_method_call,
};
pub(in crate::codegen::lower_inst) use outlined_owner_call::{
    inside_owner_call_helper, lower_owner_call_helper_body,
};
pub(in crate::codegen::lower_inst) use dynamic_calls::{
    lower_eval_owned_method_call, lower_eval_owned_method_call_with_result,
    lower_eval_owned_property_get, lower_eval_owner_mixed_dynamic_property_get,
    lower_eval_owner_mixed_property_get,
};
pub(in crate::codegen::lower_inst) use interface_miss::{
    emit_branch_if_eval_saved_object_is_a, emit_eval_interface_method_on_miss,
};
pub(super) use native_object_construction::{
    lower_eval_native_object_new, lower_eval_native_object_new_fallback,
};
pub(in crate::codegen::lower_inst) use constructorless::lower_pgsql_runtime_fetch;
mod constructorless;
pub(super) use constructorless::lower_eval_constructorless_fallback;
mod reflection_class;
pub(super) use reflection_class::lower_eval_reflection_class_build_call;
mod method_lookup;
pub(super) use method_lookup::lower_eval_abstract_method_guard;
pub(super) use introspection::{
    emit_context_free_object_class_name, emit_eval_dynamic_constant_null_context,
    emit_eval_object_is_a_dynamic_name_fallback, emit_eval_object_is_a_named_fallback,
    emit_eval_object_is_a_named_fallback_from_result, lower_eval_callable_call_array,
    lower_eval_class_relation, lower_eval_global_class_relation_to_result, lower_eval_is_callable,
    lower_eval_member_exists, lower_eval_object_class_name, lower_eval_object_is_a,
    lower_eval_object_is_a_dynamic,
    emit_discarded_object_string_context,
};
pub(in crate::codegen::lower_inst) use introspection::lower_callable_parameter_is_by_ref;
pub(super) use scope_access::{lower_eval_scope_get, lower_eval_scope_set};
pub(super) use symbol_queries::{
    has_eval_context, lower_eval_class_constant_fetch, lower_eval_class_exists,
    lower_eval_constant_exists, lower_eval_constant_fetch, lower_eval_constant_fetch_or_global,
    lower_eval_function_exists, lower_eval_static_property_get, lower_eval_static_property_set,
};
