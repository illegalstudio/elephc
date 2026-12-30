//! Purpose:
//! Defines elephc IR (EIR), a CFG-based SSA-lite intermediate representation
//! used between AST-level optimization and assembly emission.
//!
//! Called from:
//! - Phase 03 AST-to-EIR lowering and Phase 04 EIR-to-ASM codegen.
//!
//! Key details:
//! - Block parameters replace SSA phi nodes; ownership is explicit; effects
//!   are immutable metadata assigned when instructions are built.

pub mod callable_reachability;
pub mod builtin_policy;
mod block;
mod runtime_fn;
mod builder;
pub mod effects;
mod function;
pub mod function_variants;
mod instr;
mod module;
pub mod native_mbstring;
mod pcntl_runtime;
pub mod parameter_roots;
mod print;
mod runtime_call;
mod throwable_traces;
mod types;
mod validator;
mod value;

#[cfg(test)]
mod tests;

pub use block::{BasicBlock, BlockId, SwitchCase, Terminator};
pub use runtime_fn::{
    set_runtime_fn_arity_hook, ResourceCleanupKind, RuntimeFnBackendMapping, RuntimeFnDescriptor,
    RuntimeFnId, RuntimeFnTargetSupport,
};
pub use builder::Builder;
pub use builder::local_load_types_share_storage;
pub use builder::local_load_coercion_owns_result;
pub use effects::Effects;
pub use function::{
    reference_arg_is_boxed, set_reference_arg_is_boxed_hook,
    Function, FunctionFlags, FunctionId, FunctionParam, LocalKind, LocalSlot,
    LocalSlotId, MAIN_FUNCTION_NAME,
};
pub use instr::{
    BuiltinId, CheckedNumericChainImmediate, CmpPredicate, CoreBuiltinOp, GcControlOp, Immediate,
    InstId, Instruction, IntBoundary, IterStartMetadata, MinMaxRule, MixedNumericOp, Op, PassOrigin, PhpTypePredicate,
    PropertyFetchMode, RuntimeId, RETURN_INT_RELEASE_ON_REFUSAL, scalar_param_guard_reads_receiver,
};
pub use module::{
    ClassTable, CloneOverrideApplicator, ClosureScopeVariant, DataId, DataPool, EnumTable, ExternDecl, ExternParamDecl,
    InterfaceTable, Module, PackedLayoutTable, TraitMethodInfo,
};
pub use pcntl_runtime::{PcntlRuntime, PcntlTargetSupport};
pub use print::{print_function, print_module};
pub use runtime_call::{
    ArrayKeySort, RuntimeArgumentLayout, RuntimeCallSignature, RuntimeCallTarget, UnaryStringRuntime,
};
pub use types::{IrHeapKind, IrType};
pub use validator::{validate_function, validate_module, ValidationError};
pub use validator::validate_function_call_count;

/// `Op::ConstClassName` data naming the called class's COMPILED name at run time.
///
/// `static` reads the PHP-visible name, which every instantiation of a PHPDoc template shares
/// (`ClassInfo::php_name`). `new static` resolves the name back to a class, so it reads this
/// identity spelling instead. The `\u{1}` byte keeps it apart from any declarable class name.
pub const LATE_STATIC_IDENTITY_CLASS: &str = "static\u{1}identity";
pub use function_variants::{
    collect_dispatch_groups, parse_variant_label, resolve_variant_callee,
    resolve_variant_callee_name, FunctionVariantLabel,
};
pub use value::{Ownership, Value, ValueDef, ValueId};
