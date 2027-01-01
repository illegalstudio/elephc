---
title: "The Type Checker"
description: "How elephc infers and validates types at compile time."
sidebar:
  order: 5
---

**Source:** `src/types/` — `mod.rs`, `model.rs`, `signatures.rs`, `result.rs`, `schema.rs`, `traits.rs`, `fibers.rs`, `checker/mod.rs`, `checker/driver/`, `checker/builtin_interfaces.rs`, `checker/builtin_iterators.rs`, `checker/builtin_json.rs`, `checker/builtin_spl_exceptions.rs`, `checker/builtin_spl_classes.rs`, `checker/builtin_spl_classes/`, `checker/builtin_class_gate.rs`, `checker/builtin_stdclass.rs`, `checker/builtin_types/`, `checker/builtins/`, `checker/functions.rs`, `checker/functions/`, `checker/inference/`, `checker/mixed_storage_scan.rs`, `checker/binding_decision_ambiguity.rs`, `checker/stmt_check.rs`, `checker/stmt_check/`, `checker/type_compat.rs`, `checker/type_compat/`, `checker/schema/`, `checker/yield_validation/`, `warnings/`

PHP is dynamically typed — variables can change type at runtime. But elephc compiles to native code where every value must have a known size and location. The type checker bridges this gap by **inferring types at compile time**.

## Why type checking matters

The [code generator](the-codegen.md) needs to know types to emit correct assembly:

- An `Int` lives in register `x0` (8 bytes)
- A `Float` lives in register `d0` (8 bytes)
- A `String` lives in `x1` (pointer) + `x2` (length) = 16 bytes

If the code generator doesn't know whether `$x` is an integer or a string, it doesn't know which registers to use, how many bytes to allocate on the stack, or which comparison instruction to emit (`cmp` for integers vs `fcmp` for floats).

## The type system

**File:** `src/types/model.rs`

elephc has a small type system:

```rust
pub enum PhpType {
    Int,
    Float,
    Str,
    Bool,
    False,                         // literal `false` subtype; runtime representation identical to Bool
    Void,                          // null
    Never,                         // marks a function/method that never returns (always throws / exits / loops)
    Iterable,                      // PHP `iterable` pseudo-type (array | Traversable), type-erased
    Mixed,                         // runtime-boxed heterogeneous array / user mixed value
    Array(Box<PhpType>),           // e.g., Array(Int) = int[]
    AssocArray {                    // e.g., AssocArray { key: Str, value: Int }
        key: Box<PhpType>,
        value: Box<PhpType>,
    },
    Buffer(Box<PhpType>),
    Narrow(ScalarWidth),           // storage width of a buffer<T> element only (buffer<i32>, buffer<f32>)
    Callable,                      // closures and function references
    DeclaredCallable,              // a value bound to a declared `callable`, kept as passed
    Object(String),                // class instance, e.g., Object("Point") or Object("App\\Point")
    Packed(String),
    Pointer(Option<String>),       // opaque ptr or pointer tagged with a target type
    Resource(Option<String>),      // generic resource or typed resource such as resource<stream>
    Union(Vec<PhpType>),
    TaggedScalar,                  // codegen-internal inline nullable scalar: {payload, tag} pair
}
```

This is still much smaller than full PHP's runtime type system, but it now includes user-written union and nullable annotations where the language subset supports them. `Union(...)` values are lowered to the same boxed runtime representation used by `Mixed`. `TaggedScalar` is never produced by the checker itself: codegen funnels construct it from `int|null` unions under the tagged null representation (the default; see `--null-repr`), storing the value as an inline two-word `{payload, tag}` pair instead of a heap-boxed cell. The distinction between `Array` (indexed) and `AssocArray` (key-value) is determined at compile time from the literal syntax (`[1, 2]` vs `["a" => 1]`), and heterogeneous payloads in either representation widen to boxed `Mixed` elements.

`Narrow(width)` is the storage width of a `buffer<T>` element declared with a C width name
(`buffer<u8>`, `buffer<i32>`, `buffer<f32>`). It only ever appears inside `Buffer`: every
element read and write uses `storage_value_type()`, the `Int` or `Float` the width reads as, so
no value is typed `Narrow` (the EIR validator rejects one). Packed class fields keep the same
widths in their metadata instead, as `PackedFieldInfo::width` beside the field's `int` or
`float` type, and `PackedClassInfo::align` records the natural C alignment the layout pads to.

`False` is the PHP literal `false` subtype used by false-sentinel declarations such as `int|false` (the shape many builtins like `strpos` return). Its runtime representation is identical to `Bool`, and `bool` accepts a `False` value. Union normalization keeps a distinct `False` member only when the declaration is false-only: a full `bool` member in the same union absorbs it.

`Never` is a return-position-only marker: a function annotated `: never` must always diverge (throw, call `exit()`/`die()`, or loop forever). The type checker rejects any reachable `return value;` from such a function, and the runtime size is zero because the value is never materialized. `: never` is rejected as a parameter or local-variable type — same restriction as `: void`.

`Iterable` represents PHP's `iterable` pseudo-type (`array | Traversable`). It is treated as a type-erased 8-byte raw heap pointer at runtime — the checker accepts `Array`, `AssocArray`, `Iterator` objects, and `IteratorAggregate` objects for parameters declared `iterable`, and `foreach` over an `iterable` local types both `$key` and `$value` as `Mixed`. Direct operations on iterable values (`foreach`, `echo`, `gettype()`, `var_dump()`, `===`, scalar casts, `is_iterable()`) dispatch through the `__rt_heap_kind` runtime helper. Indexed-array iterables use the value-type tag stored in the array header to box loop values as `Mixed`; associative iterables reuse the hash iterator payload tag; object-backed iterables branch through interface metadata and then use the `Iterator` method dispatch path.

`Callable` is used for anonymous functions (closures), arrow functions, and first-class callables. Closure and first-class callable values are stored as one 8-byte descriptor pointer. The descriptor carries the callable kind, native entry ABI slot, optional PHP-visible name, signature/environment/invocation metadata, and an optional generated invoker slot. Dynamic-call builtins reuse that metadata and generated wrapper cases to invoke runtime-selected user functions, supported builtin string callbacks, public static-method strings, callable arrays, and invokable objects.

`DeclaredCallable` is the type of a parameter, variadic element or return value declared `callable` (alone or in a union such as `?callable`). PHP treats `callable` as a constraint, not a conversion, so the value keeps what the caller passed: a function-name string, a `"Class::method"` string, a callable array, an invokable object or a Closure. It is stored as a boxed `Mixed` cell, never as a descriptor pointer, and `erase_declared_callable()` turns it into `Mixed` before codegen, so the backend only ever sees `Mixed`. The checker still treats it as callable (`is_callable_like()`, `declares_callable()`): invoking it, piping into it, `bindTo()`/`call()` and callable-signature results keep working. EIR lowering builds a `Callable` descriptor only where the value is invoked or handed to a descriptor-typed slot, through `Op::NormalizeCallable` (`src/ir_lower/expr/declared_callables.rs`). Entry, variadic-element and return guards (`src/ir_lower/expr/enum_argument_guards.rs`) raise PHP's catchable `must be of type callable` `TypeError` at run time for a value `is_callable()` refuses.

Because the value stays a string, invoking a runtime name resolves it at run time. To keep binaries small, the dispatch for a declared callable only covers the program's own functions, its static methods and the builtin names written as literals where a declared callable keeps the string. The checker records those literals in `CheckResult::declared_callable_names` (`src/types/checker/functions/param_binding.rs`): a direct literal argument (positional or named, including each arm of a `?:`, `??` or `match`) is resolved like a first-class callable, so an unknown name is a compile error, and it requires the builtin's link libraries. Strings inside a spread or a spread projection may be ordinary text for another parameter, so they are only possible callables: they are recorded when the builtin's wrapper needs no library and no prelude helper, and nothing is rejected. A builtin whose wrapper calls XML or GMP prelude helpers is handled before name resolution too: `prelude_prune::callable_slots` finds literals (including literal concatenations and conditional arms) bound to the `callable` parameters of a callee named before types (a function, a method or constructor, a first-class callable of one, a fresh object's `__invoke`) or returned through `: callable`, and the XML and GMP prelude detectors treat them as calls; a call through a variable injects nothing, because its arguments may be ordinary text; reachability then roots the helpers of every recorded name.

`Object(String)` represents a class instance. The string carries the canonical class name after name resolution (for example `"Point"` or `"App\\Point"`). Objects are heap-allocated pointers (8 bytes on the stack).

`Pointer(Option<String>)` represents a raw 64-bit address. `Pointer(None)` is an opaque pointer, while `Pointer(Some("Point"))` is a pointer tagged with a checked pointee type. The tag affects static checking, but the runtime value is still just a native address. A target tag can name a class, a C width, or a nested pointer such as `ptr<App\\Node>`. C widths use a reserved internal prefix so they cannot collide with a class of the same name; `PhpType` display removes that prefix. Class-name consumers must unwrap nested targets using `names::pointer_target_leaf` or `pointer_target_leaf_name`.

`Resource(Option<String>)` represents PHP resource handles. `Resource(None)` is a generic resource, while `Resource(Some("stream"))` is the stream-handle shape used by successful `fopen()` calls and the `STDIN` / `STDOUT` / `STDERR` constants. Resource values are stored as one 8-byte native payload in codegen, but the type checker keeps them distinct from integers so stream built-ins can reject plain numeric descriptors.

## Generic specialization

`src/generics.rs::monomorphize()` drives checking to a fixed point: each round
collects requested function, class, constructor, and method instantiations,
substitutes their concrete types, splices declarations into the AST, and checks
again. Generic traits are instantiated before trait flattening. Templates are
removed before downstream optimization and EIR lowering, which receive ordinary
concrete declarations such as `Box<int>` and `identity<int>`.

Generated class, interface, and trait declarations precede executable statements.
This keeps specializations available when the program ends with a terminating
statement, including the `exit()` appended by the native test driver. A generic
class reached only from a test method uses the same specialization path as an
ordinary program.

Included generic functions retain their runtime include dispatch. The checker binds the
public template at each call and specializes every possible include variant before
comparing their concrete signatures. Variants must declare matching type parameter
contracts, including bounds and defaults; parameter names may differ. After the fixed
point, each public specialization has its own dispatcher and activation marks at the
original include positions. This also applies to functions declared in files required
by `elephc test`.
The rewrite updates both the AST and the checker's retained class and enum method
bodies, including flattened trait methods, because EIR lowers those retained copies.

The checker validates bounds and variance, and records resolved call, construction,
and method sites in `CheckResult`. Site keys include the enclosing body scope and
source span, so one template coordinate can select different instantiations.
A `new` written in a parameter default has no checker site: the declaration validates the
default syntactically and a call that omits the argument checks it in the caller's scope. The
class-instantiating pass therefore resolves it itself, through the walker's
`enter_param_default`/`transform_constructed_class` hooks, to the instantiation the parameter's
rewritten type names, or else to the template's bare reading.

Once the fixed point settles, `generics::php_names` gives every instantiation of a PHPDoc
class or constructor template its template's written name as `ClassInfo::php_name`. The
compiled name stays the class identity everywhere in the compiler; the runtime class-name table
(`_class_name_entries`) and materialized `::class` strings use the PHP name, and the one
instantiation marked `owns_php_name` (the bare reading, or else a sole instantiation) also
answers `_classes_by_name` lookups and `class_exists()` for it.
Typed arrays retain their declared element or key/value storage, and callable
signatures carry inference information while keeping ordinary descriptor storage.

Native storage widths remain in generic bindings and specialization identities.
`generics::substitute_value_type()` maps a bound width to its PHP scalar carrier
only when materializing a value annotation. The AST walker's `transform_value_type`
hook covers parameters, returns, ordinary members, locals, and closure signatures;
buffer allocation elements, nested buffer types, class arguments, and type defaults
retain raw substitution. Checker-created signatures use the same value helper as
the spliced AST, so `T = u32` yields an `int` method ABI over `buffer<u32>` storage.
Concrete bindings recurse through PHP value wrappers before their annotations resolve;
widths nested inside `buffer<T>` or class arguments remain storage identities. Bounds
check the same PHP carriers. Written generic call suffixes resolve in caller scope and
participate in the shared AST type walk. Parser-owned suffixes retain all explicit
root qualifiers until resolution; no-op type walks preserve their original spelling.
Resolved suffixes then use canonical specialization names. Rooted width-named classes retain that marker
through binding adaptation and name decoding, so they cannot be confused with bare
storage widths. The dispatch stability proof treats native width slots as scalars,
allowing final accessors to inline without permitting width arguments to widen.

Supported PHPDoc templates are applied per physical file after the strict-PHP
audit. They affect type checking and specialization in both modes; strict mode
rejects the native generic syntax. See [Generics](../beyond-php/generics.md) for
bounds, defaults, variance, runtime class identities, and current limitations.

## How inference works

The type checker walks the AST top-down, maintaining a **type environment** — a `HashMap<String, PhpType>` that maps variable names to their types. It also tracks a **constants map** — a `HashMap<String, PhpType>` that records the type of each user-defined constant (declared via `const` or `define()`).

### Assignments create types

```php
$x = 42;          // $x: Int (inferred from the literal)
$name = "Alice";   // $name: Str
$pi = 3.14;       // $pi: Float
$ok = true;       // $ok: Bool
$nothing = null;   // $nothing: Void
```

The first assignment determines a variable's type. After that, reassignment is only allowed to the same type (with some exceptions, below) — for a **declared** type (a typed local, a type-hinted parameter, a class property) this is enforced strictly in every mode. For an **untyped** local, an incompatible reassignment is instead a warning by default; see [Local retyping and strict locals mode](#local-retyping-and-strict-locals-mode).

### Type compatibility rules

| From | To | Allowed? |
|---|---|---|
| `Int` | `Int` | Yes |
| `Int` | `Float` | Yes (numeric types are interchangeable) |
| `Int` | `Bool` | Yes (numeric/bool interchangeable) |
| `Int` | `Str` | **No** for a declared type — compile error. For an untyped LOCAL the default is a warning plus a fresh re-binding, and `--strict-locals` makes it the error (see [Local retyping and strict locals mode](#local-retyping-and-strict-locals-mode)) |
| `False` | `Bool` | Yes (literal `false` is a subtype of `bool`) |
| `Void` | anything | Yes (null can become any type) |
| anything | `Void` | Yes (any variable can become null) |
| `Array(T)` | `Array(U)` | Yes, if `T` and `U` merge; heterogeneous indexed values widen to `Array(Mixed)` |
| `AssocArray(_, T)` | `AssocArray(_, U)` | Yes, if `T` and `U` merge; heterogeneous values widen to `Mixed` |
| `Pointer(None)` | `Pointer(Some("T"))` | Yes (merged to the more specific pointer tag) |
| `Pointer(Some("A"))` | `Pointer(Some("B"))` | Yes, but merged to opaque `Pointer(None)` if tags differ |
| `Pointer(*)` | `Int` / `Str` / `Array` | **No** — compile error |
| `Resource(None)` | `Resource(Some("stream"))` (or vice versa) | Yes (generic resource accepts typed resources) |
| `Resource(Some("stream"))` | `Int` | **No** — stream handles are not plain numeric descriptors |
| `Array(_)` / `AssocArray(_, _)` / object implementing `Iterator` or `IteratorAggregate` | `Iterable` parameter | Yes (PHP `iterable` accepts arrays and Traversable objects at the call boundary) |

Declared boundaries are looser than plain reassignment. A `Mixed` value is accepted where a declared parameter, return, or property expects a plain `Int`, `Float`, `Bool`, or `Str` (PHP's coercive mode): the checker lets it through and codegen inserts the runtime unboxing/narrowing conversion. Union values are accepted member-wise — every member of the actual union must be accepted by some member of the expected type.

### Local retyping and strict locals mode

**Files:** `checker/mod.rs` (`local_binding_is_killable`, per-body eligibility state), `checker/stmt_check/assignments/locals.rs` (`merge_local_assignment_type`), `checker/mixed_storage_scan.rs` (`run_mixed_storage_scan`), `checker/inference/expr/effects.rs` (the `unset()` kill), `checker/binding_decision_ambiguity.rs` (span-collision guard)

A **declared** type — a typed local (`int $x = 5;`), a type-hinted parameter, or a class property — always enforces the type-compatibility table above strictly, in every mode: retyping one is a compile error.

For an **untyped** local, DEFAULT (permissive) mode instead allows a local to change type in three shapes that would otherwise be this same error. All three exclude a name that is reference-aliased (no `=&` target or source, no `use (&$x)` capture, no by-reference parameter including a variadic `&...$xs` tail, and neither name a by-reference `foreach` touches — `foreach ($arr as &$v)` permanently aliases BOTH `$arr`, the container the loop holds references into, and `$v`, which is itself one of those references, since PHP leaves it bound to the last element after the loop and lowering ref-binds its slot for the rest of the body), and a name this body binds with `global`, a `static` name, or a superglobal/seeded name, since this body does not own their storage.

One reference-bound name is the deliberate exception to that exclusion: a local a `?int &$v` call promoted to the parameter's inline tagged cell (see the by-reference storage rules below) may still be re-bound to a FRESH slot when a later statement-form store needs another storage class. The tagged cell cannot widen in place — the callee already wrote 16 bytes through its address — so `Checker::tagged_reference_local_is_rebindable` admits exactly the frame-private names (no `=&` alias, no by-reference capture, not a `global`/`static`/declared local or parameter, conditional depth 0, no `eval` in the body) and `merge_local_assignment_type` records the retype site in `local_retype_sites` for lowering to mint the fresh slot there. Every other reference-bound name keeps the exclusion above, a store at conditional depth keeps the refusal, and an expression-form store through the promoted name is refused in lowering.

Call arguments are the fourth aliasing source, and it is wider than a declared `&$p`. Where the checker resolves the callee's signature it records an alias per parameter, at the by-ref slots alone (`Checker::record_reference_alias_root`). Where it CANNOT — a variable function, a signatureless `callable`, a dynamically named method, a runtime-selected `call_user_func` target, a pipe target that resolves to no name — `Checker::record_unresolved_callee_argument_aliases` records EVERY argument as aliased, by value included: an unknown callee may bind one by reference, and that reference outlives the call, so ending or re-binding the local would abandon storage the callee still points into. Losing eligibility costs nothing but the feature — the kill degrades to the pre-feature null store, the retype to the pre-feature error.

Shapes 1 and 2 — the ones that END a binding — are additionally gated by `Checker::local_binding_is_killable`: the local's CURRENT binding must have been created by a statement that itself sits at conditional depth 0 (not inside an `if`/loop/`try`/`switch`/…) — which can be anywhere in the body, not only its first statement — and the `unset`/reassignment must itself sit at conditional depth 0 too, so the store that replaces the binding definitely runs.

A `for` initializer counts as a statement at the depth of the `for` itself. `check_stmt` opens one conditional scope for the whole loop, but the initializer runs exactly once, unconditionally, whenever the statement does, so the `For` arm checks it with the depth lowered back (and `mixed_storage_scan` mirrors that): `for ($i = 0; …)` binds `$i` exactly like `$i = 0;` written before the loop, and a later straight-line `unset($i)` or `$i = "done";` ends that binding instead of failing. The condition and the update repeat with the body and stay at the body's depth.

`require_once`'d top-level code never satisfies that: its include guard lowers to a runtime branch, so every TOP-LEVEL statement of the included file sits at depth ≥ 1. That covers the included file's TOP-LEVEL statements ONLY: `enter_local_binding_scope` resets the depth counter per body, so a function/method/closure declared in the same file starts its own locals at depth 0 and both shapes apply to them as usual. Plain `require` splices the file in unguarded, so even its top-level statements behave like inline code.

Shape 1 has one further top-level exclusion of its own, `Checker::program_global_names`: inside main, a name declared `global` by any function-like STATEMENT body of the program lives in a `_eir_global_*` symbol other bodies reach by name, so `unset` keeps the binding there and is a plain typing no-op. That set is `crate::global_decls::collect_global_var_names`, the ONE walk EIR lowering reads as well, and it descends into statement bodies only: a `global` written inside a closure body, an assignment prelude, or an enum method is invisible to the veto and to lowering alike — a deliberate blind spot shared by both sides, tracked upstream, with both directions of widening it measured and rejected (see the module preamble for the measurements). Shape 2 is deliberately NOT gated by that list — the retype through such a name lowers correctly today, and vetoing it would reject working code.

`local_binding_is_killable` also answers `false` for EVERY name in a body that calls `eval()` anywhere — the eval scope reaches caller locals by name, while ending a binding hands the name a different frame slot — which is why `unset` is a plain typing no-op in such a body and an incompatible reassignment there is the hard error in both modes. Shape 3 is gated by neither rule: it never ends a binding (see its own paragraph below), and requiring depth 0 would exclude its flagship `if`/`else` example, whose two assignments are both inside branches.

1. **`unset()` kill.** `unset($a)` on an eligible binding removes `$a` from the type environment entirely. A later READ is `Undefined variable: $a`; a later assignment binds `$a` fresh, at any type, with no warning. This kill is **not gated by `strict_locals`** — `unset` behaves identically in both modes, because dropping a binding is always sound where the eligibility test holds.
2. **Straight-line retype.** A plain statement-form reassignment (`$a = 0; $a = "ciao";`) — including a compound form the parser desugars to a plain assignment, such as `$x = 1; $x .= "a";` — re-binds the name to a fresh binding of the new type and pushes this warning instead of failing:
   ```text
   $a changes type from int to string; the previous value is discarded (compile with --strict-locals to make this an error)
   ```
   Only STATEMENT-form assignments are eligible; an expression-form assignment (`$b = ($a = "s");`) keeps the hard error, because its result has no single well-defined type to hand the enclosing expression.
3. **Branch-divergent assignment (boxed `Mixed` storage).** `run_mixed_storage_scan` runs a purely SYNTACTIC pre-scan of a body BEFORE it is type-checked, looking for a local whose statement-form assignments cannot all merge — the shape of `if (…) { $a = 0; } else { $a = "ciao"; }`, a single-branch retype of an outer binding, or a heterogeneous loop-carried local. A marked name binds `PhpType::Mixed` on EVERY assignment path, not just at its first store: `merge_local_assignment_type` consults the mark before it looks at the environment at all, so neither the retype hook nor the hard error ever fires for it. Re-asserting the mark at each store is what makes it dominate flow NARROWING — a guarded branch writes the narrowed type straight into the shared environment, and a first-store-only consult let `if (…) { $a = 1; } else { $a = "s"; } if (is_int($a)) { $a = "z"; }` reach the merge bound `int` and fail with the hard error in both modes. EIR lowering gives the name boxed frame storage for the whole body — every later read dispatches on the boxed value instead of using a plain register/stack slot. One warning is pushed per marked name:
   ```text
   $a is assigned incompatible types (int and string); it is compiled as boxed mixed storage (compile with --strict-locals to make this an error)
   ```
   The pre-scan only trusts evidence it can type EXACTLY from an expression's shape alone: a literal, a scalar cast (not `(array)`, whose element type is not knowable syntactically), or a `.` string concatenation (which always yields `Str` regardless of its operands). Any OTHER write to the name anywhere in the body — a plain variable or call-result value, `++`/`--`, a `foreach`/`list()` target, an `unset()` mention, `=&`, `global`, or `static` — disqualifies the whole name from marking, and the pair falls back to the hard error. An assignment inside a branch guarded by a NON-NEGATED type test on the name itself (`if (is_string($a)) { $a = "x"; }`) is skipped rather than counted: the guard established the type the assignment writes, so it is not evidence of divergence.

   PASSING the name to a call disqualifies it too, on a rule stricter than the one shapes 1 and 2 use, because this scan runs BEFORE the body is type-checked and holds nothing but `checker.fn_decls` and the builtin registry — both keyed by NAME. `callee_may_bind_arguments_by_ref` can therefore only answer for a `FunctionCall` (and for the `FirstClassCallable(Function(name))` class of `Pipe` target), and answers `true` for a name it fails to resolve. Every other call shape — `MethodCall`, `NullsafeMethodCall`, `NullsafeDynamicMethodCall`, `StaticMethodCall`, `NewObject`, `NewScopedObject`, `NewDynamic`, `NewDynamicObject`, `ClosureCall`, `ExprCall` — routes straight to `disqualify_call_arguments`, which disqualifies the root local behind EVERY argument, by-value ones included. So `$c->m($a)` with an ordinary `m(mixed $v)` costs a branch-divergent `$a` its mark and leaves it on the hard error, where the identical `f($a)` keeps it. The asymmetry is deliberate: over-disqualifying only withholds a mark, while under-disqualifying would box a local a reference still reaches.

   A PARAMETER is never marked (it is already bound when the body starts, at a type the frame's ABI fixed), but a by-value closure CAPTURE — the other pre-bound shape — is: suppressing its mark strands the value the capture owns. Its warning is withheld when replaying the name's assignments from the capture's INCOMING type merges cleanly, because the advice to compile with `--strict-locals` would be false there; the mark and its boxed store sites stay either way.

**Regex capture outputs.** A local written by `preg_match()` / `preg_match_all()` is recorded in `Checker::regex_output_locals` with the statement list the call ran in (`current_statement_block`, a fresh number for every nested list `check_body_flow` walks). EIR lowering keeps such an output in a typed array slot, so the checker follows it more closely than other array locals. `capture_output_type()` in `src/builtins/system/preg_match.rs` picks the slot type from the call's source arguments alone, and EIR lowering and the backend read the same answer: `preg_match()` writes the boxed `array<mixed>` when `$flags` or `$offset` is passed, and also when `$matches` is captured from a pattern that may report a `(*MARK:name)` (anything but a string literal without `(*`), because a marked match returns hash storage with a `MARK` key and only boxed-array consumers dispatch on the heap kind; otherwise it writes `array<string>`. An `if` statement snapshots its type on entry and restores it before each sibling arm (`snapshot_conditional_flow_inputs`), so a rebind in one arm does not widen what the `else` sees. The typed `array<array<string>>` capture can also still be rebound the way the `array<mixed>` output it replaced could: when the ordinary merge fails, `merge_local_assignment_type` keeps `array<mixed>` for another array stored by a statement of the capture's own statement list, and binds `mixed` for anything else. An assignment inside an expression always takes the `mixed` side, because a loop condition is inferred under the number of the list the loop stands in and may not run at all. A store that makes the output `mixed` is filed in `mixed_storage_store_sites` and in `regex_output_rebind_sites`, which becomes `CheckResult::branch_boxed_store_sites`. The site has two readers. Lowering boxes the value there, in statement and expression form. DCE gives no tail to a branch statement that contains such a site, because the path that skips the store still holds the capture array, and a tail checked against `mixed` cannot always be lowered for that array.

**Storage-only numeric re-bind.** A COMPATIBLE statement-form reassignment can also end a binding, silently and for storage alone. A frame slot is typed by everything ever stored into it, so `for ($i = $n - 1; …; $i--)` after `for ($i = 0; $i < $n; $i++)` used to widen the one slot both loops shared to boxed `Mixed` (a checked `int - int` is `mixed` until proven), and the first loop, whose own updates are provably integer, ran boxed too. `merge_local_assignment_type` therefore records the assignment in `local_retype_sites` when `splits_numeric_binding` holds: both the binding's type and the assigned type are numeric (`int`, `float`, the `int|float` an increment leaves, or `mixed`), they differ, and the assigned value cannot borrow the old binding's cell (a raw `int`/`float`, or a fresh arithmetic result), because the re-bind releases the old occupant before the store retains the new value. Eligibility is shape 2's (`local_binding_is_killable`, statement form, a span that names a node), plus the program-global veto, and parameters are excluded (`Checker::local_parameter_names`): backtrace frames read a parameter's current argument value from the first slot of its name. Unlike shape 2 nothing typing-visible changes: the environment still takes the MERGED type and no warning is filed, so `--strict-locals` does not affect it. EIR lowering re-binds the slot at the same `rebind_local_for_retype` point; it skips the `zero_local_slot` a numeric slot does not need (raw scalar storage, or a boxed slot `release_local_slot` just cleared), and `checked_int_sink` accepts a retirement no later access can reach, so the old binding can still narrow to a raw integer. `get_defined_vars()` orders a name by the first slot that ever carried it, so this re-bind, like a retype or an `unset` kill, leaves the variable at the position PHP keeps for it.

`--strict-locals` turns shapes 2 and 3 back into the hard error:

```text
Type error: cannot reassign $a from int to string
```

Shape 1 (`unset()` kill) is unaffected in either mode.

Every parsed file instance (each include execution and each autoloaded class file) lexes with its own source identity packed into its spans (see [the lexer](the-lexer.md)), so two statements at the same line and column of DIFFERENT files are distinct decision keys. A key can still name more than one node of one parsed source, and when such a collision lands on a retype/kill/mixed-storage decision, `binding_decision_ambiguity.rs` rejects it with `Cannot re-bind $a here: …` instead of silently mis-lowering one of the two sites. It also checks the mixed-storage keys a later scan REMOVED (`retired_mixed_storage_store_sites`): a re-decision drops the decisions filed against the sites it is about to re-decide, matching by `(span, name)`, so one body's scan can strip another body's decision and leave nothing behind to reject. The kill and retype maps are deliberately not given the same treatment: a stripped decision there falls back to the pre-feature lowering path, which is correct, whereas a stripped mixed-storage decision removes the name from `CheckResult::mixed_storage_local_names()` while the checker still types the local `Mixed`.

Nested numeric locals can also split at the starts found by
`src/types/checker/numeric_regions.rs`. This syntactic scan requires every use of a
name to lie inside a maximal initialized region: a `for` initializer through its
loop exit, or an assignment through the end of its statement list. A read before
an initializer or after its region vetoes that name. Incoming names, captures,
possible reference arguments and scope-observing constructs are excluded. Every
assignment must remain numeric. Checked arithmetic can depend on other region
locals; a later nonnumeric writer retracts the complete transitive dependency
graph of region decisions. `numeric_region_retypes` records decisions justified only
by this scan, so retraction preserves independently valid straight-line numeric
splits. The original assignment spans enter `local_retype_sites`, so
existing ambiguity and AST-duplication guards apply to these decisions too.

`eval()`'d code — whether interpreted by the optional Magician bridge or AOT-lowered from a literal fragment into an EIR scope function — reads and writes its locals through a boxed `Mixed` scope cell rather than a compiled, typed frame slot (see [eval() scope behavior](../php/eval.md#scope-behavior)), so it was never subject to this rule to begin with: `--strict-locals` has no effect inside `eval()` fragments. The body that CALLS `eval()` is the reverse case: because the scope cell is addressed by NAME, shapes 1 and 2 would hand the fragment a slot the rest of the body no longer uses, so `mixed_storage_scan` records a per-body "contains eval" flag (`Checker::body_contains_eval`) and `local_binding_is_killable` refuses both there — body-scoped rather than point-in-time, since `eval_barrier_active` only rises once the walk has PASSED an `eval` and the hazard includes an `eval` below the site. See [`--strict-locals`](../compiling/cli-reference.md#strict-locals-mode) for the CLI flag.

### Per-file `strict_types`

`declare(strict_types=1)` is scoped to one physical file, but the checker only ever sees the single flat program the resolver produces after include/autoload merging, and `Span` carries no file identity. The flag therefore rides on the AST: the parser records the directive on its per-file source profile (`crate::source`), `Stmt::strict_types` inherits it at construction alongside `Stmt::source_mode`, and every statement-rewriting pass re-installs the whole `SourceProfile` — which is why `with_parse_mode`/`scoped_parse_mode` take the profile rather than the mode alone.

`Checker::check_stmt` installs `Stmt::strict_types` on `Checker::strict_types` and restores the outer value afterwards, so the setting always reflects the file the *call site* was written in — matching PHP, where a strict file calling into a coercive one is strict and a coercive file calling a function declared in a strict one is not. `Checker::require_strict_types_param_binding` then runs *before* `types_compatible`, because the widenings PHP drops in strict mode (`bool`→`int`, `int`→`bool`, …) are ones `types_compatible` accepts on its own. `Checker::with_internal_callback_binding` suspends the flag while validating a callback that an internal function invokes (`array_map`, `usort`, …), which PHP calls from an engine frame that never carries the directive.

None of this is affected by the permissive local retyping described in [Local retyping and strict locals mode](#local-retyping-and-strict-locals-mode) above: a **declared** type stays strict regardless of `strict_types` or `--strict-locals`.

```php
int $x = 42;
$x = "hello";  // ← Type error: cannot reassign $x from int to string (declared type, strict in every mode)
```

This is intentional — it lets the compiler know exactly what a declared `$x` is at every point, without needing runtime type tags.

### Runtime-checked class and array parameters

**Files:** `src/types/object_boundary.rs`, `src/types/param_binding.rs`, `src/ir_lower/object_boundary_checks.rs`, `src/ir_lower/expr/call_arg_coercion.rs`

`types_compatible` refuses a `mixed` argument at every non-scalar declaration, because the static rules cannot prove what the box holds. PHP decides that binding when the call runs, so `classify_param_binding` answers `ParamBinding::ObjectGuard` when `runtime_param_boundary` finds a boundary the lowering can test: a class, an interface, `object`, a nullable or union of those (`declared_object_boundary`), and, for a by-value parameter only, PHP's `array` contract alone or in such a union (`declared_param_boundary`, with `ObjectBoundary::array` set). A user-written `array` hint is the boxed union of the packed and hash representations, so the callee slot already holds the caller's box and the check needs no storage rewrite. A compiler-synthesized `array` hint is the raw `Array(Mixed)` representation and is not a boundary.

The checker accepts the binding (`require_bound_param_arg_type`); EIR lowering emits the test at the call site through `guard_runtime_object_value` (an `Array` type predicate, then the null and `instanceof` tests of the class members) with a cold block that throws PHP's `TypeError`. The same boundary drives the deferred checks that keep PHP's evaluate-all-arguments-then-check order and the element checks of unpacked arguments. The optimizer learns about the check in two ways: `optimize::exception_flow::declared_entry_check` treats every call into a class-like parameter as able to throw unless its arguments are fresh objects, while an `array` parameter, which a statically typed array always satisfies, is reported argument by argument: `require_strict_types_param_binding` records the `mixed` argument (or the spread that may supply it) in `CheckResult::scalar_guard_arg_sites`, the set that already keeps a runtime-checked scalar binding `may_throw`. Returns and typed properties use `declared_object_boundary` only: an `array` return or property still refuses `mixed`.

Which callee gets which rules is `CalleeParamBinding` in `src/types/checker/functions/call_validation.rs`. A callee declared in user source is `Coercive`: every rewrite `lower_args_with_signature` performs is available. A method of a compiler-injected class (`Exception`, SPL, reflection) is `InjectedClass`: several of those lower through bespoke emitters that read an operand in its declared storage, so the checker accepts a `mixed` argument only where it reaches the callee in storage a typed argument already uses. That is an already boxed class-like parameter (`?Throwable $previous`), where the slot holds the same box, and the generic `array` parameter (raw `array<mixed>`, as in `ArrayIterator::__construct`): a declared `array` argument is already unboxed into it by `unbox_array_param_storage`, and `guard_unproven_array_argument` runs the array test first for an operand that is not proven to be one. A raw `Object` parameter of an injected class stays on the strict rules, because accepting it would need an unbox the bespoke emitters do not all perform. A name that is not a registered class (an interface) is `Strict`: its call names no single callee whose lowering the checker could rely on. A user method PHP selects from the receiver's runtime class (`$o->m()`, `static::m()`) is `CoerciveLateBound` when a class below the receiver has its own implementation: it is `Coercive`, except that a runtime-typed argument is refused at an `array` parameter, because the caller-side check reads the static signature while the selected override may declare a wider parameter. Calls bound without virtual dispatch (`new C(...)`, `parent::m()`, `self::m()`, `C::m()`) keep the full `Coercive` rules; lowering marks them with `GuardDispatch::Exact` so their scalar checks survive an override as well.

## Statement checks

Statement checking validates control-flow constraints that are not expression
types. `foreach` accepts indexed arrays, associative arrays, values typed
`Iterable`, and objects/interfaces that implement `Iterator` or
`IteratorAggregate`. Indexed and associative array loops bind key/value
variables to inferred element/key types; `Iterable` and object-backed iterator
loops bind them as `Mixed` because concrete payload tags are discovered at
runtime. `break` and `continue` track the active loop/switch target depth, so
`break 2;` is accepted only when two enclosing break/continue targets exist in
the current function or closure body. Function, method, and closure bodies reset
that depth so an inner declaration cannot target an outer loop. `finally` bodies
also record the target depth at entry: `break` or `continue` may target
loops/switches created inside that `finally`, but jumping out of a `finally`
block is rejected to match PHP.

### Loop-carried storage contracts

**File:** `src/types/checker/loop_storage.rs`

A loop body is checked **once**, with the environment as it stands at loop
entry. That is fine for a local the body only reads, and wrong for one the body
rebinds: the back edge carries the new value back to the top, so the second
iteration starts holding something the first iteration's types never described.

`analyze_loop_storage()` runs before the body is checked and closes that
gap. It collects every value assignment and every array write in the body (plus
the `for` update clause), then replays them against a copy of the entry
environment until the types stop changing — a fixed point, so a promotion can
cascade through intermediate locals and through later iterations. The result is
a list of *storage contracts*: the representation each affected local must have
for the whole loop. `stabilize_loop_storage()` installs them into the
environment, and EIR lowering consumes the recorded contract instead of
re-inferring, which keeps non-literal right-hand sides aligned across the two
layers.

Only locals that need an up-front representation are reported. Three entry shapes
qualify:

- **Array locals** whose stable form needs boxed payloads (`array<int>` that
  also receives a string becomes `array<mixed>`), or a boxed whole value when
  the container kind itself varies across the body.
- **Null locals** — a local that enters holding `null` and is assigned something
  else inside the body becomes boxed `Mixed`.
- **Tagged nullable integers** whose loop writes can produce a float or boxed value
  need a boxed contract. Externally shared tagged references retain their fixed layout.

The null contract is boxed `Mixed` rather than the fixed point's own join. The
join of `null` and `int` is already `Mixed`, but the join of `null` and `array`
is `array` — right for an array-typed entry that is merely growing, wrong here,
because the **first** read still happens before the assignment and still sees
null. `Mixed` is the one representation that holds both on every path, and it is
what keeps a `=== null` guard a real runtime tag test instead of a constant the
optimizer folds:

```php
$n = null;
for ($i = 0; $i < 3; $i++) {
    if ($n === null) { $n = 0; }   // without the contract: folded always-true
    $n++;
    echo $n;                       // ...so this printed 111, not 123
}
```

The widening is driven by evidence, not by the entry type alone: a loop that
never assigns the local leaves it `null`, so a null local a loop only reads is
untouched (issue #562).

The opposite shape, a local that enters holding a raw `int`, `float`, `bool` or
`string` and may be set to `null`, is recorded beside the contracts, in
`LoopStorageContract::null_stores`. While the body is checked, every completed
store whose value may be `null` (the result of a `?T` call, a `?T` property, a
`mixed` value) is logged, and the loop publishes the names once its body is done.
Judging the store where it is checked keeps guards: in
`while (($y = f()) !== null) { $x = $y; }` the value stored into `$x` cannot be
`null`. EIR lowering (`apply_null_store_boxing`) boxes the recorded locals before
the loop, so `while ($x !== null)` tests a runtime tag, and a loop that never
stores `null` keeps the raw slot. Lowering also boxes for a direct member call or
property read whose final type may be `null`, because an inferred method return or
an untyped property can settle after the function holding the loop was checked.
The checker's own type of the local does not change.

An object or callable local is boxed on the same evidence, as `?T` instead of
`mixed`, so that a linked-list cursor (`$p = $head; while ($p !== null) { $p =
$p->next; }`) tests its value on every iteration while `$p->next` still knows the
class. For these locals lowering also counts stores the checker types without
their `null`: `… ?? null` over an object, and `array_pop()` / `array_shift()`,
which return `null` once the array is empty, directly or through a function without a
return type (see below).

A keyed write does not widen the value payload of a local **declared**
`array<K, V>` with a concrete `V`. The fixed point runs before the body's guards
are known, so it can only type a guarded value `mixed`:
`if (!is_bool($v)) { throw … } $map[$k] = $v;` used to record an
`array<K, mixed>` contract and box the declared map for the whole loop, where the
same write outside a loop is checked against the declaration. The body check
decides instead: the value is the declared type at the write, or
`check_array_assign` reports `cannot store … into $map declared as …`. Appends
keep their widening rule.

### A `null` the inferred type leaves out

The checker types `$o->next ?? null` over an object or array as the bare class or array, and
`array_pop()` / `array_shift()` as the bare element, so that the result still fits an `array`
parameter or a `: Foo` return. Three rules keep the `null` observable:

- An array, an object or a closure is one heap word, and that word can be null (`0`, or the
  null-container sentinel of a missed read). Null-sensitive operations test the word whatever the
  static type says: `=== null`, `is_null()`, `isset()`, `empty()`, `gettype()`, the `is_*()`
  predicates, `json_encode()`, string casts, array identity and boxing into `mixed`
  (`heap_word_carries_null`). A new operation that answers from the static type alone has to do the
  same.
- An operation on such an array checks the word before it uses the storage. An append or element
  write creates the array, in the variable, property or reference cell the null came from. A builtin
  that needs an array and array `+` throw PHP's `TypeError`, and unpacking null throws `Error`.
  `RuntimeFnId::null_array_argument_error` lists the builtin parameters and their messages: a new
  builtin that takes an array needs an entry there. Operations that are not one builtin call place
  `RuntimeCallTarget::RequireArray` in EIR. The backend drops a check when it proves the array live
  (`src/codegen/live_container_proof.rs`), so a loop that fills a fresh array stays unchecked.
- An `int`, `float`, `bool` or `string` has no spare value for `null`. When a function or method
  without a return type can return the `null` of an emptied `array_pop()` / `array_shift()`,
  directly, through a local or through another such function, `Checker::box_hidden_null_returns`
  gives its signature a `mixed` return type once checking is done. Only lowering sees it, so a
  caller that uses the result as an `int` still compiles.

### Scalar and null defaults of `static` locals and untyped properties

PHP declares no type for a `static` local or an untyped property, so a scalar default does not
constrain later values. The inferred storage keeps the default's raw scalar only while every stored
value fits it unchanged (`Checker::type_contains_values`, which does not count PHP's coercion of a
`mixed` or `int|float` value to a declared scalar as fitting).

- An untyped property slot widens to `mixed` at the first write that does not fit
  (`refined_untyped_property_assignment_type`).
- A `static` local is loop-carried storage whose loop is the sequence of calls: its declaration reads
  what an earlier call stored further down the body. `src/types/checker/static_local_storage.rs`
  records the wider contract (`int|float` or `mixed`) and the body is walked again until no contract
  widens, so reads above the store see it too. `CheckResult::static_locals` tells EIR lowering
  to box the static from its initializer.
- A `static` local initialized with `null`, or with nothing, names no type for later stores and is
  always boxed. It reads as `mixed` from its declaration, so
  `static $s = null; if ($s === null) { $s = new Service(); }` sees what an earlier call stored.
- A `static` local initialized with `[]` is boxed too, and elements written to it are stored boxed.
  A function without a return type that can return such a static has an inferred return of
  `array<mixed>` instead of the element type of its visible writes
  (`src/types/checker/boxed_array_returns.rs`).
- A `static` local the body uses by reference is bound to a reference cell, which is boxed for everything
  but a scalar. A scalar is `mixed` from its declaration when the body gives it a second name, because a
  store through that name is not seen as a store into the static. Passing a static to a boxed
  by-reference parameter widens it too. An element passed to a raw scalar parameter needs direct storage
  instead, so only other element arguments select the cell (`Checker::bind_static_element`), and lowering
  refuses a raw scalar parameter for a boxed element. A returned array of this kind is inferred as
  `array<mixed>`, or as `mixed` in a `function &name()`.
- Every global is boxed, so the same applies to a returned `global` array. Any body of the program can
  write its elements: `collect_element_written_globals` in `src/global_decls.rs` collects those names
  once per program, including globals passed to a user function that takes a parameter by reference.
  A global that is only assigned as a whole keeps its element type.
- A global that is `null` at the top level reads as `mixed` in the functions that declare it, because
  another body may have stored something else.

An inferred return type depends on that storage. `function rd(P $p) { return $p->i; }` can be walked
before the store that widens `P::$i`, so `src/types/checker/storage_readers.rs` records the type of
every property, static property and inferred method return a body reads. After the method pass, and
again after the final top-level pass, `settle_storage_readers()` walks each function whose recorded
types are no longer current, then the callers of every return that changed, then the methods. The
top-level pass is repeated when its own stores made a reader stale. A repeated walk that fails keeps
the function's previous signature.

### Element value views

A value can be one type to the checker and a boxed `Mixed` cell to EIR. The
by-value binding of a `foreach` over a hash is always handed out boxed, a
guard-narrowed `mixed` local keeps its boxed slot, and a branch merge
(`$c ? $v : 0`) materializes in a boxed temp. Each is still `int`, `float`,
`bool`, `string` or a concrete array in the type environment.

Writing such a value as a container element is where the two layers used to part:
EIR widened the container to boxed payloads for the boxed operand, the checker
kept the concrete element type, and everything compiled against the checker's
type read boxed cells as raw payloads. A typed property store was refused by the
backend; a return, a parameter and a declared local were not, so
`function f() { $src = ['a' => 5]; $out = []; foreach ($src as $v) { $out[] = $v; } return $out; }`
returned a list `implode()` printed as pointers.

`record_element_value_view()` (`src/types/checker/element_values.rs`) therefore
records, for every value written by `$a[] = …`, `$a[$k] = …` or an array literal
element, the type the checker proved for it
(`CheckResult::element_value_views`). The key is the body scope, the value's
span and the local the value reads, `None` when the value is not one plain
variable: a synthesized node can share its span with its first operand, so the
local is part of a site's identity. EIR lowering projects a boxed
operand to that type before it is stored (see
[The IR](the-ir.md#conversions-and-boxing)), so the container keeps the storage
its checked type promises.

The checked type of a local is not always a proof of what its cell holds. In
permissive mode `$t = null; if ($c) { $t = "s"; }` reads `string` afterwards,
while the boxed cell can still hold the `null`, and casting that box would store
`""`. A view is therefore published only for a value the checker can prove:

- **The type** is `int`, `float`, `bool` or `string`, or the value is a `foreach`
  binding whose own storage is a concrete array or hash. A type guard proves a
  value is an array, never which layout the array has.
- **A plain local** must be flow-stable, definitely bound, and either
  - the key or by-value value variable of an array `foreach` still being
    checked, not stored to since it was bound (it holds an element of the
    source), or
  - read inside an open guard region that has not stored it, or after a guard
    that exits on every other path (`if (!is_bool($v)) { throw … }`): the guard
    tested the runtime tag.

  The loop binding and the kept complement are recorded in
  `Checker::proven_local_views` and end at the first store to the name; a loop
  binding also ends with its loop, after which the name holds whatever it held
  before a source that turned out to be empty. A plain copy (`$x = $v`) carries
  the proof to the copy, which holds the same value. A closure body starts with
  no proofs: a by-value capture is a boxed parameter there, and the closure's
  signature is inferred from that storage.

  A body that may not run (an `if` arm, a `switch` case, a `try` or `catch`
  block, a loop body, a `for` update) is a proof scope. A proof recorded inside
  it is dropped when the body ends, so the copy in
  `if ($c) { $t = $v; } else { $out[] = $t; }` proves nothing in the `else` arm
  or after the `if`; a proof the body ends stays ended for every enclosing
  scope. The code after the statement keeps the proofs every path to it holds:
  what all the arms of an `if` chain with an `else` that fall through ended
  with, and what a `try` body and its `catch` blocks that complete ended with,
  minus the names a `finally` block stores.
- **A branch merge** (`?:`, `??`, `match`) is as proven as its arms, and a
  literal arm is its own type. A scalar merge also publishes its type on each
  proven local its arms read, each arm judged on its own, so the arms produce the
  scalar themselves and the merge is concrete: a literal's storage is predicted
  from its items before any of them is lowered, and a boxed merge temp would
  have been stored raw. Reading a proven local as the scalar it holds is exact
  whatever its sibling arm is, so `$c ? $v : strlen($s)` projects `$v` although
  the call is not itself a proof. Any other expression publishes nothing: its
  operand is concrete already, or boxed for a reason this pass cannot see.
- **Every authoritative visit** to the site agrees. A conflicting visit disables
  that key for good, and loop-storage probes publish nothing.

A `global` binding and a local a closure captured by reference are boxed cells
other code can rewrite, so their checked type is neither the stored operand nor
a proof. `Checker::element_storage_type` makes such a source contribute `mixed`
to the element type of the container it is written into, for scalar and array
payloads: the checker's container widens exactly where lowering boxes it. A
keyed write of one into a declared map is refused by name, with the cast that
fixes it.

A value the checker types `mixed`, or a type the container does not store, is
not affected: both layers still widen the container together.

## Expression type inference

The type checker computes the type of every expression:

### Literals

| Expression | Type |
|---|---|
| `42` | `Int` |
| `3.14` | `Float` |
| `"hello"` | `Str` |
| `true` / `false` | `Bool` |
| `null` | `Void` |
| `[1, 2, 3]` | `Array(Int)` |
| `[1, "two", true]` | `Array(Mixed)` |
| `["a" => 1]` | `AssocArray { key: Str, value: Int }` |
| `["a" => 1, "b" => "two"]` | `AssocArray { key: Str, value: Mixed }` |

A literal that mixes spreads and explicit keys uses `AssocArray` with `Mixed`
keys. Each spread contributes its source's element type once, so spreading an
array of arrays preserves the nested array type in the resulting value slots.

An indexed literal with spreads (`[...$list, 1]`) stays an `Array` while every
spread source is a list, and becomes an `AssocArray` with `Mixed` keys as soon
as one source is a hash or `mixed`. The scan that decides this types each spread
source once, and the element merge that follows reuses those types: typing a
source again would double the work at every level when such literals nest under
`??` or a ternary.

### Binary operations

| Operation | Types | Result |
|---|---|---|
| `Int + Int` | arithmetic | `Int` |
| `Float + Float` | arithmetic | `Float` |
| `Int + Float` | mixed arithmetic | `Float` |
| `Int / Int` | division | `Float` (always — matches PHP) |
| `Int % Int` | modulo | `Int` |
| `Str . Str` | concatenation | `Str` |
| `Int . Str` | concat with coercion | `Str` |
| `Int > Int` | comparison | `Bool` |
| `Bool && Bool`, `Bool and Bool`, `Bool xor Bool` | logical | `Bool` |
| `Int & Int` | bitwise | `Int` |
| `Int <=> Int` | spaceship | `Int` (-1, 0, or 1) |
| `expr instanceof ClassName` | class/interface metadata check | `Bool` |
| `expr ?? expr` | null coalescing | Left type without `null`, joined with the default's type; the left type alone when the left operand is never null (see [Null-coalesce results](#null-coalesce-results)) |
| `print expr` | output expression | `Int` (`1`) |

### Function calls

Built-in functions have hardcoded type signatures (see below). User-defined functions, methods, constructors, closures, and arrow functions can carry declared parameter hints; functions, methods, closures, and arrow functions can carry declared return type hints. Declared non-`void` returns are validated both against returned values and against reachable fallthrough paths, while `throw`, `exit()`/`die()`, and provably infinite loops count as non-returning paths. Closure / arrow return annotations are represented in the AST and threaded into callable `FunctionSig` metadata; unannotated closures continue to infer their return type from the body or expression. Named arguments are validated against the declared parameter list before the usual argument-count and type checks run, including built-ins, extern calls, associative-array spreads with string keys, and spread prefixes that fill earlier positional slots. Variable `AssocArray` spreads before named arguments are treated as dynamic named providers, so required-parameter diagnostics are kept only when no preceding associative spread could provide the missing parameter at runtime. Unknown named arguments on user-defined variadic functions are accepted and typed as part of the variadic parameter, while built-in variadics reject unknown named arguments like PHP internal functions do. Positional spreads into variadic callees fill regular parameters first, then type the remaining tail as the variadic array.

Codegen receives enough signature information to evaluate named/spread arguments in PHP source order while still materializing values in ABI parameter order.

### Eval barrier

`eval()` is recognized as a PHP language construct rather than a registry-backed
builtin. The checker requires exactly one argument, infers that argument for its
normal side effects, and assigns the call the static result type `Mixed`.

After an eval call, the caller-visible environment becomes dynamic: the
fragment may overwrite or unset existing locals, introduce new locals, declare
symbols, or mutate referenced storage. The checker therefore marks an eval
barrier, widens known local types to `Mixed`, discards callable/capture facts,
and permits later reads of variables and class-like symbols that may have been
created at runtime.

This rule is intentionally conservative for literal strings too. The later EIR
planner may prove that a literal fragment can be AOT-lowered without runtime
scope or interpreter state, but that backend decision must not hide frontend
diagnostics or make pre-call type facts unsound. See
[Eval Runtime Architecture](eval-runtime.md).

## Built-in function signatures

**Files:** `src/types/checker/builtins/`, plus `src/types/checker/mod.rs` and `src/types/checker/inference/` for special expression forms such as `ExprKind::PtrCast`, `ExprKind::InstanceOf`, and `ExprKind::Print`

Every built-in function has a registered type signature:

```
strlen($str: Str) → Int
substr($str: Str, $start: Int, $len?: Int) → Str
strpos($hay: Str, $needle: Str) → Int|False
array_search($needle, $arr: Array|AssocArray) → Int|Str|False
getenv() → AssocArray<Str, Str>
getenv($name: Str, $local_only?: Bool) → Str|False
file_get_contents($filename: Str) → Str|False
fopen($filename: Str, $mode: Str) → resource<stream>|Bool
fileatime($filename: Str) / filectime($filename: Str) → Int|False
fileperms($filename: Str) / fileowner($filename: Str) / filegroup($filename: Str) / fileinode($filename: Str) → Int|False
filetype($filename: Str) → Str|False
stat($filename: Str) / lstat($filename: Str) / fstat($handle: resource<stream>) → AssocArray|Bool
define($name: Str, $value: scalar) → Bool
count($arr: Array|AssocArray) → Int
abs($val: Int|Float) → Int|Float
floor($val: Int|Float) → Float
rand($min?: Int, $max?: Int) → Int
ptr($var: lvalue) → Pointer(None)
ptr_get($ptr: Pointer) → Int
ptr_set($ptr: Pointer, $value: Int|Bool|Void|Pointer) → Void
ptr_cast<T>($ptr: Pointer) → Pointer(Some(T))
```

Most entries in the table above come from the builtin signature registry, while pointer-tag casts like `ptr_cast<T>()` are checked directly when the type checker visits `ExprKind::PtrCast`. `instanceof` is also checked as a dedicated expression: it always returns `Bool`, validates named `self` / `parent` / `static` targets against the current class context, checks dynamic target expressions for ordinary expression validity, and deliberately allows unknown named targets so runtime behavior can return `false` like PHP. For some built-ins the checker also enforces container shape, not just raw argument count:

- `array_push($arr, ...$values)` accepts indexed, associative, and boxed PHP array receivers. A statically typed associative receiver keeps its entry type instead of widening it (see [#1508](https://github.com/illegalstudio/elephc/issues/1508)).
- `array_column($rows, $column_key)` requires the first argument to be an indexed array whose element type is `AssocArray`
- `wordwrap()` accepts 1 to 4 arguments, matching the builtin checker

`array_push()` distinguishes explicit `=&` groups from the broader set of escaped
reference aliases. Plain values cannot widen a native indexed receiver in an
explicit alias group; fresh boxed closure captures can widen. Runtime spreads
also reject native indexed storage anywhere along an aliased receiver chain.
For properties, the checker records the selected class, any indirect-write
error, and whether the slot supports a live managed reference. Declared `array`
and `mixed` slots support that path; inferred native array/hash slots use
copy/write-back for plain values and reject runtime spreads.

The type checker validates:
1. **Argument count** — too few or too many arguments → error
2. **Argument types** — wrong types → error (in some cases; many builtins accept multiple types)
3. **Return type** — used to infer the type of the call expression

### Contextual callback parameter typing

**File:** `src/types/checker/builtins/callables.rs`

An array builtin types the *unannotated* parameters of its callback from the array it is given, so
the idiomatic untyped closure/arrow function checks correctly:

```php
$words = ["banana", "apple"];
usort($words, fn($a, $b) => strlen($a) <=> strlen($b));   // $a, $b are string
```

`array_map` (argument 0), `array_all` / `array_any` / `array_filter` / `array_find` /
`array_reduce` / `array_walk` / `array_walk_recursive` / `uasort` / `uksort` / `usort`
(argument 1) and `array_udiff` / `array_uintersect` (argument 2) are typed this way. Value
parameters take the array's element type; key parameters take the array's key type — `Int` for an
indexed array, the declared key type for an associative one. That is what `uksort` compares, what
`array_filter` passes under `ARRAY_FILTER_USE_KEY` / `ARRAY_FILTER_USE_BOTH`, and what
`array_walk` passes as its optional second callback parameter (added only when the callback
literally declares it, so a one-parameter callback still satisfies arity checking).

`contextual_callback_arg_positions()` is the single source of truth for those positions, and every
eager pre-inference pass consults it. Skipping them matters: inferring the closure before the hook
supplies its hints would check the body once against the unhinted parameter fallback and reject
valid code. Explicitly declared parameter types always stay authoritative, and an element type the
array does not pin down (`Mixed`/`Never`) leaves the parameter `Mixed`.

### Null probes (`isset` / `empty` / `unset` / `??`)

**File:** `src/types/checker/null_probe.rs`

`isset()`, `empty()`, `unset()` and the left operand of `??` / `??=` exist to name storage that may
never have been declared, and PHP answers all of them without an `Undefined variable` warning. The
checker matches that: the *spine* of the operand's access chain (`$x`, `$x[...]`, `$x->p`, `$x?->p`)
may bottom out in an undeclared variable, which reads as `null`. Reaching through a `null` base is
allowed inside a probe too, so `isset($never['k'])` answers `false` instead of "Cannot index
non-array". Index and property-name subexpressions are *not* covered — PHP still warns about `$b`
in `isset($a[$b])`, so that keeps the ordinary diagnostic, as does every read outside a probe.

Acceptance is decided at the *end* of the top-level pass rather than at the probe. EIR lowering
derives `main`'s local types from `CheckResult::global_env`, so a probed name is only representable
while it stays `null` for the whole scope: it must finish the pass unbound, and the checker then
seeds it as `null` so codegen answers from the slot type instead of reading storage no store ever
initializes. A name that is *also* assigned at top level (`if (!isset($cfg)) { $cfg = 3; }`) would
get that assigned type on a slot the probe reads before the store, so the original diagnostic is
restored for it.

### Null-coalesce results

**Files:** `src/types/checker/inference/expr/null_coalesce.rs`, `src/types/checker/inference/expr/mod.rs`

`value ?? default` removes `null` from the left type and joins what is left with the default's
type. Arrays widen elementwise, two object arms meet at the supertype one side already accepts (or
stay a union of both), and an arm that already mixes an object with a scalar keeps a union:
`?(Contract|int) ?? new Implementation()` is `Contract|int`, which an `is_int()` guard narrows back
to `Contract`. Every other heterogeneous pair joins to `mixed`, as a ternary's branches do, so a
pure object arm against a pure scalar arm (`?Contract ?? 'none'`) is `mixed`.

The default is left out entirely when the left operand can never be null, because it is dead code
there: a fresh value (a literal, `new`, `clone`, a closure, `$this`) or a call whose target
declares a return type that excludes null (a function, a method called on `$this` or on a
variable, or a static method). `find() ?? new Other()` over `function find(): Implementation|false`
is therefore still `Implementation|false`. Storage operands never qualify, whatever their type:
`??` reads an unassigned or `unset()` variable, a missing array key and an uninitialized property
as null, and the checker has no definite-assignment analysis to rule those out. Inferred returns do
not qualify either, since a body that falls off its end returns an implicit `null` its inferred
type omits, and neither do builtin and extern results.

### Buffer merges

**Files:** `src/types/checker/inference/expr/buffer_merges.rs`

A ternary, `?:`, `match` or `??` with an arm that holds a `buffer<T>` is typed by its own rule
before the joins above: every arm that completes must have that same buffer type, and the merge
is then that buffer. A `throw` arm is skipped by its shape (it is typed `never` by `infer_type`
and `null` by the assignment-effects walk), and so are a dead or `null` default of `??` and a
`null` left operand. Any other arm (another buffer type, `null`, `mixed`, a scalar) is a compile
error: a buffer has no null and no `mixed` form, and the boxed handle a `mixed` merge would hold
reads its elements back as null. The EIR merge typing in `src/ir_lower/expr/merge_temps.rs`
(`shared_buffer_merge_type`) keeps the same handle word for the same arms.

## User-defined function checking

**Files:** `src/types/checker/functions.rs`, `src/types/checker/functions/`

When the type checker encounters a function declaration, it:

1. **Collects all function declarations** in a first pass (so functions can be called before they're defined)
2. **Creates a local type environment** for the function body (separate from global scope)
3. **Resolves declared parameter types** when type hints are present, and otherwise falls back to the existing defaults / inference path
4. **Resolves the declared return type** when present, and otherwise infers it from `return` expressions
5. **Validates defaults, call sites, and return statements** against the declared types, including PHP-style default parameters such as `int $x = 10` and named-argument reordering against the declared parameter names
6. **Stores the `FunctionSig`** — parameter count, parameter types, return type, reference parameters, and variadic parameter

The `FunctionSig` struct (defined in `src/types/signatures.rs`):

```rust
pub struct FunctionSig {
    pub params: Vec<(String, PhpType)>,
    pub param_type_exprs: Vec<Option<TypeExpr>>, // source syntax of each parameter hint, when written
    pub param_attributes: Vec<Vec<AttributeGroup>>, // PHP 8 attributes attached to each parameter
    pub defaults: Vec<Option<Expr>>,
    pub return_type: PhpType,
    pub declared_return: bool,        // whether return_type came from an explicit return hint
    pub by_ref_return: bool,           // function &f() — returns a reference to the returned lvalue
    pub ref_params: Vec<bool>,         // which parameters are pass-by-reference (&$param)
    pub declared_params: Vec<bool>,    // whether each parameter came from an explicit type hint
    pub variadic: Option<String>,      // variadic parameter name (...$args), if any
    pub deprecation: Option<String>,   // #[Deprecated] reason; "" when no reason was supplied
}
```

- `param_type_exprs` preserves the exact source `TypeExpr` of each written parameter hint, alongside the resolved `PhpType` in `params`.
- `param_attributes` carries PHP 8 attribute groups attached to each parameter, for Reflection metadata.
- `by_ref_return` records `function &f()` / `fn &()` declarations: the function returns a reference (alias) to the returned lvalue rather than a copy. It is also the only source for `ReflectionFunction::returnsReference()` / `ReflectionMethod::returnsReference()`. Every reflection record codegen builds for a callable (a class, interface or trait method, where the trait's own EIR signature keeps the flag too; the listed entry `getMethods()` returns; and the declaring-function record a parameter's `getDeclaringFunction()` returns) copies it into its `returns_reference` field, and none of them bakes a value. A property hook's `ReflectionMethod` record reads the hook's `&get` declaration (`PropertyHooks::get_by_ref`, or the abstract contract's), and eval reflection reads the same flag through the generated method rows and native-function registration; an abstract or interface `&get` contract, which has no accessor, keeps it on the Magician property metadata (`EvalClassProperty::get_contract_returns_by_ref`, `EvalInterfaceProperty::get_returns_by_ref`, and the `NATIVE_PROPERTY_GET_BY_REF` registration flag for a compiled contract). A record built without a signature (constants, enum cases, properties) carries `false`.
- `ref_params` tracks which parameters use `&` (pass by reference). The codegen passes the stack address of the argument instead of its value.

#### Storage rules for a declared by-reference argument

Because codegen passes the stack address, a declared by-reference parameter is checked against the caller's **storage**, not just against the incoming value. `Checker::require_boxed_by_ref_storage` (`src/types/checker/type_compat/declarations.rs`) is the one place that decides it, and it is the reason a by-reference position is stricter than the by-value position next to it:

| declared parameter | caller's variable | verdict |
|---|---|---|
| needs boxed storage (`mixed`, a union) | a concrete non-boxed slot | rejected — the callee can write values the slot cannot represent |
| `?int` (inline tagged cell) | a concrete **int** local | accepted by tagged promotion — see below |
| `?int` (inline tagged cell) | a `bool`, `mixed`-storage, `foreach`-key or otherwise non-int local | rejected — the promotion converts nothing and a boxed cell cannot be the tagged cell |
| does not accept null (`int`, `float`, `bool`, `string`) | holds `null` (`PhpType::Void`) | rejected — nothing coerces the slot on the way in |
| anything else | matching representation | accepted |

**Tagged promotion for `?int &$v`.** PHP checks a by-reference parameter's declared type at the call boundary, not against the caller variable's storage, so `function f(?int &$v) { … } $a = 5; f($a);` is valid PHP. `?int`'s EIR storage is one inline two-word `{payload, tag}` pair (`TaggedScalar`), while a concrete int local keeps its value in a raw word: lowering widens the caller's frame slot to the parameter's cell at the call boundary (`promote_local_tagged_ref_storage`, `src/ir_lower/context.rs`, called from `call_arg_coercion.rs`), the checker records the local in `tagged_reference_locals`, and every later read sees the parameter's `?int` type because the callee may write either admitted member back through the reference. The cell is pinned for the rest of the body: a later statement-form store of another storage class (`$a += 1`'s `int|float` result, `$a = "text"`) cannot widen it in place — the callee already wrote 16 bytes through its address — so the checker records a retype site and lowering re-binds the name to a FRESH slot there (see the retyping section above). The shapes that stay compile-time refusals, each with a named diagnostic: a `bool` local (PHP coerces it at the bind, but the promotion converts nothing, so only `int` locals bind for now), a `mixed`-storage local or a `foreach` key (a boxed `Mixed` cell cannot be the tagged cell — lowering also fails closed with `diagnostics::refuse` when a slot is neither tagged nor promotable), a local **read earlier in the same loop** as the call, condition included (that read is lowered with the pre-call type but executes again after the callee's write-back; the checker tracks per-loop reads and accepted bindings in `loop_event_log`, merged from the loop stabilizer's pre-scan, and refuses when the loop body finishes), a descriptor dispatch (`call_user_func_array('f', [&$a])` — the invoker has no call boundary at which the slot could be widened), a conditional call whose join would replace the storage, a later boxed (`mixed`/union) by-reference binding of the same variable, a by-reference capture, and a `foreach`/destructuring or expression-form store that changes the storage class.

Boxed object references are a narrow exception. When a by-reference call can change an object variable to another type, elephc promotes the variable and its aliases to one shared `Mixed` cell. A later `ClassName &$value` call reuses that cell and emits a runtime entry guard, which throws a catchable `TypeError` unless the current payload is an instance of the declared class. Interface dispatch can likewise widen `ClassName &$value` to an implementing `mixed &$value` parameter without copying the cell, so writes remain visible through every alias.

The null row is the one that is easy to get backwards, and it was: `types_compatible` deliberately accepts `Void` for `Int`, `Float` and `Bool`, which is **correct by value** (PHP coerces `null` to `0`/`0.0`/`false` for an internal function's by-value parameter) and wrong by reference. That acceptance short-circuited every later by-reference check, so the argument was admitted with the caller's local still typed `Void` while the callee wrote an int through the reference; the first thing the caller then did with the local reached EIR lowering as an operation on a null and produced a positionless `unsupported EIR backend feature: icmp for PHP type Void` (issue #892, reported through `curl_multi_exec()`'s `$still_running`).

php-src draws the same line for a **userland** function — `function out(int &$s) {} $x = null; out($x);` is a `TypeError` there too. It is laxer only for its own **internal** functions, which is why a `curl_*` wrapper written in elephc-PHP rejects a `null` seed that php.net's examples use; `docs/php/curl.md` says so where the multi loop is documented.

`Checker::declared_type_accepts_null` answers "does this declared type admit `null`" for both this rule and the return position, as one predicate, so the two cannot drift.
- `declared_params` lets later phases distinguish explicit PHP type hints from inferred/defaulted parameter types.
- `declared_return` lets later phases distinguish explicit PHP return hints from inferred return types.
- `variadic` holds the name of the variadic parameter (e.g., `$args` in `function foo(...$args)`). Extra arguments beyond the regular parameters are collected into an array.
- `deprecation` carries PHP 8.4 `#[Deprecated]` metadata when present, so call sites can surface the warning consistently.

### Call-site inference for untyped parameters

Parameters without a type hint start from an `Int` fallback and are specialized from the actual argument types observed at call sites. The first observed call discards the fallback exactly once and adopts that argument's type, so an all-`string` (etc.) parameter is not polluted by unioning the fallback; the discard is remembered, so a genuinely later `int` call widens instead of re-adopting. When later call sites disagree, the parameter widens conservatively: a `null` argument combined with `int` under the default tagged null representation becomes the inline `int|null` union (a genuinely nullable scalar), two different object types keep the first object type so object-typed dispatch keeps working, and any other mix widens to `Mixed`, so those arguments are boxed at the call site and unboxed where they are used. `Callable` arguments never retype the parameter itself — the callable's signature is recorded against the parameter name in `callable_param_sigs` instead. Under the legacy sentinel null representation (`--null-repr=sentinel`), a `null` argument never specializes a parameter.

The collector of an untyped by-value variadic follows the same rule for free functions, in `src/types/checker/functions/resolution/variadic_tail.rs`. One element type describes the whole collector, so it is joined over every argument a call collects and over every call: equal types keep `array<T>` storage, any disagreement (including two different classes, or a `null` next to a scalar) makes it `array<mixed>`, and a tail that carries string keys makes it `iterable`. A spread contributes its element type even when it starts at a regular parameter, because its length is unknown. A call found while the callee's own body is being walked (recursion) cannot re-specialize it, so its container is recorded and the body is walked again. Method, constructor and closure collectors start as `array<mixed>` and need no joining.

A re-specialization can also change the callee's inferred return type. The free functions that call it were checked against the old one, so `src/types/checker/functions/resolution/return_readers.rs` walks them again, transitively; a caller whose body is still being walked repeats its own walk when it ends.

The same file covers mutual recursion between functions without a return hint. While `ev()` is being walked, its provisional signature says `int`, and `od()`, resolved inside that walk, may infer its own return from it. Functions that read an incomplete signature are recorded, and are walked again when the completed return type is a different one. Include-loaded variant groups follow the same rule under their public name, and a group whose variants no longer agree after such a walk is refused with `Function variants for '...' must have identical signatures`.

The same accumulation applies to instance-method and static-method parameters. Closure parameters specialize to the first observed argument type but do not widen to a union, so a closure invoked with incompatible argument types is rejected rather than coerced.

A recursive call is a call site like any other, but it cannot re-specialize the function whose body is being walked. Its argument types are joined with the walk's parameter types instead (`Checker::in_flight_param_types`), and `resolve_function_signature` walks the body again with the joined types, so a `flat($v)` that receives both arrays and leaves gets a `Mixed` parameter and a return type that describes the leaves. Whatever type is inferred, the compiled body receives an untyped by-value parameter as a boxed `Mixed` cell (a callable parameter keeps its descriptor), and EIR call lowering coerces arguments to that cell through `user_function_call_signature`, never to the inferred type.

Constructors are the exception: a `new` expression does not specialize the constructor's parameters, and constructor calls are checked after the method bodies. An untyped constructor parameter is therefore `mixed`, with or without a default: the default is not evidence, because `new C("text")` is valid for `$a = []`, and a type taken from it let that string reach code compiled for an array. The argument is passed boxed and keeps its runtime type, a method call on it is dispatched from the runtime class, and each typed boundary the body forwards it to (`parent::__construct($message, $code, $previous)`, a typed method, a typed property) checks the value at run time (see [Runtime-checked class and array parameters](#runtime-checked-class-and-array-parameters)).

Source instance interface methods have no body or concrete call-site type to infer from. Their untyped parameters and untyped returns use `Mixed` at the interface ABI. Untyped parameters in the corresponding implementing methods also keep `Mixed` storage instead of being specialized by direct calls. A declared implementation parameter cannot narrow an untyped interface parameter. This gives interface dispatch one stable argument layout while concrete return values are boxed by the interface wrapper when needed.

After a method body stabilizes, its inferred return type and callable-return metadata are propagated to every inheriting class view that dispatches to that implementation. Calls through a child type therefore use the same return ABI as the inherited method body.

Because that specialization is final, a `null` argument is excluded from it (`specialize_callable_var_sig_from_args`). `Void` is the one type no later call could satisfy, so adopting it would close the parameter to null alone — `$f(null); $f(5);` was rejected with *"parameter $v expects Void, got Int"* where PHP prints `nx` (issue #567). Skipping it also makes the two spellings of the same call agree: for `function ($v = null)`, `$f()` and `$f(null)` pass the same value, and only the second one used to close the parameter.

This information is then used when checking calls to that function.

### Variadic collectors of closures

A closure's by-value variadic collector is always stored as `array<mixed>`, the container a callable descriptor fills, and a call with string keys puts a hash behind that type. The builtin lowerings read `array<mixed>` as an indexed list, so `callables/keyed_closure_tail.rs` gives the body another view. The first whole-program walk records every closure with such a collector (`Checker::variadic_closures`) and whether any call through a callable value may pass string keys (`callable_value_may_receive_names`): a named argument, or an unpacked or `call_user_func_array()` container not proven to be a list. When both exist, the program is checked again with those collectors typed `PhpType::php_array()` in the body. The decision is not made per call, because a closure value escapes.

Callers and descriptors still see `array<mixed>`; only the body changes. `CheckResult::keyed_variadic_closures` carries the choice to EIR lowering, where `LoweringContext::privatize_boxed_collector_param` boxes the argument on entry, taking the layout from the block's heap kind. If the second walk reports an error, candidates are tried one at a time and a closure the exact type would refuse keeps `array<mixed>`.

A few builtin runtimes read only a list or only a hash. On an exact `array` in a local variable, `ir_lower/expr/exact_array_builtins.rs` gives them a hash view: `Op::ArrayToHash` reads the runtime heap kind and keeps the keys of either layout. `array_diff()`, `array_diff_key()`, `array_intersect()`, `array_intersect_key()`, and `array_chunk()` and `array_slice()` with `preserve_keys` read that view. `asort()`, `arsort()`, `uasort()`, `uksort()` and `shuffle()` change a private hash that then replaces the local's value. `array_splice()` tests the boxed layout (`Op::MixedTagOf`): a list keeps the in-place runtime, and a hash is rebuilt from `array_slice()` and `array_merge()`. The checker's side of the contract is `hash_view_of_exact_array()`.

#### When no direct call site exists

The `Int` fallback is only sound because a direct call site replaces it. A function reached
**only** through a dynamic callable — a runtime string name passed to `call_user_func`,
`array_map`, an `ob_start` handler — has no such site, so every untyped parameter keeps the
fallback, and a return inferred from one records `Int` for a value that is really whatever the
caller passed.

So a function **no call site ever passed arguments to**, whose un-hinted body hands one of its
untyped by-value parameters straight back, records `mixed` instead
(`src/types/dynamic_params.rs`, applied by `widen_dynamic_only_passthrough_returns` once every
signature exists and every direct call has been seen):

```php
function h($b, $p) { return $b; }
$fn = 'h';
var_dump(call_user_func($fn, "probe", 9));   // string(5) "probe"; was int(0)
```

It is recorded in the **checker**, not during lowering, because the declaration and its call
sites have to reach the same answer: EIR already boxes such a parameter, and widening only the
callee left the caller reading the boxed cell back as a raw integer. `ir_lower` applies the same
predicate to methods when it normalizes their ABIs, through the same module, so the two cannot
drift apart.

The rule is narrow on purpose, in two ways.

Only a `return` that yields the parameter itself counts — through the pass-through shapes
(`?:`, `??`, `match`, `@`, assignment) — so a body that computes its own result keeps the type
it inferred (`function add($a, $b) { return $a + $b; }` still returns `int`), and a declared
return type is authoritative and never overridden.

And it applies only where no call site ever passed arguments. That is tracked explicitly in
`functions_called_directly` rather than inferred from whether a signature exists, because the
two differ for the shape that matters: `array_map(h(...), […])` *resolves* `h` while checking
the callable expression — inserting a placeholder-based signature — without ever calling it, so
`h`'s parameters still hold the placeholder and its return still needs widening.

Applying the widening to every pass-through body instead feeds back on itself:

```php
function grow($arr) { … ; return $arr; }
$arr = grow($arr);        // recording mixed makes the LOCAL mixed…
                          // …which re-specializes the parameter to mixed…
                          // …and array_push($arr, …) inside the body stops checking
```

A function with a direct call site already learns its real parameter types from it and needs
nothing here (issue #576).

### Hint-less return inference

A function, method or closure with no return hint gets its result type from folding the types
of its `return` statements pairwise through `Checker::wider_type`
(`src/types/checker/functions/returns.rs`). PHP converts nothing at such a `return`, so the
join never picks one arm as "the wider" one. It answers a type whose storage carries every arm
with its own type:

| pair | result | why |
|---|---|---|
| `T`, `T` | `T` | the arms agree |
| `T`, `never` | `T` | a diverging path contributes nothing |
| `T`, `null` | `T\|null` | `null` is a value the caller tests for |
| `string` / `float`, `false` / `bool` | `T\|false` / `T\|bool` | same, for a failure sentinel |
| `bool`, `false` | `bool` | `false` is a subtype of `bool` |
| `int`, `float` | `int\|float` | the union checked arithmetic already produces |
| anything with `mixed` | `mixed` | `mixed` admits everything |
| `int\|float`, any other non-numeric type | `mixed` | the same answer `int` alone gets, in any order of the returns |
| any other union with anything | the normalized union | a union already carries its members |
| otherwise (`int` and `string`, `float` and `string`, `int` and `bool`, `array` and `string`, ...) | `mixed` | no honest narrower answer |

**No arm absorbs another.** `string` and `float` used to swallow the other scalars, following
the coercion order of PHP's operators. That order says nothing about `return`: with it,
`if ($n > 1) { return "s$n"; } return $n;` inferred `string`, so the int path was lowered as a
string and the caller saw `"1"`. The sentinels were the first symptom fixed (issue #398):
`return false` beside a string came back as `""`, so `$r === false` was wrong.

**A string beside a number is `mixed`, not `int|string`.** Both are boxed, so the caller reads
the same value. They differ in what the checker refuses: a scalar union is accepted at a typed
parameter, property or return only when every member fits, which is what reports an unchecked
`string|false`. For a type nobody wrote, that would reject valid programs such as passing the
int arm of `pick()` to an `int` parameter. `mixed` is accepted there and checked at run time.

**A union survives a third return.** The fold is pairwise, so `false`, `"." . $ext`, `$ext`
builds `string|false` from the first pair and then keeps it against the third.

**An override family shares one representation.** A caller typed as the ancestor reads the
ancestor's return type, so when the untyped members of a family infer types that travel
differently, `src/types/checker/override_returns.rs` widens all of them to `mixed`, an abstract
declaration included. Static methods follow the same rule for `static::m()`, except in a family
where some member declares an unboxed return type: static slots have no adapter that could box
that member's result.

Unions are built through `normalize_union_members`
(`src/types/checker/type_compat/unions.rs`), the same normalizer declared types use: it
flattens nesting, lets `mixed` absorb, dedupes, and applies PHP's `bool`/`false` subtype rule
so the two never coexist as separate members. Sharing it matters beyond tidiness —
`PhpType` and `FunctionSig` compare structurally, and callable-return metadata is keyed on
that equality, so a hand-rolled `string|false|bool` would stop matching the `string|bool` a
declared spelling produces.

A hint-less return that infers a union is therefore byte-identical to writing the hint out, and
`codegen_repr()` maps it to the boxed representation that carries the sentinel rather than
coercing it into the other arm's zero value.

### Return-to-argument alias summaries

After checking, a lightweight AST pass (`src/types/return_alias.rs`) records, for every
source-declared function and method, whether its result can be storage the CALLER still owns.
The answer is one of three things: `None` (every return path is independent of the arguments),
`Parameters({i, ...})` (a return path can hand parameter `i`'s storage back), or `Unknown`.

EIR lowering reads it at the call site. A result proven to alias an argument is BORROWED, so
the caller must not release it; anything else is owned, and the caller releases it once it is
consumed. Getting that backwards costs one leaked block per call in one direction and a
use-after-free in the other, so the pass is deliberately conservative: it merges provenance
across branches, runs loop bodies to a fixed point, and answers `Unknown` for any storage path
it cannot follow.

The rule that is easy to get wrong is the cast. A cast is only alias-transparent when EIR
lowering ELIDES it, and `lower_cast` elides exactly one shape: `(string)` over a value whose IR
type is already `Str`, which compiles to nothing at all. Every other cast emits `Op::Cast`,
whose backend helpers write into storage independent of the source — `(string)` over a boxed
`mixed` COPIES the payload into a fresh allocation, and `(array)` allocates even when its
operand is already an array. Treating every cast as transparent is what made
`function f($v) { return (string)$v; }` leak a full copy of the string on every call
(issue #700).

So the pass has to answer a question the declarations alone cannot: is this operand's slot a
bare `Str` RIGHT HERE? It tracks that in `str_slot_locals`, a flow-sensitive set of names
alongside the provenance map:

- It is **seeded** with the visible parameters declared exactly `string`. Only those get a bare
  `Str` slot in the first place.
- It is **never gained**. A local is boxed Mixed whatever is written into it — `$x = $s` over a
  `string` parameter still lowers through `mixed_box` — so no assignment can add a name.
- It **shrinks** when a `string` parameter is assigned something that is not itself bare-`Str`
  (a `mixed` parameter, or a boxed local such as `$c ? $p : $q`), and when the name is bound by
  reference, since `&` writes are not visible as ordinary assignments. `++` and `--` also
  remove the name because EIR stores their result in a boxed `Mixed` slot.
- It is **intersected** at every control-flow merge: a slot counts as bare `Str` after an `if`
  only if it was one on every path into that point.

A `(string)` cast is a candidate passthrough only when its operand is still in that set. The
lookup sees through exactly the wrappers `expr_alias` treats as transparent — `@$s`, a named
argument, a spread, and an already-elided inner `(string)` — so `return (string)@$s` and
`(string)(string)$s` behave like `return (string)$s`. If the two disagreed about which
expression "the operand" is, the result would be a use-after-free rather than a leak.

Assignment expressions require their result storage to be checked as well. For a variable
target, EIR reloads the target after storing the source; `(string)($a = $b)` borrows `$b` only
when `$a` still has a bare `Str` slot and `$b` also supplies bare `Str` storage. A boxed target
such as a `mixed` parameter, or a `string` parameter boxed by an earlier increment, causes the
outer cast to copy. For a simple array element or other non-local target, EIR reads the
explicit result target after the write; when that is the original bare `Str` source, it
remains borrowed. The provenance analysis applies any target-stabilization prelude before
classifying that result target.

Passing that gate is necessary but not sufficient, because the slot can be bare `Str` while
holding a DIFFERENT parameter's storage:

```php
function f(string $a, string $b): string { $a = $b; return (string)$a; }  // borrowed from $b
function g(string $a, mixed  $b): string { $a = $b; return (string)$a; }  // a fresh copy
```

In `f` the storage now in `$a` came from another bare `Str` slot, so `$a` stays in the set, the
cast is still elided, and the summary names `$b` — the provenance, not the index the operand
was spelled with. In `g` the assignment widened `$a`, it leaves the set, `lower_cast` emits
`Op::Cast`, and the caller owns the copy. The second gate therefore re-checks the provenance
itself: only one whose every parameter was declared `string` keeps the passthrough. Anything
else answers `None`, and an `Unknown` provenance stays `Unknown`, because that is the one case
where claiming independence would be a use-after-free rather than a leak.

### Type narrowing (`is_*` / `instanceof` / strict-comparison guards)

**File:** `src/types/checker/stmt_check/narrowing.rs`

Inside an `if` (or ternary) guarded by a type predicate, the checker narrows the guarded binding's type for each branch. `is_int`/`is_integer`/`is_long`, `is_float`/`is_double`, `is_string`, and `is_bool` narrow to the corresponding scalar; `$x instanceof Class` narrows to that class; `is_null($x)` and the strict comparisons `$x === null` and `$x === false` (in either operand order) narrow to `null` and to the literal `False` subtype respectively. `$x !== null` / `$x !== false` and single-operand `isset($x)` are the same guards with the branches swapped, so a leading `!` on them cancels out. The then-branch sees the guarded type and the else-branch sees the complement (a `Union` drops the matched members); a leading `!` swaps the two. The false-sentinel case preserves the literal `false`: after `if ($x === false) { throw ...; }`, an `int|false` value continues as plain `int`, while a full `bool` member is not stripped.

`is_resource($file)` keeps the resource members of a union and preserves their kinds.
For example, a `catch` can see `null|resource<stream>|bool` when the `try` assigns
`fopen()` to a local initialized to `null`. The true branch sees `resource<stream>`
and can call `fclose($file)`. The false branch keeps the original union because a
closed handle also fails `is_resource()`. When a guard selects a single resource
from boxed storage, the checker keeps it in a one-member union. This lets a function
with an inferred return type pass the live handle and its ownership to the caller
instead of returning the numeric resource ID.

`is_real` is an extension float guard only where extensions are enabled. A physical PHP
statement under `--strict-php` does not narrow through a user function named `is_real`;
LFC statements retain the builtin guard even under that flag. Both statement checking
and the mixed-storage pre-scan install each statement's `source_mode`, so a function's
guards and boxing warnings do not depend on whether its caller was written in PHP or LFC.

The guarded receiver may be a variable, a simple instance property (`$var->prop`, `$this->prop`), or a simple static property (`self::$p`, `Cls::$p`). `static::$p` is never narrowed, because late static binding can select a subclass that redeclares the property. Property narrowings are stored under a synthetic environment key and are conservatively dropped after anything that could mutate the property — a property assignment, any call, or loop-body entry — and dropped per-object when the root local is rebound. A call keeps the narrowing of a `readonly` property of `$this` (declared `readonly` or in a `readonly` class): an initialized readonly property cannot be written again, and `$this` cannot be rebound. Any other root may be rebound by the call (a by-reference parameter, a `=&` alias, a global, a by-reference closure capture), and PHP 8.3+ can reinitialize a readonly property while cloning, so a call drops the fact for every other root and in any hierarchy that declares `__clone`. Properties backed by PHP 8.4 `get` hooks or `__get` are never narrowed, because two reads may produce different values. Guard detection never raises a diagnostic of its own: a receiver whose type cannot be inferred is simply not narrowed.

Compound guards are composed in `src/types/checker/stmt_check/narrowing/conditions.rs`. Each guarded binding has true and false types. The right operand is analyzed under the left operand's true facts for `&&`, or false facts for `||`. The two paths that can produce false for `&&` (or true for `||`) are joined, so facts that hold on only one path do not escape. Negation swaps the outcomes recursively. Statement branches, ternaries, while bodies and short-circuit operands consume the same guard sets.

A `match (true)` arm is checked under the condition that selects it: every earlier label is false and one of its own is true (`src/types/checker/inference/expr/match_true_guards.rs`). `match` compares strictly, so a label that is not a `bool` proves nothing about its operand. A `while` loop without a reachable `break` ends only when its condition is false, so the guarded locals keep that complement after the loop, unless it is only the `null` or `false` the loop waited for, or an alias lets a later call rewrite the local (`keep_loop_exit_complement`).

A right operand that is not a known pure predicate can still run code, so the earlier facts are kept one binding at a time. `src/types/checker/stmt_check/narrowing/operand_writes.rs` walks the operand and collects the locals it can rebind directly: assignment targets, increments, `unset` operands, arguments bound to by-reference parameters and by-reference closure captures. A function call consults the callee's signature; a method or constructor call is resolved by name across every known class and interface, so an argument counts as written when any method of that name takes it by reference. A fact about a local survives when the operand does not write that local and the local has no alias (`local_binding_is_unaliased`), because code behind a call can reach a local only through an alias. A reference element of an array literal is such an alias (`$bucket = [&$x]`, recorded in `Checker::reference_element_locals`): the array carries the shared cell into any callee, by value as well. This is what lets `$path === false || !is_dir($path)` and `$value !== false && accepts($value)` narrow `$path` and `$value` after the condition. Facts about property places are always discarded by such an operand, since any user code may write them. An operand the walk does not understand (`eval`, `parse_str`, a `match`, an include) discards every earlier fact. So does a call whose callee is named by a value (`$f(...)`, `(expr)(...)`, `call_user_func` with anything but a literal function name): a callable string the compiler resolves can name `eval`.

Local coalescing assignments retain the existing assignment compatibility checks, then publish the non-null part of the binding when the default excludes null. A default that may execute joins its effects on other locals, just like an ordinary coalescing expression; a stable already non-null target keeps the skipped-default state. This changes the local's flow view while its nullable parameter storage remains available to EIR lowering.

Boolean inference carries guard summaries forward through associative chains instead of recomputing each growing prefix. Ternary branches keep their original storage contracts while checking narrowed reads; divergent guard complements retain that contract after the region closes. Compatible stores preserve the read view and storage representation; widening or rebinding (`unset`, destructuring, `foreach`, catch variables, `=&`, `global`, or `static`) ends the retained contract. Retained storage is consulted only while it still contains the binding's current type. Reference captures restore the cell's storage type before checking the closure and invalidate the enclosing read view. Reference validation uses the storage type in both its checks and diagnostics. A non-null object or mixed reference call keeps the established Mixed output view for callers whose guarded storage is already boxed; it does not restore a narrower nullable read contract after the call. Statement and expression forms share union EIR storage preservation for coalescing and compatible assignments. Lazy branch-result typing retains tagged locals' semantic `int|null` alternatives when choosing merge storage.

Non-assignment effects, including increments, reference-output calls and builtin output parameters, retire active guard origins and discard retained storage when the new type requires a wider representation. A guarded `mixed` reference argument to a registry builtin publishes the same promotion metadata as a user call. Nullable integer updates use checked arithmetic once a guard or coalescing has proved the read is an integer; static `settype()` honors the approved reference-cell promotion before writing.

Conditional expression arms snapshot their guarded storage and narrowing origins through `src/types/checker/inference/expr/conditional_flow.rs`. Nullsafe member names and arguments snapshot every visible local, retaining both skipped and evaluated writes. EIR nullsafe chains observe local representations after evaluating the base and at segment boundaries, then publish a shared read representation for every possible continuation. Integer/null alternatives retain their semantic union for the existing tagged local-load ABI; plain pointers retain address storage. Other differing alternatives use boxed storage. Each alternative is checked with its entry contracts; its exit types are joined for existing guarded locals after all alternatives are checked. Match and short-ternary result types are inferred before publishing these joins. Tagged integer/null storage is preserved only for compatible integer/null representations, so dynamic mixed defaults and boolean stores can widen the slot.

`if` and `while` also join writes to previously guarded locals before restoring their temporary read views. A store that may contain null consults the retained binding even inside a nested guard. Reference validation prefers this compatible physical contract over the nested guard's read origin, which may already be non-null.

The snapshots include boxed and tagged locals that a new guard can narrow. This keeps checked integer increments and other widening writes visible after the first guard on a variable, before a later reference call chooses its storage ABI. Merely opening a guard does not count as a write, and an untouched terminal guard retains its complement.

`binding_flow.rs` tracks `definitely_bound_locals` independently of assignment compatibility, binding depth and physical storage. Parameters and captures seed each function-like scope. Successful stores establish presence; `unset` and opaque eval effects invalidate it. Flow snapshots intersect presence across reaching branches, loop exits, switch entries and exception continuations, including skipped paths. Pure inference and diagnostic-only alternatives restore the entry set. A missing nullable binding retains null in its read view even when another path completed a fallback. A successful non-null store to a previously missing stable local retracts that null alternative while retaining its physical contract, including when another branch used the same counter or stream name. A declared non-null packed record field read (`$cells[$i]->first`) counts as such a store: it reads raw memory at a fixed offset and never yields null. A stable non-null guard can establish presence on its own path. Raw scalar locals retain their existing compatibility behavior.

`CheckResult::local_value_read_types` joins authoritative value contracts by body scope, source span and local name. An integer projection requires a stable binding, definite presence and a checker-recorded tagged storage contract refined by a guard or fallback. An inferred integer array-element type alone does not exclude a missing-key null. Storage-analysis probes do not publish executable facts and restore deferred top-level null-probe roots after speculative inference. Checker-owned callback argument placeholders are present by construction. EIR loads the physical tagged slot or reference cell before applying a proven integer projection. Nullable captures retain the pair. An unstable integer guard instead captures the actual value as boxed `Mixed`, so the closure preserves null, accepts existing dynamic scalar bindings and verifies declared integer returns through the normal runtime boundary. Nonparameter tagged frame locals initialize to canonical PHP null before any branch can skip their first store. Runtime closure descriptors store and reload both words, plan hidden arguments with the physical representation and mark inline scalar captures separately from boxed heap owners for release and GC traversal.

An empty array on a skipped loop-entry path is neutral when joined with a populated hash. Its return boundary can materialize the empty hash representation, so generic array return inference preserves the hash shape instead of falling back to indexed storage.

Strict null comparisons select a known arm at statement entry only when they directly read a stable, definitely-bound local whose nullness is established. A non-null value needs a retained checker refinement. Assignment comparisons are narrowed after their operand effects, so entry-arm selection cannot use the target's previous value. An inferred array-element type alone cannot remove a reachable null path, including a later loop `break` that carries a different return type. Ordinary and coalescing stores into nullable bindings retain null when their RHS lacks a non-null value guarantee. Fresh values, declared non-null returns, retained stable local refinements and audited builtin contracts can establish that guarantee. The store proof also follows returning ternary/match arms, coalescing defaults, simple assignments and suppression wrappers, and recognizes non-null scalar operators, constants and declared property contracts. An array-element or untyped-property read alone cannot establish it. Loop source filters apply inside composite results as well.

Same-type raw contracts record value proofs separately from boxed and tagged physical provenance. A raw proof alone does not promote a mutating builtin's array argument to a Mixed cell. For retained nullable storage, the shared semantic descriptor identifies reference operations that leave an array on successful return; their outputs preserve the non-null array family while arbitrary Mixed-reference writes still erase that read view. Function, method and closure checking seeds those proofs from declared unboxed parameters in the actual body environment. Unproved replacement ends the proof. Conditional publication drops raw proofs introduced after entry or affected by a branch write, including names absent from the tracked read set. Continuing loop writes, reference outputs and binding removal retract raw entry proofs. Reachable catch-variable bindings count as object writes when their handler can reach another iteration; a handler ending in a terminal break or return does not change a later loop header. Handler reachability shares the exception analysis and uses conservative loop-local retirement bounds, so an unused throwing destructor does not make scalar assignments throw. A finite type-node budget widens recursive bounds to `Mixed` before later iterations can duplicate them. Catch binding and `global` rebinding record destruction of the previous value; a catch-binding exception escapes to outer handlers, and the same edge keeps those handlers alive during AST pruning. Reachable catch bindings join those bounds to a fixed point; reference exposure, by-reference foreach roots, global/static cells and opaque writes prevent scalar retirement proofs. Inline callees discard the caller's local bounds. Backedge stores into retained nullable storage use the same non-null value guarantee as ordinary stores before joining loop-header reads. A copied source keeps its entry proof only if no assignment, reference output, binding removal or opaque caller-local effect in the loop can write it; physical tagged storage remains intact. A `finally` join retains a raw proof only when the after-state still carries it; joining physical storage cannot recreate one that a write killed.

Sibling clauses restore raw proofs from the evaluated condition prefix before checking the next condition or body. This preserves condition writes that kill or establish a proof, while branch-body proofs stay local to that branch. Nullable frame storage introduced by a sibling remains available without replacing a proof established by the condition. Optional include-once bodies retain only raw proofs also present at entry. Pure assignment and ternary inference, and diagnostics for a proven-skipped coalescing default, preserve definite presence, guarded storage and narrowing origins. An inferred non-null type without a retained value proof uses conditional-flow effects for its possibly evaluated default. Default null widening applies only to nullable destination contracts; compatible raw destinations keep their existing checks.

Switch arms start from the complete flow snapshot after their own case expression has been evaluated. Multiple labels for one arm join their evaluated prefixes, and body fallthrough joins that direct entry separately. Later case expressions cannot supply value proofs to an earlier matching arm. The unmatched/default path, physical storage analysis and strict assignment replay still use the state after all labels.

The back-edge scan also records whole-local `unset` operations and opaque eval/extract effects independently of narrowed storage. Before checking a loop body, those possible continuing paths retract definite presence and join nullable entry reads with null. Terminal paths do not contribute these kills. A new fallback at the top of the body can establish a fresh integer proof for that iteration. Speculative loop inference restores the entry presence set before publishing the resulting facts.

Loop storage analysis also carries the physical tagged-integer provenance of coalesced reads. A checked update adds the float alternative before the loop body is checked, so an earlier reference call sees the boxed loop representation. This contract is limited to narrowed tagged reads or integer-update evidence, uses precise checker expression types, and is emitted only for a numeric union. Ordinary nullable bindings keep their nullability when unrelated writes require different storage. Numeric joins retain null where it remains possible; compatible integer-only stores keep their tagged representation. Overwrites of scalar slots retain deferred slot retirement even before a later widening store or branch join is lowered: final boxed storage also boxes the entry value and earlier stores, whose owners must be released. The backend prunes this retirement when storage remains a raw scalar or inline tagged pair.

Loop reads and storage writes are joined separately. `loop_flow.rs` saves numbered break and continue edges for loops and switches before a branch restores its guard scope. A level-one switch continue joins the switch exit; higher levels still target the enclosing construct. Forward case checking and backward write analysis both place the default arm at its source position before following fallthroughs. Every case expression also inherits the default entry liveness, since failed labels can reach that body regardless of its source position. Only paths that reach the following statement determine its read view; writes on terminal loop paths still affect physical storage and the environment after the loop. Pending loop and switch jumps contribute to the input environment before a finally body is checked. `finally_flow.rs` also saves return and throw states before enclosing guards restore their fallthrough views. Operation-boundary queries reuse the optimizer exception summaries, excluding operands already evaluated in source order, so implicit throws and calls returning `never` contribute their current states. Case-insensitive free-function lookups use declaration-name indices shared across summary iterations, so builtin misses do not scan all user declarations. The checker maintains separate folded-name indices for signatures, declarations, variant groups and externs; publication and removal helpers update the matching index while lookups always read current signatures. Declared `int` returns record the EIR verification boundary for `Mixed` and float source representations as catchable `TypeError` edges. Callable effects, exception summaries, pruning and dead-code elimination share lexical return contracts, including closures. Untouched native parameters and declared callee results avoid unnecessary guards; user declarations take priority over builtin return metadata, and `never` calls have no return value to validate. First-match catch boundaries retain handled throws even without a finally block. Each handler starts from its own incoming states, and normal try/catch exits join before the finally or following statement. Direct catch-body coalescing can restore a non-null read. Exceptions raised inside a catch cannot be handled by a sibling catch. Known strict null guards exclude impossible normal exits only for stable locals; reference captures, aliases, globals, statics and eval remain conservative. Statement-owned string conversion, mutation and cleanup throws also feed the handler snapshots. A declared `never` call keeps its operation and operand throws but has no discarded result to retire afterwards. Iterator callbacks record both the entry and joined normal/continue back edges. Scalar overwrite cleanup uses a trusted retired type; externally writable bindings keep the conservative destruction summary. Pipe operands, reference-binding receivers/indices/calls, and typed, constant and static initializers visit the effects walk at their evaluation points. The fallback operand walk is exhaustive over AST variants: dynamic/generic construction, instanceof, clone, yields and object-class queries retain nested writes. Contextual callbacks defer literal closure/callable signature checks while still evaluating nonliteral arguments and bound callable receivers. Reference-source shape checks then reuse pure type queries without revisiting effects. Reference rebinding also accounts for retiring its old target. Assignment expressions expose the assigned value type independently of the merged storage contract. Nullsafe names/arguments join the skipped path; match results join each possible matching-label state, with failed-label effects carried to later labels/default. Nonlocal expression assignments include their setter/store exception edge. Function-like scopes isolate these snapshots, and nested finally effects update pending outer exits while preserving new exits raised by the finally itself. Finally effects also apply to those jumps afterwards, while a returning finally overrides them. After validating that all-input environment, normal continuation restores fallthrough-only reads for stable locals the finally cannot write, or whose recorded source-point stores preserve the same view; physical storage still includes every path. Compatible local copies form an invariant, and losing a source fact also drops dependent copies. Restoration only narrows the current view, so stronger facts established by the finally itself survive. Literal-only observations cannot mutate exposed reference cells. Reference outputs, captures, rebinding and opaque caller-local writes remain conservative. Container writes also block restoration of a stale element view. Direct indexed stores and appends merge element types after operand effects while retaining incoming nullable reads and physical slots. A normal-entry array guard can restore an updated non-null continuation view only when the finally has no whole-binding writes, reference invalidations or opaque caller-local effects. Native array builtin operands preserve a single concrete nullable array/hash payload through the existing typed container coercion, retaining element and key types. Runtime-layout PHP arrays still use the array-values path for value-only builtin operations. Indexed string-array chunking remains unsupported and produces a source-located lowering diagnostic on every target. Loop exits retain the entry alternative only when the construct can skip its body. Do-while and statically true or absent loop conditions join their actual exits; back edges of an unconditional loop contribute storage requirements without becoming exits. Each switch arm starts from the join of direct switch entry and a reachable preceding fallthrough, so an earlier break cannot narrow a later arm. An exhaustive switch also joins actual exits, and only its final arm can fall through out of the construct. Loop and switch exit snapshots track raw locals and fresh bindings as well as guarded or boxed locals, so writes on break and continue edges remain in inferred return and array element contracts even when a surrounding try, catch or switch restores its own entry snapshot. Property refinements remain excluded from loop snapshots. Rebinding drops the old storage and origin metadata, while its logical read joins are rebuilt from actual exits where the new binding remains defined. The previous entry binding does not override a foreach or destructuring binding. Strict local assignment replay is separate from these read joins: it starts from the incoming physical bindings, merges actual stores across arms, and excludes guard-only read refinements.

`loop_backedges.rs` selects writes that can reach another iteration. Before checking the body, compatible non-null stores preserve an entry refinement, while potentially nullable stores and normalized reference-call outputs widen it. The scan includes updates and repeated conditions, skips returned or broken paths, and counts nested loops and switches. Explicit reference aliases and by-reference closure captures created on continuing paths restore the retained nullable read type at entry. A for-update is checked after ordinary and continue body paths, in execution order, with their joined physical storage. New tail bindings are published afterwards; update-only locals are also seeded from fixed-point analysis for reads on later iterations. Counter increments in a for-update contribute their `int|float` semantic view to body reads from later iterations without evaluating the update early. This read view is separate from the numeric storage replay that can prove a bounded counter stays an integer. Nullable-store preservation applies only to an existing nullable binding; final checker facts must not impose that representation on a fresh first store.

Incoming references, explicit aliases and previously created by-reference captures keep fixed tagged cells. Their checked integer updates stay `int` on normal continuation and diagnose overflow, so the checker retains their nullable reference contract. Captures are recorded in source order and scoped to the current binding; a later capture does not change the storage of an earlier update.

The foreach checker records binding-retirement exceptions after publishing the value and then the key through `stmt_check/foreach_bindings.rs`. It captures the displaced value's type after source evaluation, before this statement introduces a reference alias; aliases that already existed remain conservative. EIR fetches current and key before either binding is published, so iterator callbacks observe the old bindings. Concrete iterator method results transfer their returned owner into the boxed runtime cell. Fetched operands stay rooted through callbacks and stores, then retire before the displaced owner; each displaced value remains rooted until its replacement is visible to a throwing destructor. These edges exist even when a `break` or `return` prevents a back edge. Their snapshots mark the published names as present, while the ordinary loop-entry presence is preserved for a source that executes zero iterations. Literal-empty arrays add no binding-retirement edge. Concrete arrays with non-throwing element cleanup have no pre-binding iterator exception; operand effects retain their own source-point states. Object and opaque iterable callbacks, warnings, and potentially throwing source cleanup retain conservative pre-binding states.

Retirement pins read the physical frame occupant after an `unset`, rather than loading an object slot as raw null. A by-reference foreach reads its prior payload through the runtime reference representation on every backedge; first-entry cleanup clears the initial raw slot before that read. An `Iterable` read view over an existing boxed reference-local retains dynamic array dispatch. Concrete object and unboxed iterable sources keep their unsupported-by-reference diagnostic.

Object guards preserve a known subclass when probing its parent class or an implemented interface. The completed-store proof also recognizes the typed `ArrayValues` runtime operation: its broad catalog return describes argument-dependent element types, while successful execution always returns an array. Exception summaries are initialized only after successful declaration-schema validation, before callable bodies; malformed inheritance retains conservative exception flow and its normal diagnostics.

Nullable boxing alone does not establish a prior reference binding. A null-guarded `?iterable` parameter without an earlier boxed-reference promotion retains the by-reference foreach diagnostic, including an Iterator whose first `valid()` result is false.

A guard-only read view leaving its lexical scope must contain only values representable by its logical input, using `type_contains_values` rather than coercive argument compatibility. `NarrowedLocalOrigin::read_input` retains the read before that individual guard, independently of the outermost physical assignment origin. A nested guard closes an incompatible unwritten input view before saving its own input. Exit snapshots retain the captured guard and physical storage alongside the contained read. A join inside an enclosing guard can recover that guard only for the same unwritten binding revision; real stores advance the revision, including stores made before a fresh nested guard. Catch and finally inputs use the guard scope at their try statement's entry rather than the state left by a sibling path. This covers single and multiple continue edges while preserving contained nullable refinements, inner object capabilities and actual stores made before or inside a guard. Ternary and short-circuit regions also close incompatible views before their origin scopes end.

Conditional joins also accumulate guard-region stores from every alternative, including terminal paths. Publishing a read-only join retains its active guard origin while an actual store ends it. This keeps an inner conditional from treating its own read-view publication as a write to an enclosing guarded binding. Match labels, numbered arms and the default project their incoming snapshots into the original match-entry guard scope before restoring them. Failed-label effects still reach later labels and the default, and a changed binding revision prevents that projection from reviving a guard after a real store.

#### Lazy initialization (the singleton shape)

A completed `$this->p = <non-null>` or `self::$p = <non-null>` write re-establishes the fact for that place, recorded as the property's *declared* type minus `null` (never the assigned expression's type — a declared property coerces what it stores). When a single guarded clause both falls through and wrote its guarded place, the type after the `if` is the union of the then-branch exit fact and the guard complement instead of the pre-`if` type. Together those make PHP's lazy-initialization idiom check:

```php
class S {
    private static ?S $inst = null;
    public static function get(): S {
        if (self::$inst === null) { self::$inst = new S(); }   // then-path: S
        return self::$inst;                                    // else-path: S  =>  S
    }
}
```

The `!isset(self::$inst)`, `self::$inst !== null` early-return, `self::$inst ??= new S()` and `$this->p ??= ...` spellings all reach the same fact. An intervening call still drops it, so a genuinely unsound program (`self::wipe(); return self::$inst;` — a `TypeError` under PHP) stays rejected.

Return-type validation is flow-sensitive against these facts: each `return` records the type it had where it was checked (`Checker::flow_typed_returns`), so a narrowing established halfway down a body is not applied to a `return` that executes before it.

A nullable object copied to an unaliased local can use the same join. For example, `$service = $this->service; if ($service === null) { $service = new Service(); $this->service = $service; } return $service;` leaves a `Service` on both exits and satisfies a `Service` return declaration. Compatible object exits retain their shared parent or interface type when initialization constructs a subtype. The join retains the local's nullable physical storage separately from its non-null read view. A nested optional assignment, a nullable replacement, or an explicit null write on either exit keeps the return nullable. Nullable writes consult storage retained in either the guard origin or the guarded-storage map, so an `else` complement cannot hide a null replacement. A completed non-null store also preserves that physical contract when recording a value proof, allowing a later null store in the same branch to invalidate the proof.

Narrowing applies across `if`/`elseif`/`else` chains: each subsequent clause (and the `else`) sees the accumulated complement of the previous guards. A chain with no `else` whose every clause body always diverges (`return`, `throw`, `exit()`/`die()`, or a call to a function declared `: never`) narrows the statements after the entire `if` construct to the accumulated complement. This is what makes the common "overload" shape type-check:

```php
function set($x): void {                 // $x inferred int|Foo from the call sites
    if (is_int($x)) { $this->n = $x; }   // $x is int here -> stored into an int property
    else { $this->o = $x->run(); }       // $x is Foo here -> method dispatched on its class
}
```

Narrowing preserves the variable's runtime storage. Codegen coerces boxed `Mixed` values where the narrowed type is required, unboxing scalar uses and dispatching methods on `Mixed`/union receivers by runtime class id. For an interface receiver already stored as an object pointer, the checker carries the receiver type at each property read or method call into EIR. A guarded read can therefore select a concrete class's property or a derived interface's method while the local slot keeps its original interface type and ownership. The shared local-load storage predicate accepts these different object names as the same pointer representation, so codegen performs no conversion and cleanup treats the refined load as a borrowed slot view. These facts are keyed by body scope and source node; conflicting flow-sensitive checks disable the refinement for that use. Preliminary loop-storage inference omits guards and narrowed capture types, so it cannot publish receiver facts for the queried body or its lexical closures. Independently checked callees retain their own facts; the named-function context distinguishes a user function called `main` from the program entry scope. Receiver observations are retained when a property result is already narrowed and when `isset()` bypasses ordinary read inference. Silent probes choose their class and initialization check from the checked receiver view before any property read; ordinary reads still raise for uninitialized typed properties. Named, literal dynamic and runtime-name property reads, including their nullsafe forms, consume the same checked receiver view. Dynamic probes carry a nullable result and their shared slot-state guard yields null for an uninitialized typed property. Buffer probes retain their element type and use a raw missing-handle sentinel, since boxing a buffer discards the layout required by later element access. Reassigning a narrowed variable inside a branch replaces the narrowed binding with the assigned type, and it invalidates any property narrowings rooted at that variable.

Property assignments and `unset()` record the same checked receiver view. A write records its receiver before inferring the RHS, and lowering applies that view before choosing the destination type or evaluating the RHS. Runtime-name writes also refine the receiver before evaluating the name. Removal selects its supported storage shape and magic behavior from the checked view before lowering the receiver once. These operations retain the existing receiver leases, readonly checks and exception cleanup; they do not read a property's value just to remove it.

Silent classification resolves instance and static property receiver types from class metadata before applying the checked view. Dynamic unset names use declared user/extern return types and retain existing builtin string hints, because a generic builtin contract may be wider than a checked string result.

Static write chains fetch their receiver after evaluating the RHS and runtime name. Those effects can replace the object after an `instanceof` guard, so delayed interface receivers use a temporary boxed runtime view instead of applying the earlier concrete-class fact. The static slot keeps its declared interface type. Each selected child transfers the receiver lease to the next view, preserving cleanup on both normal and exceptional paths.

#### Stores that narrow a union, and the joins that keep them

A plain `=` into a union-typed local records the stored member as the read view (`store_narrowing::narrow_local_to_stored_value`, called from `check_assign_value_type`), exactly as a coalescing store does: `function z(DateTimeZone|string $tz): DateTimeZone { $tz = new DateTimeZone('UTC'); return $tz; }` returns the object. The union stays the slot's contract in `Checker::guarded_union_types`, so codegen keeps the boxed slot and a later store of another member is still measured against the union. The store qualifies only when it is proved non-null (a checker type alone is not a proof: `$x = $a[99]` reads null under a `string` type), strictly narrower than the union, and made to a local that passes `local_flow_read_is_stable`. The arithmetic `int|float` union is left alone: it is the checker's model of integer overflow rather than a choice of members, and the loop-storage analysis reads a counter reset by `$i = 0` with that type.

Three joins carry that fact out of a conditional:

- **`if` ... `else`.** No path skips the construct, so `exclude_conditional_read_entry` drops the entry view from the read join and the arms alone decide it. Physical storage still joins with the entry contract. `observe_flow_snapshot` marks a local changed whenever an arm's read differs from the entry view, even when the join equals it: the shared environment otherwise keeps the LAST arm's narrowed view, and `if ($b) { $tz = new DateTimeZone('UTC'); } else { $tz = 'x'; }` would read `string`.
- **A single guarded `if`.** The then-branch exit joins with the guard complement, as in the lazy-initialization shape above, for any union a stable local holds.
- **An `if`/`elseif` chain without `else`.** `stmt_check::chain_join::ChainJoin` joins what every clause that falls out of the chain left with the fall-through, which holds the complement of every guard instead of the entry type. `function wrap(int|string|array $v): array { if (is_int($v)) { $v = [$v]; } elseif (is_string($v)) { $v = [$v]; } return $v; }` leaves an array on all three paths. Its candidates are the union-typed stable locals the conditions name; one qualifies when a guard narrowed the union it entered the chain with (a condition that rebinds it first does not) and a falling-through clause left something other than the view it started with. A clause that cannot fall through contributes no exit, and a chain whose clauses all diverge keeps the complement itself.

Every one of these publishes only a join strictly narrower than the union (`Checker::union_join_is_narrower`, judged by value so a reordered union is not narrower), and only as a read. `Checker::publish_narrowed_union_join` runs after the conditional flow is published and keeps a contract wider than the union the construct started with: after `if (is_string($x)) { return; }` the slot of an `A|B|string $x` still holds `A|B|string`, and a join over the remaining `A|B` must not turn a later `$x = 's'` into a rejected store.

The chain join is also what carries a lazily initialized nullable local past its null arm: in `if ($layout === null) { $layout = new Layout(); } elseif ($resize) { $layout->resize(); }` the `elseif` body and the fall-through both start from the complement, so every exit is `Layout`. A property place is not a candidate. Property facts are not isolated between sibling clauses the way tracked local reads are, so a property keeps the single-clause join only.

Guards see `iterable` as `array|Traversable` when it is a union member (`guard_true_part` / `guard_false_part` in `stmt_check::narrowing`): `is_array` keeps the array half and its complement keeps `Traversable`; an `instanceof` keeps the tested class, and the complement of `instanceof Traversable` keeps the array half. The complement of a narrower class keeps the whole member. A lone `iterable` VIEW of a boxed union slot splits the same way, since it is that union's one remaining member (`local_slot_is_boxed_union`); this is what the second guard of `if (is_string($v)) { ... } elseif (!is_array($v)) { ... }` tests. A local typed plain `iterable` is left alone: its raw slot is not read per member, so the backend could not read it as one half.

Two things make the stores in those chains provable. `stored_value_is_non_null` accepts `explode()` and `iterator_to_array()` results: their catalog return is `mixed` because the element types depend on the arguments, while a successful call always returns an array (a zero-length separator and a non-traversable source raise instead). And the lowering hands `iterator_to_array()`, `iterator_count()` and `iterator_apply()` the raw payload of a boxed source (`ir_lower::expr::boxed_iterable_source`): a union-typed local stays in its boxed slot when a guard narrows it to `iterable` or to a `Traversable` object, while those helpers dispatch on a raw array, hash or object pointer, so an `Op::MixedUnbox` to `iterable` bridges the two on every target. `iterator_to_array()` qualifies only for the mixed-payload results its helper builds from an `iterable` source, so a source typed as an array with raw elements keeps its existing lowering.

#### Assigning inside a guarded region

A guard publishes its view by OVERWRITING the environment entry, which is right for reads but wrong for the store in `$g = glob($dir . "/*.meta"); if ($g === false) { $g = []; }`: `merge_local_assignment_type` saw `false` on the left, `array<never>` on the right, and reported `cannot reassign $g from false to array<never>` — on the commonest fallback idiom in PHP (issue #509). The binding is `array<string>|false`, which holds an empty array, and no slot is abandoned, so there was nothing to reject.

`Checker::narrowed_local_origins` carries the missing half. `control_flow` opens an entry for every name it narrows (`enter_flow_narrowing`), recording the type the binding held before the guard plus the view the guard published; a failed merge is re-measured against that origin, and if the binding holds the new value the store is accepted with the assigned type going into the environment. Three rules keep it honest:

- **The origin is the outermost one.** Nested guards keep the first entry's origin, so a store inside `if (is_scalar($x)) { if (is_float($x)) { … } }` is judged against `$x`'s own type rather than against another guard's view.
- **The complement re-opens the view.** An `if`/`elseif`/`else` chain narrows twice per guarded clause — to the target for its own body, then to the complement for the clauses after it — so `republish_flow_narrowing` records the second one and the `else` side of the idiom is recognised too.
- **A store ends the guard's authority.** `record_store_over_flow_narrowing` clears the view as soon as the region binds the name, so the SECOND store in a region is measured against what the first left behind. Without it, `$a = 1; if (is_string($a)) { $a = "x"; $a = 2; }` would be accepted outright instead of reaching the branch-divergent `Mixed`-storage rule above and its `--strict-locals` error — comparing the view to the environment is not enough to tell the two apart, since the store in that example leaves `string` behind, which is also what the guard published.
- **And it travels outward.** The enclosing region CONTAINS the closing one, so a store the inner one made is a store the enclosing one made: `exit_flow_narrowing` clears the restored entry's view too. That fact is `NarrowedLocalOrigin::stored_in_region` rather than `view.is_none()`, because a complement re-opens the view and the store still has to be remembered — including for a single-clause `if` with nothing after it, where the complement is published to an empty rest-of-chain. Without it, nesting was a way around the previous rule: `if (is_string($a)) { if (is_float($a)) { $a = 1.5; } $a = 2; }` was accepted while the same two stores written flat were not.

Entries are per body (`enter_local_binding_scope` takes the map, so a closure checked inside a guarded branch starts empty) and are closed when the construct ends, including when its complement is kept for the statements after it: those are ordinary straight-line code, where a store that does not fit takes the depth-0 re-bind path instead.

`mixed_storage_scan` already replayed a name's stores against the BINDING rather than against each guard's view (`guard_region_is_transparent`), so this brings the checker into line with the pre-scan rather than teaching it something new.

## Diagnostics and warnings

The checker is no longer strictly first-error-only. Many passes now accumulate independent semantic errors and return them as a grouped diagnostic instead of aborting immediately on the first failure.

After successful checking, elephc also runs a warning pass over the AST (`src/types/warnings/`). Current warnings include:
- unused local variables and parameters
- unreachable code
- suspicious OOP declarations, such as `final private` methods (never overridden, so `final` is meaningless outside `__construct`)

Warnings are returned through `CheckResult` and printed by the CLI without failing the compilation.

Checker errors and warnings carry only a `Span`. Each file the resolver or the autoload pass lexes gets its own source identity, and `Span::register_source_path` records which physical file that identity came from; `print_error` / `print_warning` prefer `Span::source_path` over an explicit file tag, so an entry-file tag cannot rename a position in another file. The pipeline registers the entry path before frontend processing, making positioned diagnostics print as `kind[file:line:col]`. Class schema errors (circular inheritance, extending a `final` class, duplicate or unknown parent classes) point at the class declaration.

The discarded autoload prelude probe restores only thread-local source IDs and anonymous-class numbering. Synthetic spans and hidden value-include temporaries use monotonic process-global counters, so a probe cannot recycle identities allocated by another compiler thread. Gaps left by discarded work do not affect PHP values or name resolution.

### Lookup indexes

Large programs (thousands of classes) made several per-member scans of the whole class table dominate checking time. The checker keeps lazily built indexes for them, each stored with the `classes.len()` it was built for, so registering a class invalidates it:

- `class_children_index`: direct subclasses per parent, used by `class_and_descendants` for late-bound `new static` targets.
- `method_impl_users_index`: the classes whose method table dispatches a given `(implementing class, method, is_static)` to that implementation, to which each checked body's inferred return is copied.
- `property_sharers_index`: the classes sharing a `(property, declaring class)` slot, retyped together by a constructor argument.
- `loop_storage_scope_spans`: the loop spans `loop_storage_types` holds for each scope, so re-walking a scope clears only its own loop contracts.
- `nulled_scalar_locals`: under `--strict-locals`, the scalar type a local held before a `null` store retyped it to `null` or `mixed`, by scope and name. Later stores are still checked against that scalar, so the strict mode keeps its "cannot reassign" error.

Builtin, function and folded-map lookups try the exact key before the case-insensitive scan.

## Where the checker sits in the optimizer pipeline

The type checker sits between an early folding pass and four post-check cleanup passes in `src/optimize/`:

- `fold_constants()` runs first and simplifies scalar expressions that are already statically decidable.
- `propagate_constants()` runs after successful checking and pushes known scalar locals through conservative straight-line and merge shapes.
- `prune_constant_control_flow()` runs only after successful checking and warning collection, so dead branches can be removed without suppressing type errors or warnings that should still be reported.
- `normalize_control_flow()` runs after pruning and rewrites structurally equivalent control-flow shells into simpler AST shapes.
- `eliminate_dead_code()` runs after normalization and removes the leftover unreachable or non-observable statements.

That ordering is intentional. elephc is happy to rewrite `2 + 3` into `5` before checking, but it does not want an optimization pass to make broken code look valid by deleting it too early.

## The global environment

Before checking user code, the type checker pre-populates the environment with built-in globals:

```rust
global_env.insert("argc", PhpType::Int);
global_env.insert("argv", PhpType::Array(Box::new(PhpType::Str)));
```

These correspond to PHP's `$argc` and `$argv` superglobals.

## Interface type checking

Before `ClassInfo` is built, the checker flattens trait composition through `src/types/traits.rs`, builds `InterfaceInfo` entries for every interface, and only then builds class metadata recursively.

```rust
pub struct InterfaceInfo {
    pub interface_id: u64,
    pub declaration_span: Span,             // Span::dummy() for compiler-injected interfaces
    pub parents: Vec<String>,
    pub properties: HashMap<String, PropertyHookContract>,
    pub property_order: Vec<String>,
    pub method_decls: Vec<ClassMethod>,     // source declarations retained for Reflection
    pub methods: HashMap<String, FunctionSig>,
    pub late_static_method_returns: HashMap<String, TypeExpr>, // exact syntax of `static`-typed returns
    pub method_declaring_interfaces: HashMap<String, String>,
    pub method_order: Vec<String>,
    pub method_slots: HashMap<String, usize>,
    pub static_methods: HashMap<String, FunctionSig>, // static interface methods (PHP 8.3+)
    pub late_static_static_method_returns: HashMap<String, TypeExpr>,
    pub static_method_declaring_interfaces: HashMap<String, String>,
    pub static_method_order: Vec<String>,
    pub constants: HashMap<String, Expr>,   // interface constants (PHP 5.0+)
    pub constant_types: HashMap<String, TypeExpr>, // PHP 8.3 typed constants
    pub constant_declaring_interfaces: HashMap<String, String>,
    pub final_constants: HashSet<String>,   // PHP 8.1+ final constants
}
```

For each interface, the checker resolves `interface extends interface` transitively, rejects inheritance cycles, flattens required methods into a single signature map, and assigns a stable method ordering used by runtime metadata emission. `properties` records PHP 8.4 property hook contracts required by the interface, and `constants` carries interface constants inherited from parent interfaces, with PHP 8.3 declared constant types tracked in `constant_types` and PHP 8.1+ `final` constants in `final_constants`. `static_methods` records PHP 8.3+ static interface methods separately from instance `methods`: static dispatch is by class, so they take no vtable slot. Conformance checking requires a concrete implementing class to declare a compatible static method (`Class {} must implement static interface method {}::{}` otherwise); abstract classes may defer.

Interface methods declared to return PHP's late-bound `static` type keep their exact return syntax in `late_static_method_returns` / `late_static_static_method_returns`. Return covariance is honored during conformance: an interface method whose required return names the interface itself (or via `self`/`static`) accepts an implementation that declares the implementing class's own type, as long as the class implements the interface naming that return (directly or through a parent interface).

## Class type checking

After interfaces are known, the checker builds each class so it sees parent-first property layout, inherited method signatures, abstract/final constraints, implemented interface contracts, and vtable slot assignments.

When the type checker encounters a `ClassDecl`, it:

1. **Registers the class** in a `classes: HashMap<String, ClassInfo>` map
2. **Resolves the parent chain** (`extends`) and merges inherited metadata
3. **Records each instance property** with its type (declared when a property type is present, otherwise inferred from default values or constructor assignments) and a fixed offset in the inherited object layout
4. **Type-checks each method body** with `$this` bound to `Object(ClassName)`
5. **Builds `ClassInfo`** containing instance and static property types, defaults, visibility maps, final property/method sets, signatures, declaring/implementation class maps, instance/static vtable slots, implemented interface lists, and constructor-to-property mappings

The `ClassInfo` struct:

```rust
pub struct ClassInfo {
    pub class_id: u64,
    pub declaration_span: Span,        // Span::dummy() for compiler-injected classes
    pub parent: Option<String>,
    pub is_abstract: bool,
    pub is_final: bool,
    pub is_readonly_class: bool,
    pub allow_dynamic_properties: bool, // #[\AllowDynamicProperties] (PHP 8.2)
    pub constants: HashMap<String, Expr>, // user-declared class constants
    pub constant_types: HashMap<String, TypeExpr>, // PHP 8.3 typed constants
    pub constant_visibilities: HashMap<String, Visibility>,
    pub final_constants: HashSet<String>, // PHP 8.1+ final constants
    pub attribute_names: Vec<String>,
    pub attribute_args: Vec<Option<Vec<AttrArgEntry>>>,
    pub method_attribute_names: HashMap<String, Vec<String>>,
    pub method_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    pub property_attribute_names: HashMap<String, Vec<String>>,
    pub property_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    pub constant_attribute_names: HashMap<String, Vec<String>>,
    pub constant_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    pub used_traits: Vec<String>,
    pub trait_aliases: Vec<(String, String)>, // (alias, Trait::method)
    pub properties: Vec<(String, PhpType)>,
    pub property_offsets: HashMap<String, usize>,
    pub property_declaring_classes: HashMap<String, String>,
    pub defaults: Vec<Option<Expr>>,
    pub property_visibilities: HashMap<String, Visibility>,
    pub property_set_visibilities: HashMap<String, Visibility>, // PHP 8.4 asymmetric `set` visibility
    pub declared_properties: HashSet<String>,
    pub property_declared_slots: Vec<bool>, // per-layout-slot typed-declaration flags
    pub final_properties: HashSet<String>,
    pub readonly_properties: HashSet<String>,
    pub reference_properties: HashSet<String>,
    pub owned_reference_properties: HashSet<String>, // ref cells the object allocates/frees itself
    pub promoted_properties: HashSet<String>,
    pub property_reference_slots: Vec<bool>, // per-layout-slot by-reference flags
    pub abstract_properties: HashSet<String>,
    pub abstract_property_hooks: HashMap<String, PropertyHookContract>,
    pub static_properties: Vec<(String, PhpType)>,
    pub static_defaults: Vec<Option<Expr>>,
    pub static_property_declaring_classes: HashMap<String, String>,
    pub static_property_visibilities: HashMap<String, Visibility>,
    pub declared_static_properties: HashSet<String>,
    pub final_static_properties: HashSet<String>,
    pub method_decls: Vec<ClassMethod>,
    pub methods: HashMap<String, FunctionSig>,
    pub static_methods: HashMap<String, FunctionSig>,
    pub late_static_method_returns: HashMap<String, TypeExpr>, // exact syntax of `static`-typed returns
    pub late_static_static_method_returns: HashMap<String, TypeExpr>,
    pub callable_method_return_sigs: HashMap<String, FunctionSig>,
    pub callable_array_method_return_sigs: HashMap<String, FunctionSig>,
    pub method_visibilities: HashMap<String, Visibility>,
    pub final_methods: HashSet<String>,
    pub method_declaring_classes: HashMap<String, String>,
    pub method_impl_classes: HashMap<String, String>,
    pub abstract_methods: HashSet<String>,        // declared abstract; codegen trims method_impl_classes to EMITTED bodies, so absence there does not mean abstract
    pub vtable_methods: Vec<String>,
    pub vtable_slots: HashMap<String, usize>,
    pub narrowed_vtable_slots: HashMap<String, NarrowedVtableSlot>, // slots retired by optional-parameter widening
    pub static_method_visibilities: HashMap<String, Visibility>,
    pub final_static_methods: HashSet<String>,
    pub static_method_declaring_classes: HashMap<String, String>,
    pub static_method_impl_classes: HashMap<String, String>,
    pub abstract_static_methods: HashSet<String>,
    pub static_vtable_methods: Vec<String>,
    pub static_vtable_slots: HashMap<String, usize>,
    pub interfaces: Vec<String>,
    pub constructor_param_to_prop: Vec<Option<String>>,
}
```

`vtable_methods` / `vtable_slots` drive ordinary inherited instance dispatch, while `static_vtable_methods` / `static_vtable_slots` carry the parallel metadata used by `static::method()` late static binding. When an instance override appends trailing optional parameters to the method it replaces (`f(bool $x = true)` over `f()`), callers compiled against the ancestor still pass the ancestor's argument count, so the override cannot take over the inherited slot. The checker instead *retires* that slot: it stays at the ancestor's index under a generated `vtable_methods` key (`f#abi<inherited param count>`, never a PHP identifier), recorded in `narrowed_vtable_slots` with the method key and the ancestor's signature, and the method key gets a new, wider slot that callers through the override's own type use. Codegen fills a retired slot with an EIR adapter (`ir_lower::function::lower_narrowed_vtable_adapters`) that has the ancestor's ABI and calls the override with only the arguments it received, so ordinary call lowering supplies the appended defaults and `func_num_args()` still counts what the caller passed. The adapter dispatches through the wider slot, so a deeper override that inherits the retired slot runs its own body. Reachability pruning keeps a retired slot exactly as long as its method's slot. An override that makes a required parameter optional (`f(int $a = 3)` over `f(int $a)`) keeps the inherited slot when both frames are identical (`optional_parameters_share_abi`), since the ancestor's callers always pass that argument; when its storage or its generated `func_args` slots differ, the slot is retired the same way under a key naming the slot number. Interface implementations get the same widening through their per-class interface method entries (`MethodAbiPlan::OptionalDefaults`). An interface that combines parent interfaces keeps an earlier parent's widened declaration over a later parent's narrower one (`K extends J, I` where `J` widens `I::f`); as in PHP, the reverse order is rejected. The accepted shape is `ParameterWidening::TrailingOptional` in `schema/validation.rs`: inherited positions keep their by-reference mode and may gain but never lose a default, and each appended position has a default; static and magic methods (`ParameterWidening::Exact`) keep the parameter count and may gain a default only when the frame is unchanged, appended variadics are rejected, and only final enums use the full call-shape widening. `allow_dynamic_properties` records the PHP 8.2 `#[\AllowDynamicProperties]` attribute so codegen can route undeclared property storage through a per-object side table. The `*_attribute_names` / `*_attribute_args` fields carry PHP 8 attribute metadata for the class, its methods, its properties, and its constants so the Reflection codegen path can materialize `ReflectionAttribute` objects. `abstract_property_hooks` records PHP 8.4 property hook contracts that concrete subclasses must satisfy, and `property_set_visibilities` records PHP 8.4 asymmetric write visibility (e.g. `public private(set)`) for properties whose write visibility differs from their read visibility. The per-slot vectors (`property_declared_slots`, `property_reference_slots`) follow the physical `properties` layout by index so hidden private parent slots keep their metadata when a child declares a same-named property.

### Declaring and implementing classes

Two maps answer "whose method is this?", and they answer different questions:

- `method_declaring_classes` (and `static_method_declaring_classes`) names the class PHP
  REPORTS as declaring the method: `ReflectionMethod::getDeclaringClass()` and the class in
  `Cannot override final method X::m`. An inherited method keeps its ancestor, and a trait
  method names the class that uses the trait.
- `method_impl_classes` (and `static_method_impl_classes`) names the class whose BODY a call
  runs, which is the method symbol dispatch tables and runtime hook tables point at. Codegen
  trims it to the bodies it actually emitted, so a missing entry does not mean the method is
  abstract (see `abstract_methods`).

The two agree almost everywhere. They differ where a compiler-injected body keeps an inherited
final method's declarer: the PDO prelude gives `PDOException` its own `getCode()` body, which
returns the SQLSTATE string, while PHP reports that method as the final `Exception::getCode()`.
`injected_exception_final_override` (`schema/classes/methods.rs`) accepts that one dummy-span
override and records `PDOException` as the implementing class but `Exception` as the declaring
class; a source class, even one named `PDOException`, never takes that path.

Each consumer reads the map that matches its question:

| Consumer | Map | Why |
|---|---|---|
| `schema::classes::interfaces::validate_interface_method` | declaring, implementing, and the class itself | the SQLSTATE `getCode(): string\|int` contract is accepted wherever the inherited body comes from, so a subclass of `PDOException` is not re-validated against `Throwable::getCode(): int` |
| AOT reflection (`reflection_method_declaring_class_name`) | declaring | what PHP prints |
| eval reflection rows (`eval_reflection_instance_method_declaring_class`, `eval_reflection_static_method_declaring_class`) and eval attribute registration (`eval_native_method_declaring_class`) | declaring first, implementing as a fallback | eval must report the same owner as AOT, and attributes are keyed by that owner |
| dispatch tables, `_class_*_ptrs` hook tables | implementing | the body that runs |

### Property declaration order in reflection

Physical property layout is parent-first, and redeclaring an inherited property
can update its existing slot in place. Reflection order must not use that slot
position as the child's declaration position. `ClassInfo::property_initialization_order`
records the order php-src binds property defaults: the class's own declarations in
source order (recorded from the declaration itself in
`src/types/checker/schema/classes/mod.rs`, so a compatible redeclaration lists at the
child's position even though flattening kept the parent's slot and span), then the
trait-imported properties in binding order.

`reflection_property_rank_table` in `src/ir/module.rs` walks the reflected
class's parent chain once per listing and records each class's depth and own
name-to-declaration-position map built from that order, resolving class names
case-insensitively through the shared `resolve_reflection_class_info`. The
declaring-class metadata selects the appropriate map for each property via the
shared `reflection_property_rank`. `getDefaultProperties()` sorts static
properties before instance properties; within either group, the class's own
properties precede its ancestors', in declaration order. `getStaticProperties()`
uses the same depth/declaration-position ranking for its visible static slots,
excluding an ancestor's private statics. A name absent from its declaring
class's order sorts after recorded names, with storage position as the stable
fallback. This changes listing order, not object offsets or static-slot owners.

Both listing paths — the codegen `getDefaultProperties()` in
`src/codegen/lower_inst/objects/reflection/class_members.rs` and the EIR
static-property map in `src/ir_lower/expr/reflection_static_properties.rs` — call
the same shared helpers in `src/ir/module.rs`, so their orderings cannot drift
apart. For example, when a parent declares static `$a`, then `$b`, and the child
declares static `$z`, then redeclares `$a`, reflection lists `z,a,b`, even though
the inherited storage slot for `$a` precedes `$z`.

### Constructor ownership

A PRIVATE method is not inherited, so `ClassInfo::methods` deliberately carries no
`__construct` entry on a descendant of a class that declares one. PHP still instantiates
that descendant through the ancestor's constructor, and still NAMES the ancestor wherever a
constructor is reported. `types::constructor_owner(classes, class_name)` models both halves:
it walks the parent chain to the nearest class whose own `methods` map has the entry, and
returns the instantiated class itself whenever that map already has one — so an inherited
public or protected constructor (which IS copied into the descendant's map) resolves exactly
as it did before.

**Every consumer that asks "does this class have a constructor, and whose?" must go through
it**, never `class_info.methods.get("__construct")` directly. Reading the map is right only
when the question is about the class's own MEMBER LIST, which is a different question: PHP
reports `method_exists('Child', '__construct')` as `false` and `get_class_methods('Child')`
as empty for exactly this shape, while `ReflectionClass::getConstructor()` still finds the
ancestor's. The two must not be conflated in either direction.

The consumers are spread across the pipeline, and each one that read the map directly was a
distinct user-visible defect:

| Consumer | Question it asks |
|---|---|
| `checker::inference::objects::constructors` | visibility, arity, and the class NAMED in both diagnostics |
| `ir_lower::expr::reflection_constructors` | which class's `__construct` a `ReflectionMethod` on the descendant resolves to |
| `codegen::lower_inst::objects::fixed_new` / `dynamic_factory` | the constructor the allocation calls |
| `codegen::lower_inst::objects::reflection::names_constants` | the synthetic member `getConstructor()` returns when the descendant's own map has none |
| `codegen::lower_inst::objects::reflection::class_metadata` | `getConstructor()`'s member and `isInstantiable()` |
| `codegen_support::runtime::data::user` | the eval ReflectionMethod lookup row, keyed by the descendant and carrying the OWNER as its declaring class |

`ir_lower::expr::object_construction` and `ir_lower::expr::reflection_new_instance` ask the
same question for a different purpose — the signature whose defaults pad a `new Child()` or
`ReflectionClass::newInstance()` call — and both still read `class_info.methods` directly.
That is the defect issue #868 tracks; they join the table when it lands.

A descendant that declares its OWN constructor hides the ancestor's, private or not: the walk
stops at the descendant, which is what makes `new static()` from the ancestor's scope report
the DESCENDANT's visibility.

### Typed class constants (PHP 8.3)

`src/types/checker/schema/class_constants.rs` validates typed constant declarations on classes, interfaces, enums, and traits. Validation is deferred until all class-like schemas exist, so object and interface relationships named in constant types resolve. Declared types are recorded in `constant_types`; initializer values are checked strictly against the declared type apart from PHP's allowed int-to-float widening, with a conservative `Mixed` inference accepted when an initializer cannot be narrowed statically. Inherited redeclarations must satisfy covariant type contracts, and constants declared `final` (PHP 8.1+) cannot be redeclared.

A class constant whose initializer leads back to itself is refused where it is read, with PHP's `Cannot declare self-referencing constant` message (`src/types/checker/constant_cycles.rs`). PHP throws that error at run time, on the first read. A cycle nothing reads compiles, as in PHP. An untyped property or parameter default is not inferred, so EIR lowering gives it the runtime `Error` instead. A `static::` read is not refused either: it reads the called class's constant, which a descendant may override, so it is typed `mixed` and EIR lowering dispatches on the called class, throwing the runtime `Error` only for a class that still reaches the cycle.

`constants` on `ClassInfo` and `InterfaceInfo` is a map and carries no order, so each schema also records `constant_order`, the names in PHP's declaration order:
- a class lists its own constants as declared, then those its traits bring in (`src/types/traits/merge.rs` sorts a compatible redeclaration back to its own position);
- an enum interleaves cases and constants by their source spans, since the parser keeps them in two lists;
- an interface lists its own constants, then each parent interface's.

`ReflectionClass::getConstants()` / `getReflectionConstants()` build PHP's full order from these per-class lists. That order is the class's own names, then the parent chain, then the implemented interfaces, deepest ancestor first. The compiled path does this in `src/codegen/lower_inst/objects/reflection/class_members.rs`, and the eval bridge in `src/codegen/eval_class_constant_helpers.rs`, so compiled and `eval()` Reflection agree. A name missing from a recorded order still appears, after the ordered ones, sorted.

For abstract methods, the checker keeps the inherited signature but intentionally leaves the implementation-class entry unset until a concrete subclass provides a body. Concrete classes are rejected if any abstract or interface requirement remains unresolved after inheritance + trait flattening + interface conformance checks.

A used trait's abstract methods are requirements on the class, not declarations of it. Right after trait flattening, the driver calls `collect_trait_method_requirements` (`src/types/checker/schema/classes/trait_requirements.rs`) and stores the result in `Checker::trait_method_requirements`: for each trait-using class, the method keys its traits declare abstract (through nested trait uses, plus the `as` aliases of those methods, which flattening makes abstract too) and the method keys its own body declares. While methods are applied to the schema, a flattened abstract method that is such a requirement, not re-declared by the class body, and already implemented by an inherited method is skipped instead of registered, so it reads neither as a re-abstraction nor as an override of a final method. The inherited signature is still checked against the requirement: parameters may only widen, a by-reference return must be kept, and a declared return type must be honoured. An inherited method with lower visibility still satisfies it, as in PHP. `#[\Override]` on a method that implements a trait requirement finds its target there as well.

Flattening (`src/types/traits/expand.rs` and `merge.rs`) treats an abstract trait method as a requirement, never as a conflict with another trait's method. Within one `use A, B` or across separate `use` statements, a concrete method of the same name and kind (static or instance) satisfies it, and a second abstract declaration of it adds nothing. Two abstract declarations go through `merge::check_abstract_redeclaration`, which for now accepts only an identical signature (parameter types, by-reference flags, optionality, variadic, return type and by-reference return; visibility is not compared, as in PHP), and rejects any other pair rather than merging it silently. A concrete implementation is checked later against every requirement it satisfies, with PHP's compatibility rules, by `validate_class_trait_requirements` and `validate_enum_trait_requirements` (`src/types/checker/schema/enum_traits.rs`). An abstract method of the other kind is kept, so the schema reports the static/instance mismatch. The requirement walk follows the same composition. A requirement that another trait used in the same trait implements is satisfied for that trait's users, unless `insteadof` excludes that implementation. Only a class's own `use` list keeps such a requirement, so `#[\Override]` on the class method finds its target only there.

When checking property access (`$obj->prop`), the type checker validates that:
- The variable is an `Object` type
- The class has a property with that name
- The property is accessible (`public`, `protected` from the declaring class or a subclass, or `private` only from the declaring class)

Nullsafe access (`$obj?->prop`, `$obj?->method()`) accepts object and nullable-object receivers. If the static receiver type is exactly `null`, the expression type is `null` without validating the skipped member. If the receiver is `T|null`, the checker validates the member against `T` and widens the result to include `null`.

Ordinary member access on a nullable union is also accepted when the union resolves to one concrete class. That keeps mixed chains such as `$obj?->profile->address` typeable: the null introduced by the earlier nullsafe segment remains in the inferred result, while codegen decides whether a later ordinary `->` is skipped by the shared nullsafe branch or receives a real null and must warn/fatal like PHP.

When checking static property access (`ClassName::$prop`, `self::$prop`, `parent::$prop`, or `static::$prop`), the checker resolves the receiver to a class scope, verifies the static property exists, applies visibility rules against the declaring class, and enforces declared property types on assignment. Static property storage is keyed by the effective declaring class: inherited static properties share the parent slot until a subclass redeclares the property, at which point the subclass gets its own slot. Non-private redeclarations must keep invariant declared types, cannot reduce visibility, and cannot override `final`; private redeclarations are independent. Codegen handles late-bound `static::$prop` dispatch and reports a runtime fatal error if the called class resolves to a private redeclared slot outside the current method scope.

When checking property writes, explicitly declared property types stay fixed. Defaults, direct assignments, array writes, and constructor assignments routed through untyped parameters must be compatible with the declared property type. Nullable and union property types use the same boxed mixed runtime representation as typed locals, while untyped properties keep the existing inference and refinement behavior, except in a program that can hydrate objects from data. A type fact must hold for every writer, and `unserialize()` names the class and the values in its payload: the schema pass (`widen_untyped_properties_for_hydration` in `schema/property_default_selectors.rs`) types every untyped, non-reference instance property of every non-internal class `Mixed` (a null-only slot becomes a boxed null), and the write refinement (`refine_object_property_type`) and constructor-argument propagation (`propagate_constructor_arg_type`) leave those slots alone. The program "can hydrate" when the pre-check walk of the program finds a call to `unserialize`, the name `unserialize` as a string literal, as a literal concatenation, or as a first-class callable (`array_map('unserialize', …)`, `call_user_func`, `$f = 'unserialize'`), an `eval()` call, or the web prelude's session decoder `__elephc_session_decode`. The spellings are decided by one predicate (`types::hydration::expr_names_unserialize`) that the reachability scan shares, and the lowered module carries the checker's answer (`Module::can_hydrate_objects`: that fact, or a lowered direct runtime unserializer call), so the classes kept in the runtime tables for hydration by name and the typing of the untyped properties cannot drift apart. A function name built at run time is not seen by the walk (it is not compilable today either); as an internal invariant check the runtime refuses a value a concretely typed untyped slot cannot hold (see the memory model).

Constructor-promoted properties reach the checker as ordinary class properties plus synthetic constructor assignments produced by the parser. This lets promoted parameter type hints, defaults, visibility, readonly checks, and by-reference parameter validation reuse the same `FunctionSig`, property metadata, and constructor-to-property mapping used by handwritten constructor assignments. The checker records by-reference promoted properties in `reference_properties`, which codegen uses to store an alias pointer instead of an owned property value.

PHP 8.4 property hook contracts are represented as abstract property requirements on class metadata. Interface properties and abstract trait/class properties record separate get and set type obligations: get contracts are covariant, set contracts are contravariant, and get+set contracts are effectively invariant for ordinary properties. Concrete classes clear those abstract requirements when they redeclare a compatible instance property.

When checking method calls, it verifies the method exists, enforces method visibility (`public`, subclass-visible `protected`, declaring-class-only `private`), validates argument count and types against the method's `FunctionSig`, resolves `parent::method()` against the immediate parent class, resolves `self::method()` against the current lexical class, and accepts `static::method()` as a late-static-bound static call against the current class hierarchy. First-class callable validation uses the same method metadata for `static::method(...)` and stable object receiver targets such as `$obj->method(...)`.

Methods declared to return PHP's late-bound `static` type (alone, nullable, or inside a union) keep their exact return syntax in `late_static_method_returns` / `late_static_static_method_returns`. At each call site the checker re-resolves that preserved syntax against the concrete receiver: `$child->create()` on a method inherited from a parent that returns `static` types as the child class, not the declaring class. The nominal `FunctionSig` return type stays the concrete declaring class or interface for compatibility checks.

When checking `new ClassName(...)`, it also rejects interfaces and abstract classes before codegen.

### Backed enum case values

Since PHP 8.2 a backed case's value may be a constant expression, not only a literal: `case Focused = Glyphs::BAR;`, `case Ns = PREFIX . 'ns';`, `case Big = 1 << K::SHIFT;`. `build_enum_info` (`src/types/checker/schema/enums.rs`) reduces each value to an int or string literal in three steps, and only then checks it against the backing type and for duplicates.

1. **Forbidden forms first.** `validate_constant_expression` (`src/types/checker/schema/const_expr_forms.rs`) walks the expression as written, before any constant is bound. It goes pre-order and left to right, like php-src's `zend_compile_const_expr`, and reports PHP's own messages:
   - "Constant expression contains invalid operations" for variables, calls, `match`, assignments, `instanceof` and other non-constant nodes;
   - "New expressions are not supported in this context";
   - `"static::" is not allowed in compile-time constants` and "static::class cannot be used for compile-time class name resolution";
   - "Object casts are not supported in this context";
   - "Closures in constant expressions must be static".

   This check must run before folding. Folding prunes the branch a bound constant decides, and that would hide a forbidden form PHP rejects.
2. **Which branches the check skips.** A branch of `?:`, short `?:`, `??`, `&&` or `||` is skipped only when PHP itself decides it at compile time. That is the case when the deciding operand folds from literals and predefined (persistent) constants alone, operators, casts, array reads and int/string concatenation included, and a literal array (list or keyed) counts as known, truthy when non-empty, as long as every key is an int, string, bool or integral float (an array key is PHP's fatal "Illegal offset type", a fractional float or `null` key a deprecation, and an unkeyed entry after the `PHP_INT_MAX` key throws "Cannot add element to the array as the next element is already occupied", so those arrays stay undecided), under `!`, `(bool)`, `&&` and `||` too: `true ? 1 : $x`, `['k' => 1] ? 1 : $x`, `('n' . 1) ? 1 : $x`, `PHP_INT_SIZE ? 2 : strlen('b')`. User `const`/`define()` constants never decide a branch. Class constants don't either, which matches php-src with opcache enabled (`ZEND_COMPILE_NO_CONSTANT_SUBSTITUTION`). Without opcache, php-src substitutes a class constant only when the class was declared earlier in the same file, so the result would depend on declaration order. elephc follows the order-independent rule, so `C::YES ? 1 : $x` is rejected.
3. **Constant lookup.** `fold_backing_value` (`src/types/checker/schema/enum_backing.rs`) binds constants through the shared `property_default_selectors::bind_constants` pass that property defaults also use. That covers class and interface constants (inherited ones included), source `const` declarations collected by the driver (`collect_global_constants`, which also walks namespace blocks and `require_once` include guards), and predefined constants. Classes and interfaces are built before enums, so their constants exist at this point. The enum's own constants (`self::X`) do not exist yet.
4. **Folding order.** `bind_constants` folds each node with the optimizer's PHP-equivalent constant folder and prunes literal branches. That folder joins only string literals, so `join_int_concats` then joins `.` concatenations with an int operand, bottom-up, and refolds each enclosing operator and array read (`['n' . C::ONE][0]`). Branches are pruned once more, because a just-joined condition can decide a ternary whose other branch is not a literal: `('n' . 1) ? 6 : $v`. A value that does not end as an int or string literal is rejected with "Enum int/string backing values must be integer/string literals". The literal then goes through the duplicate-value check.

### Built-in coroutine and iterator classes

`Throwable`, `Error`, `Exception`, `Fiber`, and `FiberError` are registered as built-in class-like types before user code is checked. `FiberError` extends `Error`, matching PHP's throwable hierarchy. `Fiber` method bodies are placeholders in `ClassInfo`: their signatures make calls type-checkable, while codegen intercepts construction, instance methods, `Fiber::suspend()`, and `Fiber::getCurrent()` and routes them to `__rt_fiber_*` helpers.

`src/types/fibers.rs` owns the additional static checks for Fiber callbacks. `new Fiber(...)` accepts closures, known callable variables, first-class callables, runtime string callbacks, static-method callable arrays, stored or literal instance-method callable arrays such as `[$object, "method"]`, runtime-selected callable arrays such as `[$object, $method]`, and invokable-object expressions such as `new Job()`. Literal string callbacks are resolved to user-function, builtin, extern, or public static-method signatures when possible; dynamic string variables defer descriptor selection to codegen. Stored instance-method callable-array variables are checked through the same first-class callable signature path, while codegen binds the receiver from the array slot itself. The visible callback parameter count is capped at seven start arguments, and by-reference callback start parameters are rejected when the signature is statically known. Closure captures and receiver environments live in callable descriptor capture slots rather than in Fiber's visible start-argument area. Values moving through `start()`, `resume()`, `suspend()`, and `getReturn()` are typed as boxed `mixed`.

`Iterator`, `IteratorAggregate`, and the final built-in `Generator` class are injected by `src/types/checker/builtin_iterators.rs`. `Generator` implements `Iterator` and carries placeholder method bodies for `current`, `key`, `next`, `valid`, `rewind`, `send`, `throw`, and `getReturn`; codegen intercepts those methods and routes them to `__rt_gen_*` helpers. `yield_validation` marks any function or closure body containing `yield` as returning `Object("Generator")`, while still allowing declared return types compatible with `Generator`, `Iterator`, `Traversable`, or `iterable`.

That coercion is one-way, and reading it backwards is a bug. A checked return type of `Object("Generator")` means *either* that the body holds a `yield` *or* that the author declared `: Generator` — and the second is not a generator at all:

```php
function inner(): Generator { yield 1; yield 2; }
function factory(): Generator { return inner(); }   // an ordinary function
```

`factory` holds no token, so PHP runs its body to completion and hands back the object `inner()` produced. Lowering used the checked return type as its generator-ness signal and compiled `factory` as a coroutine, which made `return inner()` the value `getReturn()` reports rather than the function's result: iterating it never terminated (issue #1086). The checker records the syntactic fact on `FunctionSig::is_generator` from the source body, and `ir_lower::function` reads that bit. A later body scan can still add generator-ness; a declared `: Generator` return cannot.

The token stays in the body because `optimize::generator_bodies::rewrite_preserving_yield` refuses a rewrite that would delete a body's last `yield`, including pre-check target folding. Before that guard existed, the declared type was the fallback that recovered generator-ness after a fold had removed the token — which is how the two questions came to be conflated.

## Output: CheckResult

The type checker produces a `CheckResult` (defined in `src/types/result.rs`):

```rust
pub struct CheckResult {
    pub global_env: TypeEnv,                    // variable name → type
    pub functions: HashMap<String, FunctionSig>, // function name → signature
    pub function_attribute_names: HashMap<String, Vec<String>>, // PHP 8 attributes on functions
    pub function_attribute_args: HashMap<String, Vec<Option<Vec<AttrArgEntry>>>>,
    pub callable_param_sigs: HashMap<(String, String), FunctionSig>, // (function, param) → callable signature
    pub(crate) return_alias_summaries: ReturnAliasSummaries, // proven return-to-parameter storage aliases
    pub callable_return_sigs: HashMap<String, FunctionSig>, // function → returned callable signature
    pub callable_array_return_sigs: HashMap<String, FunctionSig>, // function → returned callable-array element signature
    pub interfaces: HashMap<String, InterfaceInfo>, // interface name → interface info
    pub classes: HashMap<String, ClassInfo>,     // class name → class info
    pub enums: HashMap<String, EnumInfo>,
    pub packed_classes: HashMap<String, PackedClassInfo>,
    pub extern_functions: HashMap<String, ExternFunctionSig>,
    pub extern_classes: HashMap<String, ExternClassInfo>,
    pub extern_globals: HashMap<String, PhpType>,
    pub required_libraries: Vec<String>,
    pub warnings: Vec<CompileWarning>,
    pub throw_access_sites: HashMap<Span, ThrowAccessInfo>, // access violations lowered to runtime Error throws
}
```

### Two maps of builtin call results, and why they are two

A builtin whose result depends on its arguments cannot be typed from its declaration.
`array_slice()` returns an associative array for an associative source and an indexed one
otherwise; the registry declares `array` for both. Only the contract knows, so lowering asks the
checker what it decided for that call — by SPAN.

`builtin_call_types` is that map, keyed by the span of whatever call the checker was inferring.
For a builtin written out at its own call site, the span is the call and the entry is its result.

That is not true of every span. `call_user_func($f, …)` with a VARIABLE callee records
`call_user_func`'s own result — `Mixed`, because the checker cannot resolve `$f` — while lowering
DOES resolve it statically and calls the builtin directly. Reading the shared map there labels a
`bool`-returning builtin's raw result as `Mixed`, and the consumer dereferences it as a pointer.
That is a segfault, and it is why the per-span lookup is absent from the static-callable path.

`first_class_builtin_call_types` is the second map, written only where the checker resolved the
SAME callee lowering will. The static-callable lowering reads that one and nothing else. Keeping
them apart is what lets a callable-dispatched builtin keep its checked result without reopening
the collision (issues #1042, #1092).

The line between the two maps is *resolved by the checker from the same syntax lowering reads*,
not *spelled a particular way*:

| callback | recorded | why |
|---|---|---|
| `$fn($assoc, 1, 2)` where `$fn = array_slice(...)` | yes | the target is in `first_class_callable_targets`, which lowering mirrors in `static_callable_locals` |
| `array_slice(...)($assoc, 1, 2)` | yes | the callee is the syntax itself |
| `call_user_func("array_slice", …)` | yes | a literal name, resolved extern → builtin → user on both sides |
| `call_user_func(array_slice(...), …)`, `call_user_func($fn, …)` | yes | the same two resolutions, reached through `call_user_func` |
| `call_user_func_array(…, [<literal>])`, all three callback forms | yes | same lowering entry point; a literal argument array is the only shape whose elements lowering can hand to the builtin |
| `call_user_func($f, …)` where `$f` is runtime-opaque | **no** | the checker cannot resolve `$f`; lowering may |
| `call_user_func_array(…, $dynamic)` | **no** | the arguments are not known, so the contract cannot be asked with them |
| a name that is also an EXTERN function | **no** | lowering resolves the extern first and never reads this map for it |
| `$fn = "array_slice"; $fn($assoc, …)` | **no** | lowering resolves that string statically; the checker does not track string-literal callable locals at all |

A call with no entry takes `RuntimeFnId::fallback_result_type` in lowering. For `array_slice()`
that answer is built from the operand types alone: an associative source keeps its layout and a
boxed `mixed`/`array` source gets the boxed PHP array type, so the string-literal spelling above
slices a hash instead of refusing it (issue #1347).

A `call_user_func_array(…, $dynamic)` call reaches the builtin's callable wrapper, whose ABI
comes from `RuntimeFnId::refine_runtime_callable_wrapper_sig`. The `array_slice()` and
`array_reverse()` wrappers keep their `$preserve_keys` parameter: they take a boxed source, whose
result is the boxed PHP array whatever the flag says, so the boxed lowering reads the flag at run
time instead of the wrapper silently renumbering the keys.

When the contract REJECTS the arguments at a recorded site, the checker reports the rejection only
if it is a compile-time literal requirement (`CompileErrorKind::AotLiteralRequired`: a
`preserve_keys` flag, a constant or class name, a `str_word_count()` format). Every lowering of the
callee needs that argument at compile time, so the direct call's diagnostic is the right one
(issue #1346). Any other rejection is the direct call's view of its argument types, which can be
narrower than the callable ABI: `$f = array_reverse(...); $f($mixed)` compiles and runs although
`array_reverse($mixed)` is refused, so such a rejection falls back to the generic signature path.

This is passed to the [code generator](the-codegen.md), which uses it to:
- Allocate the right amount of stack space per variable
- Choose the correct registers and instructions
- Emit proper type coercions
- Carry FFI declarations and linker requirements into codegen

## Error examples

```php
int $x = 42;
$x = "hello";
// Error: Type error: cannot reassign $x from int to string
// (a DECLARED type stays strict in every mode; an untyped local instead warns by
// default and only errors under --strict-locals — see "Local retyping and strict
// locals mode" above)

strlen(42);
// Error: strlen() argument must be string

unknown_func();
// Error: Undefined function: unknown_func

substr("hello");
// Error: substr() takes 2 or 3 arguments
```

Each error includes the exact line and column, thanks to the `Span` carried through from the [lexer](the-lexer.md).
