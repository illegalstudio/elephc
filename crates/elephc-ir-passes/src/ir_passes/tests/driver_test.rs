//! Purpose:
//! Tests for the fixed-point EIR pass driver: convergence, the change protocol,
//! the non-convergence cap, and the debug-build post-pass validation gate.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Functions are built by hand with `elephc_ir::Builder`. Synthetic passes
//!   stand in for real transforms so the driver mechanics are tested in
//!   isolation. The cap-panic and validation-panic tests are debug-only because
//!   those guards compile out of `--release`.

use elephc_ir::{Builder, DataPool, Function, IrType, Terminator};
use crate::ir_passes::driver::{run_function_passes, IrPass};
use elephc_core::value_model::PhpType;

/// Runs the driver over `function` with a throwaway literal pool, mirroring the
/// real `optimize_module` call but for synthetic-pass tests that intern nothing.
fn drive(function: &mut Function, passes: &[Box<dyn IrPass>]) {
    let mut data = DataPool::default();
    run_function_passes(function, passes, &mut data);
}

/// Builds a minimal valid function: an entry block returning a constant.
fn sample_function() -> Function {
    let mut function = Function::new("sample".to_string(), IrType::I64, PhpType::Int);
    {
        let mut builder = Builder::new(&mut function);
        let entry = builder.create_named_block("entry", vec![]);
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let value = builder.emit_const_i64(7);
        builder.terminate(Terminator::Return { value: Some(value) });
    }
    function
}

/// A pass that never changes anything.
struct NoopPass;
impl IrPass for NoopPass {
    /// Returns the stable synthetic pass name reported in driver diagnostics.
    fn name(&self) -> &'static str {
        "noop"
    }
    /// Reports no changes so the driver can stop after one pass iteration.
    fn run(&self, _function: &mut Function, _data: &mut DataPool) -> bool {
        false
    }
}

/// A pass whose cheap applicability predicate rejects the sample function.
struct InapplicablePass;
impl IrPass for InapplicablePass {
    /// Returns the synthetic pass name used if the applicability gate regresses.
    fn name(&self) -> &'static str {
        "inapplicable"
    }
    /// Declares that this pass has no relevant shape to inspect in the function.
    fn is_applicable(&self, _function: &Function) -> bool {
        false
    }
    /// Panics if the driver runs a pass after its applicability predicate rejected it.
    fn run(&self, _function: &mut Function, _data: &mut DataPool) -> bool {
        panic!("inapplicable pass must not run")
    }
}

/// A pass that mutates once (appends `!` to the name) then reports stable.
struct AppendBangPass;
impl IrPass for AppendBangPass {
    /// Returns the synthetic pass name used when this pass runs.
    fn name(&self) -> &'static str {
        "append-bang"
    }
    /// Appends one marker to the function name and then converges.
    fn run(&self, function: &mut Function, _data: &mut DataPool) -> bool {
        if function.name.ends_with('!') {
            false
        } else {
            function.name.push('!');
            true
        }
    }
}

/// A pass that always reports a change, so the driver can never converge.
struct AlwaysChangePass;
impl IrPass for AlwaysChangePass {
    /// Returns the synthetic pass name used in non-convergence diagnostics.
    fn name(&self) -> &'static str {
        "always-change"
    }
    /// Always reports a change so the driver's fixed-point cap is exercised.
    fn run(&self, _function: &mut Function, _data: &mut DataPool) -> bool {
        true
    }
}

/// A pass that corrupts the IR by removing the entry block's terminator.
struct DropTerminatorPass;
impl IrPass for DropTerminatorPass {
    /// Returns the synthetic pass name used in validation diagnostics.
    fn name(&self) -> &'static str {
        "drop-terminator"
    }
    /// Removes the entry terminator and reports a change to trigger validation.
    fn run(&self, function: &mut Function, _data: &mut DataPool) -> bool {
        let entry = function.entry;
        if let Some(block) = function.block_mut(entry) {
            block.terminator = None;
        }
        true
    }
}

/// A no-op pass leaves the function untouched and the driver returns immediately.
#[test]
fn noop_pass_converges_without_change() {
    let mut function = sample_function();
    let passes: Vec<Box<dyn IrPass>> = vec![Box::new(NoopPass)];
    drive(&mut function, &passes);
    assert_eq!(function.name, "sample");
}

/// A rejected applicability predicate skips both pass execution and validation.
#[test]
fn inapplicable_pass_is_skipped() {
    let mut function = sample_function();
    let passes: Vec<Box<dyn IrPass>> = vec![Box::new(InapplicablePass)];
    drive(&mut function, &passes);
    assert_eq!(function.name, "sample");
}

/// A pass that changes once then reports stable drives the loop to a fixed point.
#[test]
fn change_once_pass_converges() {
    let mut function = sample_function();
    let passes: Vec<Box<dyn IrPass>> = vec![Box::new(AppendBangPass)];
    drive(&mut function, &passes);
    assert_eq!(function.name, "sample!", "applied exactly once and converged");
}

/// Several passes in one pipeline converge together without over-applying.
#[test]
fn multiple_passes_converge_together() {
    let mut function = sample_function();
    let passes: Vec<Box<dyn IrPass>> = vec![Box::new(AppendBangPass), Box::new(NoopPass)];
    drive(&mut function, &passes);
    assert_eq!(function.name, "sample!");
}

/// A pass that never converges trips the iteration-cap panic in debug builds.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "did not reach a fixed point")]
fn non_convergent_pass_panics_in_debug() {
    let mut function = sample_function();
    let passes: Vec<Box<dyn IrPass>> = vec![Box::new(AlwaysChangePass)];
    drive(&mut function, &passes);
}

/// A pass that produces malformed IR trips the post-pass validation gate in
/// debug builds, with the panic naming the offending pass.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "produced invalid IR")]
fn malformed_ir_pass_trips_validation_in_debug() {
    let mut function = sample_function();
    let passes: Vec<Box<dyn IrPass>> = vec![Box::new(DropTerminatorPass)];
    drive(&mut function, &passes);
}

/// `run_function_passes` reports whether it modified the function: `false` when no
/// pass fires, `true` when at least one does, and `false` again once converged. The
/// module-level fixed-point loop in `optimize_module` relies on this flag to know
/// when to stop interleaving the inliner with the per-function passes.
#[test]
fn run_function_passes_reports_whether_modified() {
    let mut data = DataPool::default();

    let noop: Vec<Box<dyn IrPass>> = vec![Box::new(NoopPass)];
    let mut unchanged = sample_function();
    assert!(
        !run_function_passes(&mut unchanged, &noop, &mut data),
        "a no-op pipeline must report no modification"
    );

    let bang: Vec<Box<dyn IrPass>> = vec![Box::new(AppendBangPass)];
    let mut changed = sample_function();
    assert!(
        run_function_passes(&mut changed, &bang, &mut data),
        "a firing pass must report a modification"
    );
    assert_eq!(changed.name, "sample!");
    assert!(
        !run_function_passes(&mut changed, &bang, &mut data),
        "re-running an already-converged function reports no modification"
    );
}

/// A pass that corrupts the IR but reports no change, so only the exit safety net sees it.
struct SilentCorruptionPass;
impl IrPass for SilentCorruptionPass {
    /// Returns the synthetic pass name, which the exit validation must not need.
    fn name(&self) -> &'static str {
        "silent-corruption"
    }
    /// Removes the entry terminator and reports no change.
    fn run(&self, function: &mut Function, _data: &mut DataPool) -> bool {
        let entry = function.entry;
        if let Some(block) = function.block_mut(entry) {
            block.terminator = None;
        }
        false
    }
}

/// Counts the validations `run_function_passes` performs over `passes` on a fresh function.
fn validations_during(passes: &[Box<dyn IrPass>]) -> usize {
    let mut function = sample_function();
    let before = elephc_ir::validate_function_call_count();
    drive(&mut function, passes);
    elephc_ir::validate_function_call_count() - before
}

/// Passes that change nothing leave the function valid, so the driver validates at most once
/// however many passes run. Validating after every applicable pass costs one call per pass.
#[test]
fn passes_that_change_nothing_validate_at_most_once() {
    let passes: Vec<Box<dyn IrPass>> = (0..8).map(|_| Box::new(NoopPass) as Box<dyn IrPass>).collect();
    assert!(validations_during(&passes) <= 1);
}

/// A reporting pass is validated right after it runs; the quiet sweep that proves the fixed point
/// adds only the single exit validation.
#[test]
fn validation_follows_reported_changes_plus_one_exit_check() {
    let passes: Vec<Box<dyn IrPass>> = vec![
        Box::new(AppendBangPass),
        Box::new(NoopPass),
        Box::new(NoopPass),
        Box::new(NoopPass),
    ];
    if cfg!(debug_assertions) {
        assert_eq!(validations_during(&passes), 2);
    }
}

/// A pass that corrupts the function without reporting it is still caught when the driver
/// leaves, with a message that blames no pass.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "no reporting pass is to blame")]
fn unreported_corruption_is_caught_when_the_driver_leaves() {
    let mut function = sample_function();
    let passes: Vec<Box<dyn IrPass>> = vec![Box::new(SilentCorruptionPass)];
    drive(&mut function, &passes);
}
