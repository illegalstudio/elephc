---
title: "The Code Generator"
description: "How EIR becomes target assembly and links against the shared runtime."
sidebar:
  order: 7
---

**Source:** assembly emitter `src/codegen/`; EIR lowering `src/ir_lower/`;
literal eval planning `src/eval_aot.rs`; IR model and validation `src/ir/`;
shared runtime/ABI support `src/codegen_support/`; optional bridge crates under
`crates/`.

Codegen is a single EIR pipeline. The checked and optimized AST is always
lowered into EIR, IR passes run over that module, and `src/codegen/` emits the
user assembly for the selected target.

Final symbol-visibility processing consumes the owned user assembly buffer and
appends its directives in place. ELF hidden symbols and Mach-O private externs
retain their first-declaration order, export allowlists and linker-supplied
internals. Reusing reserved capacity avoids allocating another copy of the
complete assembly body during executable and library finalization.

Dynamic operators with boxed operands share a synthetic EIR function per operator
when internal object handlers are available. Scalar counterparts use the ordinary
boxing conversion; source expressions are evaluated before the call and their
owners remain rooted until it returns. Each helper lowers the existing native
handler precedence and scalar fallback once. This prevents an opaque eval catalog
from copying the same operator graph into every prelude function. Typed scalar
operations and statically selected object handlers retain their direct paths.
The helpers use compiler-only names and are excluded from PHP function and
callable inventories. They pass through the same normalization, effect analysis,
optimization and target-aware codegen as other EIR functions.
Increment and decrement have separate helpers so PHP's string, boolean and null
update rules remain distinct from arithmetic. Post-increment and post-decrement
keep selecting the original value in the caller.

Callable wrapper lowering reuses private module snapshots within one codegen run.
Wrapper construction extends their literal pools while preserving the source
functions and class metadata. An active snapshot stays outside the reusable pool
until its wrapper has finished emitting, so nested wrappers have independent data
IDs. This avoids cloning all source EIR bodies for every builtin wrapper.
The same module-scoped state caches source-body PCNTL signal flags and backtrace
requirements. Function contexts and frame setup reuse those immutable facts instead
of rescanning every source instruction for each emitted function. Literal-only
wrapper snapshots preserve the cached body graph; generated runtime requirements
remain tracked separately during emission.

Callable declaration lookup shares a per-emission index for functions, closures,
externs and public include groups. Emitted class-method membership uses the same
immutable source inventory, keyed by exact class spelling, normalized PHP method
name and static or instance kind. The lookup retains the previous scanner's
answers without rescanning all method bodies. Literal-only wrapper snapshots
reuse these tables; a separate module emission starts with an empty index.

Repeated literal-name property reads from boxed `Mixed` receivers share one
synthetic EIR body per lexical class scope, exact property spelling and fetch
mode. The helper borrows the already evaluated receiver and returns the ordinary
owned Mixed result through normal frame and exception cleanup. It lowers the
original literal `DynamicPropGet`, preserving declared slots, visibility, magic
accessors, dynamic hashes and typed initialization. Single sites, quiet reads,
property hook bodies and other input or result representations retain inline
lowering. The helper inventory is prepared once per module emission, avoiding
repeated large class-dispatch ladders in the assembly buffer.

Repeated literal-name property writes on boxed receivers share helpers the same
way, also keyed by the original value type. Borrowed, persistent and scalar
values are retained by the inner store. An owned Mixed box that the inline store
would adopt (no EIR release and no scoped cleanup) gets its own body whose
parameter is owned, so the inner store adopts it exactly as inline, on every
path. A magic `__set` only borrows its value, so the runtime write retires an
adopted box once `__set` returns or throws. When the eval bridge is linked, the
eval-object probe that runs before the native arms hands an adopted box back to
them untouched.

Literal property reads on known object receivers resolve the runtime class before
selecting storage or magic accessors. For a dynamic name, the class-specific hash
entry wins, including a stored null: the `MagicRead`, `MagicIsset`, `MagicEmpty`
and `MagicProbe` runtime actions carry that class's hash offset and probe it
first, so a lazy getter that caches its result as a property runs once. A miss
follows PHP's accessor order. `isset()` and `empty()` consult `__isset`, while
`??` (`MagicProbe`) asks `__isset` only when declared and then reads `__get`,
reusing the boxed receiver's accessor arm and retiring its owned cell after the
concrete result cast.

Function-local references to named globals borrow the process symbol address through
`LoadGlobalRefCell`, rather than promoting an uninitialized GlobalAlias frame slot.
The boxed symbol owns its payload. A per-emission inventory over all function tables
selects the existing persistent Mixed publisher for ordinary writes to referenced
globals, keeping captured wrapper identity and publishing before payload retirement.
This corrects local alias values, global rebinding, snapshots and destructor ordering.
The `$GLOBALS` view is a literal-name projection backed by per-global written markers:
`unset($GLOBALS['name'])` clears the binding, dynamic keys are rejected, and nested
element writes through a literal key still do not write back.

Reads of a referenced global look through the wrapper, so a by-value copy never becomes
another alias.

A `&$x` array literal element whose variable is a program global cannot rebind the name,
because the value lives in the symbol rather than a frame slot. Lowering stages a hidden
alias instead: `reference.cell_share_storage` turns the symbol's value into a persistent
reference and returns a managed cell holding a share of it, which the element then binds.
`DetachGlobalReference` drops the symbol's share when the global is unset, so the
remaining aliases keep their value.

Finite string-callable analysis keeps CFG local states sparse. An absent slot
means unknown; joins retain a finite fact only when both predecessors have it,
union their names and drop the fact when the finite-name budget is exceeded.
Reference and opaque scope writes remove the affected facts. Exception-handler
roots start unknown. This avoids allocating a locals-sized vector for every
block while preserving open runtime callable dispatch.

Runtime-selected native methods that need distinct argument plans select their
concrete class in EIR before evaluating the arguments. This includes variadic
collectors, surplus user-method arguments and missing methods handled by `__call`.
Magic hooks receive the original method name and a boxed PHP array built through
the shared argument-container lowering, preserving named and unpacked keys.
Their array ABI stays generic even when a known call supplies homogeneous values.
Receiver, argument-container and result owners participate in ordinary EIR
unwind cleanup. A possible magic fallback also prevents inferring a common native
return representation from explicitly declared methods alone.

An explicitly declared indexed-array builder keeps its element contract when
an append receives a physically boxed value with an exact checker proof. The
checker records the declaration, current receiver element, and stable RHS variable
type agreeing at that source point; conflicting visits disable the proof.
The RHS must be definitely bound and free of global, static, reference, or eval
aliasing that could invalidate its checked type.
Lowering extracts proven scalar or callable values before
array representation discovery considers widening the builder. Scalar casts
produce the integer, float, boolean, or independent string result; callable
unboxing retains its descriptor. Temporary source owners retire after extraction,
while borrowed loop-local cells retain their existing lifetime.

This matters for scalar hash `foreach` bindings, which remain boxed `Mixed` so
the loop variable preserves each entry's runtime tag. Builtins such as
`array_flip()` can produce integer values from keys that were statically typed
as strings before a reindexing sort. The append converts only at the declared
`array<T>` sink, keeping the builder's storage suitable for typed property stores
and returns. Inferred builders and unknown, nullable, or differently typed append
values keep their existing widening behavior.

Literal scalar `settype()` updates on boxed locals use the ordinary EIR cast and
assignment path, including hash `foreach` bindings. That path publishes the write
to storage discovery and ownership cleanup, so loop backedges retain the actual
runtime tag and replacing a string retires its previous owner. It also preserves
boxed storage after a conversion narrows the logical value type, so consecutive
`settype()` calls use the same cleanup path. The assignment path preserves
the boxed value contract for static and reference-bound cells before conversion,
and returns `true` after a
successful conversion.

Switch dispatch uses integer comparisons only for PHP integer subjects and labels.
Other PHP values use loose equality, preserving boolean conversion, array comparison
rules and object-to-number warnings. Float comparisons with null test numeric zero
without the NAN warning emitted by an explicit boolean conversion.
Owned operands and temporary comparison boxes publish exception cleanup records
until normal retirement, including when a warning handler throws into a local catch.
The checker records a switch comparison's exception state after evaluating its label
and before entering an arm, so catch bindings and pre-arm values join correctly.
Recursive array/property comparisons use the same ABI guard builder for their owned
cells. A scalar fallback publishes each source owner once. Simple variable switch
subjects reload their storage between labels so callbacks can update later matches.
Dynamic variable subjects have no unused initial load. Each reload retires its own
converted value, with provisional local guards protecting owned unboxed views if
a comparison callback throws; finalization removes cleanup for borrowed views.
The same local-view guards protect direct equality operands and evaluated case labels.
Pending operands publish those guards before later expressions that can unwind, then
detach them before the consuming comparison takes over their cleanup.
Boxed reference operands also pass their stable storage address to
`__rt_mixed_loose_eq_refs`. An object conversion warning selects its wording from
the original numeric tag, then reloads the current box after the handler returns.
Assignments through the reference can retire the original box, so retaining or
casting that saved box would preserve a stale value or read freed storage.
The converted object becomes a borrowed stack cell containing integer or float one;
the complete equality table then compares it with the updated operand. This also
handles new strings, arrays, objects and Closure descriptors, including a second
conversion warning or throw. Scalar conversion keeps the structural recursion depth.
Closure descriptors use the shared warning helper's fixed class spelling in both
the generic table and specialized Mixed/number comparisons. Implicit string
callables use `CallableValueNew` and implicit array callables `CallableArrayNew`
instead of `FirstClassCallableNew`, retaining the same invocation descriptor and
captures without PHP object identity; each also records its origin flag in the
descriptor kind word (see "Callable descriptors and invokers"). Numeric
comparison checks the descriptor's object handle before selecting Closure conversion;
invocation target kinds alone do not distinguish these PHP value forms. Each global runtime
entry explicitly branches to its shared body so linker section collection retains it.

A declared `callable` reaches codegen as a boxed `Mixed` cell (see `DeclaredCallable` in the
type checker guide). `Op::NormalizeCallable` with the `Immediate::DeclaredCallableNames` marker lowers it
through `lower_elephc_normalize_callable` with `declared_callable_candidates` set, so the string
dispatch only emits cases for the program's functions, its static methods and the recorded
literal builtin names (`declared_callable_name_cases`, which skips a name whose prelude helpers
are absent). The set is never widened, even when it yields no case. A runtime-selected
builtin outside it misses; when `is_callable()` accepts the
name, the miss throws a catchable `Error` naming it. A function entered from `eval()` tries the
eval callback fallback first; a function that owns an eval context checks before it, since that
context resolves every builtin. Only a
value typed exactly `callable` carries the marker: a union such as `?callable` (stored as plain
`Mixed`), a variadic element read through `foreach`, and a declared `callable` handed to a
builtin callback (`__elephc_normalize_callable` for `array_map()` and `call_user_func()`, the boxed
`usort()` path) normalize without it, through the open dynamic-call table.

## Pipeline Position

Internal value classes can declare operator adapters in their shared
`ClassContract::operators` metadata. Type inference resolves their result types,
and EIR lowering emits ordinary typed calls after evaluating and capturing
operands in source order. Boxed operands branch on the actual runtime class
before scalar fallback. Magician consumes the same metadata. Decimal work stays
in `elephc-bcmath`; the existing target-aware BCMath ABI shapes marshal class
operations on every supported target. Identity comparisons bypass this dispatch.
AST effect and exception summaries retain potentially dispatched arithmetic,
including unused results and calls through mixed parameters. Literal scalar
arithmetic keeps its ordinary folding rules.

```text
PHP source
  -> Lexer
  -> Parser
  -> Magic constants
  -> Conditional compilation
  -> goto lowering
  -> Resolver / autoload
  -> NameResolver
  -> AST constant folding
  -> Type checker / warnings
  -> AST optimizer passes
  -> AST -> EIR lowering
  -> EIR validation
  -> EIR optimization passes
  -> EIR -> target assembly
  -> runtime cache
  -> assembler / linker
  -> binary or cdylib
```

`--emit-ir` stops after lowering and IR optimization, printing the textual EIR.
Normal builds continue through `codegen::generate_user_asm_from_ir_with_options`
and link the resulting user object against the cached runtime object.

## Module Layout

| Path | Responsibility |
|---|---|
| `src/codegen/mod.rs` | Public codegen facade, EIR backend entry points, runtime metadata finalization |
| `src/codegen/block_emit.rs` | Function/block traversal, prologues, top-level entry and deferred EIR wrappers |
| `src/codegen/lower_inst.rs`, `src/codegen/lower_inst/` | Instruction lowering, including typed runtime-target dispatch with no PHP-name lookup |
| `src/codegen/lower_inst/runtime_calls.rs`, `runtime_functions/` | Validates and lowers typed `RuntimeCallTarget` / `RuntimeFnId` operations into target-aware backend implementations |
| `src/codegen/lower_inst/builtins/eval.rs` | Literal-eval AOT bodies, scope synchronization, bridge calls, and dynamic post-barrier dispatch |
| `src/codegen/eval_inventory_helper.rs` | The one module-level helper that seeds a fresh eval context with the AOT metadata inventory |
| `src/codegen/eval_status_helper.rs` | The one module-level helper that turns an eval bridge status into its throw/fatal handler |
| `src/codegen/shared_helper.rs` | Synthetic EIR scaffolding and frames for sequences emitted once per module instead of at every call site |
| `src/codegen/lower_term.rs` | Terminator lowering for returns, branches, switches, and unreachable paths |
| `src/codegen/block_layout.rs` | Machine block order (cold blocks last) and compare-branch fusion eligibility |
| `src/codegen/parallel_moves.rs` | Direct scalar block-argument copies ordered as a parallel move |
| `src/codegen/machine_peephole.rs` | Late per-function machine peepholes over emitted assembly text |
| `src/codegen/context.rs` | EIR function emission state and value materialization helpers |
| `src/codegen/frame.rs` | Stack-frame sizing, local slots, register allocation integration |
| `src/codegen/stack_numeric.rs` | Escape and lifetime proofs for frame-local checked numeric results |
| `src/codegen/value_placement.rs` | Stack/register placement for EIR values |
| `src/codegen/callable_signatures.rs` | Shared EIR signature reconstruction for callable descriptors, native registration, and Fiber wrappers |
| `src/codegen/runtime_callable_invoker.rs` | Generated uniform `(descriptor, argument array) -> Mixed` invoker trampolines |
| `src/codegen_support/abi/` | Target ABI helpers for registers, calls, stack slots, symbols, and frame mechanics |
| `src/codegen_support/arrays.rs` | Shared array metadata helpers used by EIR and runtime support |
| `src/codegen_support/callable_descriptor.rs` | Callable descriptor layout, kind constants, and entry-slot loading |
| `src/codegen_support/callable_invoker_args.rs` | Shared descriptor-invoker argument cloning and boxing helpers |
| `src/codegen_support/sentinels.rs` | Null/uninitialized sentinel constants, tagged-scalar helpers, x86_64 heap-header magic |
| `src/codegen_support/value_boxing.rs` | Shared scalar/string/array/object/iterable boxing into runtime `Mixed` cells |
| `src/codegen_support/wrappers/` | Shared callback and fiber wrapper emitters used by deferred EIR wrapper emission |
| `src/codegen_support/runtime/` | Shared `__rt_*` routines and runtime data emission |
| `src/codegen_support/runtime/eval_bridge.rs`, `eval_scope.rs` | C-ABI value hooks and core materialized-scope helpers for eval |
| `src/codegen_support/platform/` | Target descriptions and assembler/linker naming conventions |

The active backend must remain target-aware. New lowering paths should use the
ABI helpers instead of hardcoding AArch64 or x86_64 register and stack details.

Callable signature reconstruction keeps stored declaration metadata when hidden EIR parameters
change the parameter count. Declared parameter names map defaults, type expressions, attributes,
and declaration flags onto the rebuilt signature; hidden captures receive no source metadata.
Generator classification, declared return type, deprecation, and reference returns remain those
of the declaration. Without a stored signature, EIR generator and reference-return flags provide
the fallback; the coroutine's internal `Mixed` return storage is published as `Generator`.

## Scalar Constants and Immediate Operands

With the default `--regalloc=linear`, integer, boolean, raw null, and floating-point
constants have reconstruction recipes instead of spill slots. A constant used only
as an immediate emits no standalone definition. Other consumers reconstruct it in
their requested register. Float recipes preserve the exact IEEE bits, including
negative zero and NaN payloads. Strings, heap values, and two-word tagged scalars
retain their existing storage and ownership rules.

`src/ir_passes/rematerialize.rs` estimates the cost of keeping a constant in a
register versus reconstructing it. Encodable immediate uses contribute no register
benefit. Other uses receive a loop-depth weight, capped at three nesting levels;
definition cost, callee-save overhead, and a live-range surcharge offset that
benefit. Expensive constants reused in a loop can therefore stay in registers
after LICM places their definitions outside the loop. Register pressure falls back
to reconstruction rather than a constant spill slot. Functions with implicit
exception edges or generator suspension use recipes without allocating registers.
The explicit `--regalloc=stack` mode retains backing slots as a diagnostic baseline.

Allocation and emission share the encoding rules in
`src/codegen_support/abi/immediate.rs`:

| Operation | AArch64 | x86_64 |
|---|---|---|
| Integer add/subtract and compare | Unsigned 12-bit immediate, optionally shifted by 12; negative constants use the inverse add/subtract or `cmn` | Signed 32-bit immediate extended to 64 bits |
| Integer AND/OR/XOR | Repeated, rotated runs of ones in a power-of-two bit width | Signed 32-bit immediate extended to 64 bits |
| Integer multiply | Register operand | Signed 32-bit immediate extended to 64 bits |

These constraints follow the [Arm instruction reference](https://documentation-service.arm.com/static/6245c734b059dc5ff9a8bdab)
and [Intel instruction reference](https://www.intel.com/content/www/us/en/content-details/825760/intel-64-and-ia-32-architectures-software-developer-s-manual-combined-volumes-2a-2b-2c-and-2d-instruction-set-reference-a-z.html).
Values outside an encoding's range use full-width registers. Commutative operations
can exchange operands; comparisons also reverse their predicate. Loop bounds use
the same comparison selection. Checked integer-to-int arithmetic enters the cold
overflow path with one not-taken conditional branch (`b.vs`, `b.ne` for AArch64
multiply, or `jo` on x86_64); the in-range result falls through. The overflow
path reconstructs an immediate operand only when conversion needs it. Boxed
checked arithmetic follows its runtime call ABI unless its entire lifetime is
proven eligible for a frame-local cell.

Loop-carried numeric locals must preserve an overflow-promoted float on later
iterations. `raw_promotable_loop` keeps eligible accumulators and counters in raw
integers, then continues a promoted local as a raw float so later iterations observe
that float. Lowering discovers integer reads of a final Mixed slot inside a
cyclic region, then replays the body with Mixed storage from its first store.
Constraints belong to individual storage bindings, so a name reused after
`unset` retains its new representation. This decision is separate from the
sealed per-call-site closure proof.
`src/ir_passes/numeric_domain.rs` can prove an integer/float domain from a
dominating numeric seed and every writer of a private local. A nonescaping
add/subtract/multiply or numeric increment can reuse a 24-byte frame cell: two integer tags take
checked integer arithmetic, while an existing float remains a float. Both input
payloads are read before the output cell changes. Proven numeric relational
comparisons avoid temporary boxes, compare integer pairs exactly and reject
unordered NaN predicates. Proven numeric `===` and `!==` compare tags inline:
an integer is never identical to a float, integers compare exactly and floats
use IEEE equality. Unknown tags, calls, references
and escaping pointers keep ordinary heap-backed operations.

The same function handles a local that is read where some path has not assigned
it. Zeroed concrete storage is a real value (`""` may be a null pointer), but the
slot must keep its type: by-reference callees, aliases and copies were checked
against it. `src/ir_lower/unassigned_reads.rs` computes definite assignment on the
first lowering's CFG, entering each handler with the state at its
`try_push_handler`, and names the reads that can come first. The body is lowered
again with a hidden boolean flag per local, which the builder updates whenever an
instruction assigns or unsets the slot, or hands its address to a call
(`src/ir/assignment.rs`). Only the named reads test the flag and yield a boxed
value or `null`. A scalar read is guarded only for a use that can tell `null` from
zero, and a read copied into storage whose address escapes stays raw. The frame
prologue clears only slots it must release, so `clear_unassigned_scalars` zeroes
the remaining `int`, `float`, `bool` and raw pointer slots in the entry block. Raw
pointer reads are never boxed: packed fields and extern calls need the address itself.
Code that predicts a local's type before lowering it, such as the element type of
an array literal, asks `LoweringContext::local_read_type`, which answers `mixed`
for a guarded read.

`examples/constant-rematerialization/main.php` demonstrates bounded sample
accumulation with immediate masks, scaling, increments, and a fixed loop bound.

## Frame-local checked numeric cells

Integer destinations expose checked arithmetic conversion in EIR before assigning
call-operand owners. Direct, method, static and statically known callable arguments,
including named and static spread arguments, can therefore use the existing checked
integer sinks. Exact `float` parameters expose the same tree's float cast, so an
in-range integer converts once and an overflowed tree passes its promoted double. Explicit `int` local declarations apply the same conversion to their
initializer and later arithmetic assignments. Inferred locals retain PHP's dynamic
integer or float result. Only add/subtract/multiply trees with concrete integer
leaves take this path; unknown Mixed sources keep the ordinary boundary conversion.
Names declared inside a branch, loop, exception region or include-once guard keep
their existing dynamic reassignment handling throughout the body. This conservative
boundary prevents a skipped declaration from narrowing a sibling arm or a later
write. Explicit declaration initializers still use their own integer destination.

The conversion consumes the final result of the entire tree. Intermediate overflow
still promotes at the original operation, and later operations use its float value.
Compatible left-associated trees and scalar add/multiply operands around right-hand
chains fuse into scalar checked chains. Other closed numeric trees use the frame
cells described below, without allocating heap cells.

`src/codegen/stack_numeric.rs::plan()` runs before frame sizing and selects owned
add/subtract/multiply results from checked integer or proven numeric Mixed
operations, plus numeric increments or decrements, whose complete pointer lifetime
remains in the current activation. Numeric observations and one ordinary local
are permitted, including a declared integer return check or a declared `int`
property narrowing (`PropertyBoundaryCheckedToInt`) or a typed `int` local's
narrowing (`TypedLocalCheckedToInt`) that no pass fused, whose result copies the payload
and preserves its TypeError guard. That narrowing is why `$this->count++` on a
declared `int` property stores a raw word without a heap cell. A checked result may also feed another
closed numeric add/subtract/multiply or increment; every input must be proven
integer or float, including all local writers. A float tag remains floating point
on subsequent operations. A same-block ordered comparison may consume the result
directly when both operands have proven numeric origins, as in the trial-division
condition `$divisor * $divisor <= $candidate`. Strict identity against a proven
numeric partner is admitted on the same terms, including reads of the owning local
as in `$value = $i * 4; if ($value !== 20)`. The product retains overflow-to-float
semantics; this does not require or imply an integer range proof for either counter.
A variadic `min()` / `max()` selection (`MixedMinMax`) over proven numeric operands is
both an observation and a producer: two integer tags compare as integers, any float
promotes both sides to doubles for the comparison only, and the winner's own tag and
payload are copied into the result's cell. A two-argument selection is emitted inline; a
longer one lends its operands to `__rt_mixed_min_max_select`, which carries php-src's
comparison mode across the arguments, and copies the returned winner into the cell.
`$sum += min($i, $count - 1)`, `max($a, $b, 2.5)` in a loop and a checked accumulator
read by `max($total, 0)` after its loop therefore allocate nothing. The by-value
assignment of such a selection (`$r = max($i, $f)`) is an observation too: its
`MixedClone` copies the two words into the variable's own cell.

A selection over operands that are not proven numeric (`mixed` parameters, array elements)
cannot be a numeric cell, because a string or a bool may win. When its result is only read
(by checked arithmetic, an ordered comparison, a scalar cast, `echo`, an
assignment copy and its release) it gets a *guarded* cell instead: the lowering copies an
integer or float winner into that frame cell and returns its address, and clones any other
winner into an owned heap cell. Its users keep their generic lowering, which reads the
value through the pointer either way, and the release helper ignores a pointer outside the
managed heap. `$s += max($a, $b)` with `mixed` operands therefore allocates nothing when
numbers win. A result that escapes (returned, stored, passed on) is always an owned
`__rt_mixed_clone` of the winner, never the retained operand cell: a write through a
reference to the operand's variable mutates that cell in place. A direct
`echo` or `print` of a cell is an observation as well, because it runs the string cast's
tag dispatch and writes the formatted number without retaining the cell.
An array or hash key is also a numeric observation: `$arr[$j + 1]` and
`$arr[$j]` with an `int|float` counter `$j` read the cell's tag and payload into
the key registers inline (a float key keeps PHP's truncation and deprecation),
and a key never counts as a by-reference escape of its slot
(`ir_passes::by_ref_alias`). An operand temporary that pins such a key may be
retired by `unset_local`, which only zeroes the slot.
Integer casts of selected frame cells or reads of proven numeric locals inspect
the runtime tag and load an integer payload directly. A float keeps the existing
boxed conversion on a cold path, including PHP's out-of-range integer value.
AArch64 reaches that deferred path with a wide branch; machine peepholes shorten
it only when the complete function region proves the conditional jump in range.
Unknown values, references and warning-sensitive string-offset or implicit casts
keep their existing lowering. This reuses frame proofs without adding graph scans
or changing the representation of a loop counter.
A proven numeric local also owns one seed cell when an integer or float value is
stored into it directly, as `$row = $bounds[$box]->first` stores a packed field. The
store writes the tag and payload into that cell instead of boxing on the heap.
Re-entering the loop rewrites the same cell, because every read of the slot copies its
payload before the next store. An explicit `mixed_box` of a raw integer or float,
such as a guarded counter's exit publication, is a cell producer when the local is
its only owner. So is an `acquire` that boxes a raw scalar, which appears when range
analysis narrows a checked producer it retained (`$j = $i - 1` into an `int|float`
counter). A guarded entry's tag test reads its seed in the same block as the
payload copy. Nested loops with field-seeded counters therefore allocate nothing
per loop entry.
Private slots in the executable main frame use the same lifetime proof; globals
retain heap storage. A string cast of the final value is an observation, not an
escape: the formatter reads the tag and payload and numeric tags render into concat
scratch without adopting the cell. Delayed reads, escaping consumers, aliases,
references, `eval` and suspension fail the proof.

Independent frame cells do not invalidate each other's borrowed reads. A same-block
read must be consumed before its owning slot is stored or released, or before any
producer that can back that slot executes again, even if its next store comes
later. The per-slot invalidation index is bound to the immutable EIR function.
An `OwnedTemp` or `HiddenTemp` call-operand slot may retain one selected cell
through transparent borrows only with a single same-block store, balanced push/pop
cleanup records and final retirement. Other temporary contracts stay excluded.
Property access may still throw while such an index is staged. The
ordinary unwinding dispatcher ignores frame addresses and retains heap-seed
cleanup; neither the catch boundary nor the cleanup records are removed.

Selected values use 24-byte `mixed` cells in the frame, without heap headers.
`stack_numeric::placement` shares storage only between same-block temporaries
whose payload observations do not overlap, following transparent retains/borrows.
Retiring a proven numeric local compares the stored pointer with the selected
frame cells: a frame-cell hit skips the heap refcount helper because the cell
owns no child allocation, while a heap seed or any other pointer keeps the
ordinary `__rt_decref_mixed` path. The comparison is bounded to four cells; a
function with more numeric cells keeps the helper call.
The last numeric consumer reads both inputs before writing, so its output may
reuse an input cell at that boundary. Any value stored in a local, including a
scoped operand owner, keeps dedicated storage. Groups never share across blocks.
This bounds transient chain storage by live values instead of expression length,
preserving room for recursion on the fixed Fiber stack.
`src/codegen/lower_inst/arithmetic/stack_cell.rs` writes its runtime
tag and payload directly, using the original operands for overflow-to-float
conversion. Selected local stores retain the cell address, scalar observations
copy its payload, and ownership operations skip heap retirement for these cells.
A cell must never escape, acquire heap
children or reach the heap free path. AArch64 and x86_64 use the same layout
through target-aware frame helpers. This storage plan also applies with
`--no-ir-opt`; it is separate from the EIR bounded-counter pass.

## Short-Circuit Branch Conditions

EIR lowering sends `&&`, `||`, and nested `!` directly to their true and false
blocks when an `if`, `elseif`, loop header, or full ternary consumes the condition.
Each operand is evaluated in source order, and a short-circuit edge skips the
remaining operands. Truthiness conversion also releases any owned operand before
branching. These conditions need no boolean merge slot or associated stores and
reloads, even with `--no-ir-opt`, on every supported target.
Whole logical trees allocate operand blocks in source order, including mixed
operators and negation. Continuations between operands without internal control
flow can fall through instead of jumping backward between operands.

When the logical result is itself returned, assigned, or passed to a function,
ordinary expression lowering still materializes its boolean value. The short
ternary `?:` also keeps its value-producing path because it forwards its left value.

## Late Instruction Selection and Machine Peepholes

After EIR passes and register allocation, the backend applies a final set of
target-aware choices while emitting each function. None of them changes
observable behavior, so they run in every optimizer mode.

**Constant-multiply strength reduction**
(`src/codegen/lower_inst/strength_reduction.rs`). An unchecked `imul` by a
constant (one whose overflow the integer range analysis ruled out, so the result
is defined modulo 2^64) is factored as `±m * 2^k` with `m` equal to `1`,
`2^j + 1`, or `2^j - 1`. Each candidate sequence is priced with a per-target
latency and instruction-count model and is kept only when it beats the multiplier:

| Constant | AArch64 | x86_64 |
|---|---|---|
| `x * 8` | `lsl x0, x0, #3` | `shl rax, 3` |
| `x * 9` | `add x0, x0, x0, lsl #3` | `lea rax, [rax + rax*8]` |
| `x * 31` | `lsl x10, x0, #5` + `sub x0, x10, x0` | `mov r10, rax` + `shl rax, 5` + `sub rax, r10` |
| `x * -8` | `neg x0, x0, lsl #3` | `shl rax, 3` + `neg rax` |
| `x * 11` | `mul` (no cheaper sequence) | `imul rax, 11` |

AArch64 accepts at most two ALU instructions within `mul`'s latency, because
`mul` also needs the constant materialized; x86_64 requires strictly lower
latency than its single 3-cycle `imul r, r, imm32`. Checked multiplies keep the
hardware overflow flag and are not rewritten.

**Operand selection.** Integer compares, AArch64 three-operand arithmetic, and
right-hand x86_64 operands read register-allocated values in place instead of
copying them into the result register first.

**Block layout** (`src/codegen/block_layout.rs`). The first block stays first
(the prologue falls into it). Blocks that can only end abnormally
(`unreachable`, `fatal`, `throw`) move after every other block, so a loop's hot
blocks are contiguous. Each block knows its layout successor: an unconditional
`br` to it emits no jump, and a `cond_br` whose then-block is next branches only
on the inverted condition.

**Compare-and-branch fusion.** When a block ends in `icmp` whose only use is the
block's `cond_br`, and only `nop`s follow it, the compare is emitted by the
terminator and the branch consumes its flags directly (`cmp` + `b.ge` /
`jge`) instead of materializing a boolean with `cset` / `setcc` and testing it.

**Cold paths.** Overflow paths of checked integer arithmetic and fused checked
chains are written to a per-function cold section
(`src/codegen/context/machine_layout.rs`) and appended after the function's last
block, which no block can fall into. The hot path only carries the not-taken
overflow branch, and the cold path jumps back after promoting or reporting.

**Block-argument moves** (`src/codegen/parallel_moves.rs`). Edges whose
arguments and parameters are all `int`, `bool`, or `float` copy values directly
into the parameter homes, ordered as a parallel move; a cyclic dependency (such
as a swap) falls back to the general stack-based copy.

**Machine peepholes** (`src/codegen/machine_peephole.rs`) run over each finished
small or loop-carrying function's text. They delete full-width self-moves and the second move of a
`mov a, b` / `mov b, a` pair, forward a value stored to a frame slot into an
adjacent reload of the same slot, and remove unconditional jumps to the label
that immediately follows. Patterns only look through comments and blank lines:
a label is a join point and a directive is opaque. Conditional branches on
AArch64 reach only ±1 MiB, so far branches are emitted as an inverted short
branch over `b` (`cbz x0, 1f; b L; 1:`). The peephole folds that into one
`cbnz x0, L` / `b.cond L` when `L` is a label of the same function and the
function is provably smaller than the conditional reach. The text peepholes run
on functions that are small (up to 8 KiB of assembly text, typically the callees
of hot loops) or contain a retreating CFG edge (an edge to the same or an earlier block
in the block table), up to 256 KiB. Larger bodies without such an edge and very
large bodies (generated helpers and dispatch code such as an eval-heavy
program's top level) skip them to keep
compile time flat; block layout still removes their jumps to the next block. Overflow code
moved to the cold tail repeats its instruction's `@src` marker, so debug line
info and source maps keep pointing at the originating PHP statement.

`examples/machine-peepholes/main.php` shows a fused loop test, an out-of-line
overflow path, and strength-reduced multiplies.

## Compound Array Operations

For a nested write into an associative array, `ArrayFetchForWrite` ensures the
parent entry exists and diagnoses a float key while normalizing it. The
following `HashGetForWrite` carries a boolean EIR marker indicating that the
same key was already diagnosed. Its target lowering rebuilds the normalized
key for the read without emitting the deprecation again. Missing ordinary
hash reads likewise avoid repeating the float diagnostic while formatting
their undefined-key warning.
Compound hash updates carry the same diagnosed-key marker from the read half
to `HashSet`. The marker also reaches the property and static-property write
paths and the boxed `Mixed` array writer, whose `RuntimeCall` then rebuilds the
key with `__rt_php_float_to_int`, so a compound update on a local, a property,
a static property, or a `mixed` local reports one float-key diagnostic.
Increment and decrement expressions capture the old element once, then
calculate and write the new value. These updates also capture a mutable
dimension after eager right-hand-side evaluation and before the read, so an
error handler cannot redirect the write by changing the source index variable.

A null-coalescing assignment (`$a[$k] ??= $v`) is not a compound update: it
probes the element with `??` semantics and writes only when the probe produced
null, so a present element is never written back. The insert converts a float
key again, and reports that second conversion just as PHP does.

Packed indexed arrays apply the same float-key conversion before `ArrayGet`,
`ArraySet`, and existence probes. Compound writes reuse the read's diagnosis,
including when a key becomes boxed `Mixed` or the array is promoted to hash
storage at runtime. Integral float keys convert without a deprecation.

### Append dispatch and raw-int fast path

Every indexed append reads the receiver's low metadata byte inline to select
promoted hash storage instead of calling `__rt_heap_kind`. For a raw-int value,
the append lowering then emits the helper's unique/int-shaped/capacity fast path
inline: one refcount check, the length/capacity pair, the value-type nibble and a
direct slot store. Null receivers, shared arrays, the first append into an empty
array, full arrays and non-int value types jump to `__rt_array_push_int`, which
keeps the existing COW split, shape specialization and growth behavior. The
result remains the container pointer, so the ordinary local/global writeback is
unchanged.

### Typed-array reduction helper

`ArraySumInt` lowers to `__rt_array_sum_int(array, start, end, seed)`. The helper
walks the packed int payload once, starts from the borrowed seed cell's int or
float payload, and mirrors PHP's left-to-right addition. The first `adds`
overflow converts the running integer and the overflowing element to doubles;
later elements are added as doubles. The final int or float is boxed into a fresh
Mixed cell, while an empty range retains the seed cell. The helper runs no user
code and does not warn.

The `array_sum()` builtin keeps its generic boxed fold for associative, Mixed and
float storage. Before installing its warning boundary it checks the source header:
an indexed, 8-byte, int-valued packed array jumps to the raw-seed
`__rt_array_sum_int_i64` entry and returns the boxed sum directly. Every other
shape falls through to the iterator-based fold unchanged.

### Leaf runtime calls

A runtime call whose effect summary excludes throw, warn, fatal, output, refcount
retirement and blocking/network I/O, and whose operands are neither callables nor
objects, cannot re-enter PHP code. The block emitter therefore skips the
diagnostic file/line publication and the backtrace frame setup for those calls.
String search/transform helpers and typed array probes take this path; warning-
or callback-capable helpers keep the existing publication.

### Reserved typed-array append

`ArrayPushReserved` is emitted only after the fill-loop pass sizes the receiver's
initial `array_new` to the exact final element count. The receiver is unique,
non-null, int-shaped and has spare capacity by construction, so lowering stores
one payload word, advances the header length and returns without COW, growth,
metadata checks or a source-local writeback. The generic `ArrayPush` path stays
in place for runtime bounds, shared arrays, non-int values and every unproven
fill loop.

### Unchecked typed-array reads

`ArrayGetUnchecked` carries the array-bounds proof from the
[`ArrayGetBounds` EIR pass](the-ir.md#unchecked-typed-array-reads)
(`src/ir_passes/array_get_bounds.rs`). It reads one raw
int word from the packed payload at a fixed 24-byte header offset and stores the
result as a plain PHP `int`. The op has no null sentinel, storage-kind dispatch,
bounds branch, missing-key warning, or TaggedScalar materialization; the producer
proved the receiver is a private, non-null, int-shaped indexed array and that the
index is in `[0, length)` on every path that reaches the read. Inclusive bounds,
mutable receivers, parameters and any non-cast consumer keep the guarded
`ArrayGet` lowering.

String indexing returns a null sentinel for a missing offset when lowered for
`isset()`, `empty()`, or `??`, allowing null coalescing to select its fallback
without an out-of-bounds warning. Ordinary reads still return an empty string
and warn. A float string offset is converted to an integer by a warning-marked
`FToI` instruction before `StrCharAt`. A boxed float uses a marked integer cast
that checks its runtime tag and issues the same warning. A boxed variable is
fetched again after its warning handler returns, matching PHP when the handler
changes that variable.

## Runtime Split

Codegen always produces two compiler-owned artifacts:

1. **User assembly** from `src/codegen/`, containing lowered PHP functions,
   methods, top-level entry code, user metadata, and literal data.
2. **Runtime object** from `src/codegen_support/runtime/`, cached by compiler
   version, target, heap size, runtime features, and PIC mode.

The linker may also add optional bridge staticlibs as a third class of input.
For example, dynamic eval links `libelephc_magician.a`; fully AOT literal eval
does not. Bridge archives are discovered and linked by `src/linker/` rather
than emitted by the assembly backend.

Runtime feature selection is derived from the EIR module plus CLI-owned modes
such as `--web`. This keeps ordinary binaries from carrying unused helper
families while preserving deterministic linking.

For `substr()` and `strpos()`, simple string subjects and exact scalar arguments can be read
without acquiring a full copy of the subject. The shared argument planner still controls named
parameter order and defaults. Property reads keep the receiver rooted through the call, and a
substring result is persisted before that receiver is retired. Calls with side effects,
coercions, or spreads use ordinary operand ownership. Final local storage is checked
after lowering; widening a participating string local retries the body with ordinary argument roots.
Persistence adopts a transient concat allocation only when the pointer is the exact base of a
live heap block; substring views and other interior pointers are always duplicated.

## Builtin Boundary

Each PHP builtin surface has one dependency-neutral contract in
`crates/elephc-builtin-contract`. The AOT home file in
`src/builtins/<area>/<name>.rs` joins its `BuiltinSemantics` by stable `BuiltinId`.
Checker validation/result typing, optimizer effects, ownership/aliasing,
runtime/link requirements, callable policy, argument lowering, and EIR lowering
consume that assembled view without repeating signature metadata.

Lowering emits reusable EIR primitives/graphs or an `Op::RuntimeCall` carrying a
typed `RuntimeCallTarget`. `src/codegen/lower_inst/runtime_calls.rs` and the bounded
`runtime_functions/` groups select the concrete target-aware implementation. PHP
builtin names are absent from backend dispatch. Only compiler-resident language
constructs such as `eval`, `isset`, `unset`, `empty`, `exit`, and `die` retain the
separate `LanguageConstructCall` path.

## Reflection Reachability

Synthetic builtin Reflection classes are lowered from EIR reachability rather than emitted as a
fixed full surface in every native program. The EIR lowerer collects Reflection classes found in
value types, object construction, static calls, and method-dispatch candidates, then adds their
parents and implementation owners before lowering concrete methods and property-initializer
thunks. An eval whose source is known only at runtime keeps the full Reflection surface because
its class and method names resolve only then; a literal eval fragment contributes exactly the
Reflection classes its parsed source names (`ir_lower::program::eval_demand`), the same rule the
DateTime alias surface and the AST reachability pass apply to it.

Some Reflection getters materialize a new Reflection object into a `mixed` property slot instead
of emitting an EIR object-construction operation. For those slots, the lowerer also includes the
materialized class when the holder is reachable and the getter name is present in the module's
string data. It repeats this companion scan to a fixed point because a returned Reflection object
can itself hold another materialized Reflection object. This keeps getter-returned objects' method
and `__toString` tables available without pulling the entire Reflection hierarchy into programs
that never call those getters. A getter name assembled at runtime never reaches the string data,
but it can only be called through a runtime-resolved callable — `$holder->$name()`,
`call_user_func([$holder, $name])` and `[$holder, $name]()` all lower to a
`CallableDescriptorInvoke` — so a module containing one treats every getter as named. That cost
falls only on programs that build a holder and make such a call.

## Reflection `__toString()` Dumps

`ReflectionMethod`, `ReflectionFunction` and `ReflectionParameter` answer `__toString()` from a
`__string` slot filled when the owner object is materialized. The dump is rendered at compile time
by `src/codegen/lower_inst/objects/reflection/callable_to_string.rs`, so a compiled program never
walks metadata to print it. Eval materialization also fills the slot so casts work both inside
and after the eval fragment:

- The dumps omit the `@@ <file> <line> - <line>` header: a compiled binary cannot honestly name
  a source that need not exist where it runs. Supported default forms and remaining source
  spelling limits are listed in [the Reflection API documentation](../php/classes.md).
- `elephc_builtin_contract::reflection_format` shares float, string and union formatting with
  eval. Float defaults use 14 significant digits. Value strings escape control and non-ASCII bytes,
  and `iterable` renders as `Traversable|array`. Its `union_member_rank` is also the order both
  engines sort `ReflectionUnionType` metadata with, so `getType()` and `getTypes()` answer in the
  same order as the dump (#1118).
- Method headers distinguish the overwritten parent declaration from the root prototype.
  `ClassInfo::declared_interfaces` retains the direct clauses separately from flattened interfaces:
  the last newly implemented contract supplies the interface prototype, while an inherited method
  keeps its parent's prototype when no new contract applies.
  Deprecated declarations carry the `deprecated` marker, and internal method dumps label
  tentative return types using the shared `reflection_methods` catalog.
- A function or method is marked internal by the same answer `isInternal()` gives, and its module
  comes from the builtin contract.
- `getDeclaringFunction()` reflectors are built without parameters, to avoid an infinite
  `ReflectionParameter` → declaring function → `ReflectionParameter` emission. Their dump is
  rebuilt from the member's name and stored as a string, which carries no such cycle.

A parameter default whose dump PHP prints from its written AST, rather than from its value
(`new Foo(...)`, `Foo::BAR`), goes through
`src/codegen/lower_inst/objects/reflection/default_export.rs`. It exports only the subset PHP
8.5.11 was measured on; anything else falls back to the evaluated value.
AST string exports preserve raw PHP bytes through the compiler's literal-byte representation.
The dedicated dump property emitter decodes it at the final storage boundary; genuine private-use
Unicode names are encoded first so they cannot be mistaken for escaped bytes.
Array defaults are rendered from their source expression to distinguish folded values from ASTs.
Folded values apply last-wins keys and compact lists recursively; arrays inside an AST export
retain all folded keys. Null or fractional keys keep the array's written form instead.
String key identity uses PHP bytes, so equivalent Unicode and byte-escape spellings overwrite
the same key. Constant references left in the AST retain their names without being evaluated.
Global and scoped array-valued defaults retain their written constant name independently of
their resolved value. The constant metadata evaluator also retains nested arrays, including
class constants exposed by declaring-class Reflection objects.
Relative class-name defaults resolve in the method's declaring scope. Trait-relative class names
remain written even through composition and aliases; the EIR module retains imported trait method
keys separately so display scope does not change `getDefaultValue()` binding.
An implicit item after the maximum integer key also retains its written form. The parser keeps
that item as an append entry, and mixed-literal effects preserve its catchable runtime error.

## Eval Lowering Boundary

Literal `eval()` calls reach EIR as `EvalLiteralCall`. The shared planner in
`src/eval_aot.rs` classifies the fragment before target assembly is chosen:

1. Direct-local and fully static plans become native instructions or internal
   EIR functions and require no eval runtime state.
2. Scope-backed AOT plans use `EvalScopeGet`/`EvalScopeSet` and enable only the
   core `eval_scope` runtime feature.
3. Dynamic or unsupported plans materialize `EvalContext`, `EvalScope`, and
   optional `EvalGlobalScope` slots, call the Magician C ABI, and enable
   `eval_bridge`.

The lowerer preserves PHP source evaluation order before ABI materialization,
boxes values into the shared `Mixed` cell representation, and uses the normal
target-aware call helpers on the three executable hosts: macOS ARM64, Linux
ARM64, and Linux x86_64. See [Eval Runtime Architecture](eval-runtime.md) for the
complete boundary.

### Sequences that are identical at every call site are emitted once

Two eval sequences are the same at every site that needs them, and are therefore
module-level helpers rather than inline copies:

- seeding a fresh eval context with the AOT metadata inventory
  (`src/codegen/eval_inventory_helper.rs`), and
- turning a bridge status into its throw/fatal handler
  (`src/codegen/eval_status_helper.rs`).

Both were inlined at first, which made assembly size quadratic in the number of
eval call sites. On `examples/eval/main.php` (169 sites) the inlined form emitted
32.4M lines / 770 MB of assembly and took 477 s to compile on the reference
machine; the hoisted form emits 5.6M lines / 156 MB and takes 81 s, with the same
program output. Their runtime guards never made the duplicate copies execute;
only their presence cost anything. Emit such a sequence once, measure the
assembly, and only then decide it needs its own helper.

A helper built this way has three hard constraints.

Its label must be GLOBAL (`emit_global_shared_helper`). This is not about
reachability — a forward `bl` to a local label resolves inside one object file —
it is about section and atom ownership: `label_global` opens a per-symbol
`.text.<name>` section on Linux so `--gc-sections` can drop the helper
independently and cannot attribute it to whatever function happened to be open,
and it marks the helper `.globl` on macOS so `-dead_strip` treats it as its own
atom.

Its state must not live in a frame-POINTER local: the shared-helper prologue
builds a fixed frame (32 bytes on AArch64, 24 on x86_64) with no room for one, so
a local addressed from the frame pointer would land in the caller's stack. An
`sp`-relative slot is no substitute here, because these bodies displace `sp` while
staging constant values. The eval catalog instead parks its context handle in a
module-level symbol declared in `src/codegen_support/runtime/data/fixed.rs`, which
is deliberately process-global: no registration call executes user PHP or
suspends a fiber, and `--web` workers are separate processes, so the transaction
cannot re-enter itself. A registration path that ever gains a user callback would
have to make that slot per-thread.

A helper CANNOT read the caller's eval scratch frame, because inside it `sp`
belongs to the helper: any `EVAL_*_OFFSET` access would pick up unrelated bytes.
Caller-frame values must be passed as arguments — the status dispatch receives
the pending Throwable in argument register 1 (`x1` / `rsi`) for exactly this
reason. Getting it wrong produced a program that ran, but raised an empty-class
`Uncaught` instead of the real exception.

## Emit Modes

`--emit executable` is the default and emits a process entry point. `--emit
cdylib` emits a PIC user object with `#[Export]` trampolines, ABI/error/memory
helpers, and lifecycle symbols for embedding hosts. Every export uses a native
exception boundary; scalar exports preserve their C signatures and publish
status through `elephc_last_status()`, while string-return exports preserve
their fixed scalar/string inputs, append output pointer/length parameters,
return status directly, and copy the PHP byte string into caller-owned heap
storage. Boundary nesting is explicit and concat scratch state is saved and
restored around each entry. Internal symbols are hidden on ELF (including
driver-supplied `_init`/`_fini`) and private externs on Mach-O, so separate
loaded Elephc modules do not preempt each other's runtime state and Mach-O
`-dead_strip` has real roots to collect against.

## Key Mechanisms

### Source markers

Codegen can leave `@fn`/`@endfn`, `@block`, and `@src` comment markers in the
assembly; `Emitter::source_markers` gates them and the CLI-facing decision is
`emit_source_map || emit_debug_info` (see `src/pipeline/backend.rs`). Both the
`--source-map` JSON map and the DWARF line/function ranges produced by
`--debug-info` are derived from these markers, so a standalone `--debug-info`
build still gets PHP locations. When neither flag is passed the markers are
omitted and the `.s` file stays smaller.

### Mixed boxing

`src/codegen_support/value_boxing.rs` owns the shared emitters that box PHP
values into runtime `Mixed` cells. A boxed cell pairs a runtime tag byte
(0 int, 1 str, 2 float, 3 bool/false, 4 array, 5 assoc array, 6 object,
7 mixed/union/iterable, 8 null) with the payload; tag values and payload
register conventions must match `__rt_mixed_from_value`. Owned boxing paths
transfer or release references so payloads are never double-freed. `Union(...)`
and `Iterable` values reuse the same boxed representation.

### Staging a builtin's integer arguments

A builtin whose integer argument may arrive BOXED cannot load its arguments in
ABI order. Unboxing calls `__rt_mixed_cast_int`, which clobbers every
caller-saved argument register, so any argument already loaded would be
destroyed by the unboxing of a later one.

The rule is: resolve every boxed integer argument FIRST, park each on the stack,
load the remaining arguments into their ABI registers, then pop the parked ones
back — in reverse staging order, since the stack is LIFO. An argument that is not
boxed is loaded in place, which keeps the common path identical to a builtin that
never needed staging at all.

`array_fill()` is the worked example
(`src/codegen/lower_inst/builtins/arrays/fill_helpers.rs`): `$start` and `$count`
both go through `stage_boxed_fill_integer` / `settle_fill_integer`, and the
string fill helper's `(count, ptr, len)` ABI — which puts the count in the FIRST
argument register rather than the second — is settled the same way.

Which representations need staging:

- `Int` / `Bool` — no. One register, loaded directly.
- `TaggedScalar` — no. The payload lives in the value's own slot and the null tag
  in the adjacent one, so loading the slot into an ABI register already yields the
  integer. A `?int` that is genuinely `null` still reaches the builtin as its
  sentinel payload rather than PHP's "passing null is deprecated, treated as 0",
  which is a gap in the tagged-null surface and not in the staging.
- `Mixed` / `Union` — yes. `resolve_int_operand_to_result` unboxes them through
  `__rt_mixed_cast_int`, which is the call that forces the ordering.

A local whose value came from checked integer arithmetic is `Mixed`, because the
product or sum may overflow to float: `$n = $this->w * $this->h` is boxed while a
literal, a parameter, or the same expression folded at compile time is not. That
asymmetry is why a missing stage looks like a defect that only happens inside a
method (issue #502).

### Callable descriptors and invokers

`PhpType::Callable` stays one pointer wide, but the pointer targets a
descriptor (`src/codegen_support/callable_descriptor.rs`) whose entry slot is
loaded before invoking native code. Descriptors record the callable kind
(closure, first-class callable, callback adapter, object invoke, plain
function, builtin, extern, static method, instance method) plus
signature/default/by-ref/variadic metadata and capture/receiver environment,
without changing the one-word callable ABI. The kind sits in the low 8 bits of
the descriptor's first word, so runtime readers mask it with
`CALLABLE_DESC_KIND_MASK`. The bits above it carry origin flags for an implicit
callable that PHP still sees as another value: `CALLABLE_DESC_ORIGIN_STRING`
(bit 8, `'strlen'`, `'Cls::m'`) and `CALLABLE_DESC_ORIGIN_ARRAY` (bit 9,
`[$obj, 'm']`, `['Cls', 'm']`). `gettype()`, `get_class()` and `::class` branch
on them (`emit_branch_on_descriptor_origin`). `CallableValueNew` and
`CallableArrayNew` set the flag on their private runtime copy
(`emit_mark_runtime_descriptor_origin`). A string or array converted to a
callable at runtime selects a static descriptor variant that carries the flag
(`static_descriptor_with_origin`), or gets a flagged runtime copy when no static
variant exists. Code that rebuilds or overwrites a kind word must keep these
flags, and an invokable object's copy of a shared `[$obj, '__invoke']` template
stores the plain object-invoke kind. The optional invoker slot points at
a generated uniform adapter (`src/codegen/runtime_callable_invoker.rs`) with
the ABI `(descriptor, argument array) -> Mixed`. The invoker saves and restores
the caller's callee-saved registers it scratches — `x19`-`x26` on AArch64 and
`r12`, `rbx`, `r13`-`r15` on x86_64 — in a dedicated frame save area.

Converting a boxed callable into a descriptor (`Closure::fromCallable()`, a
declared `callable` that is invoked or stored, callback-taking builtins) has to
consider every candidate in the program: function and builtin names, static
methods, and every class's instance methods for callable arrays and invokable
objects. Those sites call a shared selector
(`src/codegen/lower_inst/callables/shared_selector.rs`) instead of expanding
that inventory inline. One `_eir_callable_selector_N` is emitted per conversion
policy (operation name, error surfaces, host arity, retain and fresh-Closure
behaviour, effective and declared name sets) after the module's bodies, so the
inventory is paid once per policy rather than once per site. A conversion inside
a class keeps only its scope-only candidates (private and protected methods,
private shadows) inline, tried before the shared public selector. A function
that owns an eval context keeps the inline expansion, because the selector
cannot reach that frame slot.

Inside a selector the candidates are data, not code
(`src/codegen/lower_inst/callables/selector_tables.rs`): function and builtin
names, callable-array instance methods and invokable classes are `.data` rows
that one loop per shape scans in first-match order, and a matched receiver row
binds through one shared sequence. Adding a class or a function therefore grows
a selector by a row, not by a compare-and-bind block.

Two conversions need less than a full selector. A `Closure::fromCallable()` of
a value declared `callable` resolves runtime names exactly like invoking that
value (`Immediate::DeclaredCallableFactory`): user functions, static methods and
literal builtin names, with the same named `Error` for a builtin chosen only at
run time. A `Closure|null` value (`?Closure`) can only hold a descriptor, so its
invocation calls the descriptor directly and links no selector at all, unless
the program has eval support, whose closures are objects.

Callable-array dispatch selects its target before normalizing arguments and
invoking the descriptor. Instance targets converge on one owning invocation
path, while static targets converge on one borrowed invocation path. This keeps
the original candidate order, selector storage, eval fallback and cleanup policy
without copying argument conversion and invocation for every candidate. The
string-only callable-array form uses the same borrowed join. The argument
container remains owned by its original EIR lifetime guards.

The EIR module fixed point can specialize an already-direct numeric closure
call when every actual argument, including captures, is exactly `int` or
`float`. `src/ir_passes/numeric_closure_calls.rs` recognizes bounded
straight-line numeric bodies and emits private scalar-argument variants with
the original owned Mixed return ABI. This avoids argument boxing and the
callee's private Mixed shadow. It does not establish closure identity or admit
new call sites: lowering's existing per-site proofs remain authoritative.
Bool, null, references, variadics, attributes, unknown calls and nonnumeric
storage reject specialization. The original Mixed closure and descriptor stay
available, and every specialized signature uses the shared target-aware ABI.
Each expression node is emitted once, and every independent owned intermediate
is released after the final result is ready. A private variant retains its PHP
source name, lexical scope and instruction spans. Monitoring entries share the
source identity: instrumentation ids and counter slots aggregate the original
and specialized entries, and probe/source/backtrace metadata keeps the original
PHP name with the physical native symbol. The initial scalar family excludes the
generated Array argument collector used for func-args/backtrace support.

### The reserved nested-call register

Method dispatch (direct, virtual, interface and nullsafe), closure and callable
descriptor invocation, dynamic construction, `__set` dispatch, the boxed-Mixed
`__toString` ladder and builtin callback dispatch hold a receiver or descriptor
in one reserved register across their argument-lowering calls: `x19` on AArch64,
`r12` on x86_64 (`abi::nested_call_reg`). It is callee-saved and outside the
register allocator's pools, so `frame::layout_for_function` gives a frame a save
slot for it, and the prologue and every epilogue save and restore it with the
allocator's own callee-saved registers.

The slot is the default. A frame skips it only when every local is a one-word
scalar and every instruction is one of the register-neutral opcodes in
`frame::op_is_nested_call_reg_neutral` (scalar constants, integer and float
arithmetic, comparisons, int-to-float promotion, moves, `Nop` and
`ConcatReset`), whose lowerings stay inline and make no call that returns to the
frame. Calls into runtime helpers do not qualify: some x86_64 helpers use `r12`
as scratch. Deciding it the other way round, by
listing the users, missed a direct method call on a typed receiver: a destructor
calling `$this->close()` while an exception unwound returned into
`__rt_exception_cleanup_frames` and the frame cleanup callback with the register
they keep their own state in overwritten, and the process died with SIGSEGV. The
generator entry wrapper and native hosts keep state in the same register across
calls into PHP code.

### Web handler host boundary

The C-callable `_elephc_web_handler` preserves the complete host callee-saved
register set, including registers used as scratch by native runtime helpers:
`rbx` and `r12`-`r15` on x86_64, and `x19`-`x28` plus the low 64 bits of
`v8`-`v15` on AArch64. Its frame reserves these slots independently of register
allocation. Saves precede `__rt_web_reset`, since request reset can also call
runtime helpers; restores follow request cleanup and precede the return to Rust.
This keeps Rust-owned state intact after JSON output in worker, pool, and
per-request isolation.

### Library export host boundary

A C host calls `--emit cdylib` and `--emit staticlib` exports and expects SysV
x86_64's callee-saved registers back intact. The export wrappers reach runtime
helpers that use `r12`-`r15` as scratch without saving them, such as
`__rt_fread` through a stream filter. On SysV x86_64, every C entry that reaches
compiled or runtime code therefore starts with the same callee-saved shim as the
eval bridge and the `--web` entry (`Emitter::label_global_c_entry`). That covers
every `#[Export]` wrapper, scalar or owned-string, `elephc_init`,
`elephc_shutdown` and `elephc_free`, and phpext's
`elephc_php_native_object_retain`. The runtime entries that Rust bridges call
through `extern "C"` carry it as well: the mbstring live-variable callbacks
(`elephc_mbstring_variable_*_v1`) and the filter bridge's `__rt_filter_preg_match`.

The shim pushes `rbx` and `r12`-`r15`. It copies the host's stack-passed
argument words and calls the wrapper body. The body's label is assembler-local
(`.L` on ELF, `L` on Mach-O), so no export name can collide with it. Export C
names under the reserved runtime and bridge prefixes (`__elephc_`, `__rt_`,
`elephc_php_`, `elephc_mbstring_`, `elephc_probe_`) are rejected at compile time.
The `__elephc_eval_*` family stays with `label_global`, which shims its Rust-called
entries once and leaves the self-saving callable invokers alone. The pushes come before the body's
`_setjmp`. Every exit of the body is a `ret` into the shim, which pops the
registers: success, PHP exception, allocation and runtime failure, invalid
arguments, and the paths after a `_longjmp` landing. Under `--with-apm` the
trampoline calls only the Rust probes and the renamed wrapper, which keeps the
shim. The shim adds five pushes and five pops per call on x86_64. Phpext thunks
keep their own frame-slot saves.

AArch64 entries need no shim. The wrappers do not touch `x19`-`x28` or
`d8`-`d15`. Compiled frames save the callee-saved registers they use, and
`_longjmp` restores the values captured by `_setjmp`. Issue #378 tracks the
separate audit of runtime helpers that use callee-saved registers as scratch.
This boundary does not depend on that audit.

### Inline wrappers and branch reach

Some lowerings emit a wrapper or invoker in the middle of the enclosing
function and jump over it: the `array_map()` and `preg_replace_callback()`
descriptor callback wrappers, the direct-callback argument adapter, and the
runtime-callable invokers. Their `label_global()` opens the wrapper's own
`.text.<symbol>` section on ELF, so the lowering captures
`Emitter::current_text_section()` before the wrapper and calls
`reopen_text_section()` after it. Without that, the rest of the enclosing
function continues inside the wrapper's section, and a conditional branch from
the function into that tail becomes a cross-section relocation whose distance
depends on the linker's section layout.

On AArch64, `b.cond` and `cbz`/`cbnz` encode only a ±1 MiB displacement
(`tbz`/`tbnz` only ±32 KiB). An edge that jumps over code whose size grows with
the program, such as the runtime-name case tables of callable dispatch, uses
`abi::emit_branch_if_equal_wide()`: an inverted `b.ne 1f` over an unconditional
`b`, which reaches ±128 MiB. x86_64 `jcc` relaxes to a rel32 displacement and
needs no widening. `tests/codegen/callables/branch_reach.rs` pins both rules on
the runtime-selected callable paths.

### Static and global storage

Function `static` locals are `.comm` symbols (`_static_<fn>_<name>`, 16 bytes)
paired with a one-time init-marker symbol (`<symbol>_init`); the `--web` reset
generator walks these records to release and re-arm persistent statics between
requests. Static properties live behind per-class user-data symbols
(`crate::names::static_property_symbol`), reserving 24 bytes for the value,
initialization marker and optional reference-layout word. Late-bound `static::` receivers are
resolved through native class-id branches. `global` variables load and store
through `_eir_global_<mangled_fqn>` symbols emitted for the EIR `LoadGlobal` /
`StoreGlobal` instructions.

### Call-stack overflow guard

`src/codegen/stack_guard.rs` emits a stack-depth check into every compiled
function, method, closure, and generator body prologue, immediately after the
frame has been reserved (so the compare already accounts for that frame) and
before the incoming parameters are spilled. It is an unsigned comparison of the
stack pointer against the runtime `_stack_limit` word, branching to
`__rt_stack_overflow` when the pointer is below it:

- **AArch64** (macOS and Linux): `adrp` / `ldr` / `cmp sp, x9` / `b.hs <local>` /
  `b __rt_stack_overflow` — five instructions, clobbering only `x9`. The
  conditional branch stays local because `b.cond` only encodes a ±1 MiB
  displacement, which large programs exceed; the unconditional `b` reaches
  ±128 MiB and gets linker veneers beyond that.
- **x86_64**: `cmp rsp, QWORD PTR [rip + _stack_limit]` / `jb __rt_stack_overflow`
  — two instructions, clobbering nothing.

The check never writes memory, so it is safe to run when the remaining stack is a
single page. A zero `_stack_limit` makes it always pass, which is the state
before `__rt_stack_limit_init` runs and whenever the stack bounds could not be
determined — the guard is inert rather than wrong. `main` is not guarded: it is
the root of every process-entry call chain and runs before the floor exists.
Cdylibs publish the floor from `elephc_init()` because they have no process
entry point. See [The runtime](the-runtime.md) for the floor measurement and
the fiber handoff.

### Sentinels and null representation

`src/codegen_support/sentinels.rs` is the canonical home for the in-band
sentinel constants and tagged-scalar helpers. Under the default
`NullRepr::Tagged` mode, null-capable scalar slots use the inline two-word
`{payload, tag}` `TaggedScalar` representation, making the full i64 range
representable; the legacy `--null-repr=sentinel` opt-out stores the in-band
`NULL_SENTINEL` (`PHP_INT_MAX - 1`), which collides with that real integer.
Uninitialized typed properties use a separate sentinel (`PHP_INT_MAX - 2`)
stored in the property's metadata word, never the value word, so it cannot
collide with property values. On x86_64, heap headers carry the `ELPH` magic
in the high 32 bits of the kind word: every stamp goes through the shared
`x86_64_heap_kind_word` helper and every check compares against
`X86_64_HEAP_MAGIC_HI32` — local copies of either constant are forbidden.

### Nullable optional string lengths

`substr()`, `substr_replace()`, and `substr_count()` share one PHP contract for
their optional `$length`: omission and `null` mean “through the end”, while `0`
means an empty window (or pure insertion for `substr_replace()`) and a negative
integer keeps its PHP end-relative meaning. The backend must therefore inspect
null before applying the ordinary weak integer conversion, because PHP's
general `(int) null` result of `0` is not the argument contract for these
builtins.

Named-argument planning can materialize an omitted nullable default as a null
EIR operand, so operand count alone is not authoritative. String builtin
lowering classifies the operand as absent/static null, concrete, inline
`TaggedScalar`, or boxed `Mixed`/union. Runtime-null tagged and boxed values are
mapped to the through-end path; concrete zero and negative payloads continue
through numeric length normalization unchanged.

The three builtins use different final encodings:

- `substr()` is lowered inline and maps runtime null to a saturating positive
  length before clamping it to the remaining string.
- `substr_replace()` passes `i64::MAX` to `__rt_substr_replace` for omitted or
  null length. `-1` is never an omission sentinel because it is a real PHP
  negative length.
- `substr_count()` cannot use the saturating value because its explicit-length
  bounds check would raise `ValueError`. It preserves null status separately
  and selects `subject_length - resolved_offset` before validating concrete
  lengths.

For boxed values, the weak-integer helper keeps the original `Mixed` cell
pointer in an aligned temporary stack slot across `__rt_mixed_unbox` and
`__rt_mixed_cast_int`, preserving existing float-coercion diagnostics. The
normalized payload and null/int tag use `x0`/`x1` on AArch64 and `rax`/`rdx` on
x86_64. `substr_count()` copies the tag to `x7` or `r11` only after conversion
calls have finished, then restores the subject, needle, and offset ABI
registers before window validation.

## Property Writes Through a Runtime-Typed Receiver

A property write resolves its slot at compile time from the receiver's class. When the receiver is
statically `mixed` or an object union there is no class to resolve, so the class is read at runtime
and the slot chosen from it.

Both spellings of the write dispatch the same way, on the payload's **class id** — the object
header's first word:

| write | lowering | chain |
|---|---|---|
| `$o->name = $v` | `lower_mixed_static_prop_set` | one compare per class in the build that declares `name` and can hold this value |
| `$o->{$expr} = $v` | `lower_runtime_mixed_prop_set` | the same compare, then a name comparison per candidate |

A match stores straight into that class's declared slot. A class that keeps the name in its own
per-instance hash gets a hash arm, and a `readonly` class or an enum gets an arm that raises PHP's
`Cannot create dynamic property C::$p`, since neither may hold a dynamic property. A **stdClass**
payload falls through to `__rt_mixed_property_set`, which writes a dynamic property.

Receivers that are not property-bearing objects never reach the dispatch. EIR lowering
(`property_write_receiver.rs`) tests the boxed receiver after the right-hand side runs and raises
PHP's Error: `Attempt to assign property "p" on int` (or `on true`, `on array`, and so on, with
`modify` for an intermediate hop) for a non-object, and `Cannot create dynamic property
Closure::$p` for a Closure, which elephc keeps in callable storage rather than as an object with a
property table. `__rt_mixed_property_set` owns one reference to the value cell it is handed and
releases it when it stores nothing, which now happens only for a builtin whose compiler-owned
layout reserves no property hash (`ArrayObject`, for example).

Until issue #1094 only the runtime-name spelling dispatched. The static-name spelling went straight
to `__rt_mixed_property_set`, whose class-id check only admits stdClass, so `$o->n = 9` through a
`mixed` receiver was discarded in silence for every other class while `$o->{$p} = 9` on the same
object wrote. The receiver does not have to be spelled `mixed` to reach it: a local the checker
widened across a loop back-edge (`$o = null; for (...) { $o = new T(); $o->n = 9; }`) is boxed too.

### Ownership: the release belongs to lowering

`emit_property_store` **retains** what it stores, on both of these paths — the class-id dispatch
and `materialize_dynamic_property_mixed_value`'s fresh Mixed cell — so `PropSet` never consumes its
source. A declared-receiver write is therefore followed by an explicit EIR release
(`release_property_assignment_source_after_retaining_store`), gated on the source being an owning
temporary.

A runtime-typed receiver never got one: `object_property_type` answers only for a statically known
class, so the gate returned `None` and an owning temporary assigned through a `mixed` receiver
leaked once per write — three blocks for an array literal and its two boxed elements.
`release_runtime_typed_property_assignment_source` closes that, with the same ownership gate.

The property's declared type is the one fact lowering does not have, because the payload's class is
not known until runtime. It matters only for the transfer `property_store_keeps_independent_ref`
excludes — a `Mixed` value into a `Mixed` slot, where the backend hands the source's own cell to the
property instead of retaining — so a `Mixed`-typed source is left alone.

Doing this in the backend instead does not work, and the reason is worth keeping: whether the SSA
source owns a reference is not a property of its type. A backend release gated on types alone
destroyed the property's own reference for a *borrowed* source, which reads back as a pointer and
trips `heap debug detected bad refcount`.

### Reflection constant values

Enum case property defaults use the bounded `resolve_enum_case_default` lookup in
`src/codegen/const_default_values.rs`. It follows class, interface and trait constant
aliases in each constant's declaration scope and returns the canonical enum/case names.
Instance and static initialization retain the lazy singleton; nullable, union and
mixed slots box that borrowed object. Reflection uses the same lookup, and eval
registers an owned constant-fetch expression so reading a default preserves singleton
identity without constructing another enum object. Constant array projections and
branch selectors retain evaluated enum reads in `ConstDefaultValue::Evaluated`, even
when the selected value is scalar. Property metadata emits these reads in first-access
order and reloads the selected case last; enum reads inside array keys and offsets
(`self::ALL[E::A ? 1 : 0]`) join the same ordered list. A scalar selected by an enum
condition (`public int $n = E::A ? 1 : 2`) keeps its reads too, as
`ReflectionParameterDefaultValue::Evaluated` and before a static slot's store.
Static defaults are stored outside EIR, so `runtime_referenced_class_names` keeps
every enum they read in the class-name tables. EIR merge temps type an enum case as
its singleton object and a class constant as its declaration-scoped initializer, so
`$flag ? E::A : E::B` lowers to an object merge rather than a string one. Eval represents multiple reads as an owned
array expression followed by a final-element read. Compact callable-default codecs
decline such trees rather than silently erase their observable materialization.

Static Reflection metadata folds constant expressions at compile time in
`reflection_constant_value` (`src/codegen/lower_inst/objects/reflection/names_constants.rs`),
which is distinct from the pure `resolve_const_default` resolver in
`src/codegen/const_default_values.rs`: the reflection folder returns the recursive
`ReflectionConstantValue` metadata enum, while the pure resolver returns the
target-neutral `ConstDefaultValue` consumed by eval-bridge default registration
and descriptor invokers. The two are not interchangeable: the reflection folder
handles the forms below itself and hands every other expression (constant array
offsets such as `self::ALL[0]`, ternary and short-ternary selectors, `??`, `!`,
`~`, logical and bitwise operators) to the pure resolver, converting the result
through `src/codegen/lower_inst/objects/reflection/constant_resolved.rs`. Enum
reads that a selector or projection discards stay ordered in
`ReflectionConstantValue::Evaluated` and are materialized before the value.

Supported forms: scalar literals, `self::`/`parent::`/`ClassName::` scoped
access with ancestry, global `const` references, `::class`, negation, the
binary arithmetic and concatenation operators, `null`, unit/backed enum cases,
indexed and associative array literals, and mixed array literals. A mixed
literal (`ArrayLiteralMixed`) folds each entry in PHP evaluation order: bare
elements take the next free integer slot, explicit keys are kept, and a
spread's integer keys are renumbered into a contiguous block starting after the
destination's highest integer key (`0` when it has none) while its string keys
are kept in place. The implicit key after a negative integer key starts at `0`
for PHP 8.0–8.2 and advances from that key for PHP 8.3+, following the selected
compile profile. The parser preserves those bare entries, and AST folding normalizes
spread-free mixed literals through `src/types/array_literals.rs` before their consumers.
Unpacked pure arrays share the resolver in `src/codegen/const_default_values/arrays.rs`
for native inventories, eval registration and callable defaults. Array keys
normalize with PHP's rules (integer strings, `false`, truncated floats, `null`
to `""`). Float keys use PHP's modulo integer conversion, including non-finite and
out-of-range values. Unsupported class-constant metadata reports the unsupported form;
parameter defaults retain the existing lazy-helper and unavailable-value fallbacks.

Literal string keys and values decode to PHP bytes at the storage or wire boundary;
metadata names keep their ordinary UTF-8 encoding. Native array-default records retain
binary string payloads and keys without requiring valid UTF-8, while class and parameter
names still use the checked UTF-8 codec. AOT AST literals retain lexer markers until
this boundary; Magician `EvalConst::String` and `EvalConst::Bytes` already hold decoded
PHP data and must not be encoded again. Synthesized `::class` literals protect genuine
private-use Unicode characters from the byte-escape marker representation.

The folded values emit through `emit_reflection_constant_value_as_mixed`
(`default_emit.rs`), which materializes a fresh boxed `Mixed` array (recursive,
mixed payload slots) for array forms. Consumers: `ReflectionParameter`
defaults, `ReflectionClass::getConstant()` / `getConstants()`,
`ReflectionClassConstant::getValue()`, and enum backing values.

## Backend Contract

Under `--web`, request superglobals use native string-keyed hashes in every
scope. Plain assignments from `mixed` values or unrestricted PHP `array`
returns must coerce their boxed container into that hash layout before
`StoreGlobal`. Otherwise a later `LoadGlobal` passes the boxed cell to a hash
reader. Assignment coercion retains the replacement independently of previous
array aliases. A boxed PHP array is first unboxed through an indexed view, then
`ArrayToHash` inspects its runtime heap kind and either passes a hash through or
rebuilds an indexed array. Ordinary CLI global storage remains boxed.

- PHP-visible behavior belongs in `src/ir_lower/` and `src/codegen/`.
- Shared runtime, ABI, platform, and metadata helpers belong in
  `src/codegen_support/`.

Compiler-generated surplus-argument collectors can pass unchanged through a
contravariant method adapter when both signatures have the same trailing
`array<mixed>` collector, reference shape and optional-count protocol. The
adapter boxes only the fixed prefix and keeps the original tail alive through
the call. It does not append an empty collector or infer an unknown source
variadic count. User-declared variadics and hidden actual-count slots retain
their existing checks.
