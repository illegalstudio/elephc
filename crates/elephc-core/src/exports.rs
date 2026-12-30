//! The `#[Export]` ABI description shared by the exports collector and the library emitter.

use elephc_chopper::syntax::span::Span;

use crate::builtin_semantics::FunctionSig;

/// A user PHP function flagged with `#[Export]` that the library emitter must
/// expose through a C-ABI trampoline. Captured after type checking so the
/// signature and public C symbol are fully resolved.
#[derive(Clone, Debug)]
pub struct ExportedFunction {
    pub name: String,
    pub c_name: String,
    /// Source-visible signature that defines validation, headers, and the host ABI.
    pub source_sig: FunctionSig,
    /// Physical compiler signature used when the trampoline invokes the PHP body.
    pub internal_sig: FunctionSig,
    pub span: Span,
    /// Source void declaration, distinct from the runtime null representation.
    pub php_void_return: bool,
}

/// The C ABI version stamped into the rendered header (`ELEPHC_ABI_VERSION`).
pub const ELEPHC_ABI_VERSION: u32 = 3;

pub fn is_export_attribute_segment(segment: &str) -> bool {
    segment == "Export"
}

pub fn attributes_mark_export(attributes: &[elephc_chopper::syntax::parser::ast::AttributeGroup]) -> bool {
    attributes
        .iter()
        .flat_map(|group| &group.attributes)
        .any(|attr| attr.name.parts.last().is_some_and(|seg| is_export_attribute_segment(seg)))
}
