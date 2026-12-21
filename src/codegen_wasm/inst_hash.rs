//! Purpose:
//! Lowers the EIR associative-array (hash) instructions — `HashNew`, `HashSet`,
//! `HashGet`, `HashUnset`, `HashAppend` (`$h[] = v`), and the `$a + $b` union family
//! (`HashUnion`, plus the cross-representation `ArrayUnion`, `ArrayHashUnion`, and
//! `HashArrayUnion`, plus indexed-to-hash promotion) — to WebAssembly for the
//! wasm32-wasi backend, materializing PHP
//! keys/values into the `(key_lo, key_hi)` / `(val_lo, val_hi, val_tag)` shapes the
//! `__rt_hash_*` runtime expects and reconstructing reads back into typed locals.
//!
//! Called from:
//! - `crate::codegen_wasm::inst::lower_instruction` for
//!   `Op::HashNew/HashGet/HashSet/HashUnset/HashAppend/HashUnion/ArrayUnion/`
//!   `ArrayHashUnion/HashArrayUnion/ArrayToHash`.
//!
//! Key details:
//! - The hash runtime (`crate::codegen_wasm::hashes`) owns inbound values itself:
//!   `__rt_hash_set` persists string values and increfs container values per the
//!   per-entry `val_tag`. So this lowering passes BORROWED representations (raw
//!   ptr/len, raw container pointer) rather than persisting/increfing here — the
//!   opposite of the native backend, whose `__rt_hash_set` does not take ownership.
//! - Each entry stores its value concretely plus a per-entry runtime tag (the same
//!   `crate::codegen::runtime_value_tag` scheme as the native targets). A Mixed-valued
//!   hash therefore stores concrete entries with their own tag; reads box back into a
//!   Mixed cell on demand. When a boxed Mixed source value flows into a CONCRETELY-typed
//!   hash it must be cast to the storage element type: `materialize_hash_value_tagged`
//!   applies the PHP `(bool)` cast via `__rt_mixed_cast_bool` (fully correct — it needs
//!   no float formatting), while the int/float/string casts remain `Unsupported` pending
//!   the deferred `strtod`/`%.14G` ftoa float↔string conversion.
//! - KEYS: integer/bool/float keys pass through inline; string keys are classified by
//!   `__rt_hash_normalize_key` (integer-like strings collapse to int keys); Mixed-cell
//!   keys go through `__rt_hash_key_from_mixed` (unbox + per-tag classification).
//! - REFCOUNTED READS: a `HashGet` result is EIR `MaybeOwned`, so the consumer may
//!   release it. To stay safe against that release the wasm reads return OWNED values
//!   even though the native backend returns a borrowed payload: a string element is
//!   copied with `__rt_str_persist`, a Mixed element is (re)boxed with
//!   `__rt_mixed_from_value` (which also yields a null cell on a miss, tag 8), and a
//!   container element is increfed (null-safe) before being returned. All read paths
//!   stay branchless via `select` plus null-safe runtime calls.

use super::context::{FnCtx, Result};
use super::inst::{operand, store_result};
use super::values::WasmRepr;
use super::wat::ValType;
use super::WasmError;
use crate::ir::{Immediate, Instruction, IrHeapKind, IrType, Op};
use crate::types::PhpType;

/// The in-band i64 null marker (`PHP_INT_MAX - 1`) the wasm32-wasi backend uses for
/// PHP null in scalar slots; a `HashGet` miss on a scalar-typed element yields it.
const NULL_SENTINEL: i64 = 0x7fff_ffff_ffff_fffe;

/// Lowers `Op::HashNew`: allocates an empty ordered-map hash with the immediate
/// capacity hint and the storage value tag derived from the result's `AssocArray`
/// element type (a Mixed-valued hash uses tag 7). `__rt_hash_set`/`__rt_hash_get`
/// tolerate a 0 capacity (set resizes first, get short-circuits), so the literal
/// pair count is passed through unclamped, matching the native backend.
pub(super) fn lower_hash_new(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let capacity = match &inst.immediate {
        Some(Immediate::Capacity(c)) => *c as i64,
        _ => return Err(WasmError::Unsupported("hash_new without a capacity".to_string())),
    };
    let result = inst
        .result
        .ok_or_else(|| WasmError::Unsupported("hash_new without a result".to_string()))?;
    let storage_value = ctx
        .function
        .value(result)
        .map(|v| v.php_type.codegen_repr())
        .map(assoc_storage_value_type)
        .unwrap_or(PhpType::Mixed);
    let value_tag = crate::codegen::runtime_value_tag(&storage_value) as i64;
    ctx.fb
        .ins(&format!("i64.const {}", capacity), "initial hash capacity");
    ctx.fb
        .ins(&format!("i64.const {}", value_tag), "hash storage value tag");
    ctx.fb
        .ins("call $__rt_hash_new", "allocate ordered-map hash");
    store_result(ctx, inst)
}

/// Lowers `Op::ArrayToHash` by consuming the indexed source and returning a
/// fresh associative hash, or forwarding storage that was already promoted.
/// PHP 8.2 alone carries the empty-literal `zend_empty_array` next-key origin;
/// the runtime applies it only when the promoted source is still empty. Runtime
/// mutators that can empty indexed storage are still capability-rejected; when
/// admitted they must add per-array next-key provenance instead of this literal flag.
pub(super) fn lower_array_to_hash(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let array = operand(inst, 0)?;
    ctx.emit_load_value(array)?;
    let empty_next_zero = matches!(
        crate::codegen_support::compile_php_version(),
        crate::web_prelude::PhpVersion::Php82
    );
    ctx.fb.ins(
        if empty_next_zero {
            "i32.const 1"
        } else {
            "i32.const 0"
        },
        "preserve PHP 8.2 empty-literal next-key origin",
    );
    ctx.fb.ins(
        "call $__rt_array_to_hash",
        "promote indexed array to ordered-map hash",
    );
    store_result(ctx, inst)
}

/// Drops the reference a freshly produced container temporary held, after a store gave the
/// hash its own.
///
/// `__rt_hash_set` and `__rt_hash_append` always INCREF an array, hash, object or callable
/// value (tags 4, 5, 6 and 10), because the entry owns a reference of its own. A value the EIR
/// produced as an `Owned` temporary is HANDED OVER by the store: it emits no release for it,
/// since the native store takes that reference over instead of retaining. Without this the
/// temporary kept one reference forever, so `["k" => [1, 2]]`, `["k" => new Foo]` and
/// `["k" => function () {}]` leaked the child every time the hash died. A `MaybeOwned` load
/// keeps the EIR's own release and must not be touched. Mixed-cell values are flattened and
/// handed over through `consumed_cell` instead.
fn release_handed_over_container(
    ctx: &mut FnCtx,
    value: crate::ir::ValueId,
    val_lo: &str,
    val_tag: &str,
) {
    let owned = matches!(
        ctx.function.value(value).map(|v| v.ownership),
        Some(crate::ir::Ownership::Owned)
    );
    let refcounted = val_tag
        .strip_prefix("i64.const ")
        .and_then(|tag| tag.parse::<i64>().ok())
        .is_some_and(|tag| matches!(tag, 4 | 5 | 6 | 10));
    if owned && refcounted {
        ctx.fb.ins(&format!("local.get {}", val_lo), "the stored container");
        ctx.fb.ins("i32.wrap_i64", "its pointer");
        ctx.fb.ins(
            "call $__rt_decref_any",
            "the temporary's own reference was handed to the entry",
        );
    }
}

/// Frees a string key or value `__rt_hash_set` just persisted a copy of, when nothing else owns
/// it.
///
/// The EIR hands a hash literal's value over to the entry (`["k" => $a . $i]` gets no `release`),
/// and its key too (`["k" . $i => 1]`), but the runtime keeps a copy of its own, so the
/// operand's block was left with no owner: one per element per iteration. The rule the array push applies to the same hand-over decides it.
fn free_persisted_string_temp(ctx: &mut FnCtx, value: crate::ir::ValueId) -> Result<()> {
    if !super::inst::value_is_an_unshared_temporary(ctx, value) {
        return Ok(());
    }
    if let WasmRepr::Str { ptr, .. } = ctx.value_repr(value)?.clone() {
        ctx.fb.ins(
            &format!("(call $__rt_heap_free_safe (local.get {ptr}))"),
            "the string the entry copied, which nothing else owns",
        );
    }
    Ok(())
}

/// Lowers `Op::HashSet` (`$h[k] = v`). Materializes the key and value into temp
/// locals, computes the per-entry runtime tag, calls the copy-on-write-aware
/// `__rt_hash_set` (which may clone/resize and which persists/increfs the value),
/// then writes the returned pointer back into the hash operand's value local and its
/// source slot — mirroring `lower_array_set`. Produces no result value; the hash
/// operand IS the in/out storage.
pub(super) fn lower_hash_set(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let hash = operand(inst, 0)?;
    let key = operand(inst, 1)?;
    let value = operand(inst, 2)?;

    let storage_value = hash_storage_value_type(ctx, hash);
    let value_ty = ctx
        .function
        .value(value)
        .map(|v| v.php_type.codegen_repr())
        .unwrap_or(PhpType::Mixed);

    let (key_lo, key_hi) = materialize_hash_key(ctx, key)?;
    let (val_lo, val_hi, val_tag, consumed_cell) =
        materialize_hash_value_tagged(ctx, value, &value_ty, &storage_value)?;
    guard_named_callable_value(ctx, &value_ty, &val_lo);

    // __rt_hash_set(hash, key_lo, key_hi, val_lo, val_hi, val_tag) -> hash'
    ctx.emit_load_value(hash)?;
    ctx.fb
        .ins(&format!("local.get {}", key_lo), "hash key low word");
    ctx.fb
        .ins(&format!("local.get {}", key_hi), "hash key high word");
    ctx.fb
        .ins(&format!("local.get {}", val_lo), "hash value low word");
    ctx.fb
        .ins(&format!("local.get {}", val_hi), "hash value high word");
    ctx.fb
        .ins(&val_tag, "hash value runtime tag");
    ctx.fb
        .ins("call $__rt_hash_set", "set hash element (COW, persists/increfs value)");
    // The flattened cell's reference had no other owner; drop it now that the runtime has
    // persisted or increfed whatever it needed out of it.
    if let Some(cell) = &consumed_cell {
        ctx.fb.ins(&format!("local.get {}", cell), "the flattened cell");
        ctx.fb
            .ins("call $__rt_decref_any", "its reference was handed to this store");
    } else {
        release_handed_over_container(ctx, value, &val_lo, &val_tag);
    }
    let parked = ctx.fresh_temp(ValType::I32);
    ctx.fb.ins(&format!("local.set {parked}"), "the hash the runtime returned");
    free_persisted_string_temp(ctx, value)?;
    if key != value {
        free_persisted_string_temp(ctx, key)?;
    }
    ctx.fb.ins(&format!("local.get {parked}"), "");

    // The runtime returned the (possibly cloned/resized) pointer: store it back into
    // the hash operand value's local and mirror it to the source slot so a later
    // LoadLocal sees the live pointer.
    ctx.emit_store_value(hash)?;
    super::inst::write_back_container_slot(ctx, hash)?;
    Ok(())
}

/// Aborts when a hash value that is a callable descriptor is a NAMED (string/array) callable:
/// the entry would carry the callable tag and read back as a Closure where php holds a string
/// or an array.
fn guard_named_callable_value(ctx: &mut FnCtx, value_ty: &PhpType, val_lo: &str) {
    if *value_ty == PhpType::Callable {
        ctx.fb.ins(&format!("local.get {}", val_lo), "callable descriptor");
        ctx.fb.ins("i32.wrap_i64", "descriptor pointer");
        ctx.fb.ins(
            "call $__rt_callable_box_guard",
            "a named (string/array) callable would be stored as a Closure; abort instead",
        );
    }
}

/// Lowers `Op::HashUnset` (`unset($h[$k])`). Materializes the key into temp locals and calls
/// `__rt_hash_unset`, which copy-on-write splits the table, removes the matching entry (releasing
/// its owned key/value payloads), splices it out of the insertion-order chain, tombstones the
/// slot, and returns the unique (possibly cloned) pointer. That pointer is written back into the
/// hash operand's value local and its source slot, mirroring `lower_hash_set`. A missing key is a
/// runtime no-op. Produces no result value; the hash operand IS the in/out storage.
pub(super) fn lower_hash_unset(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let hash = operand(inst, 0)?;
    let key = operand(inst, 1)?;

    let (key_lo, key_hi) = materialize_hash_key(ctx, key)?;

    // __rt_hash_unset(hash, key_lo, key_hi) -> hash'
    ctx.emit_load_value(hash)?;
    ctx.fb
        .ins(&format!("local.get {}", key_lo), "hash key low word");
    ctx.fb
        .ins(&format!("local.get {}", key_hi), "hash key high word");
    ctx.fb.ins(
        "call $__rt_hash_unset",
        "remove hash element (COW, releases key/value, tombstones slot)",
    );

    // The runtime returned the (possibly cloned) pointer: store it back into the hash operand
    // value's local and mirror it to the source slot so a later LoadLocal sees the live pointer.
    ctx.emit_store_value(hash)?;
    super::inst::write_back_container_slot(ctx, hash)?;
    Ok(())
}

/// Lowers `Op::HashSpread` — one `...$source` operand of an associative array literal.
///
/// The destination is MUTATED and the op has no result, so the possibly-reallocated pointer the
/// helper answers is written back into the destination operand's own value and mirrored into its
/// source slot, exactly as `hash_set` and `hash_append` do.
///
/// The saturating integer append is the one failure: `__rt_hash_spread` answers 0 there rather
/// than raising, so the raise sits here — the same shape, and the same failure code, as the bare
/// append it is made of.
pub(super) fn lower_hash_spread(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let dest = operand(inst, 0)?;
    let source = operand(inst, 1)?;
    ctx.emit_load_value(dest)?;
    ctx.emit_load_value(source)?;
    ctx.fb.ins(
        "call $__rt_hash_spread",
        "merge the source in: string keys preserved, integer keys renumbered",
    );
    let merged = ctx.fresh_temp(ValType::I32);
    ctx.fb
        .ins(&format!("local.set {}", merged), "capture the merged pointer");
    ctx.fb
        .ins(&format!("local.get {}", merged), "merged pointer");
    ctx.fb.ins("i32.eqz", "saturated append key occupied?");
    ctx.fb
        .ins("if", "PHP append failure (non-returning exceptional edge)");
    let has_main = ctx
        .module
        .functions
        .iter()
        .any(|function| function.flags.is_main);
    if has_main {
        // Catchable `Error` when the module can catch (`emit_runtime_failure`, code 7).
        super::inst::emit_runtime_failure(
            ctx,
            7,
            "report Cannot add element to the array as occupied",
        );
    } else {
        ctx.fb
            .ins("call $__rt_fail_callable_dispatch", "reactor-mode append failure");
        ctx.fb
            .ins("unreachable", "elephc-trap:post-noreturn:hash-spread-occupied");
    }
    ctx.fb.ins("end", "end of the append-failure edge");
    ctx.fb
        .ins(&format!("local.get {}", merged), "the merged hash pointer");
    ctx.emit_store_value(dest)?;
    super::inst::write_back_container_slot(ctx, dest)?;
    Ok(())
}

/// Lowers `Op::HashAppend` (`$h[] = v`). Materializes the value into temp locals and
/// computes its per-entry runtime tag exactly like `lower_hash_set`, but lets the runtime
/// load the persisted integer append key and delegate to copy-on-write-aware
/// `__rt_hash_set` (which persists/increfs the value). A zero runtime result denotes
/// php-src's occupied saturated append key: command modules report `Error` through
/// failure code 7, while import-free reactors retain a classified trap edge. The
/// nonzero returned pointer is written back into the hash operand and source slot.
pub(super) fn lower_hash_append(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let hash = operand(inst, 0)?;
    let value = operand(inst, 1)?;

    let storage_value = hash_storage_value_type(ctx, hash);
    let value_ty = ctx
        .function
        .value(value)
        .map(|v| v.php_type.codegen_repr())
        .unwrap_or(PhpType::Mixed);

    let (val_lo, val_hi, val_tag, consumed_cell) =
        materialize_hash_value_tagged(ctx, value, &value_ty, &storage_value)?;
    guard_named_callable_value(ctx, &value_ty, &val_lo);

    // __rt_hash_append(hash, val_lo, val_hi, val_tag) -> hash'
    ctx.emit_load_value(hash)?;
    ctx.fb
        .ins(&format!("local.get {}", val_lo), "append value low word");
    ctx.fb
        .ins(&format!("local.get {}", val_hi), "append value high word");
    ctx.fb
        .ins(&val_tag, "append value runtime tag");
    ctx.fb.ins(
        "call $__rt_hash_append",
        "append at persisted next int key (COW, persists/increfs value)",
    );
    let appended = ctx.fresh_temp(ValType::I32);
    ctx.fb
        .ins(&format!("local.set {}", appended), "capture append result pointer");
    // Same hand-over as the keyed store: see `materialize_hash_value_tagged`.
    if let Some(cell) = &consumed_cell {
        ctx.fb.ins(&format!("local.get {}", cell), "the flattened cell");
        ctx.fb
            .ins("call $__rt_decref_any", "its reference was handed to this append");
    } else {
        release_handed_over_container(ctx, value, &val_lo, &val_tag);
    }
    ctx.fb
        .ins(&format!("local.get {}", appended), "append result pointer");
    ctx.fb.ins("i32.eqz", "saturated append key occupied?");
    ctx.fb
        .ins("if", "PHP append failure (non-returning exceptional edge)");
    let has_main = ctx
        .module
        .functions
        .iter()
        .any(|function| function.flags.is_main);
    if has_main {
        // Catchable `Error` when the module can catch (`emit_runtime_failure`, code 7).
        super::inst::emit_runtime_failure(
            ctx,
            7,
            "report Cannot add element to the array as occupied",
        );
    } else {
        ctx.fb.ins(
            "unreachable",
            "elephc-trap:non-public:reactor-hash-append-occupied import-free reactors are outside the public command surface",
        );
    }
    ctx.fb.ins("end", "end append failure guard");
    ctx.fb
        .ins(&format!("local.get {}", appended), "successful append pointer");

    // The runtime returned the (possibly cloned/resized) pointer: store it back into the
    // hash operand value's local and mirror it to the source slot so a later LoadLocal
    // sees the live pointer.
    ctx.emit_store_value(hash)?;
    super::inst::write_back_container_slot(ctx, hash)?;
    Ok(())
}

/// Raises php's `TypeError` when either operand of an array `+` is a null pointer.
///
/// A statically array-typed operand can still be null at run time: a missed element read of an
/// `array<array<T>>` answers a null pointer. php reports `Unsupported operand types: null +
/// array` (or `array + null`); the union helpers would dereference the null instead and trap.
/// Both operands null is php's integer 0, which the array-typed result cannot hold, so that one
/// stops with a named fatal. Checked before the helper runs, in php's left-then-right order.
fn emit_union_null_guard(
    ctx: &mut FnCtx,
    left: crate::ir::ValueId,
    right: crate::ir::ValueId,
) -> Result<()> {
    for (left_null, right_null, code, reason) in [
        (true, true, super::function::UNION_NULL_BOTH_FAILURE_CODE, "null + null"),
        (true, false, super::function::UNION_NULL_LEFT_FAILURE_CODE, "null + array"),
        (false, true, super::function::UNION_NULL_RIGHT_FAILURE_CODE, "array + null"),
    ] {
        ctx.emit_load_value(left)?;
        if left_null {
            ctx.fb.ins("i32.eqz", "left operand is a null pointer?");
        } else {
            ctx.fb.ins("i32.eqz", "left operand is a null pointer?");
            ctx.fb.ins("i32.eqz", "left operand is present");
        }
        ctx.emit_load_value(right)?;
        ctx.fb.ins("i32.eqz", "right operand is a null pointer?");
        if !right_null {
            ctx.fb.ins("i32.eqz", "right operand is present");
        }
        ctx.fb.ins("i32.and", "this operand pairing");
        ctx.fb.ins("if", reason);
        super::inst::emit_runtime_failure(ctx, code, reason);
        ctx.fb.ins("end", "end null-operand guard");
    }
    Ok(())
}

/// Lowers `Op::HashUnion` (`$a + $b` where both operands are associative arrays). Loads
/// the two borrowed hash pointers and calls `__rt_hash_union`, which clones the left
/// operand (left/order wins) and appends the right operand's key-absent entries. The
/// result is a fresh OWNED hash, stored into the instruction's result local.
///
/// Unlike the native backend — which calls `__rt_hash_to_mixed` to re-box a concretely
/// stored union result into Mixed cells when the result type is Mixed-valued — the wasm
/// hash always stores entries concretely with a per-entry tag and boxes on read, so a
/// heterogeneous result already matches what a later Mixed-valued `HashGet` expects. No
/// conversion pass is emitted here.
pub(super) fn lower_hash_union(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let left = operand(inst, 0)?;
    let right = operand(inst, 1)?;

    emit_union_null_guard(ctx, left, right)?;
    // __rt_hash_union(a, b) -> result; both operands are borrowed hash pointers.
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(right)?;
    ctx.fb.ins(
        "call $__rt_hash_union",
        "left-wins hash union (fresh owned result)",
    );
    store_result(ctx, inst)
}

/// Lowers `Op::ArrayUnion` (`$a + $b` where both operands are dense indexed arrays).
/// Loads the two borrowed array pointers and calls `__rt_array_union`, which clones the
/// left operand and appends the right operand's index-`>= a.len` tail (left wins on key
/// collision). The result is a fresh OWNED indexed array stored into the result local.
pub(super) fn lower_array_union(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let left = operand(inst, 0)?;
    let right = operand(inst, 1)?;

    emit_union_null_guard(ctx, left, right)?;
    // __rt_array_union(a, b) -> result; both operands are borrowed indexed-array pointers.
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(right)?;
    ctx.fb.ins(
        "call $__rt_array_union",
        "left-wins indexed-array union (fresh owned result)",
    );
    store_result(ctx, inst)
}

/// Lowers `Op::ArrayHashUnion` (`$a + $b` with an indexed left operand and a hash right
/// operand). Loads the borrowed indexed-array and hash pointers and calls
/// `__rt_array_hash_union`, which promotes the left indexed entries to integer-keyed hash
/// entries and then merges the right hash's key-absent entries (left wins). The result is
/// a fresh OWNED hash. No Mixed-promotion pass is needed (see [`lower_hash_union`]).
pub(super) fn lower_array_hash_union(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let left = operand(inst, 0)?;
    let right = operand(inst, 1)?;

    emit_union_null_guard(ctx, left, right)?;
    // __rt_array_hash_union(a, b) -> result; a = borrowed indexed array, b = borrowed hash.
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(right)?;
    ctx.fb.ins(
        "call $__rt_array_hash_union",
        "indexed+hash union promoting left positions to integer keys",
    );
    store_result(ctx, inst)
}

/// Lowers `Op::HashArrayUnion` (`$a + $b` with a hash left operand and an indexed right
/// operand). Loads the borrowed hash and indexed-array pointers and calls
/// `__rt_hash_array_union`, which clones the left hash and appends the right indexed
/// entries whose integer positions are absent from the left (left wins). The result is a
/// fresh OWNED hash. No Mixed-promotion pass is needed (see [`lower_hash_union`]).
pub(super) fn lower_hash_array_union(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let left = operand(inst, 0)?;
    let right = operand(inst, 1)?;

    emit_union_null_guard(ctx, left, right)?;
    // __rt_hash_array_union(a, b) -> result; a = borrowed hash, b = borrowed indexed array.
    ctx.emit_load_value(left)?;
    ctx.emit_load_value(right)?;
    ctx.fb.ins(
        "call $__rt_hash_array_union",
        "hash+indexed union appending missing integer keys",
    );
    store_result(ctx, inst)
}

/// Probes a hash for a key without materializing its value, and leaves the `found`
/// flag and the stored value tag in fresh locals. Both key-presence questions PHP asks
/// are answered from those two words alone.
fn emit_hash_key_probe(
    ctx: &mut FnCtx,
    hash: crate::ir::ValueId,
    key: crate::ir::ValueId,
) -> Result<(String, String)> {
    let (key_lo, key_hi) = materialize_hash_key(ctx, key)?;
    ctx.emit_load_value(hash)?;
    ctx.fb
        .ins(&format!("local.get {}", key_lo), "hash key low word");
    ctx.fb
        .ins(&format!("local.get {}", key_hi), "hash key high word");
    ctx.fb.ins("call $__rt_hash_get", "probe the hash for the key");

    // (found i32, vlo i64, vhi i64, vtag i64) — the tag is on top.
    let vtag = ctx.fresh_temp(ValType::I64);
    ctx.fb
        .ins(&format!("local.set {}", vtag), "captured value tag");
    let discard_hi = ctx.fresh_temp(ValType::I64);
    ctx.fb
        .ins(&format!("local.set {}", discard_hi), "value high word (unused)");
    let discard_lo = ctx.fresh_temp(ValType::I64);
    ctx.fb
        .ins(&format!("local.set {}", discard_lo), "value low word (unused)");
    let found = ctx.fresh_temp(ValType::I32);
    ctx.fb
        .ins(&format!("local.set {}", found), "captured found flag");
    Ok((found, vtag))
}

/// Lowers `Op::HashIsset` (`isset($h[k])`).
///
/// PHP answers TRUE only when the key is present AND its value is not null — measured on
/// php-src 8.5.6, where `["b" => null]` gives `isset` false but `array_key_exists` true.
/// A stored null carries tag 8, which is also what a miss reports, so the two conditions
/// collapse into one comparison; the `found` flag is still needed because a hit on tag 8
/// and a miss must stay distinguishable for `array_key_exists`, which shares this probe.
pub(super) fn lower_hash_isset(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let hash = operand(inst, 0)?;
    let key = operand(inst, 1)?;
    let (found, vtag) = emit_hash_key_probe(ctx, hash, key)?;

    ctx.fb.ins(&format!("local.get {}", found), "found flag");
    ctx.fb
        .ins(&format!("local.get {}", vtag), "stored value tag");
    ctx.fb.ins("i64.const 8", "PHP null tag");
    ctx.fb.ins("i64.ne", "the stored value is not null");
    ctx.fb.ins("i32.and", "present and non-null");
    ctx.fb.ins("i64.extend_i32_u", "widen the bool to the PHP int repr");
    store_result(ctx, inst)
}

/// Lowers `array_key_exists($k, $h)`, which asks ONLY whether the key is present — a
/// stored null answers TRUE here and FALSE for `isset`. Note the reversed operand order:
/// the needle comes first in PHP's signature.
pub(super) fn lower_array_key_exists(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let key = operand(inst, 0)?;
    let hash = operand(inst, 1)?;
    let (found, _vtag) = emit_hash_key_probe(ctx, hash, key)?;

    ctx.fb.ins(&format!("local.get {}", found), "found flag");
    ctx.fb.ins("i64.extend_i32_u", "widen the bool to the PHP int repr");
    store_result(ctx, inst)
}

/// Lowers `Op::HashGet` (`$h[k]`). Materializes the key, calls `__rt_hash_get` (which
/// returns `(found, value_lo, value_hi, value_tag)`), captures all four results, then
/// reconstructs the typed result:
/// - an integer/bool element yields the raw i64 payload (the null sentinel on a miss);
/// - a float element reinterprets the payload bits (0.0 on a miss);
/// - a string element is copied into an OWNED heap string via `__rt_str_persist` (an
///   empty owned string on a miss, which the runtime handles safely);
/// - a Mixed element is (re)boxed via `__rt_mixed_from_value`: a fresh OWNED cell on a
///   hit of any tag, and a null cell on a miss (the runtime returns tag 8, so
///   `$h[missing]` boxes to PHP null);
/// - a concrete container element is retained and returned through exact
///   pointer storage carrying `T|null` PHP metadata.
///
/// All refcounted results are returned OWNED to honor the EIR `MaybeOwned` contract on a
/// `HashGet` result, so a consumer that releases the value cannot use-after-free the
/// hash's own stored reference. Every path stays branchless via `select` plus null-safe
/// runtime calls. Integer reads can also materialize the target's nullable
/// `(payload, tag)` scalar representation.
/// Lowers the untyped 3-operand `Op::RuntimeCall` that reads `$mixed[$key]`.
///
/// The EIR emits this whenever the receiver's PHP type is `mixed`, which happens as soon as one
/// read feeds another — `$deep["db"]["host"]` reaches it because the inner `hash_get` answers
/// `mixed`. Nothing about the receiver is known here, so the whole dispatch belongs to
/// `__rt_mixed_array_get`; this only normalizes the key the way that helper (and `__rt_hash_get`
/// under it) expects, which is the same materializer every other hash read uses.
///
/// The third operand is PHP's own warning flag: normal reads diagnose a missing key, while
/// `isset()` and `??` read exactly the same way and stay quiet.
pub(super) fn lower_mixed_array_get(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let receiver = operand(inst, 0)?;
    let key = operand(inst, 1)?;
    let warn = operand(inst, 2)?;
    let result = inst.result.ok_or_else(|| {
        WasmError::Unsupported("mixed array read without a result".to_string())
    })?;
    let result_ir = ctx.function.value(result).map(|v| v.ir_type);
    if !matches!(result_ir, Some(IrType::Heap(IrHeapKind::Mixed))) {
        return Err(WasmError::Unsupported(format!(
            "mixed array read into {:?}",
            result_ir
        )));
    }

    let (key_lo, key_hi) = materialize_hash_key(ctx, key)?;
    ctx.emit_load_value(receiver)?; // i32 Mixed cell pointer
    ctx.fb
        .ins(&format!("local.get {}", key_lo), "normalized key low word");
    ctx.fb
        .ins(&format!("local.get {}", key_hi), "normalized key high word");
    ctx.emit_load_value(warn)?;
    ctx.fb.ins("i32.wrap_i64", "warning flag as i32");
    ctx.fb.ins(
        "call $__rt_mixed_array_get",
        "read $mixed[$key], dispatching on the receiver's runtime tag",
    );
    store_result(ctx, inst)
}

/// Lowers `Op::HashGet`: looks the key up in the hash and answers the value in the result's
/// representation.
pub(super) fn lower_hash_get(ctx: &mut FnCtx, inst: &Instruction) -> Result<()> {
    let hash = operand(inst, 0)?;
    let key = operand(inst, 1)?;
    let result = inst
        .result
        .ok_or_else(|| WasmError::Unsupported("hash_get without a result".to_string()))?;
    let result_repr = ctx.value_repr(result)?.clone();
    let result_ir = ctx.function.value(result).map(|v| v.ir_type);

    // Reject void before emitting the call so the stack stays balanced.
    if matches!(result_repr, WasmRepr::Void) {
        return Err(WasmError::Unsupported(format!(
            "hash_get into {:?}",
            result_repr
        )));
    }

    let (key_lo, key_hi) = materialize_hash_key(ctx, key)?;

    // __rt_hash_get(hash, key_lo, key_hi) -> (found i32, vlo i64, vhi i64, vtag i64)
    ctx.emit_load_value(hash)?;
    ctx.fb
        .ins(&format!("local.get {}", key_lo), "hash key low word");
    ctx.fb
        .ins(&format!("local.get {}", key_hi), "hash key high word");
    ctx.fb
        .ins("call $__rt_hash_get", "look up hash element");

    // Capture all four results; the value tag is on top of the stack.
    let vtag = ctx.fresh_temp(ValType::I64);
    ctx.fb.ins(&format!("local.set {}", vtag), "captured value tag");
    let vhi = ctx.fresh_temp(ValType::I64);
    ctx.fb.ins(&format!("local.set {}", vhi), "captured value high word");
    let vlo = ctx.fresh_temp(ValType::I64);
    ctx.fb.ins(&format!("local.set {}", vlo), "captured value low word");
    let found = ctx.fresh_temp(ValType::I32);
    ctx.fb.ins(&format!("local.set {}", found), "captured found flag");

    match result_repr {
        WasmRepr::I64(_) => {
            // Scalar element: raw payload on a hit, the null sentinel on a miss.
            ctx.fb.ins(&format!("local.get {}", vlo), "element payload");
            ctx.fb
                .ins(&format!("i64.const {}", NULL_SENTINEL), "null sentinel for a miss");
            ctx.fb.ins(&format!("local.get {}", found), "found flag (i32 cond)");
            ctx.fb.ins("select", "found ? payload : null sentinel");
            store_result(ctx, inst)
        }
        WasmRepr::F64(_) => {
            // Float element: reinterpret the payload bits; a miss yields 0.0.
            ctx.fb.ins(&format!("local.get {}", vlo), "element payload bits");
            ctx.fb.ins("i64.const 0", "zero bits for a miss");
            ctx.fb.ins(&format!("local.get {}", found), "found flag (i32 cond)");
            ctx.fb.ins("select", "found ? bits : 0");
            ctx.fb.ins("f64.reinterpret_i64", "payload bits -> float");
            store_result(ctx, inst)
        }
        WasmRepr::Tagged { .. } => {
            // Nullable integer: the hash runtime already reports the canonical
            // value tag (0 on a hit, 8 on a miss).
            ctx.fb.ins(&format!("local.get {}", vlo), "integer payload");
            ctx.fb.ins(&format!("local.get {}", vtag), "integer/null tag");
            ctx.fb.ins("i32.wrap_i64", "narrow value tag to i32");
            store_result(ctx, inst)
        }
        WasmRepr::Str { .. } => {
            // Own a copy of the borrowed hash string; a miss (vlo=0, vhi=0) persists an
            // empty owned string, which __rt_str_persist handles safely.
            ctx.fb
                .ins(&format!("local.get {}", vlo), "stored string ptr (extended)");
            ctx.fb.ins("i32.wrap_i64", "string ptr -> i32");
            ctx.fb
                .ins(&format!("local.get {}", vhi), "stored string length");
            ctx.fb
                .ins("call $__rt_str_persist", "own a copy of the hash string");
            // Returns (ptr i32, len i64) — exactly the Str repr's component order.
            store_result(ctx, inst)
        }
        WasmRepr::Ptr(_) => match result_ir {
            Some(IrType::Heap(IrHeapKind::Mixed)) => {
                // Box-on-read: a fresh owned Mixed cell on any hit tag; on a miss the
                // runtime returns tag 8, so this boxes a null cell ($h[missing] is null).
                ctx.fb.ins(&format!("local.get {}", vtag), "element tag");
                ctx.fb.ins(&format!("local.get {}", vlo), "element low word");
                ctx.fb.ins(&format!("local.get {}", vhi), "element high word");
                ctx.fb
                    .ins("call $__rt_mixed_from_value", "box hash element into a Mixed cell");
                store_result(ctx, inst)
            }
            Some(IrType::Heap(_)) => {
                // Container element: incref the borrowed pointer (null-safe, a no-op on a
                // miss) so the caller owns a reference, then select null on a miss.
                let ptr = ctx.fresh_temp(ValType::I32);
                ctx.fb
                    .ins(&format!("local.get {}", vlo), "stored container ptr (extended)");
                ctx.fb.ins("i32.wrap_i64", "container ptr -> i32");
                ctx.fb
                    .ins(&format!("local.set {}", ptr), "captured container pointer");
                ctx.fb
                    .ins(&format!("local.get {}", ptr), "container pointer to retain");
                ctx.fb
                    .ins("call $__rt_incref", "retain the borrowed container (null-safe)");
                ctx.fb.ins(&format!("local.get {}", ptr), "container pointer");
                ctx.fb.ins("i32.const 0", "null pointer for a miss");
                ctx.fb.ins(&format!("local.get {}", found), "found flag (i32 cond)");
                ctx.fb.ins("select", "found ? container : null");
                store_result(ctx, inst)
            }
            _ => Err(WasmError::Unsupported(
                "hash_get into a non-heap pointer".to_string(),
            )),
        },
        // Void was rejected above.
        _ => Err(WasmError::Unsupported(
            "hash_get result reconstruction".to_string(),
        )),
    }?;
    if inst.op == Op::HashGet {
        emit_undefined_hash_key_warning_if_missing(ctx, &key_lo, &key_hi, &found);
    }
    Ok(())
}

/// Emits PHP's undefined-array-key warning when a normalized hash lookup misses.
///
/// Integer keys use the signed formatter. String keys keep their original bytes
/// and are quoted, matching PHP's distinct diagnostics for the two key classes.
fn emit_undefined_hash_key_warning_if_missing(
    ctx: &mut FnCtx,
    key_lo: &str,
    key_hi: &str,
    found: &str,
) {
    ctx.fb
        .ins(&format!("local.get {found}"), "hash lookup found flag");
    ctx.fb.ins("i32.eqz", "hash key is missing");
    ctx.fb.ins("if", "warn only when the hash lookup missed");
    ctx.fb
        .ins(&format!("local.get {key_hi}"), "normalized hash key class");
    ctx.fb.ins("i64.const -1", "integer-key marker");
    ctx.fb.ins("i64.eq", "missing key is integer?");
    ctx.fb.ins("if", "format an integer key without quotes");
    ctx.fb
        .ins(&format!("local.get {key_lo}"), "missing integer key");
    ctx.fb.ins(
        "call $__rt_warn_undefined_array_key_int",
        "emit PHP undefined integer-key warning",
    );
    ctx.fb.ins("else", "format a string key with quotes");
    ctx.fb
        .ins(&format!("local.get {key_lo}"), "missing string key pointer");
    ctx.fb.ins("i32.wrap_i64", "string key pointer -> i32");
    ctx.fb
        .ins(&format!("local.get {key_hi}"), "missing string key length");
    ctx.fb.ins("i32.wrap_i64", "string key length -> i32");
    ctx.fb.ins(
        "call $__rt_warn_undefined_array_key_str",
        "emit PHP undefined string-key warning",
    );
    ctx.fb.ins("end", "end normalized key warning dispatch");
    ctx.fb.ins("end", "continue with the stored null result");
}

/// Materializes a hash key into two i64 temp locals `(key_lo, key_hi)`.
///
/// Integer and boolean keys pass through with `key_hi = -1` (the int-key marker);
/// float keys truncate toward zero and wrap finite out-of-range values modulo 2^64
/// to an int key, matching PHP's 64-bit array-key coercion result.
/// String keys are classified by `__rt_hash_normalize_key` (integer-like strings
/// collapse to int keys, others keep `key_hi = len`). A Mixed-cell key is unboxed and
/// classified by `__rt_hash_key_from_mixed`. Other representations (e.g. a tagged
/// scalar, or a non-Mixed heap pointer used as an offset) return a clean `Unsupported`.
pub(super) fn materialize_hash_key(ctx: &mut FnCtx, key: crate::ir::ValueId) -> Result<(String, String)> {
    let key_lo = ctx.fresh_temp(ValType::I64);
    let key_hi = ctx.fresh_temp(ValType::I64);
    let key_ir = ctx.function.value(key).map(|v| v.ir_type);
    let repr = ctx.value_repr(key)?.clone();
    match repr {
        WasmRepr::I64(_) => {
            ctx.emit_load_value(key)?;
            ctx.fb
                .ins(&format!("local.set {}", key_lo), "int hash key low word");
            ctx.fb.ins("i64.const -1", "int-key marker (key_hi = -1)");
            ctx.fb
                .ins(&format!("local.set {}", key_hi), "int hash key high word");
        }
        WasmRepr::F64(_) => {
            ctx.emit_load_value(key)?;
            ctx.fb
                .ins("i64.reinterpret_f64", "raw float hash-key bits");
            ctx.fb
                .ins("call $__rt_float_to_int", "apply PHP float hash-key coercion");
            ctx.fb
                .ins(&format!("local.set {}", key_lo), "float hash key low word");
            ctx.fb.ins("i64.const -1", "int-key marker (key_hi = -1)");
            ctx.fb
                .ins(&format!("local.set {}", key_hi), "float hash key high word");
        }
        WasmRepr::Str { .. } => {
            // String key: integer-like strings collapse to int keys, others stay strings.
            ctx.emit_load_value(key)?; // ptr (i32), len (i64) — len on top
            ctx.fb
                .ins("call $__rt_hash_normalize_key", "classify string key (int-like -> int key)");
            ctx.fb
                .ins(&format!("local.set {}", key_hi), "normalized hash key high word");
            ctx.fb
                .ins(&format!("local.set {}", key_lo), "normalized hash key low word");
        }
        WasmRepr::Ptr(_) if matches!(key_ir, Some(IrType::Heap(IrHeapKind::Mixed))) => {
            // Mixed-cell key: unbox + per-tag classification in the runtime helper.
            ctx.emit_load_value(key)?; // i32 Mixed cell pointer
            ctx.fb
                .ins("call $__rt_hash_key_from_mixed", "classify a Mixed array key");
            ctx.fb
                .ins(&format!("local.set {}", key_hi), "Mixed hash key high word");
            ctx.fb
                .ins(&format!("local.set {}", key_lo), "Mixed hash key low word");
        }
        other => {
            return Err(WasmError::Unsupported(format!("hash key of {:?}", other)))
        }
    }
    Ok((key_lo, key_hi))
}

/// Materializes a hash value into two i64 temp locals `(val_lo, val_hi)`.
///
/// Scalars use the low word (the high word is unused); a float reinterprets its bits;
/// a string passes its borrowed `(ptr, len)` (the runtime persists an owned copy); a
/// heap pointer passes its borrowed pointer (the runtime increfs). The per-entry tag
/// (computed separately) tells `__rt_hash_set` which ownership step to take.
fn materialize_hash_value(ctx: &mut FnCtx, value: crate::ir::ValueId) -> Result<(String, String)> {
    let val_lo = ctx.fresh_temp(ValType::I64);
    let val_hi = ctx.fresh_temp(ValType::I64);
    let repr = ctx.value_repr(value)?.clone();
    match repr {
        WasmRepr::I64(_) => {
            ctx.emit_load_value(value)?;
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "scalar hash value low word");
            ctx.fb.ins("i64.const 0", "scalar hash value high word unused");
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "store value high word");
        }
        WasmRepr::F64(_) => {
            ctx.emit_load_value(value)?;
            ctx.fb
                .ins("i64.reinterpret_f64", "float bits -> value low word");
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "float hash value low word");
            ctx.fb.ins("i64.const 0", "float hash value high word unused");
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "store value high word");
        }
        WasmRepr::Str { .. } => {
            // Pass the borrowed (ptr, len); __rt_hash_set persists an owned copy.
            ctx.emit_load_value(value)?; // ptr (i32), len (i64) — len on top
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "string length -> value high word");
            ctx.fb.ins("i64.extend_i32_u", "string ptr -> i64 value low word");
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "string ptr -> value low word");
        }
        WasmRepr::Ptr(_) => {
            // Pass the borrowed heap pointer; __rt_hash_set increfs per the tag.
            ctx.emit_load_value(value)?; // i32 pointer
            ctx.fb
                .ins("i64.extend_i32_u", "heap ptr -> i64 value low word");
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "heap hash value low word");
            ctx.fb.ins("i64.const 0", "heap hash value high word unused");
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "store value high word");
        }
        other => {
            return Err(WasmError::Unsupported(format!(
                "hash value of {:?}",
                other
            )))
        }
    }
    Ok((val_lo, val_hi))
}

/// Materializes a hash-store value into `(val_lo, val_hi, val_tag)`, applying a PHP
/// runtime cast when a boxed Mixed source value flows into a concretely-typed hash.
///
/// For a heterogeneous (`Mixed`/`Iterable`) hash the value is stored concretely with
/// its own per-entry tag — no cast (delegates to [`materialize_hash_value`] +
/// [`hash_value_tag`]). For a concretely-typed hash a `Mixed`/`Union`/`TaggedScalar`
/// source must be cast to the storage element type. The int/float/bool casts go through
/// `__rt_mixed_cast_int`/`__rt_mixed_cast_float`/`__rt_mixed_cast_bool` and return a
/// scalar (int, raw f64 bits, or bool), so the concrete hash entry simply stores those
/// bits. The string cast uses `__rt_mixed_cast_string_ref`, the BORROWED variant: it
/// returns a `(ptr, len)` into the float scratch (or the source cell's own string) with
/// no `__rt_str_persist`, because `__rt_hash_set` persists inbound strings into its own
/// storage — passing the always-persisting `__rt_mixed_cast_string` result there would
/// double-persist and leak the cast's owned copy. The cast reads the borrowed Mixed cell
/// non-destructively; the source temp's release is handled by the ownership pass, exactly
/// as on the native backend.
fn materialize_hash_value_tagged(
    ctx: &mut FnCtx,
    value: crate::ir::ValueId,
    value_ty: &PhpType,
    storage_value: &PhpType,
) -> Result<(String, String, String, Option<String>)> {
    // A heterogeneous hash stores the value FLAT — tag at +40, payload at +24/+32 — so a
    // Mixed CELL source must be unboxed into those three words rather than parked as a
    // pointer under tag 7. Storing the pointer read back as a cell-holding-a-cell, and
    // `$c[$k] = $c[$k] + 1` in a loop then stacked one more level of indirection every
    // iteration; the counter printed empty because nothing follows that chain.
    if matches!(storage_value, PhpType::Mixed | PhpType::Iterable)
        && matches!(
            ctx.function.value(value).map(|v| v.ir_type),
            Some(IrType::Heap(IrHeapKind::Mixed))
        )
    {
        let val_tag = ctx.fresh_temp(ValType::I64);
        let val_hi = ctx.fresh_temp(ValType::I64);
        let val_lo = ctx.fresh_temp(ValType::I64);
        let cell = ctx.fresh_temp(ValType::I32);
        ctx.emit_load_value(value)?;
        ctx.fb
            .ins(&format!("local.tee {}", cell), "the cell being flattened");
        ctx.fb.ins(
            "call $__rt_mixed_unbox",
            "flatten the cell into the hash entry's own (tag, lo, hi)",
        );
        // The helper answers (tag, lo, hi) with `hi` on top.
        ctx.fb
            .ins(&format!("local.set {}", val_hi), "unboxed value high word");
        ctx.fb
            .ins(&format!("local.set {}", val_lo), "unboxed value low word");
        ctx.fb
            .ins(&format!("local.set {}", val_tag), "unboxed value tag");
        // A freshly produced `Owned` temporary is HANDED OVER: the EIR emits no release for
        // it, because the store used to take the cell pointer itself. Flattening leaves that
        // reference with no owner, so it is dropped here — but only after the call, since a
        // string's payload is BORROWED out of the cell and `__rt_hash_set` persists it.
        // A `MaybeOwned` load keeps the EIR's own release and must not be touched.
        let consumed = matches!(
            ctx.function.value(value).map(|v| v.ownership),
            Some(crate::ir::Ownership::Owned)
        )
        .then_some(cell);
        return Ok((val_lo, val_hi, format!("local.get {}", val_tag), consumed));
    }
    let needs_cast = !matches!(storage_value, PhpType::Mixed | PhpType::Iterable)
        && matches!(
            value_ty,
            PhpType::Mixed | PhpType::Union(_) | PhpType::TaggedScalar
        );
    if !needs_cast {
        let (val_lo, val_hi) = materialize_hash_value(ctx, value)?;
        return Ok((
            val_lo,
            val_hi,
            format!("i64.const {}", hash_value_tag(value_ty, storage_value)),
            None,
        ));
    }

    // Concrete storage with a boxed Mixed source: cast at runtime. Only a real Mixed
    // cell pointer can be cast; a Union/TaggedScalar that does not lower to one is not
    // yet supported.
    let value_ir = ctx.function.value(value).map(|v| v.ir_type);
    let repr = ctx.value_repr(value)?.clone();
    let is_mixed_cell = matches!(repr, WasmRepr::Ptr(_))
        && matches!(value_ir, Some(IrType::Heap(IrHeapKind::Mixed)));

    match storage_value {
        PhpType::Int if is_mixed_cell => {
            let val_lo = ctx.fresh_temp(ValType::I64);
            let val_hi = ctx.fresh_temp(ValType::I64);
            ctx.emit_load_value(value)?; // i32 Mixed cell pointer
            ctx.fb.ins(
                "call $__rt_mixed_cast_int",
                "PHP (int) cast of the boxed mixed value",
            );
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "cast int -> value low word");
            ctx.fb.ins("i64.const 0", "int hash value high word unused");
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "store value high word");
            Ok((
                val_lo,
                val_hi,
                format!("i64.const {}", crate::codegen::runtime_value_tag(&PhpType::Int) as i64),
                None,
            ))
        }
        PhpType::Float if is_mixed_cell => {
            let val_lo = ctx.fresh_temp(ValType::I64);
            let val_hi = ctx.fresh_temp(ValType::I64);
            ctx.emit_load_value(value)?; // i32 Mixed cell pointer
            ctx.fb.ins(
                "call $__rt_mixed_cast_float",
                "PHP (float) cast of the boxed mixed value -> raw f64 bits",
            );
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "cast float bits -> value low word");
            ctx.fb.ins("i64.const 0", "float hash value high word unused");
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "store value high word");
            Ok((
                val_lo,
                val_hi,
                format!("i64.const {}", crate::codegen::runtime_value_tag(&PhpType::Float) as i64),
                None,
            ))
        }
        PhpType::Str if is_mixed_cell => {
            // Borrowed (ptr, len) so __rt_hash_set persists the single owned copy.
            let val_lo = ctx.fresh_temp(ValType::I64);
            let val_hi = ctx.fresh_temp(ValType::I64);
            let sp = ctx.fresh_temp(ValType::I32);
            let sl = ctx.fresh_temp(ValType::I32);
            ctx.emit_load_value(value)?; // i32 Mixed cell pointer
            ctx.fb.ins(
                "call $__rt_mixed_cast_string_ref",
                "PHP (string) cast of the boxed mixed value (borrowed, no persist)",
            );
            ctx.fb
                .ins(&format!("local.set {}", sl), "pop cast string length (result 1, on top)");
            ctx.fb
                .ins(&format!("local.set {}", sp), "pop cast string pointer (result 0)");
            ctx.fb.ins(&format!("local.get {}", sp), "cast string pointer");
            ctx.fb.ins("i64.extend_i32_u", "cast string ptr -> i64 value low word");
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "store value low word");
            ctx.fb.ins(&format!("local.get {}", sl), "cast string length");
            ctx.fb.ins("i64.extend_i32_u", "cast string len -> i64 value high word");
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "store value high word");
            Ok((
                val_lo,
                val_hi,
                format!("i64.const {}", crate::codegen::runtime_value_tag(&PhpType::Str) as i64),
                None,
            ))
        }
        PhpType::Bool if is_mixed_cell => {
            let val_lo = ctx.fresh_temp(ValType::I64);
            let val_hi = ctx.fresh_temp(ValType::I64);
            ctx.emit_load_value(value)?; // i32 Mixed cell pointer
            ctx.fb.ins(
                "call $__rt_mixed_cast_bool",
                "PHP (bool) cast of the boxed mixed value",
            );
            ctx.fb
                .ins(&format!("local.set {}", val_lo), "cast bool -> value low word");
            ctx.fb.ins("i64.const 0", "bool hash value high word unused");
            ctx.fb
                .ins(&format!("local.set {}", val_hi), "store value high word");
            Ok((
                val_lo,
                val_hi,
                format!("i64.const {}", crate::codegen::runtime_value_tag(&PhpType::Bool) as i64),
                None,
            ))
        }
        _ => Err(WasmError::Unsupported(format!(
            "hash store cast of a mixed value into {:?} storage: the cast needs a real \
             Mixed cell pointer (union/tagged-scalar non-cell sources are not yet \
             supported)",
            storage_value
        ))),
    }
}

/// Returns the per-entry runtime tag for a hash-set payload, mirroring the native
/// `hash_set_value_tag`. For a Mixed/Iterable-valued hash the tag describes the source
/// value's own type (so a heterogeneous hash stores concrete entries); for a
/// concretely-typed hash the tag is the storage element type's tag.
fn hash_value_tag(value_ty: &PhpType, storage_value_ty: &PhpType) -> i64 {
    if matches!(storage_value_ty, PhpType::Mixed | PhpType::Iterable) {
        crate::codegen::runtime_value_tag(value_ty) as i64
    } else {
        crate::codegen::runtime_value_tag(storage_value_ty) as i64
    }
}

/// Extracts the storage value element type of an `AssocArray`, defaulting to Mixed for
/// any other (defensive) shape so an unknown hash is treated as heterogeneous.
fn assoc_storage_value_type(ty: PhpType) -> PhpType {
    match ty {
        PhpType::AssocArray { value, .. } => value.codegen_repr(),
        _ => PhpType::Mixed,
    }
}

/// Reads the storage value element type of the hash operand value, defaulting to Mixed.
fn hash_storage_value_type(ctx: &FnCtx, hash: crate::ir::ValueId) -> PhpType {
    ctx.function
        .value(hash)
        .map(|v| v.php_type.codegen_repr())
        .map(assoc_storage_value_type)
        .unwrap_or(PhpType::Mixed)
}

/// Emits the byte address of hash entry `cursor` — `hash + 40 + cursor*72` (a 40-byte
/// header then 72-byte entries) — into a fresh i32 temp local and returns its name.
/// `src` is the hash pointer local; `cursor` is the i64 slot-index local.
fn hash_entry_addr(ctx: &mut FnCtx, src: &str, cursor: &str) -> String {
    let entry = ctx.fresh_temp(ValType::I32);
    ctx.fb.ins(&format!("local.get {}", src), "hash base pointer");
    ctx.fb.ins("i32.const 40", "skip the 40-byte header");
    ctx.fb.ins("i32.add", "address of the first entry");
    ctx.fb.ins(&format!("local.get {}", cursor), "current slot index");
    ctx.fb.ins("i64.const 72", "entry stride (bytes)");
    ctx.fb.ins("i64.mul", "slot * 72");
    ctx.fb.ins("i32.wrap_i64", "byte offset -> i32");
    ctx.fb.ins("i32.add", "entry = first_entry + slot*72");
    ctx.fb.ins(&format!("local.set {}", entry), "hash entry address");
    entry
}

/// Emits a load of the i64 field at `offset` from the entry whose address is in `entry`.
fn load_entry_field(ctx: &mut FnCtx, entry: &str, offset: i32, comment: &str) {
    ctx.fb.ins(&format!("local.get {}", entry), "hash entry address");
    ctx.fb.ins(&format!("i32.const {}", offset), "field offset");
    ctx.fb.ins("i32.add", "field address");
    ctx.fb.ins("i64.load", comment);
}

/// Lowers a hash `foreach` VALUE read (`Op::IterCurrentValue` over an associative array).
/// Reads `value_lo@+24` / `value_hi@+32` / `value_tag@+40` from the entry at (`src`,
/// `cursor`) and reconstructs the result exactly as `lower_hash_get` does on a hit — no
/// miss is possible, since the cursor points at a live entry: a scalar yields the raw
/// payload, a float reinterprets it, a string is a borrowed view of the entry's bytes (the
/// binding's `acquire` copies it), a Mixed value is (re)boxed via `__rt_mixed_from_value`, and a
/// container is increfed. Refcounted results are OWNED (a foreach value variable is
/// `MaybeOwned`).
pub(super) fn lower_hash_iter_value(
    ctx: &mut FnCtx,
    inst: &Instruction,
    src: &str,
    cursor: &str,
) -> Result<()> {
    let result = inst
        .result
        .ok_or_else(|| WasmError::Unsupported("iter value without a result".to_string()))?;
    let result_repr = ctx.value_repr(result)?.clone();
    let result_ir = ctx.function.value(result).map(|v| v.ir_type);
    let entry = hash_entry_addr(ctx, src, cursor);
    match result_repr {
        WasmRepr::I64(_) => {
            load_entry_field(ctx, &entry, 24, "scalar element payload");
            store_result(ctx, inst)
        }
        WasmRepr::F64(_) => {
            load_entry_field(ctx, &entry, 24, "float element payload bits");
            ctx.fb.ins("f64.reinterpret_i64", "payload bits -> float");
            store_result(ctx, inst)
        }
        WasmRepr::Str { .. } => {
            // A BORROWED view of the entry's bytes: the EIR treats a string foreach value as
            // borrowed and binds it through `acquire`, which takes the copy. Persisting one here
            // too left this one with no owner, one per element visited.
            load_entry_field(ctx, &entry, 24, "stored string ptr (extended)");
            ctx.fb.ins("i32.wrap_i64", "string ptr -> i32");
            load_entry_field(ctx, &entry, 32, "stored string length");
            store_result(ctx, inst)
        }
        WasmRepr::Ptr(_) => match result_ir {
            Some(IrType::Heap(IrHeapKind::Mixed)) => {
                load_entry_field(ctx, &entry, 40, "element tag");
                load_entry_field(ctx, &entry, 24, "element low word");
                load_entry_field(ctx, &entry, 32, "element high word");
                ctx.fb
                    .ins("call $__rt_mixed_from_value", "box hash element into a Mixed cell");
                store_result(ctx, inst)
            }
            Some(IrType::Heap(_)) => {
                let ptr = ctx.fresh_temp(ValType::I32);
                load_entry_field(ctx, &entry, 24, "stored container ptr (extended)");
                ctx.fb.ins("i32.wrap_i64", "container ptr -> i32");
                ctx.fb
                    .ins(&format!("local.set {}", ptr), "captured container pointer");
                ctx.fb
                    .ins(&format!("local.get {}", ptr), "container pointer to retain");
                ctx.fb
                    .ins("call $__rt_incref", "retain the borrowed container (null-safe)");
                ctx.fb.ins(&format!("local.get {}", ptr), "owned container pointer");
                store_result(ctx, inst)
            }
            _ => Err(WasmError::Unsupported(
                "iter value into a non-heap pointer".to_string(),
            )),
        },
        other => Err(WasmError::Unsupported(format!("iter value into {:?}", other))),
    }
}

/// Lowers a hash `foreach` KEY read (`Op::IterCurrentKey` over an associative array).
/// Reads `key_lo@+8` / `key_hi@+16` from the entry at (`src`, `cursor`) and reconstructs
/// the result: an int-typed key yields the raw `key_lo`; a string-typed key is copied
/// owned via `__rt_str_persist`; a Mixed/boxed key is boxed via `__rt_mixed_from_value`
/// with the tag chosen at runtime (`key_hi == -1` ⇒ int tag 0, else string tag 1), so a
/// heterogeneous int/string key set boxes correctly.
pub(super) fn lower_hash_iter_key(
    ctx: &mut FnCtx,
    inst: &Instruction,
    src: &str,
    cursor: &str,
) -> Result<()> {
    let result = inst
        .result
        .ok_or_else(|| WasmError::Unsupported("iter key without a result".to_string()))?;
    let result_repr = ctx.value_repr(result)?.clone();
    let entry = hash_entry_addr(ctx, src, cursor);
    match result_repr {
        WasmRepr::I64(_) => {
            load_entry_field(ctx, &entry, 8, "int key value");
            store_result(ctx, inst)
        }
        WasmRepr::Str { .. } => {
            load_entry_field(ctx, &entry, 8, "stored key ptr (extended)");
            ctx.fb.ins("i32.wrap_i64", "key ptr -> i32");
            load_entry_field(ctx, &entry, 16, "stored key length");
            ctx.fb
                .ins("call $__rt_str_persist", "own a copy of the string key");
            store_result(ctx, inst)
        }
        WasmRepr::Ptr(_) | WasmRepr::Tagged { .. } => {
            // Box the key: tag = (key_hi != -1) ? 1 (string) : 0 (int).
            load_entry_field(ctx, &entry, 16, "key high word (-1 marks an int key)");
            ctx.fb.ins("i64.const -1", "int-key sentinel");
            ctx.fb.ins("i64.ne", "string key? (key_hi != -1)");
            ctx.fb
                .ins("i64.extend_i32_u", "tag = 1 (string) or 0 (int)");
            load_entry_field(ctx, &entry, 8, "key low word (int value or string ptr)");
            load_entry_field(ctx, &entry, 16, "key high word (length, ignored for int)");
            ctx.fb
                .ins("call $__rt_mixed_from_value", "box the hash key into a Mixed cell");
            store_result(ctx, inst)
        }
        other => Err(WasmError::Unsupported(format!("iter key into {:?}", other))),
    }
}
