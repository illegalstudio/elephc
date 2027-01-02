//! Purpose:
//! Refuses by-reference calls whose callee would address a boxed local as a raw typed word.
//!
//! Called from:
//! - `expr::call_arg_coercion::lower_arg_with_signature` records each typed reference argument.
//! - The late-bound `new` lowerings record the constructors the runtime class can select.
//! - `function::lower_body_into_function` checks them once the body's storage is final.
//!
//! Key details:
//! - A typed parameter (`int &$a`) reads and writes the caller's storage in its own layout.
//! - A frame slot has one representation for the whole body, and a later statement can box it
//!   (`[&$x]`, `use (&$x)`, `$x++`), so the conflict is only visible after lowering.
//! - Copying in and out of a temporary would not be equivalent: the array element or closure
//!   shares the variable during the call, and the callee may keep the reference after it.
//! - A callee that only reads the parameter cannot lose a write, so its refusal is withdrawn.

use std::collections::{HashMap, HashSet};

use crate::ir::{
    Effects, Function, Immediate, InstId, Instruction, LocalSlotId, Module, Op, Terminator, ValueDef, ValueId,
};
use crate::names::is_generated_local_name;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::PhpType;

use super::context::LoweringContext;
use super::expr::{class_extends_class, constructor_signature_for_class_name};

/// One local passed to a by-reference parameter that addresses it in a raw typed layout.
pub(crate) struct TypedReferenceBinding {
    slot: LocalSlotId,
    /// The lowered argument, which the call carries as its operand.
    operand: ValueId,
    span: Span,
    param: String,
    param_ty: PhpType,
}

/// A by-reference parameter whose refusal is withdrawn if its callee never writes or keeps it.
///
/// It is resolved against the finished module, because the callee can be lowered after the call.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ReadOnlyCallee {
    function: String,
    param: usize,
    /// Whether the call passes a live, current copy, which the callee can read. Otherwise the
    /// call is harmless only if the callee ignores the parameter.
    readable: bool,
}

/// Positions of one function's instructions, indexed once for all its recorded bindings.
struct CallSites {
    /// The first call that carries each operand as a raw reference address.
    call_of_operand: HashMap<ValueId, InstId>,
    /// The block of each instruction, by index, and its position in that block.
    place_of: HashMap<InstId, (usize, usize)>,
}

impl CallSites {
    /// Indexes the calls and the block layout of `function`.
    fn new(function: &Function) -> Self {
        let mut call_of_operand = HashMap::new();
        for (index, inst) in function.instructions.iter().enumerate() {
            if passes_raw_reference_addresses(inst.op) {
                for &operand in &inst.operands {
                    call_of_operand.entry(operand).or_insert(InstId::from_raw(index as u32));
                }
            }
        }
        let place_of = function
            .blocks
            .iter()
            .enumerate()
            .flat_map(|(block, body)| {
                body.instructions.iter().enumerate().map(move |(at, &inst)| (inst, (block, at)))
            })
            .collect();
        Self { call_of_operand, place_of }
    }

    /// Returns the instructions strictly between two of the same block, in source order.
    fn between<'f>(&self, function: &'f Function, first: InstId, last: InstId) -> Option<&'f [InstId]> {
        let (block, start) = *self.place_of.get(&first)?;
        let (last_block, end) = *self.place_of.get(&last)?;
        (block == last_block && start < end)
            .then(|| &function.blocks[block].instructions[start + 1..end])
    }
}

impl ReadOnlyCallee {
    /// Describes the callee of `call_id` if it is a direct call taking `operand` once.
    fn of_call(
        function: &Function,
        function_names: &[String],
        sites: &CallSites,
        call_id: InstId,
        operand: ValueId,
    ) -> Option<Self> {
        let call = function.instruction(call_id)?;
        let (Op::Call, Some(Immediate::Data(name))) = (call.op, &call.immediate) else {
            return None;
        };
        let ValueDef::Instruction { inst: copied, .. } = function.value(operand)?.def else {
            return None;
        };
        // Evaluating a later argument can change the variable after its copy was taken, and it
        // hands the copy to a cleanup owner, which releases the operand before the call.
        let copy_is_current = sites.between(function, copied, call_id).is_some_and(|between| {
            between.iter().all(|&inst| {
                function.instruction(inst).is_some_and(|inst| {
                    !may_write_shared_storage(function, inst)
                        && !(inst.op == Op::Release && inst.operands.contains(&operand))
                })
            })
        });
        let mut positions = (0..call.operands.len()).filter(|&at| call.operands[at] == operand);
        let (param, None) = (positions.next()?, positions.next()) else {
            return None;
        };
        // Codegen passes the slot's own address for a load, and a temporary cell for the rest.
        let addressed =
            matches!(function.instruction(copied)?.op, Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue);
        Some(Self {
            function: function_names.get(name.as_raw() as usize)?.clone(),
            param,
            readable: !addressed && copy_is_current,
        })
    }

    /// Returns whether the lowered callee is proven neither to write nor to keep the parameter.
    ///
    /// Every use must be on a list of plain reads; an unknown callee or operation is not proven.
    pub(crate) fn holds_in(&self, module: &Module) -> bool {
        let Some(callee) = module.functions.iter().find(|callee| callee.name == self.function) else {
            return false;
        };
        let Some(param) = callee.params.get(self.param).filter(|param| param.by_ref) else {
            return false;
        };
        let Some(slot) = callee.locals.iter().find(|local| local.name.as_ref() == Some(&param.name))
        else {
            return false;
        };
        if callee.flags.by_ref_return || callee.flags.is_generator {
            return false;
        }
        // The copy is taken before the call, so a read made after other code ran could miss a
        // write to the caller's variable. Such a callee may only read it first, on entry.
        let runs_other_code = callee.instructions.iter().any(|inst| may_write_shared_storage(callee, inst));
        let mut views = Vec::new();
        for (index, inst) in callee.instructions.iter().enumerate() {
            match (inst.op, &inst.immediate) {
                // The entry lease of the parameter's own cell.
                (Op::RetainLocalRefCell, Some(Immediate::LocalSlotPair { first, second }))
                    if *first == slot.id && *second != slot.id => {}
                (Op::LoadLocal | Op::LoadRefCell | Op::LoadRefCellValue, Some(Immediate::LocalSlot(loaded)))
                    if *loaded == slot.id =>
                {
                    if !self.readable
                        || (runs_other_code && !reads_on_entry(callee, InstId::from_raw(index as u32)))
                    {
                        return false;
                    }
                    views.extend(inst.result);
                }
                (Op::Nop, _) => {}
                // A forwarded view still names the parameter's storage.
                (Op::Borrow | Op::Move, _)
                    if inst.operands.iter().any(|value| views.contains(value)) =>
                {
                    views.extend(inst.result);
                }
                (_, Some(immediate)) if may_name_slot(immediate, slot.id) => return false,
                _ => {}
            }
        }
        let read_only_uses = callee.instructions.iter().all(|inst| {
            reads_operands_by_value(inst.op) || !inst.operands.iter().any(|value| views.contains(value))
        });
        // A view passed as a block argument would need its own tracking.
        read_only_uses
            && callee.blocks.iter().all(|block| match &block.terminator {
                Some(Terminator::Br { args, .. }) => !args.iter().any(|value| views.contains(value)),
                Some(Terminator::CondBr { then_args, else_args, .. }) => {
                    !then_args.iter().chain(else_args).any(|value| views.contains(value))
                }
                Some(Terminator::Return { .. } | Terminator::Unreachable) => true,
                _ => views.is_empty(),
            })
    }
}

/// Returns whether `load` runs in the entry block before any code that could write elsewhere.
///
/// Nothing branches back to an entry block, so its instructions run once, in order.
fn reads_on_entry(callee: &Function, load: InstId) -> bool {
    callee.blocks.iter().find(|block| block.id == callee.entry).is_some_and(|entry| {
        entry
            .instructions
            .iter()
            .take_while(|&&inst| {
                callee.instruction(inst).is_some_and(|inst| !may_write_shared_storage(callee, inst))
            })
            .any(|&inst| inst == load)
    })
}

/// Returns whether `inst` may run code that writes a variable shared with another scope: a
/// call, or a warning or destructor that reaches a user handler.
fn may_write_shared_storage(function: &Function, inst: &Instruction) -> bool {
    let bookkeeping = matches!(
        inst.op,
        Op::Nop
            | Op::ConcatReset
            | Op::RetainLocalRefCell
            | Op::StoreLocal
            | Op::PushCallOperandOwner
            | Op::PopCallOperandOwner
            | Op::Acquire
            | Op::EnsureOwned
    ) || (inst.op == Op::Release && releases_string(function, inst));
    !bookkeeping
        && inst.effects.intersects(
            Effects::WRITES_HEAP
                | Effects::WRITES_GLOBAL
                | Effects::WRITES_FS
                | Effects::WRITES_PROCESS
                | Effects::MAY_WARN
                | Effects::MAY_DEOPT
                | Effects::BLOCKING_IO
                | Effects::NETWORK_IO,
        )
}

/// Returns whether a release only drops strings, which have no destructor.
fn releases_string(function: &Function, release: &Instruction) -> bool {
    release.operands.iter().all(|&value| {
        function.value(value).is_some_and(|value| value.php_type.codegen_repr() == PhpType::Str)
    })
}

/// Returns whether `immediate` names `slot`, assuming so for the forms not listed.
fn may_name_slot(immediate: &Immediate, slot: LocalSlotId) -> bool {
    match immediate {
        Immediate::LocalSlot(named) => *named == slot,
        Immediate::LocalSlotPair { first, second } => *first == slot || *second == slot,
        Immediate::I64(_)
        | Immediate::F64(_)
        | Immediate::Bool(_)
        | Immediate::Data(_)
        | Immediate::FixedClass(_)
        | Immediate::CmpPredicate(_)
        | Immediate::CastTarget(_)
        | Immediate::RuntimeCall(_) => false,
        _ => true,
    }
}

/// Returns whether `op` only reads its operands' values, so none can be written or captured
/// through the storage it was loaded from.
fn reads_operands_by_value(op: Op) -> bool {
    matches!(
        op,
        Op::Borrow
            | Op::Move
            | Op::Acquire
            | Op::EnsureOwned
            | Op::Release
            | Op::StoreLocal
            | Op::Cast
            | Op::MixedBox
            | Op::EchoValue
            | Op::StrEq
            | Op::StrCmp
            | Op::StrLooseEq
            | Op::StrictEq
            | Op::StrictNotEq
            | Op::StrConcat
            | Op::StrLen
            | Op::StrPersist
            | Op::StrCharAt
            | Op::StrToI
            | Op::StrToF
    )
}

/// Returns whether a by-reference parameter of type `ty` addresses a raw, unboxed payload.
///
/// `mixed`, plain `array`, unions and objects accept the caller's boxed cell. An `iterable`
/// parameter reads a raw container word, so a boxed cell looked like a `null` there. A pointer
/// parameter has its own check (`LoweringContext::refuse_pointer_reference_bindings`).
fn addresses_raw_payload(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::False
            | PhpType::Str
            | PhpType::TaggedScalar
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Iterable
    )
}

/// Returns whether `op` hands its reference operands' addresses to compiled PHP code.
///
/// Builtin and descriptor calls are absent: they convert between boxed and raw storage.
fn passes_raw_reference_addresses(op: Op) -> bool {
    matches!(
        op,
        Op::Call
            | Op::FunctionVariantCall
            | Op::MethodCall
            | Op::NullsafeMethodCall
            | Op::StaticMethodCall
            | Op::ClosureCall
            | Op::ExprCall
            | Op::ObjectNew
            | Op::DynamicObjectNew
            | Op::DynamicObjectNewMixed
    )
}

/// Returns the spellings that compile instead of the refused binding.
///
/// The copy needs its cast: a plain `$copy = $x` of a boxed variable is boxed as well.
fn recovery(param: &str, ty: &PhpType) -> String {
    match ty.codegen_repr() {
        PhpType::Array(_) | PhpType::AssocArray { .. } => {
            format!("Declare the parameter as plain `array &${param}`")
        }
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str => format!(
            "Declare the parameter `mixed &${param}`, or pass a converted copy and assign it \
             back (`$copy = ({ty}) $v; ...; $v = $copy;`)"
        ),
        _ => format!("Declare the parameter `mixed &${param}`"),
    }
}

impl LoweringContext<'_, '_> {
    /// Records a by-reference argument that names a local, for the final storage check.
    ///
    /// `operand` is the lowered argument. It is matched by identity, not by its load, because a
    /// boxed local passed to a `string` parameter is first cast into a detached value.
    pub(crate) fn record_typed_reference_binding(
        &mut self,
        operand: ValueId,
        arg: &Expr,
        param: &str,
        param_ty: &PhpType,
    ) {
        if !addresses_raw_payload(param_ty) {
            return;
        }
        let mut place = arg;
        while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
            place = value;
        }
        let ExprKind::Variable(name) = &place.kind else {
            return;
        };
        let Some(slot) = self.local_slots.get(name).copied() else {
            return;
        };
        self.typed_reference_bindings.push(TypedReferenceBinding {
            slot,
            operand,
            span: place.span,
            param: param.to_string(),
            param_ty: param_ty.clone(),
        });
    }

    /// Records the typed by-reference bindings of a `new` whose class is only known at run time.
    ///
    /// `operands` are the positional arguments as the instruction carries them. `family` limits
    /// the constructors to a class and its descendants; without it any class can be selected.
    pub(crate) fn record_late_bound_constructor_bindings(
        &mut self,
        family: Option<&str>,
        args: &[Expr],
        operands: &[ValueId],
    ) {
        let mut bindings: Vec<(usize, String, PhpType)> = Vec::new();
        for (class, info) in self.classes {
            let in_family = family.is_none_or(|family| class_extends_class(self, class, family));
            if info.is_abstract || !in_family {
                continue;
            }
            let Some(sig) = constructor_signature_for_class_name(self, class) else {
                continue;
            };
            for (index, (param, param_ty)) in sig.params.iter().enumerate().take(args.len()) {
                if sig.ref_params.get(index).copied().unwrap_or(false) {
                    bindings.push((index, param.clone(), param_ty.clone()));
                }
            }
        }
        // The class table is unordered, and the first refusal is the one reported.
        bindings.sort_by_cached_key(|(index, param, ty)| (*index, param.clone(), ty.to_string()));
        for (index, param, param_ty) in bindings {
            if let Some(&operand) = operands.get(index) {
                self.record_typed_reference_binding(operand, &args[index], &param, &param_ty);
            }
        }
    }

    /// Refuses each typed by-reference binding whose local ended up in boxed `Mixed` storage.
    ///
    /// The callee would read the box pointer as its own value and overwrite the box, so the
    /// caller would see neither the write nor, for a reference kept by the callee, valid memory.
    pub(crate) fn refuse_boxed_typed_reference_bindings(&self) {
        let function = self.builder.function();
        let mut refused: HashSet<Span> = HashSet::new();
        let candidates: Vec<_> = self
            .typed_reference_bindings
            .iter()
            .filter(|binding| self.builder.local_php_type(binding.slot).codegen_repr() == PhpType::Mixed)
            .collect();
        if candidates.is_empty() {
            return;
        }
        // Both scan the whole function, so they are built once and shared by its bindings.
        let sites = CallSites::new(function);
        let storage = crate::codegen::ReferenceArgumentStorage::new(function);
        for binding in candidates {
            if refused.contains(&binding.span) {
                continue;
            }
            let Some(&call) = sites.call_of_operand.get(&binding.operand) else {
                continue;
            };
            if !storage.is_boxed(call, binding.slot) {
                continue;
            }
            refused.insert(binding.span);
            let shown = match function.locals[binding.slot.as_raw() as usize].name.as_deref() {
                Some(name) if !is_generated_local_name(name) => format!("${name}"),
                _ => "this argument".to_string(),
            };
            let unless = ReadOnlyCallee::of_call(
                function,
                &self.data.function_names,
                &sites,
                call,
                binding.operand,
            );
            super::diagnostics::refuse_unless(
                binding.span,
                &format!(
                    "{shown} cannot bind to the `{ty}` by-reference parameter ${param}: the callee \
                     reads and writes a raw `{ty}`, but {shown} is stored as a boxed `mixed` value \
                     in this scope (`[&$v]`, `use (&$v)` or `global $v` shares it, or another \
                     statement can change its type, as `++`, `= null` or `unset` can). {recovery}",
                    ty = binding.param_ty,
                    param = binding.param,
                    recovery = recovery(&binding.param, &binding.param_ty),
                ),
                unless,
            );
        }
    }
}
