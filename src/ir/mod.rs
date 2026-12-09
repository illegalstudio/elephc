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

mod block;
mod runtime_fn;
mod builder;
mod dead_blocks;
mod effects;
mod function;
pub(crate) mod guarded;
pub(crate) mod function_variants;
mod instr;
mod module;
mod source_units;
pub(crate) mod native_mbstring;
mod pcntl_runtime;
pub(crate) mod parameter_roots;
mod print;
mod runtime_call;
mod operands;
mod type_ref;
mod types;
mod validator;
mod value;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use module::{CALLABLE_DEFAULT_INDEX_BUILDS, CALLABLE_DEFAULT_LOOKUPS};

pub use block::{BasicBlock, BlockId, SwitchCase, Terminator};
pub use operands::Operands;
pub use type_ref::TypeRef;
pub use runtime_fn::{
    ResourceCleanupKind, RuntimeFnBackendMapping, RuntimeFnDescriptor, RuntimeFnId,
    RuntimeFnTargetSupport,
};
pub use builder::Builder;
pub(crate) use builder::local_load_types_share_storage;
pub(crate) use builder::local_load_coercion_owns_result;
pub use effects::Effects;
pub(crate) use function::ValueUseCounts;
#[cfg(test)]
pub(crate) use function::VALUE_USE_COUNTINGS;
pub use function::{
    CalleeFacts, ClosureOrigin, Function, FunctionFlags, FunctionId, FunctionParam, LocalKind, LocalSlot,
    LocalSlotId, MAIN_FUNCTION_NAME,
};
pub use instr::{
    BuiltinId, CheckedNumericChainImmediate, CmpPredicate, CoreBuiltinOp, GcControlOp, Immediate,
    IncludeFrameImmediate, InstId, Instruction, IntBoundary, IterStartMetadata, MinMaxRule,
    MixedNumericOp, NominalObjectBoundary, Op, PassOrigin, PhpTypePredicate, PropertyFetchMode,
    RuntimeId, RETURN_INT_RELEASE_ON_REFUSAL,
};
pub use module::{
    ClassTable, CloneOverrideApplicator, CompiledInclude, CompiledIncludeKind, ClosureScopeVariant,
    ConstScalar, DataId, DataPool, EnumTable, ExternDecl, ExternParamDecl, IncludeUnit,
    InterfaceTable, Module, PackedLayoutTable, SharedBodies, TraitMethodInfo,
};
pub(crate) use module::{EmissionBodies, UserCallableEntries};
pub use pcntl_runtime::{PcntlRuntime, PcntlTargetSupport};
pub use print::{print_function, print_module, write_module};
pub use source_units::{SourceCatalog, SourceId};
pub use runtime_call::{
    ArrayKeySort, RuntimeArgumentLayout, RuntimeCallSignature, RuntimeCallTarget, UnaryStringRuntime,
};
pub use types::{IrHeapKind, IrType};
pub(crate) use dead_blocks::prune_dead_blocks;
pub use validator::{validate_function, validate_module, validate_module_references, ValidationError};
#[cfg(test)]
pub(crate) use validator::VALIDATED_FUNCTIONS;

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
