//! Purpose:
//! Tests for loop-invariant code motion: hoisting an invariant pure computation
//! into the preheader, leaving loop-carried and in-loop values in place, hoisting
//! out of a conditional loop block (speculation safety), skipping loops without a
//! preheader, and cascading a doubly-invariant value to the outer preheader.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Functions are built by hand with `elephc_ir::Builder`. Invariant operands
//!   are produced in the preheader/entry by `iadd` of constants,
//!   giving non-constant SSA values defined
//!   outside the loop.
//! - Branch-local constants stay near varying uses unless their block dominates
//!   every latch; dependencies of invariant computations still move together.

use elephc_ir::{
    validate_function, Builder, BlockId, DataPool, Effects, Function, Immediate, InstId, IrType,
    LocalKind, Op, Ownership, RuntimeCallTarget, RuntimeFnId, Terminator, ValueDef, ValueId,
};
use crate::ir_passes::driver::IrPass;
use crate::ir_passes::licm::Licm;
use elephc_core::value_model::PhpType;

/// Runs LICM over a function and reports whether it changed anything.
fn run_licm(function: &mut Function) -> bool {
    Licm.run(function, &mut DataPool::default())
}

/// Returns the block that defines `value`.
fn def_block_of(function: &Function, value: ValueId) -> BlockId {
    match function.value(value).expect("value exists").def {
        ValueDef::Instruction { block, .. } => block,
        ValueDef::BlockParam { block, .. } => block,
    }
}

/// Returns true when `block` currently contains the instruction defining `value`.
fn block_contains_def(function: &Function, block: BlockId, value: ValueId) -> bool {
    function
        .block(block)
        .map(|b| {
            b.instructions
                .iter()
                .any(|&id| function.instruction(id).and_then(|i| i.result) == Some(value))
        })
        .unwrap_or(false)
}

/// Terminates the current block with `cond_br <fresh const> -> then/els`.
fn cond_br(builder: &mut Builder<'_>, then_block: BlockId, else_block: BlockId) {
    let cond = builder.emit_const_i64(1);
    builder.terminate(Terminator::CondBr {
        cond,
        then_target: then_block,
        then_args: vec![],
        else_target: else_block,
        else_args: vec![],
    });
}

/// An `iadd` of two values defined in the preheader is loop-invariant and is
/// hoisted out of the loop body into the preheader.
#[test]
fn hoists_loop_invariant_computation() {
    let mut function = Function::new("licm".to_string(), IrType::I64, PhpType::Int);
    let (entry, body, invariant);
    {
        let mut b = Builder::new(&mut function);
        entry = b.create_named_block("entry", vec![]);
        let header = b.create_named_block("header", vec![]);
        body = b.create_named_block("body", vec![]);
        let latch = b.create_named_block("latch", vec![]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let c1 = b.emit_const_i64(5);
        let c2 = b.emit_const_i64(3);
        let a = b.emit_iadd(c1, c2);
        let c3 = b.emit_const_i64(7);
        let c4 = b.emit_const_i64(2);
        let d = b.emit_iadd(c3, c4);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(header);
        cond_br(&mut b, body, exit);

        b.position_at_end(body);
        invariant = b.emit_iadd(a, d);
        b.terminate(Terminator::Br { target: latch, args: vec![] });

        b.position_at_end(latch);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: Some(a) });
    }

    assert_eq!(def_block_of(&function, invariant), body, "starts in the body");
    assert!(run_licm(&mut function), "the invariant add is hoisted");
    assert_eq!(def_block_of(&function, invariant), entry, "hoisted into the preheader");
    assert!(!block_contains_def(&function, body, invariant), "no longer in the body");
    assert!(validate_function(&function).is_ok(), "hoisted IR is valid");
    assert!(!run_licm(&mut function), "a second run finds nothing (idempotent)");
}

/// A computation using a loop-carried header parameter is not loop-invariant and
/// is left in place.
#[test]
fn does_not_hoist_loop_carried_value() {
    let mut function = Function::new("carried".to_string(), IrType::I64, PhpType::Int);
    let (body, dependent);
    {
        let mut b = Builder::new(&mut function);
        let entry = b.create_named_block("entry", vec![]);
        let header = b.create_named_block("header", vec![(IrType::I64, PhpType::Int)]);
        body = b.create_named_block("body", vec![]);
        let latch = b.create_named_block("latch", vec![]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let c1 = b.emit_const_i64(5);
        let c2 = b.emit_const_i64(3);
        let a = b.emit_iadd(c1, c2);
        b.terminate(Terminator::Br { target: header, args: vec![c1] });

        let p = b.block_param(header, 0);
        b.position_at_end(header);
        cond_br(&mut b, body, exit);

        b.position_at_end(body);
        // Uses the loop-carried parameter `p`, so it cannot be hoisted.
        dependent = b.emit_iadd(a, p);
        b.terminate(Terminator::Br { target: latch, args: vec![] });

        b.position_at_end(latch);
        b.terminate(Terminator::Br { target: header, args: vec![a] });

        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: Some(a) });
    }

    assert!(run_licm(&mut function), "the constant condition leaves the loop");
    assert!(!run_licm(&mut function), "the varying computation remains");
    assert_eq!(def_block_of(&function, dependent), body, "the dependent add stays in the body");
}

/// An invariant computation inside a conditional block of the loop is still
/// hoisted: pure operations are safe to evaluate unconditionally in the preheader.
#[test]
fn hoists_from_conditional_loop_block() {
    let mut function = Function::new("speculate".to_string(), IrType::I64, PhpType::Int);
    let (entry, then_block, invariant);
    {
        let mut b = Builder::new(&mut function);
        entry = b.create_named_block("entry", vec![]);
        let header = b.create_named_block("header", vec![]);
        let body = b.create_named_block("body", vec![]);
        then_block = b.create_named_block("then", vec![]);
        let latch = b.create_named_block("latch", vec![]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let c1 = b.emit_const_i64(5);
        let c2 = b.emit_const_i64(3);
        let a = b.emit_iadd(c1, c2);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(header);
        cond_br(&mut b, body, exit);

        b.position_at_end(body);
        cond_br(&mut b, then_block, latch);

        b.position_at_end(then_block);
        invariant = b.emit_iadd(a, a);
        b.terminate(Terminator::Br { target: latch, args: vec![] });

        b.position_at_end(latch);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: Some(a) });
    }

    assert_eq!(def_block_of(&function, invariant), then_block, "starts in the conditional block");
    assert!(run_licm(&mut function), "pure op hoists despite conditional execution");
    assert_eq!(def_block_of(&function, invariant), entry, "hoisted into the preheader");
    assert!(validate_function(&function).is_ok());
}

/// A loop whose header is entered from two outside blocks has no detected
/// preheader, so LICM leaves its invariant computation in place.
#[test]
fn skips_loop_without_preheader() {
    let mut function = Function::new("nopre".to_string(), IrType::I64, PhpType::Int);
    let (body, invariant);
    {
        let mut b = Builder::new(&mut function);
        let entry = b.create_named_block("entry", vec![]);
        let left = b.create_named_block("left", vec![]);
        let right = b.create_named_block("right", vec![]);
        let header = b.create_named_block("header", vec![]);
        body = b.create_named_block("body", vec![]);
        let latch = b.create_named_block("latch", vec![]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let c1 = b.emit_const_i64(5);
        let c2 = b.emit_const_i64(3);
        let a = b.emit_iadd(c1, c2);
        cond_br(&mut b, left, right);

        b.position_at_end(left);
        b.terminate(Terminator::Br { target: header, args: vec![] });
        b.position_at_end(right);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(header);
        cond_br(&mut b, body, exit);

        b.position_at_end(body);
        invariant = b.emit_iadd(a, a);
        b.terminate(Terminator::Br { target: latch, args: vec![] });

        b.position_at_end(latch);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: Some(a) });
    }

    assert!(!run_licm(&mut function), "no preheader means no hoisting");
    assert_eq!(def_block_of(&function, invariant), body, "stays in the body");
}

/// A value invariant with respect to both loops is hoisted all the way to the
/// outer preheader in a single run (inner-to-outer cascade).
#[test]
fn cascades_to_outer_preheader() {
    let mut function = Function::new("nested".to_string(), IrType::I64, PhpType::Int);
    let (entry, inner_body, invariant);
    {
        let mut b = Builder::new(&mut function);
        entry = b.create_named_block("entry", vec![]);
        let outer_h = b.create_named_block("outer_h", vec![]);
        let inner_pre = b.create_named_block("inner_pre", vec![]);
        let inner_h = b.create_named_block("inner_h", vec![]);
        inner_body = b.create_named_block("inner_body", vec![]);
        let inner_latch = b.create_named_block("inner_latch", vec![]);
        let outer_latch = b.create_named_block("outer_latch", vec![]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let c1 = b.emit_const_i64(5);
        let c2 = b.emit_const_i64(3);
        let a = b.emit_iadd(c1, c2);
        b.terminate(Terminator::Br { target: outer_h, args: vec![] });

        b.position_at_end(outer_h);
        cond_br(&mut b, inner_pre, exit);
        b.position_at_end(inner_pre);
        b.terminate(Terminator::Br { target: inner_h, args: vec![] });
        b.position_at_end(inner_h);
        cond_br(&mut b, inner_body, outer_latch);
        b.position_at_end(inner_body);
        invariant = b.emit_iadd(a, a);
        b.terminate(Terminator::Br { target: inner_latch, args: vec![] });
        b.position_at_end(inner_latch);
        b.terminate(Terminator::Br { target: inner_h, args: vec![] });
        b.position_at_end(outer_latch);
        b.terminate(Terminator::Br { target: outer_h, args: vec![] });
        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: Some(a) });
    }

    assert_eq!(def_block_of(&function, invariant), inner_body, "starts in the inner body");
    assert!(run_licm(&mut function), "the doubly-invariant add is hoisted");
    assert_eq!(
        def_block_of(&function, invariant),
        entry,
        "cascades past the inner preheader to the outer preheader"
    );
    assert!(validate_function(&function).is_ok());
}

/// Builds either a diamond with a common latch or two independent back edges,
/// checking standalone materializations separately from invariant dependencies.
fn assert_conditional_materializations_stay_local(separate_latches: bool) {
    let mut function = Function::new("conditional_constants".to_string(), IrType::I64, PhpType::Int);
    let (entry, left, right, bound, left_constant, right_constant, dependency, immutable_load, invariant);
    {
        let mut b = Builder::new(&mut function);
        entry = b.create_named_block("entry", vec![]);
        let header = b.create_named_block("header", vec![(IrType::I64, PhpType::Int)]);
        let body = b.create_named_block("body", vec![]);
        left = b.create_named_block("left", vec![]);
        right = b.create_named_block("right", vec![]);
        let latch = b.create_named_block("latch", vec![(IrType::I64, PhpType::Int)]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let initial = b.emit_const_i64(0);
        let slot = b.add_local(Some("seed".to_string()), IrType::I64, PhpType::Int, elephc_ir::LocalKind::PhpLocal);
        b.emit_store_local(slot, initial);
        b.terminate(Terminator::Br { target: header, args: vec![initial] });

        b.position_at_end(header);
        let counter = b.block_param(header, 0);
        bound = b.emit_const_i64(42);
        let condition = b.emit(
            elephc_ir::Op::ICmp, vec![counter, bound],
            Some(elephc_ir::Immediate::CmpPredicate(elephc_ir::CmpPredicate::Slt)),
            IrType::I64, PhpType::Bool, elephc_ir::Ownership::NonHeap,
        ).unwrap();
        b.terminate(Terminator::CondBr {
            cond: condition, then_target: body, then_args: vec![],
            else_target: exit, else_args: vec![],
        });

        b.position_at_end(body);
        b.terminate(Terminator::CondBr {
            cond: counter, then_target: left, then_args: vec![],
            else_target: right, else_args: vec![],
        });

        b.position_at_end(left);
        left_constant = b.emit_const_i64(101);
        let left_update = b.emit_iadd(counter, left_constant);
        dependency = b.emit_const_i64(303);
        immutable_load = b.emit_load_local(slot, IrType::I64, PhpType::Int);
        invariant = b.emit_iadd(immutable_load, dependency);
        b.terminate(Terminator::Br {
            target: if separate_latches { header } else { latch }, args: vec![left_update],
        });

        b.position_at_end(right);
        right_constant = b.emit_const_i64(202);
        let right_update = b.emit_iadd(counter, right_constant);
        b.terminate(Terminator::Br {
            target: if separate_latches { header } else { latch }, args: vec![right_update],
        });

        b.position_at_end(latch);
        if separate_latches {
            b.terminate(Terminator::Unreachable);
        } else {
            let update = b.block_param(latch, 0);
            b.terminate(Terminator::Br { target: header, args: vec![update] });
        }
        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: Some(counter) });
    }

    assert!(validate_function(&function).is_ok());
    assert!(crate::ir_passes::immutable_local_loads::ImmutableLocalLoads.run(&mut function, &mut DataPool::default()));
    assert!(run_licm(&mut function));
    assert_eq!(def_block_of(&function, left_constant), left, "conditional constant stays local");
    assert_eq!(def_block_of(&function, right_constant), right, "all latches must be dominated");
    assert_eq!(def_block_of(&function, bound), entry, "mandatory loop bound still hoists");
    assert_eq!(def_block_of(&function, dependency), entry, "invariant dependency accompanies its use");
    assert_eq!(def_block_of(&function, immutable_load), entry, "immutable local loads remain eligible");
    assert_eq!(def_block_of(&function, invariant), entry, "conditional computation still hoists");
    assert!(validate_function(&function).is_ok(), "dependency order remains valid");
    assert!(!run_licm(&mut function), "placement is stable across driver iterations");
}

/// A constant used by varying work in a conditional arm must not span the loop.
#[test]
fn conditional_materializations_stay_local() {
    assert_conditional_materializations_stay_local(false);
}

/// Dominating one back edge is insufficient when another back edge bypasses it.
#[test]
fn materializations_must_dominate_every_latch() {
    assert_conditional_materializations_stay_local(true);
}

/// Builds a loop whose body calls `mb_strlen($text, $encoding)` over a
/// single-assignment string local. Returns the entry, body, load, and call values.
fn mb_strlen_loop(
    function: &mut Function,
    data: &mut DataPool,
    encoding: &str,
    extra_global_writer: bool,
) -> (BlockId, BlockId, ValueId, ValueId) {
    let text_id = data.intern_string("abcdef");
    let encoding_id = data.intern_string(encoding);
    let (entry, body, load, call);
    {
        let mut b = Builder::new(function);
        entry = b.create_named_block("entry", vec![]);
        let header = b.create_named_block("header", vec![]);
        body = b.create_named_block("body", vec![]);
        let latch = b.create_named_block("latch", vec![]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let slot = b.add_local(
            Some("text".to_string()),
            IrType::Str,
            PhpType::Str,
            LocalKind::PhpLocal,
        );
        let seed = b.emit_const_str(text_id);
        b.emit_store_local(slot, seed);
        let encoding = b.emit_const_str(encoding_id);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(header);
        cond_br(&mut b, body, exit);

        b.position_at_end(body);
        load = b.emit_load_local(slot, IrType::Str, PhpType::Str);
        call = b
            .emit_with_effects(
                Op::RuntimeCall,
                vec![load, encoding],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::MbStrlen,
                ))),
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
                RuntimeFnId::MbStrlen.effects(),
                None,
            )
            .expect("mb_strlen call");
        if extra_global_writer {
            let _ = b.emit_with_effects(
                Op::RuntimeCall,
                vec![],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::MbSubstituteCharacter,
                ))),
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
                Effects::WRITES_GLOBAL,
                None,
            );
        }
        b.terminate(Terminator::Br { target: latch, args: vec![] });

        b.position_at_end(latch);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(exit);
        b.terminate(Terminator::Return { value: Some(call) });
    }
    (entry, body, load, call)
}

/// A whitelisted explicit-UTF-8 `mb_strlen` call and its immutable string load
/// move into the preheader together.
#[test]
fn hoists_mb_strlen_call_and_its_immutable_string_load() {
    let mut data = DataPool::default();
    let mut function = Function::new("licm_mb_strlen".to_string(), IrType::I64, PhpType::Int);
    let (entry, body, load, call) = mb_strlen_loop(&mut function, &mut data, "UTF-8", false);

    assert!(crate::ir_passes::immutable_local_loads::ImmutableLocalLoads.run(
        &mut function,
        &mut data,
    ));
    assert!(run_licm_with_data(&mut function, &mut data));
    assert_eq!(def_block_of(&function, load), entry, "string load moved");
    assert_eq!(def_block_of(&function, call), entry, "mb_strlen call moved");
    assert!(!block_contains_def(&function, body, load), "no load remains");
    assert!(!block_contains_def(&function, body, call), "no call remains");
    assert!(validate_function(&function).is_ok());
}

/// A non-UTF-8 encoding keeps the call in place even though the string load itself
/// is immutable and may still move.
#[test]
fn does_not_hoist_mb_strlen_with_a_default_or_foreign_encoding() {
    let mut data = DataPool::default();
    let mut function = Function::new("licm_mb_strlen_latin1".to_string(), IrType::I64, PhpType::Int);
    let (_entry, body, _load, call) =
        mb_strlen_loop(&mut function, &mut data, "ISO-8859-1", false);

    assert!(crate::ir_passes::immutable_local_loads::ImmutableLocalLoads.run(
        &mut function,
        &mut data,
    ));
    assert!(run_licm_with_data(&mut function, &mut data));
    assert_eq!(def_block_of(&function, call), body, "the call stays in the loop");
}

/// Another call that writes process-global mbstring state keeps the admitted call
/// in the loop, because the loop's later iterations could observe a changed state.
#[test]
fn does_not_hoist_mb_strlen_across_a_global_writer() {
    let mut data = DataPool::default();
    let mut function = Function::new("licm_mb_strlen_state".to_string(), IrType::I64, PhpType::Int);
    let (_entry, body, _load, call) =
        mb_strlen_loop(&mut function, &mut data, "UTF-8", true);

    assert!(crate::ir_passes::immutable_local_loads::ImmutableLocalLoads.run(
        &mut function,
        &mut data,
    ));
    assert!(run_licm_with_data(&mut function, &mut data));
    assert_eq!(def_block_of(&function, call), body, "the state-dependent call stays");
}

/// Runs LICM against the shared literal pool used to build the fixture.
fn run_licm_with_data(function: &mut Function, data: &mut DataPool) -> bool {
    Licm.run(function, data)
}

/// Builds a loop whose body slices a single-assignment string, measures the result,
/// and releases it. Returns the entry, body, call, length, and release.
fn mb_substr_loop(
    function: &mut Function,
    data: &mut DataPool,
    extra_observer: bool,
) -> (BlockId, BlockId, ValueId, ValueId, InstId) {
    let text_id = data.intern_string("abcdefghij");
    let encoding_id = data.intern_string("UTF-8");
    let (entry, body, call, length);
    {
        let mut b = Builder::new(function);
        entry = b.create_named_block("entry", vec![]);
        let header = b.create_named_block("header", vec![]);
        body = b.create_named_block("body", vec![]);
        let latch = b.create_named_block("latch", vec![]);
        let exit = b.create_named_block("exit", vec![]);
        b.set_entry(entry);

        b.position_at_end(entry);
        let slot = b.add_local(
            Some("text".to_string()),
            IrType::Str,
            PhpType::Str,
            LocalKind::PhpLocal,
        );
        let seed = b.emit_const_str(text_id);
        b.emit_store_local(slot, seed);
        let encoding = b.emit_const_str(encoding_id);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(header);
        cond_br(&mut b, body, exit);

        b.position_at_end(body);
        let subject = b.emit_load_local(slot, IrType::Str, PhpType::Str);
        let start = b.emit_const_i64(2);
        let take = b.emit_const_i64(3);
        call = b
            .emit_with_effects(
                Op::RuntimeCall,
                vec![subject, start, take, encoding],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::MbSubstr,
                ))),
                IrType::Str,
                PhpType::Str,
                Ownership::Owned,
                RuntimeFnId::MbSubstr.effects(),
                None,
            )
            .expect("mb_substr call");
        length = b
            .emit(
                Op::StrLen,
                vec![call],
                None,
                IrType::I64,
                PhpType::Int,
                Ownership::NonHeap,
            )
            .expect("substring length");
        if extra_observer {
            let _ = b.emit(
                Op::EchoValue,
                vec![call],
                None,
                IrType::Void,
                PhpType::Void,
                Ownership::NonHeap,
            );
        }
        let _ = b.emit(
            Op::Release,
            vec![call],
            None,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
        );
        b.terminate(Terminator::Br { target: latch, args: vec![] });

        b.position_at_end(latch);
        b.terminate(Terminator::Br { target: header, args: vec![] });

        b.position_at_end(exit);
        let zero = b.emit_const_i64(0);
        b.terminate(Terminator::Return { value: Some(zero) });
    }
    let release = function
        .instructions
        .iter()
        .position(|inst| inst.op == Op::Release && inst.operands == [call])
        .map(|raw| InstId::from_raw(raw as u32))
        .expect("substring release");
    (entry, body, call, length, release)
}

/// A loop-invariant owned substring, its length observer, and its release move as
/// one preheader group so the loop body uses only the scalar length.
#[test]
fn hoists_owned_mb_substr_with_its_length_and_release() {
    let mut data = DataPool::default();
    let mut function = Function::new("licm_mb_substr".to_string(), IrType::I64, PhpType::Int);
    let (entry, body, call, length, release) = mb_substr_loop(&mut function, &mut data, false);

    assert!(crate::ir_passes::immutable_local_loads::ImmutableLocalLoads.run(
        &mut function,
        &mut data,
    ));
    assert!(run_licm_with_data(&mut function, &mut data));
    assert_eq!(def_block_of(&function, call), entry, "substring moved");
    assert_eq!(def_block_of(&function, length), entry, "length moved");
    assert!(!block_contains_def(&function, body, call), "no substring body call");
    assert!(!block_contains_def(&function, body, length), "no length body call");
    assert!(
        !function.block(body).unwrap().instructions.contains(&release),
        "release leaves the loop with its value"
    );
    assert!(validate_function(&function).is_ok());
}

/// An extra string observer forbids moving the producer, because the release
/// cannot leave the loop without freeing storage that observer still reads.
#[test]
fn does_not_hoist_owned_mb_substr_with_another_observer() {
    let mut data = DataPool::default();
    let mut function = Function::new("licm_mb_substr_observer".to_string(), IrType::I64, PhpType::Int);
    let (_entry, body, call, _length, _release) = mb_substr_loop(&mut function, &mut data, true);

    assert!(crate::ir_passes::immutable_local_loads::ImmutableLocalLoads.run(
        &mut function,
        &mut data,
    ));
    assert!(run_licm_with_data(&mut function, &mut data));
    assert_eq!(def_block_of(&function, call), body, "the observed substring stays");
}
