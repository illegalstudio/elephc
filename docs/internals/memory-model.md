---
title: "Memory Model"
description: "Stack frames, heap allocation, and memory management."
sidebar:
  order: 10
---

elephc manages memory without calling `malloc`/`free` for PHP values directly. Storage lives on the **stack** (automatic, per-function), in fixed BSS regions, or in a compiler-managed **heap buffer** with a free-list allocator, reference counting, and a targeted cycle collector for array/hash/object graphs. The final binary still links the target platform's system C library for OS and libc services.

The compiler-side `elephc-memoir` crate centralizes the Rust code that emits
heap allocation, reference counting, cycle collection, graph traversal, COW,
cloning, deep release, owned strings, growable string buffers, consuming append,
callable capture release, hash ownership guards, buffers, Mixed boxing, persistent
references, unboxing, protected cleanup, temporary-owner transfers,
reference acquisition,
identity pinning, object-handle recycling, guarded stack allocation/free, byte-string
concatenation, C-string copies, raw capture buffers, zval storage retirement,
Mixed-array slot conversion, reference-wrapper promotion and child-slot selection,
scalar/empty-array cleanup eligibility checks, static binding storage, guarded
owner slots, depth-stamped temporary owner lists, abandoned activation cleanup
and hydrated-property owner transfers, non-owning observer caches, hash-entry
reference promotion and borrowed payload views, temporary/fixed-frame owner record
publication, exact chain unlink, consuming container boxing, Mixed symbol publication,
external record publication, contained foreign-owner release and conditional
helper-owner retirement. Memoir also owns associative-array header and entry
geometry, including field access, entry addressing and borrowed value-slot
addresses. The logical-count word shared by indexed arrays and hashes, plus
the indexed-array element stride, are exposed through Memoir layout helpers so
consumers do not repeat physical offsets. Hash algorithms and PHP key/value
policy remain compiler-owned. Slicing and spreading share the same staged
payload acquisition in Memoir. A reference entry shares its cell when an
alias survives and gets a separate cell otherwise.
The canonical `ValueTag` type owns the numeric identities shared by AOT and
eval. Mixed cells, packed-container headers, callable descriptor captures,
callback environments and callable-binding tags are accessed through Memoir
geometry helpers. Memoir publishes and reads compact Throwable messages, codes
and previous-error owners. It also owns the packed trace reference in the
creation-line word. Reading a source location masks out the reference, and
updating a scanned location preserves it. Trace capture borrows variadic
arguments and restores the output state before returning. Deep object
release retires the captured trace cell. The compiler chooses the PHP diagnostic and target
ABI frame placement. Magician uses Memoir owner slots, detached batches and an
owner-aware operand stack, while retaining evaluation order and error policy.
Displaced scope owners and temporary call receivers remain detached Memoir
batches until their explicit retirement, so those cleanup inventories never
fall back to generic value vectors.
The process-wide object-child registry follows the same rule at its public
boundary, while its mutex-protected Memoir implementation alone erases cells to
Send-safe addresses.
It also owns fixed heap/GC/buffer state, handle tables and string-scratch
declarations. Output-buffer slots and control words, stream-context owner slots,
fixed stream side tables, growable descriptor tables and the active serializer
stream are addressed only through Memoir facades. Typed descriptor operations own
EOF/filter/marker bytes, scalar words, single-word native handles, connect-host
pairs, user-filter instance pairs, filtered read-ahead blocks and request-wide
clearing. Memoir retires read-ahead blocks on descriptor reuse and before web
requests clear the descriptor tables. Its portable assembler also emits the
getopt unwind guard, tick and shutdown queues, assertion bindings and persistent
diagnostic and timeout strings. The compiler continues
to choose output behavior, stream operations and serialization semantics. The
compiler enables Memoir's
`codegen` feature to emit the
assembly `__rt_*` helpers. Magician enables `runtime` for the eval buffer registry,
cell retirement observers, allocation-bound weak metadata, stable owner slots,
detached-batch cleanup, owned object edges and output handlers. The Rust code is
linked through the Magician archive when a program needs the bridge. Eval
buffer slots and their libc allocations are independent of the emitted buffer
table and heap. EIR ownership analysis and optimization remain in the compiler,
together with PHP type/reference validation, resource identity policy,
class-specific layout inputs, PHP formatting and output routing, zval pack/unpack,
platform mapping flags, semantic runtime data, helper ordering and linking. The
compiler emitter adapter supplies target ABI operations and layout facts to Memoir. Capture cleanup receives a compiler callback for its mode reset. Zval
storage cleanup releases copied strings/arrays and leaves borrowed native
object/resource payloads untouched. The compiler supplies the scalar-tag eligibility
policy and an optional type-source association callback after Mixed promotion;
static retirement receives its weak-source unbind callback, and guard layout and
scoped-list symbols come from the compiler. Frame-local cleanup boundaries use
Memoir to park the current Throwable, publish the native handler record and
restore the enclosing handler and diagnostic depth. The compiler still selects
the caught label, frame placement and cleanup policy. Memoir owns the physical
active-Throwable slot, handler-chain head and call-frame-chain head, including
compound take, chain, restore and republish transactions. It also owns the frame
geometry used by exception-contained C callbacks, so callback bodies recover
their arguments through typed slots, including after reserving additional stack space.
The same try-record layout supplies jump-buffer and surviving-activation addresses
to native bridge handlers. Resumable cleanup roots the newest Throwable before
consuming the displaced one, including when chaining can reenter cleanup. Failed-
constructor destructor policy, parser completion and diagnostic selection remain
compiler-owned.

Packed callable writes use the same replacement transaction as other managed
array slots. The replacement is published before the old callable descriptor is
released. EIR keeps the caller's independent descriptor lease visible to unwind
cleanup during that release. A Generator stages the explicit key as a GC and unwind owner while
retiring the old yielded value, then transfers it to the Generator's key slot.
The eval property-write bridge holds the receiver and the outgoing result or
Throwable in Memoir owner slots. The native caller installs a returned Throwable
before retiring its temporary RHS inside protected cleanup. Independent unpacked
argument leases retain their source order even when several refer to the same cell.

Memoir owns the borrowed builtin diagnostic snapshot, including the owner
identity check and invalidation on object release. The compiler selects which
call site to capture and how to format it. Regex callback replacement uses a
private output window that can grow across callback invocations. Its activation
retirement uses separate release operations for the matches array, managed heap
blocks, native offset vector, and opaque PCRE handle.

The compiler also selects the surviving activation during unwinding. Memoir walks
the supplied cleanup chain and detaches each abandoned record before its callback
can release user objects or reenter the runtime.
Hydration owner helpers receive the compiler's uninitialized marker, box deferral
entry and tagged-payload release entry. Reused boxes preserve live registry
back-references while replaced owners are retired; parsing, property validation
and context completion remain compiler-owned.
Weak observer caches receive the compiler's wrapper class-id symbol and invalidate
both directions before referent or wrapper storage can be reused. They never
retain the referent. Hash-entry reference promotion separates shared Mixed boxes
before transferring the entry's existing owner into a managed cell. Borrowed reads,
including inline reads using caller-selected registers, allocate nothing and
change no refcounts. PHP class/method policy and hash iterator cursor/successor
semantics remain compiler-owned.
Temporary call owners and fixed return leases share Memoir's six-word record
contract. Publication receives the compiler-selected chain, cleanup and visitor;
exact unlink preserves newer records and live argument registers without runtime
calls. The compiler chooses frame placement and owner discipline, and its target
ABI supplies stack addressing and scratch storage operations. Fresh-container
boxing acquires the Mixed payload owner before retiring the builder's original
owner. The JSON parser retains flag handling, failure propagation and throwing policy.
Mixed symbol publication receives the compiler's storage symbol, initialization
offset, release policy, optional transferred-owner frame slot and label prefix.
It follows an existing persistent wrapper before replacing its child owner.
Transferred temporary ownership and initialization metadata are cleared before
the displaced value can run a destructor. The compiler retains static-property
type validation, layout selection and EIR ownership decisions.
Extended activations, validation pins and pending argument pins use three
distinct layouts shared by the Rust storage and Memoir's emitted instructions.
Memoir initializes an external activation before linking it to the supplied
chain, and visits its actual pointer fields while the owning frame is stable.
The compiler retains versioned C ABI wrappers and selects which slots to visit.
The magic-setter guard and staged invoker slots also share their native sizes
and field offsets. A staged invoker slot reserves two words even for a scalar
because a native variadic writer can publish a complete pair. A borrowed scalar
slot is accessed at its actual width. Magician selects the argument's PHP
representation and the writeback target.
Foreign release receives optional staging-owner transfer and exception
boxing/unboxing hooks. It contains destructor throws below Rust, updates the
caller's owned nullable exception accumulator and returns the new-throw status.
An eval output buffer retains both its callable and the context needed to run
it after the opening frame returns. Buffer close detaches both leases before
cleanup. Web request discard snapshots and retires remaining eval registrations
before reusing request storage.
Conditional helper-owner retirement receives typed mode/payload offsets and an
ownership flag bit, preserving the pending exception. The compiler still creates
and propagates PHP assignment-refusal errors.
Byte-string copies share the concat reservation protocol or allocate independent
owned storage. The two reusable C-string destinations start with separate 4 KiB
inline buffers and can grow into owned heap blocks. Their pointers are borrowed
until the next overwrite or reset. Memoir emits the declarations and reset, while
the compiler selects request cleanup timing and arena policy. An already owned
string or pointer can be adopted directly by a new Mixed cell. Callback cleanup
loads an owner from its frame slot and clears the slot before releasing the value,
so reentrant destruction cannot retire the same slot twice.
Boxed-array storage helpers separate shared cells, create an empty indexed
payload when the caller requests one, and install a promoted hash before
releasing the displaced array. Eval argument lists own staged callable descriptors
and expose their actual slots to GC.
The common eval argument cleanup keeps the result visible to GC until its
arguments have been released. It preserves the call error or the first cleanup
error and detaches a result that cleanup prevents from being returned.
Persistent eval values use the same runtime ownership contract. Stream-context
options and cURL private values publish independent owners through
`RuntimeOwnerSlot`; replacement detaches the predecessor before any release can
reenter Magician. Context teardown first removes constants, enum values, static
storage, handler stacks, stream wrappers, stream contexts and cURL callback roots,
then releases the complete detached batch. Array cursor metadata uses the exact
observed cell lifetime, so an allocator-reused address cannot inherit the retired
cell's cursor. Compiler-side Mixed mutation uses Memoir's tag, payload and cleared
high-word publication helpers while the compiler retains PHP layout decisions.
A native reference commit publishes the validated owner before it retires the
displaced value and any snapshot lease, reporting cleanup exceptions through the
caller's context. String writes can use
a private snapshot and an unwind guard to keep their input valid while a warning
handler runs. The compiler supplies the layouts and controls when these
operations run.
AOT assignment and eval writeback share Mixed payload transfer and displaced-owner
release. The compiler supplies the destination and chooses when to publish. Native
destructor dispatch and the cycle collector share the same heap header flags.
Replacing a frame, symbol or declared property owner publishes the new value
before retiring the previous one. A destructor can therefore observe the new
value or assign another replacement, and a destructor exception leaves the
completed assignment visible to its catch.

Persistent root cleanup keeps a direct object owner published while its
destructor runs, with a temporary lease to keep the receiver alive across
reentrant writes. The drain checks which owner is still published after the
callback and repeats for replacements. The compiler supplies the root inventory
and the initialization markers for globals, static locals and static properties.

Memoir drains resource inventory nodes after the compiler-selected handle cleanup.
For glob directories it releases libc results with `globfree` and returns the
envelope to the native heap, including when a directory fails to open. Fixed SPL
backing arrays and declared object payload geometry also use Memoir storage helpers.
Memoir also publishes native heap limits, packed Mixed element headers, scalar
frame cells, refcount transitions, and the main and active stack floors. It
owns the layout of the weak observer table and range checks used before a
compiler adapter reads managed storage. The compiler supplies PHP decisions
and the operating system's stack bounds.

Host-side lifetimes that do not expose PHP values use Memoir runtime leases as
well. Magician's opaque ABI owner count and PCNTL active/detached context registry
share overflow-safe retain/release and deferred-reclamation mechanics, while
Magician retains signal registration and teardown policy. Magician FFI operations
that transfer a runtime-cell owner publish through Memoir's validated output-slot
wrapper, which clears stale output before the fallible operation. Native eval-scope
traversal and emitted scope traversal share Memoir's owner-visitor callback type
and descriptor identity. Eval result records either transfer one value or Throwable
owner or return the owner for retirement when the caller omits the output. Native
debug snapshots share a cleanup inventory and trace only their PHP owners.

Compiled libraries use a Memoir-owned fixed diagnostic channel: one presence
word, one length word and one bounded 4 KiB process-lifetime buffer. The compiler
still selects boundary status and lifecycle policy, while Memoir declares,
clears, publishes and returns the borrowed diagnostic storage.

Memoir also owns the saved register image used to switch Fiber stacks and the
nested export checkpoints for hosted PHP exception replacement pins.

Memoir source changes also participate in runtime-object cache identity.

The host API composes assembly output, target ABI and memory-context capabilities.
Heap storage kinds and runtime value tags have distinct types. Owner-record and
frame offsets are separate aligned contracts, paired in validated guard layouts;
scoped owner-list symbols are named fields. These checks run in the compiler and
preserve emitted instructions. Host CI audits the Cargo production-consumer graph
and source boundary, runs the crate's layout contracts and compile-fail examples,
and retains the compiler's bridge-catalog guard against target-program linkage.

The source audit checks repeated delegations against
`scripts/ci/memoir_calls.txt`. Each indented row names a function followed by
its ownership calls in source order. Keep repeated entries for separate cleanup
paths. The companion inventory in `scripts/ci/memoir_operands.txt` records the
enclosing function, branch context and arguments for critical ownership calls.
For reference-count helpers with an implicit argument, the audit also checks
up to four preceding preparation statements, including formatted loads and
null checks. This bounded check does not perform register dataflow analysis.
Memoir loads a directory stream or process pipe from its guarded slot for both
descriptor lookup and publication. It validates reader frame alignment and slot
extents at compile time. It also owns the two-word include result, the persistent
highlight directive rows, the scan destructor, held exceptions and temporary
buffers on normal and exceptional exits.

The standalone Rust tool in `scripts/ci/memoir-audit` uses a separate Cargo
workspace and lockfile. It runs only on the host. Its `contracts.json` catalog
pairs consumer paths with typed requirements. Duplicate consumers and unknown
fields fail the audit. The scanner preserves byte offsets for diagnostics and
`syn` visits complete Rust files to check imports, indirect reference-count
operations, discarded closures, constant branches and computed pointer writes.
This source pass also sees inactive target branches and unexpanded macro inputs.

CI runs a second, isolated tool on Linux x86_64. Its pinned Rust compiler
expands macros and resolves function and method definitions in the compiler,
Magician and Memoir libraries. It also checks Magician with curl enabled and
Memoir in runtime-only mode. To reproduce it from the workspace root, run

```bash
rustup toolchain install "$(cat scripts/ci/memoir-audit/semantic/channel)" --profile minimal --component rustc-dev,llvm-tools-preview,miri,rust-src
scripts/ci/memoir-audit/semantic/check.sh
scripts/ci/memoir-audit/semantic/runtime.sh
```

### Independent native memory inventory

Before selecting MIR bodies, the driver inventories expanded Rust expressions
and ABI signatures in each active library. `inventory.tsv` keys each row by
feature variant, crate, caller, operation and resolved target. Counts must
match exactly. Review additions and removals together, including changes
inside closures and macro expansions. Regenerating a baseline without
review would hide unexpected ownership changes. Run
`MEMOIR_PRINT=1 scripts/ci/memoir-audit/semantic/check.sh` to print the
observed rows alongside diagnostics. The same checks still run.

The inventory includes raw borrows, dereferences, casts, inline assembly,
unsafe function references, raw conversion primitives, foreign function
values, callback invocations
and native entry points. ABI shapes use `r` for constant pointers, `w` for
mutable pointers and `-` for other arguments. These describe Rust types,
not permission to mutate memory. A pointer result is marked `ptr`.
Scalar boundaries are included to keep integer handles visible. Two
compiler-generated patterns are excluded, the internal format argument
constructor and argument-free inventory registration constructors,
including their call to `inventory::ErasedNode::submit`.

Each native row requires a role. Acquisition, retirement and transfer
describe an ownership transition. Borrow, runtime-cell, callback and
adapter describe the responsible interface. Scalar and handle distinguish
non-pointer operations. These rows are review contracts, not evidence that
an external implementation honors them. The driver also applies executable
MIR rules to the protocols below. Ordinary safe Rust allocations managed
entirely by RAII are outside the inventory.

### Ownership flow and runtime verification

The driver follows raw Box and opaque handle publication through MIR copies,
casts, local references, tuple and struct fields, enum payloads and known
array indices. The checker tracks vector and deque ends, full drains, consuming
iterators, sets, nested sequences and maps. Replacing a map entry returns
the old obligation. Dropping or clearing raw pointers cannot discharge it.
A constant `retain` predicate filters a sequence. Other predicates and
partial drains require review. Scalar arguments retain their identity as
map keys. Distinct symbolic keys that might alias produce a diagnostic.
For a vector index masked with a constant up to 15 the driver explores
each possible index separately. Larger ranges require review. The worklist
deduplicates equivalent states at loop headers.

The checker follows normal transfers separately from allocation unwind
paths. An owner written through a foreign output slot requires review.
Pointer offsets use byte units and can retain one scaled symbolic argument.
A matching subtraction restores the base pointer. Narrowing casts lose
the original scalar identity. The driver checks direct typed loads and
stores against known Box layouts and constant calloc sizes. For a symbolic
calloc count and constant stride it rejects access at the matching end
offset. For a recognized unsigned index guard such as `i < n`, the driver
asks Z3 whether a scaled index plus a constant can cross the allocation
boundary, exceed the address range or violate alignment. A proof requires
an unsatisfiable counterexample query. Solver failure, timeout and
unsupported symbolic bounds require review. The calculation assumes the
successful allocation edge on the Linux x86-64 audit host. Unbounded
displacements and insufficient alignment information on tracked allocations
require review. Retirement through an interior or unproven offset is rejected.
Each path maintains its own bindings. Copying an aggregate
copies its tracked fields, while overwriting a field invalidates that field
and its descendants. Known function pointers, closure arguments and captures
participate in call summaries. Rust resolves trait calls when the receiver
can be recovered, including simple concrete types coerced to trait objects.

The rules in `semantic/src/flow/protocols.rs` bind native shapes to roles.
Each modeled external ABI use in the inventory requires a matching MIR
call or adopted release callback in the same body. The gate checks
allocator families, null branches and the independent ownership of a
crypto clone. Both curl output slots lend storage until the next handle
operation. Magician copies the bytes immediately. The checker requires
the matching length from the same output operation and conservatively
expires these loans on any subsequent curl bridge operation.

The stable gate also parses selected producer and consumer functions in
Memoir, Magician, PCNTL, Crypto and curl. Its ordered syntax summaries
cover registration rollback, release, cloning and borrowed buffer publication.
For the eval buffer registry, the summary checks the handoff from the
raw calloc wrapper to the integer handle registry. This structural check
does not infer all control paths in a bridge or inspect external C code.

The contracts distinguish the PCNTL builder allocation, argument and
environment borrows, adoption into a foreign owner, transfer to the run
operation and explicit release. Summaries distinguish normal returns from
unwind paths that can leave an argument unconsumed. The driver visits
explicit cleanup blocks and checks for live owners at implicit unwind exits.
Analysis stops with a diagnostic if its state budget is exceeded.

The coverage report counts distinct modeled MIR sites by function and span.
A violation blocks CI. An unknown, such as a tracked owner passed to an
unresolved callback, also blocks CI unless its crate, body, line, column
and reason have an exact entry with a review justification in `unknown.tsv`.
CI rejects stale exceptions. The reviewed floors in `coverage.tsv` apply
per function and feature variant. Check the `memoir-site` lines before
changing a floor when a function moves or a protocol changes.

A verified site passed the modeled checks on the explored paths. The
inventory covers the selected ownership protocols, not every memory access.
Arbitrary heap containers, complex pointer arithmetic, external code and unknown
dispatch targets can still hide aliases outside the model. The driver
runs only during the audit. Separate Miri and AddressSanitizer runs exercise
the opaque owner tests, including generated sequences of registration,
republication and retirement. A seeded trace generator moves owners between
a vector, a map and the foreign release callback, checks live counts at
each step and alternates normal return with unwinding. To reproduce a trace
set `MEMOIR_FUZZ_SEED` to its starting seed for the native test.
Instrumented objects stay in an isolated
target directory.

The `memoir_flow` library tests check the call operand guard stack across
a branching EIR fixture before and after optimization. They also trace
`popen` and `opendir` handles through register and stack moves to table
publication or close on all supported targets. The assembly worklist visits
both unlink paths and the backward search loop, keeping register and stack
state separate at branches. Mutations corrupt the saved handle on the slow
path as well as the final reload. Additional instruction sequence tests
check table removal before `pclose`, fiber stack mapping and publication,
and both zero guards before `munmap`. These focused checks cover
specific protocols. They do not model arbitrary assembly or all EIR programs.

The `memoir_cow_gc_mutations` test traces array and clone identities in
registers and spill slots through copy-on-write. It verifies the ordered
retain and collector calls on all five targets and removes or duplicates
each required call to test the detector. The generated PHP regression
`test_memoir_generated_cow_traces` keeps mutations covering new transitions
in a model of array sharing. The compiled program must match the model
after every operation and report a clean debug heap. This measures model
transitions, independently of native instruction coverage.

### Additional verification layers

The pinned driver also checks provider MIR in Crypto, PCNTL and curl against
the ABI roles used by the caller. It follows selected returns, null guards,
Box adoption and destruction, and output stores in the two curl closures.
The build requires a report from each provider. These summaries cover the
selected normal call edges. They do not prove the behavior of native code
behind an unresolved FFI call.

The expanded HIR inventory covers every bridge in the linker catalog. Each
provider's ABI calls, pointer casts, dereferences and manual ownership primitives
must match the recorded multiplicities in `semantic/bridges.tsv`. An added
bridge, operation or removed operation fails closed. These inventory entries
record existing operations. Only the selected provider protocols above carry
a MIR proof of the ownership transition.

The driver also scans bridge MIR for a second Box adoption or libc free
reachable through the same pointer, including copies, pointer casts and direct
struct fields. Straight-line local retirement wrappers contribute argument
summaries. Distinct fields stay distinct and a replacement ends the displaced
aliases. Conditional wrappers, dereferenced fields and foreign implementations
still require separate models.

The shared-allocation pass distinguishes allocation sites by local call string
and follows local helpers, captured closures, custom destructors and vector
updates. It keeps alternative paths separate. Empty aliases are canonicalized
before state comparison. It reports an error after 32768 steps or twelve nested
local calls. Standard weak references do not retain nodes. Unknown library
callbacks, arbitrary collection algorithms and type-erased custom destructors
still require additional models. This pass is separate from the manual ownership
coverage report.

Symbolic displacement supports two independently guarded indices and transitive
unsigned comparisons. Unsupported expressions still fail closed at tracked
pointer accesses. It is not a general symbolic execution engine.

The `memoir_gc_cfg` emitter test decodes branch, call and stack operations
for the ordinary collector on all five targets. It follows both branch edges,
including retries after destructors and weak observers. It checks stack
alignment, balanced early returns and pin release before rethrow. It injects
a jump around cleanup and an unbalanced stack operation on each target.
The model is specific to the collector and the selected instruction classes.

The primitive control-flow baseline discovers entry points through the Memoir
emitter adapter. It records branch targets, stack/frame operations, calls and
returns, including their instruction positions, in minimal and full feature
profiles on all five targets. It tests a deleted control transfer per helper.
This baseline detects changes but does not establish semantic correctness of
every helper. The GC path test independently explores its lifecycle protocol.

The pipeline harness generates PHP array alias and mutation sequences from
input bytes and compares output with an independent Rust value model. It runs
each sequence through compilation, assembly, linking and execution, with IR
optimization on and off, and requires a clean heap report. The initial operation
seed covers every generator action. Saved byte inputs can be replayed as command
arguments. Generation is deterministic per commit and is not guided by LLVM
feedback across the compiler process.

Another trace family combines object aliases, references, captures, caught
exceptions, generators and literal eval. The string return test interprets
the emitted status and pointer branches on all five targets. It verifies
that only a non-null borrowed string is persisted, including a mutation
that flips the ownership status without changing the branch sequence.

Native diagnostics sample process peak RSS at quarantine points. It includes
instrumentation and all resident mappings, so it cannot be added to PHP
heap bytes. Memoir’s runtime `eval_buffers::native_usage()` separately
reports requested live payload bytes and retained slot and free-list
capacity for the calling thread. It excludes allocator rounding, unrelated
FFI allocations and allocations in other threads.

Run `python3 scripts/ci/memoir-audit/semantic/benchmark.py` after building
the compiler to save five runs in `target/memoir-benchmark.json`. The
native smoke jobs save the report per host. The benchmark records debug
heap counts, usage and peak, time for allocation churn and cycle collection
latencies. With a fixed 1 MiB heap, the benchmark also searches for the
largest successful string request in 1 KiB steps after clearing either
alternating or adjacent slots. This is a workload-specific fragmentation probe.
Allocation diagnostics use heap debugging. Seven additional timing runs compile
without it. The benchmark accepts `--compiler`, `--output` and `--baseline` so
both compiler revisions can generate the same fixture on the same host. A
comparison rejects median regressions above `--max-ratio` (default 1.20) plus
the observed range of the samples. Allocation count, live bytes, peak bytes and
maximum successful requests are compared with the same configurable tolerance.
PR jobs download a retained successful `main` compiler build, verify its
checksum, revision and target, and generate both reports on the same runner.
The main branch saves its own report without a comparison. These samples do not establish
performance for every PHP workload.

`semantic/throughput.py` adds separate scalar, string, packed/associative COW,
object, destructor callback, reference, exception, cycle, literal/dynamic eval and reflection workloads, including
object/string/COW storage inside Magician. Both IR modes
run without heap debugging. With `--baseline-compiler`, the runner calibrates
one iteration count, warms both binaries, checks their output checksums and
alternates 25 execution pairs calibrated toward 200 milliseconds. Both binaries
receive the same `argv[0]`, so their paths cannot change PHP argument allocations.
It records every sample and a bootstrap interval
for the median paired ratio in `target/memoir-throughput.json`. A workload fails
when the lower 95% confidence limit exceeds `--max-ratio` (default 1.03).
One workload's improvement never offsets another workload's slowdown. Each
compiler uses its own runtime cache and bridge archives. Timing failures retain
the partial report. Shared-runner noise and synthetic workloads still limit what
a passing result establishes.

For standalone closed programs, the compiler can prove that managed owner
retirement cannot invoke PHP. Eval, callable dispatch, coroutines, FFI, external
declarations, user stream wrappers, resource values, signal callbacks and class
destructors decline this proof. Memoir uses the program's policy only for exact
managed-owner release entry points. Other cleanup callbacks retain their handler.
Shared and static libraries always retain protection because their host can
supply owners outside the compiler's closed program. The original release
dispatcher still owns refcounts, deferred deep release and GC bookkeeping.
The same proof lets persistent global/static drains omit PHP destructor discovery
and the final callback-driven root rescan. They still clear each published owner,
run its original release dispatcher and perform terminal cycle collection.

Destructor cleanup walkers also carry a proof for each owner step. Frame-only numeric
slots are cleared inline, statically numeric owners and raw string storage use direct
steps, and ordinary Mixed slots inspect their current tag before choosing a direct
scalar step or a protected step. Reference-bearing locals are excluded from that
inspection because the preceding reference cleanup can invalidate their mirrored
pointer. Boxed strings, objects, containers, references and eval owners retain their
protected cleanup. Direct steps leave the walker's accumulated exception status intact.

Executables reuse the abandoned-main-frame cleanup body for normal shutdown,
including when retirement can invoke PHP. Both paths borrow the same PHP frame and
retire owners in the same order; the normal caller performs the pending-exception
check afterwards. Host libraries and web handlers keep their existing shutdown emission.
This sharing changes code placement, independently of the closed-program release proof.

Cold diagnostic formatters can share their owned string-building sequence too.
The oversized-range formatter retires intermediate strings through Memoir and
returns the final message; the original PHP caller still constructs and throws
the exception. Static method-metadata scans keep the current row in a register
on a mismatch, parking and restoring it only across actual string comparisons.
Memoir continues to supply the row stride and field offsets on every target.
An immutable 64-bucket class-name-length index narrows method-flag lookups to
candidate row pointers. It adds 1024 bytes plus eight bytes per method row,
preserves the original table and relative row order, and stores no runtime string
pointers. Colliding lengths still undergo the original length and case-insensitive
name checks; empty buckets return without dereferencing their row list.

Associative-array construction clears occupied markers in batches of eight entries,
then handles the exact remainder. Arbitrary nonnegative capacities remain valid;
unused key/value payload bytes stay untouched until insertion.

Associative-array deep release skips heap-tag dispatch for unboxed integer values.
Keys still retire first, and every managed value tag retains its original release path.

Private cleanup temporaries whose every writer is proven numeric also use direct
steps. Reference, iterator and escaping-slot accesses decline that proof. When every
destructor owner is statically nonthrowing, normal return emits the same retirements
inline; the abandoned-frame callback remains available for exceptional exits.

Weak native-cell observers keep per-shard occupancy counts alongside their locked
address map. A free whose shard has no registered address avoids the map lock;
collisions still use the full address lookup. Expired tokens count until removal,
and re-registering the same address does not increment occupancy twice. Retirement
queues publish a nonempty flag under their own mutex; drains clear it under that
same mutex, allowing empty polls to avoid locking without losing notifications.

Final frame types can also prove that a provisional local-read owner only guards
a borrowed value. The builder removes its complete retain/store/activation/release
protocol together and excludes the empty slot from owning frame cleanup. Static
locals, references, owning conversions, observable parked results and leases that
must survive replacement of their lending local keep their original protocol.
For a freshly allocated object, a retained store's source guard takes the
allocation's original lease directly. Its unwind record stays live throughout
retirement of the displaced local owner; only the redundant retain/release pair
disappears. Other producers keep the existing acquisition protocol.

The PHP pipeline retains successful byte inputs in `target/memoir-pipeline-corpus`.
CI restores that corpus and rotates a bounded set of historical inputs on each
commit. `semantic/minimize.py SOURCE OUTPUT` reduces a heap leak by deleting PHP source lines, requiring each
candidate to have the same stdout as its PHP execution. It
rejects compiler failures, crashes and PHP diagnostics as replacement witnesses.
This does not add coverage feedback across the compiler process.

`runtime_foreign_owner::NativeAllocationAccount` tracks requested bytes in an
explicit ownership domain, including concurrent owners. Magician uses it for
the known allocation size of transient reflection contexts. Child collections,
allocator rounding and opaque FFI allocations are excluded. Existing unaccounted
owners retain their original size and allocation behavior.

The ninth Kani property checks the production per-slot retirement operation
with arbitrary payload, length, generation and liveness. It has no loop or
registry-length bound. Vector bookkeeping and whole-program execution retain
their separate bounded checks.

From the workspace root on Linux x86-64, use the following checks separately.

```bash
audit=scripts/ci/memoir-audit/semantic
"$audit/check.sh"
"$audit/fuzz.sh" 10000
"$audit/fuzz.sh" replay path/to/input
"$audit/fuzz.sh" minimize path/to/crash
"$audit/native.sh" "$PWD/target/debug/elephc"
"$audit/prove.sh"
"$audit/pipeline.sh"
```

- The semantic check needs Z3 on PATH and the pinned Rust toolchain.
- Fuzzing uses Clang's libFuzzer, LLVM edge counters and AddressSanitizer.
  Its isolated harness compiles the production registry and owner modules.
  The corpus and crash inputs live under `target/memoir-fuzz`. Each input
  ends by retiring every live allocation. Replay a minimized input and
  preserve the failing operation sequence as a regression test.
- The native check needs GCC, GNU objcopy and Valgrind with its headers.
  It runs the original compiled COW fixture and a separately linked diagnostic
  copy. The latter guards both ends of the arena, quarantines and poisons
  freed payloads, and marks them inaccessible to Memcheck. The test verifies
  that an intentional stale read fails and forces exhaustion at each
  allocation in the trace. Undefined-value reports are disabled for static
  libc startup. Invalid-address reports remain enabled. Linux ARM64 additionally runs a direct allocator lifecycle probe.
  Darwin ARM64 uses AddressSanitizer client poisoning and guard pages for
  that probe. x86-64 interposes the allocator in the complete PHP fixture.
  These test binaries are separate from product builds.
- The nightly job runs one million fuzz inputs and nine Kani harnesses.
  Changes to the registry, owner or proof sources also run the proofs and
  ten thousand runtime fuzz inputs on the PR.
  Kani checks the production handle encoding, canonical decoding,
  one-slot removal and generation reuse, and exactly-once foreign release
  through Drop or explicit transfer. The registry proof excludes system
  allocation calls and bounds loop unwinding to six. It does not prove the
  behavior of an unbounded registry. The workflow pins Kani 0.69.0 and
  verifies its archive digest before use.

Two harnesses verify rejection of arbitrary unrelated handles and reuse of both slots in either removal order. Other Kani checks establish independence of two registry slots and a
symbolic generation transition for an arbitrary prior generation. They are
bounded checks of the transition used by an induction argument. They do not
prove an unbounded execution of the whole allocator or compiler.


When changing a lifetime, review each affected backend and exit before
updating the corresponding row. Run both commands from the workspace root.

```bash
cargo test --locked --release --manifest-path scripts/ci/memoir-audit/Cargo.toml
cargo run --locked --release --manifest-path scripts/ci/memoir-audit/Cargo.toml
```

Pass `-- --archive-only --magician-archive PATH` to the second command to
inspect a built Magician archive. Repeat `--magician-archive` for another variant.
The mutation tests remove
or disable individual calls and substitute operands in memory. Executable heap
tests still check the paths taken at runtime. Select assembly fingerprint tests
from the compiled library test list so the web and eval helpers in `src/codegen/`
run alongside the runtime helpers in `src/codegen_support/`.

Magician publishes an owned result through a single-use `RuntimeOwnerOut`.
The called-class query publishes its borrowed pointer and length together
through `BorrowedBytesOut`. During native snapshot cleanup, Memoir takes the pending exception, clears the
slot before invoking cleanup and publishes the surviving owner once.

For `--emit phpext`, each PHP request owns a snapshot of these native writable
regions. The adapter restores snapshots at stable addresses under a module-local
mutex, preserving internal pointers while isolating request heaps and statics.
Native strings and arrays are copied through private transport storage, then
converted using real Zend APIs. Zend allocations and native allocations never
share ownership. Snapshot buffers and partial transport allocations are freed
at their request/call boundaries. See [PHP extensions](../beyond-php/phpext.md).

## Runtime memory regions

```
┌─────────────────────────────┐  High addresses
│         Stack                │  ← grows downward (sp decreases)
│  (function frames, locals)   │
├─────────────────────────────┤
│         (unused)             │
├─────────────────────────────┤
│       Heap buffer            │  _heap_buf: 128MB default (--heap-size)
│  (arrays, hash tables,       │  Free-list + bump allocator
│   objects, persisted strings) │
├─────────────────────────────┤
│ Buffer descriptor registry   │  _buffer_registry: 4097 x 48B
│  (generation-safe handles)   │  index 0 reserved; 4096 usable slots
├─────────────────────────────┤
│     String buffer            │  _concat_buf: heap-sized, scratch pad
│  (temporary string results)  │  Reset at each statement
├─────────────────────────────┤
│ Numeric formatter spill rings│  _itoa_spill_ring: 8 x 32B
│  (bounded scratch windows)   │  _float_spill_ring: 4 x 64B
├─────────────────────────────┤
│   Output capture buffers     │  _print_r_ptr/_cap: growable heap capture,
│  (print_r rendering, ob_*    │  _ob_ptrs/_lens/_caps + handler tables:
│   buffer-stack bookkeeping)  │  64 slots x 8B each (ob buffer bodies
│                              │  are heap-allocated)
├─────────────────────────────┤
│     I/O and stream buffers   │  _cstr_buf/_cstr_buf2, _eof_flags,
│  (C strings, streams, TLS,   │  _stream_*, _http_*, _ftp_*, wrapper/filter
│   wrappers, filters)         │  tables, protocol/service/principal lookup buffers
├─────────────────────────────┤
│ Runtime metadata (BSS/data)  │  _concat_off, _global_argc/_argv,
│  (heap state, counters,      │  _heap_off, _heap_free_list,
│   globals, static storage)   │  _heap_small_bins, _heap_debug_enabled,
│                              │  _buffer_registry_free/_next,
│                              │  _gc_allocs/_frees/_live/_peak,
│                              │  _gc_* lifecycle, timing, and pin state,
│                              │  _exc_handler_top, _exc_call_frame_top,
│                              │  _exc_value, _php_*_handler_*,
│                              │  _magic_set_guard_head,
│                              │  _rt_diag_suppression, _rt_diag_pending_*,
│                              │  _php_diagnostic_*,
│                              │  _rt_unmanaged_ref_borrow_top,
│                              │  _obj_handle_index, _obj_handle_free/_top,
│                              │  _obj_weak_reference_index,
│                              │  _resource_inventory_head/_tail,
│                              │  _json_last_error, _json_active_*,
│                              │  _json_indent_depth, _json_validate_*,
│                              │  _json_decode_assoc, _json_error_*,
│                              │  _fiber_current, _fiber_main_saved_*,
│                              │  _generator_class_id,
│                              │  _print_r_mode/_print_r_off,
│                              │  _vd_ref_prefix,
│                              │  _ob_level/_ob_in_handler/_ob_flushing,
│                              │  elephc_web_capture,
│                              │  elephc_probe_trace_fn, elephc_trace_active,
│                              │  elephc_instr_live_ptr,
│                              │  _include_once_*, _fn_variant_active_*,
│                              │  _elephc_crypto_*_fn, _elephc_bcmath_*_fn,
│                              │  _elephc_tls_*_fn,
│                              │  _elephc_eval_*_fn, ...
├─────────────────────────────┤
│       Data section           │  String literals, float constants
│  (.data — read-only)         │
├─────────────────────────────┤
│       Code section           │  Instructions
│  (.text — executable)        │
└─────────────────────────────┘  Low addresses
```

## The stack

The stack is the primary storage for local variables. See [Introduction to ARM64 Assembly](arm64-assembly.md#the-stack-function-local-storage) for the basics.

### Stack frame layout

Each function has a stack frame. The [code generator](the-codegen.md) calculates the size during compilation by counting all local variables:

```
                         x29 (frame pointer)
                          │
                          ▼
┌────────────┬────────────┬────────────┬────────────┐
│  saved x29 │  saved x30 │   $x (8B)  │   $y (8B)  │ ...
└────────────┴────────────┴────────────┴────────────┘
  [x29, #0]    [x29, #8]   [x29, #-8]   [x29, #-16]
```

- `x29` and `x30` are saved at the top of the frame (positive offsets from `x29`)
- Local variables live at **negative offsets** from `x29`
- Strings take **two slots** (16 bytes): pointer at `[x29, #-offset]`, length at `[x29, #-(offset-8)]`
- The total frame size is always 16-byte aligned (ARM64 ABI requirement)

On the EIR backend the frame also reserves one save slot per callee-saved register that the linear-scan register allocator uses. Eligible scalar PHP locals are promoted to SSA values, so their repeated loads and stores can disappear and loop-carried values can live in registers. The frame still reserves local slots, and address-taken, by-reference, global/static, refcounted, and volatile locals continue to use them. See [The IR](the-ir.md) for scalar promotion and register allocation.

Native return paths share their emitted epilogue by static or dynamic return
ownership. Functions with multiple returns reserve a frame word selecting the
local whose owner escapes. Cleanup skips that local without clearing storage
that a sibling destructor can observe. Dynamic ownership markers move from
their individual spill slots to an aligned temporary stack slot before cleanup,
then return to the private status register after cleanup. This bounds the
number of cleanup plans independently of the number of returns, while keeping
the selected owner, cleanup order and exception handling intact.

### Frame-local numeric cells

Checked integer add/subtract/multiply results may use a 24-byte `mixed` cell in
the current stack frame when codegen proves the entire lifetime cannot escape.
The cell has the ordinary runtime tag and payload but no heap header, and it
must never reach a heap release or outlive its producing activation. Its
overflow branch computes the operation's float result from the original
operands. A proven numeric local also owns one seed cell for raw integer or float
stores, so re-entering a counter loop does not box its seed. References, `eval`, suspension, delayed reads and unknown consumers
retain ordinary heap storage. See
[Frame-local checked numeric cells](the-codegen.md#frame-local-checked-numeric-cells).

### Reused foreach key cells

The key variable of a by-value `foreach` is a boxed `mixed` cell, because a hash key can be
an integer or a string. Binding a new key used to allocate one cell per entry and release
the previous one. For an integer key of a source that is statically a PHP array,
`__rt_mixed_reuse_int_cell` now rewrites the previous cell in place when the key variable
is its only owner (reference count one) and it holds a scalar, so a keyed loop costs one
cell in total. A key that was
copied into an array, another variable, a closure or a property has a higher reference
count and keeps its value while the loop allocates a new cell for the next entry.

### Variable allocation

EIR lowering declares PHP locals and hidden temporary slots before codegen.
`src/codegen/frame.rs::layout_for_function()` then assigns their fixed offsets
from the EIR metadata, alongside SSA backing slots, frame-local numeric cells
and saved registers. The allocation is determined at compile time; there is no
dynamic stack growth for these slots.

For heap-backed values, stack slots also carry compile-time ownership metadata in codegen: `Owned`, `Borrowed`, `MaybeOwned`, or `NonHeap`. This metadata is not stored in the generated binary; it only guides when codegen must retain a borrowed heap value before storing it into a new owner, and which local aliases must not be blindly decreffed yet.

| Type | Stack space | Stored as |
|---|---|---|
| `Int` | 8 bytes | Signed 64-bit value |
| `Float` | 8 bytes | IEEE 754 double |
| `Bool` | 8 bytes | 0 or 1 (stored as 64-bit for alignment) |
| `Str` | 16 bytes | 8-byte pointer + 8-byte length |
| `Array` | 8 bytes | Pointer to heap-allocated header |
| `AssocArray` | 8 bytes | Pointer to heap-allocated hash table |
| `Iterable` | 8 bytes | Type-erased heap pointer for arrays or Traversable objects |
| `Mixed` | 8 bytes | Pointer to a boxed Mixed cell, normally heap-allocated |
| `Void` (null) | 8 bytes | Sentinel value `0x7FFFFFFFFFFFFFFE` |
| `Object` | 8 bytes | Pointer to heap-allocated object |
| `Callable` | 8 bytes | Function pointer |
| `Pointer` | 8 bytes | Raw 64-bit address |
| `Resource` | 8 bytes | Native resource payload, such as a stream descriptor |
| `Buffer` | 8 bytes | Opaque `(generation:u32 << 32) \| descriptor_index:u32` handle |
| `Packed` | 8 bytes | Metadata-only nominal type, accessed via pointer |
| `Union` | 8 bytes | Boxed runtime-tagged payload (same storage as Mixed) |
| `TaggedScalar` | 16 bytes | 8-byte payload + 8-byte runtime tag (tagged null representation) |

### Nonescaping checked numeric results

Checked integer add, subtract and multiply can use a 24-byte cell reserved in the
current function's frame. The cell retains the ordinary Mixed tag and two payload
words. Overflow converts both original integers to double and writes a float tag;
the optimization does not narrow the arithmetic domain or replace promotion with
a fatal error. Frame sizing and instruction emission support all five targets.

Transient producers in one block may reuse a cell after its last payload read,
including reads through transparent ownership copies. A numeric emitter reads
both inputs before writing its result, allowing reuse at that boundary. Values
stored in any local retain dedicated cells, and different blocks do not share.
This limits additional stack use to simultaneously live transient values instead
of the total number of operations in a long expression.

`src/codegen/stack_numeric.rs` proves the complete use graph before frame layout.
Only same-block scalar observations (including the key position of an array or
hash access, which copies the payload into key registers), numeric ordered or
strict identity comparisons, closed numeric producers, ownership scaffolding and
one ordinary local or owned operand slot may consume a selected pointer. Declared
integer returns copy the payload and retain their type check.
Every access to the owning slot must preserve the numeric storage contract. A
borrowed pointer must be converted before that slot is stored or released, or any
producer that can back it executes again. Independent cells may intervene.
Published operand slots require one same-block store, balanced owner records and
final retirement. Their cleanup records remain intact when a property read can
throw, and the dispatcher rejects frame addresses. Returns of the cell,
pointer-valued block arguments, a second
local, container stores and unknown consumers retain heap storage. A string
conversion of the final scalar is an observation: the formatter reads the tag and
payload and numeric tags render into concat scratch without adopting the cell.
Parameters, globals, statics, references, eval storage and suspended activations
do not receive this local storage optimization. Private slots in the executable
main frame use the same complete lifetime proof; global-visible values still retain
heap storage.

Loop-carried numeric slots are lowered with their final Mixed representation from
entry, including arithmetic results copied through another local. Closed numeric
add/subtract/multiply and increment inputs preserve an existing float tag on later
iterations. Counters retain scalar lowering only after a discarded SSA/range trial
proves every update safe; mutually observed counters are proved together, and nested
loop invariants are simplified before the range check. Unknown aliases and dynamic
scope access reject the proof. The proof is per frame slot, and a slot is per
binding: a straight-line reassignment between two different numeric types starts a
new binding (see [Local retyping](the-type-checker.md#local-retyping-and-strict-locals-mode)),
so a counter name reused by a later loop with a boxed seed does not widen the slot of
an earlier, provably integer loop.

A `MixedClone` of a proven numeric value, such as the key snapshot that
`$starts[$cell]--` takes of `$cell`, copies only a tag and payload. Reading a
numeric local into such a clone is therefore an observation, and a clone stored
into one proven local writes that local's own frame cell instead of a heap box.

These frame cells have no heap header and cannot own children. Proven retains and
releases of their SSA pointers emit no refcount calls. A selected local may still
hold a numeric heap seed; its direct Mixed cleanup releases that seed and ignores
frame addresses through the runtime's existing heap-range check. This avoids a
protected destructor callback for values that cannot execute PHP cleanup code.

### Eval subclass property storage

In eval-enabled modules, non-final user classes reserve a GC-visible hash pointer
after their fixed property slots. Eval-declared subclasses use that hash for
additional fields while retaining the native parent's existing field offsets.
The runtime layout metadata includes the tail in allocation, cloning, deep release,
and cycle traversal on every supported target.

This storage capability is separate from `#[AllowDynamicProperties]`. Ordinary
native instances do not gain dynamic-property permission: fallback access to the
extra hash requires a registered eval object. Declared native properties retain
their usual visibility checks. Hash entries own retained boxed cells, and writes
publish COW replacements through the owning hash slot.

### Null representations

elephc has two representations for PHP `null` in scalar slots, selected per compilation by
`--null-repr=sentinel|tagged` (or `ELEPHC_NULL_REPR`). The tagged representation is the
default; the sentinel is the compatibility opt-out.

#### The in-band sentinel (compatibility opt-out)

`null` is represented as the integer `0x7FFFFFFFFFFFFFFE` (`PHP_INT_MAX - 1`). Because every
64-bit pattern is a valid PHP int, this sentinel collides with the real integer
`9223372036854775806`, which is misread as `null` by null checks. Before arithmetic
operations, the codegen checks for this sentinel and replaces it with 0:

```asm
; coerce null to zero
movz x9, #0xFFFE
movk x9, #0xFFFF, lsl #16
movk x9, #0xFFFF, lsl #32
movk x9, #0x7FFF, lsl #48
cmp x0, x9
csel x0, xzr, x0, eq      ; if x0 == sentinel, replace with 0
```

See [ARM64 Instruction Reference](arm64-instructions.md#move-and-immediate) for how `movz`/`movk` work.

#### The tagged scalar representation (default)

Under the tagged representation, null-capable scalar slots use an inline two-word
`{payload, tag}` pair (`TaggedScalar`) instead of the in-band sentinel: the payload travels
in the integer result register (`x0`/`rax`) and the runtime tag in the adjacent register
(`x1`/`rdx`), mirroring the string pointer/length convention. The tag reuses the runtime
value tag scheme (0 = int, 8 = null), so a tagged scalar is word-compatible with a boxed
Mixed cell's tag/payload words. On the stack the payload sits at `offset` and the tag at
`offset - 8`.

Null-capable producers — miss-capable int array reads, `array_pop`/`array_shift` on int
arrays — yield a tagged scalar; consumers (`echo`, `var_dump`, `is_null`, `??`, `??=`,
`isset`, `empty`, `gettype`, casts, arithmetic narrowing, `===` through the Mixed boxing
path) dispatch on the tag word. A plain non-nullable `Int` is statically never null, so its
sentinel checks disappear entirely and the full 64-bit range round-trips:

```asm
; null check on a tagged scalar
cmp x1, #8                ; runtime tag 8 = PHP null
b.eq value_is_null
```

A tagged null carries the sentinel as its payload word, so boxing it into a Mixed
cell produces `{tag 8, sentinel}` words and un-audited consumers degrade
to sentinel behavior. Declared `?int` parameters, returns, and properties are tagged
scalars too under the default mode, so they round-trip the full 64-bit range; a `?int`
property slot stores the payload at its slot offset and the runtime tag at `offset + 8`,
and its literal default must be written as that same `{payload, tag}` pair rather than as
a pointer to a boxed Mixed cell.

**A tagged scalar reaching a `mixed` parameter must be boxed, and the decision is made on the
REPRESENTATION rather than the declared type.** `int|null` is the one union
`PhpType::codegen_repr()` does not map to `Mixed`, so a helper that matches
`PhpType::Mixed | PhpType::Union(_)` as "already boxed" silently covers it too and emits nothing.
The callee then reads the raw payload word as a Mixed pointer, and the caller's own
`__rt_decref_mixed` runs on it — measured as a segfault on `var_export($nullableInt)` whether the
value held an integer or null (#1040). The same shape is worth checking at any other match arm
that treats a union as boxed.

The per-class property descriptors the runtime walkers read (`_class_vd_desc_*` for `var_dump`,
`_class_prop_desc_*` for `print_r`/`var_export`, `_class_json_desc_*`, `_class_serprop_*` for
`serialize`/`unserialize`/`get_object_vars`/`(array)`, and `_class_serpdiag_*` for the
`unserialize` hydration type guard) had the same hole: a `?int` property got
the union's static tag 7, so every walker dereferenced the integer payload as a Mixed cell
pointer (#1503). No static tag can describe that slot, because its tag is only known at run
time, so those descriptors carry `TAGGED_SCALAR_PROPERTY_TAG` (12) instead, and each walker
replaces it with the slot's high word before dispatching
(`emit_resolve_tagged_scalar_property_tag`). `unserialize` writes the `{payload, tag}` pair
back into such a slot, and `__rt_obj_store_prop` first consults the parallel `_class_serpdiag_*`
row: it rejects a boxed tag the declared type does not accept with PHP's catchable `TypeError`,
and rewrites an accepted `int` into a `float` only when the declared type includes
`float` but not `int`; an `int|float` slot keeps the integer. The GC descriptor
(`_class_gc_desc_*`) records the slot as `0`: it owns
no heap reference, and tag 7 there had handed the payload to decref, clone and cycle marking.

An untyped property that no write in the program gives a non-null value stays `Void` in the
checker and holds the in-band null sentinel in its low word. Its descriptors disagreed the same
way: `_class_json_desc_*` called it an int (`json_encode` printed `9223372036854775806`) and the
`var_dump`/`print_r`/`serialize` tables called it a boxed Mixed cell (`var_dump` dereferenced the
sentinel and crashed). They now carry `NULL_ONLY_PROPERTY_TAG` (8, PHP null), which every walker
already renders as `NULL` without reading the word, for a non-reference slot of type `Void` or
`Never` (`property_slot_is_null_only` in `runtime/data/user.rs`). The GC descriptor keeps `0`.
`__rt_obj_store_prop` drops a hydrated value aimed at such a row because the slot has no storage
for it; before, it stored a boxed cell there that the GC descriptor did not own. The row is still
found by name, so the value is dropped and never lands in the object's dynamic-property hash, which
only an undeclared name reaches. A program that can hydrate objects never has such a slot in a
class of its own: the checker types its untyped properties `Mixed` (see the type checker notes),
so the tag-8 row and this drop only apply to programs that cannot reach the unserializer.

Internal invariant check, not PHP behaviour. `__rt_obj_store_prop` stores the parsed value into the
slot the row describes, so the slot must be able to hold that value's representation. For a
declared property the check is PHP's (the `TypeError` of the declared type). For an untyped
property the checker's rule above keeps the slot `Mixed`, which holds everything. A slot that
still has a concrete inferred type can only be hit by a hydration path the checker's walk did not
see (a class the compiler declares itself, or a name built at run time; a dynamic call of a builtin
by name is not compiled today, so no PHP program reaches this at the time of writing), and storing
there would misread the value (a string's address as an int, a crafted integer followed as an
array pointer). The `_class_serpdiag_*` row of such a slot therefore lists the parsed-value tags
that are safe, and any other value raises the same `TypeError` as a declared type
("Cannot assign string to property C::$d of type int"; `null` names a null-only slot).
`untyped_slot_accepted_mask` (`runtime/data/user.rs`) derives the set from the slot's storage type:

| slot storage            | safe parsed tags | reason |
|-------------------------|------------------|--------|
| `int`                   | int              | the payload word is the value; null has no representation (the null sentinel is a legal int) |
| `float`                 | float            | an int would be read as double bits; there is no int-to-float coercion |
| `bool`                  | bool             | |
| `string`                | string           | pointer and length |
| `array<mixed>`          | array            | the parsed hash is rebuilt as a boxed-element list |
| `array<T>`, `T` raw     | none             | the rebuilt list holds boxed elements, readers expect raw `T` |
| assoc array of `mixed`  | array            | the parsed hash is stored as is |
| assoc array, raw values | none             | as the raw list |
| object                  | object, null     | the null pointer is the null of an object slot; the class is not checked, as for a declared object slot |
| null-only (`Void`)      | null             | the slot owns nothing; a parsed null is dropped, anything else raises |
| callable                | none             | a parsed value is never a callable descriptor |
| `mixed`, boxed union, inline `?int` pair, reference cell of `mixed` | all | the box is stored as is; the `?int` arm turns a non-int into null |

A reference slot follows the type of the cell it points to. The checker's own refinement keeps
the matching rule for runtime-named writes (`refined_untyped_store_tags` in
`codegen/lower_inst/objects/runtime_property_writes.rs`: int, string, float, bool, object, and no
array or callable).

### Pointer values

Pointers are stored as raw 64-bit addresses. An opaque pointer and a typed `ptr<T>` value have the same runtime representation; the type tag only exists in the checker. Null pointers use address `0x0`, and dereference helpers explicitly trap on null via `__rt_ptr_check_nonnull`.

A `?ptr<T>` uses the same word, with PHP `null` as address `0x0`. A PHP local that receives `null`, packed record addresses and pointers at different points gets that pointer-word frame slot too (`pointer_word_storage` in `src/ir/builder.rs`) instead of a boxed Mixed cell. The slot type is final only after the whole body is lowered, so codegen writes a `null` stored into such a slot as `0x0` and reads the slot back as the null sentinel where lowering knows the local holds `null`. Lowering types the local `?ptr<T>` where it can be either: at `if` merges, from a `?ptr<T>` loop contract the checker records for a local that enters a loop holding `null`, and after a null-only local is bound to a `?ptr<T>` by-reference parameter.

### Buffer handles, descriptors, and payloads

A `buffer<T>` local stores an opaque 64-bit handle rather than a payload or header pointer:

```
Bits 63..32  generation (non-zero u32)
Bits 31..0   descriptor index (1..=4096)
```

The static `_buffer_registry` contains a reserved descriptor at index zero plus 4096 usable 48-byte descriptors:

```
Offset  Size  Field
  0      8    payload pointer
  8      8    logical element count
 16      8    element stride
 24      8    generation slot (low u32 used)
 32      8    active marker
 40      8    free-list successor index
```

`__rt_buffer_resolve` validates the handle index, non-zero generation, active marker, and exact generation match before length, read, write, or free paths use descriptor metadata. `buffer_new<T>()` allocates exactly `length * stride` payload bytes from the compiler-managed heap and zeroes only that payload. `buffer_free()` marks the descriptor inactive before releasing the detached payload. Reusable descriptors enter the `_buffer_registry_free` list and receive a new generation for their next lifetime, which keeps stale aliases invalid after slot or heap reuse. A descriptor whose u32 generation reaches its maximum is retired instead of wrapping to zero.

Whole packed-element assignment lowers to `BufferSet` (or `BufferSetResolved` after
optimization) and copies the packed class's complete stride through
`src/codegen/lower_inst/packed_record_copy.rs`, shared with nested packed-field stores.
The assignment checks the destination handle and index; a source element read checks its
own handle and index before supplying its address. The copy allocates nothing and does no
reference counting: nested records and padding are bytes, while pointer fields retain their
addresses. Typed pointer sources use the null guard and require caller-managed liveness.
Resolved packed stores remain call-clobbering for register allocation, unlike scalar stores.

Buffers created inside `eval()` do not use `_buffer_registry`. Magician uses Memoir's thread-local registry (`crates/elephc-memoir/src/eval_buffers.rs`) with the same lifecycle: `buffer_new()` publishes a zeroed `calloc` payload of `length * 8` bytes in a slot and answers the handle `(generation << 32) | (1 << 31) | slot`, `buffer_len()` and `buffer_ptr()` resolve the handle before reading the slot, and `buffer_free()` unpublishes the slot before freeing the payload, so a stale alias dies with the same `use of buffer after buffer_free()` fatal. Bit 31 keeps eval handles disjoint from compiled descriptor indices, generations stop at `2^31 - 1` so every handle is a positive PHP integer, and a slot that reaches that generation is retired.

### Fiber stacks and scheduler state

`Fiber` objects own native stacks rather than borrowing the caller's stack. The runtime allocates each fiber stack through `mmap` (256 KiB usable by default, plus the guard page), protects the bottom 16 KiB with `mprotect(PROT_NONE)` as a guard page, and stores both the mapping base and total mapped size in the Fiber object so `__rt_fiber_free_stack` can later return it with `munmap`.

Saved native frames also enumerate the actual owning entries of their materialized
eval scopes through `__elephc_eval_scope_visit_owners_v1`. The Rust handle itself
is opaque foreign storage. Each visible owned entry exposes the address of its
native cell-pointer field, while borrowed and unset entries contribute no edge.
The callback shares the collector's slot-identity context, invokes no PHP and
changes no owner counts. Its inventory matches scope cleanup's owned entries.

Magician's byte-fragment and included-token parser entry points use a temporary
16 MiB stack through `stacker::grow`. Cold parsing can therefore start on a small
native Fiber stack. The stack is selected explicitly because native context
switches do not update the operating-system thread's stack bounds. Parsing calls
no PHP and returns its owned program before interpreter execution begins; PHP
suspension and saved-frame ownership continue on the native coroutine stack.

The currently running fiber is tracked in `_fiber_current`. When execution switches away from the main stack, `_fiber_main_saved_sp`, `_fiber_main_saved_exc`, and `_fiber_main_saved_call_frame` preserve the main stack pointer, exception-handler chain, and activation-record cleanup chain. The main context also saves its magic-setter guard and deep-release GC suppression. A suspended Fiber stores the same state inside its object payload (`saved_sp`, `own_exc_head`, `own_call_frame`, `own_magic_set_guard`, and `own_gc_release_suppressed`), so `__rt_fiber_switch` restores the execution context belonging to the selected stack.

Every compiled function prologue also consults `_stack_limit`. The main-thread
floor, derived from `RLIMIT_STACK`, is retained in `_stack_limit_main`; Fiber and
Generator switches replace the active value with their guarded-stack floor and
restore the main value on return. Reaching the floor raises the compiler's
maximum-call-stack fatal instead of falling through to a raw guard-page fault.

String offset reads return a borrowed one-byte view into their receiver. If the receiver is an
owned temporary, EIR lowering acquires the selected byte before releasing the receiver, so a
property, array element, or call result can be indexed without leaving a dangling view.
A byte needed after another expression is materialized before that expression runs, so
replacing the source cannot invalidate a pending key, comparison, dispatch, or call operand.
When acquiring or persisting a present byte view, the backend stages that byte on the stack
before calling the string helper. This prevents preceding payload bytes from masquerading as
a transferable concat allocation header. Empty and missing views bypass byte staging so the
string helper preserves its sentinel behavior.
For a byte selected from a heap-backed concat temporary, acquisition copies that byte
independently and the receiver release frees the concat block only while it still carries
`CONCAT_TEMP_HEAP_KIND`. A full-string store that already adopted and retagged the block
keeps its owner. Explicit yielded keys are boxed before their temporary byte owner retires;
the resulting single-use Mixed box transfers into the generator before suspension.
Silent `empty()` string probes use PHP string truthiness, including the one-byte string `"0"`.

Pending concat operands and computed array keys are published across an operand window when
its EIR effects include a catchable throw or a warning that can call a throwing user error
handler, or the window contains a direct throw terminator. Lowering
first discovers those effects, then persists fresh transient strings and places the owner
records before the window, retiring them after the consumer. This covers whole strings as well as persisted byte views;
non-throwing scalar windows introduce no owner slots that could inhibit integer sinking or CSE.

Ordinary property increment/decrement captures a boxed scalar union, such as
`?float` or `int|float`, in compiler-managed hidden storage. The capture clones
the old scalar cell before the property changes, and an operand-owner record
protects it across a throwing write. A postfix result acquires its own owner
before the snapshot is retired. Concrete scalar captures keep their existing
storage, and opaque or object operands retain their ordinary dispatch path.

## The string buffer (scratch pad)

```asm
.comm _concat_buf, <heap-size>  ; heap-sized scratch buffer (default 128 MB)
.comm _concat_off, 8        ; current write offset (reset per statement, to the frame base)
```

The string buffer (`_concat_buf`) is a heap-sized scratch region (default 128 MB, matching the configured heap budget) used by string operations such as `itoa`, `ftoa`, `concat`, `strtolower` and `str_replace`. Each operation writes its result at the current offset and advances the offset.

**The buffer is reset at the start of every statement — to the frame's inherited base, not necessarily 0.** Strings in the buffer are temporary: they live only for the duration of one statement's evaluation, *plus* (for an argument passed into a call) the lifetime of the callee. See [Cross-call slice arguments](#cross-call-slice-arguments) below.

### How it works

Within a single statement like `echo strtolower("HELLO") . " " . $name;`:

```
_concat_buf:
┌──────────┬──────────┬──────────────┬──────────────────┐
│  "hello" │  " "     │  "hello Joe" │  (free space)    │
└──────────┴──────────┴──────────────┴──────────────────┘
 offset=0    offset=5   offset=6      _concat_off = 17
```

Each sub-expression writes its result further into the buffer. After the statement completes (echo writes to stdout), the next statement resets `_concat_off` back to the current frame's base offset (0 in `main`).

### Cross-call slice arguments

A string operation returns a *borrowed slice* into `_concat_buf` (a pointer + length), not a heap copy. When such a slice is passed **as an argument** to a function, method, or closure, the callee runs its own statements — and resetting `_concat_off` all the way to 0 would overwrite the caller's slice bytes before the callee could read them.

To prevent that, each frame records, on entry, the `_concat_off` value it inherited from the caller (the high-water mark below which the caller's live slices sit). That value is the frame's **base**: per-statement resets restore `_concat_off` to the base rather than 0, so the callee's own concatenations append *above* the caller's slices instead of clobbering them. `main` (and other root contexts) have a base of 0, so their behaviour is unchanged. The cursor is also saved/restored around each nested call so the caller can keep concatenating after the call returns.

A consequence is that `_concat_buf` usage grows with the depth of nested calls that are *holding live slice arguments* (each frame reserves its caller's region). The arena tracks `--heap-size`, so this is bounded by the program's configured memory budget rather than a fixed 64 KiB cap.

### Copy-on-store

When a string result is stored to a variable (e.g., `$x = "a" . "b";`), the codegen calls `__rt_str_persist` which copies the string from the concat buffer to the **heap**. This ensures:

- **Variables always point to heap memory**, never into the scratch buffer
- **The buffer can safely reset** without invalidating stored values
- **Hash table keys** are also persisted to heap (via `str_persist`)

Transient adoption accepts only an exact live allocation base. The allocator records each
8-byte payload granule in `_heap_live_bases`, a bitmap using one byte per 64 heap bytes.
Allocation sets the base bit, free clears it before reuse or coalescing, and web arena reset
clears the used bitmap range before resetting `_heap_off`. The probe checks alignment, range,
the complete transient kind and the live-base bit in constant time. User-controlled bytes
before an interior substring cannot impersonate a heap header, and unrelated heap blocks
never need to be scanned.

### Outgrowing the buffer

Sized producers reserve a destination through `__rt_concat_reserve`. It
returns scratch while the result fits and a heap block when it does not.
`__rt_concat_publish` advances the cursor only for scratch-backed results.
`chr()` reserves one byte before storing it. The IPv4 and platform formatters
stage their output and copy the measured length through the same reservation
path. Integer and float formatting have dedicated spill rings, so they can
render during allocation failures. Incremental producers such as `implode()`
and `stream_get_contents()` can move their existing bytes into a larger heap
block through `__rt_concat_grow`.

A builder that concatenates three or more fragments replaces one transient result with the
next through Memoir's concat-owner transactions. The static-fragment form protects the new pair,
retires the superseded heap fallback, and ignores a predecessor that still lives in scratch. The
temporary-fragment form additionally retires formatter output such as `__rt_itoa` digits after
the concatenation consumes them. Diagnostic builders, including Throwable messages, must not
reproduce either spill and release sequence in compiler emitters.

The printf-family ownership descriptors match that storage boundary. `sprintf()` and
`vsprintf()` return bytes from a formatter reservation that is independent of every argument;
the output variants return only a non-heap byte count. This lets EIR publish fresh value
arguments in Memoir's exceptional owner ledger while `%s` dispatches user `__toString()` code
or rejects a non-stringable object. A caught conversion error therefore retires the direct
object, or the temporary values array and its children, through the same cleanup protocol as
other throwing runtime calls.

A `.` result (and the `__rt_concat_grow` producers) that outgrows the buffer is stamped `CONCAT_TEMP_HEAP_KIND` instead of heap kind 1: like a scratch slice it has no owner that frees it, and the first consumer that persists it, a store or an `Acquire`, adopts the block in place by retagging it as an owned string rather than copying it, which is what keeps `$s .= ...` from duplicating a large accumulator on every append. That takeover is only safe while nothing else will release the same block. A user function that may return its argument hands the block back as its call result, an owning temporary the caller releases, so before such a call the caller claims a fresh transient argument (a `.`, interpolation or scalar-to-string result, never a builtin view such as `substr($s, 0)` or `$s[0]`, which points into a live string) with `EnsureOwned` (`__rt_str_claim`): the block is retagged as owned without a copy, every later persist duplicates it, and the argument is released after the call unless the callee returned it (`ReleaseUnlessAliases`). Without the claim, `$x = id($big . "b")` stored a block that the release of the call result then freed.

This is a bounds check, not an optimization. A producer that skips it writes straight past the current reservation into adjacent runtime state, which corrupts data silently in a CLI program and faults in a `--web` worker. The arena is sized by `--heap-size`, but it is still a fixed budget for one statement: every producer must reserve or grow instead of writing at a pointer it did not own. `implode()` used to do that (issue #515).

### Implications

- **Bounded usage.** Because the buffer resets each statement, only one statement's worth of string operations needs to fit in the configured arena, plus the slice arguments held by any enclosing calls on the current stack (see [Cross-call slice arguments](#cross-call-slice-arguments)). The arena follows `--heap-size` (default 128 MB), and a result that does not fit takes the heap fallback above rather than overflowing. A result larger than the configured budget reports a controlled capacity fatal.
- **Scratch copies.** Concatenation writes a new slice into `_concat_buf`, or a new heap block when the result outgrows the buffer. That scratch path leaves existing string bytes unchanged. In-place extension is the consuming heap append in [Performance characteristics](#performance-characteristics): a unique kind-1 buffer whose right-hand side does not overlap it.
- **Scratch only.** The buffer is strictly temporary. Anything that needs to survive goes to the heap.

## The heap

```asm
.comm _heap_buf, 134217728  ; 128MB buffer (configurable via --heap-size)
.comm _heap_off, 8          ; current bump allocation offset
.comm _heap_free_list, 8    ; head of the general free block linked list
.comm _heap_small_bins, 2048 ; 256 x 8-byte heads, one per exact payload size 8..2048
.comm _heap_bin_marks, N     ; heap/16 + 2 bytes: one "parked in a bin" byte per granule
.comm _heap_consolidated_frees, 8 ; _gc_frees at the end of the last allocator consolidation
.comm _heap_debug_enabled, 8 ; heap-debug toggle
.comm _gc_collecting, 8     ; cycle collector re-entry guard
.comm _gc_release_suppressed, 8 ; suppress nested collection during deep free (bit 0); bits 1-2 track parked releases
.comm _free_pending, 8      ; head of the dead containers parked for the enclosing cleanup frame
.comm _gc_mark_active, 8    ; an outermost marking call is visiting the worklist
.comm _gc_mark_stack, 8     ; off-heap marking worklist (plus _count and _capacity), freed at the end of every collection
.comm _gc_allocs, 8         ; allocation counter
.comm _gc_frees, 8          ; free counter
.comm _gc_live, 8           ; current live heap footprint in bytes
.comm _gc_peak, 8           ; heap high-water mark
```

The heap (`_heap_buf`) is a 128 MB region by default (PHP's default `memory_limit`) for dynamically-sized data — arrays, hash tables, objects, and persisted strings. It uses a **free-list + bump hybrid allocator** with segregated small-block bins for the hottest tiny allocations.

### How heap allocation works

Every allocation has a **16-byte header**: two 32-bit fields for block size and reference count, followed by an 8-byte uniform heap-kind tag:

```
┌───────────┬────────────┬────────────┬──────────────────┐
│ size (4B) │ refcnt (4B)│ kind (8B)  │  user data ...   │
└───────────┴────────────┴────────────┴──────────────────┘
       header (16 bytes total)          ← pointer returned to caller
```

The size is stored at header offset `+0`, the reference count at `+4`, and the heap kind tag at `+8`. New allocations start with refcount `1`; typed constructors then stamp the kind as `1=string`, `2=indexed array`, `3=assoc/hash`, `4=object`, `5=boxed mixed`, `7=concat temporary`, `8=reference cell`, and `9=callable descriptor`, while raw helper buffers remain `0`. Compact runtime-thrown Throwable payloads (exception/error objects allocated by throw paths) are stamped kind `6=throwable`; the uniform release dispatchers (`__rt_decref_any`, `__rt_object_free_deep`) accept kind `6` and release it through the object path. Generator frames are stamped as kind `4` object blocks because `Generator` is a built-in class with a custom payload layout.

On x86_64 the 8-byte kind word also carries an ownership marker: the ASCII bytes `"ELPH"` in its high 32 bits. Every x86_64 heap stamp goes through the shared `codegen_support::sentinels` helpers — `x86_64_heap_kind_word(low_bits)` builds the full word (magic + packed kind/COW/value_type low bits) and checkers compare against `X86_64_HEAP_MAGIC_HI32` — instead of hand-typed immediates. Refcount and free helpers ignore pointers whose header does not carry the marker, so foreign or static pointers silently opt out of refcounting. For array/hash containers, the low 16 bits of the kind word are persistent metadata: the low byte is still the heap kind, indexed arrays still pack their runtime `value_type` in the next byte, and bit 15 is reserved as the persistent copy-on-write container flag. Higher bits remain transient collector metadata.

Throwable subclasses with properties or constructors supplied by a user-defined
ancestor keep ordinary object storage. Their inherited `Error::__construct` and
`Exception::__construct` bodies use the typed EIR `object.throwable_initialize`
operation. It consults the receiver's previous-slot descriptor, installs owned
replacement fields, then releases displaced owners. The same constructor can
therefore reinitialize a compact native Throwable or an ordinary eval/subclass
object without mixing raw previous pointers and nullable Mixed cells.

Mixed add, subtract and multiply borrow their raw operands from 24-byte cells on
the 16-byte-aligned temporary stack for the duration of that single runtime call.
A cell has the usual tag/payload layout and its operand's own runtime tag, but no
managed heap header. Only these read-only intrinsics may receive it: they must not
retain, release, store or return its pointer. Their result remains a fresh owned
heap cell, including after integer overflow promotes to float. Codegen lends every
unboxed operand on either side this way except a raw pointer, so a `TypeError` for
an array operand unwinds without losing a heap box. Boxed increment and decrement
use the same loan for their integer delta. No caller-visible value, reference
binding or loop type proof changes.

Deep release of objects, indexed arrays, hashes, Mixed cells, and callable
captures contains destructor exceptions in a native cleanup boundary. Each
cleanup frame keeps a pending exception chain, completes the remaining child
releases, frees its container, and restores the enclosing GC suppression state
before propagating. The typed-property unset bridge has a versioned Throwable
output argument so this propagation returns to Magician as an eval exception
instead of jumping across Rust frames.

Deep-release GC suppression is saved with its Fiber or Generator when that
coroutine suspends. The resuming caller regains its own suppression state, so a
paused destructor cannot block collection on the caller's stack. Resuming the
coroutine restores its pending release protection before cleanup continues.
The collector-wide `_gc_collecting` flag remains global across stack switches
to prevent reentrant collection while the collector itself closes a coroutine.

`__rt_cleanup_invoke` can release a validated scalar Mixed cell without creating
a new jump buffer. It first authenticates the exact `__rt_decref_any` callback,
managed heap storage, a live owner count, the Mixed heap kind, and an int, float,
bool, or null runtime tag. It invokes that same callback pointer, so ordinary
refcounting and collector sweep suppression remain authoritative. This path
reports no new exception and preserves the enclosing pending exception state.
A separate proof authenticates the exact `__rt_decref_array` callback and a
live indexed array with logical length zero. Reserved capacity owns no child
slots, so the original dispatcher can release that array without a new handler.
Hash-promoted storage, nonempty arrays, strings, objects, resources, reference
cells, unknown tags, and other callbacks use the protected cleanup boundary.

Dynamic eval creates its activation context before synchronizing the caller scope,
but may postpone native catalog registration for a proven numeric-only fragment.
The execution proof also requires every retained local and global scope value to
be a trivial scalar, so context destruction cannot invoke a callback before an
upgrade. Generated eval opts into a separate deferred-aware entry point; the
existing execute ABI retains eager global-class synchronization.
The proof accepts only straight-line numeric expressions, stores and returns with
existing int/float cells (or fresh numeric locals). Undefined reads, nonnumeric
values, reference/global/typed bindings, native symbol use, calls and other syntax
require the complete catalog before PHP executes. Replacing a nonnumeric cell also
fails the proof, because releasing it could invoke a destructor or callback.
A guard before scope synchronization also requests metadata if replacing any old
cell could invoke PHP, or if an indirect or typed binding needs validation. Both
guards share one registration transaction. A later fragment upgrades the same
context without replacing its scope or handlers.
Until that upgrade, numeric-only execution also postpones global class imports, so
native declarations retain their usual position before dynamic declarations in
introspection. A completed catalog is still shared by module generation and thread.

Interpreter value releases and native-call argument cleanup use a versioned
release boundary with an owned Throwable accumulator. Releasing a group finishes
every element and preserves earlier destructor exceptions in the resulting chain.
The release status reports only a newly caught exception, separately from that
accumulator. An earlier pending throw must not turn successful temporary cleanup
into a failure that interrupts native by-reference writeback.
The eval object-edge callback returns that owned exception box to native code;
it never propagates by jumping out of the Rust registry iteration.
Scope replacement, unset, and free similarly return exceptions through versioned
Rust entries. Native adapters propagate them only after the scope mutation or
complete scope retirement has finished; cleared native cleanup slots prevent
reentrant unwinding from consuming a retired scope or local owner twice.
Promoted local reference cells follow the same rule: detach the owner before
releasing the payload, contain any payload exception, and free the cell before
propagating. This applies both to explicit retirement and function epilogues.

A frame slot, and the reference cell promoted from it, has one representation for the whole
body. A by-reference parameter with a raw layout (`int`, `float`, `bool`, `string`, `?int`, a
written `array<...>`) receives the address of that storage, so it must not be a boxed `Mixed`
payload. A later statement can still box the slot (`[&$x]`, `use (&$x)`, `$x++`), so
`src/ir_lower/reference_storage.rs` records each such argument and refuses the conflicting ones
after the body is lowered. A direct call that passes a boxed local to a `string` parameter hands
over a converted copy, so its refusal is withdrawn when that copy is still live and current at the
call and the callee's EIR proves it only reads the parameter before running other code.

Object-owned property reference cells use heap kind `8`, with their payload type
in header bits `8..14`. Their two payload words remain the value's low word and
its high word or string length. Class GC descriptor tag `11` identifies these
owned cells. Exact `mixed` constructor-promoted references acquire an object owner
for the actual caller cell. Borrowed eval argument slots first share a persistent
PHP reference wrapper with a new owned native cell. The constructor publishes the
retained binding before releasing its allocation-time placeholder. For other
constructor-promoted references, class GC descriptor tag `12` indicates a
conditional owner. The low word always holds the original argument address.
The high word equals `1` only when Memoir verified and retained a managed
reference cell. Borrowed frame and array addresses keep a zero marker.
Cloning, cycle collection and destruction check that marker before treating
the address as a cell. An omitted argument uses a managed cell whose caller
lease ends on return or unwind. The property's lease ends when it is rebound
or the object is destroyed.
When eval stages an existing PHP reference for a native boxed reference parameter,
an unconstrained binding uses a managed descriptor-`7` cell retaining that same
wrapper. Duplicate arguments share one cell lease. Native reference returns and
constructors can retain the cell beyond the staging frame. Retirement uses the
protected generic release boundary; it never frees a Rust pointer slot retained
by a callee. Generic contracts and by-value fallback arguments keep detached
temporary staging and validate their writeback before publishing it.
Numeric and named variadic marker writes update the wrapper's child, as do native
builtin outputs. A property write fetch clones and replaces that child before
releasing the old box, preserving the wrapper used by escaping eval aliases.
A call temporary created for a property whose declared type has a single raw storage
shape (`int`, `float`, `bool`, `false`, `string`, or `array<T>`) sets its header flag bit
`19` and appends four metadata words after the payload: a static diagnostic-suffix pointer
and length, a declared-type acceptance code, and a reserved word. The callee's
`StoreRefCell` guard reads that metadata before coercion and raises PHP's reference-form
`TypeError` when the source cannot bind to the property. Bare `array`, nullable, union,
object, and `mixed` properties keep the ordinary two-word copy-in/copy-out cell because
their storage collapses to a boxed shape. Ordinary local and variadic cells leave the flag
clear, so their layout and release path are unchanged.
Each alias owns the cell separately from the contained value. Rebinding acquires
the new cell before retiring the previous local, which may own the source object.
Cloning separates a singleton cell and shares one with live aliases, excluding
temporary collector pins when making that decision.
Object-to-array projection follows the same visible-owner rule. A shared owned
`mixed` cell acquires its persistent PHP wrapper before `get_object_vars()` or an
array cast retains that wrapper. This also preserves native aliases in programs
that never export the property to eval. A singleton reference projects an
independent value when neither the native cell nor its PHP wrapper has another
visible owner.
The serialization row separately marks eligible exact `mixed` backing storage.
Projection uses that capability before creating a wrapper; a constrained union
that also uses boxed storage retains its existing representation until its
property type sources can accompany the shared reference.

Scalar reference readers authenticate a canonical cell through the allocator's
exact live-base index, heap kind `8`, descriptor `7`, and a live kind-`5` wrapper
with nested tag `7` and reference marker `1`. Raw frames, interior addresses,
uninitialized cells and raw `Iterable` payloads retain their existing ABI.
The shape probe returns a borrowed wrapper and runs again on every read rather
than caching a result across PHP callbacks. Typed scalar and union promotion
still requires the matching assignment validators and property-source lifecycle.
JSON and serialization/rendering rows separately mark owned scalar cells eligible
for that shape check. Borrowed constructor slots have no such flag. These leaf
walkers preserve their raw payload path and resolve a canonical scalar child as
Mixed, without calls or unrelated register clobbers. Object projections recover
the original managed cell before testing its visible owners; an interior wrapper
child address must never be used as a cell header. Shared canonical scalars then
retain the wrapper, while singleton wrappers copy their PHP value. Raw scalar
projection never creates a wrapper through this path.
A separated canonical cell contains a new persistent wrapper. Its descriptor
remains `7`, so flattening the wrapper into a scalar value box would violate the
physical shape required by scalar readers.

The native type-source metadata ABI identifies each physical property binding
with a distinct generation token. Clone bindings remain separate even when they
name the same cell and validator. Rebinding, unset and arena reset invalidate old
tokens. The native rebind ABI preserves a registered binding's immutable
declaration while moving it to a newly published cell, without registering
unknown storage or retaining the displaced cell. Native iteration copies records
without keeping a borrowed iterator across PHP re-entry. Records own and
dereference no receiver, cell, value or validator address. Binding hooks must
remove each source after the receiver destructor and before releasing its cell;
ordinary reference parameters add no property source. Publisher and lifecycle
wiring is required before this registry can enforce typed canonical references.
Selected EIR declaration callbacks have an explicit native-validator function role.
User assembly emits immutable, aligned descriptors containing the native entry,
class identifier, physical slot index and static flag. Owned instance binding
rows contain a byte offset and descriptor pointer for each physical slot,
including hidden parent-private slots. Borrowed slots have no owned-instance row;
static declarations keep a separate descriptor namespace. Metadata emission
rejects callbacks with PHP argument conventions. These rows are available for
native lifecycle hooks to register the physical bindings.
Weak indexes select sources by exact native cell or canonical PHP wrapper. Several
cells may name one wrapper, and each physical property still contributes its own
source token. Native hooks bind a property before reporting its authenticated
wrapper shape. An unknown cell retains no address association, and removing its
last binding clears that association before allocator reuse. Shape changes update
the metadata epoch. A subsequent assignment queries from the start so an older
source that joined the target wrapper after the previous snapshot is visited.
A cursor from an earlier physical state does not describe the current source set.
An unchanged metadata epoch does not prove that a native cell stayed raw across
PHP re-entry; callers must recheck physical shape and previously unmatched cells.

In a selected native-validation runtime, Mixed promotion authenticates the cell's
current wrapper and reports that association to every registered binding of the
cell. Property unset publishes its fresh uninitialized cell, rebinds the existing
physical declaration to that cell, reports its current shape, then retires the
displaced cell. The old wrapper therefore loses that property's constraint
before a displaced destructor can assign through a surviving alias. Promotion of
the replacement reports its new wrapper without registering unknown storage.
These index mutations run no PHP and own no values. A rejected mutation aborts
instead of allowing assignment with stale constraints. Runtimes without the
capability emit none of these registry calls.

Selected object allocation registers physical rows after all owned cells are
initialized. Runtime by-name allocation registers after its property initializer
thunk and before returning the object to hydration or reflection callers. Clone
registers the completed copied cells as distinct bindings in both the shared
boxed runtime adapter used by PHP `clone` and eval, and direct EIR clone emission,
including when an external alias makes both objects share one cell. The final
object walk unregisters each owned reference row immediately before releasing
its cell. Other properties retain their constraints until their own iteration.
The walk begins after resurrection checks, so a destructor that saves `$this`
retains its original sources. The web boundary resets the registry after PHP
shutdown callbacks and before recycling arena addresses. Static storage and the
remaining typed native/eval call surfaces still need their complete lifecycle
and ownership handoff before automatic canonical activation is enabled.

The versioned native validation coordinator prepares property candidates without
publishing a destination. It copies and physically checks the initial matching
source set before PHP, then each selected property receives the same detached
original RHS exactly once. Removing a property during its `__toString` does not
undo that assignment's coercion or the already selected property checks. Newly
attached sources constrain later assignments. The coordinator never rereads a
receiver or cell after PHP; copied declaration validators outlive their receivers.
It checks agreement after each coercion, before invoking a later source, and
transfers one owned result to the publisher. Failure and conflict retire every
candidate. Unchanged type acceptance
retains the original cell so accepted `NaN` and recursive arrays do not require a
non-reflexive or recursive value comparison. Native callbacks must contain throws
before returning through Rust, keep probes/comparison free of PHP re-entry, and
consume discarded candidates without starting a collection safe point. The caller
keeps the original RHS and reference alive throughout validation. The generated
publishers, protected callbacks, invisible keepalive pins and binding lifecycle
still need integration before typed canonical references can be enabled.

Native validation roots use caller-owned 32-byte records containing previous and
next links, an owner pointer, and its authenticated allocation kind. Static boxed
constants have kind zero and never grant permission to read an allocation header. Each record retains one boxed
value or native cell owner. Cell clone and projection checks exclude native-cell
roots as well as the wrapper roots excluded by value-sharing checks. Sharing
checks subtract these artificial owners before deciding whether a PHP reference
has another visible owner. The checks scan only
active validation records and do not call PHP or acquire another owner. Records
can retire in any order, allowing interleaved suspended activations. A record is
unlinked before protected generic release can run a destructor. A final native
cell root releases its descriptor-selected child and allocation. A cell kept alive
only by temporary pins also contributes no visible owner of its boxed child.
Sharing checks count each such cell once, even with several pins, and continue to
count its child while a real native parameter or property binding owns the cell. Web request reset clears
the registry before cleanup can inspect a retired request stack. Generated
publishers still need to enter and leave these roots on every path; cancellation
must retire a record before releasing its activation's stack.

The native coercion adapter invokes a descriptor's explicit two-argument C entry
inside `__rt_cleanup_invoke`. It clears the candidate output before calling user
code, transfers one owned Mixed result on success, and contains a thrown native
exception in the context's second word. The caller's active exception is restored
separately. A context that already owns a contained Throwable stops before another
validator runs. The descriptor entry must return a boxed owner without PHP hidden
argument collectors or scalar-result markers. Scalar, array, iterable and native
object declarations, including nullable and union types, have callbacks generated through the typed EIR
`reference.property_coerce` operation when
`ir_lower::enable_native_reference_validation` selects the capability. Ordinary
lowering emits no unused callbacks for the opaque-eval class catalog. Selection
is idempotent and validates the resulting EIR. They borrow their two inputs and return one
owned boxed candidate. Context bit zero selects assignment-site strictness;
strict assignments preserve exact members and permit integer-to-float widening.
Weak candidates reuse the property guard's coercions and diagnostics. An explicit
`mixed` declaration contributes the unchanged original candidate: it can conflict
with a float or string source that would coerce that original value. An untyped
property contributes no declaration constraint. Reference
object candidates use the shared native class-acceptance plan; eval-defined
class ancestry remains part of the activation audit. Reference
errors name the original physical declaration independently of candidate storage
or receiver class, including hidden parent-private slots and inherited statics. The
native ABI harness calls a generated callback through the protected adapter.
Instance binding hooks register these callbacks for completed physical cells.
Canonical store lowering transfers a contained raw Throwable back to the native
exception chain only after the publisher has retired its temporary roots.

The native operation callbacks authenticate a source's current physical binding
through `__rt_reference_cell_canonical`, compare borrowed PHP candidates, and
retire discarded candidates through `__rt_cleanup_invoke`. The comparison output
is a four-byte C `int`. Protected retirement accumulates a contained Throwable in
the same context slot as coercion and returns status two across the Rust ABI.

The optional `native_reference_validation` capability emits
`__rt_reference_validate_native` and links the standalone `elephc_reference`
bridge independently of the eval runtime. Its cache identity uses bit 16. The native bridge builds the
version-one 48-byte operation table and borrows the publisher's context, roots
and 72-byte outcome through the Rust call. The ABI fixture registers a real weak
source and exercises weak success and strict failure through generated EIR.
Production publishers still need to select this capability when their lifecycle
and commit paths are connected.

`__rt_reference_commit_native` consumes a validated boxed candidate and publishes
its owner before protected retirement of the previous child. A pending validation
exception consumes the supplied candidate without changing the wrapper. Failed
wrapper checks also retire the candidate. The caller keeps its context, wrapper
and original RHS rooted through the operation and propagates a contained
Throwable only after retiring those roots. The ABI fixture checks successful
publication and an unchanged value after strict rejection; generated property
publishers still need to call this primitive from their complete lifecycle paths.

`__rt_reference_publish_native(context, wrapper, owned_rhs, outcome)` combines validation
and commit for a canonical reference. It consumes and detaches the original RHS before
callbacks, roots that snapshot and the wrapper with invisible leases, and passes
the same snapshot to every declaration validator. With no matching source, it
publishes a separate owner of the snapshot. A chosen candidate is removed from
the outcome before commit consumes it. The rooted commit entry publishes the
candidate, then takes and releases the snapshot lease before retiring the old
child. Keeping an extra RHS owner across that retirement can delay an incoming
object's destructor when the displaced destructor overwrites the new value.
Callers must transfer their RHS owner and clear its unwind parking slot before
entry. Both roots are unlinked and retired under the protected context on every
completed validation path. The helper returns the
status and conflict metadata without raising a PHP exception across Rust or
leaving stack records linked. The ABI fixture checks weak coercion, strict
rejection, unchanged RHS representation, source removal and an empty root list.
Two executable regressions also verify incoming destruction inside the displaced
destructor and a Stringable snapshot destructor observing the published string
before its exception returns through the protected context.
On an inconsistent conversion, the publisher constructs an owned `TypeError` in
`context.pending` before releasing the last RHS snapshot lease. A throwing RHS
destructor can then chain that error as its previous exception. A conflict returns
status three with that pending error; a newer cleanup throw returns status two.

When an attached native reference is flushed into eval, codegen first probes its
current canonical wrapper. Eval retains that wrapper directly, preserving its
actual PHP tag and shared identity even when the native parameter's legacy
physical payload type is scalar. Raw or unpromoted cells still box their typed
payload through the ordinary fallback.

AST effect and exception analysis treats writes through reference parameters or
known aliases as fallible. Their property constraints can reject the original RHS
or invoke a Stringable callback. Callable summaries, constant-flow pruning and
catch elimination install the same lexical reference-parameter scope, so a
same-frame handler survives even when the RHS itself is a scalar literal.
Pre/post increments and decrements preserve those validation catches too.
Direct closure calls and closure aliases install their own reference parameter
and capture scope while summarizing the body.

This helper remains behind the explicit capability until property lifecycle and
store lowering select it together.

Lowered `StoreRefCell` instructions preserve the original RHS and carry an
explicit PHP bool operand for assignment-site strictness. The physical alias
type remains separate. With the explicit capability selected, lowering first
authenticates a managed canonical cell and passes the original boxed RHS and
source mode to the publisher. Unpromoted and borrowed raw cells retain the
legacy conversion path; hand-built EIR with only the RHS retains that path too.
An optional third operand borrows the source expression's unwind parking slot.
The canonical path clears and retires that extra owner while the replacement
box still keeps its payload alive, before publication can run a displaced
destructor. Normal post-store cleanup then observes the empty parking slot.
Optimizers preserve this slot's address identity. Mutating container writeback
keeps its existing consuming or acquired-owner convention.

Native function parameter flags carry physical boxed-reference storage separately
from declared PHP types and tagged nullable integers. Normal function object
references use the normalized Mixed ABI. A closure descriptor can instead expose
a raw object or container payload and receives detached concrete-box adaptation.
Only a physical Mixed pointer slot can share the live staging wrapper.

Eval-to-native Mixed argument staging initially keeps each temporary cell through
an invisible root whose stable record is owned by Rust. Foreign mutation of the
record uses `UnsafeCell`; the record remains allocated until the root is unlinked.
Cleanup takes the root owner without running PHP, then retires that owner inside
the eval ABI's boxed Throwable accumulator. A destructor cannot bypass Rust
cleanup or leave a record referring to retired foreign storage.

Eval method and constructor bridges share one callable argument resolver. Each
site supplies its borrowed boxed callback and active eval context explicitly;
the resolver preserves the existing static, receiver-bound and dynamic adapter
ownership rules. A selected native invokable descriptor returns directly without
falling through into dynamic adapter allocation. A successful cast transfers its
fresh descriptor owner into a private bridge collection. The normalized argument
array keeps the original callback alive; its owner does not cover that descriptor.
The collection has a fixed native cleanup record, so it survives partial argument
staging and is drained when a suspended Fiber frame is retired. Normal and failed
bridge exits unlink this record and drain every descriptor under a protected
cleanup boundary. Each node detaches before retirement, and cleanup exceptions
return as pending native Throwables through the Rust bridge's usual failure path.
The record's pure GC visitor enumerates each node's descriptor slot. The native
kind-zero nodes themselves are outside the cycle collector's graph. Counting
their descriptor owners as edges of the saved Fiber prevents an unreachable
Fiber cycle from appearing to retain an external descriptor root.

Source argument evaluation has its own owner in addition to native staging.
Reference candidates carry shared Rust provenance for that exact owner; ordinary
value arguments use their existing cleanup without a shared allocation. After
binding and argument-container construction, registered AOT functions and callable
descriptors replace matching source leases with pending owned roots. These roots
remain PHP-visible through adapter coercion. After acquiring a formal parameter,
native entry consumes the extra source owners naming that exact cell and retires
its staging root. The parameter now owns the cell independently, so unsetting the
last PHP binding runs its destructor at the unset, inside the native callee.
A nested call using another native cell over the same PHP reference cannot claim
the pending outer argument. Retiring the exact staging root cancels pending
associations before its cell address can be reused. Pending bindings remain
visible while later argument expressions and coercion callbacks execute.
The original argument boundary unlinks consumed source records or retires still
pending owners in the original cleanup position, including after throws and while
other arguments run destructors. Repeated take of a consumed staging record is
inert. Eager generator parameter validators acquire a temporary owner without
claiming source or staging roots before the constructor captures the arguments.
Repeated values keep distinct lease records, while forwarded metadata can refer
to the same lease without retaining or releasing it twice.

A native frame owns an incoming managed reference cell in a hidden owner slot
for each regular by-reference parameter. The cell is authenticated before its
owner is acquired; borrowed frame addresses leave the hidden owner empty.
`unset`, normal return and unwinding retire that parameter binding independently
of the caller and property owners. Hidden owners are appended after every ABI
parameter slot, preserving argument positions. Variadic reference marker arrays
keep their existing container path.

Direct source-function calls pass eligible plain exact-Mixed properties through
their live cell. A synthetic argument owner is visible while later arguments
evaluate, so a later `clone` observes the pending PHP reference. Its tagged
48-byte cleanup record keeps the owner-slot address at offset 16 and the final
call's incoming stack pointer at offset 32. The record has no backtrace reader.
Immediately before native entry, codegen activates only the owners named by that
call's EIR operands. Parameter acquisition authenticates the cell and transfers
the matching owner by clearing the caller slot before publishing the callee's
owner. `unset` can therefore detach the formal parameter without an artificial
caller binding preserving sharing. Nested calls use distinct activation keys;
an exception before entry retires the pending owner through normal unwinding.
Other call surfaces retain the existing independent parameter-owner path.

Constructor, instance-method and static-method bridges likewise preserve an
existing Mixed PHP wrapper instead of copying its child into detached staging.
Native stores update that wrapper's child, and return cleanup releases the
activation lease without legacy payload copyback. Call-local exact-Mixed
reference defaults acquire a persistent wrapper before a constructor can retain
them. Raw typed bridge slots keep their concrete-value writeback path.

Resolved reference-returning callees produce two distinct things at the `return`,
and keeping them apart is what makes the boundary correct. `AcquireRefCell`
materializes the returned cell address ONCE and publishes it as a typed `Pointer`
SSA result; the return terminator transports that snapshot. Separately, when the
address owns a managed cell, the retained owner goes into a `ReturnRefCell` lease
slot: normal return transfers it, while an exception during epilogue cleanup
releases it. Each return site has its own lease, so a caught exception from an inner
return's `finally` can resume the outer return without losing its owner. Normal
epilogue cleanup transfers only the lease named by the selected snapshot and retires
the cancelled pending returns; exceptional cleanup retires every lease.

A reference return acquired under a native handler or `finally` also publishes its
lease slot through a fixed 48-byte cleanup record in the PHP frame. An exception
that cancels this return clears and releases the lease before entering a surviving
same-frame catch. An outer pending return lies below the inner handler's saved
activation boundary, so an inner cancellation leaves that outer lease attached.
The record uses the ordinary owner-slot cleanup and GC visitor. It does not move
the temporary stack: receiver and foreach records retain their original addresses.
Removing one of those older temporary records splices its exact address out of the
activation chain while preserving newer fixed return records. Normal frame teardown
removes the remaining records after transferring the selected lease.

Because the returned reference is the snapshot rather than a re-read of the
variable, a `finally` that rebinds the returned variable and falls through cannot
change what was returned. This mirrors PHP, which materializes the reference with
`MAKE_REF` before the finally rather than re-reading the variable afterwards.

An accepted by-reference return source is either a MANAGED cell whose ownership
transfers with the address, or an EXACT bounded active borrow whose ultimate consumer
copies the pointee before any cleanup can run (see the `array_walk()` exception below).
Everything else is refused. For the managed transfer, a promoted property slot already
holds a cell; an ordinary addressable local is promoted in place first, which preserves
the variable's identity.

That promotion uses the DECLARED result's payload representation, not the local's
narrower inferred storage: a concretely typed array local inside an `: array` function
widens to `Mixed` before its cell exists, because the caller dereferences the cell with
the declared shape and a later write through either alias has to keep meaning.
For a concrete declared result, storage is staged in a dedicated typed local before promotion,
then the original name is attached to that cell. This keeps the payload independent of
the source slot's final frame layout, which can become `Mixed` after a nullable store
lowered earlier or later in the function. A consuming container conversion receives an
independent retained payload; alias publication can then retire the source slot without
releasing the conversion's result a second time. Storage that other aliases ALREADY share cannot
be re-shaped that way, so it is checked instead
of widened:

- A by-reference parameter's storage belongs to the caller. A payload representation
  disagreeing with the declared result is refused at compile time.
- An object property's slot is shared by every holder of the object. When the receiver's
  class is statically known, a disagreement is likewise refused at compile time. When it
  is not (a `mixed` receiver, or the `$this` of a `Closure::bind` closure), the check
  moves into the guarded `LoadPropRefCellChecked` lowering, which decides PER CANDIDATE
  CLASS after the runtime class-id dispatch: a compatible class loads its cell, and an
  incompatible one raises a catchable `Error` BEFORE any pointer is published, so the
  receiver and its other aliases are untouched. Rejecting every `Mixed` receiver instead
  would break the compatible classes that reach the same function.

Compatibility is representation, not identity: two object classes share one pointer
layout and are interchangeable here, while container element layouts are part of the
payload and are compared recursively.

Eval-to-native reference arguments also carry their physical storage shape. Native free
function parameter registration uses reference flag bit0 for by-reference binding and
bit1 for the compiled inline nullable-integer layout. A nullable PHP type alone does not
select that layout, because the legacy null representation can use boxed storage instead.
Inline nullable integers stage both `[payload, tag]` words under invoker source shape12.
Marker value reads box the actual tag from the second word; writes publish the replacement
value's tag there. Native writeback rebuilds the caller's boxed value and marks it dirty,
including a change between integer zero and null. Ordinary reference flags0/1 retain their
existing storage policy.

Before materializing an eval scope, visible ref-bound locals are checked for unboxed
indexed-array and associative-array value layouts in both their logical type and preserved frame type. A container
conversion can change the logical view while another native alias still expects the original
element representation. Such aliases receive an explicit lowering refusal; a top-level PHP
array tag is insufficient proof that a normalized replacement has compatible elements.
Union members and nested container views are checked, while already boxed Mixed aliases keep
their supported path. Literal scope barriers restrict this check to their actual write names.

Signature-unknown descriptor calls widen fresh, promotable caller locals to boxed `Mixed`
before making their reference markers, including arguments of runtime-named methods. Existing
shared aliases keep their physical layout. The selected invoker checks that layout before
publishing an address: inline nullable integers require source shape12; a `Mixed` parameter
requires a real box. Legacy source tag7 also describes raw `Iterable` pointers, so heap kind5
selects a box and kinds2 through4 select raw iterable storage. A layout mismatch raises a
catchable `Error`, rather than interpreting a box's `[low, high]` words as `[payload, tag]`.
In particular, signature-unknown calls box fresh array/object locals too. A runtime-selected
`Iterable` reference parameter refuses those boxes; existing raw `Iterable` aliases still pass.
Forwarding just `box+8` would lose the PHP tag when the callee replaces the container with a
different iterable kind, so supporting boxed callers requires a persistent adapter and retagging.
When a variadic marker points at existing shape12 storage, indexed and named writes accept
only actual PHP tags0 and8. Rejected replacements retire their owned payload before the error,
and neither word of the caller's slot is modified. These refusals are compiler subset limits;
PHP reference parameter types do not constrain later assignments to an untyped local alias.
Shared hashes select shape12 marker writes before copy-on-write can consume the caller's old
hash owner. The write leaves the marker and hash unchanged, so both success and refusal can
use the original header. Unique hashes avoid the preliminary lookup. Callback-capable EIR stores
retain full user-code effects because replacement cleanup can invoke PHP destructors or throw.
Proven typed stores with destructor-free elements, scalar keys and matching replacements refine
those defaults to storage effects before callable summaries are computed. Unknown Mixed stores
keep their callback effects; concat reset analysis still applies its precise operand proof.
For packed arrays with a runtime key, shape12 marker writes also validate and publish directly
before indexed-to-hash promotion, including numeric strings normalized to integer keys.
A refusal therefore leaves the destination owner intact;
successful integer/null writes retain the same marker and retire the full replacement box.
Reference-cell, static and global storebacks acquire a separate container owner for the
consuming helper. Their setter entry marks that owner for retirement on shape12 refusal;
ordinary raw-local transfers leave their stored owner intact. The flag follows already-hash
destinations into the hash setter and stays independent from float-key diagnostic and shared
payload flags, so successful writes retain their existing COW behavior.
Concrete string keys use the same mixed-key writer for every Mixed-element local, including
value copies of reference variadics. Marker validation therefore precedes any consuming
indexed-to-hash conversion, leaving the copy and its owner intact after a refused write.
The refusal creates its pending Error before retiring the rejected value or extra container
owner. Both releases use protected cleanup, preserving the original Error in the previous
chain if a destructor throws and completing the remaining cleanup before propagation.

Native nested writes through ArrayObject and ArrayIterator use a private storage selector
when the concrete offset getter is inherited from the internal SPL implementation. It first
locates or inserts a boxed null slot, separates the raw values array in its property, and then
detaches and returns the stored Mixed child for write. No PHP reference is created in the
backing arrays, so getArrayCopy and object clones keep their normal value semantics. The
runtime table checks the actual getter owner; an overridden offsetSet alone does not change
the selector, while a user offsetGet keeps its own value or reference behavior. Read warnings
and attached selection use independent mode bits, including across the boxed-key owner record.

A nullable local returned by reference with a non-null object result is checked before
promotion to an object-payload cell. The original local name stays attached, including
during `finally`. A boxed replacement is checked and unboxed before publication, with
its own object lease. This fixed representation cannot accept a later null or other
incompatible replacement: it raises an explicit `TypeError` instead of changing the
cell layout behind the caller's reference.

A source that is none of the accepted shapes is refused during lowering with a source
diagnostic instead of being lowered as a value. Those refusals describe this lowering's
subset, not PHP: PHP does return references to array elements and to other
reference-returning calls, PHP's references carry no payload type at all, and the
refusals exist only because no owning cell can be transferred for them yet.

Because a by-reference return's guard can throw, an OWNING temporary receiver is rooted
in the call-operand-owner chain across both the guarded cell load and `AcquireRefCell`,
and retired exactly once after the snapshot is published. A borrowed receiver (a plain
local or parameter the caller still owns) is never rooted and never released there.

`Closure::bind(fn &() => $this->prop, $newThis, ...)` has a direct specialization for
reference assignment. Ordinary by-value calls through its descriptor copy the pointee
into `Mixed`; that value does not transport an alias. The closure
literal is lowered once, in source order, with the bound property's type as its result
type and its `$this` capture boxed as `Mixed` whatever scope the literal was written in.
The bound descriptor is then a second `closure_new` over that same compiled function whose
only capture is the receiver's box. That descriptor OWNS the box, and the direct call
borrows it, so the descriptor owns one receiver reference: releasing the closure releases the
box, which releases the receiver, which is where its destructor runs. The literal's own
descriptor is rooted across receiver and scope evaluation and retired afterwards, and the
bound descriptor is staged in its own owner slot before either root so it stays reachable
while those retirements run destructors.

A by-reference function whose declared result is missing runs no return-coverage
analysis in the checker, so an inferred non-void one can still fall through. The
result register carries a cell ADDRESS the caller dereferences and may alias, so
that path raises the same catchable `Error` rather than handing back the null
placeholder a by-value return would use.

Provenance the frame cannot see is settled at run time. A function returning its own
by-reference parameter may have been handed an array-interior address by its caller,
which the owner lookup answers zero for. `AcquireRefCell` therefore fails closed:
a zero owner raises the catchable `__rt_borrowed_reference_return_error` rather than
retaining nothing and publishing a null or soon-to-be-freed interior pointer. The
message is separate from the `array_walk()` borrow escape so the diagnostic matches
the program that raised it.

That owner-zero rule has exactly one accepted exception, and it is checked against
the runtime rather than assumed: an address that is an EXACT node of the active
unmanaged-borrow chain is a live boxed `array_walk()` element. Nested reference
relays are permitted while that borrow is active: the frame that publishes the address
is not necessarily the one that consumes it, and what bounds the lifetime is the active
walk itself, not the identity of the direct caller. The ULTIMATE consumer (the
descriptor invoker or the walk that owns the borrow chain) copies the final pointee
into an owned `Mixed` before releasing the element, so each relay is accepted with NO
lease and still transports its own snapshot. Every other owner-zero address, including
an ordinary array element relayed through a by-reference parameter, still fails closed
rather than escaping with no bound at all, and the separate escape guards that reject
publishing such a borrow into a property, a promoted constructor property or a closure
capture are unaffected.

The caller either adopts the lease for reference assignment or acquires the
contained value and retires the lease. Both adoptions happen immediately after the
call, before argument temporaries, evaluation intermediates or an owning receiver
are retired.

A reference assignment needs the lease to survive longer than that adoption point:
it still has to retire the previous binding of its target and publish the alias, and
both can run a throwing destructor. Its staging local and ref-cell owner slot are
therefore declared and PUBLISHED in the call-operand cleanup chain BEFORE the source
expression is lowered, so the record nests outside every argument root the call
publishes and is detached only once the alias owns the cell. A same-frame `catch`,
which runs no whole-frame cleanup, still releases the payload exactly once. The
record's cleanup discipline follows the slot: a ref-cell owner always uses the
generic `__rt_decref_any` entry, which dispatches heap kind 8 to
`__rt_reference_cell_release`, never the callable-descriptor entry its payload type
would otherwise select.

A by-value use of the same call publishes its own staging on the same terms, and
for the same reason: the copy can only be taken once the caller's argument
temporaries, evaluation intermediates and owning receiver have been retired, and
each of those runs a destructor that can throw. Until then the lease is the only
owner of the pointee, so its record is published before the arguments are
evaluated and detached only after that cleanup, keeping the chain strictly LIFO.
The payload is loaded at that point and the lease is retired immediately
afterwards. The load is a COPY, not an alias of the lease: a boxed `Mixed`
pointee is cloned rather than retained, because the lease keeps the callee's own
mutable box and a later write through the same reference mutates it in place.
Every other refcounted payload keeps the plain retain, which is exactly PHP's
copy-on-write by-value array copy and preserves the alias and reference-writeback
behavior a later write through the cell relies on. This is the same rule a
by-value `return` of a reference-cell read applies, so the resource special case
is handled by the runtime clone.

Publication of that staging is mandatory, not opportunistic. Every call site
resolves its callee signature BEFORE evaluating arguments, so there is no path on
which a by-reference-returning call reaches its adoption point without a published
record; lowering fails closed instead of falling back to the immediate unrooted
copy it used to take.

Owned by-value arguments of a reference-returning call are rooted like any other
call's, including a fresh container materialized for an omitted by-reference default,
so a throwing callee cannot strand them. Actual reference places stay unrooted
because their storage belongs to the caller.

A reference assignment is only accepted when the SELECTED lowering adopted such a
lease. A declared by-reference signature is not sufficient on its own, because a
call routed through a dynamic descriptor invoker receives an owned boxed copy while
the invoker retires the cell; binding that result would read a payload word as an
address, so lowering refuses it.

Refusals are collected in a thread-local sink that `lower_program` drains before
validation. Collection is rollback-safe: the speculative region `stmt::repr_fixpoint`
lowers and discards rolls its refusals back with it, and the guaranteed final lowering
of that region records them again.

Callable operands follow the same publication rule as call arguments. A callable
descriptor's callback is published before the argument container is built, because
building it runs PHP expressions, and a freshly evaluated callback (a callable
array holding a `new` receiver, or a computed function name) is owned by nothing
else. The callback record nests outside the container record and is retired last.
An immediately invoked closure literal is called directly through its captured
values rather than its descriptor, so that unused descriptor is published for the
duration of the call and retired afterwards instead of being abandoned. A
statically resolved extern or builtin callable runs the same argument ledger and
the same post-call argument release as the identical direct call. The statically
lowered `array_map()` fast path publishes its partially built result and reloads
the current pointer after every push, and it applies only to source elements whose
evaluation cannot be observed, because it interleaves element evaluation with
callback invocation while PHP evaluates the whole source array first.

Descriptor invocation also carries the physical caller's scalar-binding mode,
independently of where a callable was created. Its hidden frame-owned profile
preserves legacy weak class ids and global `-1`; strict profiles encode
`-class_id - 3`, including global `-2`. The native boundary and invoker forward
that same word across throws and nested calls. Source-sensitive builtin wrappers
select strict or weak EIR paths from it, while the `clone()` wrapper decodes the
original scope before checking hook visibility. No mutable global carries this
state. Weak Stringable union preparation copies and roots the source cell before
invoking `__toString()`, then retires both source and converted-string leases.

Argument containers are published the same way whether they are built from a
signature or not. A `call_user_func()` / `call_user_func_array()` container is
rooted for its whole construction and reloaded from that slot after every
insertion, because an insertion can reallocate the payload and because a later
argument expression can throw while the container is the only owner of everything
already inserted.

Those builders are TOTAL. Every argument shape has a container form: named
arguments build a boxed hash, anything else builds an indexed array, and a spread
mixed with named arguments merges into the same hash with runtime numeric keys
(PHP requires unpacking to precede explicit named arguments, so the positional
numbering stays contiguous). Declining a shape after the callback has already been
evaluated is not an option: the caller's fallback would evaluate that callback
expression a second time and run its side effects twice. For the same reason a
callback whose storage shape has no descriptor arm reuses the value that was
already lowered rather than returning to the caller, and the bound-closure
lowerings decide their whole structural shape before emitting anything.

A call's own owned result is staged as well. Retiring the argument roots, the
evaluation intermediates, the argument container, a descriptor callback or an
owning receiver all run PHP destructors that can throw into a `catch` in the SAME
frame, and until the staging holds it the result is only an SSA temporary that no
record can see. The staging slot is a one-shot owned temporary that the frame
prologue zero-initializes; it is published BEFORE every operand root of that call,
the result is MOVED into it right after the call with no extra retain, and it is
popped LAST, because the runtime's operand scope is a plain LIFO stack that cannot
detach an arbitrary named record. On the normal path the slot is CLEARED rather
than released, which transfers the single reference back to the expression's
consumer; on the unwind path the record releases it exactly once, before the catch
body runs. The slot is declared with the exact result type the call is emitted
with. Only heap-bearing results publish heap-owner records. A rejected call can leave
a scalar result slot uninitialized, and heap cleanup must never interpret its bits
as a pointer. For heap-bearing results, two further cases are deliberately excluded:
a by-reference-returning callee, whose
result is the transferred cell the reference staging already owns, and a callee
whose summary says its result may be one of its arguments, because that argument's
release is guarded by a runtime alias comparison and rooting both would release one
shared reference twice.

Ordinary descriptor calls box the referenced value before releasing the cell.
Cell-owner lookup validates allocation boundaries before adopting an unknown
pointer, so borrowed frame and inline-array addresses never become heap owners.
That lookup scans allocation headers after the fast kind/range rejection; known
property aliases retain directly without this scan.

Plain local overwrites and `unset()` also retire the previous slot owner before
calling its release helper. The EIR retirement operation records that local
mutation and the observable effects of a potentially throwing destructor.

Property element removal fetches separated storage with `PropGetForWrite` and
removes the key in place. It never stores a container back after releasing the
removed value, because that value's destructor may replace the property or throw.
Owned receiver expressions and keys stay in unwind-visible EIR operand slots.
If key conversion can invoke a warning handler, native lowering retains a snapshot
owner of the selected hash in a temporary cleanup scope. After conversion, another
live owner allows this snapshot to be retired before deletion, preserving ordinary
destructor interleaving. A detached hash keeps its snapshot through deletion or
exception unwinding. The old property value is never stored back.

Property element writes (`$o->items[$k] = $v`, `$o->items[] = $v`) into an indexed
array or hash slot use the same fetch. `PropGetForWrite` lends the property's own
separated container, borrowed, and the write helper mutates it in place. The
previous lowering read the property, took a second reference and stored the result
back, so every write found a shared container, copied all of it and freed the old
one: filling a property was quadratic. The slot's reference is now the one a split
or growth consumes, so the backend only publishes the pointer the helper returns,
without retaining or releasing anything, and only when it differs from the pointer
the helper was given. An indexed array that grew or a table a warning handler
shared during key conversion is relocated before any element is released, so a
changed pointer is always safe to publish. An unchanged pointer is not written
back: an overwrite releases the replaced element last, and that element's
destructor may write or replace the same property. A hash key whose conversion
can report a diagnostic re-reads the property after the conversion, so the write
targets the container the property holds then. One write keeps the copying shape: a
boxed `mixed` value stored into concrete element storage (`array<string, string>`,
`array<int>`) is converted inside the write itself, and that conversion can call
`__toString` or raise a warning whose handler replaces the property and frees the
borrowed container. That write therefore takes its own reference, writes to the
private copy and stores it back with `PropSet`.

The runtime element writers keep the matching order. `__rt_hash_set`,
`__rt_array_set_refcounted` and `__rt_array_set_mixed` store the replacement into
the entry or slot before they release the overwritten value, and do not touch the
container afterwards. A destructor that runs from that release therefore reads the
new element, and may grow or replace the container, as it can in PHP.

When a boxed property holds an `ArrayAccess` object, the native
`__rt_mixed_object_offset_unset` helper retains the selected object across dispatch.
A callback may clear the supplying property while still using its receiver. The
helper guards this receiver before entering PHP or an SPL offset conversion that
can invoke an error handler. PHP methods borrow the original boxed key, so a
second guard protects that key during the method call. Normal cleanup retires the
key before the receiver; an escaping throw releases both through the shared
activation chain. SPL helpers consume the original key themselves and apply
their own offset conversion rules. `OffsetUnset` carries conservative callback
effects because these methods and warning handlers can observe or mutate PHP state.

Ordinary executable PHP frames and library frames both publish exception-cleanup
activations. Each PHP catch saves the current activation as the unwind stop, so
the catching function and its callers keep their live local owners. The unwinder
detaches each younger, abandoned activation before running its
callback. That callback clears local owners before release and contains each
destructor exception, preserving the original exception chain while finishing
the remaining locals, reference cells, and eval handles. Cleanup of a frame must
not depend on the program being built as a shared library.
Descriptor invokers also bound native calls, not only eval callbacks. An escaping
exception releases all acquired argument owners and any interrupted return value;
further destructor exceptions are accumulated before native propagation or the
eval ABI's null-result return.
An eval-declared destructor's receiver lease is separate from the owner being
released. Even when the destructor throws, that final owner must still be consumed;
the runtime release preserves the pending exception and collects any further child
destructor exceptions before returning to eval.

Native local synchronization gives the eval scope an independent snapshot owner.
Container and Mixed parameters expose their active copy-on-write shadow under the
PHP parameter name, not the inactive ABI entry slot or the internal `#cow` name.
Reload acquires the replacement, publishes it into raw or reference-cell storage,
then releases the displaced native owner, including unchanged cells and missing
entries. By-value parameters that eval can replace own their initial frame values;
by-reference parameters continue to use the caller's storage. String reloads
persist exactly once, including casts that initially return scratch bytes.
Global reload follows the same publish-before-release rule for both ordinary
Mixed cells and web superglobals with raw string, indexed-array, or hash storage.
An unchanged pointer still replaces an independent owner; an unset entry must
retire the previous payload before leaving an empty global slot.

A callable parameter returned as `Mixed` receives a separate boxed descriptor
reference. The caller must still retire a temporary callable argument after the
call, even when the return-alias summary is conservative. Returning a raw
`callable` keeps the separate transfer rules for that representation.

The runtime routine `__rt_heap_alloc`:

1. **Pop the exact size-class bin** — `_heap_small_bins` holds one chain head per 8-byte payload class from 8 to 2048 bytes (`HEAP_BIN_MAX`); the head for payload `n` sits at offset `n - 8`. A request up to 2048 bytes pops the head of its own class: one load, no scan.
2. **Walk the general free list** — if the bin is empty, or the request is larger, check the address-ordered free list (first-fit). If a block with `size >= requested` is found, either unlink it whole or split it. A split remainder with payload up to 2048 bytes enters its exact bin, like an ordinary freed block; a larger remainder stays in address order on the general free list. Then reset the allocated block's refcount to 1 and return it.
3. **Bump allocate** — if neither free path fits, allocate from the end of the heap: write size and refcount=1 to the header, advance `_heap_off`, return user pointer.
4. **Split a larger binned block** — if the bump would exceed `_heap_max`, the bins above the request are searched (at most one load per class) and the first valid block is split like a free-list block. Exact bins never split on their own, so without this step free memory parked in other size classes could not serve the request.
5. **Consolidate and retry** — if no larger binned block exists, `__rt_heap_consolidate` merges every free block (see below) and the allocation is retried from step 1. The pass is skipped when `_gc_frees` still equals `_heap_consolidated_frees` (nothing freed since the previous pass, so nothing to merge). Only a skipped pass, or one that changes nothing, ends in the fatal "heap memory exhausted" error.

Minimum allocation is 8 bytes (to fit the next pointer when the block is later freed). A split requires room for a new 16-byte header and at least eight payload bytes. Its free header has reference count and kind zero and belongs to exactly one chain. Moving that already-free remainder into a bin does not count as an allocation or free and does not change live bytes.

### Consolidation

Binned blocks are not coalesced when they are freed, which is what keeps allocation and free O(1) however many blocks are free. `__rt_heap_consolidate` merges them later, in one pass linear in the heap:

1. Every block reachable from a bin or the ordered list is marked free (a sentinel in its kind word), and the bins and the list are emptied.
2. One walk over the tiled heap, from `_heap_buf` to the bump end, merges each maximal run of marked blocks under one header. A run reaching the bump end lowers `_heap_off`; any other run goes back to its exact bin (on an allocation retry) or onto the address-ordered list.

Only blocks reached from the bins or the list are merged. A live block whose refcount is momentarily zero during a release is never marked, so it is never touched. `gc_mem_caches()` runs the same pass, listing every run so the bins end up empty, and returns the bytes it took out of the bins; it adds no free events.

### How heap freeing works

The runtime routine `__rt_heap_free`:

1. Read the block size (32-bit) from the 16-byte header at `user_pointer - 16`
2. If the block is exactly at the bump tail, shrink `_heap_off` immediately
3. Otherwise, payloads up to 2048 bytes are pushed onto the exact bin for their size, so a later allocation of the same size reuses them without scanning anything
   Web-mode frees first validate exact membership in the allocator live-base bitmap;
   duplicate detection does not scan the cached chain. Heap-debug bin marks and full
   chain validation remain available for diagnostics.
4. Larger non-tail blocks are inserted into the general free list in address order and merged with adjacent free neighbors. Only a merged block ending at the bump frontier starts a tail search, which repeatedly trims the now-free tail chain back into `_heap_off`; other insertions skip that scan
5. Free blocks reuse the same 16-byte header, clear the kind back to `0`, and then store the next pointer immediately after it: `[size:4][refcnt:4][kind:8][next_ptr:8][...unused...]`

The variant `__rt_heap_free_safe` validates that the pointer is within `_heap_buf` range before freeing — safe to call with garbage, null, or `.data` section pointers.

### Reading heap usage inside a program

`memory_get_usage(bool $real_usage = false): int` returns live native heap bytes.
`memory_get_peak_usage(bool $real_usage = false): int` returns their high watermark.
Both include allocator rounding and the 16-byte header of each live block, including
internal runtime allocations. Released blocks stop contributing to live usage even
when cached for reuse. In-place growth updates the same byte counters without
counting as a new allocation.

With `real_usage: true`, both functions return the full fixed arena capacity selected
by `--heap-size`, including its free space. The arena is reserved in BSS for the
lifetime of the program. This value is neither resident set size nor the bump offset.
`memory_reset_peak_usage(): void` resets the live-byte watermark to current live
usage. It cannot shrink the arena, so the reserved-byte peak stays constant.

The elephc extensions `memory_get_allocations(): int` and `memory_get_frees(): int`
read cumulative successful allocation and release counts. Reusing a cached or
free-list block counts as an allocation. These counters survive peak resets and
are hidden by `--strict-php`. All five native operations take constant time and
allocate no memory, allowing before/after samples around frame phases. See
`examples/memory-phases/main.php` for a 10,000-entity example.

These measurements cover `_heap_buf`, not concat scratch, stack storage, other
BSS buffers, libc allocations, or Rust bridge and interpreter allocations. In
`eval()`, the functions sample the same native heap before boxing their result.
Eval argument/result cells and callable machinery can themselves allocate, so
interpreted measurements include that overhead where it uses the native heap.

### Heap debug mode

Passing `--heap-debug` enables additional runtime verification without changing normal ownership behavior:

- `__rt_heap_free` rejects duplicate insertion of the same block into the free list (`double free`). For a binned size this check is O(1): `_heap_bin_marks` keeps one byte per 16-byte heap granule, set when a guarded free parks a block in a bin and cleared when the block leaves it (allocation, consolidation, the `--web` reset). The bin is scanned only when the mark is already set, which a double free and a rare stale mark both explain. The `--web` heap guard uses the same check.
- `__rt_incref` / `__rt_decref_*` reject zero-refcount heap blocks before mutating them (`bad refcount`)
- `__rt_heap_alloc` / `__rt_heap_free` validate the ordered free list plus every exact size-class bin chain and trap on out-of-range, overlapping, cyclic, mis-sized, or merely-adjacent free blocks (`free-list corruption`)
- `__rt_heap_free` poisons freed payload bytes with `0xA5`, so stale raw reads stand out immediately in debug repros
- process exit prints a heap-debug summary with alloc/free counts, live blocks, live bytes, a leak summary line, and the live-byte watermark since the latest explicit or request reset
- non-clean summaries also report up to 64 live block headers: heap-relative offset, total bytes, heap kind, and reference count, without printing payload contents

When one of these checks trips, the program exits with a fatal heap-debug error instead of continuing with corrupted allocator state.

In full-reset `--web` mode, the next request reclaims the previous PHP heap arena after typed cleanup. This bulk release brings cumulative frees up to cumulative allocations and resets live bytes and their peak watermark to zero for the next request. Per-request counter differences therefore describe the current arena, not blocks already reclaimed by earlier resets.

### When memory is freed

- **Variable reassignment**: when a heap-backed local/global/static slot is overwritten, codegen releases the previous owner through the appropriate runtime path (`__rt_heap_free_safe` for persisted strings, `__rt_decref_*` for refcounted arrays / hashes / objects). When a store inside a loop is lowered before a later store has widened the slot to boxed storage, lowering emits a deferred `release_local_slot` and the backend decides against the slot's FINAL widened storage type. This covers two shapes. The slot may look untracked at the earlier store — an inner `for` counter re-initialized by the outer body but widened Int→Mixed by its `++` update (issue #534) — or it may already be tracked and still not final: a local typed `Object("Shape")` is widened to `Mixed` by a later store of a different class, since `widened_local_storage_type` has no arm for a pair of object types (issue #479). The second one is the more dangerous of the two, because the eager release it replaces is not a no-op but an unbox WITH RETAIN: typed at the concrete slot against boxed storage, it hands back the inner pointer holding a fresh reference, the release cancels exactly that reference, and the box is never freed — leaking the box and the value it pins, once per iteration. `Mixed`/`Union` storage keeps the eager path because it is terminal, and `Str` keeps it deliberately: its eager release runs through the ownership analysis, which knows a `.rodata` literal pointer must not be freed, and the slot-typed cleanup does not model that. A PHP local overwritten while its slot still looks scalar gets the same deferred release outside loops too, because an `if` join can widen it afterwards: when the arms of an `if` leave a local in representations that no single scalar slot can tell apart (`null` against an int or a string, `false` against an int, `null` against an object or an array), EIR lowering joins it to `Mixed` and boxes each arm's value on its merge edge, which makes the backend box the earlier scalar stores as well (issue #771). The arms of a ternary, `match` (including each condition of a multi-condition arm), `&&`/`||`, `?:` and `??` are joined the same way, as are the edges into a `switch` body (dispatch and fall-through) and into its exit (every `break` and the last body), and, for a loop whose body may `break` or `continue` it, the edges into the next iteration (the body's end and every `continue`) and into the exit (the loop's own exit edge and every `break`, including `break N`). The loop's own exit edge is also taken by a loop that never iterates, so a local whose facts at the loop entry and at the end of the body disagree is retyped there (boxed `Mixed` storage, the pointer word, or the inline nullable int) instead of being read through either fact. Finally, a local that enters a loop with a `null` fact the checker does not share gets boxed `Mixed` frame storage from the loop head, so every store into it is boxed and the head never reads it through a possibly stale `null` fact. The prune turns the deferred op into a `nop` wherever the slot stayed scalar
- **`unset()`**: releases the current heap-backed value before nulling the slot. Array-element and property removals keep their existing automatic cycle-collection safe point. Unsetting a destructor-less object local only drops a root, so its cycle remains available to the next explicit `gc_collect_cycles()`, as in PHP; a class with a `__destruct` keeps the eager safe point so destructor-resurrection paths observe the receiver before the next explicit collection.
- **Targeted cycle collection**: `__rt_gc_collect_cycles` counts heap-only incoming edges and marks externally reachable blocks. Before sweeping an unreachable graph containing objects, it snapshots and pins its candidate nodes, runs their destructors while their data remains intact, then repeats root analysis to observe mutations and resurrection. Pin owners are discounted from root counts. Surviving nodes lose only their temporary pins; unreachable nodes are deep-freed, and the separately allocated snapshot chunks are discarded without reading reclaimed PHP storage. The explicit `gc_collect_cycles()` result reports the number of unreachable object/callable graph nodes when the sweep contains any, and falls back to the total unreachable-node count for array-only graphs.
- **Generator frame release**: Generator frames are object-kind heap blocks, but their custom Mixed slots and active `yield from` delegate are released by a Generator-specific branch in object deep-free
- **Object destructors (`__destruct`)**: `__rt_call_object_destructor` dispatches through the eval hook or class-id-indexed `_class_destruct_ptrs` table with a borrowed `$this`. Refcount bit 31 guards active execution. For collector-triggered destruction, heap-kind bit 14 remembers completion after that temporary guard is cleared, so a resurrected object is not destructed again on later collection or final release. Eval class/property metadata survives until actual object release. Ordinary last-owner destruction still runs at the top of `__rt_object_free_deep`, before property release; resurrection on that ordinary path remains unsupported
- **Process exit**: all memory is reclaimed by the OS

Native array and hash `isset` probes, ordinary hash reads, and indexed-array
string-key reads borrow their keys for the lookup. Lowering releases independent key-expression owners after the
lookup. This includes a string read whose local slot is boxed by a later
`foreach` binding: the earlier read creates an independent string copy even if
that loop is empty. Final storage analysis removes the provisional release when
the local keeps the same representation. Global keys and other borrowed key
operands remain owned by their existing storage.

Branch-result temporaries retain an incoming heap value only when the
destination itself keeps an owner. An inline nullable-integer temporary instead
borrows a boxed branch result while converting its tag and payload, then
releases that source expression's owner. Taking an extra reference before this
scalar store would leak the box, because the inline slot cannot carry or retire
it. Heap-backed merge results keep their existing transfer semantics.

EIR array-element removal instructions report whether the removal may have
stranded a cycle. `__rt_hash_unset` reads the removed entry's own runtime tag:
an int, float, bool, string or null value owns no PHP children and clears the
flag, while a container, object, boxed `Mixed`, reference, callable or resource
keeps it. EIR combines these flags for an array-only unset list and runs its
final automatic cycle collection only if one of them is set. Missing keys and
leaf removals therefore avoid a full heap graph scan. The decision never trusts
a declared element type, only the entry's own tag. The flag lives in
the runtime call's stack frame so reentrant destructors cannot overwrite another
removal's result. Copy-on-write publication, sparse-array promotion, and normal
key evaluation still precede removal.

This gate applies to scalar key literals, plain locals and pure unary string
builtins applied to concrete strings, such as `unset($fields[strtolower($name)])`.
A plain local key (an `int|float` loop counter, say) may reach a
key-normalization diagnostic handler; garbage that handler strands is not this
removal's and waits for the next safe point. Keys that can invoke user code or
other effects keep unconditional collection. It covers local arrays, declared
hook-free writable properties of `$this` or a non-nullable local object, and
declared PHP `array` static properties, so `unset($this->ids[$i])` over integer
ids runs no collector scan. Unsets of local roots, whole properties, magic or
hooked properties, nullable receivers and `ArrayAccess` offsets keep their
existing safe point, including lists mixing those targets with array offsets.
Explicit `gc_collect_cycles()` remains independent of the removal flags.
When a boxed reference holds a non-array value, its runtime fallback conservatively
requests collection, preserving `ArrayAccess` and false-conversion callback effects.
Float and boxed-key diagnostic snapshots preserve the removal flag across their
temporary hash-owner cleanup.

Outside candidate mode a collection walks the whole bump heap up to `_heap_off`,
so the automatic safe point runs through `__rt_gc_collect_cycles_budgeted`. Each
safe point adds a fixed 64 KiB scan credit to `_gc_safe_point_credit`, and the
collector runs (spending the whole credit) once the credit covers `_heap_off`.
Programs whose heap fits in one credit still collect at every safe point. A larger
heap collects once every `_heap_off / 64 KiB` safe points, so removing open-class
elements from a big scene in a loop costs a bounded amortized scan per unset
instead of a full heap walk each time.

The credit alone cannot bound garbage: one removal may strand far more than 64 KiB,
and no allocation path collects in non-web builds. Stranded garbage still counts in
`_gc_live`, so a safe point also collects once `_gc_live` reaches
`_gc_safe_point_live_limit`. After every budgeted collection that limit becomes twice
the surviving live bytes, capped at half of `_heap_max`; it starts at zero, so the
first safe point always collects. Garbage therefore never outgrows the reachable
heap, and a nearly full arena collects at every safe point as before. A safe point reached
while `gc_disable()` is active, or from a destructor or container cleanup during a
collection, would not scan; it defers instead, keeping the saved credit and the live
limit for the next safe point that can collect.

Garbage stranded by a deferred safe point, and its destructors, wait for a later safe
point, an explicit `gc_collect_cycles()`, or the shutdown collection that the main
epilogue runs after releasing locals, globals and statics. `exit()`, `die()` and fatal
errors terminate without that shutdown collection, so destructors of a cycle still
pending at that moment do not run. Web application candidate mode already scales with
lost owners and always collects.

Collector-triggered destructors run under individual native exception handlers.
Both explicit collection and automatic EIR safe points have conservative callback
effects, including `MAY_THROW`, so optimizers must preserve surrounding catches
and cannot move collection across observable destructor-side work.
An escaping Throwable is retained as a collector root while the remaining
destructors, reachability recounts, and sweep finish. Multiple exceptions preserve
existing `previous` links and are chained without repeating an object identity.
Only after snapshot disposal, timing completion, and restoration of the collector
flags does the runtime rethrow to the caller. Eval uses an owned Throwable output
across its C boundary, never a native unwind through live Rust frames.

Descriptor-backed array callback wrappers transfer their temporary boxed argument
array to `__rt_callable_invoke_owned_args`. Its local native handler releases that
owner before returning the owned callback result or propagating a callback throw.
The boundary also preserves the caller's exception and diagnostic state. This
does not transfer ownership of the enclosing array helper's source snapshot or
partial result: those remain that helper's responsibility.

### Configurable heap size

The default heap is 128 MB (134217728 bytes, PHP's default `memory_limit`). For programs that need more (or less), use:

```bash
elephc build --heap-size=16777216 heavy.php    # 16MB heap
elephc build --gc-stats heavy.php              # print alloc/free counters to stderr
elephc build --heap-debug heavy.php            # enable runtime heap verification
```

The minimum is 64KB. `--heap-size` sets the reserved capacity (`_heap_max`). A separate
runtime ceiling, `_heap_limit`, defaults to that capacity and is lowered by
`--ini memory_limit=8M`; allocations stop at the ceiling while the reserved region stays
available for reuse. An explicit `--heap-size` smaller than the requested `memory_limit` is a
compile-time error; without an explicit `--heap-size`, a larger `memory_limit` sizes the
reservation. Heap exhaustion reports like php 8.5 and exits with status 255:

```text
(blank line)
Fatal error: Allowed memory size of 2097152 bytes exhausted (tried to allocate 3145760 bytes) in /app/main.php on line 3
Stack trace:
#0 /app/main.php(8): run(3145728)
#1 {main}
```

The report goes through the echo funnel (`__rt_stdout_write`): standard output, or the response
body under `--web`, and follows `display_errors` like a warning: `__rt_fatal_route_enable`
translates the live `_rt_display_errors` mode into `_rt_fatal_route`, which the funnel checks
first (`1` discards the text for `display_errors=0`, `3` writes it to fd 2 for
`display_errors=stderr` and drops the report's leading newline once, then becomes `2`, a plain
fd 2 write, because php's stderr form starts at `Fatal error:`), so a compile-time `--ini` value and a runtime `ini_set()` both apply
and the exit status stays 255. `log_errors`/`error_log` are not implemented. Open output buffers are discarded first (php drops them for this fatal,
unlike an uncaught exception, which flushes them), no destructor runs, and a user error handler
is not called. The location is the last diagnostic site compiled code published
(`_php_diagnostic_file` / `_php_diagnostic_line`, the slots a runtime warning reads), written
with the trace by `__rt_fatal_site_trace`, which `__rt_ob_handler_fatal` shares; the trace
reuses the uncaught-exception frame walker, so frames only appear in modules that publish frame
readers. Differences from php: a runtime builtin has no frame of its own (php's `#0` is the
builtin call, elephc's `#0` is the innermost user frame), the location can be an earlier call
site when the failing allocation is not itself a call that publishes one, and `log_errors` is
not honoured.

The allocator entry `__rt_heap_exhausted` (alias `__rt_heap_allocation_failed`) is jumped to,
never called, with the tried size in `x0` (AArch64) or `rax` (x86_64). It sets the re-entry guard
`_heap_fatal_active` and branches to `__rt_memory_fatal_report`, which first raises `_heap_limit`
to `_heap_max` (php also lifts the limit while it reports; the exceeded limit is kept in
`_heap_fail_limit`) so the report never fails the check it is describing. A second exhaustion
while the report runs, or a hosted-PHP build, takes the minimal stderr message
(`Fatal error: Allowed memory size of N bytes exhausted (tried to allocate M bytes) in Unknown on
line 0`) and exits 255.

The runtime cache key includes the limit so a cached object never serves two different ceilings.
The fixed data section keeps the startup ceiling in `_heap_limit_startup` (the `--web`
request boundary copies it back into `_heap_limit`, so one request's `ini_set()` cannot cap
the next), and the exhaustion path stores the failed request size in `_heap_fail_request`
and the exceeded limit in `_heap_fail_limit` while it writes the `_heap_fatal_prefix`,
`_heap_fatal_middle` and `_heap_fatal_close` message pieces around the two decimal values.

`memory_limit` is also a runtime directive. `ini_get('memory_limit')` returns the configured
string exactly as `--ini` (or PHP's `128M` default) spelled it, including suffixes and
whitespace; it is not normalized to a byte count. `ini_set('memory_limit', $value)`:

- parses the value with the unsigned `zend_ini_parse_uquantity_warn` mirror php-src uses for
  `memory_limit`, so `-1` means unlimited and `K`/`M`/`G` use 1024-based multipliers;
- emits php-src's `Invalid "memory_limit" setting` quantity diagnostics for missing leading
  digits, a missing base-prefix digit, unknown multipliers, and trailing data;
- refuses a finite value below the current real heap usage (live bytes rounded up to php-src's
  2 MiB allocator chunk, with a 2 MiB floor), emitting php-src's
  `Warning: Failed to set memory limit to N bytes (Current memory usage is M bytes)` and
  returning `false` with the previous ceiling intact;
- refuses a finite value above the reserved arena (`_heap_max`) with
  `Warning: Failed to set memory limit to N bytes (the runtime heap arena cannot grow;
  rebuild with a larger --heap-size)` and returns `false` with both the previous raw string
  and the previous ceiling intact. PHP raises `memory_limit` up to available system memory;
  this runtime cannot grow its fixed reservation, so it reports the refusal instead of
  accepting a directive the allocator would not honor;
- installs an in-arena ceiling in `_heap_limit` and returns the previous raw string.

`ini_restore('memory_limit')` reinstalls the startup raw string and ceiling. A startup value
above the reserved `_heap_max` cannot be installed, so restore falls back to the arena's actual
startup ceiling (`-1`, the whole reservation) and updates the reported raw string only after a
successful installation. `ini_get_all()` reports the dynamic row (`global_value` = startup,
`local_value` = current, `access` = 7) for the null/Core filters.

The unsigned quantity parser reproduces php-src's `u64` result and its `value is out of range`
diagnostic: every value up to `u64::MAX` is accepted, `-1` is the only unlimited spelling, values
above `u64::MAX` warn and use the overflow result, and every other negative magnitude keeps its
magnitude and warns. A limit at or above `2^63` stays observable through `ini_get()` even though
a PHP `int` cannot represent it. A runtime raise above the reserved arena is refused rather
than clamped, because the arena is a fixed reservation and `ini_get()` must not report a
ceiling the allocator will not honor; `-1` still selects the whole reservation.
Without an explicit `--ini memory_limit`, `ini_get()` reports PHP's `128M` default; `--heap-size`
is a separate reservation knob, so a smaller arena caps allocations without changing the
reported directive.

### Bridge allocations and `memory_limit`

Rust bridge crates allocate outside the PHP heap, so the allocator cannot see them. A bridge
allocation whose size is driven by PHP input or by a peer is therefore charged explicitly:
the runtime exports two C-ABI routines, `elephc_memory_charge(bytes)` and
`elephc_memory_release(bytes)` (`src/codegen_support/runtime/arrays/bridge_memory.rs`, emitted
for every target with the managed runtime). They keep a separate counter, `_bridge_live`, so
the allocator hot paths, heap-debug output and GC statistics never see foreign bytes.

- `_heap_limit` is kept net of bridge charges: `_heap_limit = configured limit - _bridge_live`.
  A charge lowers it and a release raises it back by the clamped amount, so the heap fast path
  compares `_gc_live + n` with one load and `memory_limit` binds whichever side allocates
  first. `ini_set('memory_limit')` installs `request - _bridge_live` (`-1` becomes
  `_heap_max - _bridge_live`), the memory-fatal report prints `_heap_limit + _bridge_live` as
  the configured limit, and the `--web` reset restores the startup ceiling.
- `memory_get_usage()` and `memory_get_peak_usage()` add `_bridge_live`, as php counts FFI memory.
  The peak is exact without touching the allocation path: `_gc_peak` is the heap peak of the
  current bridge epoch, and every charge and release closes the epoch before it changes
  `_bridge_live` (`_bridge_peak = max(_bridge_peak, _gc_peak + live_old)`, the heap-only peak is
  folded into `_gc_peak_all`, and `_gc_peak` restarts at `_gc_live`). The peak is
  `max(_bridge_peak, _gc_peak + _bridge_live)`, so a heap peak and a bridge block that were never
  live together are not summed, and a combined peak survives the free of either. The real-usage
  peak is `_heap_max + _bridge_live_max`, a watermark of the bridge bytes updated at charge time.
  `memory_reset_peak_usage()` restarts both at the current usage; heap debug and apm read
  `max(_gc_peak, _gc_peak_all)` as the heap-only peak. `ini_set('memory_limit')` below that usage is refused with php's
  `Failed to set memory limit to N bytes (Current memory usage is M bytes)` warning, M including
  the bridge bytes.
- `charge` compares `_gc_live + bytes` with the net `_heap_limit`, overflow-safe. Over
  the limit it takes the exit of a failed heap allocation (`__rt_heap_allocation_failed` with
  `bytes` as the tried size): the same `Allowed memory size of N bytes exhausted (tried to
  allocate M bytes)` fatal and exit status 255. It does not return. Inside an active cdylib
  boundary it returns 0 instead, because unwinding would skip the Rust frames of the calling
  bridge; the bridge then reports its own refusal.
- `release` subtracts, saturating at zero. `--web` zeroes `_bridge_live` (and the peak symbols
  `_gc_peak`, `_gc_peak_all`, `_bridge_peak`, `_bridge_live_max`) with the arena at every
  request boundary, like `_gc_live`.
- Bridges use the safe wrappers of `crates/elephc-memory-contract`: an RAII `Charge`
  (`Charge::new`, `grow`, released on drop), `Charged<T>` and the fallible
  `charged_zeroed` / `charged_with_capacity` allocators. The crate declares the two routines as
  `extern "C"` symbols resolved when the program links, so no install step exists. A bridge's
  own test binary resolves them through `elephc_memory_contract::test_host!()`, which defines
  them over a per-thread fake host with a settable limit.
- A transient buffer whose content is then copied into a PHP string releases its charge when
  dropped; the heap charges the PHP string itself. A buffer that lives as long as a PHP object
  (an FFI `CData`) stays charged until it is freed.

Charged today: FFI `CData` storage and the buffers sized by C types, the FTP directory listing,
`pg_lo_read`, the `hash_pbkdf2()` / `mhash_keygen_s2k()` outputs (compiled and `eval`), and the
highlight scan of `highlight_string()`, `highlight_file()`, `show_source()` and
`php_strip_whitespace()` (the tokenizer bridge and Magician's scan for `eval`). The chopper
links no host, so its scan takes the charge function as a `ChargeFn`; a `ScanBudget` charges the
scanner's token, error and warning lists before they grow, in chunks of at least 64 KiB, and
the snapshot before it is built, kept until the runtime releases it. A charge refused inside a
library boundary answers a null scan with the refused size, and `__rt_highlight` leaves through
`__rt_heap_allocation_failed` with it, as a heap allocation over the limit does. Other
bridges are not charged; the URI prelude compensates for its own bridge by charging the retained
path footprint in hidden PHP arrays (see `docs/php/uri.md`).

## Array layout

Arrays are heap-allocated with a 24-byte header followed by contiguous elements:

```
_heap_buf + offset:
┌──────────┬──────────┬──────────┬──────┬──────┬──────┬─────┐
│ length   │ capacity │ elem_sz  │ [0]  │ [1]  │ [2]  │ ... │
│ (8 bytes)│ (8 bytes)│ (8 bytes)│      │      │      │     │
└──────────┴──────────┴──────────┴──────┴──────┴──────┴─────┘
 offset+0   offset+8   offset+16  offset+24  ...
```

| Field | Size | Description |
|---|---|---|
| `length` | 8 bytes | Current number of elements |
| `capacity` | 8 bytes | Number of allocated slots |
| `elem_size` | 8 bytes | Size per element: 8 (int) or 16 (string) |

### Integer arrays

Each element is 8 bytes (one `i64`):

```
Header (24 bytes) │ elem[0] (8B) │ elem[1] (8B) │ elem[2] (8B) │ ...
```

Access: `base + 24 + (index × 8)`

### String arrays

Each element is 16 bytes (pointer + length):

```
Header (24 bytes) │ ptr[0] (8B) │ len[0] (8B) │ ptr[1] (8B) │ len[1] (8B) │ ...
```

Access: `base + 24 + (index × 16)` for pointer, `base + 24 + (index × 16) + 8` for length

The wider slot is why a runtime helper that walks an indexed array cannot assume 8-byte payloads. `array_splice()` used to do exactly that on a string receiver, so the removed-elements array came back holding raw heap pointers surfaced as PHP integers; string arrays now go through the dedicated `__rt_array_splice_str` / `__rt_array_splice_insert_str` pair. A string array also owns its payloads exclusively — a copy-on-write split re-persists every slot and a deep free releases every slot — so moving a slot between two string arrays transfers ownership with it, while inserting one duplicates it with `__rt_str_persist`.

### Array growth

When `array_push` finds that `length >= capacity`, the array grows automatically:

1. `__rt_array_grow` first runs `__rt_array_ensure_unique`, so shared arrays split before any storage mutation.
2. It computes **2× capacity** (minimum 8) and the corresponding payload size.
3. If the unique allocation ends at the current bump tail and the extension fits in the configured heap, `__rt_heap_grow_tail` advances the bump offset, updates the block size and live-byte accounting, and keeps the same array pointer. This path does not copy elements or increment allocation/free counters.
4. Otherwise the existing fallback allocates a new array, copies the live elements, frees the previous unique storage, and returns the replacement pointer.

The caller always republishes the returned pointer, even though successful tail extension preserves it. A later live allocation, including a separate array, prevents tail ownership and therefore forces the allocate-copy-free fallback. Arrays remain dynamic within the configured heap limit. Direct indexed writes into empty arrays also grow the backing storage and extend `length` to cover the highest written index.

### Scalar indexed-array overwrites

`__rt_array_set_int` stores the eight-byte payload used by typed integer, float,
and boolean indexed arrays. After rejecting a negative index, it writes directly
and returns the same owner when the unsigned refcount is at most one and the
index is below the logical length. This leaf path needs no frame, allocation,
or copy-on-write helper call.

Shared arrays and writes at or beyond the logical length use the existing slow
path: establish a unique owner, normalize an empty array's scalar shape, grow
capacity when necessary, initialize gaps, and publish the new length. Callers
must still store the returned owner because separation or growth can relocate
the array. The same conditions apply on AArch64 and x86_64.

### Copy-on-write containers

Indexed arrays and associative arrays now follow **shared-until-modified** semantics:

1. Plain assignment or by-value argument passing shares the existing heap container and bumps its refcount
2. The first mutating write runs `__rt_array_ensure_unique` or `__rt_hash_ensure_unique`
3. If the refcount is already 1, the write proceeds in place
4. If the refcount is greater than 1, the runtime clones the container structure, retains nested heap-backed children (or re-persists immutable strings/keys), decrements the mutator's old owner slot, rewrites the mutating owner to the clone, and only then performs the write

For hashes, these comparisons use the logical PHP owner count: the physical reference count minus the header's internal lifetime pins. Pins retain storage through callbacks without introducing an extra PHP value owner.

This is what lets PHP-style code such as `$b = $a; $b[0] = 9;` leave `$a` unchanged without requiring deep copies on every assignment. Nested arrays and hashes remain shallow-shared until their own first mutation.

Copy-on-write splitting and indexed-array growth can relocate the container, so a mutating builtin must publish the returned pointer back into the place its receiver was read from. A plain local is its own frame slot; a **by-reference parameter** is read through a reference cell and must be republished through that cell. Hash growth preserves the separated header and replaces its entry allocation, but callers must still publish the result because the initial copy-on-write split may have changed the header.

## Hash table layout (associative arrays)

Associative arrays use a separate heap-allocated structure: an open-addressing hash table for lookup plus an insertion-order linked list threaded through the entries.

### Stable header (64 bytes)

```
┌──────────┬──────────┬──────────┬──────────┬──────────┬──────────┬──────────┬──────────┐
│  count   │ capacity │ val_type │   head   │   tail   │ entries  │   pins   │next_index│
│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (pointer)│ (8 bytes)│ (8 bytes)│
└──────────┴──────────┴──────────┴──────────┴──────────┴──────────┴──────────┴──────────┘
 offset+0   offset+8   offset+16  offset+24  offset+32  offset+40  offset+48  offset+56
```

| Field | Size | Description |
|---|---|---|
| `count` | 8 bytes | Number of occupied entries |
| `capacity` | 8 bytes | Total number of slots |
| `val_type` | 8 bytes | Coarse value-type summary (0=int, 1=str, 2=float, 3=bool, 4=array, 5=assoc, 6=object, 7=mixed, 8=null) |
| `head` | 8 bytes | Slot index of the first inserted entry, or `-1` when empty |
| `tail` | 8 bytes | Slot index of the most recently inserted entry, or `-1` when empty |
| `entries` | 8 bytes | Sole-owned pointer to a separate raw heap allocation containing the slots |
| `pins` | 8 bytes | Internal lifetime roots included in the physical refcount but excluded from PHP copy-on-write ownership |
| `next_index` | 8 bytes | Signed next automatic integer key; initially `PHP_INT_MIN`, advancing on integer insertion and saturating at `PHP_INT_MAX` |

Deleting an entry preserves `next_index`. Growth keeps the counter in the stable header, and COW clones copy it even when the highest inserted key is gone. Typed EIR, boxed Mixed, and eval appends consume the same native index rule. A never-indexed hash appends at zero; subsequent negative keys follow PHP's signed successor rule. At saturation, the maximum key can be reused after `unset`, but an occupied maximum raises `Error`. The nonthrowing `__rt_hash_try_next_index` probe reports the same exhaustion condition for native query registration.

Eval reconstructs an unset array as a hash, preserving integer gaps and copying exact index history after the retained entries. Its index callback returns a status without unwinding through Rust; Magician evaluates the RHS before choosing an index and schedules exhaustion through its own exception context. Zend `zval` packing and unpacking preserve the same counter in `nNextFreeElement`.

The header carries the associative array's reference count and heap kind. Entry storage has raw heap kind `0`; the garbage collector reaches its PHP values through the owning header. Deep release frees keys and values, then the entry allocation, then the header. Both allocations participate in heap accounting.

`__rt_hash_pin` retains one physical root and increments `pins`. `__rt_hash_unpin` removes the pin before releasing that root, so final release uses ordinary deep cleanup and may invoke destructors. Each pin must have one matching unpin. A pin keeps the hash reachable during cycle collection without changing ordinary PHP copy-on-write decisions. New hashes and COW clones start with zero pins; growth preserves the original header's pin count.

`__rt_hash_grow` first applies ordinary copy-on-write separation. Rehashing then replaces only the entry allocation. Internal construction writers can use `__rt_hash_grow_owned` to preserve aliases intentionally exposed while an output array is being initialized. This entry skips separation and must not be used for ordinary PHP array writes. Borrowed entry addresses must be reacquired after mutation.

The query-construction removal primitive, `__rt_mbstring_query_hash_remove`, pins its selected root, detaches the entry's key/value owners, repairs insertion-order links, and publishes the tombstone and updated count before invoking destructors. It preserves automatic-index history and exposed root aliases. A write-guard claim prevents double release when an enclosing construction destructor already owns the removed value. Detached owners and the final pin are released through `__rt_cleanup_call`; pending exceptions are returned after cleanup. The helper never accesses the removed entry after callbacks, so destructor insertions, growth, and retargeting remain intact.

`__rt_mbstring_query_hash_enter` returns one lifetime pin on a writable child hash. It preserves a unique child reached through unique ordinary Mixed boxes, excluding existing lifetime pins from PHP ownership. A shared box, shared child, or active write-guard borrow requires a shallow child copy. Persistent PHP reference wrappers are replaced by empty arrays for query entry; they are not traversed as ordinary storage. Dense children are promoted to hashes with retained contents. Replacements use `__rt_mbstring_query_hash_store_array`, the owned-array entry into the shared guarded construction writer. The child is pinned before old-value destruction, and its cursor remains valid after parent retargeting or pending cleanup. The caller must release that returned pin, including after status two.

`__rt_mbstring_query_register` forwards the V5 host's normalized field plan to the shared Rust `elephc_mbstring_query_apply_v1` executor with a versioned native storage table. The executor transfers each newly pinned child before releasing its parent cursor. A failed append probe stops the field before any later nesting-limit removal. For root removal, it first releases the nested cursor, then resolves the writer's live root again so destructor retargeting remains visible. It reports nesting overflow only when that removal instruction is reached. Pending exceptions preserve completed mutations and are returned after every published cursor is released through protected cleanup; fatal storage statuses stop execution. Root selection ignores non-array values and reports unsupported shared indexed promotion as a failure. Public `mb_parse_str()` reaches this callback through the native and eval query adapters; unsupported output-reference shapes fail before the shared executor mutates caller storage.

The complete native query host is `__rt_mbstring_query_invoke`. Its V5 table shares argument cloning/pinning, destructive reference initialization, diagnostics, result materialization, and request-lifetime adoption of displaced values with the V4 capture host. `MbNativeQueryV1` begins with the existing 16-byte capture state, followed by an independent policy context and configuration/filter pointers. The caller keeps this 40-byte record and its context alive and immutable through the call, except for the capture prefix's displaced-owner slot. A missing configuration callback disables query output before argument cloning or initialization; an absent filter selects identity filtering. Configuration and filtering receive their policy context, while ordinary value callbacks retain the original eval context. Owned policy-result leases must be compatible with the native host's existing release callback; static borrowed bytes can use a null owner. The non-unwinding invocation returns value/status/length/kind after cleanup. `__rt_mbstring_query_native` propagates a pending PHP exception only after that shared call returns. Public INI routing supplies the live query settings, the shared contract enforces argument guards, and the AOT or eval lvalue adapter publishes the resulting array into supported reference storage.

### Entries (64 bytes each)

Starting at the pointer stored at header offset `+40`, each slot is 64 bytes:

```
┌──────────┬──────────┬──────────┬──────────┬──────────┬──────────┬──────────┬──────────┐
│ occupied │ key_ptr  │ key_len  │ value_lo │ value_hi │ value_tag│   prev   │   next   │
│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (8 bytes)│ (8 bytes)│
└──────────┴──────────┴──────────┴──────────┴──────────┴──────────┴──────────┴──────────┘
```

| Field | Description |
|---|---|
| `occupied` | 0 = empty, 1 = occupied, 2 = tombstone (deleted) |
| `key_ptr` | String key pointer, or the integer key payload when `key_len == -1` |
| `key_len` | String key length, or `-1` sentinel for integer keys |
| `value_lo` | Value (integer) or value pointer (string) |
| `value_hi` | String length (for string values), unused for single-word payloads |
| `value_tag` | Authoritative per-entry runtime tag used by lookup, iteration, JSON, search, and GC |
| `prev` | Previous inserted slot index, or `-1` for the head entry |
| `next` | Next inserted slot index, or `-1` for the tail entry |

### Hashing and collision resolution

String keys are normalized before lookup or insertion: PHP integer-form numeric strings become integer keys, while leading-zero strings such as `"01"` remain string keys. String keys are hashed with **FNV-1a** (fast, good distribution for short strings); integer keys use a scalar integer mix. Collisions are resolved by **linear probing** — if slot `hash % capacity` is occupied, try `(hash + 1) % capacity`, and so on.

Entry address: `load_pointer(base + 40) + (slot_index × 64)`. Codegen and runtime readers share this calculation through `hash_layout`.

### Iteration order

Lookup still probes physical buckets, but iteration walks the `head -> next -> ... -> tail` chain. The header `val_type` is only a summary now; correctness-critical paths read each entry's `value_tag`. This preserves PHP insertion order across:

- `foreach` on associative arrays
- `array_keys()` and `array_values()`
- `array_search()` / `in_array()` when duplicate values exist
- `json_encode()` on associative arrays
- Rehashing during growth and copy-on-write cloning

### Eval reference keys

Eval array-element aliases that escape their statement (`[&$a[$k]]`) store the
normalized integer or byte-string key as Rust-owned metadata
(`EvalReferenceTarget::PersistentArrayElement`). The temporary native cell used
to evaluate an offset is released once the key is read; it does not escape into
an array's alias map. Readers and write-back paths materialize a short-lived key
cell for each operation and retire it afterwards. An established reference
therefore keeps the evaluated key when its source variable is rebound, and alias
maps can be cloned or retired without retaining native key allocations.
Call-argument targets keep their index cells borrowed and hand the owned ones to
the call's receiver-owner list, which is retired after the write-back.

### Comparison with indexed arrays

| | Indexed array | Associative array |
|---|---|---|
| Header | 24 bytes | 64 bytes, with separate entry storage |
| Element size | 8 or 16 bytes | 64 bytes (fixed) |
| Access | O(1) by index | O(1) average by hash |
| Iteration | Sequential | Insertion-order linked walk over occupied slots |
| Keys | Implicit (0, 1, 2, ...) | Explicit strings |

## Object layout

Objects are heap-allocated with a fixed layout determined at compile time. Each object starts with an 8-byte class identifier, followed by 16 bytes per property across the full inheritance chain:

```
_heap_buf + offset:
┌──────────┬──────────────────┬──────────────────┬─────┐
│ class_id │   prop[0] (16B)  │   prop[1] (16B)  │ ... │
│ (8 bytes)│                  │                  │     │
└──────────┴──────────────────┴──────────────────┴─────┘
 offset+0    offset+8           offset+24          ...
```

| Field | Size | Description |
|---|---|---|
| `class_id` | 8 bytes | Identifies which class this object belongs to |
| `prop[n]` | 16 bytes | Property value (16 bytes regardless of type, for uniform offsets) |

Total object size: `8 + (num_properties × 16)`

Property access is O(1) — the compiler resolves each property's final inherited offset at compile time and emits a direct load/store at that offset. No runtime lookup or hash table is needed.

Unlike arrays, objects are not resizable. The number of properties is fixed by the class declaration. Properties are stored in parent-first order, then by the child class's own declarations.

## Generator coroutine layout

`Generator` objects are heap-allocated object-kind blocks that reuse the
248-byte Fiber payload. The first word is the built-in Generator class id, so
ordinary `instanceof Generator` and `Iterator` checks still work. Offsets
`8..176` retain the Fiber state, native stack ownership, saved stack pointer,
callable/wrapper, caller, transfer and exception state, and seven boxed
`start_args` slots. The generator-specific fields occupy the Fiber layout's
reserved tail:

```
Offset  Size  Field
184      8    last_key boxed Mixed pointer
192      8    last_value boxed Mixed pointer
200      8    return_value boxed Mixed pointer
208      8    auto_key_counter
216      8    delegated_iter pointer used by `yield from`
224      8    unused reserved word
232      8    saved magic-setter guard head
240      8    saved deep-release GC suppression
```

The constructor boxes the generator's parameters and closure captures into the
seven `start_args` slots, then the generated coroutine wrapper unboxes them into
the body's ordinary EIR function frame when execution starts. Locals therefore
live on the generator's mmap-backed native stack and survive `yield` because the
whole stack is suspended in place. The Mixed fields own boxed cells while
present. When a generator object is released, object deep-free detects
`_generator_class_id` and releases `last_key`, `last_value`, `return_value`, and
any active delegated iterator through the same refcounted runtime paths used
elsewhere; Fiber cleanup also returns the coroutine stack mapping to the OS.

## The data section

String literals and float constants are embedded directly in the binary:

```asm
.data
_str_0: .ascii "Hello, world!\n"
_str_1: .ascii "Error: "
.align 3
_float_0: .quad 0x400921FB54442D18    ; 3.14159...
_float_1: .quad 0x4000000000000000    ; 2.0
```

- Strings are stored as raw bytes (no null terminator — length is known at compile time)
- Floats are stored as 64-bit IEEE 754 bit patterns
- Identical literals are deduplicated (two `"hello"` in source = one `_str_0` in binary)

These are **read-only** — the program never modifies them. When a string operation needs to work with a literal, it reads from the data section and writes the result to the [string buffer](#the-string-buffer-scratch-pad).

The runtime data layer is split into fixed shared data, user-program data, and dynamic `instanceof` lookup formatting under `src/codegen_support/runtime/data/`. Together they emit these static data tables:
- `_fmt_g` — printf format string for float-to-string conversion (`%.14G`)
- `_b64_encode_tbl` — 64-byte Base64 encoding lookup table
- `_b64_decode_tbl` — 256-byte Base64 decoding lookup table
- `_spl_autoload_exts_default`, `_spl_autoload_exts_ptr`, `_spl_autoload_exts_len` — mutable SPL autoload extension state
- `_heap_err_msg`, `_arr_cap_err_msg`, `_ptr_null_err_msg` — fatal runtime error strings
- `_buffer_bounds_msg`, `_buffer_uaf_msg`, `_buffer_alloc_size_msg`, `_buffer_registry_exhausted_msg`, `_match_unhandled_msg`, `_static_prop_private_access_msg`, `_instanceof_target_type_msg`, `_iterable_unsupported_kind_msg`: runtime error strings for buffers, `match`, late-bound private static-property access, dynamic `instanceof` target validation, and iterable dispatch
- `_fiber_msg_*` — Fiber state-error message strings used when constructing `FiberError`
- `_rt_diag_suppression`, `_diag_fopen_failed_msg`, `_diag_file_get_contents_failed_msg`, `_diag_define_already_defined_msg` — runtime warning suppression depth and warning strings used by `@`
- `_resource_id_prefix` — prefix used by resource display helpers
- `_obj_handle_index`, `_obj_handle_free`, `_obj_handle_free_top` — direct heap-granule-to-object-handle index plus the LIFO pool of reusable PHP object handles
- `_obj_weak_reference_index` - one non-owning wrapper pointer per 16-byte heap granule, cleared before referent or wrapper reuse; `_weak_map_key_retire_fn` selects the live WeakMap retirement callback, and `_weak_reference_class_id` / `_weak_map_class_id` identify the emitted classes
- `_web_heap_guard_enabled` — enables per-request live-block accounting for persistent `--web` workers
- `_resource_id_keys`, `_resource_id_vals` — open-addressed native-resource-to-PHP-id map; resource ids and object handles deliberately use separate numbering spaces
- `_vd_indent`, `_vd_seen`, `_vd_seen_n` — current `var_dump()` indentation and its bounded recursion-detection stack
- `_vd_ref_prefix` is a one-value flag for `var_dump()`. The hash walker sets it before printing a shared reference, and the padding helper consumes it to print `_vd_amp` after the indentation.
- `elephc_probe_trace_fn`, `elephc_trace_active`, and `elephc_instr_live_ptr` hold the profiling trace handoff, the active trace flag, and the address of the live-heap byte counter.
- `_debuginfo_guard` — set around a run-time `__debugInfo()` call made by `var_dump()`/`print_r()`. `_debuginfo_guard` holds the exception-handler top at the call (tagged with bit 0): a throw that reaches it without a newer handler is reported as PHP's uncaught warning, then `__debuginfo() must return an array`, exit 255, as in PHP. `var_dump()` writes the value's indent before the call, as php-src does, so output and reports from the method continue that line. `__rt_obj_debuginfo_fetch` saves the guard, with `_debuginfo_call_line` and the pending `&` marker (`_vd_ref_prefix`), in its frame and restores them after the call, so a dump nested inside `__debugInfo()` does not leak its values into the enclosing one.
- `_callable_strict_profile` — selects the strict-PHP callable builtin table when `--strict-php` is active
- `_php_uname_mode_len_msg`, `_php_uname_mode_value_msg` — fatal `php_uname()` diagnostics for invalid mode arguments
- `_filetype_*`, `_stat_key_*`, `_dirname_*`, `_pathinfo_key_*`, `_tmpfile_template` — file metadata, path, stat-array, and temporary-file lookup strings used by I/O helpers
- `_locale_utf8_name`, `_locale_env_name` — locale selectors used by runtime helpers that need host locale fallback
- `_elephc_c_locale`, `_elephc_c_locale_name` - the process-wide `"C"` locale handle `__rt_locale_strtod` passes to `strtod_l`, so numeric parsing ignores `LC_NUMERIC`
- `_strtok_ptr`, `_strtok_len`, `_strtok_pos`, `_strtok_active` - the string and position `strtok()` continues from across calls
- `_hebrev_class`, `_hebrev_mirror` - byte-class and bracket-mirror tables used by `hebrev()`
- `_preg_mark_key` - the `MARK` key `__rt_preg_capture_mark` appends to a compiled `preg_match()` result
- `_rt_last_error_type`, `_rt_last_error_message`, `_rt_last_error_message_len`, `_rt_last_error_file`, `_rt_last_error_file_len`, `_rt_last_error_line` - the record behind `error_get_last()`; `_rt_last_error_k_*` hold its array keys and `_rt_last_error_unknown` the `Unknown` file name
- `_rt_shutdown_head`, `_rt_shutdown_tail`, `_rt_shutdown_running`, `_rt_shutdown_hook` - the `register_shutdown_function()` FIFO queue, its run-once flag, and the exit-path hook slot that stays empty until a callback is registered
- `_rt_tempnam_*` - `tempnam()` notice and error texts, the `/tmp` fallback directory, and path fragments
- `_std_streams_marked`, `_fd_slot_sink` - the once flag that marks descriptors 0-2 as `php://` streams, and the scratch entry per-descriptor tables return for synthetic fds
- `_elephc_proc_release_fn` - `elephc_proc_release`'s address, published by `proc_open()` so the shared resource destructor can reap a dropped process without naming the bridge
- `_directory_class_id` - the class id `__rt_dir` stamps into the `Directory` object it allocates; `-1` when the program cannot reach `Directory`
- `_ffi_cdata_class_id`, `_ffi_cdata_type_name_offset`, `_ffi_ctype_class_id`, `_ffi_ctype_type_name_offset` - the `FFI\CData`/`FFI\CType` class ids and hidden type-name slot offsets `var_dump()` uses to print `FFI\CData:<C type>`; `(-1, 0)` without FFI
- `_json_true`, `_json_false`, `_json_null` — JSON keyword strings (4, 5, and 4 bytes) used by `json_encode` for boolean and null values
- `_json_int_max_str`, `_json_int_min_str` — decimal threshold strings used by `JSON_BIGINT_AS_STRING`
- `_json_err_msg_0` ... `_json_err_msg_10`, `_json_err_msg_table`, `_json_err_msg_count`, `_json_err_loc_prefix`, `_json_err_loc_colon` — `json_last_error_msg()` message lookup data and decode-location suffix fragments
- `_day_names` — 84-byte table (7 entries x 12 bytes each) with day names, lengths, and padding. Used by `date()` for day-of-week formatting
- `_month_names` — 144-byte table (12 entries x 12 bytes each) with month names, lengths, and padding. Used by `date()` for month formatting
- `_strtotime_keyword_tab`, `_strtotime_unit_tab` — keyword, weekday, modifier, and unit lookup tables used by `strtotime()`
- `_instanceof_target_count`, `_instanceof_target_entries`, `_instanceof_name_*` — case-insensitive class/interface name metadata for dynamic `instanceof` string targets, including leading-backslash aliases
- `_generator_class_id` — per-program class id used to recognize Generator frames during object deep-free
- `_json_exception_class_id`, `_stdclass_class_id` — per-program class ids used by JSON throw paths and stdClass dynamic-property helpers
- `_class_gc_desc_count`, `_class_gc_desc_ptrs`, `_class_gc_desc_<id>` — per-class property traversal descriptors used by object deep-free and cycle collection
- `_class_array_projection_ptrs`: native property projection callbacks for SimpleXML objects and subclasses. Both `get_object_vars()` and `(array)` call the adapter with a borrowed receiver and receive an owned hash.
- `_class_json_desc_ptrs`, `_class_json_desc_<id>`, `_class_json_pname_<id>_<slot>` — per-class JSON descriptors used by object encoding and JsonSerializable dispatch
- `_class_tostring_count`, `_class_tostring_ptrs` — dense per-class `__toString` method table used by runtime string coercions of boxed `mixed` objects
- `_class_iface_method_count` (plus per-interface method tables), `_class_serprop_declaring_ptrs`, `_class_serprop_declaring_missing`, `_class_serprop_declaring_<id>` — interface-method ordering and property declaring-class tables used by `get_object_vars()` visibility filtering and object-to-array projection
- `_class_serpdiag_ptrs`, `_class_serpdiag_<id>`, `_class_serpdiag_missing`, `_class_serpsuffix_<id>_<slot>` — per-class serialize-property hydration guard read by `__rt_obj_store_prop`: the declared-type message suffix, the set of accepted boxed value tags, and the flag to widen an accepted `int` into a `float`
- `_class_attribute_count`, `_class_attribute_ptrs`, `_class_attributes_<id>` — per-class PHP attribute metadata emitted from `ClassInfo`; current helper and Reflection APIs materialize supported static lookups during codegen instead of performing dynamic runtime class/member lookup
- `_class_vtable_ptrs`, `_class_vtable_<id>` — per-class virtual tables used for inherited instance-method dispatch
- `_class_static_vtable_ptrs`, `_class_static_vtable_<id>` — per-class static-method tables used for late static binding
- `_class_destruct_ptrs` — class_id-indexed `__destruct` method pointers (or `0`) consulted during object deep-free
- `_classes_by_name`, `_classes_by_name_count` — case-insensitive class-name lookup table used by `new $variable()` instantiation
- `_zlib_fwrite_fn`, `_zlib_close_fn`, `_bz2_fwrite_fn`, `_bz2_close_fn`, `_iconv_fwrite_fn`, `_iconv_close_fn` — late-bound stream compression and iconv bridge entry points
- `_zlib_inflate_init2_fn`, `_zlib_inflate_fn`, `_zlib_inflate_end_fn`, `_bz2_decompress_init_fn`, `_bz2_decompress_fn`, `_bz2_decompress_end_fn` — late-bound zlib and bzip2 decoder entry points used by the run-time stream wrappers and read-chain filters (`__rt_stream_inflate`, `__rt_stream_bunzip`)
- `_elephc_tls_connect_fn`, `_elephc_tls_connect_relaxed_fn`, `_elephc_tls_connect_cafile_fn`, `_elephc_tls_connect_capath_fn`, `_elephc_tls_connect_peer_name_fn`, `_elephc_tls_connect_client_cert_fn`, `_elephc_tls_attach_fd_fn`, `_elephc_tls_attach_fd_client_cert_fn`, `_elephc_tls_read_fn`, `_elephc_tls_write_fn`, `_elephc_tls_close_fn` — late-bound TLS session entry points
- `_elephc_crypto_hash_fn`, `_elephc_crypto_hmac_fn`, `_elephc_crypto_init_fn`, `_elephc_crypto_update_fn`, `_elephc_crypto_final_fn`, `_elephc_crypto_clone_fn`, `_elephc_crypto_free_fn`, `_elephc_crypto_is_finalized_fn`, `_elephc_openssl_cipher_iv_length_fn`, `_elephc_openssl_cipher_methods_fn`, `_elephc_openssl_encrypt_fn`, `_elephc_openssl_decrypt_fn` — late-bound hashing, incremental-context, and OpenSSL-compatible symmetric-crypto entry points
- `_elephc_bcmath_add_fn`, `_elephc_bcmath_sub_fn`, `_elephc_bcmath_mul_fn`, `_elephc_bcmath_div_fn`, `_elephc_bcmath_mod_fn`, `_elephc_bcmath_divmod_fn`, `_elephc_bcmath_pow_fn`, `_elephc_bcmath_powmod_fn`, `_elephc_bcmath_sqrt_fn`, `_elephc_bcmath_comp_fn`, `_elephc_bcmath_ceil_fn`, `_elephc_bcmath_floor_fn`, `_elephc_bcmath_round_fn`, `_elephc_bcmath_get_scale_fn`, `_elephc_bcmath_set_scale_fn`, `_elephc_bcmath_last_error_fn`, `_elephc_bcmath_free_fn` — late-bound decimal bridge entry points shared by arithmetic lowering and error/result marshalling
- `_elephc_iconv_call_fn`, `_elephc_iconv_release_fn`, and `_elephc_curl_*_fn`: late-bound character-set conversion and curl easy, multi, share, callback, and multipart bridge entry points
- enum-case `.comm` symbols produced via `enum_case_symbol(...)` — one 8-byte singleton storage slot per declared enum case

### Request and cleanup metadata

The fixed runtime also reserves the following BSS metadata. Every symbol in
this table occupies 8 bytes; queue nodes, handler-stack entries, and temporary
values themselves live on the heap. These slots supplement the scratch buffers
and heap counters described above.

| Symbols | Purpose |
|---|---|
| `_mbstring_catalog_array` | Cached native mbstring catalog array |
| `_mbstring_deferred_capture_head`, `_mbstring_deferred_capture_tail`, `_mbstring_deferred_capture_draining` | Deferred capture queue and its reentrancy guard |
| `_mbstring_ini_native_active` | Native mbstring INI-state activation marker |
| `_unser_temporaries` | Temporary-value cleanup state for unserialization |
| `_elephc_eval_ob_release_fn` | Eval output-handler retirement callback, including owned Throwable output |
| `_php_backtrace_next_line` | Source line for the next native backtrace frame |
| `_gc_pending_throw` | Pending exception escaping cycle-collector cleanup |
| `_hash_write_guard_top` | Active hash-mutation cleanup guard chain |
| `_gc_runs`, `_gc_collected` | Productive collection count and cumulative collected nodes |
| `_gc_application_started`, `_gc_collector_started`, `_gc_free_started`, `_gc_destructor_started` | Start timestamps for application and collection phases |
| `_gc_collector_time`, `_gc_destructor_time`, `_gc_free_time`, `_gc_destructor_depth` | Accumulated phase durations and nested destructor depth |
| `_php_error_handler_value`, `_php_error_handler_callable`, `_php_error_handler_mask` | Original PHP handler value, normalized callable, and accepted error levels |
| `_php_error_handler_context`, `_php_error_handler_context_release`, `_php_error_handler_stack` | Eval handler context, its release callback, and prior error-handler registrations |
| `_php_exception_handler_value`, `_php_exception_handler_callable` | Original PHP exception-handler value and normalized callable |
| `_php_exception_handler_context`, `_php_exception_handler_context_release`, `_php_exception_handler_stack` | Eval handler context, its release callback, and prior exception-handler registrations |

### Additional fixed runtime state

The fixed data emitter also reserves these scalar slots. Each listed slot is
8 bytes unless the size column states otherwise; they hold cursors, flags or
borrowed pointers rather than a second copy of the runtime heap.

| Symbols | Size | Purpose |
|---|---|---|
| `_itoa_spill_ring`, `_float_spill_ring` | 256 bytes each | Eight 32-byte integer-formatting slots and four 64-byte float-formatting slots when the concat arena cannot reserve a formatter window |
| `_itoa_spill_index`, `_float_spill_index` | 8 bytes each | Current positions in the integer and floating-point formatting spill rings |
| `_ser_stream`, `_unser_call_line` | 8 bytes each | Active growable serialization-stream descriptor and source line for unserialization diagnostics |
| `_elephc_eval_inventory_context` | 8 bytes | Eval context used while registering the module's native metadata |
| `_elephc_random_mt_uniform_fn` | 8 bytes | Optional Mt19937 bridge entry used by `array_rand()` and `shuffle()` |
| `_elephc_tls_last_error_fn`, `_elephc_tls_clear_error_fn` | 8 bytes each | Late-bound TLS error-query and error-reset callbacks |
| `_stream_error_code`, `_stream_error_tls`, `_stream_close_silent` | 8 bytes each | Stream error state and silent-close flag |
| `_stream_empty_error` | 1 byte | Empty stream-error string storage |
| `_php_exit_hook`, `_uncaught_report_mode` | 8 bytes each | Hosted-extension shutdown callback and uncaught `__debugInfo()` report mode |
| `_assert_values`, `_assert_texts`, `_assert_bindings` | 48, 96 and 64 bytes | The six assertion directives (`zend.assertions`, then the five `assert.*` ones): the value each parses to, a 16-byte owned-text slot per directive (a zero pointer means "never modified"), and the two 32-byte `assert.callback` bindings (current and startup) |
| `_assert_callback`, `_assert_callback_pending`, `_assert_deferred_throw` | 8 bytes each | The installed `assert.callback` as an owned `Mixed` cell, the flag telling that it changed since it was bound, and an exception an error handler threw for its deprecation, held until the new callback is bound |
| `_rt_tick_head`, `_rt_tick_tail`, `_rt_tick_count` | 8 bytes each | The `register_tick_function()` list (40-byte raw heap entries) and the program-wide `declare(ticks=N)` counter |
| `_time_limit_ptr`, `_time_limit_len`, `_time_limit_seconds`, `_time_limit_mode` | 8 bytes each | Owned `max_execution_time` text once the program changed it, the armed seconds the fatal error reports, and the timer selection (0 none, 1 `ITIMER_PROF`, 2 `ITIMER_VIRTUAL`) |
| `_time_limit_defer_hook` | 8 bytes | Hosted-extension timeout callback. Memoir declares it separately from the four request-reset words so the process retains its callback between requests. |
| `_include_path_ptr`, `_include_path_len` | 8 bytes each | Owned copy of `include_path` once the program changed it; a zero pointer means the startup value is live |
| `_rt_getopt_optind` | 8 bytes | The argument index `getopt()` stopped at, read by the lowering for `$rest_index` |
| `_rt_stdout_aborted` | 8 bytes | Set once a stdout write fails for good; the checked write then drops every later byte |
| `_vd_zval`, `_vd_zref` | 8 bytes each | 1 while `debug_zval_dump()` renders a value, and the owner count of the reference cell holding the next value |
| `_web_exit_handler`, `_web_shutdown_phase` | one exception-handler record, 8 bytes | `--web` builds only: the handler record the request prologue pushes so a late `exit()` has a handler to land in, and the flag set while the epilogue runs the shutdown functions |

### Global variables

Two 8-byte BSS slots store the program's command-line arguments:

```asm
.comm _global_argc, 8       ; saved argc from OS
.comm _global_argv, 8       ; saved argv pointer from OS
```

These are written once in `_main` (from the OS-provided `x0` and `x1`) and read by the `__rt_build_argv` routine to construct `$argv`.

### User global variables (`global $var`)

When a function uses `global $var`, the compiler allocates BSS storage for that variable:

```asm
.comm _gvar_x, 16, 3        ; 16 bytes for global $x (enough for string ptr+len or int/float)
.comm _gvar_y, 16, 3        ; 16 bytes for global $y
```

Each global variable gets 16 bytes of BSS storage (enough to hold any PHP value). The `_main` scope writes to these slots when assigning to variables that any function declares as `global`, and functions read/write through these slots instead of using local stack slots.

### Enum case singleton storage

User-defined enums also contribute BSS storage. During `emit_runtime_data_user()`, the compiler emits one 8-byte `.comm` symbol per declared case, using the mangled name from `enum_case_symbol(...)`.

These slots let enum cases behave like stable singleton values at runtime: codegen can load the canonical case address directly, and helper paths such as `Enum::from()` can compare or return those canonical case objects without constructing ad-hoc heap values.

### Static variables (`static $var`)

Static variables persist their value across calls to the same function. Each static variable gets two BSS allocations:

```asm
.comm _static_counter_count, 16, 3    ; 16 bytes for the persisted value
.comm _static_counter_count_init, 8, 3 ; 8-byte init flag (0 = uninitialized)
```

The naming pattern is `_static_FUNCNAME_VARNAME`. The init flag ensures the initial value expression is evaluated only on the first call. Reads and writes of the variable go directly to its BSS storage.

A static that its function uses as a reference (`$r = &$n`, a by-reference argument or capture, `unset($n)`, …) needs storage that other names can share and that outlives each of them. Its symbol then holds one owning pointer to a managed reference cell with a boxed `Mixed` payload, and the variable is an ordinary local that every call binds to that cell with an owner of its own. `src/types/static_local_references.rs` selects these statics for both the type checker and EIR lowering. Program exit and the web request reset release the symbol's share of the cell.

### Static properties (`ClassName::$prop`)

Static properties are class-scoped storage rather than object fields. During `emit_runtime_data_user()`, each effective declaring class property gets one 24-byte BSS slot:

```asm
.comm _static_prop_Counter_count, 24, 3 ; value, initialization and reference-layout words
```

The naming pattern comes from `static_property_symbol(...)`. Inherited static properties point back to the declaring class slot, so `Base::$count` and `Child::$count` share storage when the property is declared only on `Base`. When a subclass redeclares the static property, that subclass receives its own slot and `static::$count` dispatches to it through the called-class id at runtime. `_main` evaluates static-property defaults before user statements run, and later reads/writes load from or store to the resolved slot directly.

The optional native-reference runtime provides three C-ABI primitives for Mixed
static bindings. `__rt_reference_static_mixed_promote(binding)` transfers the raw
Mixed owner into an allocated managed cell and sets the layout word at byte 16.
Repeated promotion returns the same cell. `__rt_reference_static_mixed_payload`
returns either the raw binding or the managed cell as a borrowed payload address.
`__rt_reference_static_mixed_release` clears the binding and layout word, restores
the uninitialized marker and removes its weak type source before retiring the
cell. Escaped native aliases keep that cell alive independently. The BSS address
itself never has a managed header. With the capability selected, native,
inherited, eval and Reflection reads resolve this layout before exposing the
current borrowed PHP child. Process shutdown, request reset and application
shutdown retire the static binding through its cell-aware release helper.
Application root discovery already borrows the actual low-word owner, which is
the cell for a promoted binding. Automatic promotion remains deferred until
static writers and reference exports also use the validated publication path.
Native and native Reflection Mixed stores already dispatch an existing managed
binding through the canonical publisher, preserving the original boxed RHS.
Their EIR carries the source-file strictness (weak for Reflection's internal
setter) and an optional third operand identifying the transferred unwind owner.
Raw bindings keep the existing store path; no writer promotes them automatically.
Direct Mixed assignments box concrete temporaries and retire their source lease
before publication. Reflection keeps a separate boxed argument owner through the
setter call, then clears its unwind slot before releasing it. This preserves PHP's
different destructor timing for an assignment and an internal method argument.

A `buffer<T>`, `ptr` or `ptr<T>` static property keeps its handle or address in the slot's low word, as an instance property does. The word owns nothing: overwriting it frees no buffer, and shutdown releases nothing for it. Element writes (`Class::$buf[$i] = $v`) resolve the handle the slot holds and store into the buffer payload without writing the slot back. A typed pointer slot whose default is `null` is initialized to the zero word, while a typed buffer or pointer slot without a default carries the uninitialized marker in its high word until the first store.

Converting a boxed `Mixed` value into a concrete scalar, string, or object property does not transfer the source box. EIR releases an owning temporary after the store and leaves borrowed boxes untouched. Scalar payloads need no owner; strings are persisted exactly once and object payloads are independently retained. Matching boxed-to-boxed storage instead transfers an owned box, or acquires a borrowed source before storing it.

### Pending compound append leases

Plain nested assigns with converted keys use the same leases after publishing each parent.
Their generated live-guard Assign markers are consumed by EIR before statement lowering:
the apparent copy never acquires another owner and never reads a missing child. Key
conversion precedes the guard, so a throwing diagnostic retains the published parent,
and a returning diagnostic can invalidate a selection that no PHP owner preserves.

Parser-generated append cell aliases are ordinary retained Mixed boxes, not persistent PHP
reference sets. When a child lease replaces an older compiler parent, EIR pops the parent's
record, publishes the child, then releases the old parent slot. This keeps unwinding safe
without making dead compiler ancestors look like live PHP owners.

A selected object child retains that same rooted cell while EIR dispatches an append
through `ArrayAccess::offsetSet(null, value)`. The method borrows the receiver and
RHS roots; ordinary array/null children instead use the consuming boxed append helper.
Both branches retire the caller's roots after mutation and expose them to exception
unwinding when a user method throws.
Callable payloads are Closure objects but have no class-table object header. The boxed
setter releases a rejected value before entering the shared class-name Error helper,
rather than reading a callable descriptor as an object or dropping the write.

A fresh parent is preallocated with the indexed or associative representation required by
its next key before the missing-key callback runs. Around conversion and reads, a typed, non-retaining
EIR query counts both cell and payload owners. Their sum must be exactly three:
one pending compiler cell lease, its payload reference, and one surviving PHP owner.
A stored cell with an unshared payload remains writable, while a detached cell can
continue through exactly one independently boxed payload copy. Zero or multiple PHP
owners make the pending target stale. A final-place failure bypasses the operator and
yields null (or 1 for prefix increment). A non-final failure instead rebinds only the
compiler lease to a fresh empty Mixed array or hash, never to a saved PHP copy. A separate
keeper owns that scratch across child-lease transitions; a detached flag bypasses later
owner checks for this expression. Later keys, diagnostics, and the leaf operation still run.
If conversion caused the first loss, only that dimension's missing-key read is skipped.
A final conversion loss cancels before reading the missing leaf. Multiple root copies
that share one child slot do not add independent child owners. The detached-payload
case uses dedicated array conversion and hash insertion entries that preserve the already
selected payload instead of crossing another COW boundary. Both normal and cancellation
branches retire active leases in LIFO order. ARM64 and x86_64 use the same ownership
rules; non-array offsets keep their ordinary dispatch.

Nested write lowering captures computed keys and property receivers in source order, roots
them across RHS evaluation, and traverses writable parents afterwards. Each child is published
before an older receiver or key owner is retired. Short internal handlers preserve a pending
false-conversion exception through key-sensitive opcode completion, then transfer that
exception or chain it under a new key error without leaving an owner in both the frame and the
in-flight exception cell.

Local and static false-parent updates query the selected Mixed cell's reference count after notification
without acquiring another reference. A count of one means only the pending write pin remains;
the leaf read is skipped and an owned null is selected instead. The ARM64 and x86_64 emitters
read the same uniform heap header, including on the iOS targets.

## Memory limits and trade-offs

| Resource | Size | What happens when full |
|---|---|---|
| Stack | OS default (~8MB) | Stack overflow (crash) |
| String buffer | `--heap-size` (default 128 MB) | Resets each statement, bounded by the program budget |
| Numeric formatting spill rings | `_itoa_spill_ring` and `_float_spill_ring` = 256 bytes each; their indices = 8 bytes each | Slots wrap after eight integer or four float results; escaping results need ordinary owned string storage |
| print_r capture | `_print_r_ptr`, `_print_r_cap`, `_print_r_mode`, `_print_r_off` = 8 bytes each | Both return and echo modes render into growable raw heap storage. Finish persists the result with string metadata, frees the raw buffer, and clears state; cleanup releases abandoned captures |
| Output-buffer (`ob_*`) stack | `_ob_level`, `_ob_in_handler`, `_ob_flushing`, `_ob_implicit_flush` = 8 bytes each; `_ob_ptrs`, `_ob_lens`, `_ob_caps`, `_ob_handler_stubs`, `_ob_handler_envs`, `_ob_name_ptrs`, `_ob_name_lens`, `_ob_chunk_sizes`, `_ob_flags`, `_ob_started` = 512 bytes each (64 slots) | Up to 64 nested `ob_start()` levels; the buffer bodies themselves are heap-allocated (16KB default capacity, page-aligned chunk size + 1 when a chunk size is set, grown by doubling) |
| Web capture flag | `elephc_web_capture` = 8 bytes | `--web` bridge output-capture flag read by `__rt_stdout_write`; zero selects the plain `write(1, ...)` syscall path |
| Eval bridge hook slots | `_elephc_eval_ob_handler_fn`, `_elephc_eval_dynamic_object_destruct_fn`, `_elephc_eval_closure_bind_fn`, `_elephc_eval_wrap_callback_fn`, `_elephc_eval_object_gc_child_fn`, `_elephc_eval_object_release_fn`, `_elephc_eval_array_reference_retire_fn`, `_elephc_eval_object_clone_fn` = 8 bytes each | Late-bound Magician callbacks for eval-managed handlers, closures, callbacks, objects, references, and cloning |
| Heap | 128 MB (configurable) | Fatal error: "heap memory exhausted" |
| Heap and GC metadata | `_heap_off`, `_heap_free_list`, `_heap_debug_enabled`, `_heap_max`, and each `_gc_*` flag, counter, pointer, or timer = 8 bytes each; `_heap_small_bins` = 2048 bytes; `_heap_bin_marks` = heap size / 16 + 2 bytes | Fixed-size allocator, cycle-collector, destructor, pin, and timing bookkeeping |
| Weak-reference identity index | `_obj_weak_reference_index` = `(heap_size / 16 + 2) * 8` bytes, or 64 MiB plus 16 bytes for the default 128 MiB heap | One non-owning wrapper pointer per heap granule; it neither keeps keys alive nor acts as a collector root |
| Buffer descriptors | `_buffer_registry` = 196656 bytes (4097 descriptors × 48 bytes), `_buffer_registry_free` = 8 bytes, `_buffer_registry_next` = 8 bytes | Up to 4096 live buffers; freed descriptors are recycled with a new generation, while exhaustion aborts with `Fatal error: buffer registry exhausted` (an invalid requested size aborts earlier with `Fatal error: buffer_new() length is negative or exceeds the maximum buffer size`) |
| Exception and user-handler state | `_exc_handler_top`, `_exc_call_frame_top`, `_exc_value`, `_magic_set_guard_head`, and every `_php_error_handler_*` / `_php_exception_handler_*` slot = 8 bytes each | Active exception state and current user handlers; nested handler registrations use heap-backed linked stacks |
| Fiber scheduler state | `_fiber_current`, `_fiber_main_saved_sp`, `_fiber_main_saved_exc`, `_fiber_main_saved_call_frame`, `_fiber_main_saved_magic_set_guard` = 40 bytes total | Current-fiber and main-frame resume bookkeeping, including the magic-set recursion guard |
| Runtime diagnostics | `_rt_diag_suppression`, `_rt_diag_pending_ptr`, `_rt_diag_pending_len`, `_php_diagnostic_file`, `_php_diagnostic_file_len`, `_php_diagnostic_line` = 8 bytes each | Warning suppression plus deferred diagnostic message and source-location state |
| Resource inventory | `_resource_inventory_head`, `_resource_inventory_tail` = 16 bytes total | Heap-backed history used by `get_resources()`, including closed incarnations after descriptor reuse |
| Zip stream metadata | `_zip_stream_kind` = 256 bytes, `_zip_stream_uri_len` and `_zip_stream_mode_len` = 2048 bytes each, `_zip_stream_uri` = 65536 bytes, `_zip_stream_mode` = 4096 bytes | Wrapper-enabled binaries track metadata for 256 synthetic stream handles. Each slot reserves up to 256 URI bytes and 16 mode bytes. |
| Stream wrapper class name | `_runtime_wrapper_class_buf` = 1024 bytes | Scratch storage for the registered wrapper class name used in Zip extraction diagnostics. The extern string return copies the name. |
| Unmanaged reference-borrow state | `_rt_unmanaged_ref_borrow_top` = 8 bytes | Active boxed array-walk borrow chain used to reject escaping unmanaged element references |
| Reference validation roots | `_rt_reference_validation_pins_top` = 8 bytes | Active caller-owned root records excluded from PHP-visible reference-sharing counts |
| Monitoring and reference rendering | `elephc_probe_trace_fn`, `elephc_trace_active`, `elephc_instr_live_ptr`, `_vd_ref_prefix` = 8 bytes each | Trace handoff and propagation, the live-heap counter address, and a pending `var_dump()` reference marker |
| JSON state | `_json_last_error`, `_json_active_flags`, `_json_active_depth`, `_json_indent_depth`, `_json_depth_limit`, `_json_validate_idx`, `_json_validate_ptr`, `_json_validate_len`, `_json_decode_assoc`, `_json_error_source_ptr`, `_json_error_source_len`, `_json_error_candidate_ptr`, `_json_error_location_active`, `_json_error_line`, `_json_error_column`, `_json_error_scan_count`, `_json_error_scan_bytes` = 136 bytes total | Fixed-size bookkeeping for JSON calls and decode error locations. The candidate pointer is recorded in constant time; line and column are scanned from the original source only when an error is recorded. |
| Serialize/unserialize state | `_ser_value_counter`, `_ser_obj_count`, `_ser_legacy_active`, `_unser_count`, `_unser_legacy_active` = 8 bytes each; `_ser_obj_ptrs`, `_ser_obj_idxs`, `_unser_values` = 512KB each; `_unser_depth`, `_unser_allowed_mode`, `_unser_allowed_list`, `_unser_allowed_list_mixed`, `_unser_active`, `_unser_context` = 8 bytes each | `serialize()` object-dedup counters/maps and `unserialize()` reference registry, plus the decode depth limit, `allowed_classes` policy/list, active flag, and reentrancy snapshot; overflow degrades gracefully (serialize stops deduping, unserialize fails the ref) and reentrant decodes restore the outer context while legacy Serializable callbacks share references |
| Date/time state | `_strtotime_clock`, `_php_default_tz_len` = 8 bytes each; `_strtotime_iso_buf` = 64 bytes; `_php_tz_env`, `_php_tz_save` = 264 bytes each | `strtotime()` clock override, the scratch copy a one-digit-month/day ISO date is zero-padded into, plus default-timezone (`date_default_timezone_*`) env/save buffers and stored identifier length |
| CLI globals | `_global_argc`, `_global_argv` = 16 bytes total | Fixed-size bookkeeping |
| User globals | 16 bytes per `global $var` slot | Grows with number of referenced globals |
| Static vars | 24 bytes per `static $var` (`16 + 8 init flag`) | Grows with number of declared static locals |
| Static properties | 16 bytes per effective declaring class static property | Grows with number of declared and redeclared static properties |
| Array capacity | Fixed at creation until grow/re-hash logic runs | `__rt_array_new` / `__rt_hash_new` validate the requested size first: negative capacities allocate an empty payload region, and a `capacity * elem_size` (or `capacity * 64`) that does not fit in a non-negative machine word aborts with "Fatal error: requested array size exceeds the maximum allowed array size" instead of wrapping to a small allocation |
| Range element count | `range()` sizes its result from `\|end - start\| + 1` | An interval needing more than 1073741823 elements never reaches the allocator: the lowering guard raises reference PHP's catchable `ValueError` ("The supplied range exceeds the maximum array size: start=… end=… step=…") first, naming the ordered endpoints and `abs($step)`. The runtime's own overflow abort remains as the backstop |
| Fill element count | `array_fill()` sizes its result from `$count` | A `$count` past `INT_MAX` (2147483647) never reaches the allocator: the lowering guard raises reference PHP's catchable `ValueError` ("array_fill(): Argument #2 ($count) is too large"). Counts at or below the bound whose payload does not fit the heap still report "Fatal error: heap memory exhausted", which is what reference PHP reports as a memory-limit fatal too |
| Buffer length | Fixed at `buffer_new<T>()` | A negative length, a `length * stride` that does not fit in a non-negative machine word, or a runtime-converted length (int arithmetic, `mixed`, `int\|float`) that is not a whole number in the `int` range, aborts with "Fatal error: buffer_new() length is negative or exceeds the maximum buffer size" |
| C-string buffers | `_cstr_buf`, `_cstr_buf2` = 4KB inline each; `_cstr_base`/`_cstr_cap` and `_cstr2_base`/`_cstr2_cap` track the current block; `_empty_str` = 1 byte | A path, pattern, or command longer than 4KB grows into an owned block through `__rt_cstr_grow`/`__rt_cstr2_grow` instead of being truncated or overwriting adjacent runtime state; `_empty_str` is a safe zero-length string pointer |
| File descriptor state | Memoir-owned, with no fixed limit: `_eof_flags`, `_stream_read_filters`, `_stream_write_filters`, `_php_wrapper_fds`, `_stream_origin` (1 byte per fd); `_popen_files`, `_dir_handles`, `_glob_handles`, `_zstream_handles`, `_bzstream_handles`, `_iconv_handles`, `_tls_sessions`, `_stream_chunk_size`, `_stream_read_ahead` (8 bytes per fd); `_stream_connect_host`, `_user_filter_instances` (16 bytes per fd); on Apple targets only, `_iconv_write_options` (1 byte per fd). Each symbol is a 40-byte descriptor (block pointer, capacity, 16-byte zero entry, stride) whose libc-`realloc` block grows to the next power of two (at least 64 fds) on the first non-zero write past its capacity; `_php_wrapper_fds` starts on a 256-fd inline block that follows its descriptor, so marking the standard streams allocates nothing (a `--emit phpext` module resets its data, and re-marks fds 0-2, on every request) | Per-fd stream, process, directory, compression, iconv, TLS, chunk-size, connect-host, user-filter, and `php://` descriptor-wrapper bookkeeping for any descriptor number below the synthetic wrapper range (`0x40000000`). Reads past the capacity see the zero entry ("nothing attached") without growing; the blocks are process-lifetime metadata outside the PHP heap, so `--heap-debug` does not count them. `_stream_read_ahead` points at a libc block holding a filtered stream's unread bytes and its logical position; it is freed on close, on descriptor reuse, and by the web request reset. `_stream_last_raw_read` (8 bytes) records the pre-filter size of the last raw read so a refill can tell a chunk a filter swallowed from EOF. `_iconv_write_options` holds each `convert.iconv` write filter's own `//TRANSLIT`/`//IGNORE` bits; `_php_wrapper_fds` marks fds 0-2 (at startup and after each web request reset) and `php://stdin`/`php://fd/N`-style duplicates so a short `fread()` on them does not take PHP's greedy plain-file read |
| Stream filter scratch | `_stream_filter_buf`, `_stream_grow_scratch` = 64KB each | Scratch space for stream filters, including length-growing filters such as base64 and quoted-printable encoders |
| Stream context and callbacks | `_stream_context_options`, `_stream_notification_callback`, `_stream_open_opened_path_scratch`, `_url_stat_matched` | Current stream-context options hash, notification callback, wrapper opened-path scratch, and wrapper url_stat match flag (the per-fd TLS peer host lives in the growable `_stream_connect_host` table above) |
| TLS, compression, iconv, curl, crypto, and BCMath function slots | `_elephc_tls_*_fn`, `_zlib_*_fn`, `_bz2_*_fn`, `_iconv_*_fn`, `_elephc_iconv_*_fn`, `_elephc_curl_*_fn`, `_elephc_crypto_*_fn`, `_elephc_bcmath_*_fn` = 8 bytes per slot | Late-bound function pointers keep optional native support pay-for-use and are published only when the corresponding bridge is linked |
| HTTP/HTTPS/FTP buffers | `_http_resp_buf`, `_https_resp_buf`, `_user_wrapper_drain_buf`, `_phar_write_out` = 1MB each; `_http_req_scratch` = 8KB; `_http_redirect_path_buf`, `_fgc_url_retr` = 2KB each; `_fgc_url_addr`, `_fsockopen_addr` = 512 bytes each; `_ftp_resp_buf` = 4KB; `_ftp_data_addr`, `_ftp_cmd_scratch` = 64 bytes each; `_ftp_use_tls` = 8 bytes (FTPS handshake flag) | Protocol-specific response, request, redirect, FTP/FTPS, wrapper, and PHAR writer scratch buffers and flags |
| HTTP active context | `_http_active_ignore_errors`, `_http_active_max_redirects`, `_http_active_timeout_seconds`, `_http_active_proxy_ptr`, `_http_active_proxy_len`, `_http_active_host_ptr`, `_http_active_host_len`, `_http_redirect_path_len` | Fixed-size state shared between HTTP request construction and redirect/open helpers |
| Socket address scratch | `_recvfrom_addr_ptr`, `_recvfrom_addr_len`, `_accept_peer_ptr`, `_accept_peer_len` = 8 bytes each | Stores peer/address strings returned through by-reference socket parameters |
| Protocol/service lookup buffers | `_protoent_buf` = 32KB, `_servent_buf` = 1MB | Scratch buffers for protocol and service database lookups |
| Principal lookup buffers | `_principal_lookup_buf` = 4KB, `_etc_passwd_path`, `_etc_group_path`, `_principal_lookup_read_mode` | Scratch line buffer and fixed literals for `/etc/passwd` / `/etc/group` scans used by `chown()` / `chgrp()` string-name resolution without NSS |
| User wrapper and filter registries | `_user_wrappers`, `_user_wrapper_handles` = 2048 bytes each; `_user_filter_registry` = 4096 bytes | Registered stream wrappers, active wrapper handles, and user filter definitions (attached filter instances live in the growable per-fd `_user_filter_instances` table) |
| PHAR writer state | `_phar_write_len`, `_phar_write_tpl_len`, `_phar_write_path_ptr`, `_phar_write_path_len`, `_phar_write_entry_ptr`, `_phar_write_entry_len` = 8 bytes each | State paired with the 1MB `_phar_write_out` archive buffer |
| Data section | No fixed limit | Grows with number of unique literals |

## Memory management strategy

The opt-in web application lifecycle keeps this heap valid for the worker.
Its registered application, ordinary globals, and statics remain owning roots.
Request functions release local owners, the boundary detaches and releases
superglobals, then explicit cycle collection and resource inventory pruning
retire remaining request graphs. Newly stored application values follow normal
string persistence, reference counting, and COW; no boot-allocation immortality
or request-arena pointer escape is involved. The default web request lifecycle
continues to reclaim its entire arena. See
[Persistent Web Applications](../beyond-php/web-application.md).

elephc uses a **free-list allocator with reference counting plus a targeted cycle collector** — not pure bump-allocation, and not a whole-heap tracing runtime either. Memory is reclaimed in specific situations:

1. **Reference counting** — every heap allocation carries a 32-bit refcount (initialized to 1). When a reference is shared, `__rt_incref` increments it. When a reference is dropped, `__rt_decref_array`, `__rt_decref_hash`, or `__rt_decref_object` decrements it and frees the block when it reaches zero
2. **Copy-on-write splitting for arrays/hashes** — plain assignment still shares container storage, but the first mutating write clones a shared container before modifying it
3. **Codegen ownership tracking** — locals, globals, statics, `foreach` variables, `list(...)` targets, and call arguments are classified as owned or borrowed at compile time so new owners retain borrowed heap values before storing them
4. **Variable reassignment** — when `$x = "new value"` overwrites a string or array, the old heap block is freed or decreffed and returned to the allocator for reuse
5. **`unset($x)`** — explicitly frees the variable's heap allocation
6. **FFI string-call cleanup** — temporary C strings created for `extern function foo(string $s)` calls are released immediately after the native call returns
7. **String buffer reset** — the concat buffer resets at each statement, with strings that need to survive copied to heap via `__rt_str_persist`
8. **Stack memory** — automatically reclaimed when functions return
9. **Generator frame release** — Generator frames participate in object refcounting, with a custom deep-free branch for their frame slots and delegated iterator
10. **Resource scope-cleanup** — Mixed-boxed resources (tag 9) carry a resource-kind subtype in the high payload word, and `__rt_mixed_free_deep` runs the matching destructor when the box is released: kind 1 = native stream fd (`close()`), kind 2 = HashContext handle (`elephc_crypto_free` through `__rt_hash_ctx_free`), kind 3 = `popen` pipe (`__rt_pclose`, which closes the `FILE*` and reaps the child), kind 4 = `opendir` stream (`__rt_closedir`). Kind 0 resources (generic resources) are skipped, and every fd-backed kind also skips handles `>= 0x40000000` — synthetic wrapper handles and the `-1` sentinel that an explicit `fclose`/`pclose`/`closedir` stamps into the box so the descriptor is never released twice (even if its fd number was reused). Alias safety comes from the Mixed box refcount — `$b = $a` increfs the box, so only the last release triggers the destructor
11. **Process exit** — all memory reclaimed by the OS

### Temporary owners during native callbacks

Memoir allocates and retires the native work buffers used by string and file
helpers. When a buffer supplies bytes to a PHP warning handler, the runtime
registers its raw owner before dispatch. Ordinary return detaches the guard
and frees the buffer. Exception unwinding takes and frees the same owner.

The temporary receiver for a user stream wrapper path operation is a managed
object. Its Memoir guard keeps it live through the callback and releases it
during unwinding if the wrapper throws. Partial results from `unpack()` and
`array_count_values()` use the same guard while a warning handler can
interrupt array construction.

The mbstring and iconv adapters guard their foreign result records while
delivering diagnostics. On unwind, Memoir passes each record to its bridge's
release entry to retire the foreign buffers and any associated lease.

### JSON decoder construction owners

The native JSON parser builds an acyclic graph of fresh Mixed cells and
containers. Array insertion retains a borrowed child, so the parser releases
its original child reference immediately after insertion. Hash insertion
adopts the fresh value cell and persists the key bytes; the temporary decoded
key cell is released after insertion. Boxing a fresh array, hash, or stdClass
retires the builder's original container reference after Mixed acquires its own.

Recursive parse failures return normally while each parser frame releases its
partial container and any pending key. The outer `__rt_json_decode_mixed`
boundary temporarily masks only `JSON_THROW_ON_ERROR`, restores the caller's
flags after recursion, and then publishes the recorded exception. Parsing
invokes no PHP callbacks, so the temporary flag mask cannot be observed by user
code. Diagnostics retain the original parse error while cleanup completes.

Positional source strings are persisted into owned evaluation roots before
later arguments run. Those roots retire on success, parser exceptions, and
exceptions raised while evaluating a later argument. A decoded alias remains
alive through its own reference; releasing the parser's construction references
does not bypass normal copy-on-write or final-owner destruction.

### Unboxing a Mixed hands back a reference

`Op::MixedUnbox` extracts concrete storage from a checked Mixed source. Its callers include typed local/property assignment (`coerce_typed_assign_value`), call-argument and closure coercion, static method-call receivers, typed foreach slots, object-return coercion, and merge temps that retain a `??`-kept `?C` cell as an object or callable (#1628). Its lowering ends in `emit_unbox_mixed_to_owned_refcounted_result`, so a refcounted payload carries its own reference rather than borrowing the box's.

Call parameters declared `iterable` receive a raw array, hash or Traversable pointer, not the surrounding Mixed cell. After runtime argument validation, their layout-neutral unbox acquires the payload before the source lease is released. Enum interface calls also keep static-unpack arrays and projected values rooted while checking types before a later arity shortage. A typed variadic collector promoted to Mixed storage must pass through an EIR unpack/rebox adapter; forwarding its raw words would confuse typed element storage with boxed entries and lose named keys or actual counts.

An enum interface call zeroes a heap-result slot before publishing its cleanup
record. Every candidate may reject argument binding before storing a result, so
the guard cannot rely on a later successful store to make frame initialization
include that slot. `ZeroLocalSlot` initializes both string words, or the single
array/object pointer, and participates in the backend's local-store analysis.

An object return can consume an independent Mixed assignment-result cell, not just borrow a frame local. Return coercion first acquires the object payload and then releases that owned cell. Borrowed parameter/local cells retain their existing frame cleanup instead; releasing them as independent return temporaries would retire the same owner twice.

That makes it an owning temporary, and `LoweringContext::value_is_owning_temporary` says so. The distinction is not cosmetic: while the unboxed value was read as a borrow, the store that consumed it acquired a second reference, and the one slot release in the function epilogue never balanced it. The unboxed object stayed alive for the rest of the process, and so did everything it owned — five heap blocks per call for a `ReflectionAttribute`, whose name string and argument array go with it.

The shape to watch for when adding another unbox site: an acquire is only correct on top of a BORROW. Ask what the producing op's lowering already did before pairing one with it.

The native pipeline checks the mixed assignment to an object-refined property (#1115), repeated ReflectionClass construction (#1114) and property arguments passed to substr wrappers (#1208) with heap diagnostics in both IR modes.

### What is NOT freed

- **Non-adjacent free blocks** are still not compacted — fragmentation can still occur over time even though adjacent neighbors are coalesced on free and oversized free blocks are split on allocation
- **Pointer targets** are not ownership-tracked just because a raw pointer exists; the pointer value itself is only an address
- **Intermediate scratch strings** in `_concat_buf` are not individually freed — the buffer is simply reset per statement
- **General function epilogues** do not blanket-decref all heap locals. They now selectively clean up slots proven `Owned`, and exhaustive `if` / `elseif` / `else` branches can restore that cleanup when every fallthrough branch directly assigns the same heap-backed type to the same local. More dynamic borrowed/control-flow paths still remain excluded on purpose
- **Container-copying builtins** no longer blindly duplicate borrowed heap handles for common nested payload paths: refcounted runtime variants now retain values before new arrays/hash tables take ownership (`array` literals with spreads, `array_merge`, `array_chunk`, `array_slice`, `array_reverse`, `array_pad`, `array_unique`, `array_splice`, `array_diff`, `array_intersect`, `array_filter`, `array_fill`, `array_combine`, `array_fill_keys`)
- **Regression coverage now explicitly exercises** local aliases, borrowed nested-container returns, `Owned`/`Borrowed` control-flow merges, and scope-exit paths so future ownership work has focused tripwires instead of relying only on large end-to-end suites
- **Copies during protected destruction** can observe a Mixed cell whose last owner has already transferred to child release. `__rt_reference_array_copy` clones that borrowed cell's PHP value instead of retaining its zero-owner storage. Hash copies can retain an object whose destructor is active and read it after the original capture completes. Copying nested containers already partway through their own child destruction remains incomplete.
- **Raw/off-heap ownership cycles** are still outside the collector. `ptr` values, extern-managed buffers, and raw helper allocations (`kind=0`) are not traversed just because an address exists somewhere
- **Kind-0 resources** (generic/unknown resource kind, including synthetic user-wrapper handles `>= 0x40000000`) are not auto-freed by the Mixed deep-free path — their lifecycle remains managed by the wrapper layer or the user's explicit `close()` call. Kinds 1–4 (native stream fd, HashContext, `popen` pipe, `opendir` stream) are auto-released at scope exit
- **HashContext reuse after `hash_final()`** is memory-safe but not PHP-equivalent: `elephc_crypto_final` finalizes a *clone* and leaves the original handle live and owned by its Mixed box, so the box's kind-2 destructor frees it exactly once. A second `hash_final()` or a `hash_update()`/`hash_copy()` on the same handle therefore does not double-free or use-after-free (where PHP throws "Supplied resource is not a valid Hash Context resource"), it simply keeps hashing the still-live context (documented in `src/codegen_support/runtime/strings/hash_context.rs`)

### Targeted cycle collection

The runtime now includes a targeted collector for heap-backed `array`, associative-array/hash, and `object` graphs:

- the allocator header carries a uniform heap-kind tag (`raw`, `string`, `array`, `hash`, `object`, `boxed mixed`, `throwable`, `owned reference cell`)
- indexed arrays pack their runtime `value_type` into the same kind word so the collector knows whether their elements can contain nested heap pointers
- objects record runtime property tags/metadata, with `_class_gc_desc_*` tables as a compile-time fallback for property traversal; Generator frames are object-kind blocks with a custom deep-free branch keyed by `_generator_class_id`
- owned property references form `object -> cell -> value` graph edges; a local cell alias therefore roots the referenced graph independently of the original object
- mixed release paths use `__rt_decref_any`, so deep-free and GC walks can release nested strings/arrays/hashes/objects through one uniform dispatcher

`__rt_gc_collect_cycles` is intentionally narrower than a full tracing GC: it ignores strings and raw helper buffers as candidates, clears transient marks, counts heap-only incoming edges, and marks externally reachable container/object blocks. An object-destructor phase pins graph candidates before running PHP, then repeats root analysis before freeing the unmarked remainder. Heap-kind bit 18 identifies an artificial pin, distinct from snapshot membership bit 17, destructor completion bit 14, and reachability bit 16. `_gc_collecting` suppresses recursive collection throughout these phases; `_gc_freeing_unreachable` suppresses decrements of doomed graph children only during the final sweep. Destructor-side writes therefore update real ownership normally. `_gc_pin_head` links C-allocated snapshot chunks outside the PHP heap. This remains a non-moving collector for structural cycles, not Zend collector-buffer parity.

On x86_64, one outgoing-edge traversal caches incoming counts in transient
kind-word bits 19 through 30. The high 32-bit ELPH marker and actual refcounts
remain intact. Counts saturate at 4095; a saturated candidate uses the original
full-precision rescan of the selected graph before any root decision. Already reachable nodes
need no additional root classification. Each root scan clears cached fields
before destructor callbacks, and destructor mutations trigger fresh counting.
The ARM64 collector continues using its existing 32-bit incoming-count field.
Both ABIs enumerate retained eval-object children through the same callback.

Native callable descriptors are managed kind-9 graph nodes. Every dynamic producer
initializes capture storage and stamps that kind; static descriptors remain outside
the live heap. Callable slots (value tag 10) in arrays, hashes, object properties,
Mixed boxes and reference cells contribute real ownership edges. The shared capture
visitor mirrors final release metadata, including nested descriptors and by-reference
capture cells normalized through `__rt_reference_cell_owner`. This helper validates
the exact live allocation through the allocator bitmap before checking its kind,
with constant work independent of heap size. Nonfinal descriptor
releases queue candidates. Final sweep invokes protected descriptor teardown and
suppresses only doomed snapshot child owners; strings and excluded children still
release normally. Weak observers, throwing destructors and resurrection keep the
same lifetime rules as other graph nodes.

`__rt_gc_object_children` combines retained eval edges with native Fiber, Generator
and SPL owners, plus incomplete-object property hashes. The Fiber walk follows its callable, transfer value, pending
throwable, and any owned legacy trailing capture slots. Its visible start arguments,
caller pointers and saved frame pointers are borrowed and never contribute incoming
owner counts. Generator start arguments are independently owned boxed values;
its visitor also follows transfer, pending throwable, last key, last value and return
value slots. SplDoublyLinkedList, SplStack, SplQueue and SplFixedArray own their
internal storage array. Incomplete objects use class sentinel `-2` and own one
property hash at offset 24; their persisted name is a string, excluded from graph
edges. The visitor requires at least 32 payload bytes for that layout. Class identities and allocation bounds guard native layout
accesses. Structural work estimates inspect the same slots, and teardown routes
these owners through the common dispatcher to suppress doomed selected children.
Suspended coroutine activations publish pure typed owner visitors. Ordinary PHP
activation records retain their cleanup/frame/backtrace prefix and add a visitor
at offset 40 (48 bytes total). Compact 32-byte transferred-owner guards keep their
self-data prefix; native call-operand records already have 48 bytes. Frame walks
recognize these layouts before reading extended metadata. Saved registers and
caller pointers remain borrowed; the owned locals represented by activations are
real coroutine children.
Warning dispatch publishes the same complete 48-byte layout and visits its owned
argument and result boxes. Suspended error-handler registrations use a specialized
compact-record visitor for their saved PHP value, callable and initialized result
slot. Borrowed callback arguments and opaque eval-context handles are excluded.
Native cleanup clears each released slot before executing callbacks.

The generated visitor uses the same slot inventory, moved/borrowed exclusions,
reference-state predicates and initialized zero slots as exceptional frame cleanup.
Managed reference cells remain nodes; raw fallback cells expose their owned payload.
A private native hash set deduplicates physical owner-slot addresses across local
and call-operand relay records, while distinct slots still count as distinct owners.
Nested coroutine walks have separate contexts. Pure-cost mode allocates no set and
counts both activation records and inspected slots without following PHP values.

Native Fiber/Generator destructor entries force-close a suspended body before stack
release. A private class-sentinel unwind marker cannot match PHP catches; ordinary
finally lowering and exceptional cleanup retire the body locals. The entry boundary
absorbs only this marker. Real finally exceptions use protected destructor cleanup,
and the marker is never attached as a PHP-visible previous exception. Yield during
forced Generator close raises Error; Fiber suspension during forced Fiber close raises FiberError. Other Fiber
operations and nested engine-driven close retain PHP semantics. Doomed coroutine nodes run this stage with the collector's destructor pins
before a fresh reachability recount, so finally mutations and resurrection precede
sweep. Never-started or completed coroutines require no forced body execution.
The AST destruction-effect model accounts for these implicit callback throws even
when the class declares no PHP __destruct.
Eval catch clauses use the ordinary dynamic/native class and interface matcher,
including for `Throwable`, so they cannot consume the private unwind object.
Eval `finally` blocks still run and retain PHP control-override semantics.

`GeneratorYieldFrom` publishes an owning temporary through the ordinary EIR
call-operand ledger. Exceptional unwinding releases that owner before entering a
same-frame `finally`; borrowed local and external aliases keep their existing
lifetime. Its result is staged before argument cleanup so throwing teardown does
not strand the returned cell. `Fiber::start()` also boxes wire arguments explicitly
in EIR, under source-evaluation and call-operand owners. The native start buffer
continues to borrow those cells; callback parameter owners survive suspension,
while caller cleanup retires fresh wire boxes on return and throw.

Native callable proofs store logical capture indexes and validate current capacity,
environment binding counts, value tags and child identities. Reference bindings prove
the normalized owning cell; its changing payload is validated by the next typed edge.
Opaque eval callbacks and native object slots remain outside the proof cache and use
ordinary immediate collection when no separate rooted proof exists.

Application lifecycle enables a candidate queue instead of the physical heap scan.
Nonfinal graph decrements, including COW owner retirement, queue borrowed identities
with kind bit 31 for deduplication. The exact allocator live-base bitmap rejects
retired or interior addresses before a header is read. Reused storage participates
only if independently queued again. Discovery visits the forward closure iteratively
through the same typed child layouts used by ordinary marking.

A per-program visitor reads initialized owning globals and statics before expansion.
It anchors those roots, normalized Mixed/reference payloads, and direct object children,
without traversing array/hash contents. A non-owning spanning forest additionally records
paths through typed object, array, hash, Mixed and reference slots. Each lookup validates
exact live bases, current layout tags, bounds and child identities until it reaches a
fresh root anchor. Hash records store logical indexes and reacquire current entry storage
after rehashing. No mutation barrier is required: stale proofs fail validation and the
ordinary collector handles the affected graph. Opaque callback edges remain outside this
native-slot cache. Bootstrap builds and sorts the forest. Before path validation,
candidate discovery checks current snapshot membership to avoid duplicate work.
A parallel memo word records either a successful or an unproved path for the
current preparation epoch. An iterative second parent walk stamps every checked
prefix, including failures, so shared ancestors are not repeatedly revalidated.
No PHP callbacks run during preparation. Every prepare, including destructor
recounts, advances the epoch; wrapping clears all stamps before reuse. A negative
memo means only that this cached path does not prove liveness, never that the
node is unreachable. The ordinary collector still determines its ownership.

Every surviving unproved snapshot member adds its structural scan cost to the
saturating `_gc_proofs_debt` counter. `__rt_gc_node_scan_cost` charges one node plus
the child slots actually inspected: graph-array length, full hash capacity
(including holes and scalar/string entries), fixed and dynamic object properties,
and native retained-child slots. The native enumeration mode counts without
marking or acquiring owners. A request boundary rebuilds only after debt reaches
`max(256, _gc_proofs_cost)` of the preceding forest. Rebuilding resets the debt.
This amortizes reconstruction against candidate scan work and prevents each
small retained write from triggering a global walk and sort. Unproved values
still participate in the ordinary collector immediately; only proof-cache
maintenance waits for its budget. Newly retained large services can earn reusable
proofs through repeated closure work. A refresh can still cause an individual
request latency spike, and opaque ownership paths retain their conservative fallback.

Records use three machine words plus one parallel epoch word in reusable libc
storage, with geometric capacity. Within a preparation pass, lookup work depends
on the number of distinct validated prefixes and queries, each using logarithmic
record searches, instead of repeatedly walking shared paths. Rebuilding visits
and sorts the rooted graph. Diagnostic visited counts include structural slots,
validation, memo propagation and cache reconstruction. Native cache capacity
follows its largest recorded graph.

Anchor bit 20 is temporary and is removed before incoming-edge counting reuses that
field. References from excluded roots remain external to the candidate subset.
Destructor recounts retain previously pinned nodes even when resurrection gives them
a new global owner, so pin removal remains balanced. Only snapshot members suppress
child decrements during the final sweep; scalar/string array leaves always retire
through ordinary ownership.

Pending roots, anchors, and snapshot vectors use reusable libc buffers that own no PHP
references. Their counts are reset after use; capacities follow their largest observed
working sets. Surviving snapshot membership is cleared before a pending exception is
re-thrown. Candidate collection runs at the same safe points and request boundaries,
with the same destructor timing. Default request lifecycle retains physical heap scans.

### Performance characteristics

A loop such as `for ($i = 0; $i < 1000; $i++) { $s .= "x"; }` uses
[`__rt_str_append`](the-runtime.md#__rt_str_append--consuming-string-append) when
`$s` is an initialized plain string local and the right-hand side is a string
literal or an initialized plain string local. A borrowed parameter is allowed
on the right. The EIR admission rules for that shape, including `$s = $s . $rhs`,
are the **Consuming local string append** section of [The EIR Design](the-ir.md).
Parameters, captures, references, globals, extern or eval-visible storage, and
mixed or retyped slots stay on ordinary assignment: the previous value is
released and a new string is allocated.

For an admitted append, [`__rt_str_append`](the-runtime.md#__rt_str_append--consuming-string-append)
chooses between in-place reuse and a copy:

- A unique heap kind-1 string (refcount 1) whose right-hand side lies completely
  outside that allocation is extended in place when the new logical length fits
  in the header's payload capacity. The header size is the capacity. The
  returned pair's length word is the logical length. The helper writes only
  the new suffix and keeps the same owner.
- When that unique buffer is too small, growth is geometric: the helper doubles
  the previous capacity, then reserves at least the required length and at least
  16 bytes. A doubled size larger than `0xfffffff8` (the largest aligned payload
  the header can represent) is replaced by the exact required length. The new
  block is kind 1, the old prefix and the suffix are copied into it, and the
  previous kind-1 owner is released only after that copy finishes.
- Copy-on-write applies when the string is shared (refcount other than 1), when
  it is not kind 1 (a literal, a concat-scratch slice, or another non-owned
  view), or when the right-hand side overlaps the allocation, including a
  self-append. Those paths allocate independent storage and finish the copy
  before a kind-1 owner is retired. Shared and overlapping copies seed growth
  from the old logical length, so a retained snapshot does not keep doubling
  unused spare capacity. A non-kind-1 input has no capacity to double; its
  reservation is the required length, or 16 bytes when that is larger, and this
  helper leaves that input for its existing owner to release.
- Spare capacity is the trade-off. In the doubling case the new length still
  fits in twice the old capacity, so the live block keeps total capacity up to
  almost twice the logical length — and the existing prefix is copied only when
  the buffer grows. The copy volume of that loop stays linear in the final length.
  An append whose new length exceeds twice the old capacity reserves that exact
  length and copies the existing prefix into the new block.
  Shared and overlap copies seed that doubling from the logical length rather
  than from leftover capacity, and the same exact-length reservation applies
  when the new length exceeds twice that seed.
- An empty append returns the original owner and leaves its mbstring origin
  unchanged. A wrapping length, or a replacement the header cannot represent,
  reaches `__rt_alloc_overflow` before any payload byte is written.

The retained result is one block whose capacity follows the final length. Blocks
released by a growth copy return to the free list; the bump allocator supplies
a block when the free list cannot.

Native mbstring string identity belongs to the allocation containing the string
bytes. A kind-5 Mixed wrapper holding a string owns a separate byte buffer; the
identity belongs to that child, never to the wrapper. Its final heap release
skips the string-registry lookup; the child's release still retires its own
identity before allocator reuse. Eval array-reference observers retire before
this skip, including when a Mixed cell no longer contains its former array
value. Other allocation kinds retain their existing identity retirement path.

Heap identity registration marks its destination for final retirement, including
explicit INI binding and metadata copies. Collector metadata clears and
destructor-triggered rescans leave string and raw-buffer headers untouched:
these allocations have no cyclic graph edges, and their identity flag must
survive collection until the final owner releases the allocation.

The native INI registry records origins before the first INI call so copies made
earlier still share their logical identity. Initially, fresh strings and literals
store only their kind and length in the allocation-address map. Copying a tracked
full string or resolving it for INI promotes that origin to shared metadata;
fresh replacement detaches the source while existing aliases keep the old
origin. Repeated literal observations preserve both unresolved and resolved
origins. Scratch pointers and different-length views never inherit a tracked
identity.

Once a promoted fresh origin has no remaining copied aliases and has never been
resolved, refresh reuses that metadata allocation. Repeated update/copy/release
loops therefore avoid allocating shared metadata again on each update. Interned
or resolved origins and origins with live aliases still detach on replacement.

The map hashes internal allocation addresses with an integer mixer, independently
of PHP string-key hashing. Request reset releases every origin and identity lease
outside the map borrow, then reuses the empty table. Its capacity therefore follows
the worker thread's largest request instead of being allocated again each request.
No native byte storage is retained by that capacity. The callback benchmark
`cargo run -p elephc-mbstring --release --example native_ini_tracking` reports
allocation calls and timing for fresh strings, refreshes, literals, copies, and
256-string request resets. It measures the Rust callbacks; generated register
preservation hooks and HTTP request handling add separate costs.

### Packed integer prefixes in JSON arrays

The structural JSON decoder constructs each fresh indexed array with signed-i64 slots. A bounded, allocation-free token probe accepts only strict JSON integers within PHP's integer range, followed by JSON whitespace and a comma or closing bracket. It appends the raw value with `__rt_array_push_int`, preserving the ordinary separator, depth and error cleanup paths. It records the same token-start diagnostic candidate as recursive decoding.

At the first other token, `__rt_array_to_mixed` converts the existing integer prefix once before recursive decoding continues. This covers floats, oversized integers (including `JSON_BIGINT_AS_STRING`), strings, booleans, null and containers. Later elements keep the generic path; the decoder never rereads the whole array to choose its storage. Fully integer arrays remain packed under their Mixed container box. Existing runtime-header-aware consumers handle reads, COW, references, mutation and encoding. Construction owners remain unique and unpublished until the existing owned-container boxing transfer. Partial errors release either representation through ordinary array cleanup.

Packed integer leaves remain outside the cycle collector's swept-node set. When an unreachable graph owner releases one, the uniform decref dispatcher therefore performs an ordinary array decrement even during the final sweep. A surviving native alias keeps the buffer alive; the final owner releases it. Graph-backed array storage keeps its existing reachability and sweep suppression.
