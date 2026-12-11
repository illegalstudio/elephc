---
title: "Eval Runtime Architecture"
description: "How Magician executes PHP at runtime, how Elephc compiles eligible literal fragments, and how the two paths share values and scope."
sidebar:
  order: 9
---

**Sources:** `src/eval_aot.rs`, `src/ir_lower/expr/mod.rs`,
`src/ir_lower/program.rs`, `src/codegen/lower_inst/builtins/eval.rs`,
`src/codegen_support/runtime/eval_bridge.rs`,
`src/codegen_support/runtime/eval_scope.rs`, and
[`crates/elephc-magician/`](../../crates/elephc-magician/README.md).

## Runtime roles

Magician is Elephc's embedded PHP interpreter. It lowers parsed runtime source
to EvalIR and executes it through a bytecode engine for eligible fragments and
a tree walker for the wider supported subset. It runs `eval()` fragments that
require runtime evaluation, handles includes reached by interpreted code, and
powers the [interactive REPL](../compiling/repl.md). The compiler links Magician
as a static library when a program needs it.

Ordinary Elephc source and eligible literal `eval()` fragments compile ahead of
time. Both paths use Elephc's runtime value representation. The native bridge
synchronizes caller scope, registers native declarations for lookup, and transfers
values and exceptions across the boundary. See [Eval and Magician](../php/eval.md)
for the PHP-visible behavior and compatibility limits.

## Scope and value synchronization

Dynamic eval scope flushes mark imported native snapshots clean with the private
scope-set flag `SCOPE_FLAG_NATIVE_SNAPSHOT`. Interpreter assignments, in-place
reference writes and unset markers carry the existing dirty bit. Dynamic local
reload skips clean snapshots even when the conservative access mask selects every
name or two names share a mask bit. This prevents a stale snapshot from replacing a
property changed through another native alias. AOT eval scope writes remain dirty;
literal scope reload keeps its existing path. Eval barriers preserve the payload
types of property-backed references. Native parameter entry hints retain their
physical cell ABI while their post-eval value views and detached local storage
become Mixed in value-returning functions. Reference-returning functions keep their
existing cell representation for the declared reference return ABI.

Native reads probe a managed reference's canonical wrapper before using its legacy
payload layout. The current boxed child supplies the PHP tag for the requested
logical view, including a Mixed read after eval changes a typed parameter's value.
Raw and headerless references continue to load through their original physical ABI.
Checked-cast lowering also gives eligible scalar, object, array, iterable, nullable
and union user properties owned managed cells. The shared `types/reference_layout` classifier
distinguishes their logical contracts from boxed or inline nullable-int payloads.
Selecting an integer, float, boolean, string, object or concrete array reference
transfers its raw payload into a canonical child while preserving the cell address
and collector flags. Generic PHP array declarations may instead use a boxed
array/hash union; their canonical child preserves the actual container kind.
Raw Iterable promotion classifies array/hash/Traversable heap kinds before boxing,
so the shared descriptor number seven does not imply an existing Mixed box.
Nullable-int promotion copies both the raw value and its runtime tag before boxing.
The module explicitly selects native reference validation and declaration callbacks;
conversion writeback validates the original candidate against the live property
constraint before publication. Later direct property writes follow the same
canonical child, keeping existing aliases current. Borrowed constructor cells keep
their original ABI. Checker reference-place validation authorizes and schedules the
same managed cells consumed by lowering, including nominal object properties passed
to a Mixed reference parameter. Property projection and JSON metadata retain the
logical PHP tag while `CANONICAL_PROPERTY_PAYLOAD_FLAG` authenticates a managed cell
whose live payload may be boxed. The shared resolver exposes its current child
before a renderer interprets the value. Object projection authenticates that the
resolved child address differs from the native cell before sharing a constrained
boxed union; raw unions keep the existing promotion gate. Generic mutation receiver
reloads use the same canonical reader as explicit EIR reference reads. Ordinary
value copies remain detached when a referenced array changes through copy-on-write.
Raw Iterable property rows use `ITERABLE_PROPERTY_TAG` (13). The shared leaf
reader maps their concrete heap kind to a value tag while preserving the property
address and initialization marker; canonical children bypass this raw adapter.
JSON uses the same reader, and unserialize transfers and releases the raw
container owner through its ordinary typed-property paths.
This machinery supports staged cast integration; it does not
admit the unfinished cast profile at public entry points.
An owning `LoadRefCellValue` copies a typed parameter's current value into Mixed:
canonical children are cloned, and raw concrete payloads are boxed once. The copy
has explicit allocation and reference-count effects, and its cleanup survives
local-load borrowing finalization. Scalar reference parameter writes also invalidate
the entry value view, so later body reads copy the actual published PHP value.
Output builtin arguments recover the original local from that load's slot metadata;
regex captures, OpenSSL tags and PCNTL outputs keep writing through the shared place.
Preparing an OpenSSL output preserves an already boxed native reference value view.
Local append, indexed statements and simple offset assignment expressions select
the reference's physical layout before using a writable view. Canonical cells lend their current child to the Mixed
writer; raw native cells use the concrete writer and its existing ABI writeback.
Detached locals use their boxed frame storage. The layout choice applies to the
mutation receiver, while ordinary value observations continue to own copies.
Offset-expression predicates release their owned observation after testing its tag;
the expression result is staged independently across the raw and canonical writers.
Deep stores, appends and captured updates select that same local root layout before
traversing writable child cells, preserving computed key and RHS evaluation order.
Direct native reference foreach sources use a live selected view and the existing iterator
origin/writeback protocol; by-value foreach sources retain their value-copy behavior.
When eval still shares the imported canonical
wrapper, reload preserves that identity and skips the legacy scalar projection.

AOT reflector construction retains declaration metadata without copying current
static-property values. Builtin reflector accessors materialize a fresh current
map through EIR, selecting the reflected class at runtime and omitting uninitialized
properties. A reflector therefore does not extend a displaced static object's life.
Current-map selection borrows the reflector's private name string, including the
heap-owned name installed by eval construction. The accessor leaves that string
owned by the reflector across repeated native calls and final teardown.

Owned property value reads detach array boxes even when the getter already returned
an owning lease. Retaining the same property box is insufficient: a COW write replaces
the payload in that box. The copy preserves array and callable metadata; object reads
keep their shared identity. Write-context property fetches retain their attached path.

Constructorless native allocation probes dynamic classes through the private
`__elephc_eval_try_allocate_object_v1` ABI when Magician is linked. Prelude
factories with no eval local borrow the context of the active interpreter-to-native
frame. The existing dynamic allocator initializes defaults and registers the new
object in that context without invoking its constructor. A missing context or class
returns the normal class-lookup miss; an escaping Throwable keeps the outcome ABI.

## Pipeline position

`eval` is not a dedicated lexer token or AST node. The parser produces an
ordinary `ExprKind::FunctionCall`; later semantic passes recognize the
case-insensitive PHP language-construct name.

```text
eval($code)
  -> checker: exactly one argument, result Mixed, conservative barrier
  -> EIR lowering: LanguageConstructCall or EvalLiteralCall
  -> literal planner, when the source is statically known
       -> internal no-scope EIR function
       -> internal EIR function with direct read parameters
       -> internal scope-aware EIR function plus core eval-scope helpers
       -> Magician interpreter fallback
  -> target-aware assembly and optional bridge linking
```

The front end reads a parsable source literal as inline code: reachability,
prelude pruning and the throwable, SPL and Reflection checker gates keep what
the fragment names and drop the rest, exactly as for the same statements written
outside `eval`. Only a runtime-sourced or unparsable `eval`, or a dynamic hazard
inside the fragment (a computed call or callable, `new $c`, `include`, a
namespace), keeps the previous whole-surface behaviour. The AOT decision itself
still happens during EIR lowering, after the front end has preserved PHP's
dynamic semantics and diagnostics.

## Execution-path decision

| Path | Typical input | Runtime requirements |
|---|---|---|
| No-scope AOT | A literal fragment with no caller-scope access | Internal EIR function; no eval context, scope, or Magician library |
| Direct-read AOT | A statically lowerable literal with read-only caller values | Internal EIR function with boxed `Mixed` parameters; no eval scope or Magician library |
| Scope-backed AOT | A statically lowerable literal with known scope writes | Internal EIR function plus core `eval_scope`; no interpreter library |
| Interpreter fallback | A dynamic string or a literal requiring dynamic declarations, includes, references, dynamic calls, or another unsupported AOT shape | `eval_bridge`, synchronized scopes, and `elephc_magician`; optional capabilities such as regex are linked separately |

`src/eval_aot.rs` parses literal fragments at compile time, applies call-site
magic-constant metadata, records known scope reads and writes, and produces an
`EvalAotPlan`. A plan can contain a no-scope EIR body, a scope-aware EIR body,
or a conservative fallback reason. `src/ir_lower/program.rs` materializes each
accepted body as a deterministic `__eir@evalaot*` function before validation,
optimization, register allocation, and normal target-aware codegen.

Current fallback classes include parse failures, `include`/`require`, runtime
declarations, global/static scope, references and by-reference operations,
dynamic calls or class/member resolution, unsupported object/array/iterable
shapes, `try`/`throw`, unsupported control flow, and unsupported static calls.
Eligibility is intentionally conservative: a fragment falls back rather than
being partially compiled with different observable behavior.

## Magician bytecode slice

The interpreter still walks EvalIR. A second consumer compiles a narrow fragment
to a flat opcode list and runs that list on an explicit frame stack.
`RuntimeValueOps` remains the only value semantics.

The slice accepts echo and print, literals, locals, unary operators, arithmetic,
comparisons, concatenation, boolean operators (including short circuit), ternary
and elvis expressions, assignment expressions and increment/decrement statements,
casts except `(array)`, `if` / `while` / `do-while` / `for`, loop `break` and
`continue`, `return`, and positional calls whose arity matches a simple function
declaration in the same fragment. Arrays, properties, class syntax, references,
`??`, and other unsupported forms are named compile gaps
(`bytecode compile: unsupported ...`). Calls without an admitted declaration,
including ordinary builtin calls, are `UnresolvedCall` gaps. The tree
walker then runs the whole fragment. Effects, declarations, and scope writes
still run on every execution; only the executable form is cached.

The Mixed guarantee selects the walker before executable-cache lookup,
including calls into functions whose bodies already have bytecode. Its scalar
consumers carry logical source alternatives and predicate-derived views with
owned operands. Bytecode values currently carry storage metadata without those
proofs. The shared selector records the execution mode at both entry paths.

A program defines its top-level functions before its first statement
(`define_program_functions` emits their `DefineFn` instructions first), matching
the early binding the tree walker performs at program entry. A function declared
inside a block or another function is defined when its instruction is reached.

The cache is keyed by the eval source bytes (64 KiB, 256 entries, including
gaps) and is separate from the parse cache. A frame records the resume
instruction index, the value-stack base, and the scope. That record is what a
future `yield` or `Fiber::suspend` would park. Line numbers and exception
regions are omitted until EvalIR carries the spans those tables need. A walker
call into a compiled body, and a compiled call to another compiled body, both
enter the same loop. The positional fast path is only the exact-arity case with
no references, defaults, variadics, or types.

Both consumers use the same object adapters for output and scalar casts, and
the same cleanup helpers for operands and call arguments. The shared dispatcher
owns fallback argument evaluation and cleanup, including binding failures.

Interpolated operands retain `EvalCastType::StringFormat`, represented by a
dedicated formatting opcode in the slice. The string guarantee checks
original concatenation operands before conversion hooks, and refuses implicit
array formatting in echo, print and interpolation. Explicit string casts retain
their conversion contract. Walker echo, owned output and both binary consumers
share the same tag checks while their existing owner finishers handle failures.
AOT string-kind predicates also recognize logical null behind concrete string
storage, such as a missing typed-array entry. Shared Mixed boxers preserve that
logical kind, and unboxing recognizes legacy string-shaped null cells. Explicit
formatting and string casts still produce an empty string.
Native activation snapshots authenticate managed reference storage and promote
reviewed raw payloads through the shared canonical reference adapters. All names
then observe the same current child while headerless references retain their ABI
fallback. After native writeback, activation copies retire through the bounded
cleanup adapter, preserving interpreter-only bindings and transferring a copied
lease to a surviving borrowed alias. Global scope remains materialized for
callbacks between eval entries.
Checked static reference rebinding uses the scoped declaration selector and a
rooted staging cell. The version-two validator copies the proposed declaration
without registering it, so a reentrant coercion can still modify the unbound
source. Existing declarations and the proposed source see the original RHS.
Successful publication installs the declaration and removes interpreter-only
alias indirection; the version-one native validation ABI remains available.
Native aliases own their managed cells, so replacing a static binding preserves
aliases of its previous reference. Reflection class setters capture whether that
reference was shared before conversion. Originally shared references remain the
write target; otherwise the property receives the converted value even when
argument retirement introduced another reference. Native and eval class setters
share exact source-argument ownership and the protected static publisher.
Eval backing-property unset removes the physical hash entry before releasing its
owner. Writing null through a stored reference would also change a previously
captured argument. The protected unset boundary installs any COW table first,
then removes the entry without republishing storage after a destructor callback.
Native XML compound concatenation also checks the original property operand.
The shared `ObjectProperty::UpdateRead` adapter validates the update name and
returns a read-only selection before either consumer enters the writable update
helper. A failed string check therefore cannot create a missing XML child.
The caller evaluates the RHS first and retains its owner through selection and
failure cleanup. Ordinary objects keep their regular getter and setter path.
Fast calls register ordinary PHP argument and
backtrace metadata against boxed scopes, whose addresses stay stable as the
explicit stack grows. Returns and errors remove that metadata before releasing
the activation scope. Compiled declarations retain the walker's collision check
against existing generic function templates.

Each admitted call resolves its target before argument evaluation. An already
defined compiled callee with an exact positional signature is retained for the
fast call. Otherwise the shared tree-walker dispatcher receives the original
source arguments and the current scope, skipping the flattened argument opcodes.
This preserves builtin precedence, retained native and generic callees,
by-reference parameters, and errors that must occur before argument effects.
Discarded direct calls run the same `NoDiscard` warning policy as statement
execution, while explicit assignments and used values remain silent. Signal
safe points occur at original statement boundaries, so a queued async handler
observes a completed assignment before the next statement begins.

## Runtime-created throwables

An `eval()` declaration can introduce a class that the compiler cannot resolve
at compile time. A later AOT `throw` of an instance of that class therefore
defers the `Throwable` check to runtime. The emitted path validates the boxed
`Mixed` value against the runtime `Throwable` interface before unwinding. For
a valid throwable it moves the object owner out of the `Mixed` box into the
active exception slot and releases the box; for an invalid value it releases
the box before raising a catchable `Error`. A non-object raises
`Can only throw objects`; an object that does not implement `Throwable` raises
`Cannot throw objects that do not implement Throwable`. This ownership transfer
is shared by statement-form and expression-form throws. A runnable program is
`examples/eval-throw/`.

`src/ir_lower/program.rs` repeats the final bridge-requirement check against the
completed EIR module. This accounts for actual local-slot types and supported
static function/method targets before setting `RuntimeFeatures::eval_bridge`.
Consequently, the presence of `EvalLiteralCall` alone does not imply that the
binary links Magician.

When a module does link Magician, named and dynamic object-relation predicates
recover eval-created object owners by runtime identity before consulting a
caller context. Context-free native values probe the global eval registry only
when the requested class, interface, enum, trait or alias is registered there;
ordinary native names use generated class metadata directly. This preserves
eval aliases without cloning the complete global declaration registry for each
native `instanceof`, `is_a()` or `is_subclass_of()` probe. The owner lookup uses
the process-local dynamic-object registry, so eval-enabled modules pay that
lookup even for native values in exchange for distinguishing an eval object's
PHP-visible class from its native backing allocation.

## EIR representation

Literal calls use `EvalLiteralCall`, carrying the fragment in the module data
pool. Dynamic calls remain compiler-resident `LanguageConstructCall` operations
until the eval lowering path materializes the runtime code string. Registry-backed
builtins use typed `RuntimeCall` targets instead and never participate in eval-name
dispatch.

The eval-specific EIR operations are:

| Operation | Responsibility |
|---|---|
| `EvalLiteralCall` | Preserve a literal fragment for AOT planning or interpreter fallback. |
| `EvalScopeGet`, `EvalScopeSet` | Read or update a named boxed cell in a materialized eval scope. |
| `EvalFunctionCall`, `EvalFunctionCallArray` | Dispatch a function created or registered in the persistent eval context. |
| `EvalFunctionExists`, `EvalClassExists` | Probe dynamic symbols that may have been created by an earlier eval barrier. |
| `EvalConstantExists`, `EvalConstantFetch` | Probe or fetch constants retained in the eval context. |
| `EvalObjectNew` | Construct a class that may have been declared at runtime. |
| `EvalStaticMethodCall` | Dispatch a static method whose target may come from eval metadata. |

The conservative default effects for eval calls include arbitrary observable
call effects. Symbol probes read global state; scope access reads or writes heap
state and can fail; constant fetches also carry ownership/refcount effects.
Later lowering may refine a literal call after the AOT plan proves a narrower
path.

Three addressable local kinds hold eval state when required:

| `LocalKind` | Lifetime and role |
|---|---|
| `EvalContext` | Persistent Magician context for declarations, constants, callable metadata, and interpreter state. Its presence requires the full bridge. |
| `EvalScope` | Materialized activation/closure scope shared with the executing fragment. |
| `EvalGlobalScope` | Materialized program-global scope used by `global` aliases and CLI argument globals. |

Frame sizing and cleanup see these slots before assembly emission. A no-scope
or direct-read AOT fragment does not declare them merely because the source
contains `eval()`.

## Checker and optimizer barrier

The type checker enforces exactly one argument, infers that argument for its
side effects, and gives the call the static type `Mixed`. After the call it:

- marks the active statement stream as having crossed eval;
- widens known local types to `Mixed`;
- drops closure, callable-signature, capture, and callable-target facts;
- permits later reads of variables and dynamic symbols that eval may have
  created.

AST constant propagation reports `Invalidation::All` for eval. This prevents a
pre-call constant or alias fact from being reused after code that can create,
overwrite, or unset caller-visible state. EIR planning may later omit the
physical runtime barrier for a proven literal path without weakening those
front-end safety rules.

## Dynamic bridge lifecycle

When interpreter fallback is required, generated code performs these steps:

1. Coerce the code argument to a PHP string.
2. Lazily allocate the activation's `EvalContext` handle and attach the module's
   immutable native catalog on a cache hit. A cache miss leaves the catalog
   unpublished until a later guard requires it.
3. Set the strict-PHP/version profile and call-site file, directory, namespace,
   class, trait, function and method metadata. Ensure the activation `EvalScope`
   and, when needed, `EvalGlobalScope` handles.
4. Compute the fragment's conservative caller-scope access mask. Ask
   `__elephc_eval_context_can_flush_without_native_catalog` whether replacing
   existing local and global cells is safe and whether the activation still
   has a numeric-deferral budget. Otherwise, register and publish the complete
   native catalog before flushing any scope owner.
5. Flush selected locals and globals or the complete eligible scope into boxed
   cells, mark global aliases and attach the global scope to the context.
6. Ask `__elephc_eval_context_can_defer_native_catalog` whether the parsed
   fragment and current scopes can execute safely without native metadata. If
   not, register and publish the complete catalog before executing PHP. Both
   guards share one registration block and an already published catalog is
   reused. Registration includes AOT functions, methods, constructors, class
   metadata, constants, parameter names, defaults and visibility information.
7. Push the caller class scope when required and call
   `__elephc_eval_execute_with_deferred_catalog` through the target-aware ABI,
   then restore that class scope.
8. Reload dirty, created or unset scope entries and propagate return/fatal/
   throwable state through the normal generated runtime paths.

The catalog also carries the runtime-bridge builtins: registry builtins the
interpreter does not implement, listed by
`elephc_builtin_contract::eval_runtime_bridge_names()`. Registration
(`src/codegen/lower_inst/builtins/eval/runtime_bridge.rs`) publishes each one
as an internal native function whose entry is the builtin's callable wrapper,
so a fragment that calls it runs the `__rt_*` routine compiled code runs.
Scalar parameters the contract declares nullable keep `null` in the registered
signature. Magician binds these functions with PHP's internal-function rules
(`crates/elephc-magician/src/interpreter/builtins/runtime_bridge.rs`): the
contract deprecation, the deprecation and cast of `null` passed to a
non-nullable scalar, and the internal `ArgumentCountError` wording. A builtin
deprecated under the selected profile registers a wrapper variant that does not
raise the deprecation again; the wrapper compiled dynamic calls use (first-class
callables, string callables, callbacks) raises it at its entry. Because the
wrappers are emitted for every eval host, the host links the bridge libraries
they reference even when the program never names the builtin.

A bounded proof permits the first 512 straight-line numeric scalar evals in
one activation to execute while the native catalog remains unpublished. The
next eval uses the existing full-catalog path before flushing scope owners,
limiting repeated proof work in long loops. The saturating execution counter
belongs to the activation and is not shared with the immutable catalog.
Class imports are postponed only while the catalog is unready; an earlier
metadata-dependent fragment upgrades the same activation immediately. The
legacy `__elephc_eval_execute` entry retains eager class imports for existing
bridge consumers.

### Selective dynamic scope synchronization

Before crossing into Magician, generated code asks the parser or parse cache for
a conservative 64-bit mask of caller-scope names used by the fragment. The
parser and native code use the same FNV-1a name hash. Each set bit gates both the
pre-eval flush and post-eval reload for that name. Hash collisions can only
cause an additional name to be synchronized.

Selective synchronization is restricted to direct numeric scalar arithmetic
and assignment expressions. Calls, strings, references, variable variables,
arrays, objects, `$GLOBALS`, includes, handlers, introspection, and every other
syntax class select the complete scope. Parse failures and fragments larger
than 64 KiB also select the complete scope. Once a context encounters one of
those cases, the full-scope requirement remains active for that function
activation. A later activation creates a fresh context.

A selected `Mixed` or union binding keeps the narrow mask only when its current
runtime value is an integer, float, or boolean. Other tags promote that call to
full synchronization. Throwable writeback reloads the selected or complete
scope before native propagation, using the same mask as normal completion.

Generated modules own a private, aligned, zero-initialized catalog token. The
bridge assigns it a process-unique generation and retains up to eight catalogs
per thread, ordered by last use. Reloading an image initializes a new token and
cannot select callbacks from an older generation. Eviction removes the cache's
ownership; already attached contexts keep their metadata alive. Registration
failures disable publication for that context. Valid metadata replacements keep
the registration ABI's legacy zero result and are distinguished internally from
rejected inputs. Legacy bridge consumers using
`__elephc_eval_context_new` continue to register independently.

A cache hit shares Rust-owned descriptions and module-lifetime callback
addresses without cloning signature maps. The cache contains no runtime cells,
scopes, dynamic declarations, reference targets, handlers or materialized
parameter defaults. Those remain activation-local. Native metadata writes and
appending dynamic declared names use copy-on-write for the affected collection.
Opaque descriptors never cross threads through this cache. Module callbacks
and default factories must remain loaded while a context using them is live.

Before native writeback, Magician validates returned values and visible scope
graphs for restricted foreign PCNTL callables. Each context has a sticky
capability set when a foreign callable is retained or copied, or a foreign-context
closure target is registered. Contexts that have never acquired that metadata
skip the graph walk and scope-cell collection. Once set, the capability stays
active through handler replacement and pin cleanup. Full validation then covers
cyclic containers, globals, detached handlers, and scope writes before a throw.
Ordinary scope synchronization and throwable propagation use the same paths.

Magician has no direct PCRE2 symbols in its base static library. If the final
EIR module requires the regex runtime, generated eval setup registers the
managed `elephc_pcre2_v1_*` shim callbacks before creating the context.
Magician then exposes its regex builtin area through that opaque provider. With
no provider, `preg_*` names are absent from dynamic eval lookup and calling one
fails at runtime. Opaque dynamic source can opt into that capability with
`--with-regex`; visible static regex use enables it through normal feature
detection.

Top-level scope setup also seeds `$argc` and `$argv`. Function fragments can
bind those values or compiler-known program globals with PHP `global` aliases.
By-value closure captures synchronize only their captured copy; by-reference
captures share a ref cell whose storage is widened before it crosses the
barrier when necessary.

## Shared value ABI and ownership

Magician does not introduce a second PHP value layout. The generated runtime
exports C-ABI hooks that box, unbox, retain, release, compare, cast, iterate,
and mutate the same `Mixed` cells used by native code. Array writes still pass
through the normal copy-on-write helpers, and object/class operations reuse
generated metadata when the bridge shape is supported.

`RuntimeCellHandle` also carries Rust-only provenance. A handle returned from
durable context, scope, constant, property, or class storage is borrowed; a
handle created by a constructor, copy, retain, or ownership-transferring result
API is owned. This marker never crosses the C ABI. Raw argument and mutable
reference slots contain contiguous `RuntimeCell *` values, and FFI entrypoints
reconstruct raw pointers with owned provenance by default. APIs that transfer
one owner to Magician keep that default; FFI entrypoints receiving caller-owned
inputs explicitly convert the reconstructed handle to borrowed provenance.

Runtime string contexts that encounter an eval-declared object use
`__elephc_eval_string_context`. The bridge returns the same `ElephcEvalResult`
value-or-throwable shape as method calls: successful strings are persisted while
the formatter copies them, and escaped `__toString()` exceptions enter the native
`__rt_throw_current` path so surrounding compiled `try`/`catch` blocks remain
authoritative.

An eval-declared class that extends a compiled class keeps the compiled parent's
class id in its object header, so class-id tables and vtables select the
parent's method. Every native object-to-string route therefore asks
`__elephc_eval_dynamic_object_has_to_string` first
(`abi::emit_eval_object_has_to_string`) and uses the string-context bridge when
it answers yes: the shared casts, the compiled `__toString` dispatch, explicit
`__toString()` calls on a typed receiver, and `unserialize()`'s
`allowed_classes`. The uncaught-exception report asks
`__elephc_eval_dynamic_object_class_name` for the class name for the same
reason. The probes are emitted only when the eval bridge is linked, and not for
a receiver whose static class is final.

Scope setters retain the value stored in the context; getters expose borrowed
handles. An expression consumer that requires an owned PHP value copies that
borrowed cell through the shared scope-copy helper. Arrays retain their cursor
and alias side metadata while receiving an independent copy-on-write cell;
objects and resources preserve their PHP identity. Normal returns, runtime
fatals, thrown values, early fragment returns, and function cleanup must all
balance those cells. Persistent declarations and metadata live in the eval
context until its owning generated function or process scope is destroyed.

Dynamic callable binders borrow the caller's evaluated arguments and own any
materialized defaults, coercions or variadic collectors. They retire those
internal owners after the activation scope has preserved its return value and
completed reference writeback. A failed binding releases every prepared owner.

The final ABI owner of an eval context also releases its stored static locals,
static properties and materialized class constants. Generated
`__elephc_eval_context_free` calls Rust's `__elephc_eval_context_free_v2`, which
returns an owned destructor exception after retiring every detached batch. The
native adapter propagates that exception after Rust returns. Destructor dispatch
stays registered during these releases, and nested ABI owner releases cannot
free the context while the batch is running. Retained callback owners and PCNTL
registrations continue to defer final reclamation.

Cycle collection uses `__elephc_eval_gc_collect_cycles_v2(Throwable **out)`:
native exceptions are caught below the Rust activation and returned as an owned
boxed Throwable. The destructor callback installed through
`__elephc_eval_install_dynamic_object_destructor_hook_v2` likewise receives a
Throwable output slot, returning zero for a missing target, one for success,
or two for an escaping exception. Native code propagates that exception only
after the callback returns from Rust. These versioned symbols have no legacy
aliases, so incompatible prebuilt Magician archives fail at link time instead
of calling a different argument ABI. The eval-context layout version is separate.

Scalar bitwise NOT uses `__elephc_eval_value_bit_not_v1(value, result_out)`.
Its native handler contains both TypeError and exceptions from float-conversion
diagnostic callbacks below the Rust activation. Status zero publishes an owned
Mixed result; status two leaves a pending Throwable for the interpreter's normal
catch machinery. The callback restores exception, call-frame, diagnostic, and
GC suppression state before returning. There is no unprotected legacy alias.

The Rust-only `RuntimeCellHandle` records whether an expression borrows a stored
cell or transfers an owner. Native C-ABI arguments and by-reference slots remain
raw cell pointers, never the Rust handle structure. Core adapters and scalar
expression consumers retain borrowed operands before evaluating later operands,
then release their leases on success and failure. Conditions consume their
temporary results; assignments transfer an owner and balance replacements even
when the old and new cell pointers coincide. Class-default collection builders
also acquire a lease for defaults borrowed from persistent class constants or
enum cases before inserting and releasing their temporary operands.

By-value `foreach` likewise owns its evaluated receiver until iteration finishes.
The receiver lease survives body callbacks and replacement of its source local,
then retires on normal completion, `break`, `return`, or failure. Literal temporary
arrays do not depend on a scope binding to keep their owner balanced.

Builtin lookup is also shared at the contract boundary. Magician joins its
implementation hooks to the same `BuiltinId` used by the compiler. For compatible
boxed-cell operations it dispatches a typed `RuntimeBuiltinId` through
`__elephc_runtime_builtin_call_v1`; arguments are borrowed and a successful result
transfers one fresh cell through `result_out`. Unknown IDs and unsupported arities
fail closed. The compiler emits target-aware wrappers for macOS ARM64, Linux ARM64,
and Linux x86_64. By-reference/lvalue, callable, reflection, resource,
eval-declaration, and partial-signature behavior remains on an explicit Magician
adapter with a catalog-audited reason.

Reflected AOT member names cross the same boundary as generated data tables, and
those tables store the **declared** spelling, not the case-insensitive lookup
key. `_eval_reflection_methods` is emitted from each class-like's `method_decls`
(`src/codegen_support/runtime/data/user.rs`), so `__elephc_eval_reflection_method_names`
hands the interpreter `Match` for a method written `Match`. Every reader of the
table compares with `__rt_strcasecmp`, which is what makes that safe: the stored
spelling decides only what is *reported*, never which row a lookup finds. The
interpreter must therefore not re-normalize a name it took from the table — doing
so is how `ReflectionMethod::getName()` inside `eval()` came to answer `match`
while the same program's compiled reflection answered `Match` (issue #571).

Eval array reads use a dedicated owned shared-cell mode. Unlike an ordinary
PHP array read, which detaches a boxed zval to preserve value semantics, the
bridge must retain the exact stored cell because that handle can be the
writeback target for an AOT by-reference method, constructor, reflection, or
callable invocation. This mode is separate from the nested-write fetch, which
COW-normalizes the outer container and detaches the selected zval before
mutation.

Native instance and static methods returning by reference publish a reference-cell
address in the integer result register. The eval bridge copies the referenced
value into an owned Mixed result before retiring the transferred cell lease,
using the descriptor invoker's shared conversion. It does not read the by-value
ownership marker for these returns. Eval receives a value copy rather than a
binding to the native reference cell.

Static intrinsic dispatch admits the reviewed `Fiber::suspend` method wrapper.
The wrapper clones the boxed suspension value before the runtime consumes it,
omits the hidden called-class argument, and publishes the returned cell's
ownership marker. Generic eval method calls and callable lookup share this
admission rule, so suspension inside an eval callback reaches the same native
coroutine boundary on every supported target.

Rust-owned temporary argument arrays for native constructors, instance methods
and static methods publish an extended activation on the current coroutine stack.
Its pure visitor reports the actual Rust pointer field as an owning graph edge.
Taking that cell clears the field before native cleanup can execute PHP; a Rust
guard detaches the pinned record after the protected native boundary returns.
The visitor adds no retain and does not treat copied borrowed handles as owners.
The same inventory covers independently acquired source argument leases and
temporary reference receivers through dispatch, writeback and cleanup. Each
source field disappears before its release can reenter PHP. Shared reference
provenance follows ownership from its original field into the native pin's
owning field. That field remains visible while argument preparation is pending;
native parameter entry clears it before consuming the lease. Borrowed descriptors
do not add another graph edge.
Binder-owned default values, callable conversions and variadic keys remain visible
through native invocation and reference writeback. Native function descriptors also
publish their Rust-owned argument array, independently of its retained entries.
Argument cleanup moves its obligations into stable slots and clears each slot
before release. The promoted call result has a separate slot until cleanup ends,
so a destructor that suspends cannot turn the held result into an external root.
Synthesized wrapper and magic-method arguments expose their original owner vectors
through dispatch, then transfer those obligations to the shared cleanup slots.
Owned operand prefixes stay visible while later operands are evaluated, and their
complete inventory remains visible through the consumer. This includes temporary
method receivers. Cleanup transfers the leases into slots cleared before release.

## Runtime generic specialization

`crates/elephc-generics` owns structural type terms, conflict detection, written argument binding,
dependent defaults, and the specialization depth limit shared by the compiler and Magician.
Compiler adapters live in `src/generics/shared.rs`; runtime dispatch lives in
`crates/elephc-magician/src/interpreter/generics/` and its parent module.

Chopper records the positions of type-parameter uses while parsing the declaration. Magician
lowers the AST to EvalIR and retains an `EvalGenericTemplate` with the declaration prototype,
runtime tokens, lexical imports and namespace, and those token positions. Replay
substitutes those positions only, preserving unrelated identifiers and literal bytes. Constructor
slots have separate lexical identities so promotion and shadowing remain correct.
Class-reference type arguments are consumed only after lookahead parses a complete list;
ordinary comparisons after `instanceof` or `new` remain expression operators.
PHPDoc inheritance edits match the complete written parent name within the tag's `extends` or
`implements` clause, with at most one inserted list per parent and native arguments taking priority.

Runtime dispatch borrows arguments after their single source-order evaluation, completes bindings,
checks bounds, and replays a concrete ordinary declaration. Functions and classes enter the normal
context registries; method specializations are cached by declaring class and concrete method name.
Eval and included-program entry share strict-PHP checks, CLI-global seeding, direct
template hoisting, and early binding through `execute_program_statements`.
Early binding (`statements/early_binding.rs`) declares, before the first statement, the
top-level functions and the class, interface and trait shapes PHP links at compile time, and
returns per-statement flags so execution and resumed jumps skip them. Binding evaluates no
member (constants and defaults are evaluated at their first use), and it is the moment a class
copies its parent's default table (`eval_record_declaration_snapshot`): program entry for a
class bound early, its statement for any other.
Nested statement lists register and validate templates only when execution reaches their
declaration, preserving return, throw, break, and continue behavior and redeclaration errors.
Constructor inference omits null and empty arrays using concrete runtime tags, so zero-property
native objects still contribute their class types.
Class relation registration instantiates generic parents, interfaces, and traits before ordinary
validation. A recursion guard rejects cyclic generic inheritance, and type growth is bounded.
Signature compatibility projects concrete bindings through class and interface ancestors,
including specializations that have not yet entered the runtime registry. Variance checks
run again before specialization or cached class access, using the current dependency registry
so later trait, class-parent, or interface declarations cannot invalidate an earlier promise.
They include public and protected trait members and nested trait uses, with method-local slots
shielded from enclosing template substitutions. Qualified adaptations resolve against the
complete trait-use list before the effective imported method surface is checked.
Class identities put class and constructor slots in a single argument list. Constructor slots
remain part of the registry key; class-shaped inference and variance compare only class slots.
Written lists extending beyond class slots bind the combined class/constructor parameters, so
concrete names and parent references resolve independently of specialization cache order.
Failed initialization releases the allocated receiver on property-default, argument-binding, or
constructor errors and suppresses its destructor. An escaped `$this` retains class/property
metadata until its remaining owners release it, matching PHP's failed-construction behavior.

Generated-code context calls and callable dispatch use the same specialization resolver before
ordinary binding. The public context-call entry points live in `interpreter/context_calls.rs`;
first-class function callables may retain a template name until arguments determine its slots.

Structural `EvalParameterTypeVariant::Generic` contracts validate boxed arrays and typed callbacks
at existing argument and return boundaries. Indexed contracts reject associative storage. Typed
local writes validate before mutation, including nullable and union array arms, normalized keys,
and the existing contents of a selected union arm. Local reference groups collect every declared
contract. Persistent wrappers carry those contracts in `context/local_types.rs`, so aliases,
reference parameters, captures, and returned array references enforce the same constraints.
The metadata borrows runtime storage and uses allocation retirement tokens to prevent contracts
from following reused addresses. Rejected typed declarations restore the previous local contract,
and property writes preserve shared wrappers while validating before mutation.
Replacing a wrapper's value refreshes its element aliases and cursor metadata from the RHS
before releasing the previous payload; a replacement without metadata clears the old entries.
Array-element writeback copies the live receiver's metadata onto its shallow clone before
replacing shared storage, including nested `Cell` targets. Updating one element preserves
sibling references and the current or exhausted array cursor.
Independent value copies retain their ordinary COW semantics.
Float and bool keys use a temporary integer
cell for contract validation; that cell is released on success and failure, while storage receives
the original key so native normalization and diagnostics keep their existing operands. No new
value representation or target-specific ABI is introduced. PHPDoc token provenance preserves strict
mode acceptance; `EvalProgram` records native syntax for rejection before execution. The current
file-cache layout includes retained templates, tokens, imports, structural types, typed locals,
and the conservative caller-scope access mask, alongside preserved source spelling for direct
and first-class function calls, native deferred-default error expressions, and retained readonly
setter contracts.
`FORMAT_VERSION` in `crates/elephc-magician/src/script_cache/file_store.rs` identifies the complete
serialized layout; incompatible entries are rejected before decoding. Format changes invalidate
older generic and ordinary eval entries, including incorrectly rewritten PHPDoc parents and
member annotations discarded after uppercase or mixed-case native class-like keywords.
Earlier format changes also invalidated stored parse errors for valid comparisons after class references.
The format guard covers the combined serialized IR and its corresponding type sources.
Format 28 records the source change for bytecode-backed function metadata. Executable
images remain excluded from serialization, but the conservative source guard still
requires a new cache identity.
Format 31 retains interpolation formatting casts and lexer prefix tokens, so old
entries cannot erase the distinction between formatting and ordinary concatenation.
Retained token streams distinguish reserved words used as qualified-name segments, so
entries written before that token variant was introduced must also be rejected.
Format 24 also retains method reference-return flags and generic dimension-write
statements; older entries cannot describe that combined layout.

Native callable defaults retain array-unpack operands through a private array-element marker.
Registration validates and normalizes that marker before execution; it is not public PHP syntax.
The interpreter evaluates each unpack operand once, appends numeric entries, overwrites string
keys, and releases partial results if evaluation fails. Generated code checks registration results
before installing a default factory. Native class-initialization errors have a separate catalog
entry from reflected property defaults: static access checks visibility first, then initialization,
without invalidating an independently readable `ReflectionProperty` default.

## Parsing and cache

Dynamic source is parsed into Magician's immutable EvalIR. The process-wide
parse cache stores both successful parse results and parse errors by exact
source bytes:

- FIFO capacity: 256 distinct fragments;
- maximum cacheable fragment size: 64 KiB;
- cached data: immutable `Arc<EvalProgram>` or `EvalParseError` only;
- excluded data: scopes, cells, declarations, context, and call-site magic
  constant values.

The same cache is used by the public eval FFI entry and nested eval
execution. Large one-off fragments bypass it instead of occupying global cache
capacity. Included files have their own memo (`parse_script_cached`), with the
same cap: a file starts in HTML mode and a fragment in PHP mode, so the same
bytes parse to different programs and must never share a key.

A few source forms have their own EvalIR nodes rather than a builtin call.
`EvalExpr::ErrorSuppress` implements `@` the way php-src's `BEGIN_SILENCE` /
`END_SILENCE` do: it masks `error_reporting` down to the fatal levels through the
generated runtime's `__elephc_eval_error_reporting` hook (the eval context keeps the
mask when no runtime is linked) and restores it on every exit, so the native warning
dispatcher hides diagnostics raised by eval code and by compiled code it calls.
Compiled `@` uses the runtime suppression depth instead; both leave a user error
handler in place. `EvalExpr::Throw` raises through the pending-Throwable channel that
calls already use. `EvalStmt::ConstDecl` registers a `const` statement's
namespace-qualified name when it runs, with PHP's profile-dependent redefinition
warning; lowering first checks that the initializer is a constant expression
(`lower/constant_expressions.rs`), so an invalid one refuses the whole fragment, and
wraps each property-fetch receiver in `EvalExpr::ConstantPropertyReceiver`, which raises
PHP's `Error` unless the receiver is an enum case. A `throw` statement or expression whose
operand is not a `Throwable` object raises PHP's catchable `Error` instead. `EvalFunction` and `EvalStmt::FunctionDecl` record `function &f()` for
reflection; such a function is kept out of the bytecode slice.

`EvalStmt::DimensionWrite` carries a complete receiver expression, an optional
index, a compound operator, and the RHS. Magician prepares computed roots and
keys before evaluating the RHS, then resolves live variable and property storage.
The dimension writer retains every traversed parent, applies native object
handlers directly, and propagates copied array replacements back through their
index, property, static-property, or local attachment. Ordinary overloaded dimensions
returning a non-object insert a discard attachment and emit an indirect-modification
notice: the disposable copy never goes back through `offsetSet`. Failed native
write-select results also discard replacements, without duplicating their notice.
Object-handle children preserve shared mutation. Inherited builtin `ArrayObject`
and `ArrayIterator` getters keep write-through storage, including eval subclasses;
writeback uses the builtin storage method rather than an eval `offsetSet` override.
A native subclass overriding `offsetSet` raises an explicit unsupported-write Error
when a nested array replacement needs writeback, because its bridge has no separate
non-virtual entry. For ordinary overloaded dimensions, by-reference `offsetGet`
runs once and object results retain the identity path. A non-object result raises
`Error: Unsupported dimension write: by-reference offsetGet`, for both eval and
native methods, after its selected owner has joined reverse cleanup. Absent array children autovivify without read warnings; all
intermediate owners retire in reverse order on normal completion and failure.
A temporary array without an attachment is refused before mutation. The parser shares these mutation tails with `for`
clauses, and the property-hook and static-local visitors cover the new statement.

Nested `UnsetArrayElement` receivers reuse `PreparedWriteReceiver`: computed roots
and inner keys are captured first, the final key runs once, and
`finish_property_unset_receiver` then selects live storage without creating missing
dimensions. Object leaves use the captured key with the existing unset adapter;
array leaves raise an explicit unsupported-storage Error. Captures retire in reverse
order even when key evaluation or an unset handler throws.
Dimension hops distinguish quiet nulls and deprecated false values from invalid
scalar containers. The AOT unset traversal applies the same check before its quiet
offset read, protecting a temporary parent across diagnostic callbacks and throws.
Both traversals carry the next fetch kind to distinguish string offsets used as
objects from those used as arrays. Eval validates object indexability before its
read bridge, and compiled closure cells use the same catchable object-as-array Error.
Object leaves keep native adapters or eval-aware public ArrayAccess method dispatch
after an interface check. Property-container fetches reject compiled and eval-backed
Closure identities after converting the name; final property removal stays quiet.
Closure offset errors use their known class name before ordinary class lookup,
including when compiled callable cells share a function with opaque eval.
Receiver, converted-name and result owners remain published through these checks
and through normal cleanup.

Literal eval AOT plans receive an immutable `EvalSourceProfile` containing the
physical call site's PHP-only visibility and the compilation's semantic profile.
The same profile travels on source-sensitive EIR data references, and internal
fragment names include the semantic ABI and profile bits. EIR validation refuses
metadata that disagrees with its module.

`EvalProgram` retains the semantic policy used during tokenization. Hosts using
`parse_fragment_with_semantics()` must install the same profile on the execution
context. Pre-parsed execution returns `AbiMismatch` before running a mismatched
program. Runtime includes apply the same check, including the direct walker replay
path. This prevents reuse of already-normalized literals or interpolation keys
under different guarantees.

Generated native value hooks expose their semantic ABI and immutable profile
through two C getters. The native profile setter rejects mismatches before
pinning a context. Program entry and direct walker replay also check the
`RuntimeValueOps::fixed_semantic_profile()` contract before value operations.
Existing host adapters default to permissive hooks. A host may return `None`
only when its primitives do not encode a fixed semantic policy. The versioned
profile decoder is shared by context installation, native hooks and disk-cache
identity checks.


Native snapshot imports distinguish three `EvalBindingRole` values:
`Contract` preserves the existing inferred local-kind constraint, `Source`
transports checked source evidence, and `DeclaredSource` also retains an explicit
local declaration. The checker records source types at the eval call site;
EIR lowering publishes them only for a present native binding. These decisions
participate in the optimizer's protected names and spans.

`__elephc_eval_scope_source_type_v1` stages the full logical type before the
value flush. `set_from_aot` consumes that metadata and stamps the source with
the newly imported binding generation and current write epoch. Shared
`SOURCE_DECLARED` and `SOURCE_ARRAY_CONTENTS` flags separate declaration
validation from conditional inferred-array contents. Neither source transport
nor inferred contents adds an inferred whole-binding `Locals` constraint.
Native snapshot retirement removes the transient source facts.

Logical source snapshots belong to scope bindings and evaluated arguments. A
snapshot may contain optional per-key entry evidence for a literal argument array;
this evidence is separate from its inferred homogeneous content constraint. Stored
arrays and value copies preserve entry snapshots, while binding generations and
canonical reference writes invalidate stale evidence. Entry proofs keep their
original write epochs. Observation stamps use a common monotonic sequence across
eval contexts, while each context retains weak per-allocation last-write records.
Reading a stored snapshot retains the container's declared
alternatives or observed predicate view, so element evidence cannot narrow an
explicit `mixed` container by itself. Spread, callback-array and reflection
invocation share the same entry projection and owner cleanup adapters. Native
function and method binders also retain source packets through named, variadic and
default normalization. They check logical alternatives and canonical reference
stamps before coercing payloads; method variadic collectors keep each entry's
optional evidence independently. Logical operator result domains preserve finite
alternatives, exact float and checked integer signatures, and reviewed native
class result kinds. Lazy conditional expressions retain the reached branch's
source, and selected boolean signatures validate every logical alternative before
truthiness conversion. Dynamic invocation captures the normalized callable's
immutable declared return before argument effects, resolving bound and late-static
class scopes through the same declaration resolver. The value and optional source
leave the receiver owner scope together. Unknown or missing descriptor declarations
remain unknown rather than acquiring evidence from their current return tags.
Callback forwarding through `call_user_func` and `call_user_func_array` carries
the selected target declaration through the shared argument owner coordinator,
including nested wrappers. Each invocation returns its value and optional source
together; source metadata never uses a global last-result slot.
Selected object and static method calls retain their actual declaration through
argument effects. Runtime member names validate their logical string-conversion
domain before conversion; class selectors require a string or object source.
Reflection `invoke` and `invokeArgs` read the reflected declaration, including
callback forwarding. Discarded method results share the same receiver scope and
retain their existing warning behavior.
Nullsafe postfix chains carry each reached value and its optional logical source
separately from the upstream short-circuit marker. A method returning null keeps
its ordinary successor; an upstream nullsafe short circuit skips later selectors,
keys and arguments. Quiet `??` probes preserve missing roots and initialized null
receivers without deriving type evidence from them. Reached PHP array/string
keys use their source alternatives; custom ArrayAccess keys keep their own domain.
Ordinary postfix accesses reuse this same source and owner scope. A reached index
or dynamic member selector runs before its access proof is checked; method
arguments remain behind receiver validation. Open array elements and undeclared
properties retain unknown sources instead of inheriting their current value tags.
Foreach checks its iterable source and publishes declared array key/value domains
or selected Iterator method returns with the prepared operands. IteratorAggregate
results use the same iterable check. `Mixed + Bools` also checks the declared
`valid()` result. Source metadata stays outside runtime owner slots, while the
existing value-before-key publication and destructor cleanup order remains intact.
ArrayTypes loop content origins preserve their separate conditional role.
Dynamic class consumers share a class operand scope. Class source validation and
resolution precede member selectors and later arguments. Constructors preserve
the selected nominal result; static reads and first-class methods keep immutable
declaration metadata. Dynamic static writes normalize to the ordinary static
statement dispatcher, with the class owner retained through RHS effects and
released on success or failure.
Declared property writes reuse the original-RHS weak candidate planner. Unaliased
writes recheck access after conversion callbacks; aliases retain the original
input for joint source arbitration. Mixed and ArrayTypes select the same checked
reference machinery. A new typed property alias contributes a stack-scoped
prospective declaration to exactly one publication, before callbacks execute.
Nested callback writes keep the actual unbound storage rules; successful binding
then publishes the normal property association. These admissions own metadata,
while existing runtime frames retain the original values and canonical cells.
Interior local array writes additionally project the live property associations
into conditional content checks. These borrowed obligations are consulted at the
write and never copied into persistent local or parameter contracts, so retiring
the receiver releases its constraints. Whole reference replacements still use
the original-RHS coordinator and preserve weak scalar conversion. Instance and
static property defaults share initialization that widens an integer literal
to a sole declared float representation, independently of assignment coercions.
Untyped array defaults additionally establish conditional origins owned by the
physical property binding. Whole replacements validate that origin, while
instance/static dimension writers validate the candidate element before any
published payload changes. Private storage names and cloned bindings retain
separate origins; unset and final-object retirement remove instance metadata.
Each origin tracks its currently published array through an allocation-validity
token, without retaining a PHP owner. Canonical reference checks also inspect
these property-owned roots, so nested element aliases cannot invalidate their
contents. Rebinding or replacing a property retires only its departed root.
Checked property profiles validate declared defaults before publishing successful
initialization and derive the same conditional roots from explicit structural
declarations, independently from inferred array policy. Reinitialization after
unset recreates these declaration-backed obligations. Conditional content
projections validate array candidates without contributing a scalar coercion
candidate; real declarations, including explicit mixed, retain their normal
role in joint reference conversion arbitration.
Source-aware whole-property writes retain RHS proof packets through the existing
late-receiver/name operand owner scope. They reuse call argument source checks
for an authorized physical declaration, and pass the original packet into a
selected setter hook's input contract. Validated internal stores retain their
separate role. Runtime first array producers use the shared content-origin
planner, preserving explicit mixed openness and leaving rejected origins pending.
Canonical reference replacement publishes a prepared origin before retiring its
old value. Readonly and visibility failures retain their original ordering.

Native descriptor signatures retain their original twelve physical metadata words.
Flag bit 1 marks an appended logical-source record pointer at word 12. The
versioned record carries optional parameter and return declarations as JSON of the
shared structural `Type`, preserving nested arrays and unions independently from
storage tags or PHP reflection names. A signature without the flag supplies no
logical source evidence and is read without accessing the extension slot. Mixed
rejects invocation through such legacy descriptors with a catchable TypeError;
permissive invocation retains its existing behavior. An untyped parameter in a
new record remains distinct from an absent record. The same data-section writer emits this record for every supported target.


## Runtime script cache

**Sources:** `crates/elephc-magician/src/script_cache/`, the
`__elephc_eval_*opcache*` symbols in `crates/elephc-magician/src/ffi/context.rs`,
and `src/opcache_prelude/`.

A PHP file included at run time — a path only `eval()` can reach — is the one
part of a binary that is not compiled at link time. The runtime script cache is
OPcache's cache for those files; what OPcache reports about compiled code is
emulated from the compile-time manifest instead. Every piece of it is inert
unless the cache is enabled for the binary (`ScriptCacheConfig::enabled`, the
same predicate as `opcache_cache_enabled`), so a default CLI binary caches
nothing and behaves as it did before the cache existed. The user-facing rules
are in [OPcache](../php/opcache.md); the invariants below are what the
implementation must keep.

### The unit and the load path

The PHP-visible unit is the FILE, keyed by its canonical path. Internally, each
semantic profile has an independent parser entry for that path. `segments::parse_script`
parses a whole file as PHP compiles it: the tags cut it, inline HTML becomes
`echo` of its exact bytes, and the pieces join into one token stream parsed
once, so a block may span the tags and a parse error anywhere fails the whole
file. A profile entry holds that one program (or the parse error).

`store::load_script` serves a warm entry, or fills one in this order, which is
php-src's and is pinned by tests:

1. Open the file ONCE and take the bytes, the mtime and the size from that
   handle, so a rewrite between a read and a `stat` cannot pair new metadata
   with old bytes.
2. Consult the on-disk cache first: its refusals decide what may be COMPILED
   into the cache, not whether a stored entry may be served.
3. Refuse, in order: the blacklist (`blacklist_misses`, stored nowhere), a
   timestamp that cannot be recorded or is younger than
   `opcache.file_update_protection` (`misses`), then `opcache.max_file_size`
   (`blacklist_misses`). A refused script still RUNS.
4. Never cache a file that did not parse, in memory or on disk: a fixed file
   must not keep raising the old error.

With the cache disabled, nothing is stored and the file memo above keeps a
repeated include off the parser.

### Freshness

A fill records `revalidate_at = request_time + opcache.revalidate_freq`, and
the file is `stat`ed again only once that has passed; `validate_timestamps=0`
never re-`stat`s. Validation compares the TIMESTAMP ALONE, as php-src does. A
failed revalidation marks the entry discarded BEFORE the fill decides on the
replacement, so a refused replacement never leaves the old version live. The
request time is fixed per request: `__elephc_eval_configure_opcache` stamps it,
once in the CLI prologue and once per `--web` request.

Discarded profile variants no longer participate in path staleness checks, so a
stale retired variant cannot invalidate a fresh live sibling. OPcache status
still exposes one row per path: it sums hits and retained memory across profile
variants, takes freshness from the most recently used live variant, and reports
timestamp `0` only when every variant for that path is discarded. The
`num_cached_scripts` counter counts those distinct paths, while capacity still
counts every internal profile artifact.

### Capacity

The cache NEVER evicts. Once the `opcache.memory_consumption` byte budget (the
sum of the entries' `memory_footprint`, their source length) or the entry
ceiling (`opcache.max_accelerated_files` rounded to php-src's prime, less the
scripts compiled into the binary) is reached, it refuses new entries and
latches `cache_full`. A forced `opcache_invalidate()` marks an entry
discarded rather than removing it, as php-src keeps the slot until a restart.

### Restarts and request boundaries

`opcache_reset()` only SCHEDULES a restart: within the request the cache keeps
answering and every counter stays put. `__elephc_eval_opcache_apply_restart`,
which generated code emits at the top of each `--web` request, performs it and
drops the request's `ini_set()` overrides. A CLI program is one request and
never flushes, which is what reference PHP does with no next request.
Configuration is installed at startup by generated code
(`__elephc_eval_configure_opcache`, then `__elephc_eval_opcache_swap_directive`),
not when the first eval context is built, so every call in the program sees the
same configuration. The blacklist is loaded once per process.

### The on-disk cache

`file_store` implements `opcache.file_cache`. Invariants:

- An entry lives at
  `<file_cache>/<crate version>-<FORMAT_VERSION>/<path hash>-<semantic ABI>-<profile>.bin`.
  Its header carries a magic, the format version, the semantic ABI and profile
  bits, the canonical path's raw bytes, the mtime, the size and the writer's
  `revalidate`. A read checks the
  header on the raw bytes before decoding, bounds the decode by the file size,
  verifies the decoded program's own parser profile, and treats every failure as
  a miss.
- Identity is unconditional (path bytes, semantic ABI and profile must match).
  Memory entries follow the same profile rule. Each path-and-profile pair has an
  independent slot, so a failed fill in one eval context cannot discard the warm,
  timestamp-free script owned by another context. Path invalidation still retires
  every profile variant. Fragment and uncached-file parse memos also separate
  successful results and errors by profile, sharing their existing total capacity
  across profiles. Freshness is checked
  only under `validate_timestamps`, and a stale entry is removed by the read
  that rejects it.
- A write goes to an `O_EXCL` temporary under a random name, then a rename.
  `opcache.file_cache_read_only` writes nothing and deletes nothing.
- **bincode is not self-describing**, so an entry written for another EvalIR
  shape can decode into plausible garbage. `format_guard` fingerprints the
  code lines of `eval_ir/*.rs`, serialized lexer tokens and parser import state,
  the generic type contract, `segments.rs` and `errors.rs`; when it fails,
  bump `FORMAT_VERSION` and re-record the fingerprint. A change to the stored
  header (`CacheFile`, in `file_store.rs`) is invisible to the guard and needs
  a manual bump. Never reuse a version number that has been published.

### The native bridges

The natively compiled `opcache_*` functions reach this cache through the
internal `__elephc_opcache_rt_*` builtins, backed by the FFI symbols above, so
native code and `eval()` give the same answers. With no eval bridge linked,
each call folds to `0` at lowering time; `opcache_compile_file()`, whose job is
to create an entry, links the interpreter by itself.

Configured binaries supply every OPcache declaration for interpreter-capable eval,
including literal fragments with runtime-selected callable names. The shared AOT
planner excludes native and scope-only literals from this broad injection, so those
fragments do not acquire a dynamic cache or file-cache startup validation.

Free-function registration carries the declaration's compiler-internal origin
in bit 2 of the existing signature flags word. AST source mode sets the EIR
function flag, and the target-aware registration preserves it for Magician.
OPcache internal argument binding applies to generated preludes and fallback
handlers; functions declared by the user keep their own signatures and reference
semantics. Legacy registrations without the origin bit keep user semantics.

Cached-script snapshots retain native `PathBuf` values. The borrowed-string FFI
copies their encoded bytes into its thread-local buffer without a UTF-8
conversion, so distinct Unix filenames remain distinct status keys and the
reported paths can be passed back to invalidation.

The integration suites are `tests/opcache_runtime_cache_tests.rs`,
`opcache_file_cache_tests.rs`, `opcache_blacklist_tests.rs` and
`opcache_strict_invalidate_tests.rs`; unit tests sit beside each module
(`store_tests.rs`, `file_store.rs`, `segments.rs`). Each rule above was
measured against reference PHP, and the comment at each site records the
measurement.

## Linking and targets

`RuntimeFeatures::eval_scope` emits only the core scope helpers.
`RuntimeFeatures::eval_bridge` additionally links `libelephc_magician.a`, but
not PCRE2. `RuntimeFeatures::regex` independently resolves managed PCRE2 and
causes eval setup to register the provider callbacks. The bridge is registered
in `src/linker/` as `--with-eval` with the optional
`ELEPHC_MAGICIAN_LIB_DIR` archive-directory override. Normal compilation
derives both features independently; `--with-eval` force-loads the archive,
while `--with-regex` force-enables the regex runtime for opaque source. Neither
flag alters AOT eligibility.

All eval lowering and bridge ABI paths are target-aware and covered by
dedicated integration shards on macOS ARM64, Linux ARM64, and Linux x86_64.
Shared lowering must use the existing ABI helpers rather than assume a specific
register set or object format.

## Documentation ownership

The exhaustive language subset, reflection behavior, builtins, and known gaps
belong in [Eval](../php/eval.md). Per-builtin AOT/eval availability is generated
from the shared `elephc-builtin-contract` catalog joined to the `builtin!` and
`eval_builtin!` backend registries in the
[Builtin Reference](../php/builtins.md). [The Runtime](the-runtime.md) documents
the shared `__rt_*` assembly families and links here for the optional eval
boundary.


## Checked element-read boundary

The Indexing implementation shares the existing native lookup instead of
probing and then reading the same key. `RuntimeValueOps::array_get_checked`
returns `Some(owned_cell)` for a present element, including initialized null,
and `None` for a missing element. Its reference-preserving mode keeps a stored
reference identity; ordinary reads detach reference cells through the existing
copy contract. Providers implement this operation explicitly.

The generated `__elephc_eval_value_array_get_checked` callback normalizes its key
once and uses report mode `8` plus canonical-tuple mode `16` in
`__rt_mixed_array_get`. The receiver-side reader skips repeat normalization. A real array/hash/string
miss returns a null pointer with no cell owner. Successful reads return owned
Mixed cells. Rust creates `OutOfBoundsException` through the interpreter's
pending-throwable channel, so missing-read failure does not unwind across a Rust
stack frame. Native EIR uses the separate checked mode `4`; warning mode `1` and
internal write-fetch mode `2` remain independent.

`eval_array_get_quiet_result` is the shared intentional-probe and writable-root
read. Coalescing traverses only the receiver chain quietly; key expressions keep
their ordinary initialization and indexing checks. Slot creation, unset probes,
ArrayAccess hooks and native object dimension protocols keep their existing
contracts. Array expressions and `ArrayGet` currently cause the bytecode
selector to fall back to the tree walker; these checks do not claim a new array
bytecode opcode. The public checker, CLI, interpreter API, includes and REPL
share the same independently selected profile.

Inferred empty array origins use the reserved `@array-contents-pending` term,
separate from declared `array<never>` schemas. The pending planner refines nested
leaves after informative writes and validates each candidate before publishing
its schema. Instance/static dimension writes carry a data-content source role
separate from original argument proof packets. First builtin mutations update
only the live property binding, before displaced-value callbacks, without copying
its obligation into permanent local metadata. Mixed-only literal capture uses
ordinary runtime type projection and does not enable homogeneous array inference.

Mutable consumers retain original operand proofs through receiver and early/late
key staging. Reached instance/static/nested array writes check key domains and
declared element inputs before changing contents. Exact structural element input
checks share packet/reference-epoch validation with PHP argument binding, while
PHP scalar parameters keep their selected weak conversion policy. Computed and
nested receivers project the selected declaration without inspecting their boxed
occupants to manufacture a logical proof. Quiet unset traversal remains quiet.

Generated native registration carries full structural `Type` terms through the
trusted `@logical-type:` encoding. PHP Reflection projects structural arrays and
callables to their PHP display names separately. Exact bare PHP `array` remains
open rather than acquiring a storage-derived key/element constraint. Native
instance/static field contents are checked before storage publication and their
physical declarations feed the shared element-write planner. The compact legacy
registration grammar remains accepted for existing producers.

Mixed catalog predicates can narrow stable physical properties and literal
integer/string array projections. Facts belong to the activation's root binding,
not a global value-handle proof map. Root generations and observation epochs
retire them after replacements, member effects, calls or shared writes. Getter,
magic and ArrayAccess results remain separate values and require their own local
narrowing. Prepared mutable receivers consult reached facts after RHS effects.
Member reference binds validate the original source before hidden alias setup.


## Public strict profile acceptance

All sixteen semantic guarantees are admitted by the compiler and interpreter.
Native source imports use their own EIR role and preserve full structural terms;
only inferred local-kind contracts use the reduced canonical kind representation.
Mixed and ArrayTypes native imports, independent content versus binding policies,
source generation retirement, all five target emitters and the complete public
CLI example are covered by focused regression tests.

Native descriptor `self` and `static` results also preserve their declaration
scopes. The receiver-bound descriptor plus opaque-eval fixture compares ownership
with permissive execution: both currently retain three blocks (384 bytes). This
profile-independent ownership investigation remains separate from source metadata
and is tracked in Code Journal task `97836066`; it is not a clean-heap fixture.
The native array import and complete umbrella examples require clean heaps.
