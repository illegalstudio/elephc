---
title: "The EIR Design"
description: "Specification for elephc's default intermediate representation between AST optimization and assembly emission."
sidebar:
  order: 14
---

**Status:** EIR is the canonical compiler IR and backend contract for v1.0.
The diagnostic `--emit-ir` path lowers the checked and optimized AST into
validated textual EIR, and normal executable/cdylib builds lower that same EIR
into assembly.

**Authoritative source audit for this spec:**

- `src/types/model.rs`
- `crates/elephc-chopper/src/syntax/parser/ast/expr.rs`
- `crates/elephc-chopper/src/syntax/parser/ast/stmt.rs`
- `crates/elephc-chopper/src/syntax/parser/ast/operators.rs`
- `crates/elephc-chopper/src/syntax/parser/ast/types.rs`
- `crates/elephc-chopper/src/syntax/parser/ast/oop.rs`
- `crates/elephc-chopper/src/syntax/parser/ast/ffi.rs`
- `src/ir/`
- `src/ir_lower/`
- `src/codegen/`
- `src/codegen_support/abi/`
- `src/codegen_support/runtime/emitters.rs`
- `src/optimize/effects.rs` and `src/optimize/effects/`

EIR is elephc's intermediate representation. It sits between the AST-level
optimizer and the assembly emitter, giving the compiler a function-wide
control-flow and value model without replacing the hand-written assembly
backend.

EIR is intentionally PHP-shaped. Arrays, hashes, Mixed boxing, callable
descriptors, copy-on-write checks, fatal paths, exception paths, runtime calls,
and exact source evaluation order are first-class compiler concepts. EIR is not
a generic LLVM- or Cranelift-style IR.

## Pipeline Position

Current default production path:

```text
PHP source
  -> Lexer
  -> Parser
  -> Magic constants
  -> Conditional compilation
  -> goto lowering
  -> Resolver
  -> NameResolver
  -> Autoload insertion
  -> AST constant folding
  -> Type checker / warnings
  -> AST optimizer passes
  -> AST -> EIR lowering
  -> EIR validation
  -> EIR optimization passes (fixed-point driver)
  -> EIR -> assembly backend
  -> runtime cache
  -> assembler / linker
  -> binary
```

The AST optimizer remains in front of EIR. It handles PHP-preserving rewrites
that are naturally expressed over syntax: constant folding, local scalar
propagation, control-flow pruning, control-flow normalization, and DCE. EIR
adds what the AST cannot express well: value identity, basic blocks, block
parameters, liveness, dominance, register placement, CSE, LICM, and inlining.

## Backend Contract

Virtual instance, interface and late-static calls validate literal `false` and
`null` parameters against the runtime implementation before ABI coercion.
Ordinary signatures skip the literal guard lookup. A module-local parameter
index caches candidates by method, staticness and argument count, including
empty results, without resolving emitted method bodies. Ancestor traversal
follows the complete chain with cycle detection; valid deep hierarchies do
not lose argument checks.

Runtime callable invokers also check declared `false` and `null` value parameters
before converting their boxed arguments to the callee ABI. Indexed and named
containers use the same checks after normal argument binding. Diagnostics name
the declaring method while dispatch retains the actual receiver or called class.
Temporary source boxes and earlier converted arguments remain rooted until the
call succeeds or unwinds; null has no pushed result slot during source cleanup.

The compiler lowers EIR through the target-aware assembly emitter in
`src/codegen/`.

EIR preserves the hand-written assembly style while adding linear-scan register
allocation plus a fixed-point IR optimization pass driver (see
[Optimization Passes](#optimization-passes)).

## Design Invariants

- EIR preserves PHP source evaluation order separately from ABI parameter order.
- EIR values are SSA: each value is defined exactly once.
- Blocks use block parameters instead of phi nodes.
- PHP runtime concepts remain explicit: `Mixed`, COW arrays/hashes, callables,
  exception/fatal behavior, and ownership operations are not hidden inside a
  generic "call".
- EIR is target-aware through metadata and the selected `Target`, but it does
  not hardcode ARM64/x86_64 register names or stack layouts.
- `src/codegen_support/abi/` remains authoritative for physical ABI lowering.
- Runtime helpers remain outside the EIR `Module`; EIR references them through
  `RuntimeCall` or specialized opcodes.
- Source spans must survive lowering for diagnostics, source maps, and `--emit-ir`
  readability.
- Builder-created effect summaries are conservative. A pass may refine effects
  only when it can prove PHP-visible behavior is preserved.

## Type System

EIR uses a small storage lattice. PHP type details that share the same storage
class are preserved in `Value.php_type` and opcode metadata.

```rust
pub enum IrType {
    I64,
    F64,
    Str,
    Heap(IrHeapKind),
    Void,
}

pub enum IrHeapKind {
    Array,
    Hash,
    Object(String),
    Mixed,
    Iterable,
    Union,
    Buffer(Box<PhpType>),
    Packed(String),
}
```

`IrType` is a storage contract, not a replacement for `PhpType`. Every value
also carries the original or inferred PHP type:

```rust
pub struct Value {
    pub ir_type: IrType,
    pub php_type: PhpType,
    pub def: ValueDef,
    pub ownership: Ownership,
}
```

### PHP Type Mapping

| `PhpType` | `IrType` | Notes |
|---|---|---|
| `Int` | `I64` | Signed 64-bit integer storage. |
| `Float` | `F64` | 64-bit floating-point storage. |
| `Str` | `Str` | `(ptr, len)` pair; ownership may be transient, owned, borrowed, or persistent. |
| `Bool` | `I64` | `0` or `1`, with `php_type = Bool`. |
| `Void` | `Void` when no value is materialized; `I64` null sentinel only when a null value is stored or boxed. |
| `Never` | `Void` | Never materialized; produced paths end in `Return`, `Throw`, `Fatal`, or `Unreachable`. |
| `Iterable` | `Heap(Iterable)` | Type-erased array or traversable object pointer. |
| `Mixed` | `Heap(Mixed)` | Pointer to runtime tagged Mixed cell. |
| `Array(inner)` | `Heap(Array)` | Indexed array heap object; element type stays in `php_type`. |
| `AssocArray { key, value }` | `Heap(Hash)` | Hash table heap object; key/value types stay in `php_type`. |
| `Buffer(inner)` | `Heap(Buffer(inner))` | Opaque generation/index handle resolved through the static buffer descriptor registry; not PHP array COW storage. |
| `Narrow(width)` | never a value | Storage width of a `buffer<T>` element (`buffer<i32>`, `buffer<u8>`, `buffer<f32>`); only appears inside `Buffer(inner)`. Element reads and writes carry its value type (`Int` or `Float`); packed fields keep their width in `PackedFieldInfo::width` instead. |
| `Callable` | `I64` | Callable descriptor address; ownership is tracked separately and released via callable descriptor runtime. |
| `Object(name)` | `Heap(Object(name))` | Runtime object pointer and class metadata. |
| `Packed(name)` | `Heap(Packed(name))` | Pointer/layout handle for packed POD data. |
| `Pointer(tag)` | `I64` | Raw native pointer; optional type tag remains in `php_type`. |
| `Resource(kind)` | `I64` | Runtime/native resource handle; optional kind remains in `php_type`. |
| `Union(members)` | `Heap(Union)` | Runtime representation is boxed like `Mixed`; member set stays in `php_type`. |

`Callable`, `Str`, and refcounted heap values can be owned even when their
storage type is not `Heap(...)`. Ownership is a separate value property.

Because the element and key/value types "stay in `php_type`", an array literal's stamp is
load-bearing: `ArrayGet`/`HashGet` read an element back in the shape the container's
`php_type` claims. A stamp that does not match what was actually stored is not a lost
optimization but a miscompile — a container stamped `array<string, int>` over a hash really
holding `array<string>` returns the inner array's pointer read back as an integer.

Two functions compute that stamp, `array_literal_element_type_for_ir` for an indexed literal
and `assoc_array_literal_value_type_for_ir` for an associative one, and both must stay
context-aware for every element shape they can meet — including a nested array literal, which
they each type by recursing into the same pair of functions. The context-free
`infer_expr_type_syntactic` is only a last-resort fallback: it cannot see a local's type and
answers `Int` for any variable, so reaching it for an element that a local reaches through
fabricates the stamp. Keep the two functions' element-shape arms in step; an arm present in
one and missing in the other is a bug that only shows up in the nesting order that routes
through the incomplete one.
### Array Literal Element Types
`Array(inner)` and `AssocArray { key, value }` carry an element type in
`php_type`, and array-literal lowering converts every element it inserts to match
that stamp. The stamp is load-bearing: a wrong one does not produce a
diagnostic, it produces a conversion.
`array_literal_element_type_for_ir` and its associative twin
`assoc_array_literal_value_type_for_ir` decide it per element:
| element expression | source of the element type |
|---|---|
| a nested array literal | the nested literal's own stamp, recursively |
| a spread | the spread source's element type, widened to `Mixed` when it is `Void`/`Never` |
| a local variable | `ctx.local_types` |
| a constant or class constant | the resolved constant/enum-case metadata |
| a call to a user or extern function | `ctx.functions` / `ctx.extern_functions`, the declared return type |
| a call to a **builtin** | `ctx.builtin_call_types`, keyed by the call's own span |
| a method, static-method, property, or element read | the matching `*_expr_type_for_ir` resolver; a method call on a receiver of no single class takes the return type every declaring class shares, or `Mixed` |
| anything else | `infer_expr_type_syntactic` |
The builtin row is the one with a history. A builtin is in neither function map,
so before issue #1096 it fell through to `infer_expr_type_syntactic`, which
answers a call from a hand-written allowlist of builtin names and returns `Int`
for every name it does not list. `[array_slice($a, 0, 2)]` was stamped
`array<int>`; lowering converted the returned array to match, and `(int)` of a
non-empty array is `1`, so the element read back as `int(1)` with no warning.
The same fallback made every `bool`-returning builtin outside the allowlist
`int(1)`/`int(0)`. Adding one non-call element widened the merge and hid it.
The checker has already asked the registry contract about that exact call and
recorded the answer under the call's own span, which is the node lowering is
looking at. Keying on the span is safe here for the reason it is *not* safe for a
callable: `call_user_func($f, ...)` records the OUTER call's span, so a different
callee can sit under it — see "Two maps of builtin call results" in
[the type checker](the-type-checker.md). A synthesized node (line `0`) keeps the
syntactic fallback rather than risk sharing a key with an unrelated prelude call.
A **scalar** result is taken precisely; anything else is stamped `Mixed`. That map
holds the *checker's* type, while the value the call produces is typed by
`resolve_registry_builtin_result_type`, which overrides the checker for a `Declared`
or `Shared` result contract and re-derives its own for a `Checked` one whose runtime
target rejects the checked type against the operands it was really given. A stamp
that disagrees is harmless only where the push CONVERTS, and
`coerce_array_literal_element_to_storage_type` converts exactly `Int`, `Bool`,
`Float` and `Str`; a heap stamp is stored as-is. `array_map()`'s hook answers
`array<int>` for a callback declared `: int` while its EIR result is a boxed `Mixed`
cell, so taking the checked type verbatim read that box's header as an array.
`Mixed` is the one element type that is right whatever the call's own contract
answers — a concrete value is boxed into it on the way in, a `Mixed` value is stored
as-is — and it is what a literal mixing a builtin call with a plain element already
merged to.

### Missing array elements at lazy merges

A typed array describes its populated elements; a read can still produce `null`.
AST pruning retains a merge whose selected arm/default is an array read until EIR,
rather than replacing the entire merge with its raw read. Materialized branch types therefore
include the missing-value alternative before choosing storage for `match`, ternary, short-ternary and coalescing results. Object/container
reads keep their concrete getter and nullable merge storage preserves their null
payload. A merge-bound raw scalar or callable read uses the boxed getter so absence
is distinguished before conversion, including a float miss that an ordinary
warned typed read represents as zero. Already-tagged integer getters keep their
existing null-aware path. Receiver/key evaluation and warnings still
occur once. Explicit casts and string offsets keep their usual lowering.

When a nullable object/callable merge returns through a concrete payload ABI,
`MixedUnbox` takes an independent payload reference before the owning merge cell
is released. This prevents a clean-looking return value from leaking its box.

Unpacking uses a separate storage projection for a direct container read. Its
implicit null alternative does not turn native indexed storage into a hash;
the unpack operation still rejects an actual null value at runtime. Literal,
positional-call and boxed-binder classification share that projection, including
error-suppressed reads, so argument binding cannot replace the unpack diagnostic
with an arity error. Ordinary
literal elements retain the nullable logical type because inserting a missed
read is valid and must store PHP null.

A nullable receiver's null path still evaluates the offset once and honors the
normal/silent warning flag. Undefined roots and native nullable containers can
carry a raw null word, so the null arm retires the original owning source and
creates a canonical boxed-null receiver for the dynamic getter ABI. That receiver
is parked in the in-flight cleanup chain while offset evaluation or warning
delivery can throw. The getter retires it normally; its proven-null payload has
no user destructor, so detaching that non-owning cleanup record afterwards is safe.

### Parsed Type Expressions

`TypeExpr` maps into `PhpType` during type checking before EIR lowering. EIR
does not store syntactic type expressions except where metadata needs to point
back to a source declaration.

| `TypeExpr` | EIR relevance |
|---|---|
| `Int`, `Float`, `Bool`, `Str`, `Void`, `Never`, `Iterable` | Lower through the resolved `PhpType`. |
| `Ptr(Option<Name>)` | Lowers to `PhpType::Pointer(_)`, then `IrType::I64`. |
| `Buffer(inner)` | Lowers to `PhpType::Buffer(_)`, then `Heap(Buffer(_))`. |
| `Named(name)` | Resolved to object, packed class, enum, interface-compatible object, or builtin type before EIR. |
| `Nullable(inner)` | Lowered as `Union([inner, Void])` or the checker-approved nullable runtime shape. |
| `Union(members)` | Lowered as `PhpType::Union(_)`, represented as `Heap(Union)`. |

### C Type Mapping

Extern declarations use `CType`. EIR preserves the C-facing type in
`ExternDecl` metadata so the IR backend can use the correct C ABI helpers: the
PHP type decides the storage, and the parallel `ExternAbiType` keeps the
declared C width so the backend can normalize registers at the call boundary.

| `CType` | EIR storage |
|---|---|
| `Int`, `Bool`, `Ptr`, `TypedPtr(_)`, `Callable` | `I64` |
| `IntWidth(_)` (`i8`..`u32`, `u64`) | `I64`; the width lives in `ExternAbiType` and only drives sign/zero extension of returns and caller-side extension of narrow arguments. |
| `Float` | `F64` |
| `F32` | `F64`; `ExternAbiType::Float32` rounds the argument to a single before the call and widens the return after it. |
| `Str` | `I64` native C string pointer; PHP strings are converted at the boundary. |
| `Void` | `Void` |

## Module Structure

```rust
pub struct Module {
    pub target: Target,
    pub functions: Vec<Function>,
    pub class_methods: Vec<Function>,
    pub closures: Vec<Function>,
    pub fiber_wrappers: Vec<Function>,
    pub callback_wrappers: Vec<Function>,
    pub extern_callback_trampolines: Vec<Function>,
    pub runtime_callable_invokers: Vec<Function>,
    pub data: DataPool,
    pub extern_decls: Vec<ExternDecl>,
    pub class_table: ClassTable,
    pub enum_table: EnumTable,
    pub interface_table: InterfaceTable,
    pub packed_layouts: PackedLayoutTable,
    pub required_runtime_features: RuntimeFeatures,
}
```

The separate function vectors mirror current deferred codegen surfaces in
`src/codegen/context.rs`: closures, fiber wrappers, callback wrappers, extern
callback trampolines, and runtime callable invokers. Phase 02 may store them in
one `functions` vector with flags, but the semantic distinction must remain
representable.

```rust
pub struct Function {
    pub id: FunctionId,
    pub name: String,
    pub params: Vec<FunctionParam>,
    pub return_type: IrType,
    pub return_php_type: PhpType,
    pub locals: Vec<LocalSlot>,
    pub blocks: Vec<BasicBlock>,
    pub values: Vec<Value>,
    pub instructions: Vec<Instruction>,
    pub entry: BlockId,
    pub source_signature: Option<FunctionSigRef>,
    pub flags: FunctionFlags,
}

pub struct BasicBlock {
    pub id: BlockId,
    pub name: String,
    pub params: Vec<ValueId>,
    pub instructions: Vec<InstId>,
    pub terminator: Terminator,
}

pub struct LocalSlot {
    pub name: Option<String>,
    pub ir_type: IrType,
    pub php_type: PhpType,
    pub kind: LocalKind,
}

pub enum LocalKind {
    PhpLocal,
    GlobalAlias,
    StaticLocal,
    StaticLocalCell,
    RefCell,
    HiddenTemp,
    BorrowedTemp,
    OwnedTemp,
    TryHandler,
    ClosureCapture,
    NamedArgTemp,
    IteratorState,
    GeneratorState,
    EvalContext,
    EvalScope,
    EvalGlobalScope,
}
```

`LocalSlot` exists even in SSA form because PHP locals, globals, statics,
references, try handlers, and hidden temporaries have addressable storage or
observable lifetime behavior. `BorrowedTemp` is transform-only storage that
never owns the value written into it and is therefore excluded from epilogue
cleanup; `OwnedTemp` carries cleanup-owning temporaries. The three eval slot
kinds hold the optional interpreter context, activation scope, and
program-global scope. Fully native literal eval paths do not declare those
slots.

## Value Ownership

Ownership mirrors the current `HeapOwnership` model but is attached to every
SSA value, not only context locals.

```rust
pub enum Ownership {
    NonHeap,
    Owned,
    Borrowed,
    MaybeOwned,
    Persistent,
    Moved,
}
```

| State | Meaning |
|---|---|
| `NonHeap` | Plain scalar or native handle with no release operation. |
| `Owned` | The value owns cleanup responsibility. |
| `Borrowed` | The value aliases storage owned elsewhere. |
| `MaybeOwned` | CFG merge or dynamic path where ownership must be resolved before cleanup. |
| `Persistent` | Static data, interned/static string, or runtime-persistent value that must not be released. |
| `Moved` | Value has transferred ownership and cannot be used again except by validator diagnostics. |

Ownership-producing operations:

| Operation | Ownership result |
|---|---|
| Scalar constants | `NonHeap` |
| Static string literal | `Persistent` unless persisted/copied into heap |
| Runtime allocation | `Owned` |
| Local/global/static load | Slot metadata determines `Owned`, `Borrowed`, or `MaybeOwned` |
| `Borrow(value)` | `Borrowed` |
| `Move(value)` | Transfers source to `Moved`, result keeps prior ownership |
| `Acquire(value)` | Produces or records an owned retain |
| `Return(owned)` | Transfers ownership to caller |

Ownership operations:

| Op | Operand | Result | Effects | Lowering |
|---|---|---|---|---|
| `Acquire` | refcounted/string/callable value | `Void` or retained value alias | `REFCOUNT_OP`, maybe `WRITES_HEAP` | `__rt_incref`, string persist/retain, callable descriptor retain if added |
| `Acquire` + `Bool` immediate | same | same | same | same; the immediate marks a *lifetime pin* and only opts the pair out of acquire/release cancellation |
| `Release` | owned value | `Void` | `REFCOUNT_OP`, maybe `WRITES_HEAP`, destruction may throw and debug may fatal | `__rt_decref_any`, `__rt_heap_free_safe`, callable descriptor release |
| `Move` | any value | same type | pure validator operation | no machine instruction |
| `Borrow` | value with live owner | same type | pure validator operation | no machine instruction |
| `EnsureOwned` | fresh transient `Str` argument (`.`, interpolation, scalar-to-string; never a builtin view) | `Str`, same payload, owned | `REFCOUNT_OP`, `WRITES_HEAP` | `__rt_str_claim`: retags a `CONCAT_TEMP_HEAP_KIND` block as an owned string in place, leaves scratch and literals untouched; emitted before a user call that may return the argument |
| `ReleaseUnlessAliases` | owned argument, call result | `Void` | `REFCOUNT_OP`, `WRITES_HEAP`, `READS_HEAP` | releases the argument unless its payload pointer equals the result's: boxed `Mixed` pairs, and owned `Str` arguments (claimed or acquired) of a user call |

Strings are not modeled as generic heap pointers because their ABI is `(ptr,
len)`, but string ownership still participates in validator checks.

### Store disciplines

A store instruction either *moves* its value operand into the slot or leaves the
slot holding something the operand does not own. Lowering has to know which,
because the two need opposite EIR around the store:

| Discipline | What the backend does | What lowering emits |
|---|---|---|
| **Moving store** | The slot keeps the operand's own pointer. | An owning temporary is moved in as-is; a borrowed value gets an `Acquire` first, or the slot dangles once the borrow's owner releases. |
| **Independent-value store** | The slot gets something of its own -- a fresh box, a retained pointer, or a payload word read out of the operand. | An owning temporary gets a `Release` after the store, or its reference is never consumed and leaks; a borrowed value is left alone, or the extra retain leaks on top of the slot's. |

Which one applies is a property of the *pair* of representations, not of the
slot alone. A store is an independent-value store when it crosses the
boxed/unboxed boundary in either direction:

- **Boxing** (concrete value into a Mixed/Union slot): `__rt_mixed_from_value`
  retains the child into a new cell.
- **Narrowing** (Mixed value into a `Str`, `Int`, `Bool`, `Float`, `Object`, or
  tagged-scalar slot): the cast reads a payload out of the box
  (`__rt_mixed_cast_int` and friends), `__rt_str_persist` copies the string, and
  the object arm increfs the unboxed pointer on its own. Nothing that lands in
  the slot holds the box.

Container element writes follow the same question, answered per helper rather
than per slot type:

| Helper | Discipline |
|---|---|
| `__rt_array_set_mixed`, `__rt_array_push_refcounted` | Independent: the value is incref'd into the element unconditionally. |
| `__rt_array_set_*` from a concrete value into a Mixed-element array | Moving: codegen boxes first, and the boxing path releases the box it made. |
| `__rt_hash_set` | Moving when the value can hand over its own reference (`value_can_own_mixed_box_source`), independent otherwise. |

Getting the pair wrong is silent: the program's output is unchanged, and only
`--gc-stats` or `--heap-debug` shows the drift. Issue #1041 was one of each --
a typed static property narrowed a `+=` result out of its box without releasing
it, and a property array element retained one without releasing it -- both one
40-byte Mixed cell per execution.

Borrowed property and indexed-read results may be stabilized with a provisional
`Acquire` before an owning receiver is released. Its consumer must either
transfer that owner or emit a matching `Release`; scalar casts and calls with a
proven-independent result cannot alias the input and therefore release it after
consumption. The retain must not be removed merely because final slot typing
prunes the receiver release: a later call argument can still mutate the receiver
local before the read is consumed. ABI materialization follows the same balance
rule. Mixed-to-string parameters are converted into owned EIR values before the
backend, allowing the call's alias summary to transfer or release them normally;
the conversion must not stay hidden inside register materialization because a
string result can be an interior slice of its argument. ABI-created boxed-Mixed
arguments use explicit post-call cleanup slots, including for constructors, and
an exact pointer check transfers the box when a passthrough result reuses it.

Method receivers are stabilized before arguments are evaluated. A borrowed
reference-cell payload or boxed local needs a marked lifetime `Acquire` and a
published operand-owner slot: an argument can replace that payload before the
method instruction consumes the earlier load. The source borrow is preserved;
only the acquired lease is retired after the call or during exceptional cleanup.
Persistent values and proven concrete `$this` borrows keep their existing
lifetime. Receiver roots backed by unchanged concrete parameters or proven owned
locals are removed before inlining only under the storage proofs described below.

Before lowering releases an owning call-argument temporary, the checker provides
a conservative return-to-parameter alias summary for each source function and
method. A proven-fresh result permits cleanup of unrelated arguments; a direct
passthrough protects only the returned parameter. Unknown calls, indirect
storage reads, and every possible descendant override merge to the conservative
result, so a type-compatible true alias remains live. Registry builtins use the
`BuiltinResultOwnership` value from their shared semantic descriptor; extern calls
retain a conservative fallback. The descriptor can distinguish fresh, borrowed,
independent, explicit argument-alias, and may-alias storage, including scratch-backed
results that are not fresh heap blocks. That contract feeds direct-call cleanup,
optimizer reasoning, and summaries for source wrappers.

#### Property publication and throwing cleanup

For a receiver whose property storage is known only at runtime, lowering keeps an
owning source temporary explicit through `PropSet` or `DynamicPropSet`. Each backend
arm borrows or retains the representation it stores. EIR releases the source after
publication, so a Stringable source's destructor observes the new property value.
Scalar narrowing paths that adopt a box retire that box in the shared property
materializer; receiver dispatch must not repeat that retirement.

An owning nested receiver, such as the read of `$h->next` in
`$h->next->s = make_label()`, has a separate in-flight cleanup pin. These pins do
not acquire references: they park the existing owner for exceptional cleanup.
The source pin is detached after a successful store and before releasing the
source. The receiver pin remains registered throughout that release, because a
source destructor can throw after the field has already been published. Only
after source cleanup returns is the receiver pin detached and the receiver's
normal release emitted. Detaching both pins immediately after the store would
leak the nested receiver whenever the source destructor throws; retaining the
source pin during its release would instead expose the same source to cleanup
twice.

A write routed to an accessor (`__set` through `DynamicPropSet`, or a set hook
through its `__propset_<p>` method call) pins the owning source the same way
for the call, because the accessor can throw: an explicit `throw`, or the
typed-property guard on the hook's own raw backing write. The pin is detached
after the call returns and before the source's normal release. The receiver
lease stays with `PropertyWriteReceiver`, so the accessor call publishes no
second record for it.

Borrowed receivers and sources keep their existing owners. A source whose
reference moves into a known slot follows that slot's transfer discipline rather
than receiving an additional post-store release. These rules live in
`src/ir_lower/stmt/instance_property_writes.rs` and the shared property-store
materializer, using target-aware runtime cleanup on every supported target.

### A reference cell must be as wide as what the callee may write

`InvokerRefArg` aliases a caller local so a callee can write back through it. The
cell is the local's own frame storage, which keeps the write cheap and keeps every
alias of the local in agreement — but it also means the callee writes at the
slot's declared type. Whether that is sound depends on which by-reference form
the argument is bound to, and the two forms differ:

- A NAMED by-reference parameter (`function f(&$v)`) declares what it writes, and
  the checker holds the caller's local to a compatible type. Both sides agree on
  the representation, so the local keeps concrete storage and the marker points
  straight at it.
- A by-reference VARIADIC tail (`function f(&...$items)`) declares nothing. The
  callee writes through `$items[n]`, an untyped element of an `array<mixed>`, so
  PHP lets it store a value of any type into a local currently holding something
  else. `$p = 1; f($p);` against `$items[0] = "s"` is ordinary PHP.

Pointing the marker at concrete storage in the second case is silent corruption
rather than a diagnostic: the string is written into a slot sized and typed for an
`I64`, and the next read hands back the string's pointer as an integer. So the
variadic form promotes the local to a boxed `Mixed` reference cell BEFORE taking
its address (`promote_local_mixed_ref_cell`, the same helper `PDO::bindColumn()`
and `bindParam()` use), and the callee's write lands in storage wide enough for
whatever it chose.

The widening is confined to that form deliberately. Applying it to a named
by-reference parameter hands the callee a box pointer where it expects the value
itself, which is the same corruption with the sides reversed. `src/ir_lower/expr/descriptor_args.rs`
keeps the two entry points separate for that reason, and only the by-reference
variadic tail in `src/ir_lower/expr/variadic_args.rs` reaches the widening one.

The cell also OWNS what it holds, the same way a plain slot does, so a write
through it has to release the occupant it replaces. The callee's `$items[n] = ...`
does not reach `__rt_array_set_mixed`, which does exactly that for an ordinary
slot: the element is an invoker ref-cell marker, so the array setter recognises
the marker tag and transfers the fresh boxed Mixed handle straight into the
caller's cell (`emit_mixed_array_set_ref_marker_writeback_*` in
`src/codegen/lower_inst/arrays.rs`). That hand-written transfer was a bare store,
which orphaned the previous box and the payload it pinned on every call — one
block per call in the reported shape, two once the replaced value was itself a
heap string. It now reads the old handle, stores the new one, and releases the
old, in that order: releasing first would free the box a self-assignment is about
to store back.

The concrete-source arm of the same write-back still does not release its
occupant. It is selected by any non-`Mixed` source tag, and for a `Str`-tagged
cell the occupant can be a `.rodata` pointer that the ownership analysis knows not
to free and this slot-typed cleanup does not model, so releasing there would trade
a leak for a free of read-only memory. That reason does not cover the array- and
object-tagged cells the same arm also serves, which do own heap storage and do
still leak it; releasing those needs the tag-aware `__rt_heap_free_safe` treatment
rather than a blanket decref, and is left for its own change.

A third gap bounds both: this write-back emitter is reached only when the assigned
value was freshly boxed at the store, which is every CONCRETE source type. A
`Mixed` or union-typed right-hand side (`$items[0] = $m;`, or `$items[0] =
$items[1];`) skips it and calls `__rt_array_set_mixed` directly, and that helper
has no marker-tag check: it decrefs the slot's occupant — the marker itself — and
stores an ordinary box, severing the alias so the caller never sees the write. It
is memory-safe, because `__rt_mixed_free_deep` routes the marker's tag to a
box-only free and never follows the payload into the caller's frame, but it is a
silent semantic divergence from PHP.

Non-string by-value lifetime-tracked compiled PHP returns also carry an internal
ownership marker in `x15` on AArch64 or `r11` on x86_64. A `Call` result with
`MaybeOwned` metadata spills the marker immediately, and a forwarding epilogue
restores it after cleanup. Descriptor invokers consume the marker by retaining a
borrowed result or transferring an owned result into the boxed return cell. This
is a private compiler protocol; the public C ABI still returns one owned raw
cell and exposes no ownership marker. Typed string returns consume this marker.
When `php_return_status` is set, `restore_concat_offset_after_nested_call` calls
`emit_branch_if_owned` for `PhpType::Str`, which tests `x15` on AArch64 and
`r11` on x86_64.

## Effects

Each instruction and terminator carries an `Effects` summary. The builder
assigns a conservative opcode or semantic-descriptor default; after the complete
module is lowered, an effect-refinement fixed point may replace the summary on
explicitly refinable direct calls, static calls, instance calls, and property
reads. Named static receivers include inherited implementations; `self::` and
`parent::` resolve in the enclosing lexical class. A `static::` call unions all
concrete implementations in that class's checked descendant hierarchy, including
callable static bodies declared on abstract classes. Abstract declarations retain
failure effects and any throwing parameter guards or warning-capable argument
coercions that run before dispatch, so a discarded call cannot erase them. An opaque
eval bridge gives late-static calls the full eval-call effects, including
exceptions, output and global mutation, because it can introduce further
overrides. Without that barrier, when the lexical class has no static vtable
slot, such as for a private method, `static::` uses its implementation directly
and does not union unrelated descendant methods. Unresolved closure, descriptor, pipe,
function-variant and eval call opcodes retain their defaults, and the validator
rejects narrower effects for them. Lowering-specific builtin and runtime
contracts remain refinable. Final effects are immutable after validation and
remain PHP-observable.

Call summaries include throwing guards for `false` and `null` parameter
declarations even when the callee body is pure. Argument-coercion effects use the
call's operand layout: lexical `self::` and `parent::` calls to instance methods
omit the implicit receiver from parameter matching, while ordinary instance
calls include that receiver on both sides.
Warning-capable argument coercions also retain `may_throw`, because a PHP warning
handler can throw an exception before the callee runs.

Caller-visible summaries omit `ConcatReset`, `PushCallOperandOwner` and
`PopCallOperandOwner`: they restore scratch offsets or publish temporary owner
slots within the current frame rather than changing PHP state. The instructions
retain their global-state effects so intra-function passes preserve their
ordering. Actual ownership acquisition and retirement still contribute their
effects, including possible destructors. Genuine PHP-global writes,
output, allocation, and exception effects continue to flow into call summaries.

```rust
pub struct Effects {
    pub reads_local: bool,
    pub writes_local: bool,
    pub reads_heap: bool,
    pub writes_heap: bool,
    pub reads_global: bool,
    pub writes_global: bool,
    pub reads_fs: bool,
    pub writes_fs: bool,
    pub reads_process: bool,
    pub writes_process: bool,
    pub output: bool,
    pub alloc_heap: bool,
    pub alloc_concat: bool,
    pub refcount_op: bool,
    pub may_throw: bool,
    pub may_fatal: bool,
    pub may_warn: bool,
    pub may_deopt: bool,
}
```

| Effect | Required when |
|---|---|
| `reads_local` / `writes_local` | Local, hidden temp, ref cell, static local, or global alias slot access. |
| `reads_heap` / `writes_heap` | Array/hash/object/mixed/callable/buffer/generator/fiber state is observed or mutated. |
| `reads_global` / `writes_global` | PHP globals, static properties, constants, runtime global symbols, or JSON error state are observed or mutated. |
| `reads_fs` / `writes_fs` | Filesystem, streams, stat cache, directory, or path APIs are used. |
| `reads_process` / `writes_process` | Environment, time, process execution, argv, sleep, or platform state are used. |
| `output` | `echo`, `print`, `printf`, `var_dump`, `print_r`, passthru/system output, or stdout/stderr writes occur. |
| `alloc_heap` | Runtime heap allocation may occur. |
| `alloc_concat` | Concat scratch buffer may be used. |
| `refcount_op` | Refcount or callable descriptor lifetime may change. |
| `may_throw` | A catchable exception may be raised. |
| `may_fatal` | A PHP fatal/value error/unhandled match/bounds/null pointer path may terminate. |
| `may_warn` | A PHP warning or diagnostic may be emitted. |
| `may_deopt` | Dynamic behavior depends on runtime type, dynamic dispatch, dynamic callback, dynamic class, or object magic behavior. |

Effect sources:

- Scalar arithmetic and comparison: hardcoded by opcode.
- Registry builtins: from `BuiltinSemantics::effects`, either a fixed bitset or a
  shared resolver over normalized argument types.
- User functions/methods/closures: from a whole-module monotone fixed point over
  lowered bodies. Direct calls inherit the target summary; virtual instance calls
  union every concrete implementation reachable from the checked receiver type,
  while a fixed `object_new` receiver remains exact. A runtime eval bridge keeps
  non-exact class dispatch conservative because it can register new subclasses.
- Array/hash reads: typed opcodes distinguish ordinary/silent reads from
  warning-producing misses; they do not claim a catchable exception merely
  because a PHP warning is observable.
- Property reads: checked class layouts distinguish declared untyped slots,
  typed-slot initialization errors, missing-property warnings, synthetic
  property hooks, and `__get`. Runtime-computed names retain warning/deopt and
  any reachable typed-slot or magic-method effects.
- Callable aliases and first-class callables: from `src/optimize/effects/calls.rs`
  and descriptor metadata.
- Extern calls: conservative unless the extern declaration later gains explicit
  purity metadata.
- Typed runtime calls: from `RuntimeFnId` / `RuntimeCallTarget` metadata; concrete
  helper symbols are selected only after EIR validation.

Pure means no flags set. A pure operation may be CSE'd or removed if its result
is unused. Any operation with `may_throw`, `may_fatal`, `may_warn`, `output`,
`writes_*`, `alloc_*`, or `refcount_op` is observable unless a later pass proves
otherwise.

`may_throw` is reserved for catchable PHP exceptions. A warning, fatal path, or
dynamic deoptimization remains observable through its own flag but does not by
itself make a surrounding `catch` reachable. Unknown calls and reads keep the
conservative union; refinement only removes flags proved impossible from
checked module metadata.

## Instruction Set

Each instruction has:

- opcode
- operands
- result type (`None` for void)
- PHP type metadata
- ownership result
- effects
- source span

### Constants and Data

| Op | Operands | Result | Effects | Lowering |
|---|---|---|---|---|
| `ConstI64(value)` | none | `I64` | pure | target immediate or data load |
| `ConstF64(data_id)` | none | `F64` | pure | data-section load |
| `ConstStr(data_id)` | none | `Str` | pure | label plus length |
| `ConstNull` | none | `I64` or `Void` context dependent | pure | zero/null sentinel |
| `ConstBool(value)` | none | `I64` | pure | 0/1 |
| `ConstClassName(class_id)` | none | `Str` | pure | static class-string |
| `ConstEnumCase(enum_id, case_id)` | none | object or scalar | may allocate if object case | enum metadata/runtime path |
| `DataAddr(data_id)` | none | `I64` | pure | address materialization |

### Locals, Globals, and Static Storage

| Op | Operands | Result | Effects |
|---|---|---|---|
| `LoadLocal(slot)` | none | slot type | `reads_local` |
| `StoreLocal(slot, value)` | value | `Void` | `writes_local`, maybe `refcount_op` |
| `UnsetLocal(slot)` | none | `Void` | `writes_local` |
| `ZeroLocalSlot(slot)` | none | `Void` | `writes_local` |
| `PromoteLocalRefCell(slot, owner)` | none | `Void` | `reads_local`, `writes_local`, `writes_heap`, `alloc_heap`, `refcount_op` |
| `LoadRefCell(slot)` | none | value or address | `reads_local`, maybe `reads_heap` |
| `StoreRefCell(slot, value)` | value | `Void` | `writes_local`, maybe `writes_heap`, `refcount_op` |
| `LoadGlobal(name)` | none | declared type | `reads_global` |
| `LoadGlobalRefCell(name)` | none | `Pointer` to the boxed global symbol | `reads_global` |
| `StoreGlobal(name, value)` | value | `Void` | `writes_global`, maybe `refcount_op` |
| `DetachGlobalReference(name)` | none | `Void` | all; drops the global's share of a reference set before `unset` stores null |
| `LoadStaticLocal(slot)` | none | slot type | `reads_global` |
| `StoreStaticLocal(slot, value)` | value | `Void` | `writes_global`, maybe `refcount_op` |
| `InitStaticLocal(slot, value)` | value | `Void` | `reads_global`, `writes_global`, maybe allocation/refcount effects; for a `StaticLocalCell` slot, moves the value into a new managed cell |
| `LoadStaticLocalRefCell(slot)` | none | `Pointer` to the cell a `StaticLocalCell` symbol owns, borrowed | `reads_global` |
| `LoadStaticProperty(class, property)` | none | property type | `reads_global`, maybe `may_deopt` for late static |
| `StoreStaticProperty(class, property, value, mode?, owner?)` | original value, optional assignment-site Bool and borrowed unwind owner | `Void` | `writes_global`, maybe `refcount_op`, `may_deopt` |

A `PromoteLocalRefCell` for a typed property carries the
`Immediate::PropertyRefCell { slot, owner, suffix_and_type }` shape instead of a
plain `LocalSlotPair`. The packed word holds the static diagnostic-suffix data id
and the property accepting-type code; `StoreRefCell` reads both from the promoted
temporary so the runtime guard can reject an incompatible callee write before
coercion. The packing keeps the immediate at three words so `Instruction` stays
inside its stack budget. Ordinary local and variadic promotions keep the plain
slot pair and carry no property metadata.

`UnsetLocal` and `ZeroLocalSlot` both clear a slot at its own storage type and
differ only in the bit pattern, which is what each caller needs. `UnsetLocal`
writes the tagged-null SENTINEL, for a slot whose NAME still resolves to it: a
later `Mixed` read of that slot has to see PHP null. `ZeroLocalSlot` writes
literal zeros, for a slot whose name is being ABANDONED by a local-binding kill
or retype: nothing reads it again and the only remaining consumer is the frame
epilogue's cleanup, which recognises zero (`__rt_heap_free_safe` walks past a
null pointer) and would misread the sentinel as a live pointer. Zero is also
what both prologues already write into cleanup-tracked slots, so an abandoned
slot ends in the state one whose store never ran is already in.

### Integer, Float, and Bitwise Operations

| Op | Operands | Result | Effects |
|---|---|---|---|
| `IAdd`, `ISub`, `IMul` | `I64`, `I64` | `I64` | pure |
| `IDiv` | `I64`, `I64` | `F64` or `I64` depending on PHP operator context | `may_fatal` on invalid divisor |
| `ISDiv` | `I64`, `I64` | `I64` | `may_fatal` |
| `ISMod` | `I64`, `I64` | `I64` | `may_fatal` |
| `IPow` | `I64`, `I64` | `I64` or `F64` per PHP result | pure or libcall |
| `INeg`, `IBitNot` | `I64` | `I64` | pure |
| `IBitAnd`, `IBitOr`, `IBitXor`, `IShl`, `IShrA` | `I64`, `I64` | `I64` | pure |
| `FAdd`, `FSub`, `FMul`, `FDiv`, `FPow`, `FNeg` | `F64` operands | `F64` | pure or libcall |
| `MixedNumericBinop(add\|sub\|mul)` | mixed/union operands | mixed/scalar | `reads_heap`, maybe `alloc_heap`, `may_warn`, `may_fatal`, `may_deopt` |
| `MixedMinMax(rule)` | two operands for a pair rule, three or more for a fold rule; each a raw `int`/`float` or a boxed Mixed cell | owned Mixed copy of the winner | `reads_heap`, `alloc_heap`, `refcount_op`, `may_deopt` |

`MixedMinMax` is a whole variadic `min()` / `max()` call whose arguments are neither all
statically `int` nor all statically `float`. Its `I64` immediate is a `MinMaxRule`:
`MaxPair` and `MinPair` are the two-argument forms (`left >= right` and `left < right`
select the left operand), `MaxFold` and `MinFold` take every argument of a longer call and
replace the running result only on a strict win. One instruction carries the whole call
because php-src's comparison mode is state that one argument leaves for the next: a call
compares numbers directly while every argument so far is an `int` or a `float`, and
switches for good to the generic `zend_compare` at the first other argument, or when a
float meets an integer a double cannot represent. The modes differ only on an unordered
(`NAN`) comparison. Numerically a two-argument call returns its right operand and a longer
call keeps its running result; generically `zend_compare` reports the pair as "greater",
so a two-argument `max()` keeps its left operand and a longer `max()` takes the later
argument, while `min()` behaves the same in both modes.

A call whose operand may hold a GMP object (statically, or runtime-typed in a program that
declares GMP) never becomes a selection: it keeps the prelude reducer, which follows the
same modes, because the GMP comparator is PHP code that may throw. Operands are only read.
The result is a detached copy that keeps the winner's runtime tag, so call lowering treats
it as fresh and releases every owned argument. It must be a copy: a result that shared the
winning operand's cell would change when that operand's variable is written through a
reference, which mutates the cell in place. With only proven numeric operands the selection
is a numeric observation and a frame-cell producer, and a runtime-typed selection that is
only read keeps a guarded frame cell (see
[Frame-local checked numeric cells](the-codegen.md#frame-local-checked-numeric-cells)).

`BinOp::Div` follows PHP division behavior and may produce float. `BinOp::Pow`
preserves PHP exponentiation result rules.

### Comparison and Truthiness

| Op | Operands | Result | Effects |
|---|---|---|---|
| `ICmp(predicate)` | `I64`, `I64` | `I64` bool | pure |
| `FCmp(predicate)` | `F64`, `F64` | `I64` bool | pure |
| `StrEq`, `StrCmp`, `StrLooseEq` | `Str`, `Str` | `I64` or compare int | `reads_heap` only if non-static bytes require helper reads |
| `StrictEq`, `StrictNotEq` | typed values | `I64` bool | pure for scalars, `reads_heap` for mixed/refcounted; a `Mixed` operand against `null` tests the unwrapped runtime tag without boxing the null |
| `LooseEq`, `LooseNotEq`, `Spaceship` | typed values | `I64` or compare int | may coerce, `reads_heap`, `may_warn`, `may_deopt` |
| `IsNull`, `IsTruthy`, `IsEmpty` | typed value | `I64` bool | pure for scalars, `reads_heap` for mixed/containers |
| `InstanceOf` | value, target metadata | `I64` bool | `reads_heap`, `reads_global`, maybe `may_deopt` |

### Conversions and Boxing

| Op | From | To | Effects |
|---|---|---|---|
| `IToF` | `I64` | `F64` | pure |
| `FToI` | `F64` | `I64` | pure PHP truncation |
| `IToStr`, `FToStr`, `BoolToStr` | scalar | `Str` | `alloc_concat` or static string |
| `StrToI`, `StrToF`, `StrToNumber` | `Str` | scalar or mixed numeric | reads bytes, maybe `may_warn` |
| `ResourceToStr` | `I64` resource | `Str` | may allocate, may warn |
| `Cast(to_php_type)` | typed value | matching IR type | PHP cast effects |
| `MixedBox` | non-mixed value | `Heap(Mixed)` | `alloc_heap`, maybe `refcount_op` |
| `MixedClone` | `Heap(Mixed)` | owned `Heap(Mixed)` value read | `reads_heap`, `alloc_heap`, `refcount_op` |
| `MixedUnbox(expected)` | `Heap(Mixed)` | expected storage | `reads_heap`, `may_fatal` |
| `MixedTagOf` | `Heap(Mixed)` | `I64` | `reads_heap` |
| `ArrayToMixed`, `HashToMixed` | array/hash | `Heap(Mixed)` | `alloc_heap`, `refcount_op` |
| `ArrayToPointerWords` | owned array bound to a pointer-array slot | `Heap(Array)` with raw `?ptr<T>` words | `reads_heap`, `writes_heap`, `alloc_heap`, `refcount_op` |
| `MixedCastBool`, `MixedCastInt`, `MixedCastFloat`, `MixedCastString` | `Heap(Mixed)` | scalar/string | `reads_heap`, maybe `alloc_concat`, `may_warn` |
| `StrNulGuard` | `Str` filesystem/process argument; immediate: the `ValueError` message | the same `Str` (borrowed); throws `ValueError` when a NUL byte is found | `reads_heap`, `alloc_heap`, `may_throw` |
| `StrNulToEmpty` | `Str` argument of a read-only filesystem query | the same `Str` (borrowed), or the empty string when a NUL byte is found | `reads_heap` |
| `ScalarParamGuard` | `Heap(Mixed)` bound to a declared `int`/`float`/`string`/`bool` | converted `I64`/`F64` for `int`/`float`, none otherwise | `reads_heap`, `alloc_heap`, `may_throw` |
| `ScalarParamBind` | `Heap(Mixed)` bound to a declared nullable scalar or scalar union (`?string`, `int\|float`) | owned `Heap(Mixed)` box (the member PHP binds; an exact member retained) | `reads_heap`, `writes_heap`, `alloc_heap`, `alloc_concat`, `refcount_op`, `may_warn`, `may_throw` |

A boxed operand written as a container element is first projected to the type
the checker proved for it. A hash `foreach` binding, a guard-narrowed `mixed`
local and a branch merge are boxed cells in EIR while the checker types them as
one scalar or a concrete array, and the checker's container type follows that
type, not the box. Lowering reads `CheckResult::element_value_views`
(`src/ir_lower/expr/element_values.rs`) at the three places an element is
formed, a local append, a local keyed write and an array literal: a scalar is
extracted with `Cast`, and a local's own array or hash with `MixedUnbox`, so no
`ArrayToMixed` / `HashToMixed` is emitted for a container that is empty or
already stores that type. A boxed local read at such a site produces the
projected value itself, which is what keeps a literal's predicted storage and its
lowered items in agreement. An operand without a published view, and one whose
type the container does not store, still widen the container as described below.

An `if`, ternary or `match` merge reconciles a local array whose arms disagree on
the element storage by boxing every arm's elements (`ArrayToMixed`, or
`ArrayToHash` / `HashToMixed` when an arm holds a hash). An arm that still holds
the empty `array<never>` it entered with has nothing to box: it adopts the
layout the other arms agree on, which is the type the checker joins the two to.
`$out = []; if ($c) { $out[] = $v; }` therefore leaves `$out` an `array<int>` on
both paths, and an empty arm joined with a typed hash becomes that hash on its
own edge.

A local indexed-array append or offset write emits `ArrayToMixed` only when the
stored value cannot share the element storage. An object whose class is the
element class, a subclass of it, or an implementation of the element interface
is a nominal upcast: every object element is one counted object pointer, so an
`array<Actor>` builder keeps its object slots when `new Player()` is written.
The checker's loop-storage fixed point joins element writes with the same
nominal rule, so a loop does not widen the builder before its header either.
Wider, sibling and unrelated classes still widen to boxed `mixed` slots.

Integer arithmetic appended to a declared `array<int>` local is the other write
that keeps the element storage. The checker types `int + int`, `int * int` and
an accumulator as `mixed` (overflow promotes them to float), proves from the
value's shape alone that it is an `int`, such an overflowed float, or `null` read
before a local's first store (`src/types/checker/integer_locals.rs`), and
records an `int|float` append contract in
`CheckResult::array_append_element_types`. `coerce_declared_array_append`
(`src/ir_lower/stmt/array_write_storage.rs`) narrows the value before
`ArrayPush` with `TypedLocalCheckedToInt`, the narrowing a declared `int`
local also uses, here always strict: an int forwards, and every overflowed float
or `null` throws `TypeError: Array write violates typed local array<int>`, the
message eval raises for the same write. A tagged `?int` or a `null` is boxed
first, so the narrowing reads its runtime tag. Unlike a declared `int` property
or a coercive `int` local, which accept the float `PHP_INT_MIN - 1` rounds to,
the generic contract accepts no float. An owned boxed source is released after
the narrowing. The loop-storage fixed point, which runs before a loop body is
checked, receives the same appends through `ElementStorageFacts::integer_appends`,
judged with the same test (`Checker::appended_value_is_integer_arithmetic`). The
test reads no flow fact, so the loop contract keeps `array<int>` exactly when the
body converts, wherever the locals the value reads are assigned.

An indexed array literal joins the classes of its items instead. Items of
related classes allocate object slots typed as their nearest common class: one
item's class when the others extend or implement it, otherwise the nearest
class they all extend, so `[new First(), new Second()]` is `array<Base>` when
both extend `Base`. This is the element the checker infers for the literal
(`Checker::common_object_type`), which `merge_ir_literal_element_type`
(`ir_lower::expr::object_element_join`) and the loop-storage literal inference
both mirror. The three must agree: a literal built with boxed `mixed` slots and
bound to a declared `array<Base>` local would be read as object pointers.
Classes with no common class, including two that only share an interface, keep
boxed `mixed` slots in every layer.

### Strings

| Op | Operands | Result | Effects |
|---|---|---|---|
| `StrConcat` | `Str`, `Str` | `Str` | `alloc_concat` |
| `StrAppend` | `Str`, borrowed `Str`; destination local slot | owned `Str` | `reads_local`, `writes_local`, `reads_heap`, `writes_heap`, `alloc_heap`, `refcount_op`, `may_fatal` |
| `StrLen` | `Str` | `I64` | pure |
| `StrPersist` | `Str` | `Str` | `alloc_heap`, `refcount_op` when copy needed |
| `StrCharAt` | `Str`, `I64` | `Str` | `may_fatal`, `alloc_concat` |
| `StrInterpolate` | string parts and values | `Str` | combined value effects, `alloc_concat` |
| `ConcatReset` | none | `Void` | `writes_global` |
| `WriteStrStdout` | `Str` | `Void` | `output` |

Concat-buffer operations are statement-boundary-sensitive. Lowering must emit
statement boundaries so EIR passes do not reorder `alloc_concat` operations
across a reset point.

### Consuming local string append

`StrAppend` carries the destination `LocalSlot` as its immediate. Its left operand
is the adjacent load of that local's existing string owner. On success the helper
consumes that owner and returns exactly one replacement owner; the next instruction
must store the result into the same slot, without another acquire or old-value
release. The validator checks this adjacency, owned result, plain string storage,
and exclusive SSA uses, including terminator uses. Allocation failure keeps the
old local owner valid until the native boundary unwinds.

Lowering admits `$s .= $rhs` and `$s = $s . $rhs` only for initialized plain local
strings. Parameters, captures, references, globals, extern storage, eval-visible
state and mixed/retyped storage retain ordinary assignment. RHS must be a string
literal or an initialized plain string local, which may be a borrowed parameter.
RHS evaluation finishes before the transaction and cannot call or mutate a PHP
value. Other RHS expressions retain ordinary evaluation and exception handling.
Generic `StrConcat` continues to preserve both source values and use concat scratch.

The owner proof also checks the final frame storage after the body is lowered.
If a later writable capture or other operation widens an admitted destination,
lowering restores the body-entry checkpoint and lowers that body again with
consuming append disabled. Ordinary concat and assignment then emit their existing
acquires and releases for the widened slot. The validator remains strict; no
consuming transaction can target boxed `Mixed` storage. Nested closures and interned
data from the discarded lowering are restored with the same checkpoint.

The append helper uses the allocator's payload size as capacity and the returned
string pair as logical length. A unique owned buffer reuses spare capacity when
RHS does not overlap it. Otherwise the helper copies into independent storage,
using doubled capacity for unique growth. A required copy instead uses the old
logical length as its growth basis, so retained snapshots cannot repeatedly double
unused capacity. Both paths reserve at least the required length and 16 bytes.
Near the size limit it uses the checked required size. Length and header-size
checks precede payload access. Shared, borrowed, literal and overlapping inputs
remain unchanged; the consumed old reference is retired only after copying.
Fresh mbstring/INI origin metadata is installed before any changed byte is stored;
an empty append preserves the existing origin. These operations do not allocate
concat scratch. Spare capacity trades additional reserved memory for linear copy
volume across repeated appends.

### Arrays and Hashes

| Op | Operands | Result | Effects |
|---|---|---|---|
| `ArrayNew(element_type, capacity)` | none | `Heap(Array)` | `alloc_heap` |
| `HashNew(key_type, value_type, capacity)` | none | `Heap(Hash)` | `alloc_heap` |
| `ArrayLen`, `HashLen` | container | `I64` | `reads_heap` |
| `ArrayGet` | array, index | element type | `reads_heap`, `may_warn`, maybe `may_fatal` |
| `HashGet` | hash, key | value type | `reads_heap`, `may_warn`, maybe `may_fatal` |
| `ArrayGetForWrite` | array, index (`I64`) | retained boxed `Mixed` cell or typed **borrowed** element | `reads_heap`, `writes_heap`, `writes_local`, `alloc_heap`, `refcount_op`, `may_warn`, maybe `may_fatal` |
| `HashGetForWrite` | hash, key | retained boxed `Mixed` cell or typed **borrowed** value | `reads_heap`, `writes_heap`, `writes_local`, `alloc_heap`, `refcount_op`, `may_warn`, maybe `may_fatal` |
| `ArraySet` | array, index, value | `Void` | `writes_heap`, maybe `alloc_heap`, `refcount_op` |
| `HashSet` | hash, key, value | `Void` | `writes_heap`, maybe `alloc_heap`, `refcount_op` |
| `ArrayPush`, `HashAppend` | container, value | `Void` | `writes_heap`, maybe `alloc_heap`, `refcount_op` |
| `ArrayEnsureUnique`, `HashEnsureUnique` | container | same container | `reads_heap`, maybe `alloc_heap`, `refcount_op` |
| `ArrayCloneShallow`, `HashCloneShallow` | container | same kind | `alloc_heap`, `refcount_op` |
| `ArrayUnion`, `HashUnion`, `ArrayHashUnion`, `HashArrayUnion` | containers | container | `reads_heap`, `alloc_heap`, `refcount_op` |
| `ArrayToHash` | array | hash | `reads_heap`, `alloc_heap` |
| `ArrayKeyExists`, `OffsetExists` | container, key | `I64` bool | `reads_heap` |
| `OffsetUnset` | container, key | `Void` | `writes_heap`, `refcount_op` |
| `ListUnpack` | array value, slot list | `Void` | `reads_heap`, `writes_local` |

Ordinary `ArrayGet`/`HashGet` reads of boxed `Mixed` values materialize an independent zval cell,
preserving PHP value semantics. Resource payloads are the intentional exception: the read retains
the existing resource cell so aliases share the cursor and close/destructor lifetime, as PHP
resources do. Nested assignments use the explicit `*GetForWrite` operations with a `Mixed` result
for their parent read instead: the root container is COW-normalized and stored back first, then the
selected stored cell is returned with a retained reference. Typed entries are promoted to boxed
storage in place. The following `RuntimeCall` writer can therefore publish copy-on-write
replacements back into the owning slot without making ordinary reads alias.
The dynamic `MixedArrayGetForWrite` equivalent additionally COW-normalizes a runtime indexed array
or associative hash, republishes a possibly split container in its cloned owning Mixed cell, and
detaches the selected zval; the ordinary dynamic read clones that cell without mutating storage.

All mutating operations must preserve copy-on-write. The builder emits
`ArrayEnsureUnique`/`HashEnsureUnique` before mutation unless prior ownership
proofs make it unnecessary.

#### Associative literal spreads

An associative literal that interleaves explicit keys, spreads, and bare values is kept as an
ordered `ArrayLiteralMixed` entry list until EIR lowering. Lowering allocates the destination
hash once and visits entries in source order: keyed entries use `HashSet`, spread entries use
`HashSpread`, and a bare value uses the runtime hash-append path. A bare value after a spread must
get its integer key at run time because the spread's length is not known while parsing; assigning
the parser's static cursor could overwrite a key contributed by the spread.

Spreading a hash copies its values in insertion order, preserving string keys and renumbering
integer keys according to PHP unpacking. Spreading an indexed array first emits `ArrayToHash`,
which consumes the array reference it receives and first copies each source slot with its
original runtime value tag. Refcounted payloads are retained and strings are persisted.
This spread path requests a Mixed-valued result, so `ArrayToHash` then calls
`__rt_hash_to_mixed`, which boxes each unboxed entry, including scalar values, in a separate
Mixed cell.
`HashSpread` then copies that promoted hash into the destination. Lowering always acquires a reference for the
promotion to consume, so a borrowed source (a local, a global, a property, a static) keeps the
reference it started with. The promoted hash is released after `HashSpread`, and an owning
temporary source (a call result, a nested literal) is released too, since nothing else owns it
once the promotion has consumed the acquired reference. This keeps COW owners intact and avoids
both double releases and leaked temporary arrays.

`ArrayCloneShallow` also carries the one aliasing case a by-reference builtin cannot
resolve at runtime: a `$replacement` that IS the receiver. `array_splice($a, 1, 1, $a)`
lowers both arguments to loads of the same slot, so the backend would pass one pointer
twice and the insertion would re-read slots the removal had already overwritten
(`[1,2,3]` came back as `[1,1,1,3]` instead of PHP's `[1,1,2,3,3]`, issue #676).
`ir_lower::expr::array_splice::snapshot_array_splice_self_replacement` decides that on the LOWERED
OPERANDS, which are already in parameter order, and emits an `ArrayCloneShallow` for the
replacement operand before the call — codegen then sees two distinct arrays and a call
that cannot alias pays no runtime compare. Operands rather than source arguments because
every spelling then costs one test: positional, named in any order, and a named
`$replacement` with `$length` omitted all arrive at the same operand slot, and so do the
hidden temporaries a property, a static property or a container element is rewritten
into. Two loads of one local slot — or one ref cell, which is how a by-reference
parameter reaches the caller's array — are the same array, and a `&$x` binding is
followed through the function's `AliasLocalRefCell` instructions, an over-approximation
whose only cost when wrong is a redundant copy. The clone is an owned value, so the
ordinary temporary-release machinery frees it; the rewrite runs before the
receiver-widening one so the copy holds the pre-splice payload rather than a re-boxed
version of it. `codegen::lower_inst::arrays::lower_array_clone_shallow` is the backend
side, and this is its first user: until issue #676 the opcode was declared and validated
but never emitted, so every target rejected it as an unsupported feature.

With a typed result, `ArrayGetForWrite` and `HashGetForWrite` are also the read
side of that rule for a container element that is about to be mutated through an
alias — today, the source of a by-reference `foreach` (issue #580). Unlike the
`Mixed` form, the typed form takes no reference for the caller; it separates the
receiver, then splits the element from any co-owner and stores the separated
container back into the receiver's element slot, so the result is owned by the
parent and unique. That is
what lets `foreach ($a[0] as &$v)` and `foreach ($h['a'] as &$v)` write through
to their sources: the plain retaining read left the element shared, and
`IterStart`'s own copy-on-write split then gave the loop a private copy to mutate
and discard.

The two differ only in how they address the element slot. `ArrayGetForWrite`
scales an integer key into the indexed payload, so it requires an `I64` key.
`HashGetForWrite` cannot compute an address, so it takes the matching entry's
address from `__rt_hash_get` (returned in `x4` on AArch64, `r8` on x86_64, null
on a miss) and splits the container that entry holds; string and integer keys are
both fine, since the lookup normalizes them. Both require an array or hash
element, each split with its own runtime helper, and both keep the plain read's
missing-key warning and null-container sentinel. Every other shape — a `Mixed`
element in particular, whose read can materialize a fresh box instead of the
slot's own storage — keeps the retaining read. The receiver split only happens
for a receiver that came from a local slot, since the new container has to be
published somewhere.

Because the result is borrowed, the parent's element slot is its only owner, and
the loop body can drop that parent (`$a = []`, `unset($a)`) while the iterator is
still running. The by-reference `foreach` therefore takes a **lifetime pin** on
the source — an `Acquire` marked with a `Bool(true)` immediate — emitted *after*
`IterStart`, and releases it on every exit: the loop's own exit block for normal
termination and `break`, and `emit_innermost_loop_cleanups` for `break N`,
`return`, and `throw`. The ordering is load-bearing in both directions. Earlier
than `IterStart` and the extra reference makes that instruction's
`__rt_array_ensure_unique` split, handing the loop the private copy this whole
mechanism exists to avoid; later than the last exit and the element outlives the
program's need for it. PHP gets the same effect for free: its by-reference
`foreach` holds a reference to the iterated array itself.

`PropGetForWrite` is the same rule for an object PROPERTY receiver (issue #642).
It splits the property's container and stores the separated container back into
the property slot, returning it borrowed. The property case was not merely losing
writes like the element case: `PropGet` retains, so the container sat at refcount
2, `IterStart`'s split CONSUMED that reference, and the loop-exit `release`
consumed a second one — taking the property's own container to refcount 0 and
freeing storage the property still pointed at. Taking no reference at all is what
removes both halves: refcount 1 leaves `IterStart` nothing to copy, and a borrowed
result has no exit release. The op covers array and hash property slots whether or
not the property is declared with a type, and covers a slot promoted to a
reference cell by `$r = &$o->x` — there the container lives inside the cell, so the
split reads and republishes through the cell and every alias of the reference sees
the result.

Element writes into an indexed array or hash property take the same borrowed
container: `$o->items[$k] = $v` and `$o->items[] = $v` lower to `PropGetForWrite`
immediately followed by `HashSet`, `HashAppend`, `ArraySet` or `ArrayPush`, with no
`Acquire` and no `PropSet` of the container. The backend recognizes the
`PropGetForWrite` producer behind the write's receiver and publishes the helper's
returned pointer into the slot only when the write relocated the container; the
memory model's notes on property element writes give the ownership argument.

The receiver has to outlive the loop, because the borrowed container's only owner
is the property slot inside it. A receiver that names stable backing storage does
that by itself: a variable or `$this`, optionally followed by a chain of plain
declared object properties (`$o->inner->x`). Any OTHER receiver is a temporary the
loop borrows through — an array element (`$arr[0]->x`), a call result
(`$o->get()->x`), an intermediate `get` hook or `__get` returning a fresh object —
and dropping it when the read takes its borrow frees the container the loop is
about to iterate. Those receivers are held by the loop instead, released on the
exit block and, through the loop frame, on every `break`, `return` and `throw`
that skips it (issue #690). The gate is therefore about LIFETIME, not about
spelling; `Mixed` and nullable receivers, packed fields and hooked or undeclared
property slots still keep the retaining read.

A runtime-named property (`$o->$n`) takes the same path once its name has folded
to a literal, which is the ordinary case: the slot the backend resolves is the one
the static spelling reaches. A name still unresolved at lowering time keeps the
retaining read, because the backend's slot resolution needs it.

A receiver that is null at RUN TIME — an element read that missed, whose result
still carries the element's declared type — raises PHP's
`Attempt to modify property "x" on null` `Error` rather than being dereferenced.
That is not a detail of the split: PHP evaluates a by-reference `foreach` source
in a WRITE context, where a null receiver is fatal instead of the warning a plain
read produces. It is also what lets the read describe the property's SLOT type
instead of a nullable read type, since this path never answers null.

The frontend gate in `src/ir_lower/expr/property_fetch_for_write.rs` and the lowering in
`src/codegen/lower_inst/objects/property_fetch_for_write.rs` classify slots from the same `ClassInfo`
metadata, and the backend has NO fallback: a slot it cannot split is a hard
`unsupported` error rather than a plain read. A plain read there would be unsound,
because the result is already marked `Borrowed` — skipping the split would leave
the loop borrowing a shared container whose split inside `IterStart` consumes the
reference the property itself holds. Failing loudly keeps the two sides from
drifting apart silently.

### Iterables, SPL, and Foreach

| Op | Operands | Result | Effects |
|---|---|---|---|
| `IterStart` | iterable value | iterator state | `reads_heap`, maybe `alloc_heap`, `may_deopt` |
| `IterCurrentKey` | iterator state, optional key-variable slot | key value | `reads_heap`, maybe `may_deopt` |
| `IterCurrentValue` | iterator state | value | `reads_heap`, maybe `may_deopt` |
| `IterNext` | iterator state | `I64` bool | `reads_heap`, `writes_heap`, maybe `may_deopt` |
| `IterEnd` | iterator state | `Void` | maybe `refcount_op` |
| `IteratorMethodCall` | object, method metadata | typed value | method effects, `may_deopt` |
| `SplRuntimeCall` | runtime helper, args | typed value | helper effect summary |

`foreach` over arrays/hashes uses container-specific iterator operations.
Hash iteration yields each entry as a boxed `Mixed`. A by-value loop over a hash
whose value type is a concrete class asks `IterCurrentValue` for the owned object
itself, so the loop variable keeps the class type, as it does over an indexed
object list, and appending it to a typed `array<C>` builder keeps object storage.
The backend retains a plain object entry directly; only reference entries, nested
boxes and null containers take the boxed path and are unboxed there, so the usual
walk allocates no temporary cell.
`foreach` over objects uses iterator dispatch metadata and may call user code.

A by-value `foreach` over a source that is statically a PHP array passes the Mixed slot of
its key variable as the `IterCurrentKey` immediate when that variable is a plain local. For
an integer key the backend then calls `__rt_mixed_reuse_int_cell`, which rewrites the cell
the slot still owns when its reference count is one and it holds a scalar, clears the slot
and returns the cell as the instruction's owned result. A key that anything else still
holds and a string key keep the allocating box. Such a fetch is emitted after the value
has been published, so no destructor or handler can observe the emptied slot; the loop
iterates a retained snapshot, so the key is the same one. Every other source (an object
iterator, `iterable`, `mixed`) keeps the fetch before both publications and never names a
slot. Passes treat the instruction as a writer of the named slot.

### Objects, Classes, Enums, and Attributes

| Op | Operands | Result | Effects |
|---|---|---|---|
| `ObjectNew(class_id, args)` | constructor args | `Heap(Object)` | `alloc_heap`, constructor effects |
| `DynamicObjectNew(class_expr, fallback, required_parent, args)` | class-string and args | `Heap(Object)` | `reads_global`, `alloc_heap`, `may_fatal`, `may_deopt` |
| `PropGet(class_id, property)` | object | property type | `reads_heap`, maybe `may_deopt` |
| `PropGetForWrite(property)` | object | property type, **borrowed** | `reads_heap`, `writes_heap`, `alloc_heap`, `refcount_op`, `may_throw`, `may_warn`, `may_deopt` |
| `PropSet(class_id, property, value)` | object, value | `Void` | `writes_heap`, `refcount_op`, maybe `may_deopt` |
| `PackedFieldMixedToInt`, `PackedFieldMixedToFloat`, `PackedFieldMixedToBool` | boxed value bound for a packed or extern struct field, `TypeError` message prefix | raw `I64`, `F64` or bool payload: only the field's own runtime type passes (a float field also widens an int), anything else throws | `reads_heap`, `alloc_heap`, `may_throw` |
| `PropertyBoundaryCheckedToInt` | checked add/sub/mul result bound for a declared `int` property, full `TypeError` message | raw `I64`: an int forwards, an overflowed float inside `[-2^63, 2^63)` truncates, any other float throws `Cannot assign float to property C::$p of type int`; it only reads the cell, so the producer can use a frame cell | `reads_heap`, `alloc_heap`, `may_throw` |
| `TypedLocalCheckedToInt` | checked add/sub/mul or `++`/`--` result bound for a declared `int` local or `array<int>` element, with an `IntBoundary` immediate: the full `TypeError` message (an owned operand marks it with `ir::RETURN_INT_RELEASE_ON_REFUSAL`, and the refusal hands the box to the unwinder) and whether the binding is strict | raw `I64`: an int forwards; a coercive boundary (a local outside `strict_types`) binds a float inside the int range like an `int` parameter, and a strict one (`strict_types`, an `array<int>` element) throws for every float (`Typed local $t expects int`, `Array write violates typed local array<int>`); `CheckedIntSink` and `CheckedNumericChain` fuse it into the producer, which carries the same `IntBoundary` and leaves no box | `reads_heap`, `alloc_heap`, `may_throw` |
| `ReferenceArgumentTypeError(message)` | complete call-site `TypeError` message | `Void`; always throws | `reads_global`, `alloc_heap`, `may_throw` |
| `DynamicPropGet`, `DynamicPropSet` | object, property string/value | value or `Void` | `reads_heap`/`writes_heap`, `may_deopt`, maybe `may_warn` |
| `NullsafePropGet`, `NullsafeMethodCall` | nullable object and metadata | nullable result | branch plus underlying op effects |
| `MethodLookup` | object, method id | callable entry | `reads_heap`, `reads_global`, `may_deopt` |
| `MethodCall` | object, method id, args | return type | method effects |
| `StaticMethodCall` | receiver metadata, method id, args | return type | method effects, maybe `may_deopt` for late static |
| `ClassConstant` | receiver | `Str` | pure for fixed receivers, `may_deopt` for `static` |
| `ScopedConstantGet` | receiver, constant name | typed value | `reads_global`, maybe enum/object effects |
| `ClassAttrNames`, `ClassAttrArgs`, `ClassGetAttributes` | class metadata | arrays/objects | `alloc_heap`, `reads_global` |
| `InstanceOfDynamic` | value, runtime class-string | `I64` bool | `reads_global`, `reads_heap`, `may_deopt` |

Class, interface, trait, enum, packed-class, property, method, constant, and
attribute declarations primarily contribute metadata to the module. Method and
closure bodies lower as normal `Function` values.

For a closure whose body is exactly `return <expr>;`,
`direct_closure_return_expr_type` in `src/ir_lower/function.rs` determines the
return storage type before lowering that body. When the expression is a direct
user-function call, it looks up the callee in the `functions` signature map
instead of taking `infer_expr_type_syntactic`'s `Int` fallback. It then uses
`eir_user_function_return_type`, the same resolver as ordinary call lowering.
For an inferred array or associative-array return, that resolver widens the
element or value type to `Mixed` whenever the callee has any untyped,
by-value parameter, even if the returned container does not use that parameter.
This keeps the closure's return slot aligned with ordinary call lowering.
Builtin calls use the checker's result recorded for their call span.

### Calls and Callables

| Op | Operands | Result | Effects |
|---|---|---|---|
| `Call(function_id, args)` | normalized args | return type | callee effect summary |
| `FunctionVariantCall(group, args)` (reserved) | normalized args | return type | retained in the IR vocabulary and analyses; current lowering uses `Call` to the public include-variant dispatcher, and codegen has no lowering arm for this op |
| `LanguageConstructCall(name, args)` | normalized args | construct-specific return | compiler-resident construct effect summary |
| `RuntimeCall(target, args)` | normalized typed operands | target-declared return | descriptor/typed-target effect summary |
| `ExternCall(name, args)` | C ABI args | extern return | conservative FFI effects |
| `ClosureNew` | captures | `I64` callable descriptor | `alloc_heap`, `refcount_op` |
| `ClosureCall` | descriptor/local callable, args | return type | target effect summary or conservative |
| `ExprCall` | runtime callee expression, args | return type | conservative dynamic callable effects |
| `FirstClassCallableNew` | target metadata, optional object receiver | `I64` callable descriptor | `alloc_heap`, `refcount_op` |
| `CallableReceiver` | bound instance-method descriptor | borrowed `Object` the descriptor captured | `reads_heap` |
| `CallableArrayNew` | target metadata, optional object receiver | `I64` callable descriptor flagged as an array callable | `alloc_heap`, `refcount_op` |
| `CallableDescriptorInvoke` | descriptor, normalized mixed args | `Heap(Mixed)` or typed value | descriptor effect summary |
| `PipeCall` | value, callable | callable return | evaluates value before callable invocation |

Call argument rules are not reimplemented in each opcode. EIR lowering consumes
the shared semantic planner in `src/types/call_args/` and preserves the
observable order:

1. Evaluate arguments in PHP source order.
2. Preserve named/spread checks at the PHP-observable point.
3. Store required hidden temporaries before ABI materialization.
4. Materialize ABI parameters in callee signature order in the backend.
5. Avoid temp preevaluation for ref-like and mutating parameters.

#### Runtime scalar parameter checks

A value the checker types as `mixed` (or as a union a scalar parameter can
refuse) that reaches a declared `int`, `float`, `string` or `bool` parameter of a
user callable is checked at run time, so `null`, arrays and non-`Stringable`
objects throw PHP's `TypeError` instead of being coerced. A nullable scalar or
scalar-union parameter (`?string`, `int|float`, `string|false`) is bound
instead: the value is converted to the member PHP selects. The pieces must stay
in agreement:

1. **One rule.** `types::param_binding::runtime_scalar_guard_param` picks the
   qualifying parameters (declared, by value, not variadic, one of the four
   scalars or a union of them with `false`/`null`; a plain scalar keeping a
   `= null` default is excluded) and `runtime_scalar_guard_needed` decides
   whether an argument type can hold a refused value in coercive or
   `strict_types` mode. The checker, the optimizer, EIR lowering and the
   callable invoker all call these two predicates.
2. **Checker-recorded sites.** `require_strict_types_param_binding` records the
   span of each such argument in `CheckResult::scalar_guard_arg_sites`.
   Lowering only guards recorded arguments (spread elements, which have no
   record of their own, are guarded from their value type), so a local the
   checker proves scalar emits nothing even when its storage is a boxed cell.
3. **Optimizer.** `optimize::install_scalar_guard_arg_sites` installs the spans
   for the post-typecheck passes: a call with a recorded argument stays
   `may_throw` and keeps a reachable `catch (TypeError)`, even when the callee is
   pure. A pass that opens a `try` reruns the checker once its callees'
   summaries gained new guarded sites, so a guard inside a callee reaches the
   caller's `catch`. The same set holds the value of every add/sub/mul stored
   into a declared `int` local (`Checker::record_typed_int_local_store`), whose
   overflow `TypedLocalCheckedToInt` may refuse, every boxed value stored into a
   declared scalar local, and a declared `int` local's `++`/`--` (a declared
   `string` local's too under `declare(strict_types=1)`)
   (`Checker::bind_declared_scalar_local`, `Checker::record_declared_scalar_step`):
   the store stays `may_throw`, so pruning never hoists it out of its `try` as a
   prefix that cannot throw.
4. **One instruction.** `ir_lower::expr::scalar_param_guards` emits one
   `ScalarParamGuard` per checked operand, with no new basic block. Only a
   boxed operand is checked, with one exception: an argument lowering types as
   an array at a site the checker recorded is boxed first
   (`box_recorded_array_argument`). The checker saw `mixed` there, and lowering
   sees the array on the path where a branch stored nothing
   (`$m = [1]; if ($c) { $m = $v; } f($m);`); without the box the array pointer
   was passed as the scalar. The data
   immediate encodes `"<mode><r><c>\u{1f}<prefix>\u{1f}<suffix>"`: `s`/`i`/`f`/`b`
   select the coercive rule and their upper-case letter the strict one; an `r`
   flag means the operands after the first are released when the check refuses
   (the refused owned value and the call's other unpublished owned operands), so
   the `TypeError` leaks nothing while the accepting path keeps its ordinary
   ownership flow; a `c` flag means the prefix is the complete message, thrown
   without the given type and suffix (a typed local's `Typed local $t expects T`).
   For `int`/`float` the result is the converted scalar and an owned temporary
   box is released after it. A scalar-union parameter gets one
   `ScalarParamBind` instead (`scalar_param_binding`), whose data immediate is
   `"<w|s>\u{1f}<members>\u{1f}<prefix>\u{1f}<suffix>"` (members spelled
   `i`/`f`/`s`/`b`/`F`/`n`). Codegen reuses the typed-property tag plan
   (`mixed_property_type_guard::param_binding`): an exact member is retained, a
   coerced one is boxed fresh, and a refusal throws with the parameter message.
   The result is an owned box; a `?int` parameter stored as a tagged scalar is
   unboxed into that pair and the box released. In coercive mode a union bound
   to a compiler-injected internal class is left to the class's own coercion.
   The callable invoker does not bind unions (see `docs/php/types.md`).
5. **Order.** PHP evaluates every argument before it checks parameters in
   order. Positional lowering keeps a guarded `mixed` boxed and
   `call_arg_coercion::coerce_operands_to_params_guarded` runs the checks during
   operand normalization, after the last argument. When an omitted default can
   throw, `named_args::check_supplied_scalar_params_before_defaults` runs the
   checks of the supplied named arguments before the trailing defaults; an
   omitted parameter declared before the last supplied one is filled first (a
   by-reference one only when its default can throw, pinned until the trailing
   defaults ran, its record retired in owner-stack order), as
   PHP fills it before the callee checks anything (`f(b: $null)` for
   `f(int $a = 1 % 0, string $b)` throws `DivisionByZeroError`). Both raise the
   pending by-reference property checks of earlier parameters first
   (`emit_property_type_guards_before`), and an accepted `Stringable` is
   converted before the next parameter is checked. The call's owned operands
   are published before the checks; a checked box is moved into its unwind
   slot without a retain (`move_evaluated_call_argument_into_root`) and retires
   after the call. A string converted after the last check that can throw stays
   the call's own owned operand, so an accepted check persists it once, like
   the unchecked conversion; an earlier one is published for the later checks.
6. **Codegen** (`codegen::lower_inst::scalar_param_guard`). The hot path is a
   tag load and one compare-and-branch; the refusal (peeling a nested cell,
   the `Stringable` test, the class name lookup, building the message and
   throwing) lives in the function's cold section (`emit_cold_path`).
7. **Calls through a callable value** bind their arguments in the shared
   per-signature descriptor invoker, which has no lowering context.
   `runtime_callable_invoker::scalar_param_args` checks the boxed arguments
   bound to guarded parameters, taking strictness from the invocation profile
   word. Whether an invoker checks is part of its cache key, next to the
   signature and the `{closure:file:line}` callee label a closure needs. A
   callable the compiler resolves statically (`$f = $o->m(...); $f($v)`,
   `call_user_func_array([$o, "m"], [$v])`, `$f = "f"; $f($v)`) does not reach
   the invoker: lowering emits the direct call with `scalar_guards_unrecorded`
   set, so its arguments are checked from their value types.
   A dynamic constructor (`new $class(...)`, `new static(...)`) has no checker
   record either: `ir_lower::expr::dynamic_new_scalar_binding` evaluates the
   arguments once into hidden locals (boxing a value some candidate
   constructor must convert), then emits one class-name arm per user class
   whose constructor binds an argument differently from the generic opcode's
   pass-through. Each arm is a fixed-class `ObjectNew` lowered with
   `scalar_guards_unrecorded`, so it binds with that class's own signature and
   message; the refcounted locals are call-operand owners, retired after the
   merge or released by the unwinder. A site whose arguments may
   reach a by-reference constructor parameter, or that unpacks arguments, keeps
   the generic opcode.
8. **Exemptions.** Builtins (`declared_params: false`) and `extern` calls (their
   `call_description` is cleared) are never checked. The methods of the
   internal `ext/uri` prelude classes, called directly or through an invoker
   whose declaring class is one of them, are checked only under
   `strict_types=1` (without the "called in" suffix): in coercive mode PHP only
   deprecates a `null` bound to an internal function's scalar parameter.
9. **Overrides.** PHP checks the parameter of the method selected at run time.
   A statically bound call (`A::m()`, `self::`, `parent::`, `new A`) names it,
   so `LoweringContext::call_guard_dispatch` is `Exact`. For `$o->m()`,
   `$o::s()` and `static::s()`, lowering walks every class the receiver can be
   (subclasses and implementors of its static class) and groups those whose
   selected method binds the parameter differently: a wider type (bound as
   before the check existed) or the same scalar under another class or
   parameter name (its own message and parameter line). Without such a group
   the guard is unchanged. Otherwise the table follows the message suffix in
   the immediate and the receiver object becomes the last operand (`static::`
   reads the called-class id instead). Codegen reads it only on the cold path,
   so the inline tag test costs the same. A private method is never overridden,
   except that `static::m()` to a private static method runs the late-bound
   class's redeclaration (`private_late_static_calls.rs`): the call dispatched
   among same-signature redeclarations walks them like any `static::` call, and
   the branch that runs the scope's own method is `Exact`. A bound method
   callable (`$f = $o->m(...); $f($v)`) of a method no subclass overrides
   checks its arguments the same way. An overridden one goes through the
   invoker of the descriptor bound to the receiver's runtime class. A method
   with by-reference parameters needs the caller's storage instead, so
   `bound_reference_calls.rs` reads the receiver back from the descriptor
   (`CallableReceiver`) and lowers a typed method call, with one branch per
   override that declares other parameters or defaults.
   `new $class($v)` and `new static($v)` dispatch on the class name: when the
   checker records a runtime-typed positional argument (`new $class` records
   every `mixed`/union one, since its constructor is unknown), each class whose
   constructor checks it is constructed in a fixed-class branch of the planned
   class-name dispatch (`dynamic_constructors.rs`), which checks it as `new A`
   does. The other classes keep the generic dynamic-new instruction. A site
   whose arguments some constructor must convert (item 7's
   `dynamic_new_scalar_binding`) is staged and dispatched there first.

9. **Declared return values** reuse the same instruction. A `return` from a
   function declaring `string`, `float` or `bool` whose expression the checker
   types as `mixed` (or a refusable union) is recorded in the same site set
   (`stmt_check`, through `optimize::active_scalar_return_needs_guard`), and
   `return_boundaries` makes such a return `may_throw` with `TypeError`.
   `ir_lower::stmt::return_coercions::guard_declared_scalar_return` checks only
   recorded returns, through the shared `scalar_param_guards::emit_scalar_guard`
   with the message `"<callable>(): Return value must be of type T, "` +
   type name + `" returned"`. A returned owned temporary is pinned over the
   check, so a refusal throws first and the unwinder releases the value (a
   throwing destructor then chains the `TypeError`); the release flag is not
   used. A checked value bound to `bool` converts by PHP truthiness. `int`
   keeps its own `ReturnBoundaryMixedToInt`, whose refusal names the value
   like the shared guard (an object by its class). Its returned owned
   temporary is not pinned: the message prefix starts with
   `ir::RETURN_INT_RELEASE_ON_REFUSAL`, and only the refusal path publishes
   the operand as an unwind owner before throwing, so the unwinder releases it
   in the same order while the accepting path, checked integer arithmetic
   included, keeps no extra work.

10. **Declared scalar locals** reuse the same instruction. A local declared
   `int`, `float`, `string` or `bool` binds every store like a parameter of
   that type while the binding still holds that type. The checker decides it
   per store (`declared_scalar_binding`) and records the store in
   `CheckResult::typed_scalar_store_sites`, which lowering reads
   (`LoweringContext::declared_scalar_store`), so a declaration in a branch
   that did not run constrains nothing after the branch. `ir_lower::expr::declared_scalar_locals`
   rewrites a literal the rule decides (`int $t = "42"`), converts a concrete
   scalar with the parameter's total cast, and checks a boxed value at a
   recorded site with a `ScalarParamGuard` in complete-message mode
   (`Typed local $t expects T`, released on refusal). Overflowed arithmetic and
   a declared `int` local's `++`/`--` go through `TypedLocalCheckedToInt`
   instead, coercive or strict like the file.

### Eval and Dynamic Symbols

| Op | Operands | Result | Effects |
|---|---|---|---|
| `EvalLiteralCall` | literal data id plus lowered call operands | `Heap(Mixed)` | conservative call effects until literal planning refines the path |
| `EvalScopeGet` | scope handle plus global-name immediate | boxed value | `reads_heap`, `may_fatal` |
| `EvalScopeSet` | scope handle and value plus global-name immediate | `Void` | `reads_heap`, `writes_heap`, `refcount_op`, `may_fatal` |
| `EvalFunctionCall` | normalized positional values plus dynamic-function metadata | `Heap(Mixed)` | conservative dynamic-call effects |
| `EvalFunctionCallArray` | argument-array value plus function-name data id | `Heap(Mixed)` | conservative dynamic-call effects |
| `EvalFunctionExists`, `EvalClassExists`, `EvalConstantExists` | symbol-name data id | `I64` bool | `reads_global` |
| `EvalConstantFetch` | constant-name data id | `Heap(Mixed)` | global/heap reads, heap/refcount writes, `may_fatal` |
| `EvalObjectNew` | constructor arguments plus dynamic-class metadata | object or `Mixed` | conservative construction/call effects |
| `EvalStaticMethodCall` | normalized arguments plus target data id | typed or `Mixed` | conservative dynamic-call effects |

`EvalLiteralCall` does not by itself require the interpreter. The target-
independent planner in `src/eval_aot.rs` can lower the fragment to an internal
EIR function, synchronize supported locals directly, use only the core
eval-scope helpers, or retain interpreter fallback. See
[Eval Runtime Architecture](eval-runtime.md).

### Externs, Pointers, Buffers, and Packed Data

| Op | Operands | Result | Effects |
|---|---|---|---|
| `PtrCast(target_type)` | pointer value | `I64` | pure type metadata change |
| `PtrRead(width)` | pointer | `I64` | `reads_heap`/native memory, `may_fatal` |
| `PtrWrite(width)` | pointer, value | `Void` | `writes_heap`/native memory, `may_fatal` |
| `PtrReadString`, `PtrWriteString` | pointer and string/len | string or int | native memory effects, maybe `alloc_heap`, `may_fatal` |
| `PtrOffset` | pointer, byte offset | `I64` pointer | pure arithmetic, but php_type tag preserved |
| `PtrCheckNonnull` | pointer | `Void` | `may_fatal` |
| `BufferNew(element_type, len)` | `I64` length | `Heap(Buffer)` | allocates a separate payload and publishes a generation-safe handle; `alloc_heap`, `may_fatal`. Lowering converts a non-`int` length (checked int arithmetic, `mixed`, `int\|float`) first, dispatching a boxed value on its runtime tag (`TypePredicate`): an int payload is cast exactly, a float payload is truncated with the silent `FToI`, and any other value is cast both to int and to float. The count becomes `-1` unless `IToF` of it gives the same float back and it is not `PHP_INT_MAX` (where numeric strings saturate), so a fraction, NaN, infinity or an out-of-range value fails the runtime length validation; each path converts only the representation it runs with, so none raises a cast warning after EIR passes narrow the box to a raw scalar |
| `BufferLen` | buffer handle | `I64` | resolves generation/activity, then `reads_heap`; `may_fatal` on stale or invalid handles |
| `BufferGet`, `BufferSet` | buffer handle, index, value | typed value or `Void` | resolve generation/activity before payload access; `reads_heap`/`writes_heap`, bounds `may_fatal` |
| `BufferResolve` | buffer handle | `I64` descriptor | optimizer-only; resolves generation/activity WITHOUT faulting and answers 0 for a stale or invalid handle; `reads_heap` |
| `BufferGetResolved`, `BufferSetResolved` | descriptor, index, value; optional `true` immediate | typed value or `Void` | optimizer-only forms of `BufferGet`/`BufferSet` behind a hoisted `BufferResolve`; a zero descriptor always raises the use-after-free fatal at the access; absent immediate performs the usual unsigned bounds check, while `true` records a same-buffer loop proof and omits that check; `reads_heap` or `writes_heap`, `may_fatal` |
| `BufferFree` | local buffer handle | `Void` | invalidates the descriptor before releasing the payload and clears the local; `writes_heap`, `may_fatal` on stale aliases |
| `PackedFieldGet`, `PackedFieldSet` | packed pointer, field metadata | typed value or `Void` | raw memory effects |
| `ExternGlobalLoad`, `ExternGlobalStore` | global metadata | typed value or `Void` | external state effects |

Pointer and extern memory effects are conservative because they can alias data
outside PHP's heap.

Buffer properties on the method receiver can also supply a loop-invariant
handle. In a loop without calls, property writes, frees or other invalidating
operations, the buffer pass relocates a guaranteed named read of `$this` and
resolves its handle in the preheader. Buffer acquire/release instructions are
word operations and do not block this proof. A header read already executes on
zero-trip loops. A body-only read instead gets a taken-only entry block behind
a duplicate of the scalar loop condition, so an uninitialized property stays
unread when the loop never enters. The property instruction keeps its original
id, source span and lexical scope. Conditional reads, faulting prefixes,
non-scalar header computations and header SSA values used after the loop retain
their ordinary form. Generators, exception handlers, eval, asynchronous signals
and modules with magic getters retain the existing conservative gates.

### Output, Diagnostics, Exceptions, Fibers, and Generators

| Op | Operands | Result | Effects |
|---|---|---|---|
| `EchoValue`, `PrintValue`, `WriteStdout` | value | `Void` or `I64` for print | `output`, value conversion effects |
| `VarDump`, `PrintR` | value | `Void` or string/int per builtin | `output` or `alloc_concat` |
| `ErrorSuppressBegin`, `ErrorSuppressEnd` | none | `Void` | diagnostic state effects |
| `Warn(message_id)` | args | `Void` | `may_warn`, `output`/diagnostic effect |
| `ThrowException` | exception object | terminator path | `may_throw`, `writes_global` exception state |
| `TryPushHandler`, `TryPopHandler` | handler slot metadata | `Void` | `writes_local`, `writes_global` exception stack |
| `CatchBind` | exception object, optional local | `Void` | `writes_local`, ownership transfer |
| `FinallyEnter`, `FinallyExit` | finally state | `Void` | control-flow bookkeeping effects |
| `FiberRuntimeCall` | helper, args | typed value | runtime effects, `may_throw`, `may_fatal` |
| `GeneratorNew` | frame metadata | `Heap(Object)` or generator handle | `alloc_heap` |
| `GeneratorYield` | key, value | suspend/resume value | `writes_heap`, `may_throw`, suspension effect |
| `GeneratorYieldFrom` | iterable | yielded values | iterator/generator effects |
| `GeneratorReturn` | value | `Void` | writes generator return state |

`Yield` and `YieldFrom` are ordinary EIR instructions inside a generator body.
The backend emits that body as a normal Mixed-returning function on a dedicated
stackful coroutine stack. `GeneratorYield` records the boxed key/value and calls
`__rt_gen_suspend`; resuming supplies the instruction result. `GeneratorYieldFrom`
drives a generator delegate through `__rt_gen_delegate`, while array delegation
is expanded into an iterator loop during EIR lowering.

### Include and Resolver Artifacts

| Op | Operands | Result | Effects |
|---|---|---|---|
| `IncludeOnceMark(label)` | none | `Void` | `writes_global` |
| `IncludeOnceGuard(label)` | none | branch condition | `reads_global`, `writes_global` |
| `FunctionVariantDispatch(group)` | none | `Void` | pure metadata for dispatcher emission |
| `FunctionVariantMark(name, variant)` | none | `Void` | `writes_global` marker state |

Plain `Include` should not reach EIR after resolver in normal operation. If it
does, lowering must produce a compiler error, not silently emit incomplete IR.

## Terminators

Every block ends with exactly one terminator. Terminators own control-flow
effects that cannot be represented by an instruction followed by a fallthrough.

```rust
pub enum Terminator {
    Br { target: BlockId, args: Vec<ValueId> },
    CondBr {
        cond: ValueId,
        then_target: BlockId,
        then_args: Vec<ValueId>,
        else_target: BlockId,
        else_args: Vec<ValueId>,
    },
    Switch {
        scrutinee: ValueId,
        cases: Vec<SwitchCase>,
        default: BlockId,
        default_args: Vec<ValueId>,
    },
    Return { value: Option<ValueId> },
    Throw { value: ValueId },
    Fatal { message: DataId },
    GeneratorSuspend {
        key: Option<ValueId>,
        value: Option<ValueId>,
        resume: BlockId,
        resume_args: Vec<ValueId>,
    },
    Unreachable,
}
```

| Terminator | Rules |
|---|---|
| `Br` | Destination arg count and types must match destination block params. |
| `CondBr` | `cond` must be `I64` bool/truthiness value. Both destinations receive matching args. |
| `Switch` | Cases preserve PHP `switch`/`match` semantics. Fallthrough for `switch` is represented by block structure, not implicit terminator behavior. |
| `Return` | Transfers ownership of returned owned value to caller. `Never` functions cannot return normally. |
| `Throw` | Transfers exception object to runtime exception state and does not fall through. |
| `Fatal` | Ends program path; no cleanup after fatal unless explicitly represented before it. |
| `GeneratorSuspend` | Captures generator frame state and resumes at `resume`. |
| `Unreachable` | Only allowed after proof from `Never`, fatal, throw, or impossible branch. |

`try`/`catch`/`finally` is represented as explicit handler instructions and CFG
edges to landing blocks. The validator treats active exception regions as part
of the control-flow contract.

## Textual Format

The textual format is printer-only. It is for `--emit-ir`, tests, debugging,
and review. There is no parser requirement in the v0.24.x track.

Required properties:

- deterministic function order
- deterministic block order
- stable value numbering per function
- source spans shown when available
- effects printed when non-pure
- ownership printed for values whose ownership is not obvious
- heap subkind and PHP type shown for heap/boxed values

## Using `--emit-ir`

`--emit-ir` is a diagnostic output mode:

```bash
cargo run -- build --emit-ir examples/hello/main.php
```

The compiler runs the normal frontend order through type checking and AST
optimization, lowers the optimized AST to EIR, validates the module, prints the
textual format to stdout, and exits before runtime-cache preparation,
assembly generation, assembling, or linking. If the source declares
`#[Export]` functions, the cdylib call-graph safety validator also runs before
the EIR is printed.

`--emit-ir`, `--emit-asm`, and `--check` are mutually exclusive because each is
a terminal output mode for the same source file.

Example:

```eir
module target=macos-aarch64 {
  data str[0] = "hello\n"

  function {main}() -> Void flags(main) {
    entry:
      v0: Str php=string own=persistent = const_str str[0]
      echo v0                              ; effects: output
      return
  }
}
```

Example with block parameters:

```eir
function sum_to(p0: I64 php=int) -> I64 {
  entry:
    v0: I64 php=int = const_i64 0
    v1: I64 php=int = const_i64 1
    br loop(v1, v0)

  loop(i: I64 php=int, acc: I64 php=int):
    v2: I64 php=bool = icmp sle i, p0
    cond_br v2, body(i, acc), exit(acc)

  body(i: I64 php=int, acc: I64 php=int):
    v3: I64 php=int = iadd acc, i
    v4: I64 php=int = iadd i, 1
    br loop(v4, v3)

  exit(result: I64 php=int):
    return result
}
```

Textual syntax requirements:

- Function header: `function <name>(params) -> <IrType> flags(...)`.
- Block header: `<label>(params):`.
- Instruction: `vN: <IrType> php=<PhpType> own=<Ownership> = <op> ...`.
- Void instruction: `<op> ...`.
- Terminator: `return`, `br`, `cond_br`, `switch`, `throw`, `fatal`,
  `generator_suspend`, or `unreachable`.
- Effects comment: `; effects: reads_heap, writes_heap, may_throw`.
- Source span comment: `; span: line:col`.

## Validator

Validation has two modes:

- **Structural mode:** cheap, runs after builder operations and every pass that
  declares itself applicable to the current function.
- **Full mode:** structural + dominance + ownership + effects, runs before
  printing for tests and before EIR backend codegen.

### Structural Rules

1. Every block belongs to exactly one function.
2. Every block has exactly one terminator.
3. Terminators appear only as the block terminator.
4. Every `ValueId` is defined exactly once.
5. Every `InstId` belongs to exactly one block.
6. Every operand references an existing value in the same function.
7. Every use is dominated by its definition, unless the value is a destination
   block parameter supplied by all incoming branches. Cross-block dominance is
   not required for uses in blocks unreachable from the entry, even when the
   definition is also unreachable. Same-block definition order, valid value IDs,
   operand types, and the prohibition on void operands still apply; reachable
   uses retain the full dominance check.
8. Destination block argument count matches destination block parameter count.
9. Destination block argument types match destination block parameter types.
10. Entry block has no block parameters.
11. `IrType` and `php_type` are compatible for every value.
12. Void instructions cannot be used as operands.
13. `Never`-typed PHP operations end in non-returning control flow.

### Opcode Rules

1. Integer ops accept `I64` operands only.
2. Float ops accept `F64` operands only.
3. String ops accept `Str` operands only unless the opcode explicitly casts.
4. Array ops require `Heap(Array)`.
5. Hash ops require `Heap(Hash)`.
6. Object property ops require `Heap(Object(_))`, `Heap(Mixed)`, or a dynamic
   receiver opcode that can validate at runtime.
7. Mixed ops require `Heap(Mixed)` or `Heap(Union)`.
8. Callable descriptor ops require `PhpType::Callable` metadata even when the
   storage type is `I64`.
9. Pointer ops require `PhpType::Pointer(_)` metadata.
10. Buffer ops require `Heap(Buffer(_))`, except `BufferGetResolved` and
    `BufferSetResolved`, whose first operand is the `I64` descriptor of a
    `BufferResolve`. Their optional immediate may only be `true`, meaning the
    optimizer proved the exact index nonnegative and below that descriptor's
    logical length.

### Ownership Rules

1. Every owned value is consumed exactly once on each reachable path.
2. `Release`, `Move`, and `Return` consume ownership.
3. Returning an owned value transfers ownership to the caller.
4. Returning a borrowed value requires an `Acquire` before `Return`.
5. `Borrow` must not outlive the source owner.
6. `Moved` values cannot be read.
7. `Persistent` values cannot be released.
8. CFG joins must merge ownership explicitly. If incoming ownership states do
   not match, the joined value is `MaybeOwned`.
9. `MaybeOwned` values must be resolved before unconditional cleanup.
10. Exception, early return, break, continue, fatal, and generator suspend paths
    must have balanced cleanup for values whose cleanup is still required.

### Effect Rules

1. Pure operations may not set hidden memory, output, diagnostic, allocation, or
   control-flow effects.
2. Operations with `output`, `may_warn`, `may_throw`, `may_fatal`, `writes_*`,
   `alloc_*`, or `refcount_op` are observable.
3. Passes cannot move `may_throw` or `may_fatal` operations across other
   observable operations unless they prove equivalent PHP behavior.
4. `alloc_concat` operations cannot cross statement-boundary concat resets.
5. `writes_global` invalidates assumptions about globals, statics, runtime
   global symbols, JSON error state, and include-once/function-variant state.
6. `writes_heap` invalidates reads of possibly aliasing arrays, hashes, objects,
   mixed cells, iterators, buffers, generators, fibers, and callable descriptors.

## Optimization Passes

After lowering and the one-shot module validation, EIR runs a fixed-point pass
driver (`src/ir_passes/driver.rs`) before codegen. The driver is where
IR-level transformations live — the rewrites the AST optimizer could not express
because they need value identity, basic blocks, or dominance.

A pass implements the `IrPass` trait: a stable `name()` and a
`run(&mut Function, &mut DataPool) -> bool` that mutates the function in place and
reports whether it changed anything. The `DataPool` is the module's shared
literal pool, threaded through so passes that materialize new constants (the
peephole string-literal fold interns the joined string) can do so; passes that
need no new literals ignore it. The driver runs the applicable registered passes
over each function-like body (functions, methods, closures, trampolines,
invokers) repeatedly until a full sweep reports no change, capped at a fixed
iteration budget. Candidate-driven passes can cheaply declare themselves
inapplicable to a function; skipped passes perform neither analysis nor the
debug-build post-pass validation. Passes that opt into `run_before_inlining` or
`run_after_fixed_point` run in separate preparation or finalization sweeps.

Preparation removes redundant method receiver roots before their lowering shape
is changed by inlining. `borrowed_receiver_roots` accepts only direct concrete
object parameter loads whose by-value frame binding is never written, aliased or
used as iterator storage. `receiver_local_roots` also admits an ordinary object
local with exactly one owned, matching-type store in the entry block, dominating
every read. Parameters, main, exception handlers, entry-block re-execution,
address escapes and every other operation naming that local fail this local-owner
proof. The acquired value must feed only its hidden root, ordinary method
receiver operands and the last operand of an `Op::ScalarParamGuard` whose override
table reads the receiver (`scalar_param_guard_reads_receiver`): that guard only
loads the receiver's class id on its cold path and never releases it. The pass removes that extra retain together
with its root store, publication and retirement, and forwards the method call to
the original frame-owner load. Eval-capable modules keep the original roots. The
parameter proof in `src/ir/parameter_roots.rs` is shared with caller-visible effect
summaries; remaining cleanup instructions keep their full effects.

The representation-changing pipeline runs to a **module-level fixed point**:
`optimize_module` runs preparation and partitions post-fixed-point passes out, then
`optimize_module_to_fixed_point` interleaves the cross-function
[small-function inliner](#small-function-inlining) with the remaining
per-function passes and repeats the round until neither layer changes anything
(capped by a separate module-iteration budget). Interleaving lets the two feed
each other — inlined bodies expose new constants and dead code for the
per-function passes, and the simplified functions expose new (smaller) inline
candidates. The first round reproduces the prior "inline once, then optimize"
behavior, so later rounds only optimize further and never change semantics.
After `optimize_module_to_fixed_point` returns, the partitioned ownership
finalizer runs on its own. See
[Fresh Mixed Assignment Transfer](#fresh-mixed-assignment-transfer).

In debug and test builds (`debug_assertions`), the driver re-validates the
function with `validate_function` after every pass that reports a change and
panics — naming the offending pass — if it produced malformed IR. One more
validation when the driver leaves a function (`validate_unreported_changes`)
covers a pass that changed the function without reporting it; that panic cannot
name a pass. A pass skipped by its
applicability predicate cannot mutate the function. The same builds panic if a
pass set fails to converge within the cap, which only happens for a
non-converging pass bug. Both guards compile out of `--release`, where hitting
the cap simply stops and proceeds with the current IR.

Mutating passes share the use-rewriting helper `replace_all_uses`
(`src/ir_passes/rewrite.rs`), which redirects every *use* of a value — across
instruction operands and all terminator slots — to a replacement, leaving
definitions (block parameters and instruction results) untouched.

One module step is not part of the driver's pass set:
`guard_array_operator_operands` (`src/ir_passes/array_operator_operands.rs`).
The pipeline calls it once per module after `optimize_module`, and also when
`--no-ir-opt` skips the driver, because it is a correctness step rather than an
optimization. A `+`, `-` or `*` on `Mixed` operands throws PHP's
`Unsupported operand types` when one side is an array. The step publishes a boxed
inner-arithmetic result that the frame releases after the operator as a
call-operand owner across it, so an unwinding `TypeError` releases it, and hands
a `?int` operand over with its runtime tag, so the message says `null` for a
null. Operators whose operands are proven numeric cannot throw and are left alone.

### Identity Arithmetic Folding

The identity arithmetic transform (`src/ir_passes/identity_arith.rs`) folds
algebraic identities on integer and float arithmetic/bitwise operations using
two dominance-safe, validator-clean rewrites:

- Fold-to-operand: when the result equals an existing operand `x` (`x + 0`,
  `x * 1`, `x | 0`, `x << 0`, `x & x`, `x / 1`, `x * 1.0`, …), the instruction is
  neutralized to `nop` and its result uses are redirected to `x`. `x` was already
  an operand, so it dominates every use.
- Fold-to-zero: when the result is the integer `0` (`x ^ x`, `x - x`, `x * 0`,
  `x & 0`, `x % 1`), the instruction is rewritten in place to `const_i64 0`,
  keeping the same result value id so no use-rewrite is needed.

Only PHP-equivalent identities are folded. Integer `x / 0` and `x % 0` are left
to trap at runtime, and float additive-zero and `x * 0.0` are excluded because
signed zero and `NaN` make them observable. Fold-to-operand chains within one
sweep (`a = x + 0; b = a * 1`) are resolved transitively so a neutralized,
dead value is never used as a replacement target.

### Peephole Patterns

The peephole transform (`src/ir_passes/peephole/`) applies local
rewrites to the shape of lowered EIR. Each pattern collects rewrite intents into
a shared accumulator (a fold-to-operand RAUW map, instructions to neutralize, and
`str_concat` instructions to convert to interned `const_str`), and a single apply
phase commits them, sharing `replace_all_uses`, `resolve_chains`, and
`neutralize_to_nop` with the identity pass.

- **Box/unbox cancellation** — `unbox(box(x)) → x`, only for scalar (`NonHeap`)
  payloads with matching ir/php type, so boxing a heap value (where unbox
  extracts a borrowed reference) is never folded.
- **Redundant `move`/`borrow`** — these pure forwarding ops fold to their operand
  only when the result shares the operand's ownership and type, so RAUW cannot
  shift cleanup responsibility. (Current lowering does not emit them; the rewrite
  keeps them correct if it ever does.)
- **Load/store forwarding and dead stores** — a per-block value-numbering tracks
  the value resident in each scalar (`NonHeap`) `PhpLocal`/`HiddenTemp`/
  `BorrowedTemp`/`NamedArgTemp` slot. A `load_local` of a slot with a known
  resident value folds to it; a `store_local` of the resident value is dropped.
  Any instruction naming the slot (unset, ref-cell promote/alias/release/store)
  invalidates it, and state resets at block boundaries — writes through aliases
  are never crossed. By-ref locals use ref cells, not plain load/store, so plain
  scalar slots are not aliased.
- **Paired acquire/release cancellation** — an `acquire` whose result is used
  exactly once, by its `release`, drops both. The single-use guard makes this
  refcount-neutral on every path regardless of distance between the two ops. An
  `acquire` carrying an immediate is a **lifetime pin** and is exempt: its result
  is deliberately never read, because the reference exists so the value survives
  an interval in which another owner may release it, and that raised refcount is
  exactly what the program observes.
- **String-literal concat folding** — `str_concat(const_str a, const_str b)`
  interns `a ++ b` into the data pool and becomes a single `const_str` marked
  `persistent` so cleanup never frees the literal. Nested concats converge across
  driver sweeps.

### Scalar Promotion Pass

After the peephole pass, `src/ir_passes/mem2reg.rs` promotes eligible scalar
PHP locals into SSA values. It replaces their loads and stores, and passes
loop-carried or joined values through block parameters and incoming branch
arguments. The eligibility and register-allocation boundaries are described in
[Scalar Local Promotion](#scalar-local-promotion).

### Immutable Integer-Local Loads

The immutable-local transform (`src/ir_passes/immutable_local_loads.rs`) refines
the effect of a concrete integer `load_local` from a frame read to `pure` only
when the slot cannot change for the lifetime of the function. It accepts two
closed-world cases:

- an unwritten, non-reference, non-variadic integer parameter, or the top-level
  `$argc` slot; and
- a concrete integer PHP local with exactly one store in the entry block, where
  that store dominates every load and the entry block has no predecessor.

Hidden temporaries, Mixed storage, reference cells, static locals, multiple or
non-entry stores, and any alias or otherwise unknown local-slot operation fail
closed. The pass changes only the load's effect metadata; its result value,
storage type, and ownership are unchanged. This gives CSE and LICM a sound way
to reuse or hoist integer reads that lowering represents through frame slots.

The analysis starts from effectful integer loads that could actually be refined.
Already-pure loads and functions without eligible loads return before dominance
analysis. The default issue-623 pipeline schedules this pass only for functions
that also contain boxed checked integer arithmetic, keeping unrelated functions
out of both the analysis and its debug-build validation.

### Checked Integer Sink Specialization

The checked integer sink transform (`src/ir_passes/checked_int_sink.rs`)
removes the transient Mixed allocation from checked integer add, subtract,
and multiply when the producer's complete use graph observes only a PHP
integer. It rewrites
`ichecked_add`/`ichecked_sub`/`ichecked_mul` to the corresponding
`ichecked_*_to_int` operation, changes the result to non-owning `I64`, redirects
integer casts to that value, and removes the now-redundant acquire/release
scaffolding.

The proof accepts explicit integer casts, stores into concrete integer locals or
integer ref cells, and unpinned acquire/release chains. A terminator use, output,
call, comparison, Mixed store, lifetime pin, or unknown opcode rejects the whole
candidate, preserving the original boxed result whenever overflow promotion can
still be observed. Before running the full use-graph proof, the driver requires
an integer cast/store whose value traces through transparent acquires to checked
arithmetic. The pass also returns before building its use graph when a function
contains no checked-arithmetic candidate.

A final phase (`src/ir_passes/checked_int_sink/bound_comparisons.rs`) rewrites
`php_rel_cmp(L, ichecked_sub(X, c)) Slt` (or the mirrored `Sgt` with the bound on
the left) to `icmp` against a cast-mode `ichecked_sub_to_int` when `L` is an
integer, `c` is a literal in `1..=1024` and every other use of the bound is a
release. PHP evaluates an overflowing `X - c` as `(double)X - (double)c`, which for
such `c` rounds to exactly -2^63, and the cast mode converts that to
`PHP_INT_MIN`; `L < PHP_INT_MIN` and PHP's `(double)L < -2^63` are both false for
every integer. A non-strict comparison is left alone: `(double)L <= -2^63` holds
for every `L` within 512 of `PHP_INT_MIN`.

Codegen keeps the in-range path in scalar registers. On signed overflow it
recomputes the operation as a double and applies the shared PHP float-to-int
conversion, so removing the box does not change PHP's overflow semantics. The
typed opcode is implemented for macOS AArch64, Linux AArch64, and Linux x86_64.
`FreshMixedTransfer` runs only after this specialization has finished, so a later
ownership rewrite cannot hand the sink a new integer-only use graph. See
[Fresh Mixed Assignment Transfer](#fresh-mixed-assignment-transfer).

### Scalar Buffer Element Increments

`++` and `--` of one element of a scalar `buffer<T>` (an integer width, `float` or `f32`) lower
in `src/ir_lower/stmt/buffer_element_updates.rs` to a typed `buffer_get`, one step and a typed
`buffer_set`, in both IR modes. The parser writes a statement update as
`$b[$k] = (new = ++(old = $b[$k]))` and an expression update as
`old = $b[$k]; new = old + 1; $b[$k] = new` over generated locals; lowered generically, the
working local is `mixed` because an int `++` may promote to float, so each update boxed its
seed, ran `str_inc_dec` and copied the result with `mixed_clone` (or boxed `new` through
`ichecked_add`).

An int element steps with `ichecked_add_to_int`/`ichecked_sub_to_int` and the `true` cast
immediate: in range it is one flag-setting add, and on overflow it recomputes the double and
applies the shared PHP float-to-int conversion, which is what `buffer_set` stored from the boxed
float before. A float element uses `fadd`/`fsub` with `1.0`. The statement paths decide from the
loaded handle or the receiver's property type, the same facts that select `buffer_set`; the
expression path decides at the element read, after the prelude has stabilized the receiver and
the key, from the type `load_local` will give the receiver (a nullable receiver keeps the generic
path), then reads and steps the element where the prelude did, before the write loads its handle
or receiver, so user code run by the read is seen by the write as before. The key, the receiver
lease, the bounds and freed-buffer checks and the width conversion of the store are the ordinary
write path's. Only the value of a prefix expression on an int element stays a checked `mixed`
(`ichecked_add`, emitted after the store), because PHP's prefix value is the promoted float past
the integer range; the store beside it is still typed. Loops of such updates now pass the
`buffer_access` allowlist, so their handle resolution is hoisted like any other buffer loop.

### Builtin Result Sinks and Hoists

After checked integer sink specialization the driver registers a family of small
passes, each bound to one builtin call shape. They cover a call whose heap result
(a string or an array) is never observed as a value: the program only takes its
length or count, or every input is known at compile time. A sink retargets the
call to an allocation-free runtime operation or folds it to a constant; a hoist
moves it out of a loop. The cast-observed sinks, the other length and count sinks
and the loop-invariant array caches of the same family are described in
[the optimizer](the-optimizer.md#eir-cast-observed-integer-sinks). The sixteen
passes below share these rules:

- **Candidate-driven.** Every pass overrides `is_applicable` with one scan of the
  instruction table for its builtin, or for a `str_len` / `count` observer, so a
  function without a candidate pays for neither the analysis nor the debug-build
  validation.
- **Typed targets.** A builtin is recognized by the `RuntimeFnId` of a direct or
  profiled `runtime_call` and by its exact operand count. `token_get_all()` is an
  ordinary `call` and is matched by its function name.
- **Sole observer.** A sink scans the uses of the produced value. Apart from the
  one observer (`str_len`, `count`, or a cast) only `release` and temporary-slot
  scaffolding may use it. An output, a store to a PHP local, a second observer or
  any other instruction keeps the original call.
- **Compile-time strings.** A *string literal* is a `const_str`, optionally
  behind one `acquire`. A *literal local* is a `load_local` of a slot that has
  exactly one `store_local`, in the entry block, of a string literal, and that no
  other instruction names except `load_local` and `release_local_slot`; a second
  store, an `unset_local` or a reference-cell promotion fails the proof. An
  *immutable literal* is either of the two (`const_local_string` in
  `src/ir_passes/string_len_sink.rs`). Folds that depend on character positions
  also require ASCII operands and a literal `UTF-8` encoding (compared without
  regard to ASCII case), so a character offset equals a byte offset.
- **Representation preserved.** Length and count results are raw `int` values
  (`I64`, `NonHeap`). A fold of a builtin declared `int|false` becomes a
  `mixed_box` of a new `const_i64`, so its consumers keep reading a boxed
  `Mixed`, and the case that would yield `false` is left to the runtime call. A
  sink that retargets a call keeps the original operands, so argument coercion
  and diagnostics stay at the original point.
- **In-place edits.** Retired instructions become `nop`, and a `load_local` that
  a fold leaves without users is neutralized with them.
- **Hoists.** The three hoists skip functions with exception handlers,
  generators, fiber wrappers and dynamic `eval`, need a loop preheader and visit
  loops innermost first. `HashAlgosCountHoist` and `TokenGetAllCountHoist` move an
  allocation, so they also require a function with no other user-function call,
  no method, extern, language-construct or eval call, and no memory-statistics
  builtin (`MemoryGetUsage`, `MemoryGetPeakUsage`, `MemoryResetPeakUsage`,
  `MemoryGetAllocations`, `MemoryGetFrees`). Each of the two moves one range per
  run and leaves further candidates to later driver sweeps.

The table lists the passes in registration order. All source files are under
`src/ir_passes/`.

| Pass | Source | Matches | Becomes |
|---|---|---|---|
| `MbCatalogCountSink` | `mb_catalog_count_sink.rs` | `count(mb_encoding_aliases($e))` and `count(mb_list_encodings())`, where the array is used only by that one-operand `count` and by `release` and `store_local` instructions | The `count` call is retargeted to `MbEncodingAliasesCount` (keeping the encoding operand) or `MbListEncodingsCount` and returns a raw `int`; the array-producing call, the releases and the stores are retired |
| `MbDetectOrderSingleSink` | `mb_detect_order_single_sink.rs` | `mb_detect_order(["UTF-8"])`: the argument is an `array_new` with exactly one `array_push` of a `const_str` equal to `UTF-8` without regard to ASCII case. The array, its acquired copy and its owned exception guard token have no user besides the push, the call, the guard/unguard pair and releases, and the construction, the guard pair and the releases sit in the call's block. The call result is used only by releases and by at most one `(int)` cast | The call is retargeted to `MbDetectOrderSingle` with the literal as its only operand; the array construction, the guard pair and the releases are retired. With the cast present, the call returns a raw `int` that replaces the cast result |
| `GzLiteralRoundtripLenSink` | `gz_literal_roundtrip_len_sink.rs` | `str_len` of the string `cast` of a one-argument `gzuncompress()` / `gzinflate()` whose operand loads a local stored exactly once, in the entry block, from a one-argument `gzcompress()` / `gzdeflate()` of a string literal. The decompressed value and its cast are used only by each other, that `str_len` and releases | The `str_len` becomes a `const_i64` holding the literal's byte length; the decompression call, the cast and the releases are retired. The compressed local keeps its producer and its slot. A second argument (`max_length`, a level) keeps the calls |
| `GzLenHoist` | `gz_len_hoist.rs` | In a loop, `strlen(gzcompress($s))` or `strlen(gzdeflate($s))` with one or two operands, where `$s` is a string PHP local with a single entry-block store and otherwise only loads and scope cleanup. A level operand must be defined outside the loop and be a `const_i64` in `-1..=9`. Inside the loop the compressed string is used only by the call's `str_len` and by exactly one `release` | The subject load, the call, the `str_len` and the release move together to the loop preheader |
| `HashAlgosCountHoist` | `hash_algos_count_hoist.rs` | In a loop, `count(hash_algos())` where the contiguous run from the call through the count and its trailing cleanup holds only temporary-slot staging and cleanup, and no instruction outside the run names its temporary slots | The whole run moves to the loop preheader |
| `HashConstSink` | `hash_const_sink.rs` | `hash("sha256", $data)` with two operands and `hash_hmac("sha256", $data, $key)` with three: the algorithm is a string literal equal to `sha256` without regard to ASCII case, and the data and the key are immutable literals | The call becomes a persistent `const_str` holding the lowercase hexadecimal digest, interned in the data pool. Other algorithms, other operand counts and dynamic inputs keep the call |
| `IconvMimeLiteralSink` | `iconv_mime_literal_sink.rs` | (1) `str_len` of the string `cast` of `iconv_mime_decode($s, 0, "UTF-8")`, where `$s` is an immutable literal holding exactly one RFC 2047 `=?UTF-8?B?...?=` word whose base64 payload decodes to valid UTF-8; the call result is used only by casts and releases, the cast only by `str_len` and releases. (2) `count(iconv_mime_decode_headers($h, 0, "UTF-8"))`, where `$h` is an immutable literal with no CR or LF and a nonempty name of ASCII letters, digits and `-` before its first `:` | (1) The `str_len` becomes a `const_i64` holding the decoded byte length. (2) The `count` becomes `const_i64 1`. In both cases the call, its releases and its temporary argument slots are retired, and in case (1) the cast as well |
| `IconvPositionConstSink` | `iconv_position_const_sink.rs` | `iconv_strpos($h, $n, 0, "UTF-8")` and `iconv_strrpos($h, $n, "UTF-8")`: the haystack and the nonempty needle are immutable ASCII literals, the `iconv_strpos()` offset is a literal `0`, and the needle occurs in the haystack | The call becomes a `mixed_box` of a new `const_i64` position. A miss, a nonzero offset, an empty needle, non-ASCII text and other encodings keep the call |
| `MbParseStrLiteralSink` | `mb_parse_str_literal_sink.rs` | `mb_parse_str("k=v&...", $out)`: the query is a string literal of `&`-separated `key=value` pairs with unique, nonempty keys made of ASCII letters, digits, `_`, `.` and `-` (a value may also contain spaces). `$out` is a reference cell whose only other instructions are its promotion, its scope cleanup and `load_ref_cell` reads in the call's block; every such read feeds only generic `Mixed` array reads with a literal key present in the query, and at least one exists | Each array read becomes a `mixed_box` of the parsed value: a persistent `const_str`, or a `const_i64` when the value is a canonical decimal integer and the read is used only by `Mixed` `+`, `-`, `*` and releases. The call becomes `const_bool true`; the query's guard and acquire scaffolding, the dead cell loads and the promotions are retired |
| `MbStrlenConstLocalSink` | `mb_strlen_const_local_sink.rs` | A call with a literal `UTF-8` encoding whose subject is a literal local, to one of: `MbStrlen` (valid UTF-8 subject), `MbStrwidth` (ASCII subject), `MbCheckEncoding`, `MbSubstrCount` (ASCII subject, nonempty ASCII string-literal needle), `MbStrSplitCount` (ASCII subject, positive `const_i64` chunk length), `MbStrposInt` / `MbStriposInt` (ASCII subject, nonempty ASCII string-literal needle, `const_i64` offset within `0..=length`), `MbStrrposInt` / `MbStrriposInt` (the same with offset `0`) | A `const_i64`: the code point count, the byte width, `1` or `0`, the non-overlapping occurrence count, `ceil(length / chunk)`, or the match position (`0` on a miss) |
| `OpensslCbcLenSink` | `openssl_cbc_len_sink.rs` | `str_len` of the string `cast` of a five-operand `openssl_encrypt()` or `openssl_decrypt()`: the cipher is an immutable literal naming `aes-128-cbc`, `aes-192-cbc` or `aes-256-cbc`, the options operand is a literal `0`, and the IV is an immutable 16-byte literal. For encryption the plaintext is an immutable literal. For decryption the ciphertext loads a local stored once, in the entry block, from such an `openssl_encrypt()` with the same cipher, key and IV. The call result is used only by casts and releases, the cast only by `str_len` and releases | The `str_len` becomes a `const_i64`: for encryption the base64 length `4 * ceil(padded / 3)` of the PKCS#7-padded ciphertext, with `padded = (length / 16 + 1) * 16`; for decryption the plaintext length. The call, the cast, the releases and the call's temporary argument slots are retired |
| `OpensslCipherIvLengthConstSink` | `openssl_cipher_iv_length_const_sink.rs` | `openssl_cipher_iv_length("name")` with a string-literal operand whose ASCII-lowercased name is in the pass's pinned table of 135 OpenSSL default-provider cipher names | The call becomes a `mixed_box` of a new `const_i64`. A name outside the table and a dynamic name keep the call, which preserves PHP's `false` and alias behavior |
| `MbNumericentityLenSink` | `mb_numericentity_len_sink.rs` | `strlen(mb_encode_numericentity(...))` and `strlen(mb_decode_numericentity(...))` with three operands, where the string is used only by that `str_len` and releases | The call is retargeted to `MbEncodeNumericentityLen` or `MbDecodeNumericentityLen` with the same operands and returns a raw `int` that replaces the `str_len` result |
| `MbStrimwidthLenSink` | `mb_strimwidth_len_sink.rs` | `strlen(mb_strimwidth(...))` with five operands and `strlen(mb_regex_set_options($o))` with one, under the same sole-observer rule | The call is retargeted to `MbStrimwidthLen` or `MbRegexSetOptionsLen` with the same operands and returns a raw `int` that replaces the `str_len` result |
| `TokenGetAllCountHoist` | `token_get_all_count_hoist.rs` | In a loop, `count(token_get_all($src, 0))`: the flags operand is a literal `0`, and the source is an immutable literal of at most 1 MiB that the compiler's own lexer and parser accept, which proves the call cannot throw `ParseError`. The contiguous run (argument staging that starts with `push_call_operand_owner`, the call, the count, the cleanup) holds nothing else, and no instruction outside the run names its temporary slots | The whole run moves to the loop preheader |
| `MbStrstrLenConstSink` | `mb_strstr_len_const_sink.rs` | A four-operand `MbStrstrLen`, `MbStristrLen`, `MbStrrchrLen` or `MbStrrichrLen` call, the length forms that `strstr_len_sink` produces for `strlen(mb_strstr(...))` and its siblings: the haystack and the needle are immutable ASCII literals, the before-needle flag is a `const_bool`, and the encoding is a literal `UTF-8`. The two reverse searches fold only with the flag `false` and a nonempty needle | A `const_i64` holding the byte length of the part the search returns, `0` when the needle is absent |

### Bounded Mixed Counters

`src/ir_passes/bounded_mixed_counter.rs` considers ordinary Mixed locals updated
by increment/decrement or by a constant compound step (`$i += c`, `$i -= c`), and
seeded with concrete PHP integers, or with checked or mixed `+`, `-`, `*` of raw
integers and of the counters proven with them (`$j = $i + 1`). Private slots in the
executable main frame take part in the same proof; a runtime `include` (which hands
the frame to evaluated code) or dynamic `eval` keeps main's counters boxed. A seed
producer becomes the matching `ichecked_*_to_int` on the
trial and, like an update, must be rewritten to unchecked arithmetic. A comparison
of a counter with a checked `+`/`-` of raw integers (`$i < $n - 1`) stays a
`php_rel_cmp`, since the bound may be an overflowed float; IntegerRange bounds the
counter through it only on the outcome the overflow direction cannot produce. A complete
storage/use scan excludes aliases, other types, pointer escapes, parameters,
static/global storage, eval, suspension and exceptional CFGs. Direct-call
consumers are accepted only at physical, by-value `mixed` parameter positions
recorded from the module before function optimization. The snapshot uses the
backend's PHP canonical name keys and first-match priority (free functions before
closures), retaining an ineligible first target instead of selecting a later one.
Call targets, signatures,
closure eligibility and return representations remain unchanged.

The pass scalarizes a private trial function, removes transparent numeric owner
copies with the shared rewrite helpers, and requires successful SSA promotion.
The existing integer-range analysis must rewrite every new checked update to an
unchecked integer operation before the trial can replace the original function.
Strict integer bounds can establish that the update fits even at a runtime limit
of PHP_INT_MAX or PHP_INT_MIN. An inclusive bound, an unrelated loop condition,
a late type change or a missing proof keeps the boxed path and PHP float promotion.
The analysis is capped at 16 candidate locals in functions of at most 4096
instructions. It runs only with IR optimization enabled and uses the existing
scalar and call-argument backends for every supported target.

### Guarded Loop Counter Versions

`loop_counter_versioning` follows the static bounded-counter proof. For a small
innermost loop with an entry-tested counter and a stable integer or Mixed bound,
it guards the seed and bound tags, plus inclusive integer extrema, before entering
a private integer copy. The original boxed loop remains the fallback; each fast
entry unboxes the guarded integer payloads without PHP cast effects, and each fast
exit publishes the exact final counter to the original slot. Post-test loops and
conditions computed outside the header cannot justify unchecked counter updates.
Committed copies accept only consumers whose existing opcode handles raw integers;
coercing stores and operations requiring a boxed input retain the generic loop.
Cast targets must be scalar, and ordering partners must preserve PHP numeric or
boxed comparison rules; boolean/null ordering partners retain the generic loop.
Strict identity with raw pointer, buffer or packed partners also keeps its original
boxed counter input, preserving the runtime boxing semantics.
Loose equality with external Mixed-representation partners keeps a boxed counter
so objects still use PHP's complete comparison rules.
The broader value-only inventory remains available to discarded storage trials,
whose later AST lowering rebuilds representation conversions.
Comparison partner rules also constrain those trials: relowering a numeric binding
can otherwise change PHP coercion or identity dispatch before IR optimization runs.

A preceding seed guard can skip a dead-at-exit loop when a checked directional
seed overflow makes its first comparison false. This also requires an innermost
loop, so one header comparison cannot authorize repeated nested updates. All eligible
seed guards are exhausted before the separate loop-copy budget is spent. Integer
and boolean preheader constants and retired bookkeeping are accepted only when the resulting
CFG still validates. Both
rewrites operate on EIR and preserve the original AST binding decisions and
source metadata. See [the optimizer](the-optimizer.md) for the complete eligibility
and code-growth limits.

### Raw promotable loops

`raw_promotable_loop` runs after guarded counter versioning. It matches an innermost
straight-line loop whose mixed locals are updated only by add, subtract, multiply, or a
unit increment, and whose header compares two integer-compatible values. The header test
is a PHP relational compare, or an integer compare when an earlier pass already proved the
counter in range. Such a counter is an integer header parameter: the copy keeps it in its
own slot and recomputes the pure integer arithmetic that feeds the back edge. The other
side of an update may be an overflow-checked integer temporary such as `$i * $i`, which
gets its own overflow test. The header test may also be `==` or `!=`, and one side of it may be
a bound the header recomputes (`$i < 5 + $n`), tested for overflow on every iteration. A
counter kept in an `I64` local is stored to that same local, which covers top-level code.
A header parameter read after the loop becomes a parameter of the exit block, filled by
the mixed header and by every exit of the copy. When every
carried seed and mixed bound is a PHP int at entry, the fast copy keeps those values in
raw `I64` slots. Each update is a wrapping integer operation plus `IOverflows` while both
operands are still integers. A fitting result stays on that copy. Signed overflow converts
the original operands to `f64` and keeps that local as a raw float; other locals stay
integers until they overflow. Later iterations of a promoted local use float arithmetic,
including a float/integer pair, and never return the value to an integer. The original
mixed loop remains for a seed that is not an int. Each representation is boxed once, at
its own exit. A call, extra store, or non-straight body leaves the loop unchanged.
Every update must read its own local (`$x = $x + $y`, not `$x = $y + $z`), which is what
makes a promoted local stay a float, and a local joins the float set only on the edge where
its own update stored a float. The fast copy reloads a carried local where the update runs,
so a read that the mixed loop takes on the other side of that local's store, as in
`$sum + $i++`, also leaves the loop unchanged. So does a loop with more than four updated
locals, because the copy needs one block chain per reachable set of promoted locals.
Codegen fuses each integer overflow test into the following branch when the result has a
register or a flag-preserving stack slot, so the integer path is one flag-setting
arithmetic instruction and one not-taken branch per update.


### Lazy boxed accumulators

`lazy_boxed_accumulator` runs once after the function passes converged, so
`raw_promotable_loop` gets every straight-line loop first. It covers the loops that pass
leaves alone: bodies with array reads, calls, branches, `break`, nested loops, and
any number of accumulators. It does not copy the loop. A mixed local gets two raw
companions for the whole function, an `I64` value and a tag. The tag is RAW when the
companion holds the value and the mixed slot holds a stale but valid int box, and BOXED
when the mixed slot holds the value. A function starts BOXED.

A modeled update (`$s += x`, `-=`, `*=`, `++`, `--`) takes the fast path when the local and
`x` are ints and the wrapping operation plus `IOverflows` does not overflow: it stores the
companion and sets RAW. A modeled compare of a RAW local with an int is an `ICmp`. In
every other case the code syncs and runs the original instructions on a fresh load, so
float promotion, warnings, and errors come from the unchanged mixed code. A sync boxes the
companion into the slot when the tag is RAW. One sits right before every other
instruction that names the slot, such as a read, a plain store, or an unset. A
by-reference argument is such a read, so the slot is current while the callee runs.
Nothing is needed at function exit, because in RAW state the slot still owns a box the
epilogue releases.

A local is rewritten only when one of its updates sits in a loop that contains no sync for
it. A local read on every iteration would be boxed again each time, so it stays mixed.
A function that runs literal `eval` code is skipped, because the fragment reads locals by
name and no instruction would trigger the sync.

Both loop passes defer to codegen's frame-local numeric cells. That proof needs a read
and its user in one block, and both rewrites split blocks, so a rewrite could send
another local back to heap boxes. Each rewrite is therefore tried on a copy of the
function, and `stack_numeric::FrameCells` is compared before and after, with the
ownership finalizer applied to both. The lazy pass reloads a boxed slot in the block
that unboxes its integer payload, keeping each borrowed numeric-cell read beside its
consumer. Numeric buffer sums, overflow fallback and repeated packed-field loop seeds
can therefore keep frame cells while retaining the lazy integer fast path. A proven
numeric slot is still eligible for a companion, including loops with five or more
accumulators. The loop copy may replace the cells of the mixed
loop it keeps as a fallback, and the cell of an updated local that no other loop names.
Any other lost cell rejects that rewrite.

Numeric slot safety and the selected storage of its writers are separate proofs.
After frame layout assigns producer and scalar-seed cells, codegen checks every
store to each proven numeric slot. When all writers use that selected frame
storage, retiring the slot only clears its pointer, regardless of the number of
cells in the function. This avoids repeated runtime cleanup calls in loops with
several accumulators. A writer without selected frame storage retains the normal
numeric cleanup path, including heap decref.
Process-entry initialization also revokes this EIR-only proof when it publishes
a heap box for `$argc` or `$argv`, so their first explicit overwrite still
releases the implicit owner. Unrelated numeric slots retain direct retirement.

### Typed-Array Count Hoisting

`CountHoist` (`src/ir_passes/count_hoist.rs`) runs after canonical loop
optimization and moves a `count()` out of a loop condition when the loop cannot
change what it counts. It looks only at the loop header, for a one-argument
`Count` runtime call whose operand is a `load_local`. The slot must be an
ordinary PHP local of array or associative-array type, the only instruction in
the loop's blocks that names it must be `load_local`, and every use of those
loads inside the loop must be a read-only container operation with the load as
its container operand: a one-argument `count`, `array_len` / `hash_len`,
`array_get` / `hash_get` and their silent forms, `array_get_unchecked`,
`array_isset` / `hash_isset`, or `array_key_exists`. A store, an append, a call
that receives the array, an unset or a reference operation in the loop keeps the
count in the header. So does a function with exception handlers, a generator, a
fiber wrapper, dynamic `eval` or a runtime include.

The receiver load and the count move together to the loop's preheader, innermost
loops first; a loop without a preheader is left alone. Both instructions are
marked with the `count_hoist` pass origin. The two passes that follow accept a
loop bound only when it carries that origin.

### Unchecked Typed-Array Reads

`ArrayGetBounds` (`src/ir_passes/array_get_bounds.rs`) runs right after count
hoisting. It rewrites the element read of
`while ($i < count($data)) { ... $data[$i] ... }` to `array_get_unchecked` when
the loop condition and the array's construction prove that the index is in
range. Three proofs must hold:

- **Bound.** The loop header ends in a `cond_br` whose taken edge stays in the
  loop and whose condition is an `icmp` or `php_rel_cmp` with the strict `Slt`
  predicate. The left operand is a header block parameter with `I64` storage and
  PHP `int` type. The right operand is a `count` hoisted by `CountHoist`, defined
  in the preheader or the header, over a slot that passes the loop-invariance
  proof of count hoisting.
- **Induction.** The preheader passes a `const_i64` of zero or more for that
  parameter, the loop has a single latch, and the latch passes an `iadd` or
  `ichecked_add` of the parameter and a positive constant, or a `str_inc_dec`
  increment of the parameter.
- **Receiver.** The slot is a non-parameter PHP local with array storage whose
  element type is `int` or still empty. Every instruction naming it is a
  `load_local`, a `release_local_slot`, or a `store_local` whose value traces
  through ownership wrappers (`acquire`, `borrow`, `move`, `ensure_owned`) to an
  `array_new` of such a type or to a load of the same slot. Every use of a load
  is a count, a length, an element read, an `array_isset` / `array_key_exists`,
  an `array_sum_int`, an `array_push_reserved`, or an `array_push` of an
  `int`-typed value. A load that reaches a terminator or any other instruction is
  an alias outside the proof.

A read qualifies when it is an `array_get` in a non-header block of that loop,
indexes a load of the bound slot typed `array<int>` with the header parameter
itself, and has a result used only by casts to `int`. The pass changes the
opcode, retypes the result to a raw `int` (`I64`, `NonHeap`), redirects the
casts' results to the read and retires the casts: they are the null-as-zero
narrowing of the guarded read's `TaggedScalar` result, which the bounds proof
makes redundant.

An inclusive bound (`$i <= count($data)`) can read one past the end, so it keeps
the guarded `array_get` and its undefined-key warning. A negative seed, a
negative step, an index other than the header parameter, a consumer that is not
an `int` cast, a parameter or `Mixed` receiver, and a receiver that is stored or
appended to inside the loop keep it as well, and so does every function with
exception handlers, a generator, a fiber wrapper, dynamic `eval` or a runtime
include. The lowering of the unchecked op is described in
[the codegen](the-codegen.md#unchecked-typed-array-reads).

### Typed-Array Reduction Loops

`ArraySumLoop` (`src/ir_passes/array_sum_loop.rs`) runs after integer range
analysis and replaces the whole loop
`while ($i < count($data)) { $sum += $data[$i]; $i += 1; }` with one
`array_sum_int` instruction, which lowers to the `__rt_array_sum_int` helper.
It reuses the bound and receiver proofs of
[unchecked typed-array reads](#unchecked-typed-array-reads), with a hoisted
`count` that sits in the preheader, and adds its own:

- The loop has exactly two blocks, the header and one body block. The header's
  exit edge passes no arguments and the exit block takes no parameters.
- The induction starts at a `const_i64` of zero or more and its single latch is
  an `iadd` of the header parameter and the constant `1`.
- The body holds only the reduction scaffold: the receiver load, one
  `array_get_unchecked` of it at the header parameter, the accumulator load, one
  `mixed_numeric_binop` add of those two values, an optional `mixed_clone` of
  the sum, one `acquire`, one `release_local_slot` and one `store_local` of the
  accumulator slot, releases of the sum or its clone, and the latch `iadd`.
  `nop` and `concat_reset` are ignored; any other instruction rejects the loop.
- The accumulator is a non-parameter PHP local with `Mixed` storage, and
  `numeric_domain::inputs` proves that the sum's value graph holds only PHP
  integers and floats.
- The receiver load feeds only the read, and the read and the accumulator load
  feed only the add.
- The induction value has no use outside the loop, because the helper does not
  return it.

Since the body must already contain `array_get_unchecked`, the rewrite only
fires on a loop that `ArrayGetBounds` has proven. The pass appends to the
preheader a load of the accumulator, `array_sum_int(array, start, count, seed)`
with an owned `Mixed` result, and a `release_local_slot` and `store_local` that
publish the result to the accumulator slot, then retargets the preheader's
branch to the loop exit. The loop blocks become unreachable and
[branch simplification](#branch-simplification) neutralizes them. The helper
adds left to right from the seed with PHP's integer-to-float promotion, so an
overflowing sum, a float seed, an empty range (the seed is kept) and a nonzero
start index give the same value and type as the loop. Its lowering is described
in [the codegen](the-codegen.md#typed-array-reduction-helper).

A step other than `1`, an induction value read after the loop, an extra body
instruction and a non-numeric accumulator keep the boxed loop, and so does every
function with exception handlers, a generator, a fiber wrapper, dynamic `eval`
or a runtime include.

### Reserved Fill Loops

`ArrayFillLoop` (`src/ir_passes/array_fill_loop.rs`) runs after the reduction
rewrite. For a fill loop with a constant trip count,
`while ($i < N) { $data[] = <int expression>; $i += 1; }`, it sizes the array's
`array_new` to the final element count and rewrites the append to
`array_push_reserved`. The conditions are:

- The loop is not nested in another loop and has exactly two blocks. Its header
  compares a block parameter with a `const_i64` bound of zero or more, through
  `icmp` or `php_rel_cmp` with `Slt`; the exit edge passes no arguments and the
  exit block takes no parameters. The induction is the unit induction of the
  reduction rewrite: a constant start of zero or more and a single latch `iadd`
  by `1`, with no use of the induction value outside the loop.
- The body contains exactly one load of an array-typed PHP local. That slot
  passes the receiver proof of
  [unchecked typed-array reads](#unchecked-typed-array-reads), has exactly one
  `store_local` in the function, whose value traces through ownership wrappers
  to an `array_new`, and the block of that store dominates the loop preheader.
- The body contains exactly one `array_push`, its receiver is that load, and it
  is the only `array_push` on a load of the slot in the whole function.
- The pushed value has PHP type `int`, and the body holds nothing that can
  throw, warn or promote: `const_i64`, loads of the array slot or of
  `int`-typed locals, `ismod` by a nonzero constant, `ibit_and` / `ibit_or` /
  `ibit_xor`, `ishl` / `ishr_a` by a constant in `0..=63`, and `iadd` / `isub` /
  `imul` only when integer range analysis rewrote them from checked arithmetic
  (or for the latch itself). `nop` and `concat_reset` are ignored; any other instruction rejects
  the loop, so preallocating cannot move an observable failure.
- The capacity `N - start` is between `0` and `i32::MAX`.

The pass then sets the `array_new` capacity immediate to that count, types the
new array as `array<int>`, and changes the append to `array_push_reserved`,
which stores one integer and advances the length without a copy-on-write check,
growth, metadata checks or a writeback to the source local (see
[the codegen](the-codegen.md#reserved-typed-array-append)). A runtime bound, an
induction value observed after the loop and an earlier append to the same array
keep the checked `array_push` and the original capacity, as does every function
with exception handlers, a generator, a fiber wrapper, dynamic `eval` or a
runtime include.

### Boxed Numeric Chain Fusion

`src/ir_passes/checked_numeric_chain.rs` fuses compatible checked arithmetic
chains that are consumed only as integers, avoiding intermediate Mixed boxes.
It runs after checked integer sink specialization and before constant folding.
Private index locals can connect a chain to its final integer casts when every
rewritten read has the same unique reaching writer. An intervening store or
retirement rejects that rewrite. Float promotion remains part of the complete
chain through the final cast; a generic loop copy retains any boxed storage and
cleanup that it still uses.

### Constant Folding

The constant folding transform (`src/ir_passes/const_fold.rs`) folds operations
whose operands are all compile-time constants into a single `const_*`
instruction, rewriting the instruction in place and keeping its result value id
(no use-rewrite needed). A single forward scan over the instruction table tracks
the constant carried by each value — constants in SSA are program-wide, so one
sweep discovers constant operands and collapses chains like `(2 + 3) * 4` at
once. It folds integer `iadd`/`isub`/`imul`, bitwise `and`/`or`/`xor`, in-range
(`0..=63`) `ishl`/`ishr_a`, unary `ineg`/`ibit_not`, float
`fadd`/`fsub`/`fmul`/`fneg`, signed `icmp`, and the `is_null`/`is_truthy`
predicates.

Each fold reproduces exactly what the op's lowering computes at runtime, so the
compiled result is unchanged: integers wrap at 64 bits (matching native
`add`/`sub`/`mul`), shifts fold only for in-range counts, and floats use exact
IEEE-754. The trapping integer division/modulo, float division (PHP's
`DivisionByZeroError` versus IEEE infinity), and `NaN`-sensitive `fcmp` are left
unfolded, the same conservatism as identity arithmetic.

Propagation through local slots is realized by composition with the peephole's
scalar load/store value-numbering, which forwards a constant stored to a local
onto its later `load_local` uses; this pass then folds the resulting
constant-operand operation. Together, under the fixed-point driver, they form
per-block constant propagation over EIR value ids and local slots. Constants
surfaced by identity arithmetic feed it too (`$argc * 0` → `const_i64 0` →
downstream folds), and dead constant producers are cleaned up by dead
instruction elimination.

### Common Subexpression Elimination

The common subexpression elimination transform (`src/ir_passes/cse.rs`)
removes a pure computation whose identical predecessor already dominates it,
redirecting the redundant result to the earlier value (RAUW) and neutralizing
it to `nop`. It
covers per-block and cross-block redundancy in one dominator-tree value-numbering
traversal: a scoped hash table maps each pure instruction's key
`(op, result type, immediate, canonicalized operands)` to the value that first
computed it. Because blocks are visited in dominator-tree preorder, the table
holds exactly the definitions that dominate the current block — its own earlier
instructions plus those of dominating blocks — so a match is always a dominating
value, making the redirect dominance-safe. Entries a block inserts are removed
when its whole subtree is done.

Only **pure** (`Effects::PURE`) instructions that have at least one operand and
whose result is `NonHeap` or `Persistent` are eligible: purity makes the value a
function of its operands alone (no memory/state dependence, no fault), and the
ownership restriction keeps the rewrite refcount-neutral — the same value class
dead-instruction elimination is allowed to drop. Since SSA operands are
equal-by-value, identical pure ops on identical operand values compute identical
results. Nullary constant and address materializations (`const_*`, `data_addr`)
are deliberately not deduplicated: they are cheaper to rematerialize at each use
than to keep live across the span, so CSE only targets computations.
Functions with exception handlers are skipped: their handler blocks are reachable
through implicit edges absent from the terminator graph, so a terminator-graph
dominator can be bypassed at runtime by a throw, which would make a cross-block
redirect unsound — the same restriction branch simplification uses. CSE uses the
[Dominance Analysis](#dominance-analysis) and shares
`cfg::has_exception_handlers` with branch simplification.

### Loop-Invariant Code Motion

The loop-invariant code motion transform (`src/ir_passes/licm.rs`) moves a pure
computation whose operands do not change across a loop out of the loop body into
the loop preheader, so it runs once instead of per iteration. It builds the
[loop forest](#loop-analysis) on the [dominator tree](#dominance-analysis), then
for each loop grows the invariant set to a fixed point: an instruction is
invariant when each operand is defined by another instruction being hoisted from
the same loop or has a definition that dominates the preheader.

Only **pure** (`Effects::PURE`) instructions with a `NonHeap`/`Persistent` result
are eligible. Purity means the value depends only
on the operands and the op neither reads mutable state nor faults, so evaluating
it once in the preheader, unconditionally even when its original block ran only on
some iterations, is safe (no speculation hazard); the ownership bound keeps the
move refcount-neutral. Standalone nullary constant/address materializations move
only from blocks that dominate every loop latch, including mandatory bounds and
steps consumed by varying comparisons and updates. Conditional materializations
stay near their uses to avoid inflating loop live sets and zero-trip entry work;
dependencies of an otherwise invariant computation still accompany that computation.
This profitability restriction does not apply to proven-immutable local loads.
Hoisted instructions follow dependency order rather than instruction table IDs,
which can differ after CFG rewrites. Loops are processed innermost-first with
moves applied immediately, so a value invariant
in several nested loops reaches the outermost preheader in one run. Instructions
are relocated between blocks' instruction lists and their result `ValueDef`s
(block + index) are recomputed once at the end so the value table matches the new
layout. Loops without a detected preheader, and functions with exception
handlers, are skipped. Scalar locals promoted to SSA can now expose invariant
expressions across loop back edges; remaining slot-backed values retain their
memory-read restrictions.

Raw integer-slot checked arithmetic retains its original execution point because
its overflow path can terminate the program. Only explicit integer-cast overflow
conversions are safe to speculate; proven non-overflowing operations can move after
integer range analysis removes their checks.

### Canonical Loop Optimization

`induction.rs` recognizes scalar integer header parameters with a preheader value
and a common nonzero constant-step update on every latch. Parameters must have both
`I64` storage and PHP `Int` metadata. Booleans and other PHP types represented as
`I64` are deliberately excluded from induction summaries and counter coalescing;
ordinary interval propagation and comparison-edge proofs still apply to them.
Integer range analysis uses the same recognition before proving overflow safety.
`loop_optimize.rs`
first replaces self-carried scalar parameters with their preheader inputs, then
coalesces equivalent inductions with equal initial values, steps, and overflow
semantics. Checked recurrences require matching conversion modes and a retained
check that dominates the removed check, preserving fatal ordering. The pass removes
duplicate header parameters and edge arguments, canonicalizes reversed integer
comparisons, and folds integer self-comparisons. Recognition alone never licenses
replacing checked arithmetic with wrapping arithmetic.

Branch simplification composes SSA arguments through empty forwarding blocks only
when their parameters do not escape the outgoing branch. Each parallel incoming
edge is substituted independently, and forwarding cycles remain intact.
`loop_cfg.rs` merges an unconditional successor with a single predecessor only
within the same innermost loop. Loop headers survive, and shared continue targets
are not duplicated. Parameter uses are redirected before moving instructions;
removed parameters become unused Nop definitions so IDs remain stable. Instruction
`ValueDef` positions are repaired after merging. These rewrites skip exception
handlers, and loop merging and induction coalescing also skip suspended generators.

### Dead Instruction Elimination

The dead instruction elimination transform (`src/ir_passes/dead_inst.rs`) removes
result-producing instructions whose values are not live over the CFG and whose
effect metadata says they are pure. It computes liveness with successor live-in
sets, initializes each block's backward walk with those live-out values plus
terminator uses, and then neutralizes dead instructions to `nop`.

Neutralization preserves instruction/result value table slots, so the validator
does not need value renumbering or block-list surgery. Read-only, allocation,
mutation, refcounting, output, warning, fatal, throw, and deopt-capable
instructions stay intact; dead read elimination is deferred until a later pass
can prove equivalent PHP and ownership behavior. Dead chains in one block
collapse during the backward walk; chains that cross block boundaries converge
through the fixed-point pass driver after liveness is recomputed.

### Dead Store Elimination

The dead store elimination transform (`src/ir_passes/dead_store.rs`) removes
`store_local` instructions whose stored value is never read on any path before
the slot is overwritten or the function exits. Unlike dead instruction
elimination, which works at SSA-value granularity, this pass reasons about local
*slots*: it runs a backward dataflow that gens a slot at each `load_local` and
kills it at each `store_local`, iterating to a fixed point so live-out is the
union of successor live-in sets. A store is dead when its slot is not live
immediately after it, so an earlier store with no intervening read also dies.

The pass is restricted to slots that are (1) ordinary `PhpLocal`s, (2) of a
non-refcounted storage type (`!php_type_needs_lifetime_tracking`), (3) named only
by plain `load_local`/`store_local`, and (4) never address-escaped by reference.
The refcounting restriction is the key correctness boundary: assignment lowering
wraps a refcounted slot's store with separate `acquire`/`release` instructions
and releases the prior occupant, so dropping the `store_local` alone would leak
the acquired value. Scalar slots carry no such ownership ops and their scope-exit
cleanup is a no-op, so removing a dead scalar store is refcount-neutral. Any other
slot-naming op (ref-cell promote/alias/release, `unset_local`, `zero_local_slot`,
static-local or global access) makes a slot ineligible because it could read or
alias the slot in a way the pass does not model.

Condition (4) is subtle: a by-reference call argument (`new Box($v)` for a
`public int &$value` constructor) or a by-reference closure capture
(`use (&$x)`) is lowered as an ordinary `load_local`, and codegen later resolves
that argument value back to its defining `load_local` and passes the slot's
*address* — so the callee reads or mutates the slot through an alias that forward
`load_local`-only liveness cannot see. Because a single-function pass has no
callee signatures (which parameters are by-reference), the pass uses a
conservative default-deny allowlist: a slot is excluded whenever any of its
`load_local` results is consumed by an instruction that is not a proven
value-only consumer (arithmetic, comparison, cast, output, store, string, or
refcount op). Operand zero of `prop_get` and `method_call` is a value-only
receiver on every lowering route. Later method operands remain conservative,
even when they repeat the receiver value. Other call operands, object
construction, closure capture, property/array access, and any future opcode
are treated as possible by-reference escapes.
Feeding a load into a value-only op first is safe because codegen only traces a
*direct* `load_local` back to a slot.

This complements the peephole pass's per-block, value-equality store forwarding
(which drops a store of the value already resident): dead store elimination is
liveness-based and crosses block boundaries, so it removes a store of a
*different* value whose result is never observed. Stores are neutralized to
`nop`; a pure value left feeding a removed store is then cleaned up by dead
instruction elimination on a later driver sweep.

### Branch Simplification

The branch simplification transform (`src/ir_passes/branch_simplify.rs`) simplifies
the CFG in five ways:

- **Constant-condition folding** — a `cond_br` whose condition resolves to a
  constant (`const_bool`, `const_i64` via PHP truthiness, or `const_null`) becomes
  an unconditional `br` to the taken edge. A `switch` on a `const_i64`/`const_bool`
  scrutinee folds to a `br` to the matching case (or the default). A `while (true)`
  loop, for example, lowers to a constant `cond_br` that this fold collapses.
- **Repeated-guard folding**: `guard_facts` reuses a tested boolean SSA condition
  when the selected edge's target has only that branch as predecessor, the branch
  strictly dominates the target, and the target dominates the later test. Joins
  and entry re-execution cannot supply facts; fresh mutable-storage reads are
  distinct SSA conditions and keep their own tests.
- **Empty-block jump threading**: compose each incoming edge's arguments through
  non-entry blocks containing only unused Nops and an unconditional branch.
  Parameters must not escape the forwarding terminator, and cyclic forwarding
  chains remain unchanged.
- **Loop block merging**: fuse single-predecessor unconditional successors within
  the same innermost loop, preserving headers and shared update targets.
- **Unreachable-block neutralization** — blocks no longer reachable from the entry
  have their terminator set to `Unreachable` and their instructions rewritten to
  `nop`.

Like the other passes, unreachable blocks are neutralized **in place** rather than
physically removed. The validator requires `block.id == index`. Cross-block
dominance is checked only for reachable uses; dead continuations still undergo
value-ID, type, and same-block definition-order checks. Neutralizing clears every
terminator and instruction operand so the block stays valid, while the block, value, and
instruction table slots keep their indices. This avoids renumbering and, crucially,
keeps `try` handler block-id tokens (encoded in `try_push_handler` immediates)
correct. Functions that use any exception-handling opcode are skipped wholesale,
because their handler blocks are reachable through implicit edges absent from the
terminator graph, so terminator-only reachability could wrongly neutralize a live
handler. Forwarding parameters are substituted on each incoming edge; parameters
with escaping uses keep their defining block. Merged block definitions receive
updated placement metadata. Cross-block cascades converge through the fixed-point
driver.

### Concat Scratch-State Optimization

The concat scratch-state transform (`src/ir_passes/concat_reset.rs`) removes or
coalesces statement-boundary `concat_reset` instructions when CFG dataflow proves
`_concat_off` is already at the frame base or post-dominated by a later reset across
concat-inert operations. Every function prologue captures `_concat_off` into its
stack frame's `concat_base_offset`, and `concat_reset` rewinds `_concat_off` to that
frame base; AST-to-EIR lowering already emits `acquire` / `str_persist` for any string
that outlives a statement before emitting the original statement-boundary `concat_reset`.

The pass runs two greatest-fixed-point analyses over reachable blocks; a
post-fixed-point finalizer then hoists a loop-body reset into a unique preheader
when the preheader can arrive dirty:

1. **Forward clean-state elimination** tracks whether `_concat_off` is guaranteed
   to equal `concat_base_offset` on entry to each block and across each
   instruction. Function entry starts clean; `try_push_handler` targets start
   dirty because exception unwinding can arrive from a dirty statement inside the
   `try` region; `concat_reset` establishes the clean state; instructions on an
   audited concat-inert allowlist (scalar and checked arithmetic, destructor-free
   local/container operations, by-value concrete array iterators, and non-string scalar
   coercions) preserve it; and any instruction that can allocate, read, modify, or
   observe concat scratch (including `alloc_concat`, `bool_to_str`, output, user/runtime/extern
   calls, `eval`, `Mixed`-to-string coercions, and potentially destructor-bearing
   stores or releases on objects, callables, or resources) marks the state dirty. Any
   `concat_reset` reached in a clean state is neutralized to `nop`, removing
   statement-boundary resets inside arithmetic-only and concrete-array loop bodies
   while keeping any required reset before the loop.
2. **Backward unobserved-reset coalescing** tracks whether every path from a
   program point is guaranteed to hit another `concat_reset` before any
   non-inert instruction, `may_throw` / `may_fatal` instruction, or function exit.
   An earlier `concat_reset` whose outgoing paths all hit a later reset without
   intervening observation is neutralized to `nop`.
3. **Loop preheader hoisting** (`ConcatResetHoist`, a post-fixed-point
   finalizer) appends one marked reset to a loop's unique preheader when the
   loop body still contains a reset after the two analyses. The clean state
   propagates from the preheader through the header, so phase 1 then drops the
   per-iteration body resets. The mark keeps both analyses from removing the
   inserted reset, so the finalizer converges; it runs only for non-internal,
   non-synthetic functions of at most 2,000 instructions with a back edge.

### Small-Function Inlining

`src/ir_passes/inline.rs` is a **cross-function**, module-level pass (not a member
of the per-function `IrPass` set) that splices a small callee's body into its
caller at the call site. The original call is removed; the callee's blocks are
transplanted with fresh ids, arguments are bound into the remapped parameter slots
with `store_local`, the caller block jumps into the transplanted entry, and each
callee `return` becomes a `br` to a fresh continuation block that carries the
result through a block parameter.

A callee is inlined only when it is at most **24** non-`nop` instructions, has a
0-parameter entry block, contains no exception-handling ops, is not a
generator/fiber wrapper, and is **non-recursive** — directly or mutually, via a
call-graph cycle analysis that excludes any function reachable from itself (a
per-caller fuel cap backstops termination). Eligibility is further restricted to a
provably ownership-safe **destructor-free** boundary and body (scalars, strings,
and arrays/unions of destructor-free types; no by-ref/variadic params and no
ref-cell/static/global/capture locals).

Correctness across the boundary is preserved without an explicit epilogue: the
splice replaces `return` with `br`, bypassing the callee's implicit codegen
epilogue cleanup, so the transplant reproduces that cleanup's per-slot decisions —
parameter slots and directly-returned slots become epilogue-excluded `BorrowedTemp`
(matching the callee, whose argument is borrowed and whose return ownership is
moved to the caller), while ordinary refcounted internal locals stay `PhpLocal` and
are still freed by the host epilogue. The destructor-free restriction makes the one
residual difference — deferring those internal frees to the host epilogue —
unobservable (no `__destruct`, no array identity), so reference-counting and
copy-on-write behaviour are byte-for-byte preserved. Two call-site guards complete
correctness: arguments must bind to parameter slots without coercion (matching
storage types, so spread/named-boxed-`mixed` and `int`↔`float` sites stay ordinary
calls), and any `string` argument must come from a non-scratch source
(`const_str`/`load_local`), because the spliced body runs the callee's
statement-boundary concat-buffer reset in the host frame and would otherwise free an
in-flight scratch string argument. Call-site name resolution uses snapshots taken
before mutation, so the rewrite loop never aliases the module while holding a
function. Current lowering emits `call` with a Data immediate, including calls
to public include-variant dispatchers. The inliner's resolver also retains support
for reserved `function_variant_call` references; that opcode is not emitted by
the current AST-to-EIR path.

Small instance methods also participate through `src/ir_passes/inline/methods.rs`.
Its `MethodTargets` snapshot resolves a `method_call` only for a plain non-nullable
user-class receiver when the class or method is final, or the method has no vtable
slot. Generic receivers also qualify when
`generics::dispatch::has_fixed_instantiation` proves their arguments cannot widen,
as for scalar specializations. Instantiations with potentially widening object
arguments keep a real call because variance can change the actual instantiation.
The borrowed `$this` parameter is the only object exemption from the ordinary
boundary rules. The body must be
frame-independent, and literal parameter guards, by-reference arguments, variadics
and backtrace-visible method frames retain their calls. A splice checks the receiver
for null after argument binding, except when it is the host method's own `$this`.
Transplanted method locals receive generated names so they cannot enter the caller's
PHP variable scope.

Each transplanted instruction keeps its lexical class in `Function::inlined_scopes`
when that class differs from the host's `lexical_class`. Codegen reads this through
the per-instruction `FunctionContext::lexical_class()`, preserving private-property
resolution even in another class or a free function. Passes copying a body must carry
these entries to the corresponding new instruction IDs; the inliner and tail-call
splicer both do so. Passes moving instructions keep their IDs, and property-read
reuse requires equal scope entries before equating separate `prop_get` values.
A free function's own instructions record no entry, so they take the host's scope.
A failed direct `assert()` resolves `assert.callback` in the scope its instruction
runs in. So when the program has assertion callback resolvers, the inliner keeps
the call to a free function with a direct `assert()` from a host in another scope.

### Fresh Mixed Assignment Transfer

`FreshMixedTransfer` (`src/ir_passes/fresh_mixed_transfer.rs`) is the ownership
finalizer. It implements `IrPass`, and `run_after_fixed_point` makes
`optimize_module` partition it out of `optimize_module_to_fixed_point`. The
inliner and the per-function passes, including
[checked integer sink specialization](#checked-integer-sink-specialization),
run to the module fixed point first. `optimize_module` then runs the finalizer
phase once, through the ordinary per-function sweep. A change inside that phase
repeats the finalizer until a sweep reports no change. The repetition stays
inside the finalizer: the inliner and the checked-integer sink have already
finished. `--ir-opt=off` skips `optimize_module`, so the copy lowered for the
assignment stays in the module.

The rewrite removes a `MixedClone` of a fresh owned `ICheckedAdd`,
`ICheckedSub`, `ICheckedMul`, or dynamic `MixedNumericBinop` add/sub/mul result.
The dynamic helpers always box a new integer or float result, including PHP
overflow promotion; `Pow` and other producers remain outside this proof.
The source must be an owned
`Heap(Mixed)` value with exactly two uses: the clone, and the next non-`nop`
instruction in the same block, which must be a `Release` of the source with no
immediate. The producer has to precede the clone in that block. The clone result
is also an owned `Heap(Mixed)` value. Uses of the clone result are redirected to
the source, and the clone and that release become `nop`. The arithmetic operation
stays in place, so an overflow still promotes through the boxed result. Borrowed
sources, acquired sources, shared sources, any other extra observation, and a
release in another block keep the copy.

That order is required. While the clone is present it is a `Mixed` use, so the
sink leaves the producer boxed. Removing the clone earlier would make the
remaining integer cast or store look like an integer-only use graph, and the
next sink sweep would rewrite `ICheckedAdd` / `ICheckedSub` / `ICheckedMul` to
the corresponding `IChecked*ToInt` result. The transfer therefore runs where
that rewrite can no longer see it. The same split is summarized in
[Optimization and codegen controls](../compiling/optimization.md#fresh-mixed-assignment-transfer).

### Identical Lowered-Body Folding

Monomorphization leaves duplication behind: a `T`-independent generic function
instantiated once per concrete object class lowers to the same machine code every
time, under a different name. elephc does **not** merge those bodies in EIR. An
EIR-level merge compares a projection of the program, and every projection used so
far — structural identity under a collapsed object shape, with nominal-use
refusals bolted on — kept missing ways the backend consults the exact type after
the projection claimed two bodies equal: property slot offsets keyed by the
receiver's class, `get_object_vars` baking the lexical class id, `__toString` casts
resolved through a `Cast`, static-local storage symbols derived from the
instantiated name, and class-naming error strings. Getting each of those wrong is a
silent miscompilation, so the projection approach was removed entirely.

The active mechanism is emission-time folding (`src/codegen/block_emit.rs`). After
the EIR is final, every candidate body — free functions and class methods whose
name carries a type-argument list — is lowered **alone** into a fresh emitter with
its own literal pool, so the text depends only on the body and the module's
read-only context, never on label counters or caches the whole-module emission had
reached. The isolated lowering's text AND its data section are shape-normalized:

- every symbol naming the candidate (entry, epilogue and exceptional-cleanup
  suffixes, the raw name the source-map marker quotes) is replaced by a
  placeholder — except inside `.ascii` payloads, where the candidate's own name is
  real string data whose bytes the program can print;
- internal labels are renamed by definition order (the Linux assembler spells them
  `.L_eir_…` where Apple spells them `L_eir_…`);
- the isolated data section's emitted text is appended to the comparison, so two
  bodies whose literal pools intern different contents under the same label are
  refused — this is what keeps a folded `gettype` from returning the wrong word.

Bodies whose normalized text is byte-equal share one emitted body: the survivor
keeps the full body and each victim's entry becomes a jump to it
(`emit_folded_body`). The victim **keeps its EIR function**, so direct calls still
resolve the instantiation's own parameter types and pick their own coercion from
them — the property that makes an int/bool fold sound where a name redirect would
not be. The victim's `.globl` entry stays addressable through the thunk, so
exports, vtables, callables and reflection all keep resolving it.

Two state classes are refused up front: a body with a `StaticLocal`,
`StaticLocalCell` or `GlobalAlias` local (its storage symbol is derived from the instantiated name, and
the erasure would fuse two counters into one), and the usual wrapper shapes
(`main`, generators, closures, synthetic and invoker bodies).

Because the comparison runs on the backend's final output, it is sound by
observation: any lowering that consults the exact type — a boxing tag, a cast's
resolved symbol, a class id, a class-naming error string — shows up in the emitted
text or data and refuses the fold. The guard cannot rot as the lowering grows.
What it costs is compile time (every candidate is lowered twice) and IR memory
(duplicate functions are not freed), while the emitted size win is what remains:
identical bodies collapse to one body plus a jump each.

Class-naming error data makes whole method slots unfoldable in practice: a typed
property read, `isset`, and an array append all carry the uninitialized-access
fatal (`Typed property Box<User>::$value …`), and a dynamic property access on a
`mixed` receiver carries the lexical-class private-property message. Constructors
and class-independent stores carry no such data and fold. `--report-generics`
measures the residual opportunity per slot (the assembly oracle), so a template's
folding headroom is visible rather than guessed.

### Why the earlier EIR shape merge was rejected

The earlier EIR proposal used `shape()` and `has_nominal_use` to decide which type
information could be erased. Those mechanisms were removed: EIR shape equality did
not prove that the backend would emit equivalent code. The active merge compares
normalized assembly bodies, including type-dependent tags and lowering choices.

`Int`/`Bool`/`Float` illustrate why the rejected shape approach was insufficient. The backend stores scalars
in raw untagged `I64` slots and bakes the runtime value tag only when boxing a value
into a `Mixed` cell (`codegen_support/value_boxing.rs`), reading it from the exact
`PhpType`: an int boxes with tag 0, a bool with tag 3. The tag is not an EIR immediate,
so two bodies differing only by the scalar's static type compare equal under a collapsed
shape while emitting different boxing code — the survivor's tag would be applied to the
other instantiation.

The blocker is wider than the boxing tag, and it splits into two classes:

- **Constant divergence** — the same lowering arm bakes a different constant: the boxing
  tag above, static-store tags, a search's `expected_tag`, `array_fill` element tags.
  `value_php_type` is read and branched on at over a hundred lowering sites, and
  `runtime_value_tag` is baked at about ninety codegen points.
- **Structural divergence** — a DIFFERENT lowering arm is selected from the exact type:
  truthiness as a cast destination (`conversions.rs`: `result_php_type == Bool ⇒
  lower_is_truthy`), and comparison-arm selection (`comparisons.rs`: a comparison is
  lowered as truthiness when either side is `Bool`). So `clamp<T>(T $v): T { if ($v ==
  0) … }` compares equal under a collapsed shape while emitting different comparison
  code, with no boxing anywhere.

A class-2 divergence cannot be repaired by supplying a tag at runtime: the fix would be
to emit BOTH arms under a runtime branch, which reintroduces the dynamic-type dispatch
the AOT thesis exists to delete. And the distinction is load-bearing PHP semantics, not a
lowering artifact: the runtime must remember that a stored `false` is a bool, and raw `0`
stringifies as `"0"` for an int and `""` for a bool (`strings.rs`).

Not every exact-type consultation implies different machine code — an FFI `(Int, Bool)`
pair forwards the payload, and raw int and bool call operands materialize identically —
but the sites that DO differ are the ones the EIR cannot see. Two further constraints
close the door on a naive widening:

- **Identical bodies do not imply interchangeable signatures.** A direct call resolves
  the callee's parameter types at codegen time and picks its coercion from them, so
  redirecting an `int` instantiation to a `bool` survivor would change the CALLER's
  coercion even when the callee's instructions happen to match. The object merge is safe
  precisely because object coercion is class-independent; a scalar merge is not. Concrete
  PHP signatures must therefore be retained independently of shared machine-code
  ownership.
- **The only sound widening is post-lowering identical-body folding**: compare what the
  backend actually emits — not the EIR, not a projection of it — so the differing boxing
  tag, a resolved cast symbol and the per-function cleanup obligations are all visible.
  That is the LLVM `MergeFunctions` analogue, and it is what elephc implements (the
  section above): candidates are lowered into isolated emitters, the emitted text and
  data are shape-normalized, and byte-equal bodies fold into one body plus a jump while
  the victim's EIR function — and therefore its concrete signature for caller-side
  coercion — stays intact. The measured win is bounded to the int/bool pair: `Float`
  lowers to `F64` while `Int`/`Bool` lower to `I64`. `--report-generics` reports the
  foldable count measured against the emitted output, so the measurement cannot rot as
  the lowering grows: a future scalar-consulting lowering shows up as a refusal, not as
  a silent miscompile.

## Dominance Analysis

`src/ir_passes/dominance.rs` is a read-only sidecar analysis (like liveness, not
a driver transform) that builds each function's dominator tree, the foundation
for the dominance-aware cross-block passes that follow (common-subexpression
elimination, natural-loop detection, loop-invariant code motion).

`compute_dominance` uses the Cooper–Harvey–Kennedy iterative algorithm: it walks
reachable blocks in reverse postorder and recomputes each block's immediate
dominator as the intersection of its already-processed predecessors' idoms — a
two-finger walk over postorder numbers — until a fixed point. It converges for
arbitrary CFGs and is fast on the small functions EIR produces.

The resulting `DominanceInfo` answers `immediate_dominator`, reflexive
`dominates` / `strictly_dominates`, dominator-tree `children` (top-down
traversal), `nearest_common_dominator`, and `is_reachable`. Only blocks reachable
from the entry participate; unreachable blocks (which branch simplification
neutralizes in place but leaves in the table) are excluded from the tree and
answer `false`/`None`. The internal idom table is self-rooted at the entry so the
intersect and dominance walks terminate without special cases. The analysis uses
the shared `cfg::predecessors` helper.

## Loop Analysis

`src/ir_passes/loops.rs` is a read-only sidecar analysis that builds the
function's natural-loop forest on top of the dominator tree, the foundation for
loop-invariant code motion and other loop optimizations.

`compute_loops(func, &dominance)` first finds **back edges** — CFG edges
`latch -> header` whose target dominates their source — so loop detection is a
thin layer over dominance. Back edges sharing one header form a single
[`NaturalLoop`] with multiple latches. The loop body is the header plus every
block that can reach a latch without passing through the header, found by a
backward walk over reachable predecessors that stops at the header.

Each `NaturalLoop` exposes its `header`, `latches`, sorted `blocks` (with a
binary-search `contains`), `parent` and `depth` in the nesting forest, and its
`preheader`. **Nesting** is by block-set containment: loop `A` is nested in `B`
when `A`'s header lies in `B`'s body, and the immediate parent is the smallest
such `B`; the lowerer emits reducible CFGs, so loops are properly nested or
disjoint. `LoopInfo` additionally answers `innermost_loop`, `loop_depth`,
`is_loop_header`, and `back_edges` per block/function.

A **preheader** is detected as the unique reachable out-of-loop predecessor of
the header whose only successor is the header. PHP loops initially lower to
slot-based CFGs, and scalar promotion may later add header parameters and
back-edge arguments. The init block that branches into the header is a natural
preheader; when entry into the loop is shared between blocks or conditional, no
preheader exists, so passes either skip the loop or create one when needed.

## AST Lowering Catalogue

Lowering must cover every variant in `crates/elephc-chopper/src/syntax/parser/ast/expr.rs` and
`crates/elephc-chopper/src/syntax/parser/ast/stmt.rs`. The catalogue below is exhaustive for the current
source tree.

### Supporting AST Metadata

These supporting AST enums and records do not always lower to standalone EIR
instructions, but they must be represented in metadata or consumed by lowering.

| AST surface | EIR contract |
|---|---|
| `MagicConstant::Dir`, `File`, `Function`, `Class`, `Method`, `Namespace`, `Trait` | Must be lowered before EIR to ordinary constants. Raw `MagicConstant` values are rejected by the validator. |
| `CastType::Int`, `Float`, `String`, `Bool`, `Array` | Selects `Cast(to_php_type)` or a specific scalar/string/array conversion opcode. |
| `StaticReceiver::Named`, `Generic`, `Self_`, `Static`, `Parent`, `Dynamic` | Stored in receiver metadata. `Named`, `Self_`, and `Parent` usually resolve before backend lowering; `Static` may require late-static runtime behavior. `Generic` is collapsed to `Named` by monomorphization before type checking. `Dynamic` never reaches EIR lowering: constant folding rewrites a string-literal static-property receiver to `Named`, and the type checker rejects every other dynamic receiver. |
| `InstanceOfTarget::Name` | Fixed class/interface target metadata. |
| `InstanceOfTarget::Expr` | Dynamic target expression; emits runtime class-string/object target checks. |
| `CallableTarget::Function` | First-class callable or callable-array metadata for a function. |
| `CallableTarget::StaticMethod` | First-class callable or callable-array metadata for a static method and receiver. |
| `CallableTarget::Method` | First-class callable metadata for an object-bound method. |
| `UseKind::Class`, `Function`, `Const` | Name resolver consumes these before EIR; residual `UseDecl` is metadata/no-op. |
| `AttributeGroup` / `Attribute` | Carried on declaration metadata for reflection/attribute builtins; attribute argument expressions lower as metadata values where needed. |
| `EnumCaseDecl` | Enum metadata plus optional scalar/object case value. |
| `TraitUse` / `TraitAdaptation` | Type checking/name resolution flatten traits before EIR method lowering; metadata can be retained for diagnostics. |
| `ClassProperty` / `PropertyHooks` | Class metadata, property layout, readonly/final/static flags, hooks, defaults, and attributes. |
| `ClassConst` | Class/interface/trait constant metadata and value expression. |
| `ClassMethod` | Separate `Function` plus method metadata and vtable/static dispatch metadata. |
| `CType::Int`, `IntWidth`, `Float`, `F32`, `Str`, `Bool`, `Void`, `Ptr`, `TypedPtr`, `Callable` | Extern ABI metadata. `ExternAbiType` drives `ExternCall` argument and return normalization only; extern globals and callback trampolines still see the PHP type. |
| `ExternParam` | Extern function parameter metadata. |
| `ExternField` | Extern class/struct field offset/type metadata. |
| `PackedField` | Packed class field offset/type metadata. |

### Expression Variants

| `ExprKind` | Lowering contract |
|---|---|
| `StringLiteral` | `ConstStr`; ownership `Persistent`; source span retained. |
| `IntLiteral` | `ConstI64`; `php_type = Int`. |
| `FloatLiteral` | `ConstF64`; data pool entry for exact bits. |
| `Variable` | `LoadLocal`, `LoadGlobal`, `LoadStaticLocal`, or ref-cell load depending on resolved storage. |
| `BinaryOp` | Lower left then right in source order; dispatch by `BinOp` and operand PHP types. |
| `InstanceOf` | Lower value and target; fixed target uses metadata, expression target uses dynamic class-string/runtime lookup. |
| `BoolLiteral` | `ConstBool`; `php_type = Bool`. |
| `Null` | `ConstNull`; materialized as PHP null sentinel or void context. |
| `Negate` | Lower inner; emit `FNeg`, `INeg` for an integer literal, the checked `0 - x` (`ICheckedSub`) for any other int, or mixed numeric conversion/op. |
| `Not` | Lower inner; emit truthiness conversion and boolean negation. |
| `BitNot` | Lower inner; emit integer/string/mixed bit-not semantics. |
| `Throw` | Lower exception expression; emit `Throw` terminator or `ThrowException` path. |
| `ErrorSuppress` | Emit suppress begin/end around inner expression; preserve inner result and effects except diagnostics. |
| `Print` | Lower value, write stdout, return `ConstI64(1)`. |
| `NullCoalesce` | Build null-check CFG preserving short-circuiting. |
| `Pipe` | Lower value first, then callable expression, then single-argument call. |
| `Assignment` | Lower prelude, write target exactly once, preserve expression result via `result_target`/temp when present. |
| `PreIncrement` | Load local, increment, store, return new value. |
| `PostIncrement` | Load local, save old value, increment, store, return old value. |
| `PreDecrement` | Load local, decrement, store, return new value. |
| `PostDecrement` | Load local, save old value, decrement, store, return old value. |
| `FunctionCall` | If extern: `ExternCall`; if registry builtin: descriptor-emitted EIR primitives/graphs or typed `RuntimeCall`; otherwise `Call`/variant dispatch after shared argument planning. Compiler-resident constructs use `LanguageConstructCall`; literal `eval()` becomes `EvalLiteralCall` so later lowering can choose native, scope-only, or interpreter execution. |
| `ArrayLiteral` | Allocate indexed array and insert elements in source order, including spread handling. |
| `ArrayLiteralAssoc` | Allocate hash table and insert key/value pairs in source order; empty hash keeps mixed key/value metadata. |
| `Match` | Lower subject once; build strict-comparison arm CFG; default absence may `Fatal` via match-unhandled runtime. |
| `ArrayAccess` | Lower base/index; dispatch to array/hash/mixed/object ArrayAccess/buffer access as type requires. |
| `Ternary` | Lower condition, then branch CFG; result block joins branch values through a hidden merge temp typed from the arms. Arms of one `buffer<T>` type keep the handle word instead of a boxed `mixed` temp, and a `throw` arm of such a merge ends its branch with `Unreachable` (`ShortTernary`, `Match` and `NullCoalesce` merge the same way). |
| `ShortTernary` | Lower value once; truthy path reuses value; false path lowers default. |
| `Cast` | Lower expression then emit `Cast`/specific conversion op. |
| `Closure` | Emit callable descriptor, capture metadata, and deferred closure function body. |
| `NamedArg` | Consumed by call argument planning; standalone lowering lowers `value` only for diagnostics/fallback. |
| `Spread` | Consumed by call/array literal lowering; standalone lowering lowers inner expression only for diagnostics/fallback. |
| `ClosureCall` | Load callable local/descriptor and emit closure/descriptor invocation. |
| `ExprCall` | Lower callee expression once; dispatch runtime string, callable array, callable descriptor, closure, invokable object, or fatal path. |
| `ConstRef` | Use resolved constant metadata; non-literal constants lower their stored expression. |
| `NewObject` | Emit object allocation and constructor call for fixed class. |
| `NewDynamicObject` | Lower class-string expression; runtime class lookup, parent constraint check, object allocation, constructor call. |
| `PropertyAccess` | Fixed property read or mixed/stdClass property runtime read. |
| `DynamicPropertyAccess` | Lower object and property expression; dynamic property runtime read. |
| `NullsafePropertyAccess` | Null-check object; null path returns null, object path emits property read. |
| `NullsafeDynamicPropertyAccess` | Null-check object; object path emits dynamic property read. |
| `StaticPropertyAccess` | Fixed or late-static storage read. |
| `MethodCall` | Lower receiver and args; emit method dispatch/vtable/descriptor path. |
| `NullsafeMethodCall` | Null-check receiver; null path returns null, object path emits method call. |
| `StaticMethodCall` | Resolve receiver metadata or late-static dispatch; emit static method call. |
| `FirstClassCallable` | Emit descriptor/wrapper metadata for function, static method, or method target; object-method targets carry the evaluated receiver as the `FirstClassCallableNew` operand. |
| `This` | Load current object receiver. |
| `PtrCast` | Lower expression; preserve pointer bits and change `php_type` metadata. |
| `BufferNew` | Lower length and emit `BufferNew`. |
| `ClassConstant` | Fixed receiver emits class-string constant; `static` uses late-bound class runtime path. |
| `ScopedConstantAccess` | Resolve class constant or enum case metadata; emit scalar/object result. |
| `NewScopedObject` | Allocate `self`, `parent`, or late-static object and call constructor. |
| `MagicConstant` | Must not reach EIR; validator rejects it because magic constants are lowered earlier. |
| `Yield` | Emit `GeneratorYield`; codegen records the key/value and suspends the stackful coroutine through `__rt_gen_suspend`. |
| `YieldFrom` | Emit `GeneratorYieldFrom` for generator delegation; array delegation is expanded into an iterator loop that re-yields each entry. |

### Binary Operators

| `BinOp` | EIR lowering |
|---|---|
| `Add`, `Sub`, `Mul`, `Div`, `Mod`, `Pow` | Numeric scalar or mixed numeric op with PHP coercions. |
| `Concat` | String coercions followed by `StrConcat`. |
| `Eq`, `NotEq` | Loose equality op, negated for `NotEq`. |
| `StrictEq`, `StrictNotEq` | Strict type-aware equality op, negated for `StrictNotEq`. |
| `Lt`, `Gt`, `LtEq`, `GtEq` | Ordered comparison with PHP coercions. |
| `And`, `Or` | Short-circuit CFG. |
| `Xor` | Truthiness of both operands, no short-circuit after both evaluated. |
| `BitAnd`, `BitOr`, `BitXor`, `ShiftLeft`, `ShiftRight` | Integer/string/mixed bitwise lowering per PHP type rules. |
| `Spaceship` | Three-way comparison op. |
| `NullCoalesce` | Same CFG semantics as `ExprKind::NullCoalesce`. |

### Statement Variants

| `StmtKind` | Lowering contract |
|---|---|
| `Echo` | Lower expression and emit stdout write. |
| `Assign` | Lower RHS, store to local/global/ref cell, update ownership. |
| `RefAssign` | Bind target ref cell to source storage; no value copy. |
| `If` | Lower condition and branch CFG, including elseif clauses and optional else. |
| `IfDef` | Should be removed by conditional pass; residual form lowers selected/resolved body or validator reports unresolved conditional. |
| `While` | Header/body/exit CFG with break/continue targets. |
| `DoWhile` | Body executes before condition; loop CFG with break/continue targets. |
| `For` | Lower optional init, condition, update, body with source-order semantics. |
| `ArrayAssign` | Load array local, ensure COW uniqueness, write index, store/update ownership. |
| `NestedArrayAssign` | Lower non-local target chain, preserve intermediate side effects, perform final write. |
| `ArrayPush` | Load array local, ensure uniqueness/growth, append value. |
| `TypedAssign` | Lower RHS, enforce/check declared type if needed, store local. |
| `Foreach` | Lower iterable once; build iterator loop, key/value binding, by-ref/by-value semantics, cleanup. |
| `Switch` | Lower subject once; build case/default CFG preserving fallthrough and `break`. |
| `Include` | Should not reach EIR after resolver; validator/compiler error if unresolved. |
| `IncludeOnceMark` | Emit include-once marker metadata/global state update. |
| `IncludeOnceGuard` | Emit guard branch around body using include-once state. |
| `Throw` | Lower expression and emit throw terminator/path. |
| `Synthetic` | Lower contained statements in order. |
| `Try` | Create try handler slot, protected body, catch landing blocks, optional finally edges. |
| `Break` | Branch to resolved loop/switch target after required cleanup. |
| `Continue` | Branch to resolved loop update/header target after required cleanup. |
| `ExprStmt` | Lower expression, discard result, release owned discarded value. |
| `NamespaceDecl` | Should be flattened by name resolver; residual statement is metadata/no-op. |
| `NamespaceBlock` | Should be flattened; residual body lowers in order. |
| `UseDecl` | Should be resolved by name resolver; residual statement is metadata/no-op. |
| `FunctionDecl` | Emit/register separate `Function`; declaration statement itself is no-op at runtime. |
| `FunctionVariantGroup` | Register include-variant dispatch metadata. |
| `FunctionVariantDispatch` | Declare an include-loaded function variant group for dispatcher emission. |
| `FunctionVariantMark` | Emit variant marker state. |
| `Return` | Lower optional expression, perform cleanup, emit `Return`. |
| `ConstDecl` | Record constant metadata; value expression retained for `ConstRef`. |
| `ListUnpack` | Lower RHS array, load elements, assign locals. |
| `Global` | Bind local names to global storage aliases. |
| `StaticVar` | Emit guarded static initialization and local alias/load. |
| `ClassDecl` | Record class metadata; lower methods separately. |
| `EnumDecl` | Record enum metadata and cases. |
| `PackedClassDecl` | Record packed layout metadata. |
| `InterfaceDecl` | Record interface metadata. |
| `TraitDecl` | Record trait metadata; trait flattening should already be type-checked. |
| `PropertyAssign` | Lower object and value, perform property write. |
| `StaticPropertyAssign` | Lower value, perform static property write. |
| `StaticPropertyArrayPush` | Load static property array/hash, ensure uniqueness, append, store. |
| `StaticPropertyArrayAssign` | Load static property array/hash, ensure uniqueness, indexed/key write, store. |
| `PropertyArrayPush` | Load object property array/hash, ensure uniqueness, append, store property. |
| `PropertyArrayAssign` | Load object property array/hash, ensure uniqueness, indexed/key write, store property. |
| `ExternFunctionDecl` | Record extern function metadata for `ExternCall`; no runtime statement. |
| `ExternClassDecl` | Record extern class/struct layout metadata. |
| `ExternGlobalDecl` | Record extern global metadata for load/store. |

## Runtime Boundary

EIR does not emit runtime helper assembly. It references runtime helpers by
symbol and category through `RuntimeCall` or specialized opcodes.

Runtime effect categories:

| Runtime category | EIR modeling |
|---|---|
| diagnostics | warnings, fatal messages, heap-debug fatals |
| strings | conversions, concat, comparisons, hashing/string builtins |
| callables | descriptor release, callable introspection, runtime invocation |
| system | argv, time/date, JSON, regex, process execution, match-unhandled |
| exceptions | throw/rethrow, cleanup frames, class/interface matching |
| generators | generator frame/state/send/throw/return helpers |
| arrays/hash/mixed/gc | heap allocation, COW, hash operations, Mixed boxing, refcount, GC |
| SPL | runtime-managed containers and iterator helpers |
| objects | stdClass, mixed property/array access, JSON object encode |
| buffers | buffer allocation, length, bounds, freed-buffer checks |
| I/O | streams, filesystem, stat/path helpers |
| pointers | C string conversion and pointer string helpers |
| fibers | stack allocation, switch, start/resume/suspend/throw/getters |
| eval scope | materialized boxed scope access without requiring the interpreter |
| eval bridge | Magician context, dynamic parsing/execution, symbol registration, and native callback hooks |

`RuntimeFeatures` remains the mechanism for optional runtime categories such as
regex, `eval_scope`, and `eval_bridge`. EIR lowering must set required runtime
features when it emits operations that need optional helpers. A literal eval
that is fully lowered to native EIR leaves both eval runtime features disabled.

## Target-Aware Backend Boundary

EIR does not choose physical registers, spill slots, callee-saved preservation,
stack alignment, syscall numbers, object file directives, or symbol decoration.
Those remain in `src/codegen_support/abi/` and platform helpers.

The EIR backend consumes:

- `Module.target`
- `IrType` and `php_type`
- call signatures and normalized argument plans
- `LocalSlot` metadata
- `DataPool`
- runtime feature requirements

Then it materializes:

- ABI argument registers/stack slots
- frame layout and hidden slots
- target-specific branch/call instructions
- runtime helper calls
- source-map comments
- instruction comments at the repository-required column

## Scalar Local Promotion

`src/ir_passes/mem2reg.rs` replaces repeated `load_local` and `store_local`
instructions on eligible PHP scalar locals with SSA values. It adds block
parameters where values live into a CFG join or loop header, and each incoming
edge supplies its predecessor's current value. Loads that can run before any
explicit store remain in memory. Definite-store analysis starts from the
greatest fixed point, so a value written before a loop remains eligible when
the back edge only reads it.

Promotion requires ordinary integer, boolean, or float local storage with only
plain load/store accesses. Stored values and loads must match the slot's logical
PHP type as well as its representation, with `false` values admitted into boolean
storage. Resource payloads in integer storage cannot acquire integer semantics
through SSA forwarding. Address escapes,
by-reference uses, global and static slots, refcounted values, nonstandard slot
operations, eval scope access, and functions with implicit exception-handler
edges stay slot-backed. This pass runs
in the fixed-point EIR optimizer before register allocation. Both `--ir-opt=off`
and `--regalloc=stack` remain available for comparison.

## Register Allocation

The `src/ir_passes/` module runs a linear-scan register allocator
(Poletto-Sarkar) over each function before backend lowering. It is the default;
`--regalloc=stack` (or `ELEPHC_REGALLOC=stack`) selects the original
spill-everything path, which keeps every SSA value in a stack slot.

The pass has four stages:

1. **Liveness** (`liveness.rs`): backward dataflow to a fixed point producing
   per-block live-in/live-out value sets. Block parameters are definitions at
   block entry; branch arguments are uses at the predecessor's terminator. A
   predecessor worklist propagates only newly live values, so each value crosses
   each edge at most once even after LICM hoists many materializations.
2. **Intervals** (`intervals.rs`): blocks are numbered in reverse postorder and
   each value gets one contiguous `[start, end]` live interval. A value live
   across edges or a loop back-edge spans the intervening positions.
   A loop-header parameter is then coalesced with one scalar backedge argument:
   their intervals merge into one group, so the latch copy disappears and both
   values share the register the scan assigns to the group. Alternate
   predecessors keep their own edge copies because they can carry different
   values.
3. **Scan** (`regalloc.rs`): intervals are walked in start order against an
   active set; a free register from the matching pool is assigned, otherwise the
   use-weighted spill heuristic evicts the cheapest interval. Integer and float
   values draw from separate pools. When both operands of an integer binary
   operation already live in registers, the backend writes the result directly
   into its allocated home instead of computing into the ABI result register and
   copying it afterward.
4. **Frame integration** (`codegen/frame.rs`): the allocation is stored in
   the frame layout, each used callee-saved register gets a save slot, and the
   value-access chokepoints (`load_value_to_result`, `load_value_to_reg`,
   `store_result_value`) read and write registers instead of slots. Scalar
   block parameters and their branch arguments can also receive register homes.

### Caller-saved reuse for non-call-crossing intervals

The allocator distinguishes two register classes. A value whose live range
never crosses a **clobber point** — any instruction or terminator whose lowering
emits a call or touches a caller-saved register — is *call-free* and prefers a
**caller-saved** register, which needs no prologue save/restore. A value that
does live across a clobber point uses a **callee-saved** register, which survives
calls. `src/ir_passes/clobber.rs` holds the audited allowlist of volatile-safe
opcodes (constants, integer/float arithmetic, comparisons, scalar conversions,
and statement-boundary concat resets);
it is safe-by-default, so an unlisted opcode merely forgoes the caller-saved
optimization rather than risking a clobbered value. The caller-saved pools are
disjoint from every register those volatile-safe lowerings touch:

| Class | aarch64 int | aarch64 float | x86_64 int | x86_64 float |
|---|---|---|---|---|
| Caller-saved | `x12`–`x15` | `d16`–`d23` | `rsi`,`rdi`,`r8`,`r9` | `xmm2`–`xmm7` |
| Callee-saved | `x21`–`x28` | `d8`–`d14` | `rbx` | (none) |

An edge carrying a lifetime-tracked block parameter may call a runtime retain
while copying its arguments. The predecessor terminator and destination entry
therefore count as clobber points. Scalar values carried alongside that heap
parameter use callee-saved registers or spill slots until the copy completes.

This is especially valuable on x86_64, where the callee-saved integer pool is
just `rbx` and there are no callee-saved XMM registers at all: call-free integer
and float values can now use the caller-saved pools instead of always spilling.
On x86_64 `r14` and `r15` are still never allocated — they are used as scratch by
hand-written runtime routines and shared heap-marker codegen without
ABI-compliant save/restore. A float that lives across a call on x86_64 still
spills, because no XMM register survives the call.

The spill heuristic is use-weighted: under pressure the allocator evicts the
interval with the lowest use count, breaking ties toward the furthest end (the
classic furthest-use rule), so frequently-used "hot" values keep their
registers.

The prologue saves and the epilogue restores exactly the callee-saved registers
the allocator used; caller-saved registers need neither.

Only single-word `NonHeap` scalars (`I64`, `F64`) are register-eligible,
including live block parameters and branch arguments. Unused block parameters
stay spilled: edge copies still write them, and their zero-length intervals
would otherwise allow them to share and overwrite a live parameter's register
at the same block entry.

Generators and functions containing exception handlers fall back to all-spilled.
The allocator's reachability and liveness use explicit terminator edges, so they
can omit a scalar's uses after a catch or finally block. Stack homes preserve
those values until the analyses account for implicit exception edges, including
parameters introduced by inlining rather than local promotion.

## Phase 02 Implementation Contract

The `src/ir/` module should implement at least:

- `types.rs`: `IrType`, `IrHeapKind`, `PhpType` mapping helpers
- `value.rs`: `ValueId`, `Value`, `ValueDef`, `Ownership`
- `instr.rs`: `Instruction`, `Op`, `InstId`, operand/result helpers
- `effects.rs`: `Effects` bitset/struct and common constructors
- `block.rs`: `BlockId`, `BasicBlock`, `Terminator`, switch case records
- `function.rs`: `Function`, `FunctionParam`, `LocalSlot`, flags
- `module.rs`: `Module`, data pool, metadata records, extern declarations
- `builder.rs`: checked construction API that assigns values/instructions
- `validator.rs`: structural, opcode, dominance, ownership, and effect checks
- `print.rs`: deterministic textual printer

Phase 02 does not need AST lowering or assembly codegen. Its unit tests can
construct modules by hand and validate/print them.

## Closure Audit

This specification closes the first EIR roadmap item because it defines:

- the EIR type lattice and exact mapping from every current `PhpType`
- module/function/block/value/local structures
- instruction families and representative opcodes for all current expression,
  statement, builtin, runtime, ownership, exception, generator, fiber, pointer,
  buffer, packed, object, callable, and include/resolver surfaces
- all terminators, including generator suspension
- the effect lattice and effect sources
- ownership states and ownership validation rules
- textual format requirements and examples
- an exhaustive current `ExprKind`, `BinOp`, and `StmtKind` lowering catalogue
- validator requirements sufficient for Phase 02

## Property receivers during array_unshift arguments

`array_unshift($object->items, ...$values)` binds the property's managed reference
cell at the receiver's own argument position, before the value arguments run. The
cell owns its current array independently of the object, so a temporary object can
run its destructor before the next argument while argument side effects still update
the same cell the outer call mutates. Rebinding the object variable during an
argument must not redirect the call to the replacement object.

The checker promotes the declared array property to a reference slot at its source
position, before a later by-reference argument can widen the object's local storage.
EIR then binds a hidden reference alias and publishes its cell owner in the in-flight
cleanup chain, so an argument that throws retires the lease before a same-frame catch
runs. After argument evaluation the backend reloads the cell's current payload before
copy-on-write separation, through the same canonical-reference-aware reader as
`load_ref_cell`; no property-value snapshot is written back after the call.

Packed arrays of `Mixed` box each prepended value (or retain its existing box) into
one independent owner that moves into the new slot without an additional release.
Static properties bind their process-lifetime storage the same way. A readonly
property raises PHP's `Cannot indirectly modify readonly property` Error at the
binding point. A receiver whose class the checker cannot name keeps the
read/mutate/write-back lowering through a hidden local. First-class and string
callables that resolve to `array_unshift` during lowering use the same capture path;
by-value callees still snapshot their argument at its evaluation point.
