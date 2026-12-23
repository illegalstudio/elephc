---
title: "The Optimizer"
description: "How elephc folds constants, prunes control flow, and eliminates dead code before code generation."
sidebar:
  order: 6
---

**Source:** `src/optimize/`

elephc optimizes at two levels. The AST layer performs PHP-aware rewrites and
declaration pruning before lowering; the EIR backend then runs value-, block-,
and dominance-aware passes over the lowered module. This page focuses on the
AST layer.

EIR then runs its own passes. After that module reaches its ordinary optimization
fixed point, an ownership finalizer may transfer a fresh checked-integer box
through an assignment copy. The finalizer, and why it stays outside the inliner
and the checked-integer sink, is documented in
[Fresh Mixed Assignment Transfer](the-ir.md#fresh-mixed-assignment-transfer).
`--ir-opt=off` retains the original copy path.

Today the AST optimizer is split into six passes:

1. `fold_constants_for_target(program, target)` runs before type checking
2. `propagate_constants(program, mixed_storage_locals, buffer_read_sites)` runs after successful type checking
3. `prune_constant_control_flow(program, binding_decision_spans)` runs after propagation and warning collection
4. `normalize_control_flow(program, binding_decision_spans)` runs after pruning and rewrites structurally equivalent control-flow shells into simpler AST shapes
5. `eliminate_dead_code(program, binding_decision_spans, branch_boxed_store_sites)` runs after normalization and removes leftover unreachable or non-observable statements from the already-normalized AST
6. `prune_unreachable_declarations(program, check_result, options)` runs after DCE and removes unreachable functions, classes, and methods while reconciling checker metadata

Passes 2 to 5 run together through `optimize_checked_program(program, &check_result, observe)`.
It builds one `PostTypecheckOptimizer` with the checker's functions, classes, interfaces and
scalar-guard argument sites from the program entering pass 2, then runs the four phases with the
checker facts listed below. The compiler pipeline and the test drivers past the checker (the
codegen harnesses and the EIR lowering tests) all call it, so a checker fact a phase needs is
wired in one place. The free functions of the same names remain for tests that drive a single
phase by hand.

The extra arguments from the third pass on are the checker's local-binding decisions
(`CheckResult::local_binding_decision_spans()`). Those decisions are keyed BY SPAN and a cloned AST
node keeps the original's span, so **no pass may duplicate a node carrying one**: it would hand a
single checker decision to two syntactic sites. Two passes clone today, and both consult the set and
veto themselves — DCE's tail-sinking, and the single-case `switch` rewrite reached from the prune and
normalize phases (which otherwise materializes a `switch` default body into both branches of a
synthesized `if`). Tail-sinking has one more veto, on the branch statement instead of the tail:
a branch that contains a store from `CheckResult::branch_boxed_store_sites` (the third argument
of `eliminate_dead_code`) receives no tail. Such a store boxes a local on its
own path only, the tail was checked against the joined `mixed` type, and a copy sunk into the path
that skips the store would be lowered against the concrete value that path still holds.
Tail-sinking has a further veto on the tail itself, from `CheckResult::nullable_property_read_sites`
(the fourth argument of `eliminate_dead_code`): a tail containing a property read whose receiver
the checker recorded as a nullable object union (`C|null`) is not sunk into the branch arms. The
read was checked against the joined nullable type, but the arm that set the local to `null` holds a
`Void` receiver, which property lowering cannot read (`prop_get for receiver PHP type Void`,
#2699); left after the branch, the read observes the joined `C|null` and follows PHP's
warn-and-yield-null behavior. The checker records these spans in `Checker::nullable_property_read_sites`
(`src/types/checker/inference/objects/access.rs`) whenever a property read's receiver type is `Void`
or a union containing `Void`, and `merge_local_assignment_type` widens a null store into an
object-typed local to `C|null` so the post-branch join still sees the null (the mirror shape
`$c = new C(); if ($b) { $c = null; }`, where `merged_assignment_type` would otherwise absorb the
`Void`). Drivers must pass `check.nullable_property_read_sites.clone()` as the fourth argument,
exactly like `branch_boxed_store_sites`: omitting it re-admits the sink and aborts the backend.
`propagate_constants` takes the mixed-storage local NAMES for a related reason:
it must not substitute a literal for a read of a local the checker boxed as `mixed`.
It also consumes `CheckResult::buffer_read_sites`: indexed reads proven to use
native buffer storage at every checker observation of that source span. Those
reads cannot invoke PHP warning handlers, so propagation preserves unrelated
global facts across them. Bounds failures remain observable, and evaluating the
receiver or index can still invalidate facts. Ambiguous spans retain no proof.

That split matters. Some rewrites are always safe on syntax alone, while others should only happen after diagnostics have already seen the checked program.

The pre-check fold also unrolls a literal `foreach` whose body is a simple,
control-transfer-free sequence that constructs a Reflection object from the loop
variable, and propagates a literal array local across unrelated setup statements
until a statement can actually write it. Each unrolled iteration receives a
distinct source column so the checker's span-keyed binding decisions stay unique.
`get_extension_funcs("intl")` and a two-literal `range()` fold to literal arrays so
those loops become unrollable; `C::$property = &$local` is parsed into the
equivalent value store plus local reference binding.

The pre-check target fold resolves `function_exists()` guards using known string
assignments, constants, and concatenations. Its narrow string-fact environment
substitutes only availability arguments, leaving ordinary variable reads intact
for the checker. It shares the propagation write-invalidation and reference
tracking helpers, isolates callable scopes, and discards uncertain facts at
control-flow boundaries. Target-dependent branches can then be pruned before
the checker rejects unavailable builtins.

When pruning removes a namespaced function polyfill, the second target fold
rechecks unqualified calls and first-class callable targets against the surviving
declarations. The name resolver records their permitted global fallback before
canonicalizing names, so an available builtin can be selected without stripping
namespaces from explicit references. Retained declarations still take precedence;
qualified calls and `use function` imports never acquire this fallback. Rebound
calls use the resolver's ordinary builtin alias rewrites.

Alongside those six passes, the optimizer also builds lightweight local **effect summaries**. These summaries answer two questions conservatively:

- does this expression have observable side effects?
- can this expression throw?

That effect information is what lets later pruning and dead-code elimination stay more precise around `try` / `catch`, callable aliases, and non-trivial control-flow merges.

## Why optimize at the AST level

AST optimization remains the cheapest high-value place for PHP-semantic
rewrites. The checked, pruned tree is then lowered to EIR, where backend passes
handle transformations that require value identity, basic blocks, or dominance.

This gives us a few immediate wins:

- less work for codegen
- smaller and clearer generated assembly
- fewer runtime helper calls for expressions whose result is already known
- a conservative place to prune dead branches without committing to backend-specific machinery

Examples:

```php
<?php
echo 2 ** 3;
echo "hello " . "world";
echo (int)"42";
```

By the time codegen sees this, it can already emit constants instead of calling runtime helpers such as `pow`, `__rt_concat`, or numeric string conversion paths.

## Pass 1: Constant folding

`fold_constants()` walks the AST recursively and rewrites expressions whose result is statically decidable from their children alone.

Current folding coverage includes:

- scalar arithmetic: `+`, `-`, `*`, `/`, `%`, `**`, keeping PHP's result *types* and overflow rules — `6 / 3` stays `int(2)` while `7 / 2` becomes `float(3.5)`, `2 ** 3` stays `int(8)`, and results that leave the `i64` range (`PHP_INT_MAX + 1`, `-PHP_INT_MIN`, `PHP_INT_MIN / -1`) promote to float. Operations PHP turns into a runtime error (`% 0`, `/ 0`, a negative shift count) are left unfolded so the error still happens.
- bitwise and shift ops on integers, including PHP's out-of-width shift results (`1 << 64` is `0`, `-1 >> 64` is `-1`)
- unary `-`, `!`, and `~`
- string-literal concatenation with `.`
- comparisons (`==`, `!=`, `===`, `!==`, `<`, `>`, `<=`, `>=`) through a reimplementation of PHP 8's `zend_compare()` in `src/optimize/fold/compare.rs`. Integers are compared as integers rather than through `f64`, numeric strings are classified with PHP's `is_numeric_string()` grammar, and a number against a non-numeric string follows PHP 8's stringify-and-compare rule. A float against a non-numeric string is left unfolded because the answer depends on float-to-string formatting.
- logical `&&` / `||` when both sides are scalar constants
- spaceship `<=>`
- `??`, ternary, and `match` when the selected result is already known
- scalar indexed and associative array-literal reads such as `[2, 9][0]` and `["a" => 2]["a"]` when every literal entry is scalar. Keys are normalized with PHP's array-key rules first (`false` and `0` are the same slot, `"1"` is the integer `1`, `null` is `""`), and duplicate normalized keys are last-wins. A float key PHP would report as a lossy implicit conversion is left unfolded so the deprecation still fires.
- scalar casts such as `(int)"42"` or `(bool)"0"`. String-to-number casts use PHP's leading-numeric-prefix grammar, so `(int)"12abc"` is `12` and `(float)"INF"` is `0` — PHP's numeric strings have no `INF`, `NAN`, hexadecimal, or `_` separator forms.
- recursive folding inside:
  - function and method bodies
  - closures and arrow functions
  - default parameter values
  - property defaults
  - constant declarations

### Example

```php
<?php
$x = (2 < 3) ? (2 ** 3) : (3 ** 4);
echo $x . "\n";
```

After folding, the AST is effectively:

```php
<?php
$x = 8;
echo $x . "\n";
```

## Pass 2: Local constant propagation

`propagate_constants()` runs after type checking, when the checker has already validated the original program structure.

This pass is still intentionally local and conservative. Today it focuses on:

- straight-line scalar local assignments such as:
  - `$x = 2;`
  - `$y = 3;`
  - `echo $x ** $y;`
- simple `if` merges where every fallthrough branch agrees on the same scalar value
- conservative `switch` merges when all possible exit paths agree on the same scalar value
- known-subject `switch` merges that only simulate the selected entry and its fallthrough suffix
- `switch` bodies and labels propagated from the facts they can actually see: each label after
  the writes of the labels before it, and each body with the writes of every label and of every
  body that can fall into it invalidated. The exit simulation runs `default` at its source
  position among the cases, so falling off a case reaches the default only when the default is
  written after that case. A `continue` in a body leaves the switch like `break`, and a body that
  may leave the switch from inside an `if` or `try` makes the exit assume every body's writes.
  The terminal-effect analysis (`termination::switch_terminal_effect`) walks the bodies in the
  same order, and the single-case `if` rewrite keeps a switch whose `break` is nested.
- conservative `try` / `catch` merges when every reachable fallthrough handler path agrees on the same scalar value
- non-throwing `try` bodies that keep unreachable `catch` writes out of the post-`try` constant environment
- recognizing uniform scalar assignment outcomes from local merge expressions such as `?:` and `match`
- recognizing scalar locals introduced by destructuring fixed scalar array literals with `list(...)` / `[...] = [...]`
- preserving untouched scalar locals across simple loops when a conservative local write analysis can prove the loop only mutates other variables, including simple nested `switch`, `try/catch/finally`, `foreach`, other simple nested loop statements, local array writes like `$items[] = $i` / `$items[0] = $i`, local property writes like `$box->last = $i` / `$box->items[] = $i`, and targeted invalidations like `unset($tmp)`, while also retaining stable scalar values introduced by `for` init clauses
- local loop path summaries for known `while(false)`, `do...while(false)`, `while(true)` / `for(;;)` break exits, and branch-local loop exits that agree on scalar values
- array-literal facts for heap-backed locals: a local assigned an all-scalar indexed/associative array literal (up to 64 entries) carries the literal as a fact, `$a[<const>]` reads fold through the same helper as inline literal access, `list(...) = $a` unpacks element facts, and `$b = $a` copies the fact because PHP array assignment is a COW value-semantics snapshot
- targeted invalidation grounded in the memory model: a statement or expression removes only the locals it can actually write. Known local writes and `unset($var)` stay exact; `unset($a[0])` kills only `$a`; warning-capable array reads invalidate top-level global facts because a handler can modify them, while proven present literal reads and checker-proven buffer reads preserve unrelated facts; a call kills its by-ref argument roots (user function/method signatures come from a program pre-scan, builtin signatures from the registry) plus, at top level only, everything when the callee can write `global` storage (tracked transitively by the callable-effects fixed point). Callback-invoking builtins (`call_user_func`, `usort`, `array_walk`, ...) treat their arguments like an unknown callee's
- a reference-volatility ledger backing those targeted rules: every reference-exposure point (`$t = &$s` and its lvalue roots, by-ref `foreach` array roots, by-ref closure captures, `global`/`static` declarations, by-ref arguments to user callees, `ptr($x)` address-taking, request superglobals) marks the name so it never carries a fact again
- never substituting a constant into a by-ref argument position, which must stay an lvalue
- re-running constant folding on expressions after substitutions are made
- propagating into nested bodies conservatively without trying to solve full data-flow across loops or general path-sensitive CFGs

### Example

```php
<?php
if ($argc > 0) {
    $base = 2;
} else {
    $base = 2;
}

echo $base ** 3;
```

After propagation, the later `echo` effectively becomes:

```php
<?php
echo 8.0;
```

That means later passes never need to emit the runtime `pow` path.

## Pass 3: Post-check control-flow pruning

`prune_constant_control_flow()` runs only after type checking succeeds. This pass is allowed to remove dead branches and dead statements because diagnostics have already seen the checked structure.

Current pruning coverage includes:

- `if` / `elseif` / `else` chains with constant conditions
- `while (false)`
- `do { ... } while (false)` reduced to a single execution of the body
- `for (...; false; ...)`, preserving the `init` clause but removing dead loop/update work
- `match` expressions whose subject and patterns are statically decidable
- shadowed `match` arms and duplicate arm patterns removed when earlier arms already own the same exact pattern entries
- `switch` pruning when early case prefixes are provably impossible
- unreachable statements after:
  - `return`
  - `throw`
  - `break`
  - `continue`
- dead code after exhaustive `if` / `else`
- dead code after conservative exhaustive `switch ... default`
- pure expression statements whose result is unused
- pure dead subexpressions inside:
  - ternaries
  - `??`
  - short-circuit `&&` / `||`

### Generator identity survives body optimization

PHP classifies generators syntactically, including unreachable `yield` and `yield from`
expressions. Folding, propagation, pruning, and dead-code elimination rewrite callable bodies
through `optimize::generator_bodies::rewrite_preserving_yield`. If a rewrite removes the final
yield, the helper keeps the rewritten body and appends `if (false) { yield; }`. The marker
preserves classification before type checking without restoring dead branches or undoing other
optimizations. This applies to functions, methods, enum methods, traits, and closures.

The checker records `FunctionSig::is_generator` for named callables and
`CheckResult::closure_generator_spans` for closure literals. EIR lowering consumes these source
classifications even when an optimized body no longer contains a yield. A remaining yield may
also establish generator identity when source metadata is unavailable. Declaring a `Generator`
return type alone never makes a callable a generator: a factory can return another generator.

For example, both declarations below remain generators that immediately finish when resumed:

```php
function g() { if (false) { yield 1; } return; }
function h() { return 7; yield; }
```

Constant `match` and `?:` expressions can discard unreachable yield expressions while keeping
this minimal marker. A generator's observable body effects still run only when it is resumed,
and `getReturn()` reports its terminal return value.

## Pass 4: Control-flow normalization

`normalize_control_flow()` runs after the pruning pass. At this point the AST already has constant-dead branches removed, so the job becomes "reshape the remaining control flow into simpler but equivalent forms" rather than "decide which branch is dead".

Current normalization coverage includes:

- empty `ifdef`, `if`, `switch`, and degenerate `try` shells
- single-path conditionals such as:
  - `if ($cond) {} else { ... }` → `if (!$cond) { ... }`
  - nested single-path `if` chains collapsed into one condition with `&&`
- `if` statements whose `then` and `else` bodies normalize to the same block collapsed into “evaluate the condition only if observable, then run the shared block once”
- `elseif` chains canonicalized into nested `else { if (...) { ... } }` form
- adjacent `if` chain heads with identical bodies merged into one `if ($a || $b) { ... }` shape
- adjacent `if` chain tails with identical fallback merged into one `if (!$a && $b) { ... } else { ... }` shape
- longer `if` chains repeatedly normalized until these shapes saturate
- adjacent `switch` cases with identical bodies merged into a single multi-pattern case
- pure fallthrough `switch` labels folded into the next non-empty case body
- single live `switch` cases rewritten to `if` when the loose comparison can be reconstructed safely
- adjacent `catch` clauses with the same body and variable merged into a single deduplicated, stably ordered multi-type catch
- constant `switch` execution materialized into the exact statement tail that would run, preserving fallthrough and `break`
- non-throwing `try` / `catch` simplification
- outer `finally` blocks folded into a single inner `try` when they wrap exactly one inner `try` that does not already have its own `finally`
- safe hoisting of non-throwing, fallthrough prefixes out of `try` blocks
- conservative flattening of `try` / `finally` when the `try` body cannot throw, falls through, and cannot leave early: a `return`, `break`, or `continue` nested in a branch of the body still runs `finally` under PHP, so such a body keeps its shell (the same rule gates DCE's flattening and its sinking of a tail into `finally`)

The second generation of the pass (control-flow normalization v2) adds shell canonicalizations that matter to the CFG-aware EIR passes (loop analysis, LICM, branch simplification), all of which move AST nodes rather than clone them so the span-keyed checker decisions stay singular:

- `if (!c) { A } else { B }` swapped into `if (c) { B } else { A }`, unless the `else` is a lone `if` (the canonical nested `elseif` chain, whose head/tail merges key on that shape)
- `for (init; test;)` without an update clause hoisted into `init; while (test)` (`for (;;)` becomes `while (true)`), because `continue` reaches the test directly in both forms
- `do { ... } while (true)` rewritten to `while (true) { ... }`
- leading `if (g) { break; } [else { E }]` guards folded into the loop test: `while (c) { if (g) break; rest }` becomes `while (c && !g) { rest }` (`while (true)` / `for (;;)` become plain `while (!g)`), with the guard's `else` body leading the remaining body; the fold repeats while the body still starts with such a guard, and `for` loops with an update clause receive the same test without changing shape
- an endless loop that ends in `if (g) { break; }` rotated into `do { body } while (!g)`, refused when the body carries a `continue` targeting that loop (it skips the guard today but would reach the rotated test); nested loops and `switch` bodies raise the `continue` level the check looks for
- trailing terminators that transfer exactly where falling off the block would are dropped: a `continue` ending a loop body, the `break` ending the body that runs last in a `switch` (the `default` body when it is written last, else the last case; a `default` written between cases keeps its `break`, since EIR lowering places it at its source position), and a bare `return;` ending a function or method body. The walk follows only the tail path — the last statement, then recursively the last statement of each `if` / `ifdef` / `try` branch — and never enters loops, `switch` bodies, or `finally` blocks; a shell whose branch was emptied is re-pruned so it collapses like fresh input. By-reference-returning functions and generators keep their `return;`, and a `break`-only last case is kept when a `default` follows it

### Example

```php
<?php
try {
    echo "a";
    throw new Exception("boom");
} catch (Exception $e) {
    echo "b";
}
```

The leading `echo "a";` is known not to throw, so the optimizer can hoist it out of the `try` and leave only the actually-throwing tail protected by the handler.

## Pass 5: Dead-code elimination

`eliminate_dead_code()` now runs after normalization. At this point the AST has already had constant-dead branches removed and redundant control-flow shells compacted, so the job becomes "drop the leftovers" rather than "reshape the program".

Current dead-code-elimination coverage includes:

- unreachable statements after:
  - `return`
  - `throw`
  - `break`
  - `continue`
- statements after exhaustive `try/catch` and `try/finally` exits
- unreachable `catch` paths when the post-DCE `try` body can no longer throw, or when its exact and constrained throwable domains cannot match that handler
- exact thrown-class routing for explicit `throw new Class`, statically proven arithmetic failures, and fixed-point summaries of direct user functions and exact-receiver methods; unresolved calls, late-bound instance dispatch, dynamic operands, and external constructors retain an unknown `Throwable` domain
- source-order handler subtraction for unknown throws, including the PHP `Throwable = Exception | Error` root partition, so a later handler is removed once earlier catches exhaust its remaining domain without assuming arbitrary interfaces or open class families are closed
- caught-variable domains preserved through nested `try` blocks and simple local aliases/reassignments, allowing `throw $e` to retain the incoming exact or constrained class while writes through unknown paths invalidate that fact conservatively
- shadowed `catch` clauses whose exception types are already fully covered by earlier handlers, including all later handlers after `catch (Throwable ...)`
- implicit destructor execution routed through that same typed model, so a `__destruct` that throws keeps the handler it can actually reach (see "Destructor throws" below)
- shadowed `switch` patterns whose match points are already covered by earlier case labels, including full-case removal or fallthrough-body merging when no entry pattern remains
- internal `if` regions pruned when outer pure variable guards or strict boolean checks already determine a nested branch outcome, with guard invalidation on relevant local writes to stay conservative
- guard-based pruning now also understands simple pure `&&` / `||` combinations, so contradictions like `if ($a && $b) { if (!$a || !$b) ... }` can be removed without needing constant folding first
- loose equality and safe relational-comparison complements now feed the same guard model, so nested checks like `$x == 0` followed by `$x != 0`, or `$x > 10` followed by `$x <= 10`, can be pruned when the outer branch proves the contradiction
- integer range facts accumulate from `$x <op> int` branches only after `$x` has a proven integer domain (an `int` parameter, a completed exact-`int` typed local declaration, or an exact-int guard), so transitive bounds like `$x > 10` proving `$x > 5`, strict-int contradictions outside the interval, and impossible `switch ($x)` int cases can be pruned without treating nullable ints, floats, NaN, or PHP string comparisons as discrete integers
- cross-variable relational and strict-equality atoms (`$x === $y`, `$y > $x`, …) are recorded with safe complements and operand-swapped forms; an exact int / point-range fact on one side derives the corresponding structural var/int atom, and `StrictEq` substitution installs the same full exact, truthiness, point-range, and integer-domain facts as a direct literal guard, while non-equality relations strengthen the other side's range only with a proven integer domain
- pure, non-throwing `while` and `for` conditions extend the path-local guards at body entry with taken-true polarity; loop-carried body/update writes are invalidated through the shared write model and sequential writes clear the facts before later body statements. `do...while` deliberately does not receive this strengthening because its first body execution precedes the condition
- strict scalar guards now feed the same pruning: after checks like `$x === null`, `$x === 0`, or `$x === ""`, nested regions that contradict the exact known value can be removed
- negative branches of strict scalar checks now contribute exclusion facts too, so `else` paths after checks like `$x === 0` or the true path of `$x !== null` can prune nested contradictions without needing a full exact replacement value
- the same strict scalar guard machinery now covers exact floats as well as PHP-falsy strings like `""` and `"0"`, so nested truthiness checks and strict literal contradictions can be pruned when those values are already known or excluded
- outer exact scalar guards can now also prune impossible `switch` entries: when a `switch ($x)` subject or a `switch (true|false)` guard pattern is already decided by surrounding strict checks, dead leading cases are dropped before the remaining switch body is analyzed, and the CFG-lite pass can also drop later `switch` blocks that no longer have any reachable predecessor after an exact entry is chosen
- cumulative false guards in `if` / `elseif` chains can now prune later impossible branches and unreachable `else` suffixes before codegen, instead of carrying logically dead tails through the rest of the pipeline
- `switch (true|false)` now applies the same cumulative guard idea across case fallthrough: later guard-like cases and the `default` can be pruned when earlier no-match paths already force an exhaustive outcome
- direct-entry `switch (true|false)` case bodies can also inherit cumulative no-match guards from earlier non-fallthrough cases, so nested contradictions inside later case bodies are pruned while fallthrough remains conservative
- multi-pattern `switch (true|false)` cases now participate in that same cumulative reasoning, so an exhaustive label set inside one case can remove later dead cases and the `default`
- exact scalar guards now drive the same pruning inside ordinary `switch ($x)` multi-pattern cases: impossible labels inside one case are dropped, and if a surviving later label is guaranteed to match, later dead cases and `default` are removed as well
- excluded scalar guards now also prune ordinary `switch ($x)` entries, so outer facts like `$x !== 1` can remove dead `case 1:` labels even when the exact runtime value of `$x` is still unknown
- truthiness facts now also feed ordinary `switch ($x)` pruning for `case true` / `case false`: cumulative no-match paths can eliminate dead boolean cases and even remove a dead `default` once the remaining truthiness paths are fully covered
- that same truthiness pruning now preserves earlier `Unknown` multi-pattern entries as reachable CFG entry points, so we do not over-prune preceding case bodies while still removing dead boolean suffixes and `default`
- truthiness facts also prune scalar literal labels of the opposite truthiness in ordinary `switch ($x)`, so truthy/falsy outer guards can remove dead `case 0`, `case ""`, `case null`, or analogous truthy literal labels inside mixed multi-pattern switches
- `switch (true|false)` cases using single guard-like patterns can feed the same internal region pruning inside the selected case body, again with local-write invalidation to stay conservative
- `catch` and `finally` bodies now invalidate outer guard facts only for locals written on the relevant pre-handler paths, so nested pruning there stays sound without discarding unrelated guard facts
- throw-path invalidation for `switch` now consults the CFG-lite reachable block set, so writes in impossible case bodies do not unnecessarily kill catch-body guards, while reachable case writes before a `throw` still invalidate them
- catch-side guard invalidation is now path- and exception-type-aware: writes that only happen on non-throwing paths or paths throwing into a different handler no longer block pruning inside the selected `catch`, while call-aware by-reference writes performed by the throwing instruction itself still invalidate the affected locals
- finally-entry guard invalidation separates normal/throw/return/break transfers from unconditional `exit`/`die` paths, which PHP terminates without running `finally`; branch-local writes on exit-only paths therefore no longer discard unrelated facts in the finally body
- a `switch` whose `default` is written between cases keeps its shape in both the normalization and DCE passes (bodies are still optimized): every structural `switch` rewrite models `default` as the body that runs last, while EIR lowering places it at its source position, where a fallthrough `default` continues into the next case; the parser gives an empty `default:` written before a case an empty synthetic no-op carrying the label's span, so it can be ordered like any other body
- statements following a `switch` without `default` stay after the switch, so the no-match path (and a last case falling off the switch) still runs them without cloning them into every exit path; a tail carrying a loop `break` / `continue` stays after the switch as well, where those statements keep targeting the loop
- condition-only empty `if` / `elseif` chains reduced to just the observable condition checks that still matter
- empty `elseif` bodies in the middle of a live chain folded into the minimum negated guard needed for later branches
- trailing block tails sunk into `if` and `ifdef` fallthrough branches, so later statements are only retained on paths that can still reach them
- trailing block tails sunk into `switch` suffixes when later code is reached deterministically either by falling off the final reachable path or by exiting a case via `break`
- trailing block tails sunk into `try` / `catch` fallthrough paths, and into `finally` only in the conservative case where every pre-finally path must still fall through
- trailing empty `switch` labels dropped when they no longer lead to reachable work
- pure expression statements whose result is unused
- pure expression statements that become exposed by earlier normalization

The current path-aware DCE work uses small path-outcome helpers for `if`, `ifdef`, `switch`, and `try`, all speaking the same local tail-path vocabulary (`falls through`, `breaks`, `no tail`, `unknown`). That lets tail-sinking and shell collapsing share one reachability model instead of duplicating ad-hoc logic per statement shape.

The first `dead-code-elimination v3` slices also start moving some of that reasoning onto a tiny CFG-lite layer. Today that covers `switch`, `if`, and `try/catch/finally`: branch bodies are lowered to small basic-block graphs and their tail reachability is classified from successor edges instead of only from hand-written scans. It is still AST-local, not a full function CFG, but it is the first step toward block-aware DCE.

### Example

```php
<?php
if (true) {
    echo "kept\n";
} else {
    echo pow(3, 4) . "\n";
}
```

After pruning and normalization, the dead branch disappears entirely. The final dead-code pass then has less structural noise to inspect, and codegen never emits the `pow` path.

`examples/exception-routing/` shows the exception-aware side on a whole program: an order pipeline with a ten-class exception hierarchy writes ten `catch` clauses, and four of them can never run (a handler disjoint from everything the `try` can throw, a handler that cannot match a narrowed `throw $e`, a parent clause after handlers for all of its thrown children, and a child clause shadowed by its parent). `elephc build --emit-ir examples/exception-routing/main.php` keeps six handlers, and the two classes and two functions that only the dead clauses referenced never reach EIR, because declaration reachability (Pass 6) runs after this pass.

AST-only optimizer entry points seed the standard SPL exception parent tree from the same table as the checker. This lets an `Exception` handler shadow a later `RuntimeException` handler even without checker metadata, while explicit source or checker hierarchy facts remain authoritative.

## Pass 6: Declaration reachability

`prune_unreachable_declarations()` runs after AST DCE and before EIR lowering.
The implementation in `src/optimize/reachability/` scans top-level executable
roots, declaration contracts and bodies, prelude inventory groups, and exported
functions, then follows function, class, method, and extern edges to a fixed
point. Unreachable user declarations and compiler-prelude declarations are
removed before EIR can lower them. A reachable include-loaded
`FunctionVariantGroup` expands to every concrete variant that its runtime
dispatcher may select.

The scanner deliberately widens the keep-set for PHP-observable dynamic lookup:
`eval` and unknown function calls retain free functions, unknown method lookup
retains methods on live classes, and `unserialize`, dynamic class names, and
Reflection retain class-like declarations conservatively. Literal
`function_exists`, `class_exists`, `method_exists`, and class-string
`property_exists` probes retain the named declaration instead of triggering a
global widening. The same shared argument planner maps reordered named arguments
before introspection targets, callbacks, or argument-dependent builtin link
requirements are inspected. Registry parameters with a callable type or
structural callback-slot metadata add callable edges, including named arguments
and conservative dynamic-spread fallback. Explicit prelude requests —
`--with-pdo`, `--with-mysqli`, `--with-tz`, and `--with-image` — root their
complete inventory group; `--with-crypto` only force-links the bridge, and
`--web` is demand-pruned from its executable bootstrap roots.

Dynamic hazards are accumulated from top-level executable code and from
declarations reached through executable calls; hazards hidden in dead bodies do
not widen the graph. Interface-required methods have a separate structural
reachability state: their symbols and static dependencies remain available for
vtable metadata, but dynamic operations in those bodies widen the graph only if
an executable edge also reaches the method. Compiler-owned prelude methods may
likewise identify private closure dispatch that cannot name user declarations.

Receiver tracking is a conservative may-analysis. Assignments union known
classes, opaque writes forget the affected receiver, and interprocedural
`global` or by-reference mutation turns calls through the aliased variable into
wildcard method edges. A literal `$GLOBALS['name']` access applies that rule to
the matching top-level variable; a computed `$GLOBALS[$key]` makes every tracked
receiver name opaque. This models PHP's aliasing conservatively for declaration
retention; lowering then rejects a computed key because program globals are
selected by compile-time name. Likewise, an expression call such as `($value)()` intentionally
sets both the dynamic-function and dynamic-method hazards because the value may
be a function, closure, or callable array. Keeping every method of every live
class in that case is a documented precision cost, not a correctness defect.
Two-element array literals are treated as possible callable arrays even when
they are ordinary data, for the same reason: the resulting over-retention is
safe, while rejecting a runtime callable would not be.

Compiler-invoked protocol methods (`Iterator`, `IteratorAggregate`,
`Countable`, `ArrayAccess`, `JsonSerializable`) gain behavioral edges from the
operations whose lowering can invoke them: `foreach`, `count()`, object offset
access, `json_encode()`, the iterator builtins, and `IteratorIterator`
construction. A statically known receiver contributes a class-qualified edge;
an opaque receiver widens only the corresponding protocol method names, while
recursive JSON encoding conservatively uses the `jsonSerialize` method name.
Declared scalar/array locals and positive `is_array()` branch guards suppress
impossible object protocol edges. A dynamic lookup inside a protocol body therefore widens the
keep-set only when such an operation can execute it, just as it would in an
ordinary reachable method. User interfaces that lowering does not invoke stay
structural, so an unused `Runner::run()` body does not retain sibling methods.

Late-static construction is also a family-wide runtime edge. A reachable
`new static(...)` roots the lexical class and each checker-known descendant that
could be selected by the called-class id. Their constructor bodies and signatures
participate in the fixed point, so an override cannot disappear and callable or
by-reference constructor parameters retain the same dependencies as direct calls.

Compiler-internal declaration factories are scanned at their semantic call
site. In particular, the runtime class selected by `PDO::prepare` roots the
instantiable `PDOStatement` subclass family, while other non-literal
`__elephc_new_without_constructor` calls fall back to the global dynamic-class
hazard. This coupling must stay synchronized with PDO's validation and lowering
until the dependency is represented in shared builtin metadata.

Pruning the AST alone would be ineffective because EIR lowering reads flattened
methods from `CheckResult`. The pass therefore filters `method_decls` and all
related method maps, resolves inherited implementations through
`method_impl_classes`, scans trait-imported bodies from each consuming class's
flattened declarations, rebuilds instance and static vtable slots in survivor
order, and keeps every shared virtual slot on the whole inheritance lineage once
any occupant survives, so a mid-chain `parent::` call cannot renumber a
grandparent-typed dispatch. It also removes dead extern schemas and link
requirements, and keeps the checked metadata synchronized with the remaining AST. Conditional builtin requirements
are rescanned from normalized parameter-order arguments before a bridge or system
library is removed.

Linker dead stripping is deliberately secondary. Linux user functions already
live in separate text sections. The macOS runtime object uses
`.subsections_via_symbols` to discard independent `__rt_*` helpers, but the
generated user object does not: its address-taken callable labels and contiguous
metadata are not yet modeled as independently rooted Mach-O atoms. Declaration
reachability is therefore responsible for removing user functions and methods
on macOS. Enabling user-object atom splitting requires explicit relocation and
metadata roots plus callable regression coverage; applying the runtime-object
strategy directly can produce dangling callable descriptors.

## EIR method inlining

Statically bound instance methods can inline when the receiver class or method
is final, or the method has no virtual dispatch slot. Free functions have a
24-instruction budget; methods have a 96-instruction budget, counting non-`Nop`
EIR instructions. The larger method budget covers receiver reads and nested
packed-field address calculations, including an eight-field vertex writer.
The ordinary recursion, signature, lexical-scope and ownership guards still apply.
Only a consumed call result requires a value at the return join, so a discarded
`void` method call can inline even when its EIR result is a null placeholder.

A throwing guard can inline without admitting general object lifetimes.
Checker-provided Throwables with the compact builtin constructor are frame-independent.
An owning temporary slot (`OwnedTemp` or `HiddenTemp`) is accepted only when its entire lifetime stays within one block: publication and
unpublication must balance, the slot must be explicitly cleared or released,
and the owner records must form a matching stack. A store before publication and
a clear after unpublication must be adjacent to those operations. These slots
therefore carry no ownership into the next caller-loop iteration or normal return;
exceptional exits keep the original runtime owner records and cleanup. Rooted
concat arguments use `StrPersist` in the spliced snapshot instead of string
`Acquire`, preserving the same persistence operation without the local store's
implicit rewind of the caller's concat scratch.
Unscoped owners, user constructors, exception handlers and observable backtrace
frames retain their existing call boundaries.

See `examples/packed-sprite-batch/main.php` for nested packed writes and a capacity
guard that throws while preserving the counter's post-increment behavior.

## EIR tail recursion

`src/ir_passes/tail_call.rs` runs once after the inliner/per-function fixed point
and before ownership finalizers. It discovers direct `Call` instructions whose
result reaches `Return` without further work, including scalar local-slot or
block-parameter forwarding through shared return joins. Numeric owner retirement
and scratch resets must occur in the call block so a new edge cannot bypass them.
Iterative strongly connected component analysis identifies self and mutual tail
cycles without consuming the compiler's recursive call stack.

Each original function keeps its name, signature and ABI prologue. Mutual
components clone the other bodies once into that function, remapping block,
instruction, value and local IDs. `tail_initial` loads the incoming ABI slots;
`tail_rebind_<name>` accepts typed block parameters, resets fresh local storage,
stores the new parameters and branches to that body's entry. Tail calls become
`Br` to the appropriate rebinding block. Argument evaluation and parallel block
moves precede parameter stores, preserving swaps and named argument order.
The backend emits the declared `function.entry` first, including when this pass
appended it after the original blocks.

The frame proof requires scalar boundaries and local storage, no references,
variadics, handlers, persistent locals or implicit frame readers. Checked
arithmetic's boxed numeric argument roots are a bounded exception: each root
must have one store/push/pop/clear sequence and a proven numeric producer, with
slot and unwind-record balance verified on every normal CFG path. Integer ABI coercions are emitted while those owners
are live; the existing cleanup then executes before the branch. Arbitrary
`Mixed` owners cannot pass this proof because their cleanup can invoke PHP.
Eval or backtrace snapshots disable the transform module-wide. Mutual cloning
is capped at 16 bodies and 4096 instructions per entry.

All local load effects are restored because parameter immutability proofs from
the old call graph no longer hold. The ordinary scalar passes then optimize the
new CFG before ownership finalization. The transform and its resulting branches
are target-independent. See the
[compilation guide](../compiling/optimization.md#tail-recursion) for eligibility
and a PHP example.

## EIR bounded mixed counters

`src/ir_passes/bounded_mixed_counter.rs` runs after checked-integer sinking and
before canonical loop optimization. It finds closed function-local integer
counter graphs, scalarizes a private trial and requires `Mem2Reg` to eliminate
every addressable load/store of the candidate slot. `IntegerRange` must then
turn every introduced checked update into a plain integer add/subtract before
the trial replaces the original function.

The executable main's `$argc` local is a non-negative C `int`; `IntegerRange`
uses that fact to prove a `N + $argc` loop bound even though it is not a direct
load. A `PhpRelCmp` with one mixed/tagged operand may narrow its other operand,
so the bound becomes a raw `IAdd` and the induction counter promotes to `I64`
with an `ICmp` loop test.

The proof preserves the physical ABI of eligible by-value, nonvariadic `mixed`
call parameters by rematerializing their integer arguments at the existing call
boundary. It does not authorize a different closure call or change dispatch.
Private executable main frames are eligible when runtime includes cannot expose
their locals. Parameter slots, references, dynamic `eval`, suspension, exception
handlers, escaping values and uncertain integer/type facts are excluded. See [Bounded mixed counters](../compiling/optimization.md#bounded-mixed-counters).

The backend's [frame-local checked numeric cells](the-codegen.md#frame-local-checked-numeric-cells)
are a separate storage optimization and do not require this pass to run.

Lowering also uses a discarded trial to decide whether a potentially promoting
local can retain scalar storage when the body is lowered again. A counter whose
comparison partners require boxed PHP coercion or identity remains boxed in that
replay, using the same partner rules as guarded loop copies. A counter whose
seed is checked arithmetic on another counter (`$j = $i + 1`) is retried jointly
with that counter when it fails alone, and a proven seeded counter is replayed
with its seed recorded as an `int` (`LoweringContext::int_seed_bindings`), so its
loop reads it as an integer exactly as after `$j = 0`. For instance
methods, `src/ir_lower/numeric_storage.rs::readonly_calls()` uses the ordinary
method-signature resolver and accepts only a concrete user-class receiver with a
final class or final method. Variadic, generator and by-reference-return methods
are excluded. Physical arity and reference flags must match the signature; the
receiver at operand zero is excluded and only by-value argument positions qualify.
This records storage observations without changing call effects or dispatch.

Within that storage trial only, method arguments are detached as scalar copies
and unchanged integer join parameters are folded before loop/range analysis.
Every parallel incoming edge must agree on the same non-self value with identical
`I64`/PHP `int`/nonheap metadata, and that value must strictly dominate the join.
The shared rewrite helpers preserve value identity and edge arguments. Missing
entry values, disagreeing edges or uncertain metadata reject the fold. The trial
is discarded after every counter update is proven nonoverflowing; it authorizes
ordinary lowering again, including with IR optimization disabled, rather than
installing speculative trial instructions in the executable function. Integer
storage and buffer bounds remain independent proofs.

The validator keeps dominator membership in dense bitsets throughout each check.
Precomputed singleton flags retain the existing unreachable-continuation rules.
This avoids materializing a hash set for every block during storage trials and
debug pass checks, while preserving same-block ordering and dominance diagnostics.

For a canonical counter that lacks a static overflow proof,
`bounded_mixed_counter/versioning.rs` can retain the original loop and add a
guarded integer copy. Both the seed and the invariant bound must have integer
tags. Inclusive ascending bounds must differ from `PHP_INT_MAX`, and descending
ones from `PHP_INT_MIN`. The copied counter uses private scalar storage, and each
normal exit publishes its final integer into the original boxed slot. The entry
test copies the seed payload beside its tag check, so a numeric seed and that exit
box can use the backend's frame cells instead of heap boxes. Float
bounds, overflowing seeds and unsafe inclusive bounds follow the original loop.
Mutable bounds, escaping SSA values, references, dynamic scopes, handlers and
suspension are excluded. Only innermost loops of at most 256 instructions qualify,
with at most four copies per function and conservative function-size limits.
Copies preserve instruction source spans and lexical class scopes.

A separate seed guard avoids a loop copy when overflow makes the first condition
false and no code outside the loop reads the counter. For example, the overflowing
seed of `for ($box = $n - 1; $box >= 0; $box--)` is negative and never enters the
body. Its guard skips directly to the exit; the in-range path uses exact integer
arithmetic. Header effects and observable final seed values veto this rewrite.

`checked_numeric_chain/locals.rs` extends integer-cast chain fusion through private
local writers. It inventories every observation reached before an overwrite or
retirement, requires the writer to dominate those reads and be their unique reaching
definition, and accepts only graphs ending in explicit integer casts. The generic loop copy can retain boxed storage
while its fast copy eliminates an otherwise unobserved numeric store. A suffix such as `(int)($cell + 1)` stays in the same ordered
float-promoting chain as `$cell = $row * $columns + $column`. Casting the local
before that suffix would change PHP's answer after overflow, so the pass fuses the
complete expression at each cast and removes the now-unobserved boxed storage.

## Reduce sum and product fusion

`src/ir_lower/expr/static_array_callbacks.rs` fuses
`array_reduce($ints, fn($carry, $item) => $carry + $item, C)` when `$ints` is a
local `array<int>` and `C` is a raw int or float whose type is proven before
lowering — a literal, or a local/parameter already lowered as a raw scalar. Zero
lowers to `ArraySum`; another raw int lowers to `ArrayReduceSumSeed`, which calls
`__rt_array_sum_int_i64`; a raw float (including a float literal) lowers to
`ArrayReduceSumFloatSeed`, which calls `__rt_array_sum_float_i64` and starts the
accumulator in double mode. The carry never boxes a Mixed cell per element: the
integer path stays raw until the first overflow, then continues as a double
exactly like PHP's left-to-right addition, and only the final result is boxed. A
declared parameter/return type, a capture, a non-add body, an initial whose raw
type is not proven (string/bool/null/expression/reference), or a non-variable
source keeps the generic boxed reduce.

The multiplicative body `array_reduce($ints, fn($carry, $item) => $carry * $item, C)`
uses the same raw-scalar seed rule. A raw int initial lowers to
`ArrayReduceProductSeed`, which calls `__rt_array_product_int_i64`: every step uses
PHP's checked signed multiplication, and the first overflow converts both operands
to double and continues in double mode. A raw float initial lowers to
`ArrayReduceProductFloatSeed`, which calls `__rt_array_product_float_i64` and
multiplies every element in double mode. An empty range boxes the seed unchanged,
so an int seed stays `int` and `-0.0` stays `float(-0)`. Other bodies, captures,
declared types, or an initial whose raw type is not proven keep the generic reduce.

## Loop-invariant array caches

`src/ir_passes/array_sum_int_bounds.rs` proves a raw `array_sum()` receiver is a
non-escaping PHP local that is neither written, unset nor observed by another in-loop
load, then inserts `ArraySumProbeSmall` in the loop preheader. The probe returns the
exact non-negative 32-bit sum or `PHP_INT_MIN`; the loop call becomes
`ArraySumIntCached`, which returns the cached sum on success and keeps the exact guarded
reducer (including warned float-to-int casts) on the sentinel path. Dynamic eval,
generators and fibers keep the per-iteration call.

`src/ir_passes/array_filter_count_hoist.rs` applies the same immutability proof to the pure
fused `count(array_filter($ints, fn($x) => $x % C === 0))` kernel and moves the call to the
preheader. `src/ir_passes/array_map_sum_cache.rs` inserts `ArrayMapSumProbeInt`, which
performs the map and running sum with PHP's checked additions and returns `PHP_INT_MIN`
when either step would promote. The loop call becomes `ArrayMapSumAddIntCached`, returning
the cached integer or falling back to the raw kernel for warned float-to-int promotion.

## Closed-form counted-loop sums

`src/ir_lower/stmt/fill_sum_reduction.rs` recognizes the pair
`$data = []; $i = 0; while ($i < N) { $data[] = $i % D; $i++; }` followed by
`$sum = 0; $i = 0; while ($i < count($data)) { $sum += $data[$i]; $i++; }` when
`N` and `D` are integer literals. The sum of `i % D` over `0..N` is
`q * D * (D - 1) / 2 + r * (r - 1) / 2` with `q = N / D` and `r = N % D`; when that
total fits in `i64`, both loops are replaced by the accumulator assignment and the
counters' final values. The array initialization is retained, and the rewrite only
runs when the array is not observed outside the matched statements, so every other
value stays identical. A runtime divisor or bound, a non-zero accumulator seed, or a
sum that would overflow to float keeps the original loops.

The same file reduces a zero-seeded arithmetic accumulator,
`$sum = 0; $i = A; while ($i <= N) { $sum += $i; $i++; }`, to the series sum
`k * (2A + k - 1) / 2` with `k = N - A + 1` when `A >= 0`, both bounds are literals, and
the total fits in `i64`. The counter is assigned its final `N + 1` (or `N` for a strict
bound) so later uses observe the loop's value. A non-zero seed, a runtime bound, an
overflowing total, or any extra loop statement keeps the original loop.

## EIR cast-observed integer sinks

`src/ir_passes/array_sum_int_sink.rs` handles a builtin `array_sum()` over a
statically packed `array<int>` when its boxed result is observed only through
one `(int)` cast (plus ordinary release scaffolding). The pass retargets the
call to `ArraySumInt`, changes the result to a raw `I64`/`int`/`NonHeap` value,
replaces the cast result with the call result, and neutralizes the cast and
releases. The raw reducer keeps the same NEON/SSE2 positive-int gate and scalar
promotion sequence; a promoted sum terminates in PHP's warned float-to-int
conversion. Any other observer — echo, a store, a second cast, a call, or a
terminator — keeps the boxed `array_sum()` call.

`src/ir_passes/array_sum_int_direct.rs` then removes the temporary-owner scaffold
around an `ArraySumInt` call when its receiver is a stable, non-address-escaping PHP
local. The source load becomes the reducer operand and the acquire, hidden-temporary
store, call-operand owner push/pop and both temporary-slot releases are neutralized;
the hidden slot is reclassified as a borrowed temp. A reference alias, an intervening
source write or any foreign temporary-slot use keeps the original scaffold.

`src/ir_passes/array_map_sum_add_int_sink.rs` applies the cast-observed rule to the
frozen `array_sum(array_map(fn($x) => $x + C, $packedInts))` lowering. The boxed
`ArrayMapSumAdd` call becomes `ArrayMapSumAddInt`, the cast result replaces the call
result, and the cast/release scaffolding is retired. The raw kernel shares the
existing vector/scalar body but skips the Mixed box; a promoted map or running sum
terminates in PHP's warned float-to-int conversion.

`src/ir_passes/array_map_sum_div_fusion.rs` fuses the stored
`$mapped = array_map(fn($v) => $v / C, $ints)` assignment when `$mapped` is read by
exactly one `array_sum()` and nowhere else. The mapped local must have one store
(leaving `ArrayMapIntDiv`), one load and only slot-release cleanup; the source must
be a non-escaping packed `array<int>` local whose loaded value reaches no other
address-taking consumer; the divisor must be a nonzero literal; every scaffold
instruction must be in the call block in source order; and no source write may sit
between the map and the sum. The reducer call is retargeted to
`ArrayMapSumIntDiv` with the original source and divisor, the map call and its
acquire/store/load/temporary-owner scaffold are neutralized, and the result stays
one owned Mixed cell. The shared kernel preserves exact-int-or-double division,
`PHP_INT_MIN / -1` promotion, left-to-right sum order and integer-overflow
promotion. Any observed map, dynamic divisor, parameter source, reassigned map
local, zero divisor or intervening source write keeps the materialized map and its
generic path.

`src/ir_passes/mb_constant_fold.rs` folds `mb_convert_kana()`,
`mb_encode_numericentity()` and `mb_decode_numericentity()` when the subject,
mode, canonical full-decimal map and explicit UTF-8 encoding are compile-time
constants. The compiler-pool subject is first decoded to its real PHP bytes with
`literal_bytes`; a subject that is not valid UTF-8 keeps the runtime bridge, and
`mb_decode_numericentity()` additionally rejects surrogate entities and values above
`U+10FFFF`, whose exact bytes the bridge decoder owns. The
folded result is a persistent `ConstStr`, so the acquire/store/release scaffolding
around the call stays intact. Dynamic subjects, modes, encodings, non-canonical
maps and substitute-sensitive entities keep the bridge's exact behavior.

`src/ir_passes/const_string_array_intval_fold.rs` folds an integer cast of a
masked read over an immutable literal string array, `(int) $texts[$i & M]`. The
array must be a PHP local built from `array_new` plus single-use `ConstStr`
pushes, stored once and loaded only by the read; all construction instructions
must dominate the read (or precede it in the same block), and no slot release may
sit inside the read's loop or dominate it. The index must be a literal in
`0..len` or `value & (len - 1)` for a power-of-two literal length. The pass
replaces each pushed string in place with the compile-time PHP integer cast of
that literal, retypes the slot and its ownership wrappers to `array<int>`, turns
the checked read into `array_get_unchecked`, and removes the acquire/cast/release
scaffolding. The shared AST cast fold supplies PHP's leading-numeric-run grammar,
float-form truncation and out-of-range saturation. Dynamic indices, mismatched or
non-power-of-two masks, observed or mutated arrays, runtime-built arrays,
explicit-base `intval()` and non-dominating construction keep the checked read and
runtime string conversion.

`src/ir_passes/json_encode_len_cache.rs` caches the length of a loop-invariant
`strlen(json_encode($rows))` observation. The loop must execute at least once,
the source must be a stable packed array of associative rows with exactly one
load, and no other call may run inside the loop (a call outside could change the
process-wide JSON error state between iterations). A preheader block calls
`json_rows_scalar_guard`, which walks every row and every row value: direct scalar
tags and boxed `Mixed` cells whose tag is scalar or null pass; objects, resources,
nested containers and unknown tags return the `-1` sentinel. The scalar path
encodes once through `JsonEncodeStr` and caches the resulting length, while the
sentinel path keeps the per-iteration encoder, preserving `JsonSerializable` side
effects and the exact JSON error state. The body's `str_len` becomes
`JsonEncodeLenCached`, returning the probe or running the raw encoder on the
sentinel path. Mutated or aliased rows, dynamic flags/depth, another JSON call in
the loop, a non-positive trip count and non-associative sources keep the generic
encoder.

`src/ir_lower/stmt/stored_numeric_map.rs` marks a stored
`$mapped = array_map(fn($v) => $v + C | $v - C | $v * C | $v * A + B | $v * $v |
$v * $v + C | $v * F | $v * F + G | $v + F | $v - F | $v / F, $ints)` when every
use of `$mapped` and its value aliases is storage-neutral: indexed
reads, value-`foreach`, read-only aliasing, or a whitelisted builtin such as
`count`, `array_sum`, `implode`, `json_encode`, `var_dump`, `array_values`, or
`array_keys`. The affine form also accepts `B + $v * A`, `B - $v * A`,
`$v * A - B`, and literal negation, and is evaluated multiply-then-add; a square
callback `$v * $v` uses its own single-product kernel, and `$v * $v + C` (including
`C + $v * $v` and `$v * $v - C`) checks the square then the offset. A float
literal scale `$v * F` (or `F * $v`) builds a raw `array<float>` with 8-byte
IEEE-754 slots; every element is a double, matching PHP without boxing. The
affine form `$v * F + G` (including `G + $v * F`, `$v * F - G`, and
`G - $v * F`) does the multiply and add entirely in double precision. The float
add/sub forms `$v + F` (or `F + $v`) and `$v - F` reuse that kernel with a unit
scale, and `$v / F` uses a dedicated float-division kernel. An integer divisor
`$v / C` uses the exact integer-division kernel: it keeps a raw `array<int>` while
every quotient fits and the division is exact, and rebuilds a boxed Mixed array
at the first inexact element or `PHP_INT_MIN / -1`. Zero divisors keep the generic
map so `DivisionByZeroError` is preserved. A non-empty array literal whose items are all
integer literals is a proven packed `array<int>` source too, and the lowered
source temporary is released after the map call. Direct `range()` calls with
integer-literal arguments, `array_slice()` calls that keep PHP's default key
renumbering, `array_values()`, default `array_reverse()` (key-renumbering
`preserve_keys: false`), `array_fill(0, $n, <int literal>)`, and two-operand
`array_merge($left, $right)` over proven packed sources are proven recursively.
`array_slice(..., preserve_keys: true)` is accepted when the literal offset is `0`,
because the preserved keys are still `0..n-1`; a later offset stays generic because
the result is a hash, and `array_reverse(..., true)` stays generic for the same
reason. A parameter, global, `static` local or reference alias stays generic even at
offset 0: its key-preserving slice can load a boxed hash. For a variable source, the packed
`array<int>` proof runs in the lowering context at the actual call site, where the
flow-sensitive local type is known; function-local assignments from `range()` or
array literals therefore fuse like main-level ones, and a failed proof falls back
to the ordinary `array_map()` lowering. The boxed
`array_sum()` aggregate recognizes the raw-float value_type and reduces the slots
with a double loop, boxing only the final float. Any
element write, direct or through an alias, keeps the generic boxed map so
copy-on-write and ownership stay on the established path. The marker becomes a
synthetic call consumed by lowering, so the checker's `array<mixed>` type is
unchanged. The runtime kernel builds a raw 8-byte `array<int>` while the literal
operations cannot overflow; the first overflowing element makes it release that
array and rebuild an ordinary boxed Mixed array, preserving PHP's per-element
int/float result. Any consumer that may assume boxed Mixed slots (`array_merge`,
`array_push`, user calls, unsupported expressions) keeps the generic map.

`src/ir_lower/stmt/map_foreach_fusion.rs`, called by the same pre-lowering pass, fuses
a value-`foreach` over the same pure map: it iterates the source with an
unforgeable generated value local and prepends `$value = <substituted callback
body>` to the loop body. The original loop
variable keeps its Mixed storage, final value after exhaustion, and by-reference
uses, so the fused loop remains a normal PHP assignment per iteration. The source
must not be mentioned or mutated in the body, and a reference alias disqualifies it
because PHP iterates a detached map snapshot. The callback has no side effects,
warnings, or throws (`+`/`-`/`*` overflow promotes to float), so evaluating it at the
top of each iteration is unobservable. The generated local is typed `int` from the
source, and the body's checked arithmetic and accumulator stay in frame cells
instead of allocating one heap Mixed cell per element. Array writes in the body
must target a definitely initialized local; this keeps the fused shape from
exposing the existing per-iteration reinitialization of `$array[] = ...` on an
unbound name.

`src/ir_lower/stmt/map_read_fusion.rs` observes a materialized `array_map()` temporary
whose only consumers are constant-indexed reads: `$mapped = array_map(fn($v) =>
<pure arithmetic>, $ints); echo $mapped[$k];` lowers each read to
`isset($ints[$k]) ? <body with $v = $ints[$k]> : $ints[$k]` and removes the map.
The same guarded substitution applies to a direct read `array_map(...)[$k]` for a
literal or simple variable key, so the temporary is never materialized. The closure
must be capture-free, untyped, and a pure `+`/`-`/`*` tree over its parameter and
scalar literals; a typed return, division/modulus, a call, a capture, or a use outside
the same straight-line block keeps the generic map. A missing key keeps the source
read's warning and null result. `count(array_map(...))` lowers to `ArrayLen(source)`
for the same pure closures; capturing or effectful callbacks keep the materialized map
and its per-element calls.

`src/ir_lower/stmt/map_sum_cache.rs` caches a loop-invariant
`$sum += array_sum(array_map(<pure numeric closure>, $ints))` pair before a `for`
loop whose counter starts at a non-negative constant and has a provably positive
bound. The map and sum execute once into a compiler-generated Mixed local, and the
loop only accumulates that local; the mapped temporary must have no other use, the
source must be a plain `array<int>` local that the loop does not write or alias, and
the body must contain exactly the map assignment and the sum update. The hidden
local is released by the ordinary frame epilogue. A mapped local observed after the
loop, a mutated source, a non-positive bound, or an unsupported callback keeps the
per-iteration map and sum.

`src/ir_passes/abs_int_sink.rs` applies the same cast-observed rule to `abs()`.
When the operand is a concrete int, bool, or null-capable tagged scalar and the
boxed result is observed only through one `(int)` cast, the call becomes
`AbsInt`: in-range values return the raw magnitude, while `INT_MIN` still
promotes to the float `2^63` and terminates in PHP's warned float-to-int
conversion. Floats and general Mixed operands keep the boxed `abs()` call.

`src/ir_passes/sqrt_add_int_sink.rs` fuses `(int)sqrt($a + $b)` when both addends are
concrete PHP ints, the boxed `ichecked_add` result is observed only by the `sqrt()`
call, and the square root keeps the cast-only observation rule. The call becomes
`SqrtAddInt` over the two raw addends, which reproduces PHP's checked-add overflow
promotion, the NAN warning for a negative sum, and truncation toward zero. A float
addend, another observer of the sum, or a non-cast observer of the root keeps the
boxed graph.

`src/ir_passes/sqrt_sum_loop.rs` recognizes the whole scalar reduction
`for ($i = start; $i < bound; $i++) { $sum += sqrt($i + c); }` when the body is
exactly the checked-add/sqrt/release/float-add/unit-latch scaffold. The preheader
calls `__rt_sqrt_sum_range` once with the initial accumulator, start, bound and
constant addend, then branches straight to the loop exit. The helper adds every
square root in source order, so PHP's exact float result is preserved, and it
reproduces the checked-add overflow promotion for `$i + c`. An observed counter,
an accumulator used outside the exit block, a dynamic bound inside the loop, or
any extra body effect keeps the original loop.

`src/ir_passes/json_decode_count_sink.rs` folds `count(json_decode($s, true))` into
`JsonDecodeCount` when the decoded Mixed graph has no other observer. The decode
must have exactly two operands with an associative flag constant `true`; the decode
result may be observed only by the count call, one temporary-slot store, one release
and that slot's owner/unset scaffolding. The decode call itself is retargeted to
`JsonDecodeCount` with the same source and assoc operands; every use of the count
result is replaced by the decoder result, and the separate count call, decoded store,
owner pushes/pops, unset and pre-store retirement are retired. Because the count runs
at the decode call site, both stable locals and temporary sources are safe. When the
source is a `Mixed` local cast to string, the sink also follows the cast/acquire chain
back to the original load, so the helper's boxed-source loader borrows the string
payload instead of materializing a per-call cast copy. The runtime
validates the whole document, counts a top-level array by skipping values or a
top-level object by deduplicating plain non-numeric keys, raises PHP's exact
`count()` TypeError for scalar/invalid roots, and falls back to the full decoder for
numeric roots and escaped/numeric keys.

`src/ir_passes/json_decode_count_hoist.rs` then hoists that loop-invariant count
out of a loop. The loop must execute at least once (a positive constant bound or
an `$argc + positive constant` bound), the decode must be the first observable
effect in the body, and the source must be a stable PHP local that is neither
written nor address-escaping in the loop. The pass duplicates a body `load_local`
in the preheader, runs one `JsonDecodeCount` probe there, replaces every use of
the body call result with the probe result, and neutralizes the body call. The
probe keeps the existing count lowering, so invalid JSON, scalar roots and
numeric/escaped-key fallbacks retain their exact errors and JSON state. A
zero-iteration loop, an earlier body effect, a nested loop, dynamic eval,
generators, fibers and exception handlers reject the rewrite.

`src/ir_passes/strpos_int_sink.rs` does the same for `strpos()`, `stripos()`,
`strrpos()` and `strripos()`. The search keeps its original arguments, offsets,
coercion and `ValueError` behavior; only the result representation changes from
the boxed `int|false` cell to a raw `I64` `int`, where the not-found sentinel
becomes `0` exactly like PHP's `(int)false`. A strict-false comparison, echo,
store or any other observer keeps the boxed call.

`src/ir_passes/strstr_len_sink.rs` folds `strlen(strstr(...))` into the
allocation-free `StrstrLen` helper. The boxed result may be observed only by one
`Cast` to `Str`, that cast by one `str_len`, plus release scaffolding. The
helper runs the same search, returns the prefix or suffix byte count, and maps a
missing needle to `strlen(false) == 0`. The pass also retires the haystack
lifetime pin and hidden temporary slot that the boxed call needed, so the loop
does not copy or refcount the subject per iteration. A `=== false` check or any
string use keeps the boxed call.

`src/ir_passes/json_encode_len_sink.rs` removes the Mixed boxing and string-cast
copies from `strlen((string) json_encode($value))`. The encoder still runs with its
original flags, depth, `json_last_error` state and throws; only the result becomes
the encoder's raw string, which one `str_len` consumes immediately and one release
frees (a scratch-backed result is a no-op). A JSON error without
`JSON_PARTIAL_OUTPUT_ON_ERROR` becomes the empty string, exactly like
`(string) false`, so the observed length stays zero. Any other observer keeps the
boxed call.

`src/ir_passes/strpos_int_sink.rs` also folds an `(int)ip2long(...)` observation into
the raw integer parser; an invalid address becomes zero, matching PHP's `(int)false`.
A value observation keeps the boxed `int|false` result.

`src/ir_passes/inet_pton_len_sink.rs` folds `strlen(inet_pton(...))` into the
length-only mode of `__rt_inet_pton`: the address is still validated and IPv4/IPv6
return 4/16, while an invalid address returns zero for `strlen(false)`. A value
observation, including an `=== false` check, keeps the boxed helper.

`src/ir_passes/mb_chr_len_local_sink.rs` handles the local forms
`$x = mb_chr($codepoint, "UTF-8"); strlen($x)` and
`$x = mb_chr($codepoint, "UTF-8"); ord($x[0])`. It traces the boxed call through
its clone/acquire/store scaffolding to the single local slot, then proves every
load feeds one length chain (`Cast` to `Str` then `StrLen`) or one first-byte chain
(`$x[0]` with a constant zero index and warning flag, a `Cast` to `Str`, then
`ord`). A length-only local retargets the call to `MbChrLen`; a first-byte-only
local uses `MbChrFirst`; when both observations appear, one `MbChrPacked` call
returns `(byte_length << 8) | first_byte`, and each terminal becomes a shift or a
mask. This keeps one encoding pass and never re-evaluates the argument values that
the original call already consumed. Multiple observations share the call, while
UTF-16, U+0000, malformed codepoints, and the bridge fallback keep PHP's byte
length and first-byte values. Echoing the string, an identity check, a nonzero
offset, or any other value observer keeps the boxed `mb_chr()`.

`src/ir_passes/strip_tags_len_sink.rs` folds `strlen(strip_tags(...))` into the
count mode of `__rt_strip_tags`. The scanner still evaluates the subject and the
allow-list exactly once, including array/Mixed coercion and strict `TypeError`s,
but returns the retained byte count instead of publishing and persisting the
output. A one-argument call now selects `__rt_strip_tags_count`, which counts text
and skips ordinary tags without reserving any output storage; comments, PHP/ASP
tags, declarations and nested angle brackets tail-call the full scanner in count
mode. Any non-length observer keeps the allocating helper.

`src/ir_passes/count_chars_count_sink.rs` folds `count(count_chars($s, 1))` into
`CountCharsDistinct`, which scans the subject into a 256-bit presence map and
returns the distinct byte count without building the tally hash.

`src/ir_passes/parse_url_count_sink.rs` folds `count(parse_url(...))` into
`ParseUrlCount`. Only the full-array form is eligible: the runtime parser runs in a
count-only mode that returns the component bit count, and an invalid URL returns
status zero so the lowering raises PHP's count `TypeError`. Component-selector
calls keep the ordinary parser because their result is a scalar or null.

`src/ir_passes/base64_decode_len_sink.rs` folds `strlen(base64_decode(...))` into
`Base64DecodedLen`. The helper counts accepted sextets, ignores whitespace and lax
invalid bytes, and reproduces strict-mode padding rejection; a rejected decode answers
zero like `strlen(false)`. The encoded-string lifetime pin and hidden slot are retired.

`src/ir_passes/str_split_count_sink.rs` folds `count(str_split(...))` into the
allocation-free `StrSplitCount` helper when the temporary array is observed only by
`count()` and release scaffolding. The helper keeps the same source/chunk operands
and `$length >= 1` guard, and returns `ceil(len / chunk_len)` (zero for an empty
source). The source lifetime pin and hidden array slot are retired.

`src/ir_passes/string_len_sink.rs` removes a hash/encoding/case conversion whose
bytes are never observed. When a one-argument `md5()`, `base64_encode()`,
`strtolower()` or `strtoupper()` call receives an already-materialized PHP string
and its result feeds only one `str_len` (plus release scaffolding), the length
observer becomes the constant `32` for md5, `4 * ceil(len / 3)` via
`Base64EncodedLen` for base64, or the source `str_len` for ASCII case conversion
(byte length is unchanged). The same fold covers `ucfirst()`, `lcfirst()`,
`ucwords()` and the three-argument `strtr()`: their byte length is invariant, so
the subject's `str_len` replaces the transform and the transform's argument pin
and hidden slot are retired. `chunk_split()` uses `ChunkSplitLen`, which computes
`subject_len + max(1, ceil(subject_len / chunk_len)) * separator_len` and reports
the same allocation-overflow fatal as the allocating helper. `bin2hex()` folds to
`Bin2HexLen`, which returns `2 * subject_len` with the same overflow guard.
`count(str_split(...))` uses `StrSplitCount`, which returns
`ceil(subject_len / chunk_len)` without allocating the chunk array. The source
lifetime pin and hidden slot are retired for both sinks. The operand
evaluation and its side effects remain; the binary `md5(..., true)` form,
non-string operands, the replacement-pair `strtr()` form and any other observer
keep the real call.

For explicit UTF-8 ASCII mbstring calls, a length fold must also prove that
argument validation cannot fail. `mb_convert_case()` requires a constant mode in
`0..=7`; `mb_str_pad()` requires a nonempty ASCII pad and a constant pad type in
`0..=2`. Other modes and dynamic mode expressions retain the producer, including
its exceptions and source-order argument effects. Multibyte trim length folds use
literal character membership, without byte-trim range syntax. Literal mbstring
regex and MIME decode calls retain their runtime calls: regex results depend on
`mb_regex_encoding()`, and MIME output bytes depend on `mb_internal_encoding()`.
Literal arguments alone cannot prove those request settings. Regex length/count
shortcuts additionally check live UTF-8/default options and limits, plus ASCII subjects, before
using byte scans; other states retain the full regex bridge. Explicit UTF-8 iconv
position and MIME length folds retain their encoding proof. MIME words with interior
Base64 padding keep the runtime decoder, whose lenient decoding differs from
independent padded-quantum decoding. Progressive regex sessions and implicit iconv
encoding getters also retain runtime calls: a function-local absence of setters
cannot prove caller state or make session mutations unobservable to its caller.
Likewise, an unobserved `mb_convert_variables()` array does not hide its updates
to the request's illegal-character counter.

The `count(explode($literal_separator, $subject))` fusion accepts only proven scalar
string coercions. Other subjects keep the original `explode()` path and diagnostic;
the decision happens before lowering the subject so fallback evaluates it once.

## Borrowed string reads

`src/ir_lower/expr/borrowed_string_args.rs` admits read-only string subjects for
`substr()`, `substr_count()`, `strpos()`, `stripos()`, `strrpos()`, `strripos()`,
`str_contains()`, `str_starts_with()` and `str_ends_with()` when every argument is
an exact scalar and cannot run user code. Those calls borrow the subject directly
instead of acquiring and releasing a per-call owner, which is why the reverse and
case-insensitive searches now run at the same speed as `strpos()` and no longer
carry a hidden string copy into the loop. Property receivers and named arguments
use the same planner and remain eligible; a spread, default expression or
user-code argument falls back to the ordinary owner ledger.

## Performance regression guards

The optimized string paths are pinned by deterministic IR assertions rather than
wall-clock thresholds: `tests/codegen/optimizer/mb_chr_len_local_sink.rs` pins the local
`mb_chr()` length/first-byte retargets, the packed mixed observation, and their
value-observation fallbacks; `strpos_int_sink.rs` checks the raw
integer variants for all four searches, `strstr_len_sink.rs` checks the length helper
and the absence of the haystack owner pin, and `string_len_sink.rs` checks the
length-only folds for `strtr`, `chunk_split`, the case transforms and `ucwords`;
`standard_trim_len_sink.rs` covers literal `ltrim`/`rtrim`/`trim` subjects and
masks without a `..` range.
These tests run in the normal suite, so a lost sink or a reintroduced boxing
temporary fails CI even when functional output stays correct.

`tests/codegen/perf_regressions.rs` adds opt-in wall-clock ceilings for the same
paths. It is ignored by default because runner speed varies; run it explicitly with
`cargo test --test codegen_tests_core perf_regressions -- --ignored` (use a release
build locally for the closest numbers). The ceilings are deliberately loose and
catch order-of-magnitude regressions rather than small timing noise.

## EIR buffer resolution hoisting

`src/ir_passes/buffer_access.rs` runs once after the module fixed point (and
after tail recursion), then the scalar passes run again. Every `buffer_get` and
`buffer_set` normally resolves its generation-safe handle through
`__rt_buffer_resolve` before the bounds check. In a loop whose natural body
cannot free, allocate or rebind a buffer, that answer cannot change between
iterations, so the pass inserts one `buffer_resolve` into the preheader and turns
each access with a loop-invariant handle into `buffer_get_resolved` or
`buffer_set_resolved`.

The resolution (with the handle slot load it reads, for a local handle) goes at
the earliest preheader position that gives the answer the end of the preheader
would: after the handle's own definition and after the last preheader
instruction that fails the loop-body allowlist below or names the handle slot as
storage. The pass runs after LICM has moved the loop-invariant loads into the
preheader, so appending the call at the end would keep a hoisted float, such as
a `float $dt` parameter, live across `__rt_buffer_try_resolve`. SysV x86_64 has
no callee-saved XMM register, so the allocator would leave that float in a frame
slot and reload it on every iteration; resolving first leaves it call-free and
eligible for a caller-saved XMM register.

The pass also recognizes a zero-initialized, unit-step induction parameter whose
loop continuation is a strict signed comparison against `buffer_len` of that
same handle. When the continuation block dominates an access using the exact
induction value and the access is not in the loop header itself, the resolved
instruction receives a true immediate. Header accesses keep the bounds check
because they may precede a header-local continuation comparison. This proof also
accepts a dominating cached length value. When the cached length and the access
use different loads of one local handle slot, that slot must not escape by
reference or be written anywhere in the function. It deliberately refuses
inclusive comparisons, unrelated or other-buffer bounds, negative starts,
decreasing or non-unit recurrences, and derived indexes. The handle identity is
the same `HandleSource` used for descriptor hoisting, so a length from another
buffer cannot justify removing an access check.

The hoisted `buffer_resolve` calls `__rt_buffer_try_resolve`, which applies the
same registry, activity and generation checks but answers 0 instead of failing.
The resolved access tests the descriptor before its bounds check, so a stale
handle still raises the use-after-free fatal at the access, and a loop that never
runs its body never reports anything. A loop qualifies only when every
instruction in its body is on a default-deny allowlist: buffer element accesses,
packed field reads and writes, local loads, stores to scalar locals, concat
resets, and instructions whose effects only read state or fatal. That last group
includes direct user function and method calls once effect refinement has proven
the callee's whole summary read-only; every other call, and user-code releases,
allocations, warnings, output and throws, disqualify the loop, because each can run user code
(a callee, a destructor, an error handler, an output callback) that frees a buffer
through an alias. The handle must be an SSA value defined outside the loop
or a `load_local` of a slot that nothing in the loop writes and no by-reference
alias reaches. Generators, functions with exception handlers or dynamic `eval`,
and modules that call `pcntl_async_signals()` (whose backend dispatches signal
handlers after every instruction) are skipped.

Loop descriptor hoisting also accepts reviewed box operations whose complete
value graph contains only integers and floats. `buffer_access/numeric.rs` reuses
the shared numeric-domain proof for checked add/subtract/multiply, numeric
increment/decrement, numeric `min()`/`max()` selections, ordered comparisons, scalar casts, boxing and ownership
operations. A boxed local's stores and cleanup qualify only when every writer
is numeric, every read has a dominating initialization, and the slot cannot
escape by reference. Thus `$found++` and `$sum += $b[$i]` can keep one descriptor
outside the loop even when overflow promotes the accumulator to float. Numeric
box allocation does not trigger cycle collection or PHP callbacks, and retiring
a numeric box cannot run a destructor. General EIR effects stay conservative;
unknown tags, object-bearing slots, reference aliases and arbitrary allocations
still fail the buffer-preservation proof. This specialization does not extend
the separate property-read motion or straight-line property-reuse allowlists.
Explicit casts to int or bool qualify only when the operand is already an int.
Float-to-int range checks and NaN-to-bool coercions can run a PHP error handler,
so raw floats and boxed numeric operands keep these casts as barriers.
Implicit truthiness checks of floats, Mixed values and unions are barriers too,
because a NaN-to-bool warning handler can invalidate the buffer between accesses.
Callable effect summaries retain this warning so a non-inlined predicate cannot
hide the same invalidation from its caller's loop.
The numeric-domain analysis caches slot access tables, escape and
dominance information, and definitive failures for each immutable function.
Positive cycle facts become reusable only after the entire query succeeds.

In modules that allow property reuse, buffer acquire/release are no-op word
operations, and plain named reads on `$this` can throw without changing buffers
or running PHP. These operations also preserve descriptor validity. Before
descriptor hoisting, `buffer_property_loops` relocates a stable buffer-property
read from the header or its unconditional body entry into a preheader. A
body-only read gets a taken-only entry behind a duplicate of the scalar loop
condition, preserving zero-trip uninitialized-property behavior. The read keeps
its original instruction id and lexical scope. The ordinary single-read path
rejects conditional reads and faulting prefixes. Calls, object-property writes,
frees and live-out header SSA values prevent property motion.
See `examples/buffer-property-loop/main.php`.

The same body-read optimization handles an invariant object parameter such as
`$table->slots[$i]`, including a read left by an inlined accessor. Borrowed
inliner parameter copies with one dominating store are forwarded to their
original SSA values. An accessor's invariant receiver null check moves behind
the zero-trip guard and retains its original throwing edge and lexical scope.
Object local receivers must use exact borrowed loads, remain unwritten in the
loop, and have no by-reference parameter binding or escaping slot address.

For a checked accessor chain, `guarded_buffer_prefix` clones the first scalar
header and a bounded straight entry prefix through the first invariant buffer
property read. A unique conditional loop-entry edge can be split to create its
preheader. The first checks run only on a taken entry, in their original order;
terminal failure blocks keep the initial operands, owner slots, source spans and
inlined lexical scopes. Invariant object loads, scalar properties and conditions
are cached, while index-dependent checks remain per iteration. Repeated tests of
a cached condition can then fold through `guard_facts`. Calls, object-property
writes, frees and other operations that could invalidate those reads reject the
transformation, as do header SSA values observed after the loop. Zero-trip loops
still execute no accessor checks. See `examples/checked-buffer/main.php`.

A foreign receiver's static object type alone does not prove it non-null:
dynamic calls can supply null, and a property warning can run an error handler.
Such a buffer read qualifies only when a checked access consumes its handle
before any observable operation or branch. Null reads return handle zero, so
the access must fail before execution could continue with a descriptor an error
handler invalidated. When relocating this read, its first checked access and
scalar prefix are copied to the taken-only entry too. This retains the original
warning/fatal order before the header is re-evaluated.
Subsequent iterations use the cached property handle and resolved descriptors.
See `examples/buffer-object-loop/main.php` for direct and inlined entity filters.

Raw packed-record addresses are shared before loop accesses become resolved
forms. This preserves reuse of an address checked before the loop by an
equivalent access in the body, including when its property handle was already
cached outside the loop. Remaining straight-line descriptors are shared after
loop resolution.

A packed element-view local qualifies too. `$p = $points[$i]` stores the record's raw
address, which is neither retained nor released, so the store is on the loop allowlist
like a store of any scalar local. `buffer_access/element_views.rs` then forwards that
address to the reads of the non-escaping view slot in the same block, and the view loop
reaches the instructions of the direct `$points[$i]->x` spelling: one preheader
descriptor, one record address per iteration and no read of the view slot. A view whose
slot a by-reference alias can rewrite keeps its reads.

Inside a rewritten loop, packed `buffer_get_resolved` instructions with the same
descriptor and index compute the same record address, so a dominated access
reuses its dominator's result. Index operands are compared after seeing through
block parameters whose every incoming edge passes the same value, which scalar
promotion leaves at each join. Scalar element reads are not shared: a
`buffer_set_resolved` between them can change the loaded value.

Codegen always tests a resolved descriptor for zero. It omits the descriptor
length load and unsigned comparison only for the true-immediate form. Every
other resolved or unresolved access uses one unsigned `index < length`
comparison; a negative signed index has a large unsigned representation and
therefore reaches the same bounds fatal without a separate signed test.

### Straight-line reuse of buffer property reads

After the loops, `src/ir_passes/buffer_property_reuse.rs` handles the repeated
`$this->slots[$i]` accesses of straight-line code and reads left inside loops
whose property handle could not be hoisted. Each such access
reads the property, calls `__rt_buffer_resolve` and recomputes the record
address. Three rewrites share that work, each only across a clean region: every
instruction on any path from the earliest instruction either access depends on
to the later one must keep buffers, buffer-typed properties and the matched
local slots unchanged. The classifier is default-deny: the loop allowlist minus
every opcode that can run user code (even a call whose effect summary is
read-only, since summaries drop the callee's local effects and matched slots are
not proven free of address escapes), plus
the no-op `acquire` and `release` of a buffer handle and named property reads of
`$this` refined to `reads_heap, may_throw`. Foreign buffer reads also qualify
when their null-warning path immediately reaches the checked access described
above. Inlined scalar `int`, `float` and `bool` object-property reads also qualify:
the splice retains their receiver guard and lexical scope. Other foreign property
reads remain barriers: effect refinement drops their null-receiver warning, which
can run a user error handler and then return.
Modules where a class declares `__get`, or where the eval bridge can declare one,
skip the phase, so no trusted read dispatches to user code. A property store or
`unset` on any object
(another reference may alias the receiver), `buffer_free()`, a call, a release,
an allocation, a warning or output ends the region.

1. A dominated buffer-typed or inlined scalar object `prop_get` of the same property
   on a matching receiver in the same inlined class scope (`Function::inlined_scopes`) is replaced
   by the dominating read. A read that did not throw first
   cannot throw the second time, because nothing changed the property.
2. A dominated packed `buffer_get` of the same property-read handle and a
   matching index reuses the dominating record address.
3. The remaining accesses of one property-read handle that a leading access
   dominates share one `buffer_resolve` inserted right before that leader and
   become `buffer_get_resolved` or `buffer_set_resolved`. A stale handle still
   dies with the use-after-free fatal at the leader.

Receivers and indexes match when they are one SSA value (seen through block
parameters that every edge feeds the same value), equal integer constants, or
loads of one stable slot: a by-value PHP local that only `load_local` and
`store_local` name, which the region does not write. With no user code in the
region, nothing can reach such a slot through a by-reference alias. A buffer
`acquire` left with nothing but its `release` is dropped with it. Local buffer
handles in straight-line code keep their per-access form.

Packed field reads and writes (`prop_get`/`prop_set` on a packed record) also get
their exact effects during effect refinement (`reads_heap` for a read;
`reads_heap`, `writes_heap` and `may_fatal` for a write, which may copy a whole
nested record), count as concat-inert, and consume their operands by value for the
by-reference alias analysis, so the loop index and the locals they store stay in
SSA. Packed field values are excluded from property-read merging: a packed field
write, including a nested-record copy, can change them while preserving the
record address, buffer handle and descriptor. See the
[compilation guide](../compiling/optimization.md#buffer-loops).

## Effect summaries: purity and `may_throw`

The optimizer now maintains a small local effect-analysis layer that sits underneath the pruning and dead-code-elimination passes.

Current coverage includes:

- known pure / non-throwing builtins such as `strlen()`
- registry builtins with argument-sensitive shared effects, such as a typed
  `count(array)` read versus a dynamic `count(mixed)` fallback
- user-defined functions whose bodies are themselves pure / non-throwing
- user-defined static methods with the same conservative summary inference
- instance methods on `$this`, `new Class`, `new self`, `new parent`, and
  `new static`: fixed constructions plus final/private targets stay exact, while
  virtual calls union every concrete override in the checked class hierarchy
- named and literal-dynamic property reads on bounded receivers: untyped slots
  are ordinary reads, typed slots can throw when uninitialized, and property
  hooks or `__get` inherit their callable summaries
- indexed and associative literal reads: a proven-present offset is an ordinary
  read, a proven miss keeps its PHP warning but is not mislabeled catchable, and
  runtime-dependent offsets retain the conservative barrier
- direct closure calls and local closure aliases
- named first-class callables and expr-calls on those callables
- callable aliases that survive merges through:
  - `if` / `else`
  - `try` / `catch` / `finally`
  - `switch`
- callable-producing expressions such as:
  - ternaries
  - `??`
  - `match`
  when every surviving branch agrees on the same callable effect

The AST analysis is intentionally syntax-bounded. After lowering, a second
target-independent fixed point uses checked EIR types and the complete class
table to refine direct calls, virtual calls, and property reads. This gives the
EIR optimizer the same safety distinctions without asking the AST pass to
reconstruct checker state. A runtime `eval` bridge invalidates closed-world
subclass expansion in both layers; exact fixed constructions and statically
bound final/private targets remain eligible for refinement.

### Example

```php
<?php
$f = match ($mode) {
    1 => strlen(...),
    default => strlen(...),
};

try {
    echo $f("abc");
} catch (Exception $e) {
    echo pow(2, 8);
}
```

Because every `match` arm produces the same known pure / non-throwing callable, the optimizer can prove that the `catch` path is dead and avoid emitting the `pow` branch at all.

### Destructor throws

PHP runs `__destruct` implicitly, and a destructor that throws raises a perfectly ordinary
catchable exception. The site that retires the last owner of an object is therefore a throw
site, even though nothing at that site is written as a `throw`. The exception-flow analysis
models those sites so a `catch` that a destructor can actually reach is never pruned.

The model is deliberately bounded and conservative:

- It is **gated on a program-wide destructor summary**. A closed program without a throwing
  destructor keeps that summary empty. Opaque eval and unsummarized destructor declarations
  make it conservative instead of assuming there are no implicit throws.
- The summary is the union of every summarized `__destruct` body, so a destructor that throws
  one exact class still routes through ordinary first-match handler matching: a `catch` for a
  disjoint class is still removed.
- Destructor **enumeration is proven**, not assumed. A `__destruct` supplied by a trait,
  declared without a body, declared inside a conditional branch, or declared inside a closure
  body never reaches the summary collector, so the summary widens to the unknown `Throwable`
  domain instead of silently claiming the program has no destructor throws. A reachable `eval`
  widens it the same way: its source is opaque, so it can define a class with a throwing
  destructor that no AST in the program mentions. That check reads the SOURCE, so a capability
  forced on from the command line with no `eval` call or `'eval'` string anywhere leaves
  nothing to find.
- A `new C()` temporary names an **exact** runtime class, so its own destructor resolves
  through the parent chain precisely, and a subclass source routes the subclass override rather
  than the parent's destructor. `new self()` and `new parent()` are early-bound and stay exact;
  `new static()` is **not**, because late static binding can instantiate a subclass whose
  destructor throws something else. A value of a **declared** type can likewise name a
  subclass, so object, `mixed`, `iterable`, and `callable` positions use the program-wide
  summary. Declared scalar types contribute nothing, which is the precision that keeps
  scalar-returning callees from resurrecting a handler.
- Destroying an object also retires the **instance storage it owns**: declared, inherited,
  and promoted properties, and the container children they hold. "This class declares no
  `__destruct`" is not a proof that its children are quiet, so that term is dropped only when
  the whole layout is provably non-heap scalar. A class with dynamic property storage
  (`#[\AllowDynamicProperties]`, inherited or declared, or eval-visible property storage) has
  no such layout proof at all: an instance can hold an object under a name no declaration
  mentions.
- The attributed sites are: call and constructor operands, a retired call receiver, a discarded
  expression-statement or `echo` value, a retired callable literal, a write that rebinds
  storage (including `unset`), and a callable frame's own scope teardown.
- A **callable literal** written at a call site is created and retired there, so it retires
  what it binds: explicit `use` captures by value and by reference, an arrow function's
  implicit captures (which the AST does not list, so any arrow function is conservative), the
  implicit `$this` a non-static closure written inside a class body binds, and the receiver a
  first-class callable binds. A `(new C())->m(...)` receiver is exact. Nonliteral callees
  retain conservative call summaries, including their possible retirement.
- Borrowed views are not assumed harmless. A variable passed as an argument can become the last
  owned reference as soon as another argument or the callee rebinds its source, and this pass
  has no ownership proof to the contrary, so it uses the gated program-wide summary there.

### The scope-cleanup proof

A callable frame drops its remaining owners when it returns, so by default every callable
summary unions the program-wide destructor summary. That default is sound but coarse: it would
erase all exact-class distinction in any program with two unrelated destructor types, and would
charge a purely scalar helper for a destructor it can never touch.

The summary is therefore omitted for a callable whose frame is **proven** to own nothing
destructible. The proof is deliberately narrow and has two halves, both required:

- *Signature*: every parameter is declared with a non-heap scalar type and passed by value, and
  there is no variadic parameter. An untyped parameter is not proven, because it can hold an
  object.
- *Body*: no statement binds unproven frame storage. Named-local increments are a scalar-only
  exception. Assignments, `list()` unpacking, `foreach`
  loop variables, `global`, `static`, a `catch` variable, `extract()`, `eval()`, and any call
  with an lvalue argument (a possible by-reference out-parameter) all refuse the proof, as does
  any statement or expression form the whitelist has not been taught. Tracking *which* local
  holds what would need a dataflow this AST pass does not have, and getting that wrong would be
  unsound rather than merely imprecise.

Two things are deliberately outside this term. `$this` is not charged to the callee frame: the
receiver is owned by the caller, and a `(new C())->m()` temporary is already attributed to the
call site, so charging it twice would gain nothing and make every instance method unprovable.
And an object's own property storage is retired when the OBJECT is destroyed, not when one of
its methods returns, so it belongs to the exact-class retirement term above rather than here.

The bound is honest rather than complete: a callable containing any rebinding write keeps
unioning the program-wide summary at that write, because rebinding retires whatever the target
previously held and this pass cannot say what that was.

The precision cost is concentrated in programs with possible destructor throws, including
opaque eval or unsummarized declarations. Unproven retirement sites retain the corresponding
handlers.

## Why there are six passes

If elephc removed whole branches before type checking, it could accidentally hide useful diagnostics.

For example, imagine:

```php
<?php
if (false) {
    $x = "hello";
    $x = 123;
}
```

From an optimization point of view that block is dead. From a compiler UX point of view, it may still be valuable for the checker and warning passes to see it before any aggressive pruning happens.

So the current rule is:

- fold obvious pure scalar expressions early
- propagate known scalar locals only after checking
- prune larger dead control-flow only after checking
- normalize the remaining control-flow into simpler equivalent shapes
- run structural dead-code cleanup only after those earlier passes have already simplified the tree
- prune whole declarations only after diagnostics and statement-level DCE have seen the complete program

## Conservatism and side effects

The optimizer is intentionally conservative about what counts as "pure" or "non-throwing".

It now recognizes a useful subset of call expressions precisely, but it still does **not** assume purity for broad dynamic operations such as:

- unknown function or method calls
- runtime-computed method names, mixed receivers, eval-defined classes, and
  instance targets outside the checked closed-world hierarchy
- object creation
- runtime-computed property names when hooks/dynamic storage may intervene, and
  array offsets whose presence cannot be proven
- buffer allocation
- increment/decrement
- `throw`

That conservatism is why the pass is safe to run by default: if an expression could have runtime behavior and elephc cannot prove otherwise with its local summaries, the optimizer prefers to keep it.

### Eval as a dynamic barrier

`eval()` is the strongest AST-level invalidation case. Its argument is evaluated
normally, but the call itself is observable, may warn/throw/fatal, and can read,
write, create, or unset caller-visible variables and dynamic symbols. Constant
propagation therefore returns `Invalidation::All`; effect analysis must never
classify eval as pure, even when its return value is unused.

This remains true for a literal source string during AST optimization. A later
target-independent planner can lower an eligible literal to EIR and omit the
physical interpreter/scope barrier, but the AST optimizer does not speculate
across that boundary. The separation keeps type and propagation facts safe
while still allowing the backend to produce bridge-free native code. See
[Eval Runtime Architecture](eval-runtime.md).

## Pipe operator optimizations

PHP 8.5's pipe operator `|>` is implemented as a dedicated `ExprKind::Pipe`
node rather than a `BinOp`, which lets the optimizer reason about it as a
first-class call site rather than an opaque binary operation. Three layers of
optimization apply, end to end:

### Effect modelling

`ExprKind::Pipe { value, callable }` in `src/optimize/effects.rs` combines
the effects of `value`, the effects of `callable`, and the effects of
*invoking* `callable` via `expr_call_effect`. Because the per-target call
effect already collapses to `Effect::PURE` when the callable is a
first-class callable referencing a pure built-in (`strlen`, `strtoupper`, …),
a pure pipe expression statement is observably dead and the DCE pass
removes it. No extra wrapping with `with_side_effects()` is applied — that
would mask the precise effect of the target and defeat DCE.

### Constant folding for pure pipes

`src/optimize/fold/pipes.rs::try_fold_pure_pipe` is called from
`fold_expr`'s Pipe branch. When the value is a literal scalar (or
literal array, for predicates) and the callable is `FirstClassCallable(
Function(name))` referencing a whitelisted pure built-in, the pipe folds to
a literal at compile time. Examples:

- `"hello" |> strlen(...)` → `5`
- `3.7 |> floor(...)` → `3.0`
- `"hello" |> strtoupper(...) |> strrev(...)` → `"OLLEH"` (each stage
  folds and feeds the next)
- `5 |> is_int(...)` → `true`
- `5 |> gettype(...)` → `"integer"`

The whitelist is intentionally narrow: only built-ins whose Rust
implementation is byte-equivalent to PHP for the literal types we accept.
Non-ASCII strings, `NaN`/infinity floats, and `i64::MIN` for `abs` fall
back to the runtime call so PHP semantics are preserved.

### First-class-callable short-circuit (codegen-side)

Tracked from the optimizer's perspective because the type checker's
`first_class_callable_targets` map is mirrored into the codegen `Context`
and used to bypass the closure wrapper at call sites. `$cb = foo(...)`
followed by `$x |> $cb` lowers to a direct `bl _fn_foo` instead of an
indirect call through the FCC wrapper. The same short-circuit fires for
`$cb(args)` outside the pipe operator — `array_map`, `call_user_func`, or
plain `$cb()` calls all benefit.

`self::method(...)` and `parent::method(...)` are pre-resolved to
`Named(class)` at FCC variable storage time, so the short-circuit applies
to them too. `static::method(...)` keeps its `Static` receiver in storage
and the call site re-uses the caller-scope's `__elephc_fcc_called_class_id`
/ `__elephc_called_class_id` / `__elephc_fcc_this` / `$this` chain — the
exact same chain the closure wrapper would consult, just without the
wrapper trampoline.

### Dead-wrapper stubbing

When a first-class callable is assigned to a local and every read of that
local is short-circuited (the variable never reaches `emit_variable`,
`emit_closure_call`'s fallback path, `call_user_func`, `array_map`,
`Fiber::new`, etc.), the deferred wrapper body is replaced by a tiny
`mov #0; ret` stub. The address load at the assignment site stays
resolvable, the slot still receives a value, and the binary loses the
~50–100 instructions of dead prologue/body/epilogue per uninvoked
wrapper. `Context::mark_fcc_used` is the central hook every "this FCC
value escapes" path calls.

## What the optimizer does not do yet

The current optimizer is still intentionally local. It does not yet implement:

- full fixed-point/basic-block constant propagation across arbitrary loops and general path merges
- object/property facts, nested-array facts, and per-class constructor effect summaries beyond the current array-literal facts and unioned by-ref signatures
- exact exception inference for unresolved/dynamic calls, open instance-dispatch sets, and runtime operand types beyond the current explicit-throw, exact-callable, and statically proven operator cases
- control-flow normalization that reasons across sibling statements (merging adjacent `if` statements on the same pure condition, for instance), which needs the reference-volatility ledger the DCE guard state carries
- backend-specific peephole cleanup
- elimination of the `adrp/add/stur` instruction triple at the FCC assignment site when the wrapper is stubbed (the stub address still gets loaded and stored even though both are dead)

Those remain roadmap items for later optimization work.

Note that **register allocation** is no longer on this list: the EIR backend now
runs a linear-scan register allocator (`src/ir_passes/`), described in
[The IR](the-ir.md). It is a backend pass over EIR rather than an AST-level
optimization, so it lives outside `src/optimize/`.

The allocator admits caller-saved homes only across instructions on a default-deny
clobber allowlist. Packed field reads and concrete integer, float, or boolean
field writes qualify because their lowering touches only the fixed result and
documented scratch registers. A nested packed-record write does not qualify:
its word-copy loop consumes secondary and tertiary scratch registers, and a
`ptr<T>` source first calls the non-null runtime guard. The `false` field payload
check is safe for this purpose because its error branch throws and never returns
to the guarded store.

During EIR lowering, `src/ir_lower/loop_closures/` checks a loop's condition,
update, and complete body before emitting its closure calls. Identity and the
numeric domain are separate proofs. Both apply with EIR optimization enabled or disabled.

The existing direct path in `for` and `while` still requires an invariant local
identity, by-value scalar captures, an exact positional argument list, and a
scalar-or-Mixed signature without references or source variadics. Its arguments are
literals or locals that the condition, update, and body never write, and those
locals must already have physical `I64` or `F64` storage. Declared parameter
types must match without coercion. Nested loops, assignment expressions,
increments, and `continue` paths are part of that identity scan. A type seen on
the first iteration is not proof of a later representation.

A second path can direct-call a known local closure when an argument local is
written. A fixed point over the straight-line condition, body, and update must
show that every argument and the closure result stay in PHP `int|float`. The
seed is the entry slot: logical `int` with `I64` storage, or logical `float`
with `F64` storage. A `Mixed` label is unknown and blocks this path. Checked
integer arithmetic widens the domain to `int|float`; that domain is not an `I64`
proof and does not emit a truncating conversion. The call uses the ordinary
Mixed operand ABI of `Op::Call`, including by-value captures and the usual
owner cleanup. Locals in the proof whose final slot is Mixed are stored and
loaded as Mixed from the first store, so a later float, null sentinel, or
signed zero is not read back through an integer cast. The admission is recorded
per call span. One admitted call does not admit a different call of the same
local. Bindings retained by the numeric proof carry a separate marker, including
during final-storage replay. An unadmitted call on such a binding keeps descriptor
invocation instead of falling back to the unwritten-scalar gate.

Both paths can retain the compiler-generated `func_args::HIDDEN_ARGS_PARAM`
collector used by frame metadata, including eval-originated backtraces. This
parameter does not count toward public arity. Its generated name, physical
parameter position, array representation, and spanless ownership prologue must
match the compiler contract. The collector may only be loaded into its owning
parameter shadow; any other read, write, or escape rejects the target. The
ordinary call binder still creates and passes the array with its normal
ownership. User variadics, argument introspection, and other array values do
not qualify. The collector seeds no numeric fact and does not broaden another
call's admission.

The numeric path requires an untyped Mixed signature, no references, source variadics,
generators, named arguments, spreads, or omitted defaults, and captures that are
absent or by-value int or float. The lowered body must be one block whose
opcodes are in the closed primitive allowlist and have no throw, fatal, or
warning effects. A branch, nested loop, `break`, `continue`, unmodeled
assignment, or expression argument such as `$value + 0` keeps descriptor
invocation. `do/while` does not use this path. Fresh bindings created in a
condition do not bypass the identity gate. Refined call effects do not bypass
the opcode allowlist.

IR-level transformations also no longer live here. The EIR backend runs a
fixed-point pass driver (`src/ir_passes/driver.rs`) after lowering, starting with
identity arithmetic folding (`x + 0`, `x * 1`, `x ^ x`, …) and local peephole
patterns (box/unbox cancellation, scalar load/store forwarding, paired
acquire/release cancellation, string-literal concat folding, redundant
`move`/`borrow` cleanup), then scalar local promotion into SSA values with block
parameters at joins and loop back edges, then immutable concrete numeric-local
classification and integer-sink specialization for checked add/subtract/multiply.
Immutable-load classification also covers concrete float and string locals. It
refines integer loads only in functions with checked integer arithmetic, float
loads only in functions with float arithmetic, and string loads only in functions
with a whitelisted explicit-UTF-8 mbstring call, so identical generic bodies stay
identical for shape merging. It accepts an
unwritten by-value parameter or one entry-block store that dominates every load,
and rejects by-reference aliases, dynamic `eval`, other storage representations,
and any unrecognized slot operation. Those passes make proven-stable integer and
float local loads pure and replace transient boxed Mixed arithmetic with
allocation-free `ichecked_*_to_int` operations only when every use observes an
integer. `IntegerRange` then propagates inclusive signed 64-bit intervals through
constants, branch comparisons, block arguments, masks, shifts, and integer
arithmetic. A `php_rel_cmp` of an integer against a checked `X - c` (`c >= 1`)
leaves the integer at most `PHP_INT_MAX - 1` on the edges where it is below the
bound (`src/ir_passes/integer_range/checked_bound.rs`): the bound overflows only to
a float at or below -2^63, which no converted integer is below. The mirrored
`X + c` bound leaves the integer at least `PHP_INT_MIN + 1` when it is above it.
Nothing tighter is claimed and no edge is pruned. It recognizes constant-step loop-carried parameters in natural loops
and combines their initial value, comparison bound, and update step to constrain
induction variables on the loop body and back edge. Basic recurrence recognition
is shared with canonical loop optimization, which exposes invariant header values,
coalesces counters with identical overflow semantics, and simplifies integer tests.
LICM moves invariant bounds and step materializations from blocks that dominate
every loop latch. Conditional constants stay near varying uses unless they
accompany an invariant computation. LICM also moves a reviewed set of
explicit-UTF-8 mbstring reads — `mb_strlen`, `mb_strwidth`,
`mb_check_encoding`, `mb_substr_count`, `mb_ord`, the position searches, and the
allocation-free length/count variants produced by the length sinks — when their
arguments make them total and deterministic. It requires a literal `UTF-8`
encoding, a literal zero offset where the function validates a range, a
non-empty literal needle or `mb_ord` subject where an empty argument would
throw, and a loop with no other global writer except the concatenation scratch
reset. An owned `mb_substr`/`mb_strcut` result observed only by `strlen` moves
as one group with its length observer and single release, so the loop body reads
only the scalar length and no per-iteration allocation survives. Plain
`substr_count()` joins the same set when both arguments are strings and the
needle is a non-empty literal: it is byte-oriented, cannot raise, and reads no
mbstring state, so the loop-writer restriction does not apply. Its string
argument must consume the loaded local by value; the shared by-reference escape
analysis records `substr_count` as such a value consumer so the local can be
proven immutable and hoisted with the call. An extra
observer keeps the producer and release in the loop. A numeric-entity length call
whose map operand is the literal full decimal packed array
`[0x80, 0x10FFFF, 0, 0x1FFFFF]` moves with the subject and map loads; the proof
follows the load, store, and four array-push chain and rejects any other map. Branch cleanup composes SSA
forwarding arguments and merges single-predecessor loop update blocks. See
[Canonical Loop Optimization](the-ir.md#canonical-loop-optimization).

CFG states store only nonredundant path facts. Immutable scalar literals are read
from their defining instructions, and an absent scalar integer fact denotes the
full signed domain. A full-domain boxed fact remains explicit because it also
proves the integer runtime tag. This avoids copying literal and unconstrained
scalar entries through every edge of large prelude functions.
Fact availability uses an iterative numbering of the existing dominator tree,
so pruning each value at a CFG edge does not walk the full dominator chain.

Boolean casts normalize to `[0, 1]`; sharing the `I64` representation with integers
does not make them identity conversions. Integer-sink specialization and numeric
chain fusion require an actual PHP `int` cast, never a `bool` cast. Loop-invariant
expression analysis uses an iterative postorder walk and caches unknown results
as well as proven intervals, so deep expressions and shared unsupported graphs
do not cause recursive stack growth or exponential reevaluation.

At joins, a fact survives only if every reachable incoming state provides it;
losing a shift bound invalidates any earlier narrow result interval. Unsupported
comparison predicates leave both edges reachable. Induction summaries require
all edges from each latch to the header to agree, including parallel conditional
and switch edges. Boxed result narrowing is validated as one conservative batch
instead of cloning and validating the whole function for each operation.
Direct static-local assignments remain boxed because their emitter does not
rebox scalar values for `Mixed` storage, unlike static-local initialization.
The shared `boxed_narrowing` policy also checks the cast target and storage type:
array casts still require a boxed cell, typed reference stores must retain their
numeric coercions, and static-property, global, and extern stores remain boxed
when the function-local pass cannot establish their complete storage contract.
Scalar casts and representation-polymorphic observations can still narrow.
`PhpRelCmp` retains boxed operands because its lowering requires runtime tags.
Spaceship narrowing is restricted to numeric or runtime-tagged counterparts,
preserving boxed boolean/null truthiness comparisons. Loose equality compares
integer-tagged boxed payloads with scalar integers exactly, without rounding
through double precision before or after specialization.
With `--null-repr=sentinel`, boxed integer results also stay boxed when their
proven interval can contain `PHP_INT_MAX - 1`: narrowing that payload would make
scalar consumers reinterpret an ordinary integer as null. Constant folding applies
the same payload restriction and retains null predicates over ambiguous scalar
sentinel bits. Tagged mode keeps the full integer range available for narrowing;
already-scalar checked integer sinks preserve their existing representation.
Constant folding uses the same consumer policy for both integer and floating-point
results, so a later constant fold cannot bypass a range pass's representation guard.
Block arguments and other terminator uses keep their declared representation;
direct returns can narrow only to the function's exact PHP scalar return type.

Checked add, subtract, and multiply instructions become ordinary scalar EIR only
when the complete operand interval proves that every possible result remains in
the signed 64-bit range. The proof uses wider intermediate arithmetic and fails
closed for unknown values, unsupported CFG shapes, exception handlers, invalid
shifts, or incomplete boxed-value use shapes. Every unproven operation keeps its
checked PHP overflow-to-float path. This pass runs after `CheckedIntSink`, so it
can also remove proven-safe checked integer-sink operations without weakening the
original boxed semantics.

After `IntegerRange`, `CheckedNumericChain` may fuse a left-associated
add/subtract/multiply chain whose `Mixed` intermediates are used only by the next
operation, the final integer cast, and removable `Release` instructions into
`ICheckedNumericChainToInt`; its in-range path stays in i64 registers, while the
first signed overflow promotes the exact accumulator and operand, finishes the
remaining suffix in double, and then uses the existing PHP float-to-int conversion.
The narrowing of a declared `int` local (`TypedLocalCheckedToInt`) is a sink as well;
its fused chain carries the narrowing's `IntBoundary`. A strict one (`strict_types`, or an
`array<int>` element) throws at the first overflow, because add, subtract and multiply keep
a promoted float a float; a coercive one finishes the suffix in double and binds the result
like an `int` parameter, storing it when it fits the int range and throwing otherwise.

Before that range proof, `RawPromotableLoop` copies a straight-line loop whose
accumulators and counters are still mixed only because add, subtract, or multiply may
overflow. The copy keeps those locals in `I64` until a signed overflow, then keeps each
promoted local as a raw float for the rest of the loop. A float is boxed only at the
exit. The original mixed loop remains for a seed that is not an integer.

`LazyBoxedAccumulator` then handles accumulators in loops of any other shape. It keeps a
raw integer companion and a tag next to the mixed local, runs updates and compares on the
companion while every operand is an int, and boxes the value only before something else
reads the local.
Per-block constant folding then collapses
operations whose operands are all compile-time constants (`5 * 5` → `25`,
`0 < 5` → `true`) into a single constant — which, composed with the peephole's
scalar load/store forwarding, propagates constants through EIR value ids and
local slots — then dominance-aware common-subexpression elimination that reuses a
pure computation already available on every path (per-block and cross-block via a
dominator-tree value numbering), then loop-invariant code motion that hoists pure
loop-invariant computations into loop preheaders, followed by CFG-aware dead
instruction elimination for unused pure result-producing EIR instructions, CFG-aware dead
store elimination
for `store_local` writes to scalar PHP local slots that are never read before
being overwritten, branch simplification (constant-condition `cond_br`/`switch`
folding, empty-block jump threading, and unreachable-block neutralization), and
concat scratch-state optimization (`src/ir_passes/concat_reset.rs`), which
removes or coalesces statement-boundary `concat_reset` operations when CFG
dataflow proves `_concat_off` is already at the frame base or post-dominated by
another reset before any scratch allocation, call, output, exception, or `eval`
path can observe it. A post-fixed-point finalizer also inserts a marked one-time
reset in a loop preheader when that lets the clean-state analysis drop a
per-iteration body reset; the mark makes the insertion idempotent. These
are rewrites the AST optimizer cannot express well because they need value
identity, basic blocks, liveness, or dominance; see
[Optimization Passes](the-ir.md#optimization-passes).
