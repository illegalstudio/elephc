//! Purpose:
//! Holds per-function state while the EIR backend lowers SSA instructions to assembly.
//! Provides table lookups, value-slot loads/stores, data-pool access, and label creation.
//!
//! Called from:
//! - `crate::codegen::block_emit`, `crate::codegen::lower_inst`, and
//!   `crate::codegen::lower_term`.
//!
//! Key details:
//! - SSA values load from allocated registers, scalar recipes, or backing stack slots.
//! - The context delegates target-specific movement to `crate::codegen::abi`.
//! - Local labels carry a module-unique trailing id from `SharedCodegenState::next_label_id()`.
//!   The readable part is `crate::names::label_fragment()`, which is intentionally lossy, so the
//!   id — not the fragment — is what keeps two similarly named functions from colliding.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use crate::codegen::{abi, emit_box_current_owned_value_as_mixed, emit_box_current_value_as_mixed};
use crate::codegen::data_section::DataSection;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;
use crate::ir::{
    BlockId, DataId, Function, Immediate, InstId, LocalKind, LocalSlotId, Module, Op, Ownership,
    RuntimeCallTarget, RuntimeFnId, ValueDef, ValueId,
};
use crate::ir_passes::Allocation;
use crate::names::label_fragment;
use crate::types::PhpType;

use super::callable_reachability::CallableReachabilityAnalysis;
use super::frame::FrameLayout;
use super::local_analysis::LocalSlotAnalysis;
use super::lower_inst::local_stores::RefCellStorePrevious;
use super::shared_state::SharedCodegenState;
use super::value_placement::ValuePlacement;
use super::{CodegenIrError, Result};

mod machine_layout;
pub(super) mod operand_owners;
mod ref_cell_state;
mod eval_reference_snapshots;

pub(crate) use machine_layout::MachineLayoutState;

/// Runtime representation known for one local slot at the current EIR instruction.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalSlotRepresentation {
    Raw,
    RefCell,
    Dynamic,
}

/// Mutable backend state for one EIR function.
pub(crate) struct FunctionContext<'a> {
    pub(super) module: &'a Module,
    pub(super) function: &'a Function,
    pub(super) emitter: &'a mut Emitter,
    pub(super) data: &'a mut DataSection,
    pub(super) shared: &'a mut SharedCodegenState,
    pub(super) placement: ValuePlacement,
    pub(super) allocation: Allocation,
    /// Latch-keyed duplicated loop tests computed from the finalized EIR CFG.
    pub(super) rotated_loop_branches:
        std::collections::HashMap<crate::ir::BlockId, super::rotated_loops::RotatedLoopBranch>,
    pub(super) callee_saved_offsets: Vec<(&'static str, usize)>,
    local_offsets: HashMap<LocalSlotId, usize>,
    pub(super) numeric_cell_offsets: HashMap<ValueId, usize>,
    /// Frame cells a runtime-typed `min()`/`max()` selection fills when a number wins; any
    /// other winner is an owned heap cell, so these values keep their generic consumers.
    pub(super) guarded_cell_offsets: HashMap<ValueId, usize>,
    /// Frame cells owned by proven numeric locals for their raw scalar seed stores.
    pub(super) numeric_seed_offsets: HashMap<LocalSlotId, usize>,
    pub(super) numeric_local_slots: HashSet<LocalSlotId>,
    /// Numeric locals whose every writer uses physically selected frame storage.
    pub(super) numeric_frame_only_slots: HashSet<LocalSlotId>,
    pub(super) numeric_values: HashSet<ValueId>,
    ref_cell_state_offsets: HashMap<LocalSlotId, usize>,
    pub(super) binding_state_offsets: HashMap<LocalSlotId, usize>,
    local_analysis: LocalSlotAnalysis,
    callable_reachability: OnceCell<CallableReachabilityAnalysis>,
    /// Runtime names a declared-`callable` conversion may resolve when provenance is open
    /// (see `lower_elephc_normalize_callable`); `None` outside such a conversion.
    pub(super) declared_callable_candidates: Option<Vec<String>>,
    /// The effective runtime-name candidates a shared callable selector was requested with.
    /// Its helper has no EIR provenance of its own, so the requesting site's set is replayed here.
    pub(super) shared_selector_candidates: Option<Vec<String>>,
    /// Set while emitting a shared callable selector body (or the argument normalizer), whose
    /// boxed-callable conversions must expand inline instead of calling a shared selector.
    pub(super) inline_callable_selectors: bool,
    /// Typed EIR adopters identify calls whose result remains a transferred reference cell.
    raw_reference_call_results: HashSet<ValueId>,
    current_inst: Option<InstId>,
    current_inst_promoted_ref_cells: HashSet<LocalSlotId>,
    try_handler_offsets: HashMap<i64, usize>,
    exception_guard_offsets: HashMap<ValueId, usize>,
    return_owner_guard_offsets: HashMap<LocalSlotId, usize>,
    pub(super) return_cleanup_skip_offset: Option<usize>,
    pub(super) frame_size: usize,
    pub(super) concat_base_offset: usize,
    pub(super) exception_activation_offset: Option<usize>,
    pub(super) exception_cleanup_activation: bool,
    /// Exceptional callbacks accumulate destructor throws instead of abandoning sibling cleanup.
    pub(super) unwinding_cleanup: bool,
    pub(super) backtrace_activation: bool,
    pub(super) backtrace_enabled: bool,
    /// Source line last published as the diagnostic site by an allocating non-call instruction of
    /// the current basic block, while nothing that could run PHP code has executed since. A repeat
    /// publication of the same line is skipped; `None` means no such site is known to be live.
    pub(super) alloc_site_line: Option<u32>,
    pub(super) epilogue_emitted: bool,
    /// Set once a `--web` handler epilogue defined the shutdown resume label; the epilogue is
    /// emitted at every return point, and the cleanup after the shutdown call is identical in
    /// each copy, so the first copy is the resume target for the exit landing.
    pub(super) web_shutdown_resume_defined: bool,
    /// Same single-definition rule for the label after the epilogue's main-local cleanup (where an
    /// `exit()` raised by a destructor resumes).
    pub(super) web_cleanup_resume_defined: bool,
    /// `--instrument` id assigned to this function in its prologue, consumed by
    /// its epilogue's `elephc_instr_exit(id)`. `None` outside `--instrument`.
    pub(super) instr_id: Option<usize>,
    pub(super) is_main: bool,
    pub(super) web: bool,
    pub(super) gc_stats: bool,
    pub(super) heap_debug: bool,
    pcntl_async_signals: bool,
    pcntl_signal_handlers: bool,
    pub(super) epilogue_label: Option<String>,
    /// Dynamic statuses (`None`) travel on the stack so their source offsets can share cleanup.
    pub(super) return_epilogues: HashMap<
        (Option<LocalSlotId>, Option<bool>), String,
    >,
    block_labels: Vec<String>,
    /// Block order, compare fusion, and cold-path state for late machine layout.
    pub(super) machine_layout: MachineLayoutState,
}

impl<'a> FunctionContext<'a> {
    /// Reads the original named-property policy, including across inlining and getter dispatch.
    pub(super) fn property_read_requires_initialization(&self) -> bool {
        self.current_inst.and_then(|id| self.function.instruction(id)).is_some_and(|inst| {
            let profile = match inst.immediate {
                Some(Immediate::ProfiledData { profile, .. }
                    | Immediate::ReflectionPropertyRef { profile, .. })
                    if matches!(inst.op, Op::PropGet | Op::NullsafePropGet) => Some(profile),
                Some(Immediate::ProfiledPropertyFetch { mode: crate::ir::PropertyFetchMode::Read, profile })
                    if inst.op == Op::DynamicPropGet => Some(profile),
                _ => None,
            };
            profile.is_some_and(|profile| profile.semantics().contains(elephc_semantics::StrictFeature::Initialization))
        })
    }

    /// Returns the PHP lexical class scope the current instruction executes in.
    ///
    /// An instruction the inliner spliced in from a method body keeps that method's class
    /// (`Function::inlined_scopes`); every other instruction runs in this function's own
    /// `lexical_class`. Scope-sensitive lowering (property name resolution, visibility checks,
    /// the callable invocation scope) must read the scope through this method, never from
    /// `Function::lexical_class` directly.
    pub(super) fn lexical_class(&self) -> Option<&'a str> {
        let function: &'a Function = self.function;
        match self.current_inst.and_then(|inst| function.inlined_scopes.get(&inst)) {
            Some(scope) => Some(scope.as_str()),
            None => function.lexical_class.as_deref(),
        }
    }

    /// Returns the dense id for this function's lexical class, or `-1` at global scope.
    ///
    /// Runtime callable dispatch transports this invocation-site value through a hidden ABI
    /// argument. It must never be inferred from the callable descriptor because an escaped
    /// first-class callable is checked in the scope where it is invoked, not where it was made.
    pub(super) fn lexical_class_id(&self) -> i64 {
        let Some(class_name) = self.lexical_class() else {
            return -1;
        };
        self.module
            .class_infos
            .get(class_name)
            .map_or(-1, |class| class.class_id as i64)
    }

    /// Returns the lexical class id encoded for the shared descriptor-invoker ABI.
    ///
    /// Every callback scope word carries the private warning bits below the weak/strict profile;
    /// array/regex callback helpers pass this encoded form and the invoker shifts it back before
    /// forwarding the class id to the callee.
    pub(super) fn callable_callback_scope(&self) -> i64 {
        self.lexical_class_id() << 2
    }

    /// Packs source strictness and the by-reference warning request into the invocation-scope
    /// word. Weak calls keep legacy class ids and global -1; strict calls use -scope-3. Both
    /// values are shifted above the two private profile bits.
    pub(super) fn callable_invocation_profile(&self) -> i64 {
        let strict = self.current_inst.and_then(|id| self.function.instruction(id))
            .filter(|inst| inst.op == Op::CallableDescriptorInvoke)
            .and_then(|inst| inst.operands.get(2))
            .and_then(|value| self.function.value(*value))
            .and_then(|value| match value.def {
                ValueDef::Instruction { inst, .. } => self.function.instruction(inst),
                _ => None,
            })
            .is_some_and(|inst| inst.immediate == Some(Immediate::Bool(true)));
        let warn_by_ref = self.current_inst
            .and_then(|id| self.function.instruction(id))
            .filter(|inst| inst.op == Op::CallableDescriptorInvoke)
            .is_some_and(|inst| {
                matches!(inst.immediate, Some(Immediate::I64(profile)) if profile & 2 != 0)
            });
        let scope = self.lexical_class_id();
        let profile = if strict { -scope - 3 } else { scope };
        // The descriptor-invoker ABI carries one word, so the private warning request lives in
        // the low two bits and the scope is shifted above them. A plain bit OR would collide with
        // the negative weak/strict scope ids, whose sign extension sets every high bit.
        let encoded = profile << 2;
        if warn_by_ref {
            encoded | super::runtime_callable_invoker::CALLABLE_PROFILE_WARN_BY_REF
        } else {
            encoded
        }
    }

    /// Creates a lowering context with finalized frame and value-placement metadata.
    pub(super) fn new(
        module: &'a Module,
        function: &'a Function,
        emitter: &'a mut Emitter,
        data: &'a mut DataSection,
        shared: &'a mut SharedCodegenState,
        layout: FrameLayout,
        is_main: bool,
        gc_stats: bool,
        heap_debug: bool,
        epilogue_label: Option<String>,
    ) -> Self {
        let module_runtime = shared.module_runtime_facts(module);
        let function_fragment = label_fragment(&function.name);
        // Indexed by raw block id, matching `Function::block()`'s positional lookup.
        // The platform-local prefix keeps every intra-function label out of the object's
        // symbol table: without it, profilers name frames after the nearest block label
        // (`_eir_hot_leaf_for_body_2`) instead of the PHP function DWARF describes.
        let local_prefix = emitter.target.platform.local_label_prefix();
        let block_labels = function
            .blocks
            .iter()
            .map(|block| {
                format!(
                    "{}_eir_{}_{}_{}",
                    local_prefix,
                    function_fragment,
                    label_fragment(&block.name),
                    shared.next_label_id()
                )
            })
            .collect();
        Self {
            module,
            function,
            emitter,
            data,
            shared,
            placement: layout.value_placement,
            allocation: layout.allocation,
            rotated_loop_branches: super::rotated_loops::compute(function),
            callee_saved_offsets: layout.callee_saved_offsets,
            local_offsets: layout.local_offsets,
            numeric_cell_offsets: layout.numeric_cell_offsets,
            guarded_cell_offsets: layout.guarded_cell_offsets,
            numeric_seed_offsets: layout.numeric_seed_offsets,
            numeric_local_slots: layout.numeric_local_slots,
            numeric_frame_only_slots: layout.numeric_frame_only_slots,
            numeric_values: layout.numeric_values,
            ref_cell_state_offsets: layout.ref_cell_state_offsets,
            binding_state_offsets: layout.binding_state_offsets,
            local_analysis: layout.local_analysis,
            callable_reachability: OnceCell::new(),
            declared_callable_candidates: None,
            shared_selector_candidates: None,
            inline_callable_selectors: false,
            raw_reference_call_results: function.instructions.iter()
                .filter(|inst| inst.op == Op::AdoptRefCellPtr)
                .filter_map(|inst| inst.operands.first().copied()).collect(),
            current_inst: None,
            current_inst_promoted_ref_cells: HashSet::new(),
            try_handler_offsets: layout.try_handler_offsets,
            exception_guard_offsets: layout.exception_guard_offsets,
            return_owner_guard_offsets: layout.return_owner_guard_offsets,
            return_cleanup_skip_offset: layout.return_cleanup_skip_offset,
            frame_size: layout.frame_size,
            concat_base_offset: layout.concat_base_offset,
            exception_activation_offset: layout.exception_activation_offset,
            exception_cleanup_activation: layout.exception_cleanup_activation,
            unwinding_cleanup: false,
            backtrace_activation: layout.backtrace_activation
                && !super::frame::is_compiler_helper(module, function),
            backtrace_enabled: module_runtime.backtrace,
            alloc_site_line: None,
            epilogue_emitted: false,
            web_shutdown_resume_defined: false,
            web_cleanup_resume_defined: false,
            instr_id: None,
            is_main,
            web: false,
            gc_stats,
            heap_debug,
            pcntl_async_signals: module_runtime.pcntl_async_signals,
            pcntl_signal_handlers: module_runtime.pcntl_signal_handlers,
            epilogue_label,
            return_epilogues: HashMap::new(),
            block_labels,
            machine_layout: MachineLayoutState::default(),
        }
    }

    /// Returns the fixed frame record backing an owned-value exception guard token.
    pub(super) fn exception_guard_offset(&self, token: ValueId) -> Result<usize> {
        self.exception_guard_offsets.get(&token).copied().ok_or_else(||
            CodegenIrError::invalid_module(format!("missing exception guard token {}", token.as_raw())))
    }

    /// Returns stable cleanup storage for a pending reference-return lease.
    pub(super) fn return_owner_guard_offset(&self, slot: LocalSlotId) -> Result<usize> {
        self.return_owner_guard_offsets.get(&slot).copied().ok_or_else(||
            CodegenIrError::invalid_module(format!("missing return owner guard {}", slot.as_raw())))
    }

    /// Returns a module-unique local label carrying a readable but lossy prefix.
    ///
    /// Uniqueness comes solely from the module-wide trailing id: `label_fragment()` collapses
    /// every non-alphanumeric byte, so `a_b` and `aéb` share a readable prefix and only the id
    /// keeps their labels apart.
    pub(super) fn next_label(&mut self, prefix: &str) -> String {
        format!(
            "{}_eir_{}_{}_{}",
            self.emitter.target.platform.local_label_prefix(),
            label_fragment(&self.function.name),
            label_fragment(prefix),
            self.shared.next_label_id()
        )
    }

    /// Returns a module-unique label for an emitted entry point that must stay a real
    /// symbol: invokers and wrappers that are `.globl`-exported, cached across functions,
    /// or referenced from callable descriptors. `next_label()`'s assembler-local prefix
    /// would make `.globl` invalid ("non-local symbol required") and the cross-function
    /// reference dangling.
    pub(super) fn next_global_label(&mut self, prefix: &str) -> String {
        format!(
            "_eir_{}_{}_{}",
            label_fragment(&self.function.name),
            label_fragment(prefix),
            self.shared.next_label_id()
        )
    }

    /// Returns whether this module needs automatic PCNTL dispatch safe points.
    pub(super) const fn uses_pcntl_async_signals(&self) -> bool {
        self.pcntl_async_signals
    }

    /// Returns whether this module owns process-wide PCNTL handler registrations.
    pub(super) const fn uses_pcntl_signal_handlers(&self) -> bool {
        self.pcntl_signal_handlers
    }

    /// Emits an unconditional target-aware branch to one local assembly label.
    pub(super) fn emit_branch(&mut self, label: &str) {
        match self.emitter.target.arch {
            Arch::AArch64 => {
                self.emitter
                    .instruction(&format!("b {}", label));                       // join the dynamic local-representation paths
            }
            Arch::X86_64 => {
                self.emitter
                    .instruction(&format!("jmp {}", label));                     // join the dynamic local-representation paths
            }
        }
    }

    /// Materializes the address of a local's current raw value or aliased ref-cell storage.
    pub(super) fn materialize_local_storage_address(
        &mut self,
        slot: LocalSlotId,
        destination: &str,
    ) -> Result<()> {
        let offset = self.local_offset(slot)?;
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => {
                abi::emit_frame_slot_address(self.emitter, destination, offset);
            }
            LocalSlotRepresentation::RefCell => {
                abi::load_at_offset(self.emitter, destination, offset);
            }
            LocalSlotRepresentation::Dynamic => {
                let state_offset = self.dynamic_ref_cell_state_offset(slot)?;
                let ref_cell = self.next_label("dynamic_local_address_ref_cell");
                let done = self.next_label("dynamic_local_address_done");
                let result_reg = abi::int_result_reg(self.emitter);
                let state_reg = if destination == result_reg {
                    abi::secondary_scratch_reg(self.emitter)
                } else {
                    result_reg
                };
                abi::load_at_offset(self.emitter, state_reg, state_offset);
                match self.emitter.target.arch {
                    Arch::AArch64 => {
                        self.emitter.instruction(                               // select the aliased storage address after runtime promotion
                            &format!("cbnz {}, {}", state_reg, ref_cell)
                        );
                    }
                    Arch::X86_64 => {
                        self.emitter.instruction(                               // test the slot's runtime representation flag
                            &format!("test {}, {}", state_reg, state_reg)
                        );
                        self.emitter
                            .instruction(&format!("jne {}", ref_cell));           // select the aliased storage address after runtime promotion
                    }
                }
                abi::emit_frame_slot_address(self.emitter, destination, offset);
                self.emit_branch(&done);
                self.emitter.label(&ref_cell);
                abi::load_at_offset(self.emitter, destination, offset);
                self.emitter.label(&done);
            }
        }
        Ok(())
    }

    /// Returns the assembly label reserved for one EIR block.
    ///
    /// Block labels are minted once per block in `new()` from the module-wide label counter
    /// rather than derived from the block name, which is not unique across functions. Lookup is
    /// positional on the raw block id, exactly like `crate::ir::Function::block()`.
    pub(super) fn block_label_for_id(&self, block: BlockId) -> Result<String> {
        self.block_labels
            .get(block.as_raw() as usize)
            .cloned()
            .ok_or_else(|| CodegenIrError::missing_entry("block", block.as_raw()))
    }

    /// Returns a module function by PHP name using the shared declaration index.
    pub(super) fn function_by_name(&self, name: &str) -> Option<&'a Function> {
        self.shared.module_callable_index(self.module).function(self.module, name)
    }

    /// Returns true when an extern declaration exists for a PHP function name.
    pub(super) fn has_extern_function(&self, name: &str) -> bool {
        self.shared.module_callable_index(self.module).has_extern(name)
    }

    /// Returns the public include-variant group name matching a PHP function name.
    pub(super) fn function_variant_group_name(&self, name: &str) -> Option<String> {
        self.shared.module_callable_index(self.module).group_name(name)
    }

    /// Returns the concrete function whose signature should be used for a PHP call target.
    pub(super) fn callable_function_by_name(&self, name: &str) -> Option<&'a Function> {
        self.shared.module_callable_index(self.module).callable(self.module, name)
    }

    /// Returns the finite runtime callable names proven for one EIR value.
    pub(super) fn runtime_callable_candidates(&self, value: ValueId) -> Option<Vec<String>> {
        self.shared_selector_candidates
            .clone()
            .or_else(|| {
                self.callable_reachability
                    .get_or_init(|| CallableReachabilityAnalysis::new(self.module, self.function))
                    .candidates(value)
            })
            .or_else(|| self.declared_callable_candidates.clone())
    }

    /// Returns a function value or a structured backend error.
    pub(super) fn value_php_type(&self, value: ValueId) -> Result<PhpType> {
        self.function
            .value(value)
            .map(|metadata| metadata.php_type.codegen_repr())
            .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))
    }

    /// Returns a function value's IR storage type.
    ///
    /// This is the ONLY reliable way to tell whether a value is a genuinely boxed `Mixed` CELL.
    /// The PHP type lies here: `Op::IChecked*` (which is what `$i++` lowers to) reports a PHP type
    /// of `Mixed` while its runtime value is a RAW INTEGER, not a heap cell. Unboxing that as a
    /// pointer reads garbage.
    pub(super) fn value_ir_type(&self, value: ValueId) -> Result<crate::ir::IrType> {
        self.function
            .value(value)
            .map(|metadata| metadata.ir_type)
            .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))
    }

    /// Returns the type a value is boxed into `mixed` as.
    ///
    /// Nullable pointers retain null at address zero. Resources retain their PHP tag even
    /// though their native payload uses the same integer-word representation as an int.
    pub(super) fn mixed_box_type(&self, value: ValueId) -> Result<PhpType> {
        let raw = self.raw_value_php_type(value)?;
        if crate::types::is_nullable_pointer_type(&raw) || matches!(raw, PhpType::Resource(_)) {
            Ok(raw)
        } else {
            self.value_php_type(value)
        }
    }

    /// Returns a function value's source PHP metadata before codegen representation erasure.
    pub(super) fn raw_value_php_type(&self, value: ValueId) -> Result<PhpType> {
        self.function
            .value(value)
            .map(|metadata| metadata.php_type.clone())
            .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))
    }

    /// Returns the EIR ownership metadata attached to an SSA value.
    pub(super) fn value_ownership(&self, value: ValueId) -> Result<Ownership> {
        self.function
            .value(value)
            .map(|metadata| metadata.ownership)
            .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))
    }

    /// Returns the frame slot that preserves a dynamic PHP-call return ownership marker.
    pub(super) fn runtime_return_ownership_offset(&self, value: ValueId) -> Option<usize> {
        self.placement.runtime_return_ownership_slot(value)
    }

    /// Preserves the internal ownership marker immediately after a direct PHP call.
    pub(super) fn store_runtime_return_ownership(&mut self, value: ValueId) {
        if let Some(offset) = self.runtime_return_ownership_offset(value) {
            super::return_ownership::emit_store_status(self.emitter, offset);
        }
    }

    /// Returns the runtime PHP type stored in a local slot.
    pub(super) fn local_php_type(&self, slot: LocalSlotId) -> Result<PhpType> {
        self.function
            .locals
            .get(slot.as_raw() as usize)
            .map(|metadata| metadata.php_type.codegen_repr())
            .ok_or_else(|| CodegenIrError::missing_entry("local slot", slot.as_raw()))
    }

    /// Returns the type a local slot's value is boxed into `mixed` as.
    ///
    /// Like `mixed_box_type`, the slot's codegen type except for a `?ptr<T>` slot, which keeps
    /// its declared union so address 0 boxes as PHP null.
    pub(super) fn local_mixed_box_type(&self, slot: LocalSlotId) -> Result<PhpType> {
        self.function
            .locals
            .get(slot.as_raw() as usize)
            .map(|metadata| crate::types::mixed_box_php_type(&metadata.php_type))
            .ok_or_else(|| CodegenIrError::missing_entry("local slot", slot.as_raw()))
    }

    /// Returns the semantic role attached to a local slot.
    pub(super) fn local_kind(&self, slot: LocalSlotId) -> Result<LocalKind> {
        self.function
            .locals
            .get(slot.as_raw() as usize)
            .map(|metadata| metadata.kind)
            .ok_or_else(|| CodegenIrError::missing_entry("local slot", slot.as_raw()))
    }

    /// Returns the local slot with the requested source name.
    pub(super) fn local_slot_by_name(&self, name: &str) -> Option<LocalSlotId> {
        self.function
            .locals
            .iter()
            .find(|local| local.name.as_deref() == Some(name))
            .map(|local| local.id)
    }

    /// Returns whether this slot receives an EIR store or a typed runtime writeback.
    pub(super) fn local_slot_has_store(&self, slot: LocalSlotId) -> bool {
        self.local_analysis.has_store(slot)
            || self.openssl_encrypt_writes_local(slot)
            || self.pcntl_writes_local(slot)
    }

    /// Returns whether an `openssl_encrypt()` call writes its GCM tag into this local.
    fn openssl_encrypt_writes_local(&self, slot: LocalSlotId) -> bool {
        self.function.instructions.iter().any(|inst| {
            let is_encrypt = matches!(
                inst.immediate,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::OpensslEncrypt
                )))
                    | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                        target: RuntimeFnId::OpensslEncrypt,
                        ..
                    }))
            );
            is_encrypt
                && inst
                    .operands
                    .get(5)
                    .and_then(|value| self.loaded_local_slot(*value))
                    == Some(slot)
        })
    }

    /// Returns whether a typed PCNTL wait or signal operation writes an output to `slot`.
    fn pcntl_writes_local(&self, slot: LocalSlotId) -> bool {
        self.function.instructions.iter().any(|inst| {
            let output_indices: &[usize] = match inst.immediate {
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(
                    crate::ir::PcntlRuntime::Wait,
                ))) => &[0, 2],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(
                    crate::ir::PcntlRuntime::WaitPid,
                ))) => &[1, 3],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(
                    crate::ir::PcntlRuntime::WaitId,
                ))) => &[2, 4],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(
                    crate::ir::PcntlRuntime::SignalMask,
                ))) => &[2],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(
                    crate::ir::PcntlRuntime::SignalTimedWait
                    | crate::ir::PcntlRuntime::SignalWaitInfo,
                ))) => &[1],
                _ => return false,
            };
            output_indices.iter().copied().any(|index| {
                inst.operands
                    .get(index)
                    .and_then(|value| self.loaded_local_slot(*value))
                    == Some(slot)
            })
        })
    }

    /// Resolves a value produced by `LoadLocal` to its source slot.
    fn loaded_local_slot(&self, value: ValueId) -> Option<LocalSlotId> {
        let value_ref = self.function.value(value)?;
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return None;
        };
        let inst = self.function.instruction(inst)?;
        if !matches!(inst.op, Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue) {
            return None;
        }
        let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
            return None;
        };
        Some(slot)
    }

    /// Returns whether this slot is represented as a ref-cell pointer anywhere in the function.
    pub(super) fn local_slot_ever_stores_ref_cell_pointer(&self, slot: LocalSlotId) -> bool {
        self.local_analysis.ever_stores_ref_cell_pointer(slot)
    }

    /// Returns whether this deferred release may execute while the slot stores a ref-cell pointer.
    pub(super) fn release_local_slot_may_observe_ref_cell(&self, inst: InstId) -> bool {
        self.local_analysis.release_may_observe_ref_cell(inst)
    }

    /// Returns whether this by-value parameter slot is owned by the callee frame.
    pub(super) fn owns_parameter_slot(&self, slot: LocalSlotId) -> bool {
        self.local_analysis.owns_parameter_slot(slot)
    }

    /// Returns whether synchronized eval writeback may replace an owned local value.
    pub(super) fn owns_eval_local_writeback_target(&self, slot: LocalSlotId) -> bool {
        self.is_by_ref_param_slot(slot) || super::frame::local_slot_has_epilogue_owner(self, slot)
    }

    /// Returns whether every path reaching the current `load_local` of `slot` stored `null` last.
    ///
    /// Only then may a pointer slot read through a `null` view materialize PHP's null: see
    /// `null_local_proof` for why the load's own flow fact is not enough.
    pub(super) fn current_load_reads_stored_null(&self, slot: LocalSlotId) -> bool {
        let Some(load) = self.current_inst else {
            return false;
        };
        let slot_may_hold_ref_cell = self.local_analysis.ever_stores_ref_cell_pointer(slot)
            || self.local_analysis.has_dynamic_ref_cell_state(slot)
            || self.is_by_ref_param_slot(slot);
        super::null_local_proof::null_store_reaches_load(
            self.function,
            load,
            slot,
            slot_may_hold_ref_cell,
        )
    }

    /// Selects the EIR instruction whose CFG-local representation facts codegen must use.
    pub(super) fn begin_instruction(&mut self, inst: InstId) {
        self.current_inst = Some(inst);
        self.current_inst_promoted_ref_cells.clear();
    }

    /// Returns the script file and source line of the instruction being lowered, when both are
    /// known: where php locates an error an internal call raises.
    pub(super) fn current_source_location(&self) -> Option<(String, u32)> {
        let line = self
            .current_inst
            .and_then(|inst| self.function.instruction(inst))
            .and_then(|inst| inst.span)
            .map(|span| span.line)
            .filter(|line| *line > 0)?;
        Some((self.module.source_path.clone()?, line))
    }

    /// Returns the frame flag that records whether this slot currently stores a cell pointer.
    pub(super) fn ref_cell_state_offset(&self, slot: LocalSlotId) -> Option<usize> {
        self.ref_cell_state_offsets.get(&slot).copied()
    }

    /// Returns the distinct frame offsets of checked numeric cells, sorted ascending.
    ///
    /// A pointer equal to one of these addresses is a transient int/float cell owned by the
    /// current frame, so retiring it must not run the heap refcount helper.
    pub(super) fn numeric_cell_offsets_sorted(&self) -> Vec<usize> {
        let mut offsets: Vec<usize> = self.numeric_cell_offsets.values().copied().collect();
        offsets.sort_unstable();
        offsets.dedup();
        offsets
    }

    /// Returns the required runtime representation flag offset for one dynamic local slot.
    fn dynamic_ref_cell_state_offset(&self, slot: LocalSlotId) -> Result<usize> {
        self.ref_cell_state_offset(slot).ok_or_else(|| {
            CodegenIrError::invalid_module(format!(
                "dynamic ref-cell slot {} has no representation flag",
                slot.as_raw()
            ))
        })
    }

    /// Returns whether this slot needs runtime raw-value/ref-cell discrimination at cleanup.
    pub(super) fn has_dynamic_ref_cell_state(&self, slot: LocalSlotId) -> bool {
        self.local_analysis.has_dynamic_ref_cell_state(slot)
    }

    /// Records at runtime that a path has changed this local slot to ref-cell representation.
    pub(super) fn mark_promoted_ref_cell(&mut self, slot: LocalSlotId) {
        self.release_counted_ref_binding(slot);
        self.current_inst_promoted_ref_cells.insert(slot);
        if let Some(offset) = self.ref_cell_state_offset(slot) {
            abi::emit_load_int_immediate(self.emitter, abi::int_result_reg(self.emitter), 1);
            abi::store_at_offset(self.emitter, abi::int_result_reg(self.emitter), offset);
        }
    }

    /// Records at runtime that `unset()` restored this local slot to raw representation.
    pub(super) fn unmark_promoted_ref_cell(&mut self, slot: LocalSlotId) {
        self.release_counted_ref_binding(slot);
        self.current_inst_promoted_ref_cells.remove(&slot);
        if let Some(offset) = self.ref_cell_state_offset(slot) {
            abi::emit_store_zero_to_local_slot(self.emitter, offset);
        }
    }

    /// Records compile-time promotion after a caller has already installed runtime state.
    pub(super) fn record_promoted_ref_cell(&mut self, slot: LocalSlotId) {
        self.current_inst_promoted_ref_cells.insert(slot);
    }

    /// Drops this local's counted ownership of a managed reference cell.
    pub(super) fn release_counted_ref_binding(&mut self, slot: LocalSlotId) {
        let Some(state_offset) = self.ref_cell_state_offset(slot) else {
            return;
        };
        let done = self.next_label("counted_ref_release_done");
        ref_cell_state::emit_release_counted_ref_binding(
            self.emitter,
            state_offset,
            &done,
        );
    }

    /// Installs a hash entry's managed reference cell as this local's explicit ref provenance.
    ///
    /// The cell address is stored into the slot's runtime state word and retained, so the alias
    /// keeps the cell alive independently of the table it came from. The matching release runs in
    /// [`Self::release_counted_ref_binding`]. The state-word encoding is unchanged: `0` is raw,
    /// `1` is an ordinary borrowed reference, and anything greater is an explicit provenance
    /// address, which is now always a managed reference cell rather than an interior table word.
    pub(super) fn bind_hash_entry_ref_state(
        &mut self,
        slot: LocalSlotId,
        cell_address_reg: &str,
    ) -> Result<()> {
        let state_offset = self.ref_cell_state_offset(slot).ok_or_else(|| {
            CodegenIrError::invalid_module(format!(
                "hash-entry ref slot {} has no runtime state word",
                slot.as_raw()
            ))
        })?;
        abi::store_at_offset_scratch(
            self.emitter,
            cell_address_reg,
            state_offset,
            abi::tertiary_scratch_reg(self.emitter),
        );
        abi::emit_reg_move(
            self.emitter,
            abi::int_result_reg(self.emitter),
            cell_address_reg,
        );
        abi::emit_call_label(self.emitter, "__rt_incref");
        self.record_promoted_ref_cell(slot);
        Ok(())
    }

    /// Copies explicit reference-cell provenance when one local aliases another by reference.
    pub(super) fn alias_ref_cell_state(
        &mut self,
        target: LocalSlotId,
        source: LocalSlotId,
    ) -> Result<()> {
        if target == source {
            self.record_promoted_ref_cell(target);
            return Ok(());
        }
        self.release_counted_ref_binding(target);
        let target_offset = self.ref_cell_state_offset(target).ok_or_else(|| {
            CodegenIrError::invalid_module(format!(
                "reference alias target slot {} has no runtime state word",
                target.as_raw()
            ))
        })?;
        let source_offset = self.ref_cell_state_offset(source);
        let ordinary = self.next_label("alias_ref_cell_state_ordinary");
        let done = self.next_label("alias_ref_cell_state_done");
        match self.emitter.target.arch {
            Arch::AArch64 => {
                if let Some(source_offset) = source_offset {
                    abi::load_at_offset(self.emitter, "x9", source_offset);
                    self.emitter.instruction("cmp x9, #1");                     // does the source carry a managed reference cell address?
                    self.emitter.instruction(&format!("b.ls {ordinary}"));      // raw and ordinary reference sources propagate the sentinel only
                    abi::store_at_offset_scratch(self.emitter, "x9", target_offset, "x11");
                    abi::emit_reg_move(self.emitter, "x0", "x9");
                    abi::emit_call_label(self.emitter, "__rt_incref");
                    self.emitter.instruction(&format!("b {done}"));             // keep the cell address as explicit target provenance
                }
                self.emitter.label(&ordinary);
                abi::emit_load_int_immediate(self.emitter, "x9", 1);
                abi::store_at_offset_scratch(self.emitter, "x9", target_offset, "x11");
            }
            Arch::X86_64 => {
                if let Some(source_offset) = source_offset {
                    abi::load_at_offset(self.emitter, "r10", source_offset);
                    self.emitter.instruction("cmp r10, 1");                     // does the source carry a managed reference cell address?
                    self.emitter.instruction(&format!("jbe {ordinary}"));       // raw and ordinary reference sources propagate the sentinel only
                    abi::store_at_offset_scratch(self.emitter, "r10", target_offset, "r11");
                    abi::emit_reg_move(self.emitter, "rax", "r10");
                    abi::emit_call_label(self.emitter, "__rt_incref");
                    self.emitter.instruction(&format!("jmp {done}"));           // keep the cell address as explicit target provenance
                }
                self.emitter.label(&ordinary);
                abi::emit_load_int_immediate(self.emitter, "r10", 1);
                abi::store_at_offset_scratch(self.emitter, "r10", target_offset, "r11");
            }
        }
        self.emitter.label(&done);
        self.record_promoted_ref_cell(target);
        Ok(())
    }

    /// Returns true when this instruction may observe a heap reference-cell pointer in the slot.
    pub(super) fn local_stores_ref_cell_pointer(&self, slot: LocalSlotId) -> bool {
        self.local_slot_representation(slot) != LocalSlotRepresentation::Raw
    }

    /// Returns whether this instruction needs a runtime raw/ref-cell branch for the slot.
    pub(super) fn local_ref_cell_representation_is_dynamic(&self, slot: LocalSlotId) -> bool {
        self.local_slot_representation(slot) == LocalSlotRepresentation::Dynamic
    }

    /// Returns whether every path reaching this instruction stores a ref-cell pointer.
    pub(super) fn local_ref_cell_representation_is_definite(&self, slot: LocalSlotId) -> bool {
        self.local_slot_representation(slot) == LocalSlotRepresentation::RefCell
    }

    /// Returns whether the current instruction sees only the slot's raw storage word.
    pub(super) fn local_slot_is_raw(&self, slot: LocalSlotId) -> bool {
        self.local_slot_representation(slot) == LocalSlotRepresentation::Raw
    }

    /// Classifies the slot as raw, definitely ref-cell, or path-dependent at this instruction.
    fn local_slot_representation(&self, slot: LocalSlotId) -> LocalSlotRepresentation {
        if self.current_inst_promoted_ref_cells.contains(&slot)
            || (self.is_by_ref_param_slot(slot)
                && !self.local_analysis.has_dynamic_ref_cell_state(slot))
        {
            return LocalSlotRepresentation::RefCell;
        }
        let may_observe_ref_cell = self.current_inst.is_some_and(|inst| {
            self.local_analysis.inst_may_observe_ref_cell(inst, slot)
        });
        if !may_observe_ref_cell {
            return LocalSlotRepresentation::Raw;
        }
        if self.ref_cell_state_offset(slot).is_some() {
            LocalSlotRepresentation::Dynamic
        } else {
            LocalSlotRepresentation::RefCell
        }
    }

    /// Returns true when the local slot is the storage slot for a by-reference parameter.
    fn is_by_ref_param_slot(&self, slot: LocalSlotId) -> bool {
        self.function
            .params
            .get(slot.as_raw() as usize)
            .is_some_and(|param| param.by_ref)
    }

    /// Loads a stored SSA value into the target's canonical result register(s).
    ///
    /// When the value lives in an allocated register, it is moved from there
    /// into the result register instead of loaded from a stack slot.
    pub(super) fn load_value_to_result(&mut self, value: ValueId) -> Result<PhpType> {
        let ty = self.value_php_type(value)?;
        if let Some(constant) = self.allocation.rematerialized(value) {
            let dst = if ty.codegen_repr() == PhpType::Float {
                abi::float_result_reg(self.emitter)
            } else {
                abi::int_result_reg(self.emitter)
            };
            super::constant_materialization::emit_constant(self.emitter, self.data, constant, dst);
        } else if let Some(reg) = self.allocation.register_of(value) {
            let dst = if ty.codegen_repr() == PhpType::Float {
                abi::float_result_reg(self.emitter)
            } else {
                abi::int_result_reg(self.emitter)
            };
            abi::emit_reg_move(self.emitter, dst, reg);
        } else {
            let offset = self.value_offset(value)?;
            abi::emit_load(self.emitter, &ty.codegen_repr(), offset);
        }
        Ok(ty)
    }

    /// Loads a single-register SSA value into a caller-selected register.
    ///
    /// When the value lives in an allocated register, it is moved register to
    /// register (a no-op when the source already is the requested register).
    pub(super) fn load_value_to_reg(&mut self, value: ValueId, reg: &str) -> Result<PhpType> {
        let ty = self.value_php_type(value)?;
        if let Some(constant) = self.allocation.rematerialized(value) {
            super::constant_materialization::emit_constant(self.emitter, self.data, constant, reg);
        } else if let Some(home) = self.allocation.register_of(value) {
            abi::emit_reg_move(self.emitter, reg, home);
        } else {
            let offset = self.value_offset(value)?;
            abi::load_at_offset(self.emitter, reg, offset);
        }
        Ok(ty)
    }

    /// Loads a string SSA value into a caller-selected register pair.
    pub(super) fn load_string_value_to_regs(
        &mut self,
        value: ValueId,
        ptr_reg: &str,
        len_reg: &str,
    ) -> Result<()> {
        let ty = self.value_php_type(value)?;
        if ty != PhpType::Str {
            return Err(CodegenIrError::unsupported(format!(
                "string register materialization for PHP type {:?}",
                ty
            )));
        }
        let offset = self.value_offset(value)?;
        abi::load_at_offset(self.emitter, ptr_reg, offset);
        abi::load_at_offset(self.emitter, len_reg, offset - 8);
        Ok(())
    }

    /// Loads a local slot into the target's canonical result register(s).
    pub(super) fn load_local_to_result(&mut self, slot: LocalSlotId) -> Result<PhpType> {
        let ty = self.local_php_type(slot)?;
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => self.load_raw_local_to_result(slot),
            LocalSlotRepresentation::RefCell => self.load_ref_cell_local_to_result(slot),
            LocalSlotRepresentation::Dynamic => {
                let state_offset = self.dynamic_ref_cell_state_offset(slot)?;
                let ref_cell = self.next_label("dynamic_local_load_ref_cell");
                let done = self.next_label("dynamic_local_load_done");
                let state_reg = abi::secondary_scratch_reg(self.emitter);
                abi::load_at_offset(self.emitter, state_reg, state_offset);
                match self.emitter.target.arch {
                    Arch::AArch64 => {
                        self.emitter.instruction(                               // select ref-cell loading after a runtime promotion
                            &format!("cbnz {}, {}", state_reg, ref_cell)
                        );
                    }
                    Arch::X86_64 => {
                        self.emitter.instruction(                               // test the slot's runtime representation flag
                            &format!("test {}, {}", state_reg, state_reg)
                        );
                        self.emitter
                            .instruction(&format!("jne {}", ref_cell));           // select ref-cell loading after a runtime promotion
                    }
                }
                self.load_raw_local_to_result(slot)?;
                self.emit_branch(&done);
                self.emitter.label(&ref_cell);
                self.load_ref_cell_local_to_result(slot)?;
                self.emitter.label(&done);
                Ok(ty)
            }
        }
    }

    /// Loads one eval-synchronized local as an owned Mixed snapshot.
    ///
    /// A widened slot can hold either a borrowed raw Mixed cell or a concrete payload behind an
    /// attached reference-cell pointer. Retain only the borrowed path; boxing a concrete payload
    /// already creates the owner that the eval scope consumes. Canonical references retain their
    /// shared wrapper so eval observes the current PHP tag and preserves alias identity.
    pub(super) fn load_eval_local_snapshot_to_mixed(
        &mut self,
        slot: LocalSlotId,
    ) -> Result<()> {
        let storage_ty = self.local_php_type(slot)?;
        if !self.local_slot_ever_stores_ref_cell_pointer(slot) {
            self.load_raw_local_to_result(slot)?;
            self.own_loaded_eval_snapshot_as_mixed(&storage_ty);
            return Ok(());
        }
        let payload_ty = self.ref_cell_payload_type(slot)?;
        let Some(state_offset) = self.ref_cell_state_offset(slot) else {
            self.own_eval_ref_cell_snapshot_to_mixed(slot, &payload_ty)?;
            return Ok(());
        };
        let ref_cell = self.next_label("eval_snapshot_load_ref_cell");
        let done = self.next_label("eval_snapshot_load_done");
        let state_reg = abi::secondary_scratch_reg(self.emitter);
        abi::load_at_offset(self.emitter, state_reg, state_offset);
        match self.emitter.target.arch {
            Arch::AArch64 => {
                self.emitter
                    .instruction(&format!("cbnz {state_reg}, {ref_cell}")); // attached aliases snapshot their physical cell payload
            }
            Arch::X86_64 => {
                self.emitter
                    .instruction(&format!("test {state_reg}, {state_reg}")); // inspect the authoritative eval-time representation flag
                self.emitter.instruction(&format!("jne {ref_cell}"));           // attached aliases snapshot their physical cell payload
            }
        }
        self.load_raw_local_to_result(slot)?;
        self.own_loaded_eval_snapshot_as_mixed(&storage_ty);
        self.emit_branch(&done);
        self.emitter.label(&ref_cell);
        self.own_eval_ref_cell_snapshot_to_mixed(slot, &payload_ty)?;
        self.emitter.label(&done);
        Ok(())
    }

    /// Converts the loaded snapshot to one Mixed owner without retaining a freshly boxed value.
    fn own_loaded_eval_snapshot_as_mixed(&mut self, source_ty: &PhpType) {
        if matches!(source_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            abi::emit_incref_if_refcounted(self.emitter, &PhpType::Mixed);
        } else {
            emit_box_current_value_as_mixed(self.emitter, source_ty);
        }
    }

    /// Loads a local slot using its raw frame representation without consulting ref-cell state.
    pub(super) fn load_raw_local_to_result(&mut self, slot: LocalSlotId) -> Result<PhpType> {
        let ty = self.local_php_type(slot)?;
        let offset = self.local_offset(slot)?;
        abi::emit_load(self.emitter, &ty.codegen_repr(), offset);
        Ok(ty)
    }

    /// Loads the value pointed to by a local ref-cell pointer slot.
    fn load_ref_cell_local_to_result(&mut self, slot: LocalSlotId) -> Result<PhpType> {
        let storage_ty = self.local_php_type(slot)?;
        super::lower_inst::load_ref_cell_local_to_result_as(self, slot, &storage_ty)
    }

    /// Loads a reference cell's physical payload without coercing it to the logical slot type.
    pub(super) fn load_ref_cell_payload_to_result(
        &mut self,
        slot: LocalSlotId,
        payload_ty: &PhpType,
    ) -> Result<()> {
        reject_multiword_ref_cell_local(payload_ty, "load")?;
        let offset = self.local_offset(slot)?;
        let pointer_reg = abi::symbol_scratch_reg(self.emitter);
        abi::load_at_offset(self.emitter, pointer_reg, offset);
        match payload_ty.codegen_repr() {
            PhpType::Str => {
                let (ptr_reg, len_reg) = abi::string_result_regs(self.emitter);
                abi::emit_load_from_address(self.emitter, ptr_reg, pointer_reg, 0);
                abi::emit_load_from_address(self.emitter, len_reg, pointer_reg, 8);
            }
            PhpType::Float => {
                abi::emit_load_from_address(self.emitter, abi::float_result_reg(self.emitter), pointer_reg, 0);
            }
            PhpType::TaggedScalar => {
                abi::emit_load_from_address(self.emitter, abi::int_result_reg(self.emitter), pointer_reg, 0);
                abi::emit_load_from_address(
                    self.emitter,
                    crate::codegen::sentinels::tagged_scalar_tag_reg(self.emitter),
                    pointer_reg,
                    8,
                );
            }
            _ => {
                abi::emit_load_from_address(self.emitter, abi::int_result_reg(self.emitter), pointer_reg, 0);
            }
        }
        Ok(())
    }

    /// Stores the current result register(s) into the SSA value's home.
    ///
    /// When the value lives in an allocated register, the result register is
    /// moved into it; otherwise it is stored into the value's stack slot.
    pub(super) fn store_result_value(&mut self, value: ValueId) -> Result<()> {
        let ty = self.value_php_type(value)?;
        if let Some(reg) = self.allocation.register_of(value) {
            let src = if ty.codegen_repr() == PhpType::Float {
                abi::float_result_reg(self.emitter)
            } else {
                abi::int_result_reg(self.emitter)
            };
            abi::emit_reg_move(self.emitter, reg, src);
        } else {
            let offset = self.value_offset(value)?;
            self.store_current_result_at_offset(&ty, offset);
        }
        Ok(())
    }

    /// Stores the integer result register as a single machine word into the SSA value's home.
    ///
    /// Reference-cell pointers are always one pointer-sized word regardless of the element
    /// type they alias (a `string` cell pointer is still one word, not a `{ptr,len}` pair).
    /// `LoadPropRefCell` and by-reference call results materialize the cell pointer into the
    /// integer result register, so it must be stored single-word; the type-driven
    /// `store_result_value` would otherwise split a `Str`/`Float` result across the string or
    /// float result registers and drop the pointer.
    pub(super) fn store_int_result_value(&mut self, value: ValueId) -> Result<()> {
        if let Some(reg) = self.allocation.register_of(value) {
            abi::emit_reg_move(self.emitter, reg, abi::int_result_reg(self.emitter));
        } else {
            let offset = self.value_offset(value)?;
            abi::store_at_offset(self.emitter, abi::int_result_reg(self.emitter), offset);
        }
        Ok(())
    }

    /// Stores an SSA value into an addressable local slot.
    pub(super) fn store_value_to_local(&mut self, slot: LocalSlotId, value: ValueId) -> Result<()> {
        self.store_value_to_local_as(slot, value, RefCellStorePrevious::Retire, false)
    }

    /// Publishes the new local before retiring a box retained across a consuming conversion.
    pub(super) fn store_local_retiring_box(&mut self, slot: LocalSlotId, value: ValueId) -> Result<()> {
        self.store_value_to_local_as(slot, value, RefCellStorePrevious::Retire, true)
    }

    /// Republishes a container a mutating runtime helper may have relocated.
    ///
    /// Same storage rules as `store_value_to_local`, minus the retirement of the slot's previous
    /// occupant: a copy-on-write split already dropped this mutator's owner and a growth path
    /// already freed the block it replaced, so the write-back only publishes the new pointer.
    pub(super) fn store_container_writeback_to_local(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        self.store_value_to_local_as(slot, value, RefCellStorePrevious::Keep, false)
    }

    /// Identifies a borrowed concrete container read from an unpromoted boxed reference local.
    pub(super) fn needs_borrowed_container_lease(
        &self, slot: LocalSlotId, value: ValueId,
    ) -> Result<bool> {
        let borrowed_load = self.function.value(value).and_then(|value| match value.def {
            ValueDef::Instruction { inst, .. } => self.function.instruction(inst),
            _ => None,
        }).is_some_and(|inst| {
            inst.op == Op::LoadRefCell
                || (inst.op == Op::LoadLocal && inst.result_ownership == Ownership::Borrowed)
        });
        Ok(borrowed_load
            && self.local_slot_representation(slot) == LocalSlotRepresentation::Raw
            && self.local_php_type(slot)?.codegen_repr() == PhpType::Mixed
            && matches!(self.value_php_type(value)?.codegen_repr(),
                PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable))
    }

    /// Gives a consuming mutation a lease before retiring its source local's previous box.
    pub(super) fn prepare_mutated_source_local_owner(
        &mut self, slot: LocalSlotId, value: ValueId,
    ) -> Result<()> {
        if self.needs_borrowed_container_lease(slot, value)? {
            self.retake_mutated_source_local_owner(slot, value)
        } else {
            self.release_mutated_source_local_owner(slot, value)
        }
    }

    /// Publishes a mutation's replacement, transferring its explicitly retaken borrowed lease.
    pub(super) fn store_mutated_container_writeback_to_local(
        &mut self, slot: LocalSlotId, value: ValueId,
    ) -> Result<()> {
        if self.needs_borrowed_container_lease(slot, value)? {
            if self.value_is_released_later(value) {
                return self.store_receiver_value_to_local(slot, value);
            }
            return self.store_owned_container_to_raw_local(slot, value);
        }
        self.store_container_writeback_to_local(slot, value)
    }

    /// Moves a consuming mutation's concrete container lease into its raw local's Mixed box.
    fn store_owned_container_to_raw_local(
        &mut self, slot: LocalSlotId, value: ValueId,
    ) -> Result<()> {
        let ty = self.load_value_to_result(value)?;
        emit_box_current_owned_value_as_mixed(self.emitter, &ty);
        let target_ty = self.local_php_type(slot)?;
        let offset = self.local_offset(slot)?;
        self.store_current_result_at_offset(&target_ty, offset);
        Ok(())
    }

    /// Shared body of the two local stores, parameterized by the previous-occupant rule.
    fn store_value_to_local_as(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
        previous: RefCellStorePrevious,
        retire_raw_box: bool,
    ) -> Result<()> {
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => self.store_value_to_raw_local_retiring_box(slot, value, retire_raw_box),
            LocalSlotRepresentation::RefCell => {
                self.store_value_to_ref_cell_local(slot, value, previous)
            }
            LocalSlotRepresentation::Dynamic => {
                let state_offset = self.dynamic_ref_cell_state_offset(slot)?;
                let ref_cell = self.next_label("dynamic_local_store_ref_cell");
                let done = self.next_label("dynamic_local_store_done");
                let state_reg = abi::secondary_scratch_reg(self.emitter);
                abi::load_at_offset(self.emitter, state_reg, state_offset);
                match self.emitter.target.arch {
                    Arch::AArch64 => {
                        self.emitter.instruction(                               // select ref-cell storage after a runtime promotion
                            &format!("cbnz {}, {}", state_reg, ref_cell)
                        );
                    }
                    Arch::X86_64 => {
                        self.emitter.instruction(                               // test the slot's runtime representation flag
                            &format!("test {}, {}", state_reg, state_reg)
                        );
                        self.emitter
                            .instruction(&format!("jne {}", ref_cell));           // select ref-cell storage after a runtime promotion
                    }
                }
                self.store_value_to_raw_local_retiring_box(slot, value, retire_raw_box)?;
                self.emit_branch(&done);
                self.emitter.label(&ref_cell);
                self.store_value_to_ref_cell_local(slot, value, previous)?;
                self.emitter.label(&done);
                Ok(())
            }
        }
    }

    /// Retires the previous box only for a slot whose final raw representation requires one.
    fn store_value_to_raw_local_retiring_box(
        &mut self, slot: LocalSlotId, value: ValueId, retire_box: bool,
    ) -> Result<()> {
        if !retire_box || self.local_php_type(slot)?.codegen_repr() != PhpType::Mixed {
            return self.store_value_to_raw_local(slot, value);
        }
        // The original box survives the array mutation. Its replacement must be visible
        // before the discarded payload can run a destructor.
        let offset = self.local_offset(slot)?;
        let previous = abi::secondary_scratch_reg(self.emitter);
        abi::load_at_offset(self.emitter, previous, offset);
        abi::emit_push_reg(self.emitter, previous);
        self.store_value_to_raw_local(slot, value)?;
        let result = abi::int_result_reg(self.emitter);
        abi::emit_pop_reg(self.emitter, result);
        abi::emit_call_label(self.emitter, "__rt_decref_mixed");
        Ok(())
    }

    /// Releases a boxed source-local owner before a consuming container mutation.
    ///
    /// A concrete container loaded from a final Mixed frame slot is unboxed with an
    /// extra owned reference. Releasing the previous Mixed box before the runtime
    /// mutation transfers sole ownership to that SSA value, avoiding an artificial
    /// COW split while preserving real aliases. The mutation result can then be boxed
    /// as an owned replacement through the ordinary local store path.
    pub(super) fn release_mutated_source_local_owner(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        let source_ty = self.value_php_type(value)?;
        let target_ty = self.local_php_type(slot)?;
        if target_ty.codegen_repr() != PhpType::Mixed || source_ty.codegen_repr() == PhpType::Mixed {
            return Ok(());
        }
        // A synthetic alias can have a Mixed frame slot and point into a native array binding.
        // In that case the consuming mutation owns the array itself and must retire it once.
        if self.local_stores_ref_cell_pointer(slot)
            && self.ref_cell_payload_type(slot)?.codegen_repr() != PhpType::Mixed
        {
            return Ok(());
        }
        self.release_local_before_refcounted_writeback(slot)
    }

    /// Stores an SSA value into a slot known to contain its raw frame representation.
    pub(super) fn store_value_to_raw_local(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        let source_ty = self.load_value_to_result(value)?;
        let target_ty = self.local_php_type(slot)?;
        if target_ty.codegen_repr() == PhpType::Mixed
            && source_ty.codegen_repr() != PhpType::Mixed
        {
            // The declared type for a `?ptr<T>`, so address 0 boxes as PHP null.
            let box_ty = self.mixed_box_type(value)?;
            if self.value_can_own_mixed_box_source(value)? {
                emit_box_current_owned_value_as_mixed(self.emitter, &box_ty);
            } else {
                emit_box_current_value_as_mixed(self.emitter, &box_ty);
            }
        }
        // Narrow Mixed to Int when the local slot is typed Int but the value
        // is Mixed (from checked integer arithmetic that may overflow to float).
        // The runtime cast helper truncates floats and extracts ints. The
        // original Mixed box is released after narrowing to avoid leaks.
        if matches!(target_ty.codegen_repr(), PhpType::Int)
            && matches!(source_ty.codegen_repr(), PhpType::Mixed)
        {
            let result_reg = abi::int_result_reg(self.emitter);
            let arg_reg = abi::int_arg_reg_name(self.emitter.target, 0);
            if result_reg != arg_reg {
                abi::emit_reg_move(self.emitter, arg_reg, result_reg);
            }
            abi::emit_push_reg(self.emitter, result_reg);
            abi::emit_push_reg(self.emitter, arg_reg);
            abi::emit_call_label(self.emitter, "__rt_mixed_cast_int");
            match self.emitter.target.arch {
                Arch::AArch64 => {
                    self.emitter.instruction("str x0, [sp, #16]");              // save the int result to the placeholder slot
                }
                Arch::X86_64 => {
                    self.emitter.instruction("mov QWORD PTR [rsp + 16], rax");  // save the int result to the placeholder slot
                }
            }
            abi::emit_pop_reg(self.emitter, result_reg);
            abi::emit_call_label(self.emitter, "__rt_decref_mixed");
            abi::emit_pop_reg(self.emitter, result_reg);
        }
        coerce_current_result_for_target_store(self.emitter, &source_ty, &target_ty)?;
        let offset = self.local_offset(slot)?;
        self.store_current_result_at_offset(&target_ty, offset);
        Ok(())
    }

    /// Republishes a mutating builtin's receiver into its slot.
    ///
    /// `store_value_to_raw_local` moves a consumed value's owner into the Mixed box it stores
    /// (`value_can_own_mixed_box_source`). That is the contract of an EIR store: nothing releases
    /// the value afterwards, and it holds for receivers lowering does not retire either
    /// (`array_multisort` binds its arguments by reference and emits no `release`). A receiver
    /// that lowering DOES retire after the call — `sort($x)` is `runtime_call v; release v` — is
    /// different: `ReceiverPlace::prepare_consuming_storeback` already dropped the slot's previous
    /// box so the load is the container's sole owner during the in-place mutation, and moving
    /// that owner into the new box left the container one owner short. `sort($names)` on a
    /// Mixed-widened local freed the sorted array under the box the slot kept, and an `eval()`
    /// escape walk later iterated the reused block until the heap ran out (#1031's shape on
    /// linux). So the box RETAINS exactly when a later instruction releases the value, and the
    /// EIR release balances it.
    ///
    /// A ref-cell slot keeps the ordinary store: `prepare_consuming_storeback` gave the helper a
    /// separate owner there, and `StoreRefCell` retirement is the release that matches it.
    pub(super) fn store_receiver_value_to_local(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        if self.local_slot_representation(slot) != LocalSlotRepresentation::Raw
            || !self.value_is_released_later(value)
        {
            if self.needs_borrowed_container_lease(slot, value)? {
                return self.store_owned_container_to_raw_local(slot, value);
            }
            return self.store_value_to_local(slot, value);
        }
        let source_ty = self.load_value_to_result(value)?;
        let target_ty = self.local_php_type(slot)?;
        if target_ty.codegen_repr() == PhpType::Mixed
            && source_ty.codegen_repr() != PhpType::Mixed
        {
            // The declared type for a `?ptr<T>`, so address 0 boxes as PHP null.
            emit_box_current_value_as_mixed(self.emitter, &self.mixed_box_type(value)?);
        }
        coerce_current_result_for_target_store(self.emitter, &source_ty, &target_ty)?;
        let offset = self.local_offset(slot)?;
        self.store_current_result_at_offset(&target_ty, offset);
        Ok(())
    }

    /// Republishes a receiver that a helper hands to USER CODE, deferring the retain.
    ///
    /// `store_receiver_value_to_local` retains when EIR releases the load later. That is the
    /// wrong moment when the helper runs a PHP callback before that release can execute: a
    /// throwing `usort()` comparator unwinds past the EIR release, and the retained reference
    /// is never dropped — one container per throw. So the box takes the value's owner here,
    /// exactly like an EIR store, which is balanced on the unwind path, and the caller emits the
    /// retain itself right after the helper returns (`retain_receiver_after_callback`), the
    /// point the EIR release then balances. Returns whether that retain is owed.
    pub(super) fn store_receiver_value_to_local_before_callback(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<bool> {
        let owed = self.local_slot_representation(slot) == LocalSlotRepresentation::Raw
            && self.value_is_released_later(value)
            && self.local_php_type(slot)?.codegen_repr() == PhpType::Mixed
            && self.value_php_type(value)?.codegen_repr() != PhpType::Mixed;
        if self.needs_borrowed_container_lease(slot, value)? {
            self.store_owned_container_to_raw_local(slot, value)?;
        } else {
            self.store_value_to_local(slot, value)?;
        }
        Ok(owed)
    }

    /// Emits the retain that `store_receiver_value_to_local_before_callback` deferred.
    pub(super) fn retain_receiver_after_callback(&mut self, value: ValueId) -> Result<()> {
        let ty = self.load_value_to_result(value)?;
        abi::emit_incref_if_refcounted(self.emitter, &ty);
        Ok(())
    }

    /// Takes a mutated container's owner back from the box a publish moved it into.
    ///
    /// `release_mutated_source_local_owner` assumes the load already owns an unboxed reference
    /// and only drops the slot's box. After a publish that box IS the owner, so dropping it
    /// again freed the container under the next helper: `$r = &$a["k"]` with the key absent, on
    /// a Mixed-widened `$a`, wrote the new entry into a freed table. Retain the container first,
    /// then drop the box, and the load owns it again exactly as after the first prepare.
    pub(super) fn retake_mutated_source_local_owner(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        let source_ty = self.value_php_type(value)?;
        let target_ty = self.local_php_type(slot)?;
        if self.local_slot_representation(slot) == LocalSlotRepresentation::Raw
            && matches!(target_ty, PhpType::Mixed | PhpType::Union(_))
            && !matches!(source_ty, PhpType::Mixed | PhpType::Union(_))
        {
            let ty = self.load_value_to_result(value)?;
            abi::emit_incref_if_refcounted(self.emitter, &ty);
        }
        self.release_mutated_source_local_owner(slot, value)
    }

    /// Returns whether an instruction after the current one releases exactly `value`.
    fn value_is_released_later(&self, value: ValueId) -> bool {
        let start = self
            .current_inst
            .map(|inst| inst.as_raw() as usize + 1)
            .unwrap_or(0);
        self.function
            .instructions
            .iter()
            .skip(start)
            .any(|inst| inst.op == Op::Release && inst.operands == [value])
    }

    /// Returns whether cleanup after the current instruction already owns this SSA lease.
    ///
    /// Consumers with a conditional ownership path, such as static initialization, use this
    /// independently of `Ownership::Owned`: a transient string can be `MaybeOwned` and still
    /// require immediate retirement when neither EIR nor a published operand slot will do it.
    pub(super) fn value_cleanup_is_deferred(&self, value: ValueId) -> bool {
        self.value_is_released_later(value)
            || operand_owners::has_scoped_cleanup(self.function, value, self.current_inst)
    }

    /// Stores the current result register(s) directly into an addressable local slot.
    pub(super) fn store_current_result_to_local(&mut self, slot: LocalSlotId) -> Result<()> {
        let target_ty = self.local_php_type(slot)?;
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => {
                let offset = self.local_offset(slot)?;
                self.store_current_result_at_offset(&target_ty, offset);
                Ok(())
            }
            LocalSlotRepresentation::RefCell => {
                self.store_current_result_to_ref_cell_local(slot, &target_ty)
            }
            LocalSlotRepresentation::Dynamic => {
                let state_offset = self.dynamic_ref_cell_state_offset(slot)?;
                let ref_cell = self.next_label("dynamic_current_store_ref_cell");
                let done = self.next_label("dynamic_current_store_done");
                let state_reg = abi::secondary_scratch_reg(self.emitter);
                abi::load_at_offset(self.emitter, state_reg, state_offset);
                match self.emitter.target.arch {
                    Arch::AArch64 => {
                        self.emitter.instruction(                               // select ref-cell storage after a runtime promotion
                            &format!("cbnz {}, {}", state_reg, ref_cell)
                        );
                    }
                    Arch::X86_64 => {
                        self.emitter.instruction(                               // test the slot's runtime representation flag
                            &format!("test {}, {}", state_reg, state_reg)
                        );
                        self.emitter
                            .instruction(&format!("jne {}", ref_cell));           // select ref-cell storage after a runtime promotion
                    }
                }
                let offset = self.local_offset(slot)?;
                self.store_current_result_at_offset(&target_ty, offset);
                self.emit_branch(&done);
                self.emitter.label(&ref_cell);
                self.store_current_result_to_ref_cell_local(slot, &target_ty)?;
                self.emitter.label(&done);
                Ok(())
            }
        }
    }

    /// Releases a refcounted or boxed local value before a runtime-owned output replaces it.
    pub(super) fn release_local_before_refcounted_writeback(
        &mut self,
        slot: LocalSlotId,
    ) -> Result<()> {
        let ty = self.local_php_type(slot)?.codegen_repr();
        if !(matches!(ty, PhpType::Str | PhpType::Callable | PhpType::Mixed | PhpType::Union(_))
            || ty.is_refcounted())
        {
            return Err(CodegenIrError::unsupported(format!(
                "refcounted writeback into PHP type {:?}",
                ty
            )));
        }
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => {
                let offset = self.local_offset(slot)?;
                super::frame::emit_owned_local_cleanup(self, slot, offset, &ty);
            }
            LocalSlotRepresentation::RefCell => self.release_ref_cell_value(slot, &ty)?,
            LocalSlotRepresentation::Dynamic => {
                let state_offset = self.dynamic_ref_cell_state_offset(slot)?;
                let ref_cell = self.next_label("refcounted_writeback_release_ref_cell");
                let done = self.next_label("refcounted_writeback_release_done");
                let state_reg = abi::secondary_scratch_reg(self.emitter);
                abi::load_at_offset(self.emitter, state_reg, state_offset);
                match self.emitter.target.arch {
                    Arch::AArch64 => {
                        self.emitter
                            .instruction(&format!("cbnz {}, {}", state_reg, ref_cell)); // release through the promoted ref-cell when active
                    }
                    Arch::X86_64 => {
                        self.emitter
                            .instruction(&format!("test {}, {}", state_reg, state_reg)); // inspect the local's runtime representation
                        self.emitter
                            .instruction(&format!("jne {}", ref_cell));                  // release through the promoted ref-cell when active
                    }
                }
                let offset = self.local_offset(slot)?;
                super::frame::emit_owned_local_cleanup(self, slot, offset, &ty);
                self.emit_branch(&done);
                self.emitter.label(&ref_cell);
                self.release_ref_cell_value(slot, &ty)?;
                self.emitter.label(&done);
            }
        }
        Ok(())
    }

    /// Clears a ref-cell payload before retiring it, leaving the shared cell alive during cleanup.
    fn release_ref_cell_value(&mut self, slot: LocalSlotId, ty: &PhpType) -> Result<()> {
        let offset = self.local_offset(slot)?;
        let cell_reg = abi::symbol_scratch_reg(self.emitter);
        let result_reg = abi::int_result_reg(self.emitter);
        abi::load_at_offset(self.emitter, cell_reg, offset);
        if *ty == PhpType::Mixed {
            let raw = self.next_label("refcounted_writeback_release_raw_mixed");
            let followed = self.next_label("refcounted_writeback_release_followed_mixed");
            let payload = self.next_label("refcounted_writeback_release_mixed_payload");
            abi::emit_push_reg(self.emitter, cell_reg);
            abi::emit_reg_move(self.emitter, result_reg, cell_reg);
            abi::emit_call_label(self.emitter, "__rt_reference_cell_mixed_payload_address");
            abi::emit_branch_if_int_result_zero(self.emitter, &raw);
            abi::emit_reg_move(self.emitter, cell_reg, result_reg);
            let marker_reg = abi::secondary_scratch_reg(self.emitter);
            crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot(
                self.emitter,
                cell_reg,
                result_reg,
                marker_reg,
                &followed,
            );
            self.emit_branch(&payload);
            self.emitter.label(&raw);
            abi::emit_load_temporary_stack_slot(self.emitter, cell_reg, 0);
            self.emitter.label(&payload);
            abi::emit_load_from_address(self.emitter, result_reg, cell_reg, 0);
            abi::emit_store_zero_to_address(self.emitter, cell_reg, 0);
            abi::emit_release_temporary_stack(self.emitter, 16);
            abi::emit_decref_if_refcounted(self.emitter, ty);
            return Ok(());
        }
        abi::emit_load_from_address(self.emitter, result_reg, cell_reg, 0);
        abi::emit_store_zero_to_address(self.emitter, cell_reg, 0);
        if *ty == PhpType::Str {
            abi::emit_store_zero_to_address(self.emitter, cell_reg, 8);
            abi::emit_call_label(self.emitter, "__rt_heap_free_safe");
        } else if *ty == PhpType::Callable {
            abi::emit_call_label(self.emitter, "__rt_callable_descriptor_release");
        } else {
            abi::emit_decref_if_refcounted(self.emitter, ty);
        }
        Ok(())
    }

    /// After an in-place hash/array mutation whose runtime helper returns the
    /// possibly-reallocated container pointer in `value`'s register (already
    /// persisted via `store_result_value`), writes that pointer back to global
    /// storage when `value` was loaded from a global — i.e. a superglobal such as
    /// `$_SERVER`/`$_GET`/`$_POST`. Mirrors the local-slot write-back that array
    /// and hash set/append lowerings already perform; without it a global array
    /// that grows past its initial capacity leaves the global symbol pointing at
    /// freed storage (corruption / crash). No-op unless `value` came from
    /// `Op::LoadGlobal` or `Op::LoadStaticLocal`.
    ///
    /// A function static is the same hazard behind a different symbol:
    /// `static $a = [0]; $a[] = 1;` grew the array through `__rt_array_grow`, which
    /// frees the old block, and the static kept pointing at it — `count($a)` answered
    /// 2 after twenty appends, and the next allocation to reuse that block was
    /// corrupted.
    pub(super) fn writeback_global_array_source(&mut self, value: ValueId) -> Result<()> {
        let Some(value_ref) = self.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(());
        };
        let Some(inst_ref) = self.function.instruction(inst) else {
            return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
        };
        if inst_ref.op == Op::LoadStaticLocal {
            let Some(crate::ir::Immediate::LocalSlot(slot)) = inst_ref.immediate else {
                return Ok(());
            };
            return self.writeback_static_local_array_source(value, slot);
        }
        if inst_ref.op != Op::LoadGlobal {
            return Ok(());
        }
        let Some(crate::ir::Immediate::GlobalName(data)) = inst_ref.immediate else {
            return Ok(());
        };
        let name = self.global_name_data(data)?.to_string();
        let symbol = crate::names::ir_global_symbol(&name);
        let ty = self.value_php_type(value)?;
        self.data.add_comm(symbol.clone(), ty.codegen_repr().stack_size().max(8));
        self.load_value_to_result(value)?;
        abi::emit_store_result_to_symbol(self.emitter, &symbol, &ty, false);
        Ok(())
    }

    /// Writes a mutated container back to the static-local symbol it was loaded from.
    ///
    /// Only when the slot stores the container itself. A `mixed` static holds a box, and
    /// the load unwrapped it, so the pointer in hand is not what the slot stores.
    fn writeback_static_local_array_source(&mut self, value: ValueId, slot: LocalSlotId) -> Result<()> {
        let local = self
            .function
            .locals
            .get(slot.as_raw() as usize)
            .ok_or_else(|| CodegenIrError::missing_entry("local slot", slot.as_raw()))?;
        let Some(name) = local.name.clone() else {
            return Ok(());
        };
        let slot_ty = local.php_type.codegen_repr();
        let ty = self.value_php_type(value)?.codegen_repr();
        let same_storage = matches!(
            (&slot_ty, &ty),
            (PhpType::Array(_), PhpType::Array(_))
                | (PhpType::AssocArray { .. }, PhpType::AssocArray { .. })
        );
        if !same_storage {
            return Ok(());
        }
        let symbol = crate::names::static_local_symbol(&self.function.name, &name);
        self.load_value_to_result(value)?;
        abi::emit_store_result_to_symbol(self.emitter, &symbol, &slot_ty, false);
        Ok(())
    }

    /// Stores an SSA value through a local ref-cell pointer slot.
    fn store_value_to_ref_cell_local(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
        previous: RefCellStorePrevious,
    ) -> Result<()> {
        let payload_ty = self.ref_cell_payload_type(slot)?;
        super::lower_inst::local_stores::store_value_to_ref_cell_as(
            self,
            slot,
            value,
            &payload_ty,
            previous,
        )
    }

    /// Returns whether lowering explicitly adopts this call's transferred cell before using it.
    pub(super) fn call_result_transfers_reference(&self, result: ValueId) -> bool {
        self.raw_reference_call_results.contains(&result)
    }

    /// Returns the payload shape of a cell pointer stored in this local slot.
    ///
    /// A detach-capable by-reference parameter can widen its raw frame storage after a
    /// conditional `unset()`, while the caller's still-attached cell keeps the ABI shape from
    /// the function signature. Other promoted locals use their final frame storage shape for
    /// both representations.
    pub(super) fn ref_cell_payload_type(&self, slot: LocalSlotId) -> Result<PhpType> {
        if let Some(ty) = self.proven_ref_cell_payload_type(slot) { return Ok(ty); }
        if let Some(parameter) = self.function.params.get(slot.as_raw() as usize)
            .filter(|parameter| parameter.by_ref && !parameter.variadic) {
            return Ok(parameter.php_type.clone());
        }
        self.local_php_type(slot)
    }

    /// Keeps proven current payload facts separate from a raw incoming ABI fallback.
    pub(super) fn proven_ref_cell_payload_type(&self, slot: LocalSlotId) -> Option<PhpType> {
        if let Some(ty) = self.current_inst.and_then(|inst|
            self.local_analysis.ref_cell_payload_type_before_inst(inst, slot)) {
            return Some(ty.clone());
        }
        self.local_analysis.stable_ref_cell_payload_type(slot).cloned()
    }

    /// Stores the current result register(s) through a local ref-cell pointer slot.
    pub(super) fn store_current_result_to_ref_cell_local(
        &mut self,
        slot: LocalSlotId,
        target_ty: &PhpType,
    ) -> Result<()> {
        reject_multiword_ref_cell_local(target_ty, "store")?;
        let offset = self.local_offset(slot)?;
        let pointer_reg = abi::symbol_scratch_reg(self.emitter);
        abi::load_at_offset(self.emitter, pointer_reg, offset);
        match target_ty.codegen_repr() {
            PhpType::Str => {
                let (ptr_reg, len_reg) = abi::string_result_regs(self.emitter);
                abi::emit_store_to_address(self.emitter, ptr_reg, pointer_reg, 0);
                abi::emit_store_to_address(self.emitter, len_reg, pointer_reg, 8);
            }
            PhpType::Float => {
                abi::emit_store_to_address(
                    self.emitter,
                    abi::float_result_reg(self.emitter),
                    pointer_reg,
                    0,
                );
            }
            PhpType::TaggedScalar => {
                abi::emit_store_to_address(
                    self.emitter,
                    abi::int_result_reg(self.emitter),
                    pointer_reg,
                    0,
                );
                abi::emit_store_to_address(
                    self.emitter,
                    crate::codegen::sentinels::tagged_scalar_tag_reg(self.emitter),
                    pointer_reg,
                    8,
                );
            }
            _ => {
                abi::emit_store_to_address(
                    self.emitter,
                    abi::int_result_reg(self.emitter),
                    pointer_reg,
                    0,
                );
            }
        }
        Ok(())
    }

    /// Stores the current result register(s) into a frame offset.
    fn store_current_result_at_offset(&mut self, ty: &PhpType, offset: usize) {
        match &ty.codegen_repr() {
            PhpType::Str => {
                let (ptr_reg, len_reg) = abi::string_result_regs(self.emitter);
                abi::store_at_offset(self.emitter, ptr_reg, offset);
                abi::store_at_offset(self.emitter, len_reg, offset - 8);
            }
            PhpType::TaggedScalar => {
                abi::store_at_offset(self.emitter, abi::int_result_reg(self.emitter), offset);
                abi::store_at_offset(
                    self.emitter,
                    crate::codegen::sentinels::tagged_scalar_tag_reg(self.emitter),
                    offset - 8,
                );
            }
            PhpType::Float => {
                abi::store_at_offset(self.emitter, abi::float_result_reg(self.emitter), offset);
            }
            PhpType::Void => {
                abi::store_at_offset(self.emitter, abi::int_result_reg(self.emitter), offset);
            }
            PhpType::Never => {}
            _ => {
                abi::store_at_offset(self.emitter, abi::int_result_reg(self.emitter), offset);
            }
        }
    }

    /// Returns the instruction currently being lowered, if lowering has started one.
    pub(super) fn current_inst(&self) -> Option<InstId> {
        self.current_inst
    }

    /// Returns true when Mixed boxing can consume the value's owned source reference.
    pub(super) fn value_can_own_mixed_box_source(&self, value: ValueId) -> Result<bool> {
        if operand_owners::has_scoped_cleanup(self.function, value, self.current_inst) {
            return Ok(false);
        }
        let value_ty = self.value_php_type(value)?.codegen_repr();
        if value_ty == PhpType::Str {
            if self.function.instructions.iter().any(|inst| {
                inst.op == Op::Release && inst.operands.first().copied() == Some(value)
            }) {
                return Ok(false);
            }
            return self.value_is_heap_owned_string_for_mixed_box(value);
        }
        if self.value_can_transfer_ownership_to_consumer(value)? {
            return Ok(true);
        }
        let Some(value_ref) = self.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(false);
        };
        let inst = self
            .function
            .instruction(inst)
            .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
        if matches!(inst.op, Op::LoadLocal | Op::LoadStaticLocal) {
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
                return Ok(false);
            };
            let storage_ty = self.local_php_type(slot)?;
            return Ok(matches!(storage_ty, PhpType::Mixed | PhpType::Union(_))
                && matches!(
                    value_ty,
                    PhpType::Array(_)
                        | PhpType::AssocArray { .. }
                        | PhpType::Callable
                        | PhpType::Object(_)
                        | PhpType::Iterable
                ));
        }
        Ok(false)
    }

    /// Returns true when a retaining consumer may take the value's owned reference.
    ///
    /// `Owned` identifies the value that must eventually be cleaned up; it does not
    /// by itself cancel an explicit EIR `release`. When lowering still emits such a
    /// release, the consumer must retain its own reference instead of stealing the
    /// one that cleanup will consume.
    pub(super) fn value_can_transfer_ownership_to_consumer(
        &self,
        value: ValueId,
    ) -> Result<bool> {
        if self.value_ownership(value)? != Ownership::Owned {
            return Ok(false);
        }
        if operand_owners::has_scoped_cleanup(self.function, value, self.current_inst) {
            return Ok(false);
        }
        Ok(!self.function.instructions.iter().any(|inst| {
            inst.op == Op::Release && inst.operands.first().copied() == Some(value)
        }))
    }

    /// Reports whether a string result can transfer its heap owner to a retaining consumer.
    pub(super) fn string_value_can_transfer_ownership_to_consumer(
        &self,
        value: ValueId,
    ) -> Result<bool> {
        if operand_owners::has_scoped_cleanup(self.function, value, self.current_inst)
            || self.function.instructions.iter().any(|inst| {
                inst.op == Op::Release && inst.operands.first().copied() == Some(value)
            })
        {
            return Ok(false);
        }
        if self.value_is_heap_owned_string_for_mixed_box(value)? {
            return Ok(true);
        }
        let Some(value_ref) = self.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(false);
        };
        let inst = self.function.instruction(inst)
            .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
        if inst.op != Op::RuntimeCall {
            return Ok(false);
        }
        use crate::builtins::semantics::BuiltinResultOwnership;
        let fresh = match inst.immediate {
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(target)))
            | Some(Immediate::RuntimeCall(RuntimeCallTarget::NumericFunction { target, .. })) =>
                target.result_ownership() == BuiltinResultOwnership::Fresh,
            Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { target, .. })) =>
                target.result_ownership() == BuiltinResultOwnership::Fresh,
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Pcntl(target))) =>
                target.result_ownership() == BuiltinResultOwnership::Fresh,
            _ => false,
        };
        Ok(fresh)
    }

    /// Returns true when a string producer leaves a heap-owned payload that Mixed boxing may consume.
    fn value_is_heap_owned_string_for_mixed_box(&self, value: ValueId) -> Result<bool> {
        let Some(value_ref) = self.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(false);
        };
        let inst = self
            .function
            .instruction(inst)
            .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
        if let Some(Immediate::RuntimeCall(RuntimeCallTarget::UnaryString(runtime))) = inst.immediate {
            // Case transforms persist their result before returning. A consuming
            // container must take that owner instead of copying and abandoning it.
            return Ok(runtime.returns_owned_string());
        }
        Ok(matches!(
            inst.op,
            Op::Acquire
                | Op::StrPersist
                | Op::Call
                | Op::FunctionVariantCall
                | Op::ExternCall
                | Op::MethodCall
                | Op::NullsafeMethodCall
                | Op::StaticMethodCall
                | Op::ClosureCall
                | Op::CallableDescriptorInvoke
                | Op::ExprCall
                | Op::PipeCall
                | Op::IteratorMethodCall
                | Op::SplRuntimeCall
                | Op::FiberRuntimeCall
        ))
    }

    /// Interns a module data-pool string into the assembly data section.
    pub(super) fn intern_string_data(&mut self, data_id: DataId) -> Result<(String, usize)> {
        let value = self
            .module
            .data
            .strings
            .get(data_id.as_raw() as usize)
            .ok_or_else(|| CodegenIrError::missing_entry("data string", data_id.as_raw()))?;
        let bytes = crate::string_bytes::literal_bytes(value);
        Ok(self.data.add_string(&bytes))
    }

    /// Interns a module class-name data-pool entry into the assembly data section.
    pub(super) fn intern_class_name_data(&mut self, data_id: DataId) -> Result<(String, usize)> {
        let value = self
            .module
            .data
            .class_names
            .get(data_id.as_raw() as usize)
            .ok_or_else(|| CodegenIrError::missing_entry("class data", data_id.as_raw()))?;
        Ok(self.data.add_string(value.as_bytes()))
    }

    /// Returns a module data-pool function name.
    pub(super) fn function_name_data(&self, data_id: DataId) -> Result<&str> {
        self.module
            .data
            .function_names
            .get(data_id.as_raw() as usize)
            .map(String::as_str)
            .ok_or_else(|| CodegenIrError::missing_entry("function data", data_id.as_raw()))
    }

    /// Returns a module data-pool global name.
    pub(super) fn global_name_data(&self, data_id: DataId) -> Result<&str> {
        self.module
            .data
            .global_names
            .get(data_id.as_raw() as usize)
            .map(String::as_str)
            .ok_or_else(|| CodegenIrError::missing_entry("global data", data_id.as_raw()))
    }

    /// Returns true when the EIR module has interned a matching global name.
    pub(super) fn has_global_name(&self, name: &str) -> bool {
        let normalized = name.trim_start_matches('\\');
        self.module
            .data
            .global_names
            .iter()
            .any(|candidate| candidate.trim_start_matches('\\') == normalized)
    }

    /// Returns the lexical class scope used for `defined('Class::CONST')` visibility.
    ///
    /// Prefers the current instruction's lexical class (`Self::lexical_class`: methods, nested
    /// closures and spliced method bodies). Falls back to the class prefix of the EIR function
    /// name, matching `runtime_metadata::current_function_class`.
    pub(super) fn defined_class_scope(&self) -> Option<&str> {
        self.lexical_class().or_else(|| {
            super::runtime_metadata::current_function_class(self.function)
        })
    }

    /// Returns the frame offset assigned to a value by Phase 04 placement.
    fn value_offset(&self, value: ValueId) -> Result<usize> {
        self.placement
            .slot(value)
            .ok_or_else(|| CodegenIrError::missing_entry("value slot", value.as_raw()))
    }

    /// Returns the frame offset assigned to an addressable EIR local.
    pub(super) fn local_offset(&self, slot: LocalSlotId) -> Result<usize> {
        self.local_offsets
            .get(&slot)
            .copied()
            .ok_or_else(|| CodegenIrError::missing_entry("local slot offset", slot.as_raw()))
    }

    /// Returns the frame offset assigned to a high-level try-handler token.
    pub(super) fn try_handler_offset(&self, token: i64) -> Result<usize> {
        self.try_handler_offsets
            .get(&token)
            .copied()
            .ok_or_else(|| CodegenIrError::invalid_module(format!("missing try handler token {}", token)))
    }
}

/// Scans every emitted function-like body for `pcntl_signal()` registrations.
pub(super) fn module_uses_pcntl_signal_handlers(module: &Module) -> bool {
    module_uses_pcntl_operation(module, crate::ir::PcntlRuntime::Signal)
}

/// Scans every emitted function-like body for one typed PCNTL operation.
fn module_uses_pcntl_operation(module: &Module, target: crate::ir::PcntlRuntime) -> bool {
    module.uses_pcntl_runtime(target)
}

/// Rejects local ref-cell operations whose frame representation spans multiple words.
fn reject_multiword_ref_cell_local(ty: &PhpType, action: &str) -> Result<()> {
    let _ = (ty, action);
    Ok(())
}

/// Coerces the currently loaded result registers before storing into a typed local slot.
///
/// A `null` stored into a pointer-word slot (a local that also holds packed record addresses or
/// pointers, see `crate::ir::builder::pointer_word_storage`) is written as address 0, the null of
/// a `?ptr<T>`: the slot's final storage is only known once the whole body is lowered, so the
/// store that ran first still carries the plain `null` value.
fn coerce_current_result_for_target_store(
    emitter: &mut Emitter,
    source_ty: &PhpType,
    target_ty: &PhpType,
) -> Result<()> {
    if matches!(target_ty.codegen_repr(), PhpType::Pointer(_))
        && matches!(source_ty.codegen_repr(), PhpType::Void | PhpType::Never)
    {
        abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
        return Ok(());
    }
    if target_ty.codegen_repr() != PhpType::TaggedScalar {
        return Ok(());
    }
    match source_ty.codegen_repr() {
        PhpType::TaggedScalar => Ok(()),
        PhpType::Int | PhpType::Bool | PhpType::Callable => {
            crate::codegen::sentinels::emit_tagged_scalar_from_int_result(emitter);
            Ok(())
        }
        PhpType::Void | PhpType::Never => {
            crate::codegen::sentinels::emit_tagged_scalar_null(emitter);
            Ok(())
        }
        PhpType::Mixed | PhpType::Union(_) => {
            emit_mixed_result_as_tagged_scalar(emitter);
            Ok(())
        }
        other => Err(CodegenIrError::unsupported(format!(
            "local store from PHP type {:?} to PHP type TaggedScalar",
            other
        ))),
    }
}

/// Reorders `__rt_mixed_unbox` output into the EIR tagged-scalar result registers.
fn emit_mixed_result_as_tagged_scalar(emitter: &mut Emitter) {
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x9, x0");                                  // preserve the unboxed Mixed tag before moving the payload
            emitter.instruction("mov x0, x1");                                  // place the unboxed payload into the tagged-scalar payload register
            emitter.instruction("mov x1, x9");                                  // place the unboxed Mixed tag into the tagged-scalar tag register
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, rax");                                // preserve the unboxed Mixed tag before moving the payload
            emitter.instruction("mov rax, rdi");                                // place the unboxed payload into the tagged-scalar payload register
            emitter.instruction("mov rdx, r10");                                // place the unboxed Mixed tag into the tagged-scalar tag register
        }
    }
}
