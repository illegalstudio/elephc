//! Purpose:
//! Defines the `BuiltinSpec` type that describes a single PHP builtin function:
//! its name, arity, type signature, and shared backend-neutral semantics.
//!
//! Called from:
//! - `crate::builtins::registry` (collected via `inventory`).
//! - Checker, optimizer, EIR lowering, ownership, callable, and runtime consumers
//!   through `crate::builtins::semantics`.
//!
//! Key details:
//! - Every builtin must submit exactly one `BuiltinSpec` via the `builtin!` macro;
//!   duplicate names are detected at registry init time.
//! - All `BuiltinSpec` fields are `'static` so the struct can be used in `const` context
//!   and stored in the `inventory`-collected registry without allocation.

// Checker hooks are public registry metadata but intentionally receive the crate-private
// checker implementation rather than exposing compiler internals as public API.
#![allow(private_interfaces)]

pub use elephc_builtin_contract::{Area, DefaultSpec, TypeSpec};
#[cfg(test)]
pub use elephc_builtin_contract::ParamSpec;

/// Context passed to a builtin's optional `check` hook during type-checking.
///
/// Gives the hook access to the checker state, the call site name, the argument
/// list, the source span, and the current type environment so it can emit
/// diagnostics and return a refined return type.
pub struct BuiltinCheckCtx<'a> {
    /// The active type checker (mutable so the hook can emit warnings and errors).
    pub checker: &'a mut crate::types::checker::Checker,
    /// The canonical lower-cased builtin name at the call site.
    pub name: &'a str,
    /// The unevaluated argument expressions passed to the builtin.
    pub args: &'a [crate::parser::ast::Expr],
    /// Shared source-to-parameter plan retained across named/default normalization.
    pub(crate) argument_plan: Option<&'a crate::types::call_args::CallArgPlan>,
    /// Source span of the call expression, for diagnostic messages.
    pub span: crate::span::Span,
    /// The type environment active at the call site.
    pub env: &'a crate::types::TypeEnv,
}

impl BuiltinCheckCtx<'_> {
    /// Returns whether argument normalization synthesized this optional parameter's default.
    pub fn argument_was_omitted(&self, parameter_index: usize) -> bool {
        matches!(
            self.argument_plan
                .and_then(|plan| plan.regular_args.get(parameter_index)),
            Some(crate::types::call_args::PlannedRegularArg::Default(_))
        )
    }
}

/// Rejects a process-spawning builtin on a target whose sandbox forbids `fork`.
///
/// On iOS every one of these exists as a libSystem symbol and links happily,
/// then fails at run time on a device — the worst place to discover it. The call
/// is refused here instead, at the exact source position, so the mistake is a
/// compile error rather than a support ticket.
///
/// Call this first from the `check:` hook of any builtin that spawns a process.
/// The set is `system`, `passthru`, `exec`, `shell_exec`, `popen`, `pclose` and the
/// `proc_open` family (`crate::builtins::proc`).
pub fn reject_if_process_spawn_forbidden(
    cx: &BuiltinCheckCtx<'_>,
) -> Result<(), crate::errors::CompileError> {
    if !cx.checker.target.forbids_process_spawn() {
        return Ok(());
    }
    Err(crate::errors::CompileError::new(
        cx.span,
        &format!(
            "{}() cannot be compiled for {}: that sandbox forbids spawning a process, \
             so the call would always fail at run time",
            cx.name,
            cx.checker.target.as_str()
        ),
    ))
}

/// A type-checking hook for a builtin that needs logic beyond the static parameter list.
///
/// The hook receives a mutable `BuiltinCheckCtx` and returns the refined return
/// `PhpType` for the call, or a `CompileError` if the call is ill-typed.
pub type CheckFn = for<'ctx, 'a> fn(
    &'ctx mut BuiltinCheckCtx<'a>,
) -> Result<crate::types::PhpType, crate::errors::CompileError>;

/// Contract source used by one AOT implementation binding.
pub enum BuiltinContractRef {
    /// Production binding joined to the canonical shared catalog.
    Shared(elephc_builtin_contract::BuiltinId),
    /// Test-only inline contract used by focused registry probes.
    #[cfg(test)]
    Inline(elephc_builtin_contract::BuiltinContract),
}

/// Complete static descriptor for one PHP builtin function.
///
/// All fields are `'static` so the spec can be declared as a `const` item and
/// collected into the inventory-based registry at link time without heap allocation.
pub struct BuiltinSpec {
    /// Shared production contract or an inline focused-test probe contract.
    pub contract: BuiltinContractRef,
    /// Shared backend-neutral semantics consumed by checker, optimizer, EIR, ownership,
    /// requirements, and callable paths.
    pub semantics: crate::builtins::semantics::BuiltinSemantics,
}

impl std::ops::Deref for BuiltinSpec {
    type Target = elephc_builtin_contract::BuiltinContract;

    /// Exposes neutral contract fields through the existing `BuiltinSpec` view.
    fn deref(&self) -> &Self::Target {
        match &self.contract {
            BuiltinContractRef::Shared(id) => match elephc_builtin_contract::lookup_id(*id) {
                Some(contract) => contract,
                // Naming the id is what turned a wall of ~1900 unrelated-looking failures into a
                // one-line diagnosis: a STALE build mixing an older `elephc-builtin-contract`
                // with an `elephc` that already referenced newly added contracts. Cargo
                // fingerprints path dependencies by mtime, so restoring sources with preserved
                // timestamps can reproduce it; `find … -exec touch {} +` forces the rebuild.
                None => panic!(
                    "AOT builtin implementation must reference a shared contract: missing id \
                     {id:?} (catalog has {} contracts -- a stale build mixes crate versions)",
                    elephc_builtin_contract::contracts().len(),
                ),
            },
            #[cfg(test)]
            BuiltinContractRef::Inline(contract) => contract,
        }
    }
}

impl BuiltinSpec {
    /// Returns the stable identity of the joined shared or inline test contract.
    pub fn id(&self) -> elephc_builtin_contract::BuiltinId {
        std::ops::Deref::deref(self).id
    }

    /// Returns the boxed-runtime ABI identity when this contract has one.
    pub fn runtime_builtin_id(&self) -> Option<elephc_builtin_contract::RuntimeBuiltinId> {
        elephc_builtin_contract::runtime_builtin_id(self.id())
    }
}

inventory::collect!(BuiltinSpec);

#[cfg(test)]
mod macro_tests {
    use crate::builtins::spec::*;
    builtin! { name: "__macro_probe", area: Types, params: [x: Int], returns: Int, semantics: crate::builtins::semantics::test_probe_semantics(), summary: "probe", internal: true }
    builtin! { name: "__macro_ext_probe", area: Types, params: [], returns: Void, semantics: crate::builtins::semantics::test_probe_semantics(), summary: "extension probe", extension: true, internal: true }

    /// Verifies macro-generated bindings join a shared contract to AOT semantics.
    #[test]
    fn macro_registers_builtin() {
        let strlen = inventory::iter::<BuiltinSpec>
            .into_iter()
            .find(|spec| spec.name == "strlen")
            .expect("strlen AOT binding must be registered");
        assert_eq!(
            strlen.id(),
            elephc_builtin_contract::BuiltinId::from_canonical_name("strlen")
        );
        assert!(matches!(
            strlen.semantics.result_ownership,
            crate::builtins::semantics::BuiltinResultOwnership::NonHeap
        ));
    }

    /// Verifies extension visibility now comes from the joined shared contract.
    #[test]
    fn macro_registers_extension_flag() {
        let strlen = inventory::iter::<BuiltinSpec>
            .into_iter()
            .find(|spec| spec.name == "strlen")
            .expect("strlen AOT binding must be registered");
        let pointer = inventory::iter::<BuiltinSpec>
            .into_iter()
            .find(|spec| spec.name == "ptr")
            .expect("ptr AOT binding must be registered");
        assert!(!strlen.extension);
        assert!(pointer.extension);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every NUL-byte path argument the neutral contract declares names a real `string`
    /// parameter, is listed in argument order, and any legacy report points at a real parameter
    /// too, so the `ValueError` text built from the contract can never be malformed.
    #[test]
    fn path_arguments_name_string_parameters_in_order() {
        let mut declared = 0;
        for spec in inventory::iter::<BuiltinSpec> {
            let mut previous = None;
            for argument in spec.path_arguments() {
                declared += 1;
                let param = spec.params.get(argument.index).unwrap_or_else(|| {
                    panic!("{}: path argument {} has no parameter", spec.name, argument.index)
                });
                assert_eq!(
                    param.ty,
                    TypeSpec::Str,
                    "{}: path argument ${} must be a string parameter",
                    spec.name,
                    param.name
                );
                assert!(
                    previous.is_none_or(|before| before < argument.index),
                    "{}: path arguments must be listed in argument order",
                    spec.name
                );
                previous = Some(argument.index);
                if let Some((_, reported)) = argument.legacy_report {
                    assert!(
                        spec.params.get(reported).is_some(),
                        "{}: legacy report names a missing parameter",
                        spec.name
                    );
                }
            }
        }
        assert!(declared >= 60, "the filesystem and process builtins declare path arguments");
    }

    /// Verifies a const BuiltinSpec can be built and read (const-friendly shape).
    #[test]
    fn const_spec_is_constructible() {
        const S: BuiltinSpec = BuiltinSpec {
            contract: BuiltinContractRef::Shared(
                elephc_builtin_contract::BuiltinId::from_canonical_name("strlen"),
            ),
            semantics: crate::builtins::semantics::test_probe_semantics(),
        };
        assert_eq!(S.name, "strlen");
        assert_eq!(S.params.len(), 1);
        assert!(matches!(
            S.semantics.result_ownership,
            crate::builtins::semantics::BuiltinResultOwnership::MayAliasArguments
        ));
    }
}
