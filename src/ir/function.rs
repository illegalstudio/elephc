//! Purpose:
//! Defines EIR functions, parameters, local slots, and per-function flags.
//!
//! Called from:
//! - `crate::ir::module`, `crate::ir::builder`, `crate::ir::validator`, and
//!   `crate::codegen`.
//!
//! Key details:
//! - Function-local tables own blocks, instructions, values, and locals. IDs
//!   are zero-based indices into those tables.
//! - Private entry variants retain a source name separately from their physical symbol.
//! - `inlined_scopes` keeps the PHP class scope of instructions spliced in from a method body.

use crate::ir::block::{BasicBlock, BlockId};
use crate::ir::instr::{Immediate, InstId, Instruction, Op};
use crate::ir::types::IrType;
use crate::ir::value::{Value, ValueId};
use crate::types::{AttrArgEntry, FunctionSig, PhpType};

/// Module-local identifier for an EIR function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FunctionId(u32);

impl FunctionId {
    /// Creates a function identifier from its raw zero-based table index.
    pub fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the raw zero-based table index represented by this identifier.
    pub fn as_raw(self) -> u32 {
        self.0
    }
}

/// Function-local identifier for an addressable local slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocalSlotId(u32);

impl LocalSlotId {
    /// Creates a local-slot identifier from its raw zero-based table index.
    pub fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the raw zero-based table index represented by this identifier.
    pub fn as_raw(self) -> u32 {
        self.0
    }
}

/// EIR name of the synthetic function holding the script's top-level statements.
///
/// It matches PHP's own `{main}` frame label and, unlike `main`, cannot be declared by a PHP
/// program, so name-keyed function tables never confuse the script body with a user function.
pub const MAIN_FUNCTION_NAME: &str = "{main}";

/// One PHP `static $name = init;` declaration retained for reflection metadata.
#[derive(Debug, Clone)]
pub struct StaticVariableInfo {
    pub name: String,
    pub initializer: crate::parser::ast::Expr,
}

/// EIR function body and its function-local tables.
#[derive(Debug, Clone)]
pub struct Function {
    pub id: FunctionId,
    pub name: String,
    /// PHP source identity retained by a private implementation variant for observability.
    pub source_name: Option<String>,
    pub params: Vec<FunctionParam>,
    pub return_type: IrType,
    pub return_php_type: PhpType,
    pub locals: Vec<LocalSlot>,
    pub blocks: Vec<BasicBlock>,
    pub values: Vec<Value>,
    pub instructions: Vec<Instruction>,
    pub entry: BlockId,
    /// Span of the source declaration for reflection file/line metadata and doc comments.
    pub declaration_span: Option<crate::span::Span>,
    pub source_signature: Option<String>,
    pub signature: Option<FunctionSig>,
    /// Source spelling of free-function defaults, separate from normalized executable defaults.
    pub source_defaults: Vec<Option<crate::parser::ast::Expr>>,
    /// `static` declarations in source order, retained for `ReflectionFunctionAbstract`.
    pub static_variables: Vec<StaticVariableInfo>,
    pub attribute_names: Vec<String>,
    pub attribute_args: Vec<Option<Vec<AttrArgEntry>>>,
    /// PHP lexical class scope inherited by methods and closures declared inside them.
    pub lexical_class: Option<String>,
    /// Normalized expression evaluated by this native callable-default helper, if any.
    pub callable_default: Option<crate::parser::ast::Expr>,
    /// Scalar (or nullable scalar) a closure declares for each variadic element. Its callers
    /// fill `array<mixed>` storage unconverted, so the body converts the elements on entry.
    pub closure_variadic_element: Option<PhpType>,
    pub flags: FunctionFlags,
    /// PHP-visible label of a closure (`{closure:<context>:<line>}`), when it differs from `name`.
    ///
    /// Backtraces and uncaught-exception traces print it in place of the compiler-internal
    /// `__eir_closure_*` symbol name.
    pub display_name: Option<String>,
    /// Slots the epilogue must never release: values this frame borrows or already moved.
    ///
    /// The inliner transplants a callee's parameter slots and directly-returned slots into
    /// the host. Parameters hold a +0 borrow the host never acquired; returned slots have
    /// transferred their ownership to the continuation result. It used to signal that by
    /// remapping their `LocalKind` to `HiddenTemp` — but `local_kind_needs_epilogue_cleanup`
    /// sweeps `HiddenTemp` too, so the exclusion was a no-op and the host released a reference
    /// it did not own. A read-only `array` parameter called in a loop therefore died with
    /// `heap debug detected bad refcount` under `-O`, while `-O0` was clean.
    pub no_epilogue_cleanup_slots: std::collections::HashSet<LocalSlotId>,
    /// PHP lexical class scope of instructions the inliner spliced in from a method body.
    ///
    /// Property name resolution, visibility checks and the callable invocation scope all read
    /// the scope of the frame an instruction executes in. A spliced method body keeps running
    /// "inside" its class even though its instructions now live in another function, so the
    /// inliner records the callee's class for every transplanted instruction whose scope differs
    /// from this function's `lexical_class`. Codegen consults this table before
    /// `lexical_class` through `FunctionContext::lexical_class`. Instruction ids are stable
    /// (passes neutralize or relocate instructions rather than renumbering them), and passes
    /// that copy a body into another function carry the entries along.
    pub inlined_scopes: std::collections::HashMap<InstId, String>,
}

impl Function {
    /// Returns the PHP source identity while keeping the physical entry symbol private.
    pub(crate) fn display_name(&self) -> &str {
        self.source_name.as_deref().unwrap_or(&self.name)
    }

    /// Includes implementation variants of PHP functions while excluding runtime scaffolding.
    pub(crate) fn has_source_identity(&self) -> bool {
        !self.flags.is_synthetic || self.source_name.is_some()
    }

    /// Counts instruction and terminator value uses without counting definitions.
    pub(crate) fn value_use_counts(&self) -> std::collections::HashMap<ValueId, usize> {
        let mut counts = std::collections::HashMap::new();
        for inst in &self.instructions {
            for &operand in &inst.operands {
                *counts.entry(operand).or_insert(0) += 1;
            }
        }
        for block in &self.blocks {
            if let Some(terminator) = &block.terminator {
                for operand in terminator.used_values() {
                    *counts.entry(operand).or_insert(0) += 1;
                }
            }
        }
        counts
    }

    /// Creates an empty function with no blocks or locals.
    pub fn new(name: String, return_type: IrType, return_php_type: PhpType) -> Self {
        Self {
            id: FunctionId::from_raw(0),
            name,
            source_name: None,
            params: Vec::new(),
            return_type,
            return_php_type,
            locals: Vec::new(),
            blocks: Vec::new(),
            values: Vec::new(),
            instructions: Vec::new(),
            entry: BlockId::from_raw(0),
            declaration_span: None,
            source_signature: None,
            signature: None,
            attribute_names: Vec::new(),
            attribute_args: Vec::new(),
            lexical_class: None,
            callable_default: None,
            closure_variadic_element: None,
            source_defaults: Vec::new(),
            static_variables: Vec::new(),
            flags: FunctionFlags::default(),
            display_name: None,
            no_epilogue_cleanup_slots: std::collections::HashSet::new(),
            inlined_scopes: std::collections::HashMap::new(),
        }
    }

    /// Adds a local slot and returns its function-local identifier.
    pub fn add_local(&mut self, name: Option<String>, ir_type: IrType, php_type: PhpType, kind: LocalKind) -> LocalSlotId {
        let id = LocalSlotId::from_raw(self.locals.len() as u32);
        self.locals.push(LocalSlot {
            id,
            name,
            ir_type,
            php_type,
            kind,
            ref_cell_owner: None,
            is_reference_argument_owner: false,
            is_constructed_object: false,
        });
        id
    }

    /// Returns a block by identifier.
    pub fn block(&self, id: BlockId) -> Option<&BasicBlock> {
        self.blocks.get(id.as_raw() as usize)
    }

    /// Returns a mutable block by identifier.
    pub fn block_mut(&mut self, id: BlockId) -> Option<&mut BasicBlock> {
        self.blocks.get_mut(id.as_raw() as usize)
    }

    /// Returns an instruction by identifier.
    pub fn instruction(&self, id: InstId) -> Option<&Instruction> {
        self.instructions.get(id.as_raw() as usize)
    }

    /// Returns a mutable instruction by identifier, used by in-place IR passes.
    pub fn instruction_mut(&mut self, id: InstId) -> Option<&mut Instruction> {
        self.instructions.get_mut(id.as_raw() as usize)
    }

    /// Returns a value by identifier.
    pub fn value(&self, id: ValueId) -> Option<&Value> {
        self.values.get(id.as_raw() as usize)
    }

    /// Returns a mutable value by identifier, used by IR passes that narrow a
    /// value's type (e.g. constant folding a checked op into a scalar constant).
    pub fn value_mut(&mut self, id: ValueId) -> Option<&mut Value> {
        self.values.get_mut(id.as_raw() as usize)
    }

    /// Returns whether `inst` is a named property read or write on a `packed class` record.
    ///
    /// A packed receiver is the checked address of one flat record (a `buffer<T>` element or
    /// a nested packed field). The field resolves to a compile-time offset with no class id,
    /// hook, magic accessor, dynamic property, or refcounted field behind it. Boxed source
    /// values still require typed materialization and retain their conservative store effects.
    pub fn is_packed_field_access(&self, inst: &Instruction) -> bool {
        matches!(inst.op, Op::PropGet | Op::PropSet)
            && matches!(inst.immediate, Some(Immediate::Data(_)))
            && inst
                .operands
                .first()
                .and_then(|receiver| self.value(*receiver))
                .is_some_and(|receiver| {
                    matches!(receiver.php_type.codegen_repr(), PhpType::Packed(_))
                })
    }

    /// Returns true when the frontend retained this frame's arguments for a dynamic backtrace.
    ///
    /// Descriptor-only calls to `debug_backtrace()` and `debug_print_backtrace()` do not leave a
    /// `CoreBuiltin` instruction in EIR. The argument-introspection pass marks their reachability by
    /// retaining a generated collector, count, or source-variadic snapshot in each PHP frame. The
    /// physical EIR parameters are authoritative because public signature metadata may omit generated
    /// ABI slots. Reading both shapes here keeps activation emission aligned with the frontend gate. A
    /// frame using the same storage for `func_get_args()` is an intentional conservative match: it
    /// costs an inactive reader slot but cannot change PHP behavior.
    pub(crate) fn keeps_backtrace_argument_snapshot(&self) -> bool {
        self.params.iter().any(|param| {
            matches!(
                param.name.as_str(),
                crate::func_args::HIDDEN_ARGS_PARAM | crate::func_args::HIDDEN_ARGC_PARAM
            )
        }) || self.signature.as_ref().is_some_and(|signature| {
            crate::func_args::sig_collects_surplus_args(signature)
                || crate::func_args::sig_has_hidden_argc_param(signature)
        }) || self.locals.iter().any(|local| {
            matches!(
                local.name.as_deref(),
                Some(crate::func_args::SNAPSHOT_KEY_LOCAL)
                    | Some(crate::func_args::SNAPSHOT_VALUE_LOCAL)
            )
        })
    }

    /// Assigns the module-local function identifier.
    pub fn set_id(&mut self, id: FunctionId) {
        self.id = id;
    }
}

/// Caller-visible function parameter metadata.
#[derive(Debug, Clone)]
pub struct FunctionParam {
    pub name: String,
    pub ir_type: IrType,
    pub php_type: PhpType,
    pub by_ref: bool,
    pub variadic: bool,
}

/// Addressable local slot metadata.
#[derive(Debug, Clone)]
pub struct LocalSlot {
    pub id: LocalSlotId,
    pub name: Option<String>,
    pub ir_type: IrType,
    pub php_type: PhpType,
    pub kind: LocalKind,
    /// Hidden owner retired when eval detaches this PHP name from shared native storage.
    pub ref_cell_owner: Option<LocalSlotId>,
    /// Pending PHP argument binding transferred to the native parameter on callee entry.
    pub is_reference_argument_owner: bool,
    /// Result of a `new` whose arguments are still being released: unwinding skips its destructor.
    pub is_constructed_object: bool,
}

/// Role of a local slot in PHP/runtime semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    PhpLocal,
    GlobalAlias,
    StaticLocal,
    /// Persistent storage of a `static` local that owns a managed reference cell, which the
    /// PHP name binds like any other reference. Never the slot of the PHP name itself.
    StaticLocalCell,
    RefCell,
    /// A reference-return lease transferred on normal exit and retired if frame cleanup throws.
    ReturnRefCell,
    HiddenTemp,
    /// Non-owning slot introduced by an EIR transform, excluded from epilogue cleanup.
    BorrowedTemp,
    OwnedTemp,
    TryHandler,
    ClosureCapture,
    NamedArgTemp,
    IteratorState,
    GeneratorState,
    EvalContext,
    EvalScope,
    EvalGlobalScope,
}

/// Function-level shape flags used by lowering and later codegen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FunctionFlags {
    /// Whether compiler-internal source declared this function rather than the user's program.
    pub is_internal: bool,
    pub is_main: bool,
    pub is_method: bool,
    pub is_closure: bool,
    pub is_generator: bool,
    pub is_fiber_wrapper: bool,
    pub is_callback_wrapper: bool,
    pub is_runtime_callable_invoker: bool,
    pub is_static: bool,
    /// `true` when the function/closure returns by reference (`function &f()` / `fn &()`).
    pub by_ref_return: bool,
    /// The source declared PHP's standalone `null` return type. Its EIR body storage is Mixed
    /// so a fallthrough can throw, but diagnostics still spell the type as `null`.
    pub is_null_return: bool,
    /// `true` for compiler-generated bodies that have no user-written PHP source:
    /// property-default init thunks and builtin class methods (Reflection, SPL,
    /// DateTime) lowered into the module. Consumed by source-map emission.
    pub is_synthetic: bool,
    /// Native C-ABI property declaration callback with a context and original boxed RHS.
    pub is_native_reference_validator: bool,
    /// The body reads its by-value variadic collector as PHP's exact `array`: the raw
    /// `array<mixed>` argument, which may hold a hash, is boxed into the local on entry.
    pub boxes_variadic_collector: bool,
    /// Eager generator guard borrows arguments before the constructor captures their bindings.
    pub is_eager_parameter_validator: bool,
    /// Describes the frame of a generator that has not started, from its saved arguments.
    pub describes_generator_frame: bool,
    /// A non-static closure declared where `$this` exists: PHP binds the receiver to it even when
    /// its body never reads `$this`, and traces print `->` before its name.
    pub binds_receiver: bool,
}
