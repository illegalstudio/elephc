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

/// Sentinel for a stream-filter parameter the caller did not specify.
///
/// `stream_filter_append()`/`stream_filter_prepend()` lower a static `$params` array
/// into four trailing i64 operands (`level`, `blocks`, `work`, `write_seek_mode`).
/// The first three use this value when their key is absent; no real parameter value
/// can reach it.
pub const STREAM_FILTER_PARAM_UNSET: i64 = i64::MIN;

mod block;
mod runtime_fn;
mod builder;
mod effects;
mod function;
pub(crate) mod function_variants;
mod instr;
mod module;
pub(crate) mod native_mbstring;
mod pcntl_runtime;
pub(crate) mod parameter_roots;
mod print;
mod runtime_call;
mod types;
mod validator;
mod value;

#[cfg(test)]
mod tests;

pub use block::{BasicBlock, BlockId, SwitchCase, Terminator};
pub use runtime_fn::{
    ResourceCleanupKind, RuntimeFnBackendMapping, RuntimeFnDescriptor, RuntimeFnId,
    RuntimeFnTargetSupport,
};
pub use builder::Builder;
pub(crate) use builder::local_load_types_share_storage;
pub(crate) use builder::local_load_coercion_owns_result;
pub use effects::Effects;
pub use function::{
    Function, FunctionFlags, FunctionId, FunctionParam, LocalKind, LocalSlot,
    LocalSlotId, MAIN_FUNCTION_NAME,
};
pub use instr::{
    BuiltinId, CheckedNumericChainImmediate, CmpPredicate, CoreBuiltinOp, GcControlOp, Immediate,
    InstId, Instruction, IntBoundary, IterStartMetadata, MinMaxRule, MixedNumericOp, Op, PassOrigin, PhpTypePredicate,
    PropertyFetchMode, RuntimeId, RETURN_INT_RELEASE_ON_REFUSAL,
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
