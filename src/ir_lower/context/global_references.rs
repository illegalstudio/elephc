//! Purpose:
//! Joins PHP references to program globals, whose value lives in a symbol instead of a frame slot.
//!
//! Called from:
//! - Reference assignment, by-reference `foreach`, closure capture, by-reference argument and
//!   `&$name` container writes in the statement and expression lowerers.
//!
//! Key details:
//! - The frame slot declared under a global's name is never written, so promoting or rebinding it
//!   leaves the global out of the reference set. Every such site works on a hidden alias instead.
//! - A global that is the SOURCE of a reference lends a share of its persistent wrapper.
//! - A global that is the TARGET has its symbol rebound to the source's wrapper. Only the main
//!   frame may do that: inside a function PHP rebinds the local name and leaves the global alone.

use super::{Immediate, LocalKind, LoweredValue, LoweringContext, Op, PhpType, Span};

impl LoweringContext<'_, '_> {
    /// Returns whether `name` is a program global whose symbol holds one boxed Mixed value.
    pub(super) fn is_boxed_program_global(&self, name: &str) -> bool {
        self.local_uses_global_storage(name)
            && self.extern_global_type(name).is_none()
            && !self.should_load_from_eval_scope(name)
            && self.global_alias_type(name) == PhpType::Mixed
    }

    /// Returns whether a reference bound to `name` here must rebind the global symbol itself.
    pub(crate) fn rebinds_program_global(&self, name: &str) -> bool {
        self.in_main
            && !crate::superglobals::is_superglobal(name)
            && self.is_boxed_program_global(name)
    }

    /// Creates a hidden reference variable that shares the storage of a program global.
    ///
    /// The value of a program global lives in its symbol, never in the frame slot declared
    /// under the same name, so binding or promoting `name` itself would leave the global out
    /// of the new reference set. The alias owns a managed cell holding a share of the global's
    /// persistent wrapper; the caller retires it with `release_ref_cell_owner`. Returns `None`
    /// for a name without boxed global storage.
    pub(crate) fn stage_global_reference_alias(
        &mut self, name: &str, span: Option<Span>,
    ) -> Option<String> {
        if !self.is_boxed_program_global(name) {
            return None;
        }
        // PHP creates an undefined variable when a reference binds it, so later reads of the name
        // must not take the undefined-variable path.
        self.declare_local(name, PhpType::Mixed);
        Some(self.stage_program_global_symbol(name, span))
    }

    /// Creates the hidden alias of `stage_global_reference_alias` for a symbol addressed by name.
    ///
    /// `$GLOBALS['name']` and `global $name` reach program storage without the frame having a
    /// global-backed local of that name.
    pub(crate) fn stage_program_global_symbol(&mut self, name: &str, span: Option<Span>) -> String {
        let (alias, _owner) = self.predeclare_returned_ref_cell_staging();
        self.adopt_program_global_reference(&alias, name, span);
        alias
    }

    /// Binds an ordinary local to a new share of a program global's persistent wrapper.
    pub(crate) fn adopt_program_global_reference(
        &mut self, target: &str, name: &str, span: Option<Span>,
    ) {
        // Declared before the binding so a loop that runs it again releases the earlier share.
        self.declare_ref_cell_owner(target, PhpType::Mixed);
        let global = self.intern_global_name(name);
        let address = self.emit_value(
            Op::LoadGlobalRefCell, Vec::new(), Some(Immediate::GlobalName(global)),
            PhpType::Pointer(None), Op::LoadGlobalRefCell.default_effects(), span,
        );
        let cell = self.emit_value(
            Op::RuntimeCall, vec![address.value],
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ReferenceCellShareStorage)),
            PhpType::Pointer(None), crate::ir_lower::effects_lookup::runtime_effects(), span,
        );
        self.adopt_returned_ref_cell_into(target, cell, PhpType::Mixed, span);
    }

    /// Rebinds a program global's symbol to the reference held by the local `source`.
    ///
    /// The symbol drops its share of the previous reference set without writing through it, so
    /// other aliases of the old storage keep their value. Returns false, emitting nothing, when
    /// `source` stores a concrete payload that the boxed symbol cannot share.
    #[must_use]
    pub(crate) fn bind_program_global_reference(
        &mut self, name: &str, source: &str, span: Option<Span>,
    ) -> bool {
        if self.local_reference_payload_type(source).codegen_repr() != PhpType::Mixed {
            return false;
        }
        // The reference marker is a MAY fact across branches; the promotion is idempotent.
        self.promote_local_ref_cell(source, span);
        let Some(slot) = self.local_slots.get(source).copied() else { return false; };
        let cell = self.emit_value(
            Op::LoadLocalRefCellPtr, Vec::new(), Some(Immediate::LocalSlot(slot)),
            PhpType::Pointer(None), Op::LoadLocalRefCellPtr.default_effects(), span,
        );
        self.bind_program_global_cell(name, cell, span);
        true
    }

    /// Publishes one Mixed reference cell's wrapper as the storage of a program global.
    fn bind_program_global_cell(&mut self, name: &str, cell: LoweredValue, span: Option<Span>) {
        self.clear_static_callable_local(name);
        self.clear_fiber_start_sig(name);
        let kind = self.local_kinds.get(name).copied().unwrap_or(LocalKind::PhpLocal);
        let slot = self.declare_local_with_kind(name, PhpType::Mixed, kind);
        self.set_local_type(name, PhpType::Mixed);
        let global = self.intern_global_name(name);
        self.emit_void(
            Op::BindGlobalReference, vec![cell.value], Some(Immediate::GlobalName(global)),
            Op::BindGlobalReference.default_effects(), span,
        );
        self.initialized_slots.insert(slot);
    }
}
