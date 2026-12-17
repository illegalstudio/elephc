//! Purpose:
//! Refines call and read effects after the complete checked EIR module has been lowered.
//! Computes no-interpreter callable summaries and attaches them to direct, static, and instance calls.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()` before final EIR validation.
//!
//! Key details:
//! - Direct-call summaries use a monotone fixed point so pure recursion remains precise.
//! - Instance dispatch unions every concrete implementation reachable from the receiver type.
//! - Dynamic eval dispatch retains full bridge effects; other unresolved targets keep defaults.

use crate::fast_hash::FastMap as HashMap;

use crate::ir::{
    Effects, Function, Immediate, Module, Op, Terminator, ValueDef, ValueId,
};
use crate::names::php_symbol_key;
use crate::types::{ClassInfo, PhpType};

mod container_stores;
mod static_calls;

use static_calls::static_call_effects;

const MAX_EFFECT_ITERATIONS: usize = 64;

/// Class-hierarchy answers every refinement iteration asks, computed once per module.
///
/// `receiver_runtime_classes` used to walk every class's parent chain per receiver, per
/// instruction, per fixpoint iteration (a fifth of a Symfony build's lowering phase).
struct ClassIndex {
    /// Each class name as it appears in a parent chain -> the concrete classes whose chain
    /// reaches it (the class itself included), in the class table's iteration order.
    concrete_descendants: crate::fast_hash::FastMap<String, Vec<String>>,
    /// Folded class key -> the class table's spelling.
    by_symbol_key: crate::fast_hash::FastMap<String, String>,
    /// Each class name as it appears in a parent chain -> every class, abstract ones included,
    /// whose chain reaches it (the class itself included), in the class table's iteration order.
    /// A `static::` call unions these; each such call walked every class's chain per round.
    subclasses: crate::fast_hash::FastMap<String, Vec<String>>,
}

impl ClassIndex {
    /// Builds the index from the checked class table.
    fn new(classes: &crate::fast_hash::FastMap<String, ClassInfo>) -> Self {
        let mut concrete_descendants: crate::fast_hash::FastMap<String, Vec<String>> =
            crate::fast_hash::FastMap::default();
        let mut by_symbol_key = crate::fast_hash::FastMap::default();
        let mut subclasses: crate::fast_hash::FastMap<String, Vec<String>> =
            crate::fast_hash::FastMap::default();
        for (candidate, class) in classes {
            by_symbol_key.entry(php_symbol_key(candidate)).or_insert_with(|| candidate.clone());
            // The walk `static_calls::class_is_same_or_subclass` made per call: the chain from the
            // class itself, cut where it loops.
            let mut current = Some(candidate.as_str());
            let mut hops = 0usize;
            while let Some(class_name) = current {
                let entry = subclasses.entry(class_name.to_string()).or_default();
                if entry.last() != Some(candidate) {
                    entry.push(candidate.clone());
                }
                hops += 1;
                if hops > classes.len() {
                    break;
                }
                current = classes.get(class_name).and_then(|class| class.parent.as_deref());
            }
            if class.is_abstract {
                continue;
            }
            let mut current = Some(candidate.as_str());
            let mut hops = 0usize;
            while let Some(class_name) = current {
                let entry = concrete_descendants.entry(class_name.to_string()).or_default();
                if entry.last() != Some(candidate) {
                    entry.push(candidate.clone());
                }
                hops += 1;
                if hops > classes.len() {
                    break;
                }
                current = classes.get(class_name).and_then(|class| class.parent.as_deref());
            }
        }
        Self { concrete_descendants, by_symbol_key, subclasses }
    }
}

/// Read-only module facts used while summarizing and rewriting instructions.
struct RefinementContext<'a> {
    data: &'a crate::ir::DataPool,
    classes: &'a crate::fast_hash::FastMap<String, ClassInfo>,
    index: &'a ClassIndex,
    summaries: &'a HashMap<String, Effects>,
    parameters: &'a HashMap<String, Vec<CallParameter>>,
    /// True when the runtime eval bridge can register subclasses absent from `classes`.
    has_dynamic_class_barrier: bool,
    /// While a summary is computed, the callee keys it read from `summaries`.
    reads: Option<&'a std::cell::RefCell<Vec<String>>>,
}

impl RefinementContext<'_> {
    /// The fixed-point summary of `key`, noted as read when the caller is being summarized.
    fn summary(&self, key: &str) -> Option<Effects> {
        if let Some(reads) = self.reads {
            reads.borrow_mut().push(key.to_string());
        }
        self.summaries.get(key).copied()
    }
}

/// Caller-visible parameter facts needed to model backend call-boundary coercions.
struct CallParameter {
    php_type: PhpType,
    by_ref: bool,
}

/// Refines every eligible instruction from whole-module callable and class metadata.
pub(super) fn refine_module(module: &mut Module) {
    let has_dynamic_class_barrier = module.required_runtime_features.eval_bridge;
    let index = ClassIndex::new(&module.class_infos);
    let parameters = call_parameters(module);
    let summaries = fixed_point_summaries(module, &index, &parameters, has_dynamic_class_barrier, true);

    let data = &module.data;
    let classes = &module.class_infos;
    let context = RefinementContext {
        data,
        classes,
        index: &index,
        summaries: &summaries,
        parameters: &parameters,
        has_dynamic_class_barrier,
        reads: None,
    };
    for function in &mut module.functions {
        refine_function(function, &context);
    }
    for function in &mut module.class_methods {
        refine_function(function, &context);
    }
    for function in &mut module.closures {
        refine_function(function, &context);
    }
    for function in &mut module.fiber_wrappers {
        refine_function(function, &context);
    }
    for function in &mut module.callback_wrappers {
        refine_function(function, &context);
    }
    for function in &mut module.extern_callback_trampolines {
        refine_function(function, &context);
    }
    for function in &mut module.runtime_callable_invokers {
        refine_function(function, &context);
    }
}

/// The caller-visible parameters of every callable body, by callable key.
fn call_parameters(module: &Module) -> HashMap<String, Vec<CallParameter>> {
    call_targets(module)
        .map(|function| {
            let hidden_prefix = usize::from(function.flags.is_static);
            let parameters = function
                .params
                .iter()
                .skip(hidden_prefix)
                .map(|parameter| CallParameter {
                    php_type: parameter.php_type.clone(),
                    by_ref: parameter.by_ref,
                })
                .collect();
            (callable_key(&function.name), parameters)
        })
        .collect::<HashMap<_, _>>()
}

/// The monotone fixed point of the callable summaries, by callable key.
///
/// A Jacobi iteration: each round summarizes bodies from the previous round's summaries. When
/// `incremental`, a body none of whose callees' summaries changed last round keeps its summary,
/// since it would read the same values and produce the same one. Most bodies settle in the first
/// round, and summarizing them all again each round was most of this pass on Symfony. The full
/// form is kept for the test that proves the two agree.
fn fixed_point_summaries(
    module: &Module,
    index: &ClassIndex,
    parameters: &HashMap<String, Vec<CallParameter>>,
    has_dynamic_class_barrier: bool,
    incremental: bool,
) -> HashMap<String, Effects> {
    let mut summaries = call_targets(module)
        .map(|function| (callable_key(&function.name), Effects::PURE))
        .collect::<HashMap<_, _>>();
    let targets: Vec<&Function> = call_targets(module).collect();
    let keys: Vec<String> = targets.iter().map(|function| callable_key(&function.name)).collect();
    let mut values = vec![Effects::PURE; targets.len()];
    let mut reads: Vec<Vec<String>> = vec![Vec::new(); targets.len()];
    let mut changed: Option<crate::fast_hash::FastSet<String>> = None;
    let recorder = std::cell::RefCell::new(Vec::new());
    for iteration in 0..MAX_EFFECT_ITERATIONS {
        let context = RefinementContext {
            data: &module.data,
            classes: &module.class_infos,
            index,
            summaries: &summaries,
            parameters,
            has_dynamic_class_barrier,
            reads: Some(&recorder),
        };
        for (position, function) in targets.iter().enumerate() {
            let stale = !incremental
                || changed.as_ref().is_none_or(|changed| {
                    reads[position].iter().any(|key| changed.contains(key))
                });
            if !stale {
                continue;
            }
            #[cfg(test)]
            EFFECT_SUMMARIES_COMPUTED.with(|count| count.set(count.get() + 1));
            values[position] = summarize_function(function, &context);
            reads[position] = std::mem::take(&mut *recorder.borrow_mut());
        }
        let next = keys
            .iter()
            .cloned()
            .zip(values.iter().copied())
            .collect::<HashMap<_, _>>();
        let now_changed: crate::fast_hash::FastSet<String> = next
            .iter()
            .filter(|(key, value)| summaries.get(*key) != Some(*value))
            .map(|(key, _)| key.clone())
            .collect();
        summaries = next;
        if now_changed.is_empty() {
            break;
        }
        changed = Some(now_changed);
        assert!(
            iteration + 1 < MAX_EFFECT_ITERATIONS,
            "EIR effect refinement did not converge after {MAX_EFFECT_ITERATIONS} iterations"
        );
    }
    summaries
}

/// Iterates every function-like EIR body a call can name, keyed by name in the summaries.
///
/// The entry function is left out: it is named `main` like a user `function main()`, and no
/// call reaches it. Keyed with it, the entry's summary replaced the user function's, so a
/// file-scope `main();` whose only effect was that call proved itself pure and was deleted:
/// the program printed nothing.
fn call_targets(module: &Module) -> impl Iterator<Item = &Function> {
    module
        .functions
        .iter()
        .filter(|function| !function.flags.is_main)
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
}

/// Computes the caller-visible union of instruction and terminator effects for one body.
fn summarize_function(function: &Function, context: &RefinementContext<'_>) -> Effects {
    let mut effects = Effects::PURE;
    // A generator constructor runs its EIR validator eagerly before the lazy body starts.
    if function.flags.is_generator {
        let validator = crate::names::generator_parameter_guard_name(&function.name);
        // Through `summary`, so the incremental fixed point records this read and recomputes the
        // generator when the validator's summary grows after the first round.
        if let Some(summary) = context.summary(&callable_key(&validator)) {
            effects |= summary;
        }
    }
    let borrowed_roots = if context.has_dynamic_class_barrier {
        // Dynamic scope operations may write a parameter by name instead of a visible slot op.
        crate::fast_hash::FastSet::default()
    } else {
        crate::ir::parameter_roots::borrowed_parameter_roots(function)
    };
    // Literal false and null signatures have throwing guards even when their bodies are empty.
    effects |= literal_parameter_guard_effects(function.params.iter().map(|parameter| &parameter.php_type));
    for instruction in &function.instructions {
        // Scratch offsets and the operand-owner chain are private to this frame.
        // Keep instruction effects so intra-function passes retain and order bookkeeping.
        // Acquisition and retirement remain separate, potentially observable instructions.
        if matches!(instruction.op,
            Op::ConcatReset | Op::PushCallOperandOwner | Op::PopCallOperandOwner)
        {
            continue;
        }
        if instruction.op == Op::ReleaseLocalSlot
            && matches!(instruction.immediate, Some(Immediate::LocalSlot(slot))
                if borrowed_roots.contains(&slot))
        {
            // The unchanged parameter or its caller still owns the payload at this release.
            // Keep the instruction's full effects; only the caller-visible summary is narrower.
            effects |= Op::Release.default_effects();
        } else {
            effects |= refined_instruction_effects(function, instruction, context);
        }
    }
    for block in &function.blocks {
        effects |= match block.terminator.as_ref() {
            Some(Terminator::Throw { .. }) => Effects::MAY_THROW | Effects::WRITES_GLOBAL,
            Some(Terminator::Fatal { .. }) => Effects::MAY_FATAL,
            Some(Terminator::GeneratorSuspend { .. }) => {
                Effects::READS_HEAP | Effects::WRITES_HEAP | Effects::MAY_DEOPT
            }
            _ => Effects::PURE,
        };
    }
    effects.difference(Effects::READS_LOCAL | Effects::WRITES_LOCAL)
}

/// Rewrites refinable instructions in one function to their final fixed-point effects.
fn refine_function(function: &mut Function, context: &RefinementContext<'_>) {
    // A packed field store is refined although `prop_set` is otherwise default-only.
    let refined = function
        .instructions
        .iter()
        .map(|instruction| {
            let refinable = instruction.op.allows_effect_refinement()
                || function.is_packed_field_access(instruction);
            refinable.then(|| refined_instruction_effects(function, instruction, context))
        })
        .collect::<Vec<_>>();
    for (instruction, effects) in function.instructions.iter_mut().zip(refined) {
        if let Some(effects) = effects {
            instruction.effects = effects;
        }
    }
}

/// Returns the most precise proven effects for one instruction.
fn refined_instruction_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    context: &RefinementContext<'_>,
) -> Effects {
    match instruction.op {
        Op::ArraySet | Op::HashSet | Op::DescriptorArgSet | Op::ArraySetMixedKey => {
            container_stores::effects(function, instruction).unwrap_or(instruction.effects)
        }
        // Float and boxed truthiness may dispatch a PHP 8.5 NaN warning handler.
        Op::IsTruthy if instruction.operands.first().and_then(|&value| function.value(value))
            .is_none_or(|value| matches!(value.php_type, PhpType::Float | PhpType::Mixed | PhpType::Union(_))) => {
            instruction.effects | Effects::MAY_WARN
        }
        Op::Call => {
            direct_call_effects(function, instruction, context).unwrap_or(instruction.effects)
        }
        Op::StaticMethodCall => {
            static_call_effects(function, instruction, context).unwrap_or(instruction.effects)
        }
        Op::MethodCall | Op::NullsafeMethodCall => {
            instance_call_effects(function, instruction, context).unwrap_or(instruction.effects)
        }
        Op::PropGet | Op::PropSet if function.is_packed_field_access(instruction) => {
            if instruction.op == Op::PropSet && instruction.operands.get(1)
                .and_then(|&value| function.value(value))
                .is_some_and(|value| matches!(value.php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_)))
            {
                // A boxed source still needs the declared field's typed-value guard.
                // Keep exceptions and ownership effects until materialization is explicit.
                instruction.op.default_effects()
            } else {
                instruction.op.packed_field_access_effects()
            }
        }
        Op::PropGet | Op::NullsafePropGet => {
            named_property_effects(function, instruction, context).unwrap_or(instruction.effects)
        }
        Op::DynamicPropGet => {
            let effects = dynamic_property_effects(function, instruction, context).unwrap_or(instruction.effects);
            if instruction.immediate == Some(Immediate::PropertyFetchMode(crate::ir::PropertyFetchMode::QuietRead)) {
                // Quiet traversal can materialize a missing XML child even when the
                // ordinary property metadata only describes a read.
                effects | Effects::WRITES_HEAP | Effects::ALLOC_HEAP | Effects::REFCOUNT_OP
            } else { effects }
        }
        _ => instruction.effects,
    }
}

/// Resolves a direct user-function call through the function-name data pool.
fn direct_call_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    context: &RefinementContext<'_>,
) -> Option<Effects> {
    let Immediate::Data(name_id) = instruction.immediate.as_ref()? else {
        return None;
    };
    let name = context.data.function_names.get(name_id.as_raw() as usize)?;
    resolved_callable_effects(function, instruction, &callable_key(name), 0, context)
}

/// Resolves and unions all concrete implementations reachable by one instance call.
fn instance_call_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    context: &RefinementContext<'_>,
) -> Option<Effects> {
    let receiver = *instruction.operands.first()?;
    let Immediate::Data(method_id) = instruction.immediate.as_ref()? else {
        return None;
    };
    let method = context.data.strings.get(method_id.as_raw() as usize)?;
    let runtime_classes = receiver_runtime_classes_for_value(function, receiver, context)?;
    let method_key = php_symbol_key(method);
    let mut effects = Effects::READS_HEAP;
    for runtime_class in runtime_classes {
        let class = context.classes.get(&runtime_class)?;
        let implementation = class.method_impl_classes.get(&method_key)?;
        let target = callable_key(&format!("{implementation}::{method_key}"));
        effects |= resolved_callable_effects(function, instruction, &target, 0, context)?;
    }
    Some(effects)
}

/// Combines one callee summary with warning effects from its caller-side argument coercions.
/// A lexical instance call omits its implicit receiver from both parameter and operand matching.
fn resolved_callable_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    target: &str,
    parameter_offset: usize,
    context: &RefinementContext<'_>,
) -> Option<Effects> {
    let summary = context.summary(target)?;
    let parameters = context.parameters.get(target)?.get(parameter_offset..)?;
    Some(summary | call_argument_coercion_effects(function, instruction,
        parameters.iter().map(|parameter| (&parameter.php_type, parameter.by_ref))))
}

/// Includes throwing literal guards even when a declaration has no emitted function body.
fn literal_parameter_guard_effects<'a>(parameters: impl IntoIterator<Item = &'a PhpType>) -> Effects {
    if parameters.into_iter().any(|ty| matches!(ty, PhpType::False | PhpType::Void)) {
        Effects::READS_HEAP | Effects::ALLOC_HEAP | Effects::MAY_THROW | Effects::MAY_DEOPT
    } else {
        Effects::PURE
    }
}

/// Models argument conversions whose warning handler can also throw during materialization.
fn call_argument_coercion_effects<'a>(
    function: &Function,
    instruction: &crate::ir::Instruction,
    parameters: impl IntoIterator<Item = (&'a PhpType, bool)>,
) -> Effects {
    let warns = instruction
        .operands
        .iter()
        .zip(parameters)
        .any(|(&operand, (php_type, by_ref))| {
            !by_ref
                && *php_type == PhpType::Bool
                && function.value(operand).is_none_or(|value| {
                    matches!(
                        value.php_type.codegen_repr(),
                        PhpType::Mixed | PhpType::Union(_)
                    )
                })
        });
    if warns {
        Effects::MAY_WARN | Effects::MAY_THROW
    } else {
        Effects::PURE
    }
}

/// Resolves a named property read, including typed-slot throws and `__get` dispatch.
fn named_property_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    context: &RefinementContext<'_>,
) -> Option<Effects> {
    let receiver = *instruction.operands.first()?;
    let Immediate::Data(property_id) = instruction.immediate.as_ref()? else {
        return None;
    };
    let property = context.data.strings.get(property_id.as_raw() as usize)?;
    property_effects_for_value(function, receiver, property, context)
}

/// Resolves a dynamic property read when its property operand is a constant string.
///
/// Runtime-computed names still receive a narrower dynamic contract than the opcode-wide
/// fallback, but retain `may_deopt`, warning, typed-slot throw, and magic-method effects.
///
/// `PropertyFetchMode` deliberately does NOT narrow this contract. A probe suppresses php's NATIVE
/// access and miss diagnostics only: it still reaches `__isset`, `__get` and property hooks, all of
/// which are user code that can throw or warn. `isset($o->{$k})` on a class whose `__isset` throws
/// propagates that exception in php 8.5, so claiming a probe cannot throw would let a pass reorder
/// or drop it across the very effect it owns.
fn dynamic_property_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    context: &RefinementContext<'_>,
) -> Option<Effects> {
    let receiver = *instruction.operands.first()?;
    if let Some(property) = instruction
        .operands
        .get(1)
        .and_then(|value| constant_string(function, *value, context.data))
    {
        return property_effects_for_value(function, receiver, property, context);
    }

    let runtime_classes = receiver_runtime_classes_for_value(function, receiver, context)?;
    let mut effects = Effects::READS_HEAP | Effects::MAY_WARN | Effects::MAY_DEOPT;
    for runtime_class in runtime_classes {
        let class = context.classes.get(&runtime_class)?;
        if class
            .properties
            .iter()
            .enumerate()
            .any(|(index, (name, _))| class.property_slot_is_declared(index, name))
        {
            effects |= Effects::MAY_THROW;
        }
        // A runtime name can land on any declared slot, so one name this scope may not reach is
        // enough to make the read raise php's catchable `Error` even when no slot is typed.
        if class.properties.iter().any(|(name, _)| {
            property_name_is_inaccessible(function, context, &runtime_class, name)
        }) {
            effects |= Effects::MAY_THROW;
        }
        if class.methods.contains_key("__get") {
            effects |= method_summary_for_class(context, &runtime_class, "__get")?;
        }
    }
    Some(effects)
}

/// Returns whether php refuses `property` on `class_name` from this function's LEXICAL scope.
///
/// `Function::lexical_class` is the same scope the backend's property ladders resolve against.
fn property_name_is_inaccessible(
    function: &Function,
    context: &RefinementContext<'_>,
    class_name: &str,
    property: &str,
) -> bool {
    matches!(
        crate::types::resolve_property_name(
            context.classes,
            class_name,
            property,
            function.lexical_class.as_deref(),
        ),
        crate::types::PropertyNameResolution::Inaccessible(_)
    )
}

/// Returns whether php resolves `property` on `class_name` to a DYNAMIC property in this scope.
fn property_name_is_dynamic(
    function: &Function,
    context: &RefinementContext<'_>,
    class_name: &str,
    property: &str,
) -> bool {
    crate::types::resolve_property_name(
        context.classes,
        class_name,
        property,
        function.lexical_class.as_deref(),
    ) == crate::types::PropertyNameResolution::Dynamic
}

/// Computes one named property's effects across every concrete receiver implementation.
fn property_effects_for_value(
    function: &Function,
    receiver: ValueId,
    property: &str,
    context: &RefinementContext<'_>,
) -> Option<Effects> {
    let runtime_classes = receiver_runtime_classes_for_value(function, receiver, context)?;
    let mut effects = Effects::READS_HEAP;
    for runtime_class in runtime_classes {
        let class = context.classes.get(&runtime_class)?;
        // `visible_property` still answers for a strict ancestor's private slot, so the two
        // scope-dependent answers have to be taken before it: php refuses the name from a scope
        // that may not reach it, and warns `Undefined property` for one it resolves to a dynamic
        // property that has never been created.
        let inaccessible =
            property_name_is_inaccessible(function, context, &runtime_class, property);
        let dynamic = property_name_is_dynamic(function, context, &runtime_class, property);
        if inaccessible || dynamic {
            // PHP consults `__get` before reporting either an access error or an undefined
            // property warning. The backend follows that order, so effect refinement must keep
            // the accessor's effects for the same two name-resolution outcomes.
            if class.methods.contains_key("__get") {
                effects |= method_summary_for_class(context, &runtime_class, "__get")?;
            } else if inaccessible {
                effects |= Effects::MAY_THROW;
            } else {
                effects |= Effects::MAY_WARN;
            }
            continue;
        }
        if let Some((index, (name, property_ty))) = class.visible_property(property) {
            if class.property_slot_is_declared(index, name) {
                effects |= Effects::MAY_THROW;
            } else if !class.property_slot_is_reference(index, name)
                && property_ty.codegen_repr() == PhpType::Mixed
            {
                // A reachable `unset()` widens an untyped fixed slot to boxed Mixed and stamps
                // its high word with the removed-state marker. A later value read reports
                // `Undefined property`, so effect refinement must not erase MAY_WARN from it.
                effects |= Effects::MAY_WARN;
            }
            continue;
        }
        if class.methods.contains_key("__get") {
            effects |= method_summary_for_class(context, &runtime_class, "__get")?;
        } else {
            effects |= Effects::MAY_WARN;
        }
    }
    Some(effects)
}

/// Resolves an exact fixed construction before falling back to the receiver's PHP type.
fn receiver_runtime_classes_for_value(
    function: &Function,
    receiver: ValueId,
    context: &RefinementContext<'_>,
) -> Option<Vec<String>> {
    if let Some(class_name) = fixed_object_class(function, receiver, context.data) {
        return context
            .classes
            .contains_key(class_name)
            .then(|| vec![class_name.to_string()]);
    }
    if context.has_dynamic_class_barrier {
        return None;
    }
    let receiver_type = function.value(receiver)?.php_type.clone();
    receiver_runtime_classes(&receiver_type, context.classes, context.index)
}

/// Traces identity-like ownership instructions to a statically fixed `object_new`.
fn fixed_object_class<'a>(
    function: &Function,
    value: ValueId,
    data: &'a crate::ir::DataPool,
) -> Option<&'a str> {
    let ValueDef::Instruction { inst, .. } = function.value(value)?.def else {
        return None;
    };
    let instruction = function.instruction(inst)?;
    if matches!(instruction.op, Op::Acquire | Op::Borrow | Op::Move) {
        return fixed_object_class(function, *instruction.operands.first()?, data);
    }
    if instruction.op != Op::ObjectNew {
        return None;
    }
    let Immediate::Data(data_id) = instruction.immediate.as_ref()? else {
        return None;
    };
    data.class_names
        .get(data_id.as_raw() as usize)
        .map(String::as_str)
}

/// Looks up the effective method implementation and its fixed-point summary.
fn method_summary_for_class(
    context: &RefinementContext<'_>,
    runtime_class: &str,
    method: &str,
) -> Option<Effects> {
    let class = context.classes.get(runtime_class)?;
    let method_key = php_symbol_key(method);
    let implementation = class.method_impl_classes.get(&method_key)?;
    context.summary(&callable_key(&format!("{implementation}::{method_key}")))
}

/// Expands an object or nullable-object type to all concrete checked runtime classes.
fn receiver_runtime_classes(
    receiver_type: &PhpType,
    classes: &crate::fast_hash::FastMap<String, ClassInfo>,
    index: &ClassIndex,
) -> Option<Vec<String>> {
    let mut bases = Vec::new();
    match receiver_type {
        PhpType::Object(class_name) => bases.push(class_name.trim_start_matches('\\').to_string()),
        PhpType::Union(members) => {
            for member in members {
                match member {
                    PhpType::Object(class_name) => {
                        bases.push(class_name.trim_start_matches('\\').to_string());
                    }
                    PhpType::Void | PhpType::Never => {}
                    _ => return None,
                }
            }
        }
        _ => return None,
    }
    if bases.is_empty() {
        return None;
    }

    let mut runtime_classes = Vec::new();
    for base in bases {
        if !classes.contains_key(&base) {
            return None;
        }
        for candidate in index.concrete_descendants.get(&base).into_iter().flatten() {
            if !runtime_classes.contains(candidate) {
                runtime_classes.push(candidate.clone());
            }
        }
    }
    (!runtime_classes.is_empty()).then_some(runtime_classes)
}

/// Returns a constant string operand from its defining EIR instruction.
fn constant_string<'a>(
    function: &Function,
    value: ValueId,
    data: &'a crate::ir::DataPool,
) -> Option<&'a str> {
    let ValueDef::Instruction { inst, .. } = function.value(value)?.def else {
        return None;
    };
    let instruction = function.instruction(inst)?;
    if instruction.op != Op::ConstStr {
        return None;
    }
    let Immediate::Data(data_id) = instruction.immediate.as_ref()? else {
        return None;
    };
    data.strings
        .get(data_id.as_raw() as usize)
        .map(String::as_str)
}

/// Normalizes PHP callable names for case-insensitive summary lookup.
fn callable_key(name: &str) -> String {
    php_symbol_key(name.trim_start_matches('\\'))
}

#[cfg(test)]
thread_local! {
    /// Callable summaries the effect fixed point computed, on this thread.
    pub(crate) static EFFECT_SUMMARIES_COMPUTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::PropertyFetchMode;

    /// A `static::` call unions the implementations of its class and every subclass, abstract
    /// ones included. The index lists exactly the classes the per-call parent-chain walk accepted,
    /// in table order, and a call visits only those: 30 unrelated classes add no candidate.
    #[test]
    fn static_calls_visit_only_their_hierarchy() {
        let mut source = String::from(
            "<?php\nabstract class Shape { public static function make(): static { return new static(); } public static function build(): int { return static::sides(); } public static function sides(): int { return 0; } }\n\
             class Square extends Shape { public static function sides(): int { return 4; } }\n\
             abstract class Polygon extends Shape {}\n\
             class Hexagon extends Polygon { public static function sides(): int { if (PHP_INT_SIZE < 0) { throw new \\Exception('x'); } return 6; } }\n",
        );
        for index in 0..30 {
            source.push_str(&format!("class Other{index} {{ public static function sides(): int {{ return {index}; }} }}\n"));
        }
        source.push_str("echo Square::build(), Hexagon::build(), Other3::sides(), \"\\n\";\n");
        static_calls::STATIC_CALL_CANDIDATES.with(|count| count.set(0));
        static_calls::STATIC_CALL_CHAIN_WALKS.with(|count| count.set(0));
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            &source,
            &std::env::temp_dir().join("static_calls.php"),
            &std::env::temp_dir(),
            crate::codegen::platform::Target::parse("macos-aarch64").expect("target"),
        );
        let visited = static_calls::STATIC_CALL_CANDIDATES.with(|count| count.get());
        let walks = static_calls::STATIC_CALL_CHAIN_WALKS.with(|count| count.get());
        assert_eq!(walks, 0, "static:: calls walked {walks} parent chains instead of reading the index");
        assert!(visited > 0, "the fixture no longer reaches a static:: call");
        // Shape, Square, Polygon and Hexagon, per summary of `build` across the rounds.
        assert_eq!(visited % 4, 0, "{visited} candidates visited");
        assert!(visited <= 4 * MAX_EFFECT_ITERATIONS, "{visited} candidates visited");
        let index = ClassIndex::new(&module.class_infos);
        for base in module.class_infos.keys() {
            let walked = module
                .class_infos
                .keys()
                .filter(|candidate| static_calls::class_is_same_or_subclass(&module.class_infos, candidate, base))
                .collect::<Vec<_>>();
            let indexed = index.subclasses.get(base.as_str()).map(|list| list.iter().collect::<Vec<_>>()).unwrap_or_default();
            assert_eq!(indexed, walked, "subclasses of {base}");
        }
    }

    /// A throw at the end of a call chain reaches its head one round at a time, so the fixed
    /// point takes as many rounds as the chain is long. Only the bodies whose callees' summaries
    /// changed are summarized again: the program's other bodies are summarized once, not once
    /// per round. The final effects are those of the full iteration: the chain's head may throw
    /// and a pure body stays pure.
    #[test]
    fn effect_rounds_resummarize_only_bodies_whose_callees_changed() {
        let mut source = String::from("<?php\n");
        for index in 0..40 {
            source.push_str(&format!("function pure{index}(int $x): int {{ return $x + {index}; }}\n"));
        }
        source.push_str("function link8(int $x): int { if ($x > 100) { throw new \\Exception('far'); } return $x; }\n");
        for index in (1..8).rev() {
            source.push_str(&format!("function link{index}(int $x): int {{ return link{}($x) + 1; }}\n", index + 1));
        }
        source.push_str("$n = 0;\nfor ($i = 0; $i < 3; $i++) { $n += link1($i)");
        for index in 0..40 {
            source.push_str(&format!(" + pure{index}($i)"));
        }
        source.push_str("; }\necho $n, \"\\n\";\n");
        EFFECT_SUMMARIES_COMPUTED.with(|count| count.set(0));
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            &source,
            &std::env::temp_dir().join("effect_rounds.php"),
            &std::env::temp_dir(),
            crate::codegen::platform::Target::parse("macos-aarch64").expect("target"),
        );
        let computed = EFFECT_SUMMARIES_COMPUTED.with(|count| count.get());
        let bodies = call_targets(&module).count();
        assert!(bodies >= 48, "{bodies} bodies");
        // Eight rounds of the chain; summarizing everything each round is at least 8 x 48.
        assert!(computed < 2 * bodies, "{computed} summaries for {bodies} bodies");
        // The incremental rounds reach exactly the full iteration's fixed point.
        let index = ClassIndex::new(&module.class_infos);
        let parameters = call_parameters(&module);
        let incremental = fixed_point_summaries(&module, &index, &parameters, false, true);
        let full = fixed_point_summaries(&module, &index, &parameters, false, false);
        assert_eq!(incremental, full);
        assert!(full.get("link1").is_some_and(|effects| effects.contains(Effects::MAY_THROW)));
    }

    /// Builds a `DynamicPropGet` carrying one fetch mode, or no immediate at all.
    fn dynamic_prop_get(mode: Option<PropertyFetchMode>) -> crate::ir::Instruction {
        crate::ir::Instruction {
            op: Op::DynamicPropGet,
            operands: Vec::new().into(),
            immediate: mode.map(Immediate::PropertyFetchMode),
            result: None,
            result_type: crate::ir::IrType::Void,
            result_php_type: PhpType::Mixed.into(),
            result_ownership: crate::ir::Ownership::Borrowed,
            effects: Op::DynamicPropGet.default_effects(),
            span: None,
            origin: None,
        }
    }

    /// A probe keeps the CONSERVATIVE contract: `PropertyFetchMode` is not an effect narrowing.
    ///
    /// php's probes suppress the native access and miss diagnostics, not user code. `isset()`,
    /// `empty()` and `??` still reach `__isset`, `__get` and property hooks, and php 8.5 propagates
    /// an exception thrown from `__isset` straight out of `isset()`. A pass that believed a probe
    /// could not throw could reorder it across that exception or drop it entirely.
    #[test]
    fn a_probe_keeps_the_conservative_throw_and_warn_contract() {
        let probe = dynamic_prop_get(Some(PropertyFetchMode::Probe));
        assert_eq!(probe.effects, Op::DynamicPropGet.default_effects());
        assert!(probe
            .effects
            .contains(Effects::MAY_THROW | Effects::MAY_WARN));
    }

    /// Builds a one-value function whose single value carries `php_type`, for the receiver.
    fn function_with_receiver(php_type: PhpType) -> (Function, ValueId) {
        let mut function = Function::new(
            "main".to_string(),
            crate::ir::IrType::Void,
            PhpType::Void,
        );
        let mut builder = crate::ir::Builder::new(&mut function);
        let entry = builder.create_named_block("entry", Vec::new());
        builder.set_entry(entry);
        builder.position_at_end(entry);
        let receiver = builder
            .emit(
                Op::ConstNull,
                Vec::new(),
                None,
                crate::ir::IrType::Heap(crate::ir::IrHeapKind::Object),
                php_type,
                crate::ir::Ownership::Borrowed,
            )
            .expect("receiver value");
        builder.terminate(Terminator::Return { value: None });
        (function, receiver)
    }

    /// Type-checks a fixture and hands back its flattened class metadata.
    /// The per-receiver scan the class index replaced: every concrete class whose parent chain
    /// reaches `base`, in class-table order. Kept as the oracle the index must reproduce.
    fn scanned_runtime_classes(
        classes: &crate::fast_hash::FastMap<String, ClassInfo>,
        base: &str,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for (candidate, class) in classes {
            let mut current = Some(candidate.as_str());
            let mut reaches = false;
            while let Some(class_name) = current {
                if class_name == base {
                    reaches = true;
                    break;
                }
                current = classes.get(class_name).and_then(|class| class.parent.as_deref());
            }
            if reaches && !class.is_abstract {
                out.push(candidate.clone());
            }
        }
        out
    }

    /// The class index answers exactly what the per-receiver scan answered, order included,
    /// for every class of a hierarchy with abstract levels, siblings and an unrelated root.
    #[test]
    fn class_index_matches_the_per_receiver_scan() {
        let classes = checked_classes(
            "<?php abstract class A {} class B extends A {} abstract class C extends B {} class D extends C {} class E extends A {} class F {} class G extends D {}",
        );
        let index = ClassIndex::new(&classes);
        for base in ["A", "B", "C", "D", "E", "F", "G"] {
            let expected = scanned_runtime_classes(&classes, base);
            let indexed = receiver_runtime_classes(&PhpType::Object(base.to_string()), &classes, &index)
                .unwrap_or_default();
            assert_eq!(indexed, expected, "{base}");
        }
        let union = PhpType::Union(vec![
            PhpType::Object("E".to_string()),
            PhpType::Object("B".to_string()),
            PhpType::Void,
        ]);
        let mut expected = scanned_runtime_classes(&classes, "E");
        for class in scanned_runtime_classes(&classes, "B") {
            if !expected.contains(&class) {
                expected.push(class);
            }
        }
        assert_eq!(receiver_runtime_classes(&union, &classes, &index), Some(expected));
        assert_eq!(receiver_runtime_classes(&PhpType::Object("Missing".to_string()), &classes, &index), None);
    }

    fn checked_classes(source: &str) -> crate::fast_hash::FastMap<String, ClassInfo> {
        let tokens = crate::lexer::tokenize(source).expect("tokenize failed");
        let program = crate::parser::parse(&tokens).expect("parse failed");
        crate::types::check_with_target(
            &program,
            crate::codegen::platform::Target::detect_host(),
        )
        .expect("type check failed")
        .classes
    }

    /// The refinement itself must keep a probe's user-code effects, not silence them.
    ///
    /// `refined_instruction_effects` REBUILDS the effect set from class metadata, so this pins the
    /// contract at the exact seam `refine_module` uses: one runtime-name read in each mode against
    /// the same receiver and the same class. Both must still be able to raise, because both can
    /// reach `__get` or `__isset` on a class that declares one.
    #[test]
    fn refined_effects_keep_both_fetch_modes_able_to_reach_user_code() {
        let classes = checked_classes(
            "<?php class D { private int $n = 7; public function readN(): int { return $this->n; } } $d = new D(); echo $d->readN();",
        );
        assert!(classes.contains_key("D"), "fixture class must be checked");
        let (function, receiver) = function_with_receiver(PhpType::Object("D".to_string()));
        let data = crate::ir::DataPool::default();
        let summaries = HashMap::default();
        let parameters = HashMap::default();
        let index = ClassIndex::new(&classes);
        let context = RefinementContext {
            data: &data,
            classes: &classes,
            index: &index,
            summaries: &summaries,
            parameters: &parameters,
            has_dynamic_class_barrier: false,
            reads: None,
        };
        for mode in [PropertyFetchMode::Read, PropertyFetchMode::Probe] {
            let mut instruction = dynamic_prop_get(Some(mode));
            instruction.operands = vec![receiver].into();
            let effects = refined_instruction_effects(&function, &instruction, &context);
            assert!(
                effects.contains(Effects::MAY_THROW),
                "{mode:?} must stay able to raise: {effects:?}"
            );
            assert!(effects.contains(Effects::READS_HEAP), "{mode:?}");
        }
    }

    /// A packed write cannot lose the typed-value guard's effects while its source stays boxed.
    #[test]
    fn numeric_continuation_boxed_packed_store_keeps_throw_effects() {
        use crate::ir::{Builder, FunctionParam, IrType, LocalKind, Ownership};
        for php_type in [PhpType::Mixed, PhpType::Float] {
            let receiver_type = PhpType::Packed("Cell".into());
            let mut function = Function::new("store".into(), IrType::Void, PhpType::Void);
            for (name, php) in [("receiver", receiver_type.clone()), ("value", php_type.clone())] {
                function.params.push(FunctionParam { name: name.into(), ir_type: IrType::from_php(&php),
                    php_type: php.clone(), by_ref: false, variadic: false });
                function.add_local(Some(name.into()), IrType::from_php(&php), php, LocalKind::PhpLocal);
            }
            let mut data = crate::ir::DataPool::default();
            data.property_names.push("value".into());
            let property = crate::ir::DataId::from_raw(0);
            {
                let mut builder = Builder::new(&mut function);
                let entry = builder.create_named_block("entry", vec![]);
                builder.set_entry(entry); builder.position_at_end(entry);
                let receiver = builder.emit_load_local(crate::ir::LocalSlotId::from_raw(0),
                    IrType::from_php(&receiver_type), receiver_type);
                let value = builder.emit_load_local(crate::ir::LocalSlotId::from_raw(1),
                    IrType::from_php(&php_type), php_type.clone());
                builder.emit(Op::PropSet, vec![receiver, value], Some(Immediate::Data(property)),
                    IrType::Void, PhpType::Void, Ownership::NonHeap);
                builder.terminate(Terminator::Return { value: None });
            }
            crate::ir::validate_function(&function).unwrap();
            let classes = crate::fast_hash::FastMap::default(); let summaries = HashMap::default();
            let parameters = HashMap::default();
            let index = ClassIndex::new(&classes);
            let context = RefinementContext { data: &data, classes: &classes, index: &index,
                summaries: &summaries, parameters: &parameters, has_dynamic_class_barrier: false,
                reads: None };
            let store = function.instructions.iter().find(|inst| inst.op == Op::PropSet).unwrap();
            let effects = refined_instruction_effects(&function, store, &context);
            assert_eq!(effects, if php_type == PhpType::Mixed { Op::PropSet.default_effects() }
                else { Op::PropSet.packed_field_access_effects() });
        }
    }

}
