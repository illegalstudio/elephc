//! Purpose:
//! Pins which reference assignments and by-reference returns EIR lowering accepts, and proves
//! the refused shapes fail compilation instead of lowering an ordinary value as a cell pointer.
//!
//! Called from:
//! - The AST-to-EIR unit suite.
//!
//! Key details:
//! - A reference binding is accepted only when the SELECTED lowering staged a transferred cell.
//! - An ordinary addressable local is promoted in place so its identity survives the return.
//! - Every supported target lowers the accepted shapes to the same reference-cell structure.

use crate::codegen::platform::Target;
use crate::ir::{LocalKind, Op, Terminator};
use crate::ir_lower::LoweringError;
use std::path::Path;

/// The five first-class targets every reference-cell lowering path must agree on.
const TARGETS: [&str; 5] = [
    "macos-aarch64",
    "ios-arm64",
    "ios-sim-arm64",
    "linux-aarch64",
    "linux-x86_64",
];

/// Lowers `source` for the host target and returns the refusal message it must produce.
fn refusal(source: &str) -> String {
    match super::try_lower_source_at_for_target(
        source,
        Path::new("main.php"),
        Path::new("."),
        Target::detect_host(),
    ) {
        Ok(_) => panic!("expected EIR lowering to refuse this program, but it lowered"),
        Err(LoweringError::Unsupported(error)) => error.message,
        Err(other) => panic!("expected an unsupported-shape refusal, got {other:?}"),
    }
}

/// A reference assignment from a runtime-selected callable is refused on every target.
///
/// The descriptor invoker copies a by-reference pointee into an owned `Mixed` and retires the
/// cell, so the caller receives a value. Binding it would dereference a payload word.
#[test]
fn dynamic_callable_reference_assignment_is_refused_on_every_target() {
    let source = r#"<?php
class DynamicReferenceHolder { public array $items = [1]; }
function &dynamicReferenceSource(DynamicReferenceHolder $holder): array { return $holder->items; }
function &otherDynamicReferenceSource(DynamicReferenceHolder $holder): array { return $holder->items; }
function bindDynamicReference(int $choice): void {
    $holder = new DynamicReferenceHolder();
    $callback = $choice > 0 ? 'dynamicReferenceSource' : 'otherDynamicReferenceSource';
    $alias = &$callback($holder);
    echo count($alias);
}
bindDynamicReference($argc);
"#;
    for name in TARGETS {
        let error = match super::try_lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        ) {
            Ok(_) => panic!("{name}: dynamic callable reference assignment must be refused"),
            Err(LoweringError::Unsupported(error)) => error,
            Err(other) => panic!("{name}: expected a refusal, got {other:?}"),
        };
        assert!(
            error.message.contains("Unsupported reference assignment"),
            "{name}: {}",
            error.message
        );
        assert!(error.span.line > 0, "{name}: the refusal names a source position");
    }
}

/// A reference assignment from a plain by-value call binds the returned value, as php does.
///
/// php raises "Only variables should be assigned by reference" and assigns the call's value; the
/// alias shares nothing with the callee's storage. That is lowered now rather than refused
/// (`php -n` 8.5 prints the notice, then `1` and `12` for the program below).
#[test]
fn by_value_call_reference_assignment_binds_the_value() {
    lowers(
        r#"<?php
class ValueOnlyHolder { public array $items = [1]; }
function valueOnlySource(ValueOnlyHolder $holder): array { return $holder->items; }
$holder = new ValueOnlyHolder();
$alias = &valueOnlySource($holder);
echo count($alias), "\n";
$alias[] = 2;
echo count($holder->items), count($alias), "\n";
"#,
    );
}

/// Lowers `source` for every supported target, failing if any target refuses it.
fn lowers(source: &str) {
    for name in TARGETS {
        if let Err(error) = super::try_lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        ) {
            panic!("{name}: expected the program to lower, got {error:?}");
        }
    }
}

/// An enum branch cannot mark a copied class interface fallback as an adopted reference.
#[test]
fn enum_reference_branch_cannot_adopt_class_fallback_on_every_target() {
    for added_reference in [false, true] {
        let marker = if added_reference { "&" } else { "" };
        let source = format!(r#"<?php
interface I {{ public function f(): int; }}
enum E implements I {{ case A; public function &f(): int {{ $value = 7; return $value; }} }}
class C implements I {{ public function {marker}f(): int {{ $value = 8; return $value; }} }}
function bind(I $target): void {{ $alias = &$target->f(); echo $alias; }}
bind(new C());
"#);
        for name in TARGETS {
            let error = match super::try_lower_source_at_for_target(
                &source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
            ) {
                Err(LoweringError::Unsupported(error)) => error,
                other => panic!("{name}: expected copied class fallback refusal, got {other:?}"),
            };
            assert!(error.message.contains("Unsupported reference assignment"), "{name}: {}", error.message);
        }
    }
}

/// Final enum branches either adopt the actual reference or explicitly promote their copy.
#[test]
fn selected_enum_reference_or_copy_lowers_on_every_target() {
    let source = r#"<?php
class S { public int $value = 1; }
class PriorBinding {}
interface I { public function f(S $store): int; }
enum A implements I { case V; public function &f(S $store): int { return $store->value; } }
enum B implements I { case V; public function f(S $store): int { return $store->value + 1; } }
function bind(I $target, S $store): void { $alias = new PriorBinding(); $alias = &$target->f($store); ++$alias; }
$store = new S(); bind(A::V, $store); bind(B::V, $store);
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let caller = module.functions.iter().find(|function| function.name == "bind").unwrap();
        assert_eq!(caller.instructions.iter().filter(|inst| inst.op == Op::AdoptRefCellPtr).count(), 1,
            "{name}: the reference-returning branch transfers its real cell");
        assert!(caller.instructions.iter().any(|inst| inst.op == Op::PromoteLocalRefCell),
            "{name}: the value-returning branch explicitly creates a private cell");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Loop-carried old cells stay leased until the new alias is visible on every target.
#[test]
fn loop_reference_rebinding_retires_old_lease_after_publication_on_every_target() {
    let source = r#"<?php
class P { public function __construct(public int $value) {} }
function &nextReference(int $index): P { $value = new P($index); return $value; }
function bindLoop(): void {
    for ($index = 0; $index < 3; ++$index) {
        $alias = &nextReference($index);
        echo $alias->value;
    }
}
bindLoop();
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let caller = module.functions.iter().find(|function| function.name == "bindLoop").unwrap();
        let alias = caller.instructions.iter().position(|inst| inst.op == Op::AliasLocalRefCell).unwrap();
        let (retain, previous, lease) = caller.instructions.iter().enumerate().take(alias)
            .find_map(|(index, inst)| match inst.immediate {
                Some(crate::ir::Immediate::LocalSlotPair { first, second })
                    if inst.op == Op::RetainLocalRefCell => Some((index, first, second)),
                _ => None,
            }).expect("the prior runtime binding is retained even at its first syntactic assignment");
        let operation = |op, slot| caller.instructions.iter().position(|inst|
            inst.op == op && inst.immediate == Some(crate::ir::Immediate::LocalSlot(slot))
        ).unwrap();
        let publish = operation(Op::PushCallOperandOwner, lease);
        let replace = operation(Op::ReleaseLocalRefCell, previous);
        let detach = operation(Op::PopCallOperandOwner, lease);
        let retire = operation(Op::ReleaseLocalRefCell, lease);
        assert!(retain < publish && publish < replace && replace < alias,
            "{name}: the old binding is protected while its target owner retires");
        assert!(alias < detach && detach < retire,
            "{name}: publication precedes the old cell's last potentially throwing release");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// A reference cannot silently change representation at an interface dispatch boundary.
#[test]
fn selected_enum_reference_payload_mismatch_is_refused_on_every_target() {
    let source = r#"<?php
interface I { public function f(): mixed; }
enum A implements I { case V; public function &f(): string { $value = 'a'; return $value; } }
enum B implements I { case V; public function f(): mixed { return 'b'; } }
function bind(I $target): void { $alias = &$target->f(); echo $alias; }
bind(A::V); bind(B::V);
"#;
    for name in TARGETS {
        let error = match super::try_lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        ) {
            Err(LoweringError::Unsupported(error)) => error,
            other => panic!("{name}: expected incompatible reference payload refusal, got {other:?}"),
        };
        assert!(error.message.contains("reference payload"), "{name}: {}", error.message);
    }
}

/// Resolved functions, methods, static methods and bound closures all stage a transferred cell.
///
/// Each accepted binding adopts the staged owner, so the count of `AdoptRefCellPtr` operations
/// is the count of reference assignments in the caller on every target.
#[test]
fn resolved_reference_assignments_adopt_staged_cells_on_every_target() {
    let source = r#"<?php
class ResolvedReferenceHolder {
    public array $items = [1];
    public function &reference(): array { return $this->items; }
    public static function &staticReference(ResolvedReferenceHolder $holder): array { return $holder->items; }
}
function &resolvedReferenceSource(ResolvedReferenceHolder $holder): array { return $holder->items; }
function bindResolvedReferences(): void {
    $holder = new ResolvedReferenceHolder();
    $fromFunction = &resolvedReferenceSource($holder);
    $fromMethod = &$holder->reference();
    $fromStatic = &ResolvedReferenceHolder::staticReference($holder);
    $closure = function &() use ($holder): array { return $holder->items; };
    $fromClosure = &$closure();
    echo count($fromFunction), count($fromMethod), count($fromStatic), count($fromClosure);
}
bindResolvedReferences();
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let caller = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("bindResolvedReferences"))
            .expect("the reference-binding caller is lowered");
        let adopted = caller
            .instructions
            .iter()
            .filter(|inst| inst.op == Op::AdoptRefCellPtr)
            .count();
        assert_eq!(adopted, 4, "{name}: every resolved reference assignment adopts its cell");
        assert!(
            !caller.instructions.iter().any(|inst| inst.op == Op::BindRefCellPtr),
            "{name}: a returned cell is never bound without adopting its owner"
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// An ordinary local returned by reference is promoted in place on every target.
///
/// Promotion keeps the variable's identity: the callee writes through the same cell the caller
/// aliases, and the cell outlives the frame because its owner is transferred, not borrowed.
#[test]
fn ordinary_local_reference_returns_promote_before_transfer_on_every_target() {
    let source = r#"<?php
function &promotedLocalReference(): string {
    $value = 'promoted';
    return $value;
}
$alias = &promotedLocalReference();
echo $alias;
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let callee = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("promotedLocalReference"))
            .expect("the promoting callee is lowered");
        let promotion = callee
            .instructions
            .iter()
            .position(|inst| inst.op == Op::PromoteLocalRefCell)
            .expect("the returned local is promoted to a managed cell");
        let acquisition = callee
            .instructions
            .iter()
            .position(|inst| inst.op == Op::AcquireRefCell)
            .expect("the promoted cell is leased to the caller");
        assert!(promotion < acquisition, "{name}: promote before leasing the cell");
        let owner = callee
            .locals
            .iter()
            .filter(|local| local.kind == LocalKind::ReturnRefCell)
            .count();
        assert_eq!(owner, 1, "{name}: the single return site has one lease slot");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Returning an alias of an indexed-array element through an incompatible typed reference is
/// refused. Element aliases use boxed Mixed cells, which cannot satisfy an `int` cell ABI.
#[test]
fn borrowed_array_element_alias_reference_return_is_refused() {
    let message = refusal(
        r#"<?php
function &escapingElementAlias(): int {
    $numbers = [1, 2];
    $slot = &$numbers[0];
    return $slot;
}
$alias = &escapingElementAlias();
echo $alias;
"#,
    );
    assert!(message.contains("different payload representation"), "{message}");
}

/// A transitive alias retains the element's boxed Mixed representation and is refused too.
#[test]
fn transitive_array_element_alias_reference_return_is_refused() {
    let message = refusal(
        r#"<?php
function &relayedElementAlias(): int {
    $numbers = [1, 2];
    $first = &$numbers[0];
    $second = &$first;
    return $second;
}
$alias = &relayedElementAlias();
echo $alias;
"#,
    );
    assert!(message.contains("different payload representation"), "{message}");
}

/// Returning an array element by reference binds that element, as php does.
///
/// `return $numbers[0];` from a `function &` hands back a reference to the element, so the
/// program lowers (`php -n` 8.5 prints `1` then `5` for the program below) instead of being
/// refused as a value-shaped return.
#[test]
fn element_reference_return_lowers() {
    lowers(
        r#"<?php
function &valueShapedReference(): int {
    $numbers = [1, 2];
    return $numbers[0];
}
$alias = &valueShapedReference();
echo $alias, "\n";
$alias = 5;
echo $alias, "\n";
"#,
    );
}

/// A fallthrough `finally` that rebinds the returned variable keeps ONE leased cell.
///
/// The lease slot is written once per return, before the finally body runs, and the return
/// terminator transports its captured snapshot. This fixture has one return site, whose
/// acquisition names one independent lease slot.
#[test]
fn fallthrough_finally_rebinding_keeps_one_reference_return_lease_on_every_target() {
    let source = r#"<?php
class FallthroughReferenceHolder { public string $text = ''; }
function &fallthroughReference(): string {
    $holder = new FallthroughReferenceHolder();
    $holder->text = 'first';
    $slot = &$holder->text;
    try {
        return $slot;
    } finally {
        $other = new FallthroughReferenceHolder();
        $other->text = 'second';
        $slot = &$other->text;
    }
}
$alias = &fallthroughReference();
echo $alias;
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let callee = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("fallthroughReference"))
            .expect("the finally-rebinding callee is lowered");
        let leases = callee
            .locals
            .iter()
            .filter(|local| local.kind == LocalKind::ReturnRefCell)
            .count();
        assert_eq!(leases, 1, "{name}: one lease slot carries the returned cell");
        let acquisitions = callee
            .instructions
            .iter()
            .filter(|inst| inst.op == Op::AcquireRefCell)
            .count();
        let value_returns = callee
            .blocks
            .iter()
            .filter(|block| {
                matches!(&block.terminator, Some(Terminator::Return { value: Some(_) }))
            })
            .count();
        assert_eq!(
            acquisitions, value_returns,
            "{name}: every returned cell is leased exactly once before its return"
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Owned by-value arguments of a by-reference-returning callee are rooted before the call.
///
/// Without a root, a callee that throws leaves the caller's owned temporary unreachable from
/// frame cleanup. The root is published before the call and retired after it.
#[test]
fn by_reference_return_calls_root_their_value_arguments_on_every_target() {
    let source = r#"<?php
class RootedArgumentHolder { public array $items = [1]; }
function &rootedArgumentReference(array $first, array $second, RootedArgumentHolder $holder): array {
    return $holder->items;
}
function bindRootedArguments(int $size): void {
    $holder = new RootedArgumentHolder();
    $alias = &rootedArgumentReference(array_fill(0, $size, 'a'), array_fill(0, $size, 'b'), $holder);
    echo count($alias);
}
bindRootedArguments($argc);
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let caller = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("bindRootedArguments"))
            .expect("the rooted-argument caller is lowered");
        let call = caller
            .instructions
            .iter()
            .position(|inst| inst.op == Op::Call && inst.operands.len() == 3)
            .expect("the three-argument reference call is lowered");
        let published = caller.instructions[..call]
            .iter()
            .filter(|inst| inst.op == Op::PushCallOperandOwner)
            .count();
        assert!(
            published >= 2,
            "{name}: both owned array arguments are rooted before the callee can throw"
        );
        let adopt = caller
            .instructions
            .iter()
            .position(|inst| inst.op == Op::AdoptRefCellPtr)
            .expect("the returned cell is staged");
        let retire = caller
            .instructions
            .iter()
            .position(|inst| inst.op == Op::ReleaseLocalSlot)
            .expect("rooted arguments are retired after the call");
        assert!(
            adopt < retire,
            "{name}: the transferred lease is published before caller cleanup can throw"
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// An element cell with a Mixed payload cannot be returned through an `int` reference contract.
///
/// Both branch orders must retain the incompatible payload fact after the element source is
/// promoted to its managed hash cell and the other arm binds the same name to an integer property.
#[test]
fn managed_array_element_reference_return_payload_is_refused_in_both_branch_orders() {
    for (first, second) in [
        ("$slot = &$numbers[0];", "$slot = &$holder->value;"),
        ("$slot = &$holder->value;", "$slot = &$numbers[0];"),
    ] {
        let source = format!(
            r#"<?php
class BranchReferenceHolder {{ public int $value = 7; }}
function &branchElementAlias(int $choice): int {{
    $numbers = [1, 2];
    $holder = new BranchReferenceHolder();
    if ($choice > 0) {{
        {first}
    }} else {{
        {second}
    }}
    return $slot;
}}
$alias = &branchElementAlias($argc);
echo $alias;
"#
        );
        let message = refusal(&source);
        assert!(
            message.contains("payload representation"),
            "{first} / {second}: {message}"
        );
    }
}

/// A terminated borrowed arm cannot taint a managed reference that reaches the return.
#[test]
fn terminated_borrowed_reference_branches_do_not_taint_managed_returns() {
    for (first, second) in [
        ("$slot = &$numbers[0]; throw new RuntimeException('stop');", "$slot = &$holder->value;"),
        ("$slot = &$holder->value;", "$slot = &$numbers[0]; throw new RuntimeException('stop');"),
    ] {
        let source = format!(r#"<?php
class ReachableReferenceHolder {{ public int $value = 7; }}
function &reachableReference(int $choice): int {{
    $numbers = [1, 2];
    $holder = new ReachableReferenceHolder();
    if ($choice > 0) {{ {first} }} else {{ {second} }}
    return $slot;
}}
$alias = &reachableReference($argc);
echo $alias;
"#);
        for name in TARGETS {
            let module = super::lower_source_at_for_target(
                &source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
            );
            crate::codegen::generate_user_asm_from_ir(&module, false, false)
                .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        }
    }
}

/// An explicit managed rebinding clears the conservative borrowed marker after a merge.
#[test]
fn managed_reference_rebinding_clears_merged_borrowed_provenance() {
    let source = r#"<?php
class RecoveredReferenceHolder { public int $value = 9; }
function &recoveredReference(int $choice): int {
    $numbers = [1, 2];
    $holder = new RecoveredReferenceHolder();
    if ($choice > 0) { $slot = &$numbers[0]; } else { $slot = &$holder->value; }
    $slot = &$holder->value;
    return $slot;
}
$alias = &recoveredReference($argc);
echo $alias;
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// A reference relayed through a by-reference parameter is guarded at run time on every target.
///
/// Nothing in the callee's frame can tell whether the caller bound an array element or a managed
/// cell, so the accepted lowering carries the owner-zero guard that fails closed instead of
/// handing back an interior address. The element source is `Mixed` so the relay's shared
/// `mixed &` parameter contract is satisfied and the program reaches that RUN-TIME guard instead
/// of a by-reference storage rejection in the checker.
#[test]
fn relayed_reference_parameter_returns_guard_owner_lookup_on_every_target() {
    let source = r#"<?php
function &relayReferenceParameter(mixed &$slot): mixed {
    return $slot;
}
function relayThroughElementAlias(): void {
    $numbers = [1, 'two'];
    $borrowed = &$numbers[0];
    $alias = &relayReferenceParameter($borrowed);
    echo $alias;
}
relayThroughElementAlias();
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let relay = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("relayReferenceParameter"))
            .expect("the relaying callee is lowered");
        assert!(
            relay.instructions.iter().any(|inst| inst.op == Op::AcquireRefCell),
            "{name}: the relay still leases the cell it was handed"
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let lookup = assembly
            .find("__rt_reference_cell_owner")
            .expect("the lease asks for the cell's owner");
        let guard = assembly
            .find("__rt_borrowed_reference_return_error")
            .expect("a zero owner fails closed instead of publishing an interior address");
        assert!(lookup < guard, "{name}: the guard follows the owner lookup");
    }
}

/// A reference assignment's staging record is published before the call and detached after it.
///
/// This is the structural half of same-frame catch safety: the adopted lease lives in a ref-cell
/// owner slot that a REAL cleanup record covers, published before the arguments are evaluated so
/// the record nests outside every argument root, and detached only once the alias owns the cell.
#[test]
fn reference_assignment_staging_is_covered_by_a_cleanup_record_on_every_target() {
    let source = r#"<?php
class StagedReferenceHolder { public array $items = [1]; }
function &stagedReference(array $payload, StagedReferenceHolder $holder): array {
    return $holder->items;
}
function bindStagedReference(int $size): void {
    $holder = new StagedReferenceHolder();
    $alias = &stagedReference(array_fill(0, $size, 'a'), $holder);
    echo count($alias);
}
bindStagedReference($argc);
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let caller = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("bindStagedReference"))
            .expect("the staging caller is lowered");
        let (adopt, adopted) = caller
            .instructions
            .iter()
            .enumerate()
            .find_map(|(index, inst)| match inst.immediate {
                Some(crate::ir::Immediate::LocalSlotPair { second, .. })
                    if inst.op == Op::AdoptRefCellPtr =>
                {
                    Some((index, second))
                }
                _ => None,
            })
            .expect("the transferred cell is adopted into a hidden owner slot");
        assert_eq!(
            caller.locals[adopted.as_raw() as usize].kind,
            LocalKind::RefCell,
            "{name}: the staged lease lives in a reference-cell owner slot"
        );
        let covers = |op: Op| {
            caller.instructions.iter().position(|inst| {
                inst.op == op && inst.immediate == Some(crate::ir::Immediate::LocalSlot(adopted))
            })
        };
        let publish = covers(Op::PushCallOperandOwner)
            .expect("a cleanup record covers the staged reference-cell owner");
        let detach =
            covers(Op::PopCallOperandOwner).expect("the staging record is detached, not leaked");
        let call = caller
            .instructions
            .iter()
            .position(|inst| inst.op == Op::Call && inst.operands.len() == 2)
            .expect("the two-argument reference call is lowered");
        assert!(
            publish < call && call < adopt && adopt < detach,
            "{name}: publish {publish} < call {call} < adopt {adopt} < detach {detach}"
        );
        // Source-evaluation records can be popped and republished before the call. Walk the
        // actual slot stack instead of comparing pre-call pushes with only post-call pops.
        let mut active = Vec::new();
        for (index, inst) in caller.instructions.iter().enumerate().take(detach + 1).skip(publish) {
            if index == call || index == adopt {
                assert_eq!(active.first(), Some(&adopted), "{name}: staging covers {index}");
            }
            let Some(crate::ir::Immediate::LocalSlot(slot)) = inst.immediate else { continue; };
            match inst.op {
                Op::PushCallOperandOwner => active.push(slot),
                Op::PopCallOperandOwner => {
                    assert_eq!(active.pop(), Some(slot), "{name}: LIFO retirement at {index}");
                }
                _ => {}
            }
        }
        assert!(active.is_empty(), "{name}: staging and argument records all retire");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// A refusal inside a statement the representation fixed point re-lowers stays a single record.
///
/// `stmt::repr_fixpoint` lowers such a statement, discards that lowering, and lowers it again.
/// The discarded pass's refusal rolls back with it (see the `ir_lower::diagnostics` unit tests),
/// and successive lowering runs on the same thread must not see each other's records.
#[test]
fn refusals_survive_re_lowering_and_do_not_leak_between_runs() {
    // The `if` statement stores a string into an int-element array, so the representation fixed
    // point lowers it speculatively, discards that lowering, and lowers it again. The refused
    // reference return sits INSIDE that statement, which is what the rollback has to survive.
    let source = r#"<?php
function &refusedInsideConvertedStatement(int $choice): int {
    $numbers = [1, 2];
    $slot = &$numbers[0];
    if ($choice > 0) {
        $numbers[1] = 'text';
        return $slot;
    }
    return $slot;
}
$alias = &refusedInsideConvertedStatement($argc);
echo $alias;
"#;
    let first = refusal(source);
    assert!(first.contains("different payload representation"), "{first}");
    let second = refusal(source);
    assert_eq!(first, second, "successive runs report the same refusal");

    // A program with no refused shape must lower cleanly right after one that refused, which is
    // what proves the thread-local sink is cleared at the start of every run.
    super::lower_source_at_for_target(
        "<?php $values = [1, 2]; $alias = &$values[0]; $alias = 5; echo $values[0];",
        Path::new("main.php"),
        Path::new("."),
        Target::detect_host(),
    );
}

/// Object class covariance does not change reference-cell payload storage.
#[test]
fn object_reference_returns_preserve_compatible_class_storage_on_every_target() {
    let source = r#"<?php
class ReferenceStorageBase { public string $label = 'child'; }
class ReferenceStorageChild extends ReferenceStorageBase {}
function &covariantLocalReference(): ReferenceStorageBase {
    $value = new ReferenceStorageChild();
    return $value;
}
$alias = &covariantLocalReference();
echo $alias->label;
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// An acquisition publishes its selected address SEPARATELY from the managed lease it took.
///
/// The two are different things and the split is what makes both correctness properties hold:
/// the `Pointer` SSA result is the snapshot the return terminator transports, while the
/// `ReturnRefCell` slot is only the cleanup owner. The emitted guard order is the other half:
/// the owner lookup runs first, an owner-zero address is probed against the active
/// unmanaged-borrow chain, and only a non-matching address reaches the catchable error.
#[test]
fn reference_return_acquisitions_publish_a_pointer_snapshot_on_every_target() {
    let source = r#"<?php
function &snapshotReference(): string {
    $value = 'snapshot';
    return $value;
}
$alias = &snapshotReference();
echo $alias;
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let callee = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("snapshotReference"))
            .expect("the snapshotting callee is lowered");
        let acquisition = callee
            .instructions
            .iter()
            .find(|inst| inst.op == Op::AcquireRefCell)
            .expect("the returned cell is acquired before the frame exits");
        let captured = acquisition
            .result
            .expect("the acquisition publishes the address it selected");
        let value = callee.value(captured).expect("the captured address is a value");
        assert_eq!(
            value.ir_type,
            crate::ir::IrType::I64,
            "{name}: a reference-cell address is one machine word"
        );
        assert!(
            matches!(value.php_type, crate::types::PhpType::Pointer(_)),
            "{name}: the by-reference return transports an address, not the declared payload"
        );
        let Some(crate::ir::Immediate::LocalSlot(owner)) = acquisition.immediate else {
            panic!("{name}: the acquisition names its managed lease slot");
        };
        assert_eq!(
            callee.locals[owner.as_raw() as usize].kind,
            LocalKind::ReturnRefCell,
            "{name}: the lease lives in the frame's reference-return owner slot"
        );
        let returned = callee
            .blocks
            .iter()
            .find_map(|block| match &block.terminator {
                Some(Terminator::Return { value: Some(value) }) => Some(*value),
                _ => None,
            })
            .expect("the callee returns a value");
        assert_eq!(
            returned, captured,
            "{name}: the return transports the acquisition's snapshot, not a re-read cell"
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let lookup = assembly
            .find("__rt_reference_cell_owner")
            .expect("the acquisition asks for the address's managed owner");
        let borrow = assembly
            .find("__rt_reference_cell_is_unmanaged_borrow")
            .expect("an owner-zero address is probed against the active borrow chain");
        let guard = assembly
            .find("__rt_borrowed_reference_return_error")
            .expect("a non-matching owner-zero address fails closed");
        assert!(
            lookup < borrow && borrow < guard,
            "{name}: owner lookup {lookup} < borrow probe {borrow} < guard {guard}"
        );
    }
}

/// A concretely typed array local widens to the declared payload BEFORE its cell is created.
///
/// The caller dereferences the transferred cell with the representation of the callee's declared
/// result, which for a general PHP `array` is `Mixed`. Widening after the cell existed would
/// leave the caller's alias pointing at the pre-widening storage, and returning the narrow cell
/// would make the caller read the payload with the wrong shape.
#[test]
fn typed_array_reference_returns_widen_to_the_declared_payload_on_every_target() {
    let source = r#"<?php
function &widenedArrayReference(): array {
    $values = [1, 2];
    return $values;
}
$alias = &widenedArrayReference();
echo count($alias);
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let callee = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("widenedArrayReference"))
            .expect("the widening callee is lowered");
        let promotion = callee
            .instructions
            .iter()
            .position(|inst| inst.op == Op::PromoteLocalRefCell)
            .expect("the widened local is promoted to a managed cell");
        let acquisition = callee
            .instructions
            .iter()
            .position(|inst| inst.op == Op::AcquireRefCell)
            .expect("the promoted cell is leased to the caller");
        assert!(promotion < acquisition, "{name}: promote {promotion} < acquire {acquisition}");
        let Some(crate::ir::Immediate::LocalSlotPair { first, .. }) =
            callee.instructions[promotion].immediate
        else {
            panic!("{name}: promotion names the local slot it rewrites");
        };
        assert_eq!(
            callee.locals[first.as_raw() as usize].php_type.codegen_repr(),
            crate::types::PhpType::Mixed,
            "{name}: the cell's payload matches what the caller reads back through it"
        );
        assert!(callee.instructions[..promotion].iter().any(|inst|
            inst.op == Op::StoreLocal
                && inst.immediate == Some(crate::ir::Immediate::LocalSlot(first))),
            "{name}: an initial value reaches the widened slot before promotion");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// A by-reference path with no accepted return fails closed instead of handing back a raw null.
///
/// A missing declared result means the checker runs no return-coverage analysis, so an inferred
/// non-void by-reference function can still fall through. The result register carries a cell
/// ADDRESS the caller dereferences and may alias, so the placeholder a by-value return would use
/// is not safe here; that path raises a catchable `Error` and every value-carrying return still
/// transports an acquired address.
#[test]
fn by_reference_fallthrough_paths_fail_closed_on_every_target() {
    let source = r#"<?php
class FallthroughReferenceSource { public string $text = 'present'; }
function &optionalReference(FallthroughReferenceSource $source, int $choice) {
    if ($choice > 0) {
        return $source->text;
    }
}
$source = new FallthroughReferenceSource();
$alias = &optionalReference($source, $argc);
echo $alias;
"#;
    for name in TARGETS {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let callee = module
            .functions
            .iter()
            .find(|function| function.name.eq_ignore_ascii_case("optionalReference"))
            .expect("the partially returning callee is lowered");
        assert!(
            callee
                .blocks
                .iter()
                .any(|block| matches!(block.terminator, Some(Terminator::Throw { .. }))),
            "{name}: the path without an accepted reference raises a catchable Error"
        );
        for block in &callee.blocks {
            let Some(Terminator::Return { value: Some(value) }) = &block.terminator else {
                continue;
            };
            let producer = callee
                .instructions
                .iter()
                .find(|inst| inst.result == Some(*value))
                .unwrap_or_else(|| panic!("{name}: a returned address has a producing instruction"));
            assert_eq!(
                producer.op,
                Op::AcquireRefCell,
                "{name}: only an acquired cell address is returned by reference"
            );
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Coercion failures cannot expose a new scalar reference view to a handler on any target.
#[test]
fn protected_coercing_scalar_reference_returns_are_explicitly_refused_on_every_target() {
    let sources = [r#"<?php
function &protectedIntegerReference(mixed $input): int {
    $value = $input;
    try { if ($input === null) { throw new TypeError('guard'); } return $value; }
    catch (TypeError $error) { var_dump($value); $fallback = 0; return $fallback; }
}
"#, r#"<?php
class ThrowingProtectedReferenceString {
    public function __toString(): string { throw new Exception('cast'); }
}
function &protectedStringReference(mixed $input): string {
    $value = $input;
    try { if ($input === null) { throw new Exception('guard'); } return $value; }
    catch (Exception $error) { var_dump($value); $fallback = 'safe'; return $fallback; }
}
"#];
    for name in TARGETS {
        for source in sources {
            let error = super::try_lower_source_at_for_target(source, Path::new("main.php"),
                Path::new("."), Target::parse(name).unwrap()).unwrap_err();
            let LoweringError::Unsupported(error) = error else { panic!("{name}: expected a source refusal"); };
            assert!(error.message.contains("coercing this local to a different payload representation inside try/finally"),
                "{name}: {}", error.message);
        }
    }
}

/// Nullable object staging keeps handler reads valid across conditional runtime promotion.
fn verify_protected_nullable_object_reference_returns_use_dynamic_slot_state(name: &str) {
    let sources = [("caughtNullableReference", r#"<?php
function &caughtNullableReference(SimpleXMLElement $root): SimpleXMLElement {
    $value = $root->missing->child;
    try { return $value; }
    catch (TypeError $error) { var_dump($value); throw $error; }
}
"#), ("finallyObservedNullableReference", r#"<?php
function &finallyObservedNullableReference(SimpleXMLElement $root): SimpleXMLElement {
    $value = $root->missing->child;
    try { return $value; }
    finally { var_dump($value); }
}
"#)];
    for (function_name, source) in sources {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|function| function.name == function_name)
            .unwrap_or_else(|| panic!("{name}: missing {function_name}"));
        assert!(function.instructions.iter().any(|inst| inst.op == Op::PromoteLocalRefCell),
            "{name}: {function_name} must promote after its object guard");
        assert!(function.instructions.iter().any(|inst| inst.op == Op::AliasLocalRefCell),
            "{name}: {function_name} must attach the source name to the staged cell");
        assert!(function.instructions.iter().any(|inst| inst.op == Op::LoadRefCell),
            "{name}: {function_name} handler/finalizer reads must use dynamic ref-cell loads");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {function_name}: {error:?}"));
    }
}

supported_target_cases!(protected_nullable_object_reference_returns_use_dynamic_slot_state,
    verify_protected_nullable_object_reference_returns_use_dynamic_slot_state);

/// A typed by-reference parameter cannot be installed as an array reference element.
///
/// A plain local passed to `int &$x` is a borrowed raw frame word, not a managed mixed cell,
/// so the entry would later dereference invalid storage after the call returns.
#[test]
fn typed_reference_parameter_array_element_is_refused_on_every_target() {
    let source = r#"<?php
function refs(int &$x): array { return [&$x]; }
$n = 1;
$a = refs($n);
"#;
    for name in TARGETS {
        let error = match super::try_lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(name).unwrap(),
        ) {
            Ok(_) => panic!("{name}: typed reference array element must be refused"),
            Err(LoweringError::Unsupported(error)) => error,
            Err(other) => panic!("{name}: expected a refusal, got {other:?}"),
        };
        assert!(
            error.message.contains(
                "A typed by-reference variable cannot back an array reference element"
            ),
            "{name}: {}",
            error.message
        );
    }
}
