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
//! - Local labels carry a trailing `<body hash>_<body counter>` pair. The readable part is
//!   `crate::names::label_fragment()`, which is intentionally lossy, so that pair — not the
//!   fragment — is what keeps two similarly named functions from colliding. Both halves are
//!   fixed before emission starts, which is what lets bodies be emitted independently.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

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
mod value_uses;
mod ref_cell_state;
mod eval_reference_snapshots;

pub(crate) use machine_layout::MachineLayoutState;

/// Returns the readable part of a label: the body's name, collapsed and capped.
///
/// The cap is what keeps 3.65 million labels from spelling out a fully-qualified PHP name each.
/// It is safe because it is only the READABLE part — a label's uniqueness comes from the
/// `<body hash>_<body counter>` pair `next_body_label_id()` appends, and `label_fragment()` was
/// already lossy (`a_b` and `aéb` collapse to the same text), so nothing depended on the
/// fragment being complete.
const LABEL_FRAGMENT_BUDGET: usize = 24;

/// The readable part of a label minted inside a shared-helper scope.
///
/// Spelling the host body's name there would make an identical helper look different in every
/// worker that emitted it, which is exactly what the keyed scope exists to prevent.
const SHARED_HELPER_FRAGMENT: &str = "shared";

/// Opens the emitted region holding one shared helper, followed by its key scope in hex.
pub(crate) const HELPER_MARKER_OPEN: &str = "@helper key=";

/// Closes the region opened by `HELPER_MARKER_OPEN`.
pub(crate) const HELPER_MARKER_CLOSE: &str = "@endhelper";

/// Shortens a name to the fragment embedded in generated labels, capped so a long symbol cannot
/// blow up label length.
fn capped_label_fragment(name: &str) -> String {
    let fragment = label_fragment(name);
    match fragment.char_indices().nth(LABEL_FRAGMENT_BUDGET) {
        Some((cut, _)) => fragment[..cut].to_string(),
        None => fragment,
    }
}

/// The scope a shared helper's `@helper key=` marker spells, for emitters that bracket a helper
/// region themselves instead of through `FunctionContext::emit_keyed_helper`.
pub(crate) fn helper_marker_scope(key: &str) -> u64 {
    body_label_scope(key)
}

/// Appends the label spelling of `name` (every non-alphanumeric byte as `_`) without building an
/// intermediate string; the same text `label_fragment` returns.
fn push_label_fragment(out: &mut String, name: &str) {
    out.extend(name.chars().map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' }));
}

#[cfg(test)]
/// Labels minted by `next_label`, across every codegen thread of the test process.
pub(crate) static NEXT_LABEL_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
/// Times a body's readable label fragment was computed, across every codegen thread.
pub(crate) static LABEL_OWNER_FRAGMENT_BUILDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Returns the 48-bit label scope for one body name.
///
/// FNV-1a rather than a standard-library hasher: the value ends up in the emitted assembly, so
/// it has to be identical on every run and every host, which `RandomState` is not. 48 bits keeps
/// the label short while leaving collisions across a few thousand bodies negligible — and a
/// collision is an assembler error, never silent.
pub(super) fn body_label_scope(name: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash & 0x0000_ffff_ffff_ffff
}

/// Runtime representation known for one local slot at the current EIR instruction.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LocalSlotRepresentation {
    Raw,
    RefCell,
    Dynamic,
}

/// Who owns the Mixed box a local load returns.
pub(super) enum MixedLoadOwnership {
    /// The slot's own box, lent to the caller.
    Borrowed,
    /// A box created by the load itself.
    Owned,
    /// Owned when the frame offset holds a non-zero ref-cell flag, borrowed otherwise.
    OwnedWhenRefCell(usize),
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
        crate::fast_hash::FastMap<crate::ir::BlockId, super::rotated_loops::RotatedLoopBranch>,
    pub(super) callee_saved_offsets: Vec<(&'static str, usize)>,
    /// 48-bit FNV-1a of the emitting body's name: the half of a label id that separates two
    /// bodies whose readable fragments collapse to the same text.
    label_scope: u64,
    /// Set while a receiver publish must box the value by adopting its owner (see
    /// `store_receiver_value_to_local_before_callback`), whatever the general predicate says.
    adopt_mixed_box_source: bool,
    /// Labels emitted by THIS body so far. Private to the context so a body's labels do not
    /// shift when another body is emitted before it.
    label_counter: usize,
    /// The body name's readable label fragment, computed on the first label: every label of a
    /// body spells it, and recomputing it (a collapse and a cap of the name) per label was a
    /// measurable share of codegen.
    label_owner_cache: std::cell::OnceCell<String>,
    /// The key scope of the shared helper currently being emitted, if any. While it is set,
    /// labels spell `shared` rather than the host body's name, so every worker that emits this
    /// helper spells it identically.
    helper_scope: Option<u64>,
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
    /// Static types a runtime storage-kind dispatch arm substitutes for a value (see
    /// `lower_inst::runtime_functions::lower_with_promoted_array_dispatch`).
    pub(super) value_type_overrides: HashMap<ValueId, PhpType>,
    ref_cell_state_offsets: HashMap<LocalSlotId, usize>,
    local_analysis: LocalSlotAnalysis,
    /// Release/store positions of this body, indexed on first use (see `value_uses`).
    value_uses: std::cell::OnceCell<value_uses::ValueUseIndex>,
    /// Slots an `openssl_encrypt()` tag or a typed PCNTL output writes without an EIR store,
    /// indexed on first use (see `external_local_writes`).
    external_local_writes: std::cell::OnceCell<HashSet<LocalSlotId>>,
    /// Memo of `mixed_local_slot_is_statically_destructor_free` by slot: a shared slot has one
    /// release per temporary that reused it and one store each, so recomputing it per release
    /// was quadratic in those (see `mixed_slot_is_destructor_free`).
    destructor_free_mixed_slots: std::cell::RefCell<HashMap<LocalSlotId, bool>>,
    /// The stored operand of every `StoreLocal`, by slot, in body order, indexed on first use
    /// (see `local_store_operands`).
    local_store_operands: std::cell::OnceCell<HashMap<LocalSlotId, Vec<Option<ValueId>>>>,
    /// The numeric-domain proof codegen falls back to for values the frame proof did not cover,
    /// built on first use and kept for the body: one per question rescanned the whole function.
    /// `Function::value_use_counts` of this body, counted on first use: a `yield` asked it per
    /// site and recounted the whole body each time.
    use_counts: std::cell::OnceCell<crate::ir::ValueUseCounts>,
    /// The body's eval-context local, found on first use: `has_eval_context` is asked by every
    /// property read and call, and each ask scanned all the body's locals.
    eval_context_slot: std::cell::OnceCell<Option<LocalSlotId>>,
    numeric_proof: std::cell::OnceCell<std::cell::RefCell<crate::ir_passes::numeric_domain::NumericInputs<'a>>>,
    /// Built on the first callable-provenance query: most bodies never ask, and the analysis is a
    /// CFG fixed point over the whole body.
    callable_reachability: std::cell::OnceCell<CallableReachabilityAnalysis>,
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
    /// A class the current property access is lowered as lexically inside (see
    /// `lower_per_runtime_scope`): a closure bound to a RUNTIME scope branches on it so a private
    /// slot an ancestor declares and a descendant hides resolves to the bound scope's own.
    pub(super) scope_override: Option<&'a str>,
    current_inst_promoted_ref_cells: HashSet<LocalSlotId>,
    try_handler_offsets: HashMap<i64, usize>,
    exception_guard_offsets: HashMap<ValueId, usize>,
    /// Frame cell of the matched runtime-name property row, when the body has such an access.
    dyn_row_cell: Option<usize>,
    /// Set while a shared row body is emitted: its diagnostics come from the matched row.
    pub(super) row_mode: bool,
    return_owner_guard_offsets: HashMap<LocalSlotId, usize>,
    pub(super) return_cleanup_skip_offset: Option<usize>,
    pub(super) frame_size: usize,
    pub(super) concat_base_offset: usize,
    pub(super) exception_activation_offset: Option<usize>,
    /// First synthetic include-frame record slot; `None` when traces are unobservable.
    pub(super) include_frame_base: Option<usize>,
    pub(super) exception_cleanup_activation: bool,
    /// Whether this frame publishes a saved-frame owner visitor; decided once, at the first request.
    pub(super) gc_owner_visitor: Option<bool>,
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
    /// True when this module still declares `__elephc_shutdown_run`, the nullary drain every
    /// process-exit site calls to run the `register_shutdown_function()` queue.
    ///
    /// The call is a HARD REFERENCE to a symbol only the prelude defines, so it may only be
    /// emitted when the declaration SURVIVED reachability pruning — read from the module's own
    /// function list, exactly as `runtime_features::diag_user_handler` is. When false the exit
    /// sites keep the shape they have always had, which is what makes the surface pay-for-use.
    php_shutdown_drain: bool,
    pub(super) epilogue_label: Option<String>,
    /// Dynamic statuses (`None`) travel on the stack so their source offsets can share cleanup.
    pub(super) return_epilogues: HashMap<
        (Option<LocalSlotId>, Option<bool>), String,
    >,
    block_labels: Vec<String>,
    /// Block order, compare fusion, and cold-path state for late machine layout.
    pub(super) machine_layout: MachineLayoutState,
    /// True while a `StoreRefCell` from a `declare(strict_types=1)` file is being lowered, so the
    /// typed-reference guard it calls judges the source without php's weak coercions.
    pub(super) ref_store_strict: bool,
}

impl<'a> FunctionContext<'a> {
    /// Returns the PHP lexical class scope the current instruction executes in.
    ///
    /// An instruction the inliner spliced in from a method body keeps that method's class
    /// (`Function::inlined_scopes`); every other instruction runs in this function's own
    /// `lexical_class`. Scope-sensitive lowering (property name resolution, visibility checks,
    /// the callable invocation scope) must read the scope through this method, never from
    /// `Function::lexical_class` directly.
    pub(super) fn lexical_class(&self) -> Option<&'a str> {
        let function: &'a Function = self.function;
        if let Some(scope) = self.scope_override {
            return Some(scope);
        }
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
                // A descriptor call that names its builtin (`call_user_func*`, the only callers
                // that do) is the by-value family by definition; it carries no profile word.
                matches!(inst.immediate, Some(Immediate::I64(profile)) if profile & 2 != 0)
                    || matches!(inst.immediate, Some(Immediate::ProfiledData { .. }))
            });
        let scope = self.lexical_class_id();
        let profile = if strict { -scope - 3 } else { scope };
        // The descriptor-invoker ABI carries one word, so the private warning request lives in
        // the low two bits and the scope is shifted above them. A plain bit OR would collide with
        // the negative weak/strict scope ids, whose sign extension sets every high bit.
        let encoded = profile << 2;
        let array_args = warn_by_ref
            && self.current_inst
                .and_then(|id| self.function.instruction(id))
                .and_then(|inst| match inst.immediate {
                    Some(Immediate::ProfiledData { data, .. }) => self.module.data.strings
                        .get(data.as_raw() as usize),
                    _ => None,
                })
                .is_some_and(|name| name == "call_user_func_array");
        if array_args {
            // `call_user_func_array()` is a call written in the program too, but an element
            // that is a reference binds by reference with no warning: that kind carries the
            // warning bit alone, and the language-call bit is read as `bit 0 | bit 1`.
            encoded | super::runtime_callable_invoker::CALLABLE_PROFILE_WARN_BY_REF
        } else if warn_by_ref {
            // `call_user_func*()` is a call written in the program as well: php names its line.
            encoded
                | super::runtime_callable_invoker::CALLABLE_PROFILE_WARN_BY_REF
                | super::runtime_callable_invoker::CALLABLE_PROFILE_LANGUAGE_CALL
        } else if self.current_inst.and_then(|id| self.function.instruction(id))
            .is_some_and(|inst| inst.op == Op::CallableDescriptorInvoke)
            && !crate::codegen::shared_mixed_callable::is_shared_helper_name(&self.function.name)
        {
            encoded | super::runtime_callable_invoker::CALLABLE_PROFILE_LANGUAGE_CALL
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
        // The process entry is named `main` like a PHP `function main()` would be; both bodies are
        // emitted, so the entry hashes php's own frame name instead and their labels stay apart.
        let label_scope = body_label_scope(if is_main { "{main}" } else { &function.name });
        // The shutdown-drain question reads the surviving function list, so it is asked once per
        // module (`prefill_module_facts`) rather than by every body.
        let php_shutdown_drain = shared.php_shutdown_drain(|| module_declares_shutdown_drain(module));
        let function_fragment = capped_label_fragment(&function.name);
        // Indexed by raw block id, matching `Function::block()`'s positional lookup.
        // The platform-local prefix keeps every intra-function label out of the object's
        // symbol table: without it, profilers name frames after the nearest block label
        // (`_eir_hot_leaf_for_body_2`) instead of the PHP function DWARF describes.
        let local_prefix = emitter.target.platform.local_label_prefix();
        // The block labels take the first ids of this body's own counter, and `next_label()`
        // continues from there. Drawing them from the module-wide counter instead was the last
        // thing tying a body's labels to how many labels other bodies had already emitted.
        let mut label_counter = 0usize;
        let block_labels = function
            .blocks
            .iter()
            .map(|block| {
                let id = label_counter;
                label_counter += 1;
                if crate::codegen_support::emit::compact_asm() {
                    return format!("{}_{:x}_{}", local_prefix, label_scope, id);
                }
                format!(
                    "{}_eir_{}_{}_{:012x}_{}",
                    local_prefix,
                    function_fragment,
                    label_fragment(&block.name),
                    label_scope,
                    id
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
            value_type_overrides: HashMap::default(),
            ref_cell_state_offsets: layout.ref_cell_state_offsets,
            local_analysis: layout.local_analysis,
            value_uses: std::cell::OnceCell::new(),
            external_local_writes: std::cell::OnceCell::new(),
            destructor_free_mixed_slots: std::cell::RefCell::new(HashMap::default()),
            local_store_operands: std::cell::OnceCell::new(),
            numeric_proof: std::cell::OnceCell::new(),
            use_counts: std::cell::OnceCell::new(),
            eval_context_slot: std::cell::OnceCell::new(),
            callable_reachability: std::cell::OnceCell::new(),
            label_scope,
            adopt_mixed_box_source: false,
            label_counter,
            label_owner_cache: std::cell::OnceCell::new(),
            helper_scope: None,
            declared_callable_candidates: None,
            shared_selector_candidates: None,
            inline_callable_selectors: false,
            raw_reference_call_results: function.instructions.iter()
                .filter(|inst| inst.op == Op::AdoptRefCellPtr)
                .filter_map(|inst| inst.operands.first().copied()).collect(),
            current_inst: None,
            scope_override: None,
            current_inst_promoted_ref_cells: HashSet::default(),
            try_handler_offsets: layout.try_handler_offsets,
            exception_guard_offsets: layout.exception_guard_offsets,
            dyn_row_cell: layout.dyn_row_cell,
            row_mode: false,
            return_owner_guard_offsets: layout.return_owner_guard_offsets,
            return_cleanup_skip_offset: layout.return_cleanup_skip_offset,
            frame_size: layout.frame_size,
            concat_base_offset: layout.concat_base_offset,
            exception_activation_offset: layout.exception_activation_offset,
            include_frame_base: layout.include_frame_base,
            exception_cleanup_activation: layout.exception_cleanup_activation,
            gc_owner_visitor: None,
            unwinding_cleanup: false,
            backtrace_activation: layout.backtrace_activation,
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
            php_shutdown_drain,
            epilogue_label,
            return_epilogues: HashMap::default(),
            block_labels,
            machine_layout: MachineLayoutState::default(),
            ref_store_strict: false,
        }
    }

    /// Returns the fixed frame record backing an owned-value exception guard token.
    pub(super) fn exception_guard_offset(&self, token: ValueId) -> Result<usize> {
        self.exception_guard_offsets.get(&token).copied().ok_or_else(||
            CodegenIrError::invalid_module(format!("missing exception guard token {}", token.as_raw())))
    }

    /// Returns the frame cell of the matched runtime-name property row.
    pub(super) fn dyn_row_cell(&self) -> Result<usize> {
        self.dyn_row_cell.ok_or_else(|| CodegenIrError::invalid_module("runtime-name row table in a body without a row cell"))
    }

    /// Whether this body can walk a runtime-name row table.
    pub(super) fn has_dyn_row_cell(&self) -> bool {
        self.dyn_row_cell.is_some()
    }

    /// Returns stable cleanup storage for a pending reference-return lease.
    pub(super) fn return_owner_guard_offset(&self, slot: LocalSlotId) -> Result<usize> {
        self.return_owner_guard_offsets.get(&slot).copied().ok_or_else(||
            CodegenIrError::invalid_module(format!("missing return owner guard {}", slot.as_raw())))
    }

    /// Returns a module-unique local label carrying a readable but lossy prefix.
    ///
    /// Uniqueness comes from the trailing `<body hash>_<body counter>`: `label_fragment()`
    /// collapses every non-alphanumeric byte, so `a_b` and `aéb` share a readable prefix and
    /// only that pair keeps their labels apart. The hash identifies the emitting body and the
    /// counter is private to this context, so a body's labels do not depend on how many labels
    /// other bodies emitted first — which is what allows bodies to be emitted independently.
    pub(super) fn next_label(&mut self, prefix: &str) -> String {
        if crate::codegen_support::emit::compact_asm() {
            return format!(
                "{}_{:x}_{}",
                self.emitter.target.platform.local_label_prefix(),
                self.label_scope,
                {
                    let id = self.label_counter;
                    self.label_counter += 1;
                    id
                }
            );
        }
        use std::fmt::Write as _;
        #[cfg(test)]
        NEXT_LABEL_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = self.label_counter;
        self.label_counter += 1;
        let local_prefix = self.emitter.target.platform.local_label_prefix();
        let owner = self.label_owner_fragment();
        let mut label = String::with_capacity(local_prefix.len() + owner.len() + prefix.len() + 32);
        label.push_str(local_prefix);
        label.push_str("_eir_");
        label.push_str(owner);
        label.push('_');
        push_label_fragment(&mut label, prefix);
        let _ = write!(label, "_{:012x}_{}", self.label_scope, id);
        label
    }

    /// Returns this body's next label id: its name hash and a counter private to the context.
    fn next_body_label_id(&mut self) -> String {
        let id = self.label_counter;
        self.label_counter += 1;
        format!("{:012x}_{}", self.label_scope, id)
    }

    /// Returns the readable part of a label: the helper's key when one is open, else the body.
    fn label_owner_fragment(&self) -> &str {
        match self.helper_scope {
            Some(_) => SHARED_HELPER_FRAGMENT,
            None => self.label_owner_cache.get_or_init(|| {
                #[cfg(test)]
                LABEL_OWNER_FRAGMENT_BUILDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                capped_label_fragment(&self.function.name)
            }),
        }
    }

    /// Emits a shared helper whose labels depend only on `key`, and brackets it for the merge.
    ///
    /// A helper belongs to the module once, but any body may be the one that reaches it first.
    /// Scoping its labels to the key instead of to the host makes every worker's copy spell the
    /// same names, so a parallel emission pass can keep one copy and drop the duplicates instead
    /// of giving up and re-emitting the whole body serially.
    ///
    /// The scope is saved and restored, so a helper emitted in the middle of a body leaves the
    /// body's own label numbering untouched.
    pub(super) fn emit_keyed_helper<R>(
        &mut self,
        key: &str,
        emit: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let scope = body_label_scope(key);
        let saved_scope = std::mem::replace(&mut self.label_scope, scope);
        let saved_counter = std::mem::replace(&mut self.label_counter, 0);
        let saved_helper = std::mem::replace(&mut self.helper_scope, Some(scope));
        self.emitter
            .comment(&format!("{}{:012x}", HELPER_MARKER_OPEN, scope));
        let result = emit(self);
        self.emitter.comment(HELPER_MARKER_CLOSE);
        self.label_scope = saved_scope;
        self.label_counter = saved_counter;
        self.helper_scope = saved_helper;
        result
    }

    /// [`Self::emit_keyed_helper`] unless a parallel pass already merged a copy of this helper:
    /// the module defines it once, and the merged copy's symbols are the ones `key` names, so a
    /// serial body that reaches it again only references it. `None` means it was skipped.
    pub(super) fn emit_keyed_helper_once<R>(
        &mut self,
        key: &str,
        emit: impl FnOnce(&mut Self) -> R,
    ) -> Option<R> {
        if self.shared.keyed_helper_already_merged(key) {
            return None;
        }
        Some(self.emit_keyed_helper(key, emit))
    }

    /// The body's eval-context local, scanned for once.
    pub(crate) fn eval_context_local(&self) -> Option<LocalSlotId> {
        *self.eval_context_slot.get_or_init(|| {
            self.function
                .locals
                .iter()
                .find(|local| local.kind == LocalKind::EvalContext)
                .map(|local| local.id)
        })
    }

    /// Mints a shared helper's entry symbol from its cache key, emitting nothing.
    ///
    /// The entry symbol has to be identical in every worker that reaches this helper, because
    /// bodies in other workers spell it to call it. It is the one label that must come from the
    /// key rather than from whoever happened to emit the helper.
    pub(super) fn keyed_global_label(&mut self, key: &str, prefix: &str) -> String {
        let scope = body_label_scope(key);
        format!(
            "_eir_{}_{}_{:012x}_0",
            SHARED_HELPER_FRAGMENT,
            label_fragment(prefix),
            scope
        )
    }

    /// Returns a module-unique label for an emitted entry point that must stay a real
    /// symbol: invokers and wrappers that are `.globl`-exported, cached across functions,
    /// or referenced from callable descriptors. `next_label()`'s assembler-local prefix
    /// would make `.globl` invalid ("non-local symbol required") and the cross-function
    /// reference dangling.
    pub(super) fn next_global_label(&mut self, prefix: &str) -> String {
        let id = self.next_body_label_id();
        format!("_eir_{}_{}_{}", self.label_owner_fragment(), label_fragment(prefix), id)
    }

    /// Returns whether this module needs automatic PCNTL dispatch safe points.
    pub(super) const fn uses_pcntl_async_signals(&self) -> bool {
        self.pcntl_async_signals
    }

    /// Returns whether this module owns process-wide PCNTL handler registrations.
    pub(super) const fn uses_pcntl_signal_handlers(&self) -> bool {
        self.pcntl_signal_handlers
    }

    /// Returns whether a process-exit site may call the PHP shutdown-function drain.
    pub(super) const fn runs_php_shutdown_functions(&self) -> bool {
        self.php_shutdown_drain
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

    /// Returns whether this module has interface metadata whose visibility is
    /// selected by an explicit request-time activation event.
    pub(super) fn module_has_interface_activation_events(&self) -> bool {
        // Built once per module: the registry walks every instruction of every body.
        let module = self.module;
        module.interface_activation_events(|| {
            !super::classlike_activation::collect_activation_registry_names(module)
                .interfaces
                .is_empty()
        })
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
        if let Some(overridden) = self.value_type_overrides.get(&value) {
            return Ok(overridden.codegen_repr());
        }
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
    /// That is its codegen type, except for a `?ptr<T>`: its codegen form is the bare pointer,
    /// and only the declared union tells the boxer that address 0 is PHP null (a plain `ptr`
    /// boxes 0 as the integer it is).
    pub(super) fn mixed_box_type(&self, value: ValueId) -> Result<PhpType> {
        let raw = self.raw_value_php_type(value)?;
        if crate::types::is_nullable_pointer_type(&raw) {
            Ok(raw)
        } else {
            self.value_php_type(value)
        }
    }

    /// Returns a function value's source PHP metadata before codegen representation erasure.
    pub(super) fn raw_value_php_type(&self, value: ValueId) -> Result<PhpType> {
        if let Some(overridden) = self.value_type_overrides.get(&value) {
            return Ok(overridden.clone());
        }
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

    /// Reports who owns the Mixed box `load_local_to_result` hands back for the slot.
    ///
    /// A Mixed-typed slot normally yields a borrowed box. A slot read through a ref cell whose
    /// payload is concrete (a `bool &$flag` widened to Mixed) is coerced on load, which boxes the
    /// payload anew: that cell has one owner, the caller, and must be released. A slot whose
    /// representation is decided at run time (`Dynamic`) is owned only on its ref-cell path.
    pub(super) fn local_load_mixed_ownership(&self, slot: LocalSlotId) -> Result<MixedLoadOwnership> {
        let storage_ty = self.local_php_type(slot)?.codegen_repr();
        if !matches!(storage_ty, PhpType::Mixed) {
            return Ok(MixedLoadOwnership::Borrowed);
        }
        let representation = self.local_slot_representation(slot);
        if representation == LocalSlotRepresentation::Raw {
            return Ok(MixedLoadOwnership::Borrowed);
        }
        let payload_ty = self.ref_cell_payload_type(slot)?.codegen_repr();
        if crate::ir::local_load_types_share_storage(&payload_ty, &storage_ty) {
            return Ok(MixedLoadOwnership::Borrowed);
        }
        Ok(match representation {
            LocalSlotRepresentation::Dynamic => {
                MixedLoadOwnership::OwnedWhenRefCell(self.dynamic_ref_cell_state_offset(slot)?)
            }
            _ => MixedLoadOwnership::Owned,
        })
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

    /// Returns whether a slot can contain a runtime value that this frame must release.
    ///
    /// A slot written only by a typed runtime writeback -- never by an EIR store -- still holds a
    /// value this frame owns, which is why this asks `local_slot_has_store` rather than the raw
    /// analysis flag.
    pub(super) fn local_slot_needs_lifetime_tracking(&self, slot: LocalSlotId) -> bool {
        self.local_slot_has_store(slot) || self.local_analysis.has_load(slot)
    }

    /// The memoized answer of a slot-level classification, computed by `compute` on first use.
    pub(super) fn mixed_slot_is_destructor_free(
        &self,
        slot: LocalSlotId,
        compute: impl FnOnce() -> Result<bool>,
    ) -> Result<bool> {
        if let Some(&known) = self.destructor_free_mixed_slots.borrow().get(&slot) {
            return Ok(known);
        }
        let answer = compute()?;
        self.destructor_free_mixed_slots.borrow_mut().insert(slot, answer);
        Ok(answer)
    }

    /// Returns whether this slot receives an EIR store or a typed runtime writeback.
    pub(super) fn local_slot_has_store(&self, slot: LocalSlotId) -> bool {
        self.local_analysis.has_store(slot) || self.external_local_writes().contains(&slot)
    }

    /// The slots a typed runtime call writes without an EIR store: the GCM tag of
    /// `openssl_encrypt()` and the outputs of the PCNTL wait and signal calls.
    ///
    /// Indexed once per body. Asking per slot rescanned every instruction for each slot that has
    /// no store, which is quadratic in a function with many unused slots.
    fn external_local_writes(&self) -> &HashSet<LocalSlotId> {
        self.external_local_writes.get_or_init(|| {
            let mut slots = HashSet::default();
            for inst in &self.function.instructions {
                let output_indices: &[usize] = match inst.immediate {
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                        RuntimeFnId::OpensslEncrypt,
                    )))
                    | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                        target: RuntimeFnId::OpensslEncrypt,
                        ..
                    })) => &[5],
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
                    _ => continue,
                };
                for &index in output_indices {
                    if let Some(slot) =
                        inst.operands.get(index).and_then(|value| self.loaded_local_slot(*value))
                    {
                        slots.insert(slot);
                    }
                }
            }
            slots
        })
    }

    /// Whether `value` is a `ConstStr` that `__rt_hash_normalize_key` would hand back unchanged as
    /// a string key: empty, or holding a byte that is not a digit (past one leading `-`). Any
    /// other constant may be a canonical integer and still goes through the runtime check.
    pub(super) fn is_constant_string_key(&self, value: ValueId) -> bool {
        let Some(ValueDef::Instruction { inst, .. }) = self.function.value(value).map(|value| value.def)
        else {
            return false;
        };
        let Some(inst) = self.function.instruction(inst) else {
            return false;
        };
        if inst.op != Op::ConstStr {
            return false;
        }
        let Some(Immediate::Data(data_id)) = inst.immediate else {
            return false;
        };
        let Some(source) = self.module.data.strings.get(data_id.as_raw() as usize) else {
            return false;
        };
        let bytes = crate::string_bytes::literal_bytes(source);
        let digits = bytes.strip_prefix(b"-").unwrap_or(&bytes);
        bytes.is_empty() || !digits.iter().all(u8::is_ascii_digit) || digits.is_empty()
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

    /// Returns whether `receiver` is released between the instruction defining `produced` and
    /// the instruction being lowered, in the same block.
    ///
    /// A backend that re-probes a read's receiver (the fused `isset` over `HashGet*`) must not do
    /// so once the receiver's owner dropped it: the table is freed storage by then.
    pub(super) fn receiver_released_since_definition(
        &self,
        produced: ValueId,
        receiver: ValueId,
    ) -> bool {
        let (Some(current), Some(value)) = (self.current_inst, self.function.value(produced)) else {
            return false;
        };
        let ValueDef::Instruction { inst: defined, .. } = value.def else {
            return false;
        };
        for block in &self.function.blocks {
            let Some(start) = block.instructions.iter().position(|id| *id == defined) else {
                continue;
            };
            for id in &block.instructions[start + 1..] {
                if *id == current {
                    return false;
                }
                let Some(inst) = self.function.instruction(*id) else {
                    continue;
                };
                if matches!(inst.op, Op::Release | Op::ReleaseUnlessAliases)
                    && inst.operands.first() == Some(&receiver)
                {
                    return true;
                }
            }
            return false;
        }
        false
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

    /// Returns the active EIR instruction's PHP source span when it has one.
    pub(super) fn current_instruction_span(&self) -> Option<crate::span::Span> {
        self.current_inst
            .and_then(|inst| self.function.instruction(inst))
            .and_then(|inst| inst.span)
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

    /// Drops a runtime reference binding before the null store of an `unset($local)`.
    ///
    /// A slot whose state word says it holds a reference cell would take the store THROUGH the
    /// cell and null every other alias of it. `unset` only breaks this name's binding: the slot's
    /// cell address and counted provenance are dropped (the cell itself stays with its other
    /// owners, this name's own owner slot retires its share at the next rebinding or the
    /// epilogue), and the raw null store that follows lands in the slot.
    pub(super) fn detach_dynamic_ref_cell_for_unset(&mut self, slot: LocalSlotId) -> Result<()> {
        if self.local_slot_representation(slot) != LocalSlotRepresentation::Dynamic {
            return Ok(());
        }
        let state_offset = self.dynamic_ref_cell_state_offset(slot)?;
        let slot_offset = self.local_offset(slot)?;
        let done = self.next_label("unset_detach_done");
        let state_reg = abi::secondary_scratch_reg(self.emitter);
        abi::load_at_offset(self.emitter, state_reg, state_offset);
        match self.emitter.target.arch {
            Arch::AArch64 => {
                self.emitter.instruction(&format!("cbz {}, {}", state_reg, done)); // a raw slot has no binding to drop
            }
            Arch::X86_64 => {
                self.emitter.instruction(&format!("test {}, {}", state_reg, state_reg)); // test the representation flag
                self.emitter.instruction(&format!("je {}", done));                // a raw slot has no binding to drop
            }
        }
        self.release_counted_ref_binding(slot);
        abi::emit_store_zero_to_local_slot(self.emitter, state_offset);           // the name is raw again
        abi::emit_store_zero_to_local_slot(self.emitter, slot_offset);            // forget the cell address
        self.emitter.label(&done);
        Ok(())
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
    pub(crate) fn is_by_ref_param_slot(&self, slot: LocalSlotId) -> bool {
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
        self.load_local_to_result_as(slot, false)
    }

    /// Loads a local slot as a BORROWED value.
    ///
    /// A reference-cell read whose coercion to a concrete heap type hands back an owned reference
    /// (a `mixed` cell read as `Foo`) has that reference released again, because the cell keeps
    /// the value alive. For readers that box or inspect the value without taking ownership of it:
    /// the backtrace argument reader boxed the owned object and never dropped the extra
    /// reference, so every exception built inside a `Foo &$x` frame leaked its argument.
    pub(super) fn load_local_borrowed_to_result(&mut self, slot: LocalSlotId) -> Result<PhpType> {
        self.load_local_to_result_as(slot, true)
    }

    fn load_local_to_result_as(&mut self, slot: LocalSlotId, borrow: bool) -> Result<PhpType> {
        let ty = self.local_php_type(slot)?;
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => self.load_raw_local_to_result(slot),
            LocalSlotRepresentation::RefCell => self.load_ref_cell_local_to_result_as(slot, borrow),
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
                self.load_ref_cell_local_to_result_as(slot, borrow)?;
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
    fn load_ref_cell_local_to_result_as(&mut self, slot: LocalSlotId, borrow: bool) -> Result<PhpType> {
        let storage_ty = self.local_php_type(slot)?;
        let payload_ty = self.ref_cell_payload_type(slot)?;
        self.load_ref_cell_payload_to_result(slot, &payload_ty)?;
        super::lower_inst::coerce_loaded_local_to_result_type(
            self,
            &payload_ty,
            &storage_ty,
        )?;
        let concrete = storage_ty.codegen_repr();
        if borrow
            && payload_ty.codegen_repr() == PhpType::Mixed
            && matches!(
                concrete,
                PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Callable
                    | PhpType::Object(_) | PhpType::Iterable
            )
        {
            // The coercion above unboxed to an owned reference; the cell still holds its own, so
            // this release can never reach zero.
            abi::emit_push_reg(self.emitter, abi::int_result_reg(self.emitter));
            abi::emit_decref_if_refcounted(self.emitter, &concrete);
            abi::emit_pop_reg(self.emitter, abi::int_result_reg(self.emitter));
        }
        Ok(storage_ty)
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
        self.store_value_to_local_as(slot, value, RefCellStorePrevious::Retire)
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
        self.store_value_to_local_as(slot, value, RefCellStorePrevious::Keep)
    }

    /// Identifies a borrowed concrete container read from an unpromoted boxed reference local.
    pub(super) fn needs_borrowed_container_lease(
        &self, slot: LocalSlotId, value: ValueId,
    ) -> Result<bool> {
        let ref_load = self.function.value(value).and_then(|value| match value.def {
            ValueDef::Instruction { inst, .. } => self.function.instruction(inst),
            _ => None,
        }).is_some_and(|inst| inst.op == Op::LoadRefCell);
        Ok(ref_load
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
    ) -> Result<()> {
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => self.store_value_to_raw_local(slot, value),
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
                self.store_value_to_raw_local(slot, value)?;
                self.emit_branch(&done);
                self.emitter.label(&ref_cell);
                self.store_value_to_ref_cell_local(slot, value, previous)?;
                self.emitter.label(&done);
                Ok(())
            }
        }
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
        if self.mutated_source_local_owner_is_boxed(slot, value)? {
            let target_ty = self.local_php_type(slot)?;
            let offset = self.local_offset(slot)?;
            super::frame::emit_owned_local_cleanup(self, slot, offset, &target_ty);
        }
        Ok(())
    }

    /// Returns whether `release_mutated_source_local_owner` retires a Mixed box for this load.
    ///
    /// When it does, the slot is zeroed and the unboxed child the load retained is the only
    /// reference left, so a consumer that rebuilds the value elsewhere must release it itself.
    pub(super) fn mutated_source_local_owner_is_boxed(
        &self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<bool> {
        let source_ty = self.value_php_type(value)?;
        let target_ty = self.local_php_type(slot)?;
        Ok(self.local_slot_representation(slot) == LocalSlotRepresentation::Raw
            && matches!(target_ty, PhpType::Mixed | PhpType::Union(_))
            && !matches!(source_ty, PhpType::Mixed | PhpType::Union(_)))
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
            if self.adopt_mixed_box_source || self.value_can_own_mixed_box_source(value)? {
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

    /// Publishes a possibly relocated array/hash pointer after an in-place container mutation.
    pub(super) fn store_mutated_container_to_local(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        match self.local_slot_representation(slot) {
            LocalSlotRepresentation::Raw => {
                self.store_mutated_container_to_raw_local(slot, value)
            }
            LocalSlotRepresentation::RefCell => {
                self.store_mutated_container_to_ref_cell(slot, value)
            }
            LocalSlotRepresentation::Dynamic => {
                let state_offset = self.dynamic_ref_cell_state_offset(slot)?;
                let ref_cell = self.next_label("dynamic_mutated_container_ref_cell");
                let done = self.next_label("dynamic_mutated_container_done");
                let state_reg = abi::secondary_scratch_reg(self.emitter);
                abi::load_at_offset(self.emitter, state_reg, state_offset);
                match self.emitter.target.arch {
                    Arch::AArch64 => self
                        .emitter
                        .instruction(&format!("cbnz {}, {}", state_reg, ref_cell)),
                    Arch::X86_64 => {
                        self.emitter
                            .instruction(&format!("test {}, {}", state_reg, state_reg));
                        self.emitter.instruction(&format!("jne {}", ref_cell));
                    }
                }
                self.store_value_to_raw_local(slot, value)?;
                self.emit_branch(&done);
                self.emitter.label(&ref_cell);
                self.store_mutated_container_to_ref_cell(slot, value)?;
                self.emitter.label(&done);
                Ok(())
            }
        }
    }

    /// Publishes a mutated container into raw local storage without consuming its SSA owner.
    ///
    /// A mutation result remains owned by the SSA value until its explicit EIR release. When a
    /// gradual local needs a boxed cell, that cell must therefore RETAIN the container instead
    /// of using the ordinary owned-value boxing path, which would transfer the same owner and
    /// leave the later SSA release pointing at freed storage.
    fn store_mutated_container_to_raw_local(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        let source_ty = self.value_php_type(value)?;
        let target_ty = self.local_php_type(slot)?;
        if target_ty.codegen_repr() == PhpType::Mixed
            && source_ty.codegen_repr() != PhpType::Mixed
        {
            self.load_value_to_result(value)?;
            emit_box_current_value_as_mixed(self.emitter, &source_ty);
            coerce_current_result_for_target_store(self.emitter, &PhpType::Mixed, &target_ty)?;
            let offset = self.local_offset(slot)?;
            self.store_current_result_at_offset(&target_ty, offset);
            return Ok(());
        }
        self.store_value_to_raw_local(slot, value)
    }

    /// Writes one relocated single-word container pointer through a local reference cell.
    fn store_mutated_container_to_ref_cell(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        let source_ty = self.load_value_to_result(value)?.codegen_repr();
        // A boxed container is one word too: `__rt_mixed_elem_ref_cell` hands back the box to
        // store, having already released any box it replaced.
        if !matches!(
            source_ty,
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_)
        ) {
            return Err(CodegenIrError::unsupported(format!(
                "mutated reference-cell container store for PHP type {:?}",
                source_ty
            )));
        }
        let offset = self.local_offset(slot)?;
        let pointer_reg = abi::symbol_scratch_reg(self.emitter);
        let result_reg = abi::int_result_reg(self.emitter).to_string();
        abi::load_at_offset(self.emitter, pointer_reg, offset);
        abi::emit_store_to_address(self.emitter, &result_reg, pointer_reg, 0);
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
        // The deferred retain below only balances a box that ADOPTED the load's owner. The
        // general predicate refuses a value with a later EIR release, so without forcing it the
        // box retained as well and every `usort` on a Mixed-widened local leaked its array.
        let leased = self.needs_borrowed_container_lease(slot, value)?;
        self.adopt_mixed_box_source = owed;
        let stored = if leased {
            self.store_owned_container_to_raw_local(slot, value)
        } else {
            self.store_value_to_local(slot, value)
        };
        self.adopt_mixed_box_source = false;
        stored?;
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

    /// How many instruction operands and terminators of this body use `value`.
    pub(in crate::codegen) fn value_use_count(&self, value: ValueId) -> usize {
        self.use_counts
            .get_or_init(|| self.function.value_use_counts())
            .get(&value)
            .copied()
            .unwrap_or(0)
    }

    /// Whether every one of `values` has a closed numeric origin, on this body's shared proof.
    pub(in crate::codegen) fn proves_numeric(&self, values: &[ValueId]) -> bool {
        #[cfg(test)]
        NUMERIC_FALLBACK_QUERIES.with(|count| count.set(count.get() + 1));
        self.numeric_proof
            .get_or_init(|| {
                std::cell::RefCell::new(crate::ir_passes::numeric_domain::NumericInputs::new(self.function))
            })
            .borrow_mut()
            .prove(values)
    }

    /// The stored operand (`None` when the store has none) of every `StoreLocal` into `slot`,
    /// in body order. Each local release asked this of the whole body: a body with thousands of
    /// locals and instructions spent the Symfony Demo build's codegen in that scan.
    pub(in crate::codegen) fn local_store_operands(&self, slot: LocalSlotId) -> &[Option<ValueId>] {
        let index = self.local_store_operands.get_or_init(|| {
            #[cfg(test)]
            LOCAL_STORE_SCANNED_INSTRUCTIONS
                .with(|count| count.set(count.get() + self.function.instructions.len() as u64));
            let mut index: HashMap<LocalSlotId, Vec<Option<ValueId>>> = HashMap::default();
            for inst in &self.function.instructions {
                if inst.op != Op::StoreLocal {
                    continue;
                }
                if let Some(Immediate::LocalSlot(slot)) = inst.immediate {
                    index.entry(slot).or_default().push(inst.operands.first().copied());
                }
            }
            index
        });
        index.get(&slot).map_or(&[], Vec::as_slice)
    }

    /// Returns this body's release/store index, building it on first use.
    pub(in crate::codegen) fn value_uses(&self) -> &value_uses::ValueUseIndex {
        self.value_uses
            .get_or_init(|| value_uses::ValueUseIndex::build(self.function))
    }

    /// Returns the current instruction's position, for the index's "after" queries.
    fn current_position(&self) -> Option<u32> {
        self.current_inst.map(|inst| inst.as_raw())
    }

    /// Returns whether the current instruction appends to an array literal still under
    /// construction, whose storage is packed by construction.
    pub(in crate::codegen) fn current_inst_is_fresh_literal_push(&self) -> bool {
        self.value_uses().is_fresh_literal_push(self.current_position())
    }

    /// Returns whether an instruction after the current one releases exactly `value`.
    pub(in crate::codegen) fn value_is_released_later(&self, value: ValueId) -> bool {
        self.value_uses().is_released_after(value, self.current_position())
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

    /// Retires the raw value an eval reload left in a slot that is about to be bound to a cell.
    ///
    /// The IR releases a local's previous value before an ordinary store, but a reference bind
    /// overwrites the slot with the cell address on the assumption that nothing owned sits
    /// there. In a function that runs `eval()`, the reload after the barrier stores an owned
    /// value (null for a name the fragment never defined) into every synchronized local, so the
    /// bind that follows lost it: one boxed null leaked per bound name. The raw cleanup skips a
    /// slot whose state word already says it holds a cell, so a rebinding never releases the
    /// cell's payload.
    pub(super) fn release_raw_local_before_ref_bind(&mut self, slot: LocalSlotId) -> Result<()> {
        if self.eval_context_local().is_none() || self.ref_cell_state_offset(slot).is_none() {
            return Ok(());
        }
        let ty = self.local_php_type(slot)?.codegen_repr();
        if !(matches!(ty, PhpType::Str | PhpType::Callable | PhpType::Mixed | PhpType::Union(_))
            || ty.is_refcounted())
        {
            return Ok(());
        }
        let offset = self.local_offset(slot)?;
        super::frame::emit_owned_local_cleanup(self, slot, offset, &ty);
        Ok(())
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
    /// `Op::LoadGlobal`.
    ///
    /// A function `static` is the OTHER program-lifetime place with this exact exposure — its
    /// storage is a `.comm` symbol the frame does not own — so this also republishes to
    /// `Op::LoadStaticLocal` sources, via [`Self::writeback_static_local_array_source`]. The
    /// name says `global` for the sixteen call sites that predate that; read it as "publish a
    /// relocated container back to whichever program-lifetime storage it was read from".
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
            return self.writeback_static_local_array_source(value);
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
        if self.shared.uses_shared_ref_cell(self.module, &name) {
            self.load_value_to_result(value)?;
            return crate::codegen::lower_inst::lower_writeback_shared_global(
                self,
                &symbol,
                &ty,
            );
        }
        self.data.add_comm(symbol.clone(), ty.codegen_repr().stack_size().max(8));
        self.load_value_to_result(value)?;
        abi::emit_store_result_to_symbol(self.emitter, &symbol, &ty, false);
        Ok(())
    }

    /// The function-`static` twin of [`Self::writeback_global_array_source`].
    ///
    /// A `static` local lives in a `.comm` symbol, not a frame slot, so the ordinary
    /// `store_value_to_local` write-back every array/hash mutation performs reaches the SSA
    /// value's frame home and never the storage the next CALL will read. `Op::LoadStaticLocal`
    /// is simply a third spelling of "a place this container can be published back to", and it
    /// was missing from every resolver that names one — so `static $q = ['s']; $q[] = 'x';`
    /// past the array's initial capacity left the symbol pointing at the pre-`__rt_array_grow`
    /// allocation: the appended elements were unreachable and the pointer was freed storage.
    ///
    /// No refcount traffic. The slot already owns this container; only its ADDRESS changed, and
    /// the relocating helper (`__rt_array_grow`'s realloc, `__rt_array_ensure_unique`'s split)
    /// has already accounted for the old one. That is the same contract
    /// `store_mutated_container_to_local` states for a frame slot, which is why this passes
    /// `release_previous: false` rather than going through the ordinary static-local store.
    ///
    /// No-op unless `value` came from `Op::LoadStaticLocal`.
    pub(super) fn writeback_static_local_array_source(&mut self, value: ValueId) -> Result<()> {
        let Some(slot) = self.static_local_source_slot(value)? else {
            return Ok(());
        };
        self.store_relocated_container_to_static_local(slot, value)
    }

    /// Resolves the static-local slot a value was loaded from, if it was loaded from one.
    pub(super) fn static_local_source_slot(
        &self,
        value: ValueId,
    ) -> Result<Option<LocalSlotId>> {
        let Some(value_ref) = self.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(None);
        };
        let Some(inst_ref) = self.function.instruction(inst) else {
            return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
        };
        if inst_ref.op != Op::LoadStaticLocal {
            return Ok(None);
        }
        match inst_ref.immediate {
            Some(crate::ir::Immediate::LocalSlot(slot)) => Ok(Some(slot)),
            _ => Ok(None),
        }
    }

    /// Publishes a relocated container pointer into a static local's symbol storage.
    ///
    /// See [`Self::writeback_static_local_array_source`] for why this does no refcount work.
    pub(super) fn store_relocated_container_to_static_local(
        &mut self,
        slot: LocalSlotId,
        value: ValueId,
    ) -> Result<()> {
        let local = self
            .function
            .locals
            .get(slot.as_raw() as usize)
            .ok_or_else(|| CodegenIrError::missing_entry("local slot", slot.as_raw()))?;
        let Some(name) = local.name.clone() else {
            return Err(CodegenIrError::invalid_module(
                "static local container write-back is missing a source name",
            ));
        };
        let slot_ty = local.php_type.codegen_repr();
        let symbol = crate::names::static_local_symbol(&self.function.name, &name);
        self.data.add_comm(symbol.clone(), 16);
        let source_ty = self.load_value_to_result(value)?.codegen_repr();
        // A gradual slot holds a boxed Mixed cell whose identity the mutation preserved, so the
        // concrete container pointer in the result register is NOT what belongs in the symbol.
        // Writing it there would replace the cell with a raw array pointer and every later read
        // would unbox garbage. The dynamic mutation paths publish through the cell themselves,
        // but a typed one (`array_push` on the unboxed array of `static $t = null; $t = [];`)
        // relocated the container behind the cell's back, and the next call read the old block:
        // so a cell still holding an array or a hash gets the relocated pointer as its payload.
        if slot_ty == PhpType::Mixed && source_ty != PhpType::Mixed {
            if matches!(source_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
                self.emit_republish_container_in_static_cell(&symbol);
            }
            return Ok(());
        }
        abi::emit_store_result_to_symbol(self.emitter, &symbol, &slot_ty, false);
        Ok(())
    }

    /// Writes the container pointer held in the integer result register into the payload word of
    /// the boxed Mixed cell a static's `symbol` holds, when that cell holds an array (tag 4) or a
    /// hash (tag 5). Leaves the result register untouched.
    fn emit_republish_container_in_static_cell(&mut self, symbol: &str) {
        let done = self.next_label("static_cell_republish_done");
        let cell = abi::symbol_scratch_reg(self.emitter);
        let tag = abi::secondary_scratch_reg(self.emitter);
        let result = abi::int_result_reg(self.emitter);
        abi::emit_symbol_address(self.emitter, cell, symbol);
        match self.emitter.target.arch {
            crate::codegen::platform::Arch::AArch64 => {
                self.emitter.instruction(&format!("ldr {cell}, [{cell}]"));        // load the static's boxed Mixed cell
                self.emitter.instruction(&format!("cbz {cell}, {done}"));          // a null slot has no cell to republish into
                self.emitter.instruction(&format!("ldr {tag}, [{cell}]"));         // load the cell's runtime tag
                self.emitter.instruction(&format!("cmp {tag}, #4"));               // does the cell hold an indexed array?
                let store = self.next_label("static_cell_republish_store");
                self.emitter.instruction(&format!("b.eq {store}"));                // republish the relocated array
                self.emitter.instruction(&format!("cmp {tag}, #5"));               // does the cell hold a hash?
                self.emitter.instruction(&format!("b.ne {done}"));                 // any other payload was not this container
                self.emitter.label(&store);
                self.emitter.instruction(&format!("str {result}, [{cell}, #8]"));  // the cell now points at the relocated container
            }
            crate::codegen::platform::Arch::X86_64 => {
                self.emitter.instruction(&format!("mov {cell}, QWORD PTR [{cell}]")); // load the static's boxed Mixed cell
                self.emitter.instruction(&format!("test {cell}, {cell}"));         // is the slot null?
                self.emitter.instruction(&format!("jz {done}"));                   // a null slot has no cell to republish into
                self.emitter.instruction(&format!("mov {tag}, QWORD PTR [{cell}]")); // load the cell's runtime tag
                self.emitter.instruction(&format!("cmp {tag}, 4"));                // does the cell hold an indexed array?
                let store = self.next_label("static_cell_republish_store");
                self.emitter.instruction(&format!("je {store}"));                  // republish the relocated array
                self.emitter.instruction(&format!("cmp {tag}, 5"));                // does the cell hold a hash?
                self.emitter.instruction(&format!("jne {done}"));                  // any other payload was not this container
                self.emitter.label(&store);
                self.emitter.instruction(&format!("mov QWORD PTR [{cell} + 8], {result}")); // the cell now points at the relocated container
            }
        }
        self.emitter.label(&done);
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
        if let Some(ty) = self.current_inst.and_then(|inst|
            self.local_analysis.ref_cell_payload_type_before_inst(inst, slot)) {
            return Ok(ty.clone());
        }
        if let Some(ty) = self.local_analysis.stable_ref_cell_payload_type(slot) {
            return Ok(ty.clone());
        }
        self.local_php_type(slot)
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
        if self.value_uses().has_scoped_cleanup(value, self.current_position()) {
            return Ok(false);
        }
        let value_ty = self.value_php_type(value)?.codegen_repr();
        if value_ty == PhpType::Str {
            // A string the lowering still releases after this use (a rooted call operand) keeps
            // its owner: absorbing it into the box freed the bytes the box then pointed at --
            // `array_push($this->untyped, $key, $value)` pushed garbage for `$key`.
            // Only a release AFTER this use matters: the rejected-write branches release the
            // string earlier in creation order and never reach this box, so counting them made
            // the accepted write copy the string while lowering assumed it was absorbed
            // (`$items[] = userCall()` over a widened local leaked the call's string).
            if self.value_uses().is_released_after(value, self.current_position()) {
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
        if inst.op == Op::Acquire {
            return Ok(!self.value_uses().is_released(value));
        }
        if matches!(inst.op, Op::LoadLocal | Op::LoadStaticLocal) {
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
                return Ok(false);
            };
            // The unboxed load holds its own reference, which a box may absorb only when no EIR
            // release will drop it again -- `array_push()` releases its receiver after the call,
            // and absorbing there freed the array the local's new box still pointed at.
            if self.value_uses().is_released(value) {
                return Ok(false);
            }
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
        let mut transfers_owned = self.value_ownership(value)? == Ownership::Owned;
        let Some(value_ref) = self.function.value(value) else {
            return Err(CodegenIrError::missing_entry("value", value.as_raw()));
        };
        if let ValueDef::Instruction { inst, .. } = value_ref.def {
            let defining_inst = self
                .function
                .instruction(inst)
                .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
            // String Acquire persists the payload even when conservative EIR
            // metadata says MaybeOwned. Its new owner may be transferred, but
            // only if no explicit Release below still consumes that owner.
            if defining_inst.op == Op::Acquire && self.value_php_type(value)? == PhpType::Str {
                transfers_owned = true;
            }
            if defining_inst.op == Op::LoadLocal {
                if let Some(Immediate::LocalSlot(slot)) = defining_inst.immediate {
                    if self.local_kind(slot)? == LocalKind::OwnedTemp {
                        let next_inst = self.function.instructions.get(inst.as_raw() as usize + 1);
                        let moves_out_of_slot = next_inst.is_some_and(|next| {
                            next.op == Op::UnsetLocal
                                && next.immediate == Some(Immediate::LocalSlot(slot))
                        });
                        if !moves_out_of_slot {
                            return Ok(false);
                        }
                    }
                }
            }
        }
        if self.value_uses().has_scoped_cleanup(value, self.current_position()) {
            return Ok(false);
        }
        Ok(transfers_owned && !self.value_uses().is_released(value))
    }

    /// Reports whether a string result can transfer its heap owner to a retaining consumer.
    pub(super) fn string_value_can_transfer_ownership_to_consumer(
        &self,
        value: ValueId,
    ) -> Result<bool> {
        if self.value_uses().has_scoped_cleanup(value, self.current_position())
            || self.value_uses().is_released(value)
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
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(target))) =>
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
        let (block, index) = match value_ref.def {
            ValueDef::Instruction { .. } => (None, 0),
            ValueDef::BlockParam { block, index } => (Some(block), usize::from(index)),
        };
        if let Some(block) = block {
            return Ok(self.block_param_is_heap_owned_string_for_mixed_box(block, index));
        }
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
        Ok(inst.op.yields_box_absorbable_string())
    }

    /// Returns true when every edge into a block hands the parameter a box-absorbable heap string.
    ///
    /// An inlined call joins its callee's returns through a continuation parameter. The lowering
    /// decided against releasing the call's string because the Mixed box would take it over
    /// (`Op::yields_box_absorbable_string`); once the call became a branch argument the producer is
    /// the callee's own `str_persist`, so the same answer has to hold for the parameter or the
    /// string is copied into the box and the original never freed. Any edge whose value is not an
    /// absorbable producer, or that is released elsewhere, keeps the copying path.
    fn block_param_is_heap_owned_string_for_mixed_box(&self, block: BlockId, index: usize) -> bool {
        let released = |value: ValueId| {
            self.value_uses().is_released(value)
        };
        let absorbable = |value: ValueId| -> bool {
            if released(value) {
                return false;
            }
            let Some(value_ref) = self.function.value(value) else {
                return false;
            };
            let ValueDef::Instruction { inst, .. } = value_ref.def else {
                return false;
            };
            self.function
                .instruction(inst)
                .is_some_and(|inst| inst.op.yields_box_absorbable_string())
        };
        // Only the inliner's continuation block qualifies: a call result became this parameter
        // AFTER the lowering chose not to release it. Any other block parameter was already
        // judged by the lowering as a non-absorbable value and released after the write.
        if !self
            .function
            .blocks
            .iter()
            .any(|candidate| candidate.id == block && candidate.name.starts_with("inline_cont_"))
        {
            return false;
        }
        let mut incoming = 0usize;
        for candidate in &self.function.blocks {
            let edges: Vec<(BlockId, &[ValueId])> = match candidate.terminator.as_ref() {
                Some(crate::ir::Terminator::Br { target, args }) => vec![(*target, args.as_slice())],
                Some(crate::ir::Terminator::CondBr {
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                    ..
                }) => vec![
                    (*then_target, then_args.as_slice()),
                    (*else_target, else_args.as_slice()),
                ],
                Some(crate::ir::Terminator::Switch { cases, default, default_args, .. }) => {
                    let mut edges = vec![(*default, default_args.as_slice())];
                    edges.extend(cases.iter().map(|case| (case.target, case.args.as_slice())));
                    edges
                }
                Some(crate::ir::Terminator::GeneratorSuspend { resume, resume_args, .. }) => {
                    vec![(*resume, resume_args.as_slice())]
                }
                _ => Vec::new(),
            };
            for (target, args) in edges {
                if target != block {
                    continue;
                }
                incoming += 1;
                match args.get(index) {
                    Some(arg) if absorbable(*arg) => {}
                    _ => return false,
                }
            }
        }
        incoming > 0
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
        // Through `literal_bytes`, exactly like `intern_string_data` above: a class name is a PHP
        // BYTE string too. `symfony/cache` declares `class \xA9`, one non-ASCII byte, and
        // `get_class()` on it must hand back that one byte -- `as_bytes()` emitted the Rust UTF-8
        // of the byte marker instead, three bytes for one.
        let bytes = crate::string_bytes::literal_bytes(value);
        Ok(self.data.add_string(&bytes))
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

    /// Returns the path of the included or autoloaded file a span's code came from, or `None`
    /// for the entry file (and for a span with no source identity).
    pub(crate) fn span_source_file(&self, span: Option<crate::span::Span>) -> Option<&str> {
        let id = span?.source_id();
        if id == 0 {
            return None;
        }
        self.module.source_files.get(&id).map(String::as_str)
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

/// Returns whether the module still declares the nullary shutdown drain.
///
/// A FUNCTION-LIST question, not an instruction one: `__elephc_shutdown_run` has no PHP caller
/// off `--web`, so nothing in the instruction stream would show it. Its presence is decided
/// earlier, by `error_handling_prelude::inject_if_used` plus the forced-group rule in
/// `pipeline::compile`, and reading the surviving list here is how codegen learns the answer.
fn module_declares_shutdown_drain(module: &Module) -> bool {
    module
        .functions
        .iter()
        .any(|function| function.name == crate::names::SHUTDOWN_RUN_FUNCTION)
}

/// Decides every whole-module fact before the workers start, so `module_preset` carries them to
/// all the chunks: an unanswered one is recomputed by each of them.
pub(super) fn prefill_module_facts(module: &Module, shared: &mut SharedCodegenState) {
    use super::lower_inst::MixedStringContextMode;
    shared.module_runtime_facts(module);
    // Reads every function body, which codegen releases as it emits: decide it up front.
    shared.global_has_reference(module, "");
    shared.php_shutdown_drain(|| module_declares_shutdown_drain(module));
    super::shared_mixed_string::module_shares_mixed_string_ladder(
        module,
        &MixedStringContextMode::Result,
        shared,
    );
    super::shared_mixed_string::module_shares_mixed_string_ladder(
        module,
        &MixedStringContextMode::Stdout,
        shared,
    );
    super::shared_count_guard::module_shares_count_guard(module, shared);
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
    // `unset($s)` keeps a string local's raw two-word slot and stores the null into it. The null
    // lives in the integer result register, so storing the string pair wrote whatever the
    // string registers last held: the just-released pointer went back into the slot, and the
    // next assignment released it again (a double free once the block had been reused).
    if target_ty.codegen_repr() == PhpType::Str
        && matches!(source_ty.codegen_repr(), PhpType::Void | PhpType::Never)
    {
        let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
        abi::emit_load_int_immediate(emitter, ptr_reg, crate::codegen::sentinels::NULL_SENTINEL);
        abi::emit_load_int_immediate(emitter, len_reg, 0);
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

#[cfg(test)]
std::thread_local! {
    /// Numeric questions codegen answered on a body's shared fallback proof.
    pub(crate) static NUMERIC_FALLBACK_QUERIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Instructions scanned to find a slot's `StoreLocal`s (`local_store_operands`).
    pub(crate) static LOCAL_STORE_SCANNED_INSTRUCTIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
