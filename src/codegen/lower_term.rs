//! Purpose:
//! Lowers EIR block terminators into jumps, returns, exits, and fatal termination paths.
//!
//! Called from:
//! - `crate::codegen::block_emit`.
//!
//! Key details:
//! - Fatal terminators write their data-pool diagnostic to stderr and exit.
//! - Throw terminators publish `_exc_value` and enter the shared exception unwinder.
//! - Unreachable terminators emit target-native trap instructions.
//! - Generator suspension remains an explicit unsupported Phase 04 path.

use crate::codegen::platform::Arch;
use crate::ir::{
    BlockId, BranchSite, BranchSiteKind, CmpPredicate, DataId, IrType, Op, SwitchCase,
    Terminator, ValueId,
};
use crate::types::PhpType;

use crate::codegen::abi;

use super::context::FunctionContext;
use super::frame;
use super::return_ownership;
use super::{CodegenIrError, Result};

/// Lowers one EIR terminator.
///
/// `block_id` identifies the function-local block whose terminator this is; a
/// source-level conditional branch site recorded for that block gets two edge
/// guards and an `@branch` metadata marker.
pub(super) fn lower_terminator(
    ctx: &mut FunctionContext<'_>,
    block_id: BlockId,
    term: &Terminator,
) -> Result<()> {
    match term {
        Terminator::Return { value: None } => {
            if ctx.is_main {
                if ctx.web {
                    frame::emit_web_handler_epilogue(ctx);
                } else {
                    frame::emit_main_epilogue(ctx);
                }
            } else {
                frame::emit_function_return_epilogue(
                    ctx,
                    None,
                    return_ownership::ReturnOwnershipStatus::Static(true),
                );
            }
            Ok(())
        }
        Terminator::Return { value: Some(value) } => {
            if ctx.function.flags.by_ref_return {
                // A by-reference-returning function hands back the reference-cell pointer
                // (`$x = &f()` aliases it). The pointer is a single machine word regardless of
                // the aliased element type, so place it in the integer result register rather
                // than splitting a `Str`/`Float` declared return across the string/float regs.
                // The returned value is the `Pointer` SSA result `acquire_ref_cell` published:
                // the exact address it selected and validated, read back here as a SNAPSHOT.
                // Loading it, instead of rematerializing the returned variable's CURRENT cell,
                // is what keeps the acquisition and the returned reference identical when a
                // fallthrough `finally` rebound that variable in between (PHP snapshots the
                // same way, with `MAKE_REF` before the finally). The frame's lease slot is the
                // separate managed OWNER. Each return site keeps its own pending lease, and
                // cleanup retires every lease except the one belonging to this snapshot.
                // A borrowed cell leaves its lease zero while still returning this snapshot.
                if !matches!(ctx.value_php_type(*value)?, PhpType::Pointer(_)) {
                    return Err(CodegenIrError::invalid_module(
                        "by-reference return requires a captured pointer value",
                    ));
                }
                let int_reg = abi::int_result_reg(ctx.emitter);
                ctx.load_value_to_reg(*value, int_reg)?;
                let owner = frame::reference_returns::owner_slot(ctx.function, *value)
                    .ok_or_else(|| CodegenIrError::invalid_module(
                        "by-reference return snapshot has no matching reference-cell lease slot"))?;
                frame::emit_function_return_epilogue(
                    ctx,
                    Some(owner),
                    return_ownership::ReturnOwnershipStatus::Static(false),
                );
                return Ok(());
            }
            let skip_return_slot = frame::return_cleanup_skip_slot(ctx, *value);
            let source_ty = ctx.load_value_to_result(*value)?;
            if ctx.is_main {
                // The top-level script's return value is discarded (PHP only uses
                // a top-level `return <expr>;` as an include's return value); the
                // expression's side effects already ran, so just run the entry
                // epilogue exactly like a bare `return;`.
                if ctx.web {
                    frame::emit_web_handler_epilogue(ctx);
                } else {
                    frame::emit_main_epilogue(ctx);
                }
                return Ok(());
            }
            if ctx.function.return_php_type.codegen_repr() == PhpType::TaggedScalar {
                super::lower_inst::coerce_loaded_value_to_tagged_scalar(ctx, &source_ty)?;
            }
            let source_ownership =
                return_ownership::classify_return_value(ctx, *value, skip_return_slot)?;
            let return_ownership = return_ownership::normalize_loaded_return_representation(
                ctx,
                &source_ty,
                source_ownership,
            );
            frame::emit_function_return_epilogue(ctx, skip_return_slot, return_ownership);
            Ok(())
        }
        Terminator::Unreachable => {
            lower_unreachable(ctx);
            Ok(())
        }
        Terminator::Br { target, args } => {
            // A logical path terminal owns the branch: the hidden state word
            // selects exactly one full-prefix counter before the edge is taken.
            if lower_path_terminal_dispatch(ctx, block_id, *target, args)? {
                return Ok(());
            }
            if ctx.shared.debug_build {
                if let Some((index, edge)) = dynamic_switch_default_site(ctx, block_id) {
                    let edge_count = branch_edge_count(&ctx.function.branch_sites[index])
                        .expect("dynamic switch branch has a known edge count");
                    let sites = branch_sites(ctx, index, edge_count);
                    super::debug_sites::emit_site_call(ctx, sites[edge] as usize)?;
                }
            }
            lower_branch(ctx, block_id, *target, args, "br")?;
            Ok(())
        }
        Terminator::CondBr {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => {
            // Branch coverage: a conditional leaf gets two edge guards; a
            // dynamic-switch case check gets only a match-edge guard and its
            // default branch gets the last switch edge. Compiler-internal
            // CondBrs (guards, null checks, cleanup) match none of these sites.
            let conditional_guards = if ctx.shared.debug_build {
                conditional_branch_site(ctx, block_id).map(|index| {
                    let sites = branch_sites(ctx, index, 2);
                    (sites[0], sites[1])
                })
            } else {
                None
            };
            let dynamic_case_site = if ctx.shared.debug_build && conditional_guards.is_none() {
                dynamic_switch_case_site(ctx, block_id).map(|(index, edge)| {
                    let edge_count = branch_edge_count(&ctx.function.branch_sites[index])
                        .expect("dynamic switch branch has a known edge count");
                    let sites = branch_sites(ctx, index, edge_count);
                    sites[edge]
                })
            } else {
                None
            };
            let condition = if let Some((arith, _)) = ctx.machine_layout.fused_overflow {
                BranchCondition::Overflow {
                    kind: super::lower_inst::emit_fused_overflow(ctx, arith)?,
                    inverted: false,
                }
            } else {
                match ctx.machine_layout.fused_compare {
                    Some(compare) => match ctx.function.instruction(compare).map(|inst| inst.op) {
                        Some(Op::ICmp) => BranchCondition::IntegerFlags(
                            super::lower_inst::emit_fused_int_compare(ctx, compare)?,
                        ),
                        Some(Op::FCmp) => BranchCondition::FloatFlags {
                            predicate: super::lower_inst::emit_fused_float_compare(ctx, compare)?,
                            inverted: false,
                        },
                        _ => {
                            return Err(CodegenIrError::invalid_module(
                                "fused compare must be an integer or float compare",
                            ));
                        }
                    },
                    None => {
                        ctx.load_value_to_result(*cond)?;
                        BranchCondition::ResultNonzero
                    }
                }
            };
            validate_block_args(ctx, *then_target, then_args, "cond_br then")?;
            validate_block_args(ctx, *else_target, else_args, "cond_br else")?;
            let then_label = ctx.block_label_for_id(*then_target)?;
            let else_label = ctx.block_label_for_id(*else_target)?;
            let then_edge = edge_label(ctx, then_args, &then_label, "cond_then_args");
            let else_edge = edge_label(ctx, else_args, &else_label, "cond_else_args");
            if let Some((then_site, else_site)) = conditional_guards {
                let then_guard = ctx.next_label("branch_then");
                let else_guard = ctx.next_label("branch_else");
                emit_conditional_jump(ctx, condition, &then_guard)?;
                abi::emit_jump(ctx.emitter, &else_guard);
                ctx.emitter.label(&then_guard);
                super::debug_sites::emit_site_call(ctx, then_site as usize)?;
                abi::emit_jump(ctx.emitter, &then_edge);
                ctx.emitter.label(&else_guard);
                super::debug_sites::emit_site_call(ctx, else_site as usize)?;
                abi::emit_jump(ctx.emitter, &else_edge);
            } else if let Some(case_site) = dynamic_case_site {
                let then_guard = ctx.next_label("branch_case");
                let else_guard = ctx.next_label("branch_case_else");
                emit_conditional_jump(ctx, condition, &then_guard)?;
                abi::emit_jump(ctx.emitter, &else_guard);
                ctx.emitter.label(&then_guard);
                super::debug_sites::emit_site_call(ctx, case_site as usize)?;
                abi::emit_jump(ctx.emitter, &then_edge);
                ctx.emitter.label(&else_guard);
                abi::emit_jump(ctx.emitter, &else_edge);
            } else {
                // Edge-copy stubs are emitted right after the branch, so only a stub-free
                // `cond_br` can fall through into the block laid out next.
                let fallthrough = if then_args.is_empty() && else_args.is_empty() {
                    ctx.fallthrough_label()
                } else {
                    None
                };
                if fallthrough.as_deref() == Some(then_label.as_str()) {
                    // The then-block is laid out next: branch away only on the inverted condition.
                    emit_conditional_jump(ctx, condition.inverted(), &else_edge)?;
                } else {
                    emit_conditional_jump(ctx, condition, &then_edge)?;
                    if fallthrough.as_deref() != Some(else_label.as_str()) {
                        abi::emit_jump(ctx.emitter, &else_edge);
                    }
                }
            }
            emit_edge_args(ctx, &then_edge, *then_target, then_args, "cond_br then")?;
            emit_edge_args(ctx, &else_edge, *else_target, else_args, "cond_br else")?;
            Ok(())
        }
        Terminator::Switch {
            scrutinee,
            cases,
            default,
            default_args,
        } => lower_switch(ctx, block_id, *scrutinee, cases, *default, default_args),
        Terminator::Throw { value } => lower_throw_value(ctx, *value),
        Terminator::Fatal { message } => lower_fatal(ctx, *message),
        Terminator::GeneratorSuspend { .. } => {
            Err(CodegenIrError::unsupported("generator_suspend terminator"))
        }
    }
}

/// Lowers a throw value by publishing it to the runtime exception slot and unwinding.
pub(super) fn lower_throw_value(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    let ty = ctx.load_value_to_result(value)?;
    if matches!(ty.codegen_repr(), PhpType::Object(_)) {
        abi::emit_store_reg_to_symbol(ctx.emitter, abi::int_result_reg(ctx.emitter), "_exc_value", 0);
        abi::emit_call_label(ctx.emitter, "__rt_throw_current");
        return Ok(());
    }
    if matches!(ty.codegen_repr(), PhpType::Mixed) {
        // After eval, an unknown class instance is represented as Mixed. PHP validates the
        // runtime object against Throwable before entering the unwinder.
        let throwable_interface_id = ctx
            .module
            .interface_infos
            .get("Throwable")
            .map(|interface| interface.interface_id)
            .ok_or_else(|| CodegenIrError::unsupported("Throwable interface metadata is unavailable for mixed throw"))?;
        let invalid_label = ctx.next_label("throw_mixed_invalid");
        let non_throwable_label = ctx.next_label("throw_mixed_non_throwable");
        let done_label = ctx.next_label("throw_mixed_done");
        ctx.load_value_to_reg(value, abi::int_result_reg(ctx.emitter))?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.comment("-- validate the Mixed throw tag and class --");
                ctx.emitter.instruction("cmp x0, #6");                          // only Mixed's object tag can be checked for Throwable membership
                ctx.emitter.instruction(&format!("b.ne {invalid_label}"));      // non-object boxes raise PHP Error with the scalar diagnostic
                ctx.emitter.instruction("ldr x0, [x1]");                        // pass the runtime class id to the interface checker
                abi::emit_load_int_immediate(ctx.emitter, "x1", throwable_interface_id as i64);
                abi::emit_load_int_immediate(ctx.emitter, "x2", 1);            // request interface matching for Throwable
            }
            Arch::X86_64 => {
                ctx.emitter.comment("-- validate the Mixed throw tag and class --");
                ctx.emitter.instruction("cmp rax, 6");                          // only Mixed's object tag can be checked for Throwable membership
                ctx.emitter.instruction(&format!("jne {invalid_label}"));       // non-object boxes raise PHP Error with the scalar diagnostic
                ctx.emitter.instruction("mov rdi, QWORD PTR [rdi]");            // pass the runtime class id to the interface checker
                abi::emit_load_int_immediate(ctx.emitter, "rsi", throwable_interface_id as i64);
                abi::emit_load_int_immediate(ctx.emitter, "rdx", 1);           // request interface matching for Throwable
            }
        }
        abi::emit_call_label(ctx.emitter, "__rt_class_implements_interface");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.comment("-- transfer the boxed Throwable to the exception slot --");
                ctx.emitter.instruction(&format!("cbz x0, {non_throwable_label}")); // reject ordinary objects with the non-Throwable diagnostic
            }
            Arch::X86_64 => {
                ctx.emitter.comment("-- transfer the boxed Throwable to the exception slot --");
                ctx.emitter.instruction("test rax, rax");                       // did the runtime class implement Throwable?
                ctx.emitter.instruction(&format!("jz {non_throwable_label}"));  // reject ordinary objects with the non-Throwable diagnostic
            }
        }
        ctx.load_value_to_reg(value, abi::int_result_reg(ctx.emitter))?;
        abi::emit_call_label(ctx.emitter, "__rt_throwable_take_boxed");
        abi::emit_store_reg_to_symbol(ctx.emitter, abi::int_result_reg(ctx.emitter), "_exc_value", 0);
        abi::emit_call_label(ctx.emitter, "__rt_throw_current");
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&invalid_label);
        ctx.emitter.comment("-- release a non-object thrown box before raising Error --");
        ctx.load_value_to_reg(value, abi::int_result_reg(ctx.emitter))?;
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        super::lower_inst::exceptions::emit_error(ctx, "Can only throw objects");
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&non_throwable_label);
        ctx.emitter.comment("-- release a non-Throwable object box before raising Error --");
        ctx.load_value_to_reg(value, abi::int_result_reg(ctx.emitter))?;
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        super::lower_inst::exceptions::emit_error(
            ctx, "Cannot throw objects that do not implement Throwable",
        );
        ctx.emitter.label(&done_label);
        return Ok(());
    }

    Err(CodegenIrError::unsupported(format!("throw for PHP type {:?}", ty)))
}

/// Lowers an unconditional branch and copies any target block parameters.
///
/// No jump is emitted when the target block is laid out immediately after this one.
fn lower_branch(
    ctx: &mut FunctionContext<'_>,
    source: BlockId,
    target: BlockId,
    args: &[ValueId],
    context: &str,
) -> Result<()> {
    materialize_block_args(ctx, target, args, context)?;
    if try_emit_rotated_loop_branch(ctx, source)? {
        return Ok(());
    }
    let label = ctx.block_label_for_id(target)?;
    if ctx.fallthrough_label().as_deref() != Some(label.as_str()) {
        abi::emit_jump(ctx.emitter, &label);
    }
    Ok(())
}

/// Re-emits an eligible loop header's integer test at a latch and branches to the
/// header's then/else targets, skipping the header jump on the back edge.
fn try_emit_rotated_loop_branch(
    ctx: &mut FunctionContext<'_>,
    source: BlockId,
) -> Result<bool> {
    let Some(plan) = ctx.rotated_loop_branches.get(&source).copied() else {
        return Ok(false);
    };
    let predicate = super::lower_inst::emit_fused_int_compare(ctx, plan.compare)?;
    let then_label = ctx.block_label_for_id(plan.then_target)?;
    let else_label = ctx.block_label_for_id(plan.else_target)?;
    emit_conditional_jump(
        ctx,
        BranchCondition::IntegerFlags(predicate),
        &then_label,
    )?;
    abi::emit_jump(ctx.emitter, &else_label);
    Ok(true)
}

/// What a lowered `cond_br` tests to select its then-edge.
#[derive(Clone, Copy)]
enum BranchCondition {
    /// The materialized boolean in the integer result register is nonzero.
    ResultNonzero,
    /// The materialized boolean in the integer result register is zero.
    ResultZero,
    /// The flags of a fused integer compare satisfy the predicate.
    IntegerFlags(CmpPredicate),
    /// The flags of a fused float compare satisfy the predicate or its exact logical inverse.
    FloatFlags {
        predicate: CmpPredicate,
        inverted: bool,
    },
    /// The flags of a fused signed overflow test select the then-edge when overflow occurred.
    Overflow {
        kind: super::lower_inst::OverflowBranch,
        inverted: bool,
    },
}

impl BranchCondition {
    /// Returns the condition that holds exactly when `self` does not.
    fn inverted(self) -> Self {
        match self {
            Self::ResultNonzero => Self::ResultZero,
            Self::ResultZero => Self::ResultNonzero,
            Self::IntegerFlags(predicate) => {
                Self::IntegerFlags(invert_int_predicate(predicate))
            }
            Self::FloatFlags { predicate, inverted } => {
                Self::FloatFlags { predicate, inverted: !inverted }
            }
            Self::Overflow { kind, inverted } => Self::Overflow { kind, inverted: !inverted },
        }
    }
}

/// Returns the integer predicate that is true exactly when `predicate` is false.
///
/// Only used for fused integer compares, where there is no unordered (NaN) outcome.
fn invert_int_predicate(predicate: CmpPredicate) -> CmpPredicate {
    use CmpPredicate::*;
    match predicate {
        Eq => Ne,
        Ne => Eq,
        Slt => Sge,
        Sge => Slt,
        Sle => Sgt,
        Sgt => Sle,
        Olt => Oge,
        Oge => Olt,
        Ole => Ogt,
        Ogt => Ole,
    }
}

/// Branches to `label` when `condition` holds and falls through otherwise.
///
/// AArch64 flag branches use the wide form (an inverted short skip over `b`), keeping the full
/// unconditional range in very large functions; the machine peephole folds it back into one
/// `b.cond` once the function is proven small enough.
fn emit_conditional_jump(
    ctx: &mut FunctionContext<'_>,
    condition: BranchCondition,
    label: &str,
) -> Result<()> {
    match condition {
        BranchCondition::ResultNonzero => abi::emit_branch_if_int_result_nonzero(ctx.emitter, label),
        BranchCondition::ResultZero => abi::emit_branch_if_int_result_zero(ctx.emitter, label),
        BranchCondition::IntegerFlags(predicate) => {
            let arch = ctx.emitter.target.arch;
            match arch {
                Arch::AArch64 => {
                    let skip = super::lower_inst::int_condition_suffix(
                        arch,
                        invert_int_predicate(predicate),
                    )?;
                    ctx.emitter.instruction(&format!("b.{skip} 1f"));           // skip the far branch when the fused compare fails
                    ctx.emitter.instruction(&format!("b {label}"));             // take the edge selected by the fused compare
                    ctx.emitter.label("1");
                }
                Arch::X86_64 => {
                    let taken = super::lower_inst::int_condition_suffix(arch, predicate)?;
                    ctx.emitter.instruction(&format!("j{taken} {label}"));      // branch on the fused compare flags without a boolean
                }
            }
        }
        BranchCondition::FloatFlags { predicate, inverted } => {
            let arch = ctx.emitter.target.arch;
            ctx.emitter.comment("-- branch on fused float comparison --");
            match arch {
                Arch::AArch64 => {
                    let skip = super::lower_inst::float_branch_condition_suffix(
                        arch,
                        predicate,
                        !inverted,
                    )?;
                    ctx.emitter.instruction(&format!("b.{skip} 1f"));           // skip the far branch when the fused float condition fails
                    ctx.emitter.instruction(&format!("b {label}"));             // take the edge selected by the fused float compare
                    ctx.emitter.label("1");
                }
                Arch::X86_64 => {
                    let taken = super::lower_inst::float_branch_condition_suffix(
                        arch,
                        predicate,
                        inverted,
                    )?;
                    ctx.emitter.instruction(&format!("j{taken} {label}"));      // branch on float flags with unordered-aware polarity
                }
            }
        }
        BranchCondition::Overflow { kind, inverted } => {
            ctx.emitter.comment("-- branch on signed overflow flags --");
            match (ctx.emitter.target.arch, kind, inverted) {
                (Arch::AArch64, super::lower_inst::OverflowBranch::Signed, false) => {
                    ctx.emitter.instruction("b.vc 1f");                         // skip the far branch when the signed result fits
                    ctx.emitter.instruction(&format!("b {label}"));             // take the edge selected by signed overflow
                    ctx.emitter.label("1");
                }
                (Arch::AArch64, super::lower_inst::OverflowBranch::Signed, true) => {
                    ctx.emitter.instruction("b.vs 1f");                         // skip the far branch when the signed result overflows
                    ctx.emitter.instruction(&format!("b {label}"));             // take the edge selected by an in-range signed result
                    ctx.emitter.label("1");
                }
                (Arch::AArch64, super::lower_inst::OverflowBranch::NotEqual, false) => {
                    ctx.emitter.instruction("b.eq 1f");                         // skip the far branch when the product fits
                    ctx.emitter.instruction(&format!("b {label}"));             // take the edge selected by a product that does not fit
                    ctx.emitter.label("1");
                }
                (Arch::AArch64, super::lower_inst::OverflowBranch::NotEqual, true) => {
                    ctx.emitter.instruction("b.ne 1f");                         // skip the far branch when the product does not fit
                    ctx.emitter.instruction(&format!("b {label}"));             // take the edge selected by a product that fits
                    ctx.emitter.label("1");
                }
                (Arch::X86_64, super::lower_inst::OverflowBranch::Signed, false) => {
                    ctx.emitter.instruction(&format!("jo {label}"));            // branch when signed arithmetic sets the overflow flag
                }
                (Arch::X86_64, super::lower_inst::OverflowBranch::Signed, true) => {
                    ctx.emitter.instruction(&format!("jno {label}"));           // branch when signed arithmetic fits in an integer
                }
                (Arch::X86_64, super::lower_inst::OverflowBranch::NotEqual, false) => {
                    ctx.emitter.instruction(&format!("jne {label}"));           // branch when the product high half is not a sign extension
                }
                (Arch::X86_64, super::lower_inst::OverflowBranch::NotEqual, true) => {
                    ctx.emitter.instruction(&format!("je {label}"));            // branch when the product high half is a sign extension
                }
            }
        }
    }
    Ok(())
}

/// Emits a target-native trap for a block that should never execute.
fn lower_unreachable(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("udf #0");                                  // trap if an unreachable EIR block is entered
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("ud2");                                     // trap if an unreachable EIR block is entered
        }
    }
}

/// Lowers an unrecoverable fatal diagnostic and process exit.
fn lower_fatal(ctx: &mut FunctionContext<'_>, message: DataId) -> Result<()> {
    let (message_label, message_len) = ctx.intern_string_data(message)?;
    ctx.emitter.blank();
    ctx.emitter.comment("fatal");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #2");                              // fd = stderr for the EIR fatal diagnostic
            ctx.emitter.adrp("x1", &message_label);
            ctx.emitter.add_lo12("x1", "x1", &message_label);
            ctx.emitter.instruction(&format!("mov x2, #{}", message_len));      // pass the EIR fatal diagnostic byte length to write
            ctx.emitter.syscall(4);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov edi, 2");                              // fd = stderr for the EIR fatal diagnostic
            abi::emit_symbol_address(ctx.emitter, "rsi", &message_label);
            ctx.emitter.instruction(&format!("mov edx, {}", message_len));      // pass the EIR fatal diagnostic byte length to write
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the EIR fatal diagnostic before exiting
        }
    }
    abi::emit_exit(ctx.emitter, 1);
    Ok(())
}

/// Returns the branch-site index for a conditional in `block`.
fn conditional_branch_site(ctx: &FunctionContext<'_>, block: BlockId) -> Option<usize> {
    ctx.function.branch_sites.iter().position(|site| {
        matches!(
            &site.kind,
            BranchSiteKind::Conditional { block: candidate } if *candidate == block
        )
    })
}

/// Returns the branch-site index and case-edge index for a dynamic-switch check.
fn dynamic_switch_case_site(
    ctx: &FunctionContext<'_>,
    block: BlockId,
) -> Option<(usize, usize)> {
    ctx.function.branch_sites.iter().enumerate().find_map(|(index, site)| {
        let BranchSiteKind::DynamicSwitch { case_blocks, .. } = &site.kind else {
            return None;
        };
        case_blocks
            .iter()
            .position(|candidate| *candidate == block)
            .map(|edge| (index, edge))
    })
}

/// Returns the branch-site index and default-edge index for a dynamic-switch fallthrough.
fn dynamic_switch_default_site(
    ctx: &FunctionContext<'_>,
    block: BlockId,
) -> Option<(usize, usize)> {
    ctx.function.branch_sites.iter().enumerate().find_map(|(index, site)| {
        let BranchSiteKind::DynamicSwitch {
            case_blocks,
            default_block,
        } = &site.kind
        else {
            return None;
        };
        (*default_block == block).then_some((index, case_blocks.len()))
    })
}

/// Returns the branch-site index for a static-switch dispatch block.
fn static_switch_site(ctx: &FunctionContext<'_>, block: BlockId) -> Option<usize> {
    ctx.function.branch_sites.iter().position(|site| {
        matches!(
            &site.kind,
            BranchSiteKind::StaticSwitch { block: candidate } if *candidate == block
        )
    })
}

/// Returns the number of source edges for a non-static branch site.
fn branch_edge_count(site: &BranchSite) -> Option<usize> {
    match &site.kind {
        BranchSiteKind::Conditional { .. } => Some(2),
        BranchSiteKind::StaticSwitch { .. } => None,
        BranchSiteKind::DynamicSwitch { case_blocks, .. } => Some(case_blocks.len() + 1),
    }
}

/// Allocates one debug site per source edge and emits the `@branch` marker once.
fn branch_sites(
    ctx: &mut FunctionContext<'_>,
    site_index: usize,
    edge_count: usize,
) -> Vec<u32> {
    if let Some(sites) = ctx.branch_site_ids[site_index].as_ref() {
        return sites.clone();
    }
    let branch = ctx.function.branch_sites[site_index].clone();
    let sites: Vec<u32> = (0..edge_count)
        .map(|_| ctx.shared.next_debug_site() as u32)
        .collect();
    let span = branch.span;
    if let BranchSiteKind::Conditional { .. } = branch.kind {
        ctx.emitter.comment(&format!(
            "@branch source={} line={} col={} kind=conditional then_site={} else_site={} edges={}",
            span.source_id(),
            span.line,
            span.col,
            sites[0],
            sites[1],
            join_sites(&sites)
        ));
    } else {
        ctx.emitter.comment(&format!(
            "@branch source={} line={} col={} kind=switch edges={}",
            span.source_id(),
            span.line,
            span.col,
            join_sites(&sites)
        ));
    }
    ctx.branch_site_ids[site_index] = Some(sites.clone());
    sites
}

/// Emits the `@pathgroup`/`@path` metadata markers for logical and switch paths.
///
/// A logical group owns one dedicated counter per full prefix route, because two
/// prefixes can terminate on the same leaf edge; a switch group instead reuses
/// the branch edge counters. The markers are emitted after all blocks so every
/// switch branch site has its final site ids.
pub(super) fn emit_path_markers(ctx: &mut FunctionContext<'_>) {
    if !ctx.shared.debug_build {
        return;
    }
    let path_sites = ctx.function.path_sites.clone();
    for (index, path_site) in path_sites.iter().enumerate() {
        let kind = match path_site.kind {
            crate::ir::PathSiteKind::Logical => "logical",
            crate::ir::PathSiteKind::Switch => "switch",
        };
        let span = path_site.span;
        ctx.emitter.comment(&format!(
            "@pathgroup source={} line={} col={} kind={kind} truncated={}",
            span.source_id(),
            span.line,
            span.col,
            u8::from(path_site.truncated)
        ));
        let sites: Vec<u32> = match path_site.kind {
            crate::ir::PathSiteKind::Logical => path_site_counters(ctx, index),
            crate::ir::PathSiteKind::Switch => {
                let Some(branch_site) = path_site.switch_branch_site else {
                    continue;
                };
                branch_sites(ctx, branch_site, path_site.paths.len())
            }
        };
        for (descriptor, site) in path_site.paths.iter().zip(sites) {
            ctx.emitter.comment(&format!(
                "@path source={} line={} col={} kind={kind} site={site} label={}",
                span.source_id(),
                span.line,
                span.col,
                descriptor.label
            ));
        }
    }
}

/// Returns the dedicated counter ids for one logical path group, allocating once.
fn path_site_counters(ctx: &mut FunctionContext<'_>, site_index: usize) -> Vec<u32> {
    if let Some(sites) = ctx.path_site_ids[site_index].as_ref() {
        return sites.clone();
    }
    let count = ctx.function.path_sites[site_index].paths.len();
    let sites: Vec<u32> = (0..count)
        .map(|_| ctx.shared.next_debug_site() as u32)
        .collect();
    ctx.path_site_ids[site_index] = Some(sites.clone());
    sites
}

/// Returns one logical path terminal for `block`, if the block owns one.
fn logical_path_terminal(
    ctx: &FunctionContext<'_>,
    block: BlockId,
) -> Option<(usize, crate::ir::PathTerminal)> {
    ctx.function
        .path_sites
        .iter()
        .enumerate()
        .find_map(|(index, site)| {
            (site.kind == crate::ir::PathSiteKind::Logical)
                .then(|| site.terminals.iter().find(|terminal| terminal.block == block))
                .flatten()
                .map(|terminal| (index, terminal.clone()))
        })
}

/// Lowers a logical path terminal's state-mask dispatch, returning whether one ran.
fn lower_path_terminal_dispatch(
    ctx: &mut FunctionContext<'_>,
    block_id: BlockId,
    target: BlockId,
    args: &[ValueId],
) -> Result<bool> {
    if !ctx.shared.debug_build {
        return Ok(false);
    }
    let Some((site_index, terminal)) = logical_path_terminal(ctx, block_id) else {
        return Ok(false);
    };
    let Some(state_slot) = ctx.function.path_sites[site_index].state_local else {
        return Ok(false);
    };
    let sites = path_site_counters(ctx, site_index);
    let target_label = ctx.block_label_for_id(target)?;
    let edge = if args.is_empty() {
        target_label.clone()
    } else {
        edge_label(ctx, args, &target_label, "path_terminal_args")
    };
    ctx.load_local_to_result(state_slot)?;
    let state_reg = abi::int_result_reg(ctx.emitter).to_string();
    let mask_reg = abi::secondary_scratch_reg(ctx.emitter);
    for path_index in &terminal.paths {
        let Some(descriptor) = ctx.function.path_sites[site_index].paths.get(*path_index) else {
            continue;
        };
        let Some(site) = sites.get(*path_index) else {
            continue;
        };
        let next = ctx.next_label("path_next");
        let matched = ctx.next_label("path_match");
        abi::emit_load_int_immediate(ctx.emitter, mask_reg, descriptor.mask as i64);
        ctx.emitter.instruction(                                                // compare this route's state mask with the live path state
            &format!("cmp {}, {}", state_reg, mask_reg)
        );
        match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.emitter.instruction(&format!("b.ne {}", next)), // not this full-prefix route
            Arch::X86_64 => ctx.emitter.instruction(&format!("jne {}", next)),  // not this full-prefix route
        }
        ctx.emitter.label(&matched);
        super::debug_sites::emit_site_call(ctx, *site as usize)?;
        abi::emit_jump(ctx.emitter, &edge);
        ctx.emitter.label(&next);
    }
    // A truncated plan can leave a state the recorded masks do not describe; the
    // branch must still be taken, so an unmatched state follows the edge without
    // crediting any full path.
    abi::emit_jump(ctx.emitter, &edge);
    if !args.is_empty() {
        ctx.emitter.label(&edge);
        materialize_block_args(ctx, target, args, "path terminal")?;
        abi::emit_jump(ctx.emitter, &target_label);
    }
    Ok(true)
}

/// Formats site ids for one `@branch` marker.
fn join_sites(sites: &[u32]) -> String {
    sites
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// Lowers an integer switch by comparing the scrutinee against each case value in source order.
fn lower_switch(
    ctx: &mut FunctionContext<'_>,
    block_id: BlockId,
    scrutinee: ValueId,
    cases: &[SwitchCase],
    default: BlockId,
    default_args: &[ValueId],
) -> Result<()> {
    validate_block_args(ctx, default, default_args, "switch default")?;
    for case in cases {
        validate_block_args(ctx, case.target, &case.args, "switch case")?;
    }
    // A static switch has one source edge per case label plus one default edge.
    let branch_edges = if ctx.shared.debug_build {
        static_switch_site(ctx, block_id)
            .map(|index| branch_sites(ctx, index, cases.len() + 1))
    } else {
        None
    };
    ctx.load_value_to_result(scrutinee)?;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let case_reg = abi::secondary_scratch_reg(ctx.emitter);
    let mut case_edges = Vec::new();
    let mut case_guards = Vec::new();
    for (case_index, case) in cases.iter().enumerate() {
        let target_label = ctx.block_label_for_id(case.target)?;
        let branch_label = edge_label(ctx, &case.args, &target_label, "switch_case_args");
        let guard_label = branch_edges
            .as_ref()
            .map(|_| ctx.next_label("branch_switch_case"));
        abi::emit_load_int_immediate(ctx.emitter, case_reg, case.value);
        let match_label = guard_label.as_deref().unwrap_or(&branch_label);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(                                        // compare switch scrutinee with the case value
                    &format!("cmp {}, {}", result_reg, case_reg)
                );
                ctx.emitter.instruction(&format!("b.eq {}", match_label));      // branch to the matching switch case
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(                                        // compare switch scrutinee with the case value
                    &format!("cmp {}, {}", result_reg, case_reg)
                );
                ctx.emitter.instruction(&format!("je {}", match_label));        // branch to the matching switch case
            }
        }
        if let (Some(guard_label), Some(sites)) = (guard_label, branch_edges.as_ref()) {
            case_guards.push((guard_label, branch_label.clone(), sites[case_index]));
        }
        if !case.args.is_empty() {
            case_edges.push((branch_label, case.target, case.args.clone()));
        }
    }
    let default_label = ctx.block_label_for_id(default)?;
    let default_edge = edge_label(ctx, default_args, &default_label, "switch_default_args");
    if let Some(sites) = branch_edges.as_ref() {
        let default_guard = ctx.next_label("branch_switch_default");
        abi::emit_jump(ctx.emitter, &default_guard);
        for (guard_label, branch_label, site) in case_guards {
            ctx.emitter.label(&guard_label);
            super::debug_sites::emit_site_call(ctx, site as usize)?;
            abi::emit_jump(ctx.emitter, &branch_label);
        }
        ctx.emitter.label(&default_guard);
        super::debug_sites::emit_site_call(ctx, sites[cases.len()] as usize)?;
        abi::emit_jump(ctx.emitter, &default_edge);
    } else {
        abi::emit_jump(ctx.emitter, &default_edge);
    }
    emit_edge_args(ctx, &default_edge, default, default_args, "switch default")?;
    for (label, target, args) in case_edges {
        emit_edge_args(ctx, &label, target, &args, "switch case")?;
    }
    Ok(())
}

/// Returns the target label directly when an edge has no arguments, otherwise a copy-stub label.
fn edge_label(
    ctx: &mut FunctionContext<'_>,
    args: &[ValueId],
    target_label: &str,
    prefix: &str,
) -> String {
    if args.is_empty() {
        return target_label.to_string();
    }
    ctx.next_label(prefix)
}

/// Emits an edge copy stub for branch arguments and jumps to the real target block.
fn emit_edge_args(
    ctx: &mut FunctionContext<'_>,
    label: &str,
    target: BlockId,
    args: &[ValueId],
    context: &str,
) -> Result<()> {
    if args.is_empty() {
        return Ok(());
    }
    ctx.emitter.label(label);
    materialize_block_args(ctx, target, args, context)?;
    let target_label = ctx.block_label_for_id(target)?;
    abi::emit_jump(ctx.emitter, &target_label);
    Ok(())
}

/// Copies branch arguments into the target block parameter slots using parallel-move semantics.
fn materialize_block_args(
    ctx: &mut FunctionContext<'_>,
    target: BlockId,
    args: &[ValueId],
    context: &str,
) -> Result<()> {
    let params = validate_block_args(ctx, target, args, context)?;
    if args.is_empty() {
        return Ok(());
    }
    if super::parallel_moves::try_emit_scalar_block_moves(ctx, &params, args)? {
        return Ok(());
    }
    let mut arg_types = Vec::with_capacity(args.len());
    for arg in args {
        let ty = ctx.load_value_to_result(*arg)?;
        abi::emit_push_result_value(ctx.emitter, &ty);
        arg_types.push(ty);
    }
    for ((param, arg), ty) in params.iter().zip(args.iter()).zip(arg_types.iter()).rev() {
        pop_result_value(ctx, ty);
        return_ownership::normalize_loaded_block_argument(ctx, *param, *arg, ty)?;
        ctx.store_result_value(*param)?;
    }
    Ok(())
}

/// Validates that an edge supplies one storage-compatible value for each target block parameter.
fn validate_block_args(
    ctx: &FunctionContext<'_>,
    target: BlockId,
    args: &[ValueId],
    context: &str,
) -> Result<Vec<ValueId>> {
    let block = ctx
        .function
        .block(target)
        .ok_or_else(|| CodegenIrError::missing_entry("block", target.as_raw()))?;
    if block.params.len() != args.len() {
        return Err(CodegenIrError::invalid_module(format!(
            "{} supplies {} block arguments for target '{}' with {} parameters",
            context,
            args.len(),
            block.name,
            block.params.len()
        )));
    }
    for (index, (param, arg)) in block.params.iter().zip(args.iter()).enumerate() {
        let expected = value_ir_type(ctx, *param)?;
        let actual = value_ir_type(ctx, *arg)?;
        if expected != actual {
            return Err(CodegenIrError::invalid_module(format!(
                "{} argument {} has EIR type {:?}, expected {:?}",
                context, index, actual, expected
            )));
        }
    }
    Ok(block.params.clone())
}

/// Returns one value's EIR storage type or a structured backend error.
fn value_ir_type(ctx: &FunctionContext<'_>, value: ValueId) -> Result<IrType> {
    ctx.function
        .value(value)
        .map(|metadata| metadata.ir_type)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))
}

/// Restores one temporary stack value into the canonical result register(s).
fn pop_result_value(ctx: &mut FunctionContext<'_>, ty: &PhpType) {
    match ty.codegen_repr() {
        PhpType::Bool
        | PhpType::False
        | PhpType::Int
        | PhpType::Resource(_)
        | PhpType::Iterable
        | PhpType::Mixed | PhpType::DeclaredCallable
        | PhpType::Union(_)
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Buffer(_)
        | PhpType::Callable
        | PhpType::Object(_)
        | PhpType::Packed(_)
        | PhpType::Pointer(_)
        | PhpType::Narrow(_) => {
            abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
        PhpType::Float => {
            abi::emit_pop_float_reg(ctx.emitter, abi::float_result_reg(ctx.emitter));
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
        }
        PhpType::TaggedScalar => {
            abi::emit_pop_reg_pair(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter),
            );
        }
        PhpType::Void | PhpType::Never => {}
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for EIR terminator assembly lowering.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The tests construct tiny EIR modules directly so terminator opcodes can be isolated.

    use crate::codegen::platform::{Arch, Platform, Target};
    use crate::codegen::generate_user_asm_from_ir;
    use crate::ir::{
        Builder, Function, FunctionParam, Immediate, IrHeapKind, IrType, LocalKind, Module, Op,
        Ownership, SwitchCase, Terminator,
    };
    use crate::types::PhpType;

    /// Verifies ARM64 unreachable terminators lower to the Phase 04 trap opcode.
    #[test]
    fn unreachable_terminator_emits_aarch64_trap() {
        let asm = generate_unreachable_main_asm(Target::new(Platform::Linux, Arch::AArch64));

        assert!(asm.contains("udf #0"), "{asm}");
    }

    /// Verifies x86_64 unreachable terminators lower to the Phase 04 trap opcode.
    #[test]
    fn unreachable_terminator_emits_x86_64_trap() {
        let asm = generate_unreachable_main_asm(Target::new(Platform::Linux, Arch::X86_64));

        assert!(asm.contains("ud2"), "{asm}");
    }

    /// Verifies unconditional scalar branch arguments reach the allocated parameter register.
    #[test]
    fn br_arguments_are_copied_to_target_params() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).expect("supported target");
            let asm = generate_branch_arg_asm(target);
            let constant_into_home = match target.arch {
                Arch::AArch64 => "mov x12, #7",
                Arch::X86_64 => "mov rsi, 7",
            };
            // Only the destination parameter needs a home; the constant source is
            // reconstructed directly in it, with no stack round trip for the edge copy.
            assert_eq!(asm.matches(constant_into_home).count(), 1, "{name}: {asm}");
        }
    }

    /// Verifies conditional branch arguments use per-edge copy stubs: both edges get their own
    /// emitted stub label and both branches target the labels that were actually emitted.
    ///
    /// The assertions are structural on purpose. Label ids come from a module-wide counter, so
    /// pinning literal numbers would make this fixture break whenever unrelated label allocation
    /// shifts rather than when edge lowering regresses.
    #[test]
    fn cond_br_arguments_emit_edge_copy_stubs() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).expect("supported target");
            let asm = generate_cond_branch_arg_main_asm(target);
            let then_edge = find_numbered_label(&asm, "_eir_main_cond_then_args");
            let else_edge = find_numbered_label(&asm, "_eir_main_cond_else_args");
            assert_ne!(then_edge, else_edge, "{name}: {asm}");
            assert!(branches_to(&asm, &then_edge), "{name}: {asm}");
            assert!(branches_to(&asm, &else_edge), "{name}: {asm}");
        }
    }

    /// Verifies switch case and default arguments use per-edge copy stubs, with the case compare
    /// and the default fallthrough branching to the labels that were actually emitted.
    ///
    /// Structural for the same reason as `cond_br_arguments_emit_edge_copy_stubs()`.
    #[test]
    fn switch_arguments_emit_edge_copy_stubs() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).expect("supported target");
            let asm = generate_switch_arg_main_asm(target);
            let case_edge = find_numbered_label(&asm, "_eir_main_switch_case_args");
            let default_edge = find_numbered_label(&asm, "_eir_main_switch_default_args");
            assert_ne!(case_edge, default_edge, "{name}: {asm}");
            assert!(branches_to(&asm, &case_edge), "{name}: {asm}");
            // The default stub directly follows the last case compare, so it is entered by
            // fallthrough once the redundant jump to it is removed.
            assert!(
                branches_to(&asm, &default_edge) || asm.contains(&format!("{case_edge}\n{default_edge}:")),
                "{name}: {asm}"
            );
        }
    }

    /// Verifies an inliner-shaped Mixed phi promotes only its borrowed incoming edge.
    #[test]
    fn mixed_phi_return_normalizes_incoming_ownership_on_all_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).expect("supported target");
            let asm = generate_mixed_phi_return_asm(target);
            let function_start = asm
                .find("mixed_phi_return_fixture")
                .expect("fixture function label should be emitted");
            let function_return = asm[function_start..]
                .find("\n    ret\n")
                .map(|offset| function_start + offset)
                .expect("fixture function should return");
            let function_asm = &asm[function_start..function_return];

            assert_eq!(function_asm.matches("__rt_incref").count(), 1, "{name}: {function_asm}");
            match target.arch {
                Arch::AArch64 => {
                    assert!(function_asm.contains("mov x15, #1"), "{name}: {function_asm}");
                    assert!(!function_asm.contains("mov x15, xzr"), "{name}: {function_asm}");
                }
                Arch::X86_64 => {
                    assert!(function_asm.contains("mov r11d, 1"), "{name}: {function_asm}");
                    assert!(!function_asm.contains("xor r11d, r11d"), "{name}: {function_asm}");
                }
            }
        }
    }

    /// Verifies reference-cell and global storage reads publish borrowed return ownership.
    #[test]
    fn storage_backed_mixed_returns_publish_borrowed_status_on_all_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).expect("supported target");
            let asm = generate_storage_backed_mixed_return_asm(target);
            for function_name in ["ref_cell_return_fixture", "global_return_fixture"] {
                let function_start = asm.find(function_name).expect("fixture label should be emitted");
                let function_return = asm[function_start..]
                    .find("\n    ret\n")
                    .map(|offset| function_start + offset)
                    .expect("fixture function should return");
                let function_asm = &asm[function_start..function_return];
                match target.arch {
                    Arch::AArch64 => {
                        assert!(function_asm.contains("mov x15, xzr"), "{name}: {function_asm}");
                        assert!(!function_asm.contains("mov x15, #1"), "{name}: {function_asm}");
                    }
                    Arch::X86_64 => {
                        assert!(function_asm.contains("xor r11d, r11d"), "{name}: {function_asm}");
                        assert!(!function_asm.contains("mov r11d, 1"), "{name}: {function_asm}");
                    }
                }
            }
        }
    }

    /// Returns the one emitted assembly label named `<prefix>_<digits>`.
    ///
    /// Panics unless exactly one such label definition exists, so a fixture that stops emitting an
    /// edge stub (or emits it twice) still fails loudly without depending on the counter value.
    fn find_numbered_label(asm: &str, prefix: &str) -> String {
        let matches: Vec<&str> = asm
            .lines()
            .filter_map(|line| line.strip_suffix(':'))
            .filter(|name| {
                // Block labels carry the platform's assembler-local prefix (`L` on Mach-O,
                // `.L` on ELF) so they stay out of the symbol table; the stem follows it.
                // Match on the stem but keep the full name — branches target the full label.
                let stem = name
                    .strip_prefix(".L")
                    .or_else(|| name.strip_prefix('L'))
                    .unwrap_or(name);
                stem.strip_prefix(prefix)
                    .and_then(|rest| rest.strip_prefix('_'))
                    .is_some_and(|digits| {
                        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                    })
            })
            .collect();
        assert_eq!(
            matches.len(),
            1,
            "expected exactly one '{prefix}_<n>:' label, found {matches:?} in:\n{asm}"
        );
        matches[0].to_string()
    }

    /// Returns true when some instruction other than the label definition branches to `label`.
    ///
    /// Matches the label as a whole operand word so it stays mnemonic- and target-agnostic
    /// (`jne`/`jmp` on x86_64, `b.eq`/`b` on ARM64).
    fn branches_to(asm: &str, label: &str) -> bool {
        let definition = format!("{label}:");
        asm.lines()
            .filter(|line| line.trim() != definition)
            .any(|line| {
                line.split_whitespace()
                    .any(|word| word.trim_end_matches(',') == label)
            })
    }

    /// Verifies throw terminators publish `_exc_value` and call the exception unwinder.
    #[test]
    fn throw_terminator_enters_runtime_unwinder() {
        let asm = generate_throw_terminator_main_asm(Target::new(Platform::Linux, Arch::X86_64));

        assert!(asm.contains("mov QWORD PTR [rip + _exc_value], rax"), "{asm}");
        assert!(asm.contains("call __rt_throw_current"), "{asm}");
    }

    /// Verifies expression-form throw opcodes share the throw terminator runtime path.
    #[test]
    fn throw_exception_opcode_enters_runtime_unwinder() {
        let asm = generate_throw_exception_opcode_main_asm(Target::new(Platform::Linux, Arch::AArch64));

        assert!(asm.contains("_exc_value"), "{asm}");
        assert!(asm.contains("bl __rt_throw_current"), "{asm}");
    }

    /// Builds a minimal EIR main function ending in `Unreachable` and returns its ASM.
    fn generate_unreachable_main_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Unreachable);
        }
        module.add_function(function);

        generate_user_asm_from_ir(&module, false, false).expect("unreachable module should lower")
    }

    /// Builds a mixed-returning function whose phi joins a borrowed parameter and fresh cell.
    fn generate_mixed_phi_return_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new(
            "mixed_phi_return_fixture".to_string(),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
        );
        function.params.push(FunctionParam {
            name: "fresh".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Bool,
            by_ref: false,
            variadic: false,
        });
        function.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Mixed),
            php_type: PhpType::Mixed,
            by_ref: false,
            variadic: false,
        });
        let fresh_slot = function.add_local(
            Some("fresh".to_string()),
            IrType::I64,
            PhpType::Bool,
            LocalKind::PhpLocal,
        );
        let value_slot = function.add_local(
            Some("value".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            let borrowed = builder.create_named_block("borrowed", Vec::new());
            let owned = builder.create_named_block("owned", Vec::new());
            let merge = builder.create_named_block(
                "merge",
                vec![(IrType::Heap(IrHeapKind::Mixed), PhpType::Mixed)],
            );
            let merged = builder.function().block(merge).expect("merge block").params[0];
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let condition = builder.emit_load_local(fresh_slot, IrType::I64, PhpType::Bool);
            builder.terminate(Terminator::CondBr {
                cond: condition,
                then_target: owned,
                then_args: Vec::new(),
                else_target: borrowed,
                else_args: Vec::new(),
            });
            builder.position_at_end(borrowed);
            let borrowed_value = builder.emit_load_local(
                value_slot,
                IrType::Heap(IrHeapKind::Mixed),
                PhpType::Mixed,
            );
            builder.terminate(Terminator::Br {
                target: merge,
                args: vec![borrowed_value],
            });
            builder.position_at_end(owned);
            let scalar = builder.emit_const_i64(7);
            let owned_value = builder
                .emit(
                    Op::MixedBox,
                    vec![scalar],
                    None,
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::Owned,
                )
                .expect("mixed_box produces a value");
            builder.terminate(Terminator::Br {
                target: merge,
                args: vec![owned_value],
            });
            builder.position_at_end(merge);
            builder.terminate(Terminator::Return {
                value: Some(merged),
            });
        }
        module.add_function(function);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        generate_user_asm_from_ir(&module, false, false)
            .expect("mixed phi return module should lower")
    }

    /// Builds Mixed-returning functions backed by a reference cell and global storage.
    fn generate_storage_backed_mixed_return_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let global_name = module.data.intern_global_name("borrowed_return_global");

        let mut ref_cell = Function::new(
            "ref_cell_return_fixture".to_string(),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
        );
        ref_cell.params.push(FunctionParam {
            name: "value".to_string(),
            ir_type: IrType::Heap(IrHeapKind::Mixed),
            php_type: PhpType::Mixed,
            by_ref: true,
            variadic: false,
        });
        let value_slot = ref_cell.add_local(
            Some("value".to_string()),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
            LocalKind::PhpLocal,
        );
        {
            let mut builder = Builder::new(&mut ref_cell);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder
                .emit(
                    Op::LoadRefCell,
                    Vec::new(),
                    Some(Immediate::LocalSlot(value_slot)),
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::MaybeOwned,
                )
                .expect("load_ref_cell produces a value");
            builder.terminate(Terminator::Return { value: Some(value) });
        }
        module.add_function(ref_cell);

        let mut global = Function::new(
            "global_return_fixture".to_string(),
            IrType::Heap(IrHeapKind::Mixed),
            PhpType::Mixed,
        );
        {
            let mut builder = Builder::new(&mut global);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder
                .emit(
                    Op::LoadGlobal,
                    Vec::new(),
                    Some(Immediate::GlobalName(global_name)),
                    IrType::Heap(IrHeapKind::Mixed),
                    PhpType::Mixed,
                    Ownership::MaybeOwned,
                )
                .expect("load_global produces a value");
            builder.terminate(Terminator::Return { value: Some(value) });
        }
        module.add_function(global);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        generate_user_asm_from_ir(&module, false, false)
            .expect("storage-backed return module should lower")
    }

    /// Builds a `br` fixture whose returned integer block parameter needs a live register home.
    fn generate_branch_arg_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new("branch_arg_fixture".to_string(), IrType::I64, PhpType::Int);
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            let body = builder.create_named_block("body", vec![(IrType::I64, PhpType::Int)]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let value = builder.emit_const_i64(7);
            builder.terminate(Terminator::Br {
                target: body,
                args: vec![value],
            });
            builder.position_at_end(body);
            let parameter = builder.block_param(body, 0);
            builder.terminate(Terminator::Return { value: Some(parameter) });
        }
        module.add_function(function);

        let mut main = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        main.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut main);
            let entry = builder.create_named_block("entry", Vec::new());
            builder.set_entry(entry);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Return { value: None });
        }
        module.add_function(main);

        generate_user_asm_from_ir(&module, false, false).expect("branch-arg module should lower")
    }

    /// Builds a minimal `cond_br` fixture with one integer argument on each edge.
    fn generate_cond_branch_arg_main_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            let then_block = builder.create_named_block("then", vec![(IrType::I64, PhpType::Int)]);
            let else_block = builder.create_named_block("else", vec![(IrType::I64, PhpType::Int)]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let cond = builder.emit_const_bool(true);
            let then_value = builder.emit_const_i64(7);
            let else_value = builder.emit_const_i64(8);
            builder.terminate(Terminator::CondBr {
                cond,
                then_target: then_block,
                then_args: vec![then_value],
                else_target: else_block,
                else_args: vec![else_value],
            });
            builder.position_at_end(then_block);
            builder.terminate(Terminator::Unreachable);
            builder.position_at_end(else_block);
            builder.terminate(Terminator::Unreachable);
        }
        module.add_function(function);

        generate_user_asm_from_ir(&module, false, false).expect("cond-branch-arg module should lower")
    }

    /// Builds a minimal `switch` fixture with case/default block arguments.
    fn generate_switch_arg_main_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block("entry", Vec::new());
            let case_block = builder.create_named_block("case", vec![(IrType::I64, PhpType::Int)]);
            let default_block = builder.create_named_block("default", vec![(IrType::I64, PhpType::Int)]);
            builder.set_entry(entry);
            builder.position_at_end(entry);
            let scrutinee = builder.emit_const_i64(1);
            let case_value = builder.emit_const_i64(7);
            let default_value = builder.emit_const_i64(8);
            builder.terminate(Terminator::Switch {
                scrutinee,
                cases: vec![SwitchCase {
                    value: 1,
                    target: case_block,
                    args: vec![case_value],
                }],
                default: default_block,
                default_args: vec![default_value],
            });
            builder.position_at_end(case_block);
            builder.terminate(Terminator::Unreachable);
            builder.position_at_end(default_block);
            builder.terminate(Terminator::Unreachable);
        }
        module.add_function(function);

        generate_user_asm_from_ir(&module, false, false).expect("switch-arg module should lower")
    }

    /// Builds a minimal throw-terminator fixture with an object block parameter.
    fn generate_throw_terminator_main_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block(
                "entry",
                vec![(
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object("Exception".to_string()),
                )],
            );
            builder.set_entry(entry);
            let thrown = builder.block_param(entry, 0);
            builder.position_at_end(entry);
            builder.terminate(Terminator::Throw { value: thrown });
        }
        module.add_function(function);

        generate_user_asm_from_ir(&module, false, false).expect("throw terminator module should lower")
    }

    /// Builds a minimal throw-exception-opcode fixture with an object block parameter.
    fn generate_throw_exception_opcode_main_asm(target: Target) -> String {
        let mut module = Module::new(target);
        let mut function = Function::new("main".to_string(), IrType::Void, PhpType::Void);
        function.flags.is_main = true;
        {
            let mut builder = Builder::new(&mut function);
            let entry = builder.create_named_block(
                "entry",
                vec![(
                    IrType::Heap(IrHeapKind::Object),
                    PhpType::Object("Exception".to_string()),
                )],
            );
            builder.set_entry(entry);
            let thrown = builder.block_param(entry, 0);
            builder.position_at_end(entry);
            let _ = builder.emit(
                Op::ThrowException,
                vec![thrown],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
            builder.terminate(Terminator::Unreachable);
        }
        module.add_function(function);

        generate_user_asm_from_ir(&module, false, false).expect("throw opcode module should lower")
    }
}
