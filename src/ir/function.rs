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
use crate::ir::guarded::GuardedVec;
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
    pub locals: GuardedVec<LocalSlot>,
    pub blocks: GuardedVec<BasicBlock>,
    pub values: GuardedVec<Value>,
    pub instructions: GuardedVec<Instruction>,
    pub entry: BlockId,
    pub source_signature: Option<String>,
    pub signature: Option<FunctionSig>,
    /// Source spelling of free-function defaults, separate from normalized executable defaults.
    pub source_defaults: Vec<Option<crate::parser::ast::Expr>>,
    pub attribute_names: Vec<String>,
    pub attribute_args: Vec<Option<Vec<AttrArgEntry>>>,
    /// PHP lexical class scope inherited by methods and closures declared inside them.
    pub lexical_class: Option<String>,
    /// Normalized expression evaluated by this native callable-default helper, if any.
    pub callable_default: Option<crate::parser::ast::Expr>,
    pub generator_source: Option<GeneratorSource>,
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
    pub no_epilogue_cleanup_slots: crate::fast_hash::FastSet<LocalSlotId>,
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
    pub inlined_scopes: crate::fast_hash::FastMap<InstId, String>,
    /// By-value parameter slots whose address this body hands to a by-reference parameter.
    ///
    /// The callee can overwrite the slot through that reference and releases what it replaces,
    /// but a by-value parameter holds a +0 borrow of the caller's argument. The frame must
    /// therefore own its parameter (retain it in the prologue) exactly as it would for a slot an
    /// ordinary `StoreLocal` overwrites; no EIR store names the slot, so the lowering records it.
    pub by_ref_argument_param_slots: crate::fast_hash::FastSet<LocalSlotId>,
    /// Where a closure literal sits, for php's `{closure:SCOPE:LINE}` name and its reflected
    /// line range. `None` for every non-closure body and for synthesized closures.
    pub closure_origin: Option<ClosureOrigin>,
    /// What other functions' code generation asks about this body, answered while it is live.
    pub callee_facts: CalleeFacts,
}

/// Answers about one function's body that its CALLERS' code generation reads.
///
/// A caller is emitted before or after its callee and the callee's body may already be released
/// by then, so each question is answered once, up front (`codegen::block_emit`), and kept here;
/// a [`Function::shell`] carries it. `None` means "not computed": the live body is scanned
/// instead, and a released body panics.
#[derive(Debug, Clone, Default)]
pub struct CalleeFacts {
    /// Per parameter: whether a Mixed parameter is only loaded for a boolean conversion.
    pub truthiness_only_params: Option<Vec<bool>>,
    /// Whether every returning path hands back an owned string (a descriptor invoker can then
    /// skip its copy).
    pub returns_owned_string: Option<bool>,
    /// A closure body that can run without throwing, warning or mutating state (`array_filter`
    /// over a raw integer predicate).
    pub pure_predicate_body: Option<bool>,
    /// A closure body that cannot mutate state, warn or output (`array_reduce` over integers).
    pub safe_reducer_body: Option<bool>,
    /// A constructor: per count of leading parameters, whether it forwards them unchanged to
    /// `parent::__construct()` as its first action (the reflection-subclass check).
    pub constructor_forwards: Option<Vec<bool>>,
}

/// Source position of a closure literal: the body that declared it and its line range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosureOrigin {
    /// EIR name of the enclosing body (`"main"`, a function, `"Class::method"`, or another
    /// closure's `__eir_closure_*` name).
    pub owner: String,
    /// The literal's span: its start and end lines, and the source file identity.
    pub span: crate::span::Span,
}

/// Rebuilds `vec` with exact capacity whenever it carries any spare room.
///
/// The optimizer's appends leave about a tenth of every instruction table unused, under the
/// eighth that [`tighten`] ignores; after the last pass that room is dead weight.
fn tighten_exact<T>(vec: &mut Vec<T>) {
    if vec.capacity() == vec.len() {
        return;
    }
    let mut exact = Vec::with_capacity(vec.len());
    exact.append(vec);
    *vec = exact;
}

/// Rebuilds `vec` with exact capacity when it carries noticeable spare room.
///
/// `Vec::shrink_to_fit` is not enough under mimalloc: its `realloc` keeps the block whenever the
/// new size is at least half the old one, which is the usual case after doubling growth, so the
/// spare capacity stays resident. Copying into an exact allocation hands the old block back.
fn tighten<T>(vec: &mut Vec<T>) {
    let spare = vec.capacity() - vec.len();
    if spare == 0 || spare <= vec.len() / 8 {
        return;
    }
    let mut exact = Vec::with_capacity(vec.len());
    exact.append(vec);
    *vec = exact;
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
    ///
    /// Keyed with `FxHasher`: passes and codegen recount every body several times, and SipHash
    /// on these dense integer keys showed in every window of the Symfony build profile.
    pub(crate) fn value_use_counts(&self) -> ValueUseCounts {
        #[cfg(test)]
        VALUE_USE_COUNTINGS.with(|count| count.set(count.get() + 1));
        let mut counts = ValueUseCounts::default();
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

    /// Releases the spare capacity the builder's doubling growth left in the function tables.
    ///
    /// A finished body never grows again except through passes that append, and those reallocate
    /// on their own. Lowering a Symfony Demo leaves 55 bytes of unused `Vec<Instruction>` capacity
    /// per instruction (1.2 GB) and a third of the value table (0.3 GB); content and ids are
    /// untouched, so the output is byte-identical.
    pub(crate) fn shrink_to_fit(&mut self) {
        tighten(&mut self.instructions);
        tighten(&mut self.values);
        tighten(&mut self.locals);
        tighten(&mut self.blocks);
        for block in &mut self.blocks {
            tighten(&mut block.params);
            tighten(&mut block.instructions);
        }
    }

    /// Releases every byte of spare capacity in the function tables (see [`tighten_exact`]).
    ///
    /// For the end of the optimizer, when nothing grows the tables again. Returns the spare
    /// instruction slots it gave back, the counter the regression test holds still.
    pub(crate) fn shrink_to_fit_exact(&mut self) -> usize {
        let spare = self.instructions.capacity() - self.instructions.len();
        tighten_exact(&mut self.instructions);
        tighten_exact(&mut self.values);
        tighten_exact(&mut self.locals);
        tighten_exact(&mut self.blocks);
        for block in &mut self.blocks {
            tighten_exact(&mut block.params);
            tighten_exact(&mut block.instructions);
        }
        spare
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
            locals: GuardedVec::default(),
            blocks: GuardedVec::default(),
            values: GuardedVec::default(),
            instructions: GuardedVec::default(),
            entry: BlockId::from_raw(0),
            source_signature: None,
            signature: None,
            attribute_names: Vec::new(),
            attribute_args: Vec::new(),
            lexical_class: None,
            callable_default: None,
            source_defaults: Vec::new(),
            generator_source: None,
            flags: FunctionFlags::default(),
            display_name: None,
            no_epilogue_cleanup_slots: crate::fast_hash::FastSet::default(),
            inlined_scopes: crate::fast_hash::FastMap::default(),
            by_ref_argument_param_slots: crate::fast_hash::FastSet::default(),
            closure_origin: None,
            callee_facts: CalleeFacts::default(),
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
        if self.is_builtin_throwable_constructor() {
            return false;
        }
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

    /// Whether this body is the builtin `Exception::__construct` or `Error::__construct`.
    ///
    /// Their hidden argument collector only reports the call's own argument count to the
    /// constructor prologue (so `new E` keeps a redeclared `$message` default and a fourth argument
    /// raises `ArgumentCountError`). It is never read by `func_get_args()` or a backtrace, so it must
    /// not count as an argument snapshot or an observer of the physical call chain, which would turn
    /// off tail-call rebinding and force backtrace activations in every program.
    pub(crate) fn is_builtin_throwable_constructor(&self) -> bool {
        self.flags.is_method && matches!(self.name.as_str(), "Exception::__construct" | "Error::__construct")
    }

    /// This function without its body: every field that describes it (name, parameters, signature,
    /// flags, attributes) is copied, while the instruction, block, value and local tables are
    /// stripped, so reading one panics instead of answering from an empty body.
    pub(crate) fn shell(&self) -> Function {
        Function {
            id: self.id,
            name: self.name.clone(),
            source_name: self.source_name.clone(),
            params: self.params.clone(),
            return_type: self.return_type.clone(),
            return_php_type: self.return_php_type.clone(),
            locals: GuardedVec::stripped(),
            blocks: GuardedVec::stripped(),
            values: GuardedVec::stripped(),
            instructions: GuardedVec::stripped(),
            entry: self.entry,
            source_signature: self.source_signature.clone(),
            signature: self.signature.clone(),
            source_defaults: self.source_defaults.clone(),
            attribute_names: self.attribute_names.clone(),
            attribute_args: self.attribute_args.clone(),
            lexical_class: self.lexical_class.clone(),
            callable_default: self.callable_default.clone(),
            generator_source: self.generator_source.clone(),
            flags: self.flags.clone(),
            display_name: self.display_name.clone(),
            no_epilogue_cleanup_slots: Default::default(),
            inlined_scopes: Default::default(),
            by_ref_argument_param_slots: Default::default(),
            closure_origin: self.closure_origin.clone(),
            callee_facts: self.callee_facts.clone(),
        }
    }

    /// Whether this function is a shell (its body was moved out or released).
    #[cfg(test)]
    pub(crate) fn is_shell(&self) -> bool {
        self.instructions.is_stripped()
    }

    /// Moves the whole function (body included) out, leaving a [`Self::shell`] in its place.
    pub(crate) fn take_body(&mut self) -> Function {
        let shell = self.shell();
        std::mem::replace(self, shell)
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
}

/// Role of a local slot in PHP/runtime semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    PhpLocal,
    GlobalAlias,
    StaticLocal,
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
    /// `true` for a closure whose enclosing scope has no `$this` (declared in a static method or
    /// inside a static closure) or that is itself `static`: a trace names its call type `::`.
    pub closure_without_this: bool,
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
    /// Eager generator guard borrows arguments before the constructor captures their bindings.
    pub is_eager_parameter_validator: bool,
}

/// Source metadata retained for generator functions during the Phase 04 EIR backend bridge.
#[derive(Debug, Clone)]
pub struct GeneratorSource {
    pub body: Vec<crate::parser::ast::Stmt>,
    pub visible_param_count: usize,
}

/// Use count per value, as `Function::value_use_counts` returns it.
pub(crate) type ValueUseCounts = crate::fast_hash::FastMap<ValueId, usize>;

#[cfg(test)]
std::thread_local! {
    /// Whole-body use countings (`Function::value_use_counts`) on this test thread.
    pub(crate) static VALUE_USE_COUNTINGS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tighten_tests {
    use super::*;

    /// A vector with noticeable spare room is rebuilt exactly; one that is nearly full is left alone.
    #[test]
    fn tighten_releases_spare_capacity_only_when_it_is_noticeable() {
        let mut roomy: Vec<u32> = Vec::with_capacity(1000);
        roomy.extend(0..600);
        tighten(&mut roomy);
        assert_eq!(roomy.capacity(), roomy.len());
        assert_eq!(roomy[599], 599);

        let mut snug: Vec<u32> = Vec::with_capacity(104);
        snug.extend(0..100);
        let before = snug.as_ptr();
        tighten(&mut snug);
        assert_eq!(snug.as_ptr(), before, "a few spare slots are not worth a copy");
    }

    /// A finished function reports no spare capacity in its big tables after `shrink_to_fit`.
    #[test]
    fn shrink_to_fit_leaves_no_spare_capacity_in_the_function_tables() {
        let mut function = Function::new("f".to_string(), IrType::Void, PhpType::Void);
        function.instructions.reserve(4096);
        function.values.reserve(4096);
        function.shrink_to_fit();
        assert_eq!(function.instructions.capacity(), 0);
        assert_eq!(function.values.capacity(), 0);
    }

    /// A counter, not a size: the exact shrink after the optimizer releases a spare tenth that
    /// `tighten` ignores, in every table of every function of the module, and reports the spare
    /// instruction slots it gave back (none the second time).
    #[test]
    fn shrink_bodies_releases_the_spare_room_tighten_ignores() {
        use crate::codegen::platform::Target;
        let mut module = crate::ir::Module::new(Target::parse("macos-aarch64").unwrap());
        // Built twice: a clone would not keep the spare capacity.
        let roomy = || {
            let mut function = Function::new("f".to_string(), IrType::Void, PhpType::Void);
            function.values.reserve_exact(1000);
            function.instructions.reserve_exact(1000);
            function
        };
        module.functions.push(roomy());
        module.class_methods.push(roomy());
        // Spare instructions: at least 1000 slots in each of the two bodies.
        let expected = released_expected(&module);
        assert!(expected >= 2000);
        assert_eq!(module.shrink_bodies(), expected);
        assert_eq!(module.functions[0].instructions.capacity(), module.functions[0].instructions.len());
        assert_eq!(module.class_methods[0].values.capacity(), module.class_methods[0].values.len());
        assert_eq!(module.shrink_bodies(), 0, "nothing left to give back");
    }

    /// The spare instruction slots the module's two fixture bodies hold right now.
    fn released_expected(module: &crate::ir::Module) -> usize {
        let spare = |function: &Function| function.instructions.capacity() - function.instructions.len();
        spare(&module.functions[0]) + spare(&module.class_methods[0])
    }
}
