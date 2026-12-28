//! Purpose:
//! Emits `__rt_resource_type_name`, the single place that maps a native PHP
//! resource payload and subtype to the type name every display site prints.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::strings`.
//! - `crate::codegen::lower_inst::builtins::debug::emit_var_dump_resource` (the
//!   `) of type (` field of `resource(N) of type (T)`).
//! - `crate::codegen::lower_inst::builtins::types::lower_get_resource_type`.
//!
//! Key details:
//! - WHY THIS EXISTS. Both display sites used to bake the name in as a compile-time
//!   literal, so a closed handle kept advertising its original type. Under PHP 8.5.6
//!   `fclose($r); var_dump($r);` prints `resource(5) of type (Unknown)` and
//!   `get_resource_type($r)` answers `"Unknown"` — measured for `fclose`, `pclose`
//!   and `closedir` alike, all three of which collapse to the same name.
//! - THE CLOSED PREDICATE IS THE SIGN BIT, and it is already load-bearing.
//!   `apply_resource_release_sentinel` (`crate::codegen::lower_inst::builtins::io`)
//!   stamps `-id` into the Mixed box's low payload word on close, and
//!   `__rt_resource_id_of` (`crate::codegen_support::runtime::resource_ids`) already
//!   branches on the same bit to recover the id without minting. No real payload can
//!   be negative: descriptors are small positives, `DIR*`/`FILE*`/HashContext handles
//!   are user-space addresses with bit 63 clear, and `EVAL_RESOURCE_PAYLOAD_BASE` is
//!   `1 << 62`.
//! - ALL NAMES ARE PERSISTENT `.data` LITERALS (`_resource_type_stream`,
//!   `_resource_type_stream_filter`, `_resource_type_process`, and `_resource_type_unknown`, defined beside `_resource_id_prefix` in
//!   `crate::codegen_support::runtime::data::fixed`). Nothing is allocated, retained or
//!   freed here, so the `release` the EIR already emits against a `get_resource_type`
//!   result stays the no-op it is today against a `.data` pointer. Returning a
//!   runtime-allocated string instead would turn that release into a double free.
//! - IT IS A LEAF. The body uses payload and subtype tests with no `bl`/`call`, so
//!   `ret` is correct and the AArch64 LR-clobber rule does not apply.
//! - ONE PLACE, NOT TWO. The implicit default stream context has a reserved payload so it
//!   can be distinguished without consulting the mutable resource inventory.
//! - EVAL-OWNED PAYLOADS. An `eval()`-created resource carries magician's
//!   `EVAL_RESOURCE_PAYLOAD_BASE` (`1 << 62`) in its payload word, a bit no host address
//!   can reach, and magician stamps the CREATION KIND into the Mixed subtype: 10 for a
//!   stream context, -1 once the eval side closed it (`stream filter` reuses the global
//!   subtype 9). Bit 62 therefore routes to an eval arm that names subtype 10
//!   `stream-context` and a negative subtype `Unknown`, everything else staying `stream`.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::resource_inventory::DEFAULT_CONTEXT_PAYLOAD;

/// Byte length of the open-resource type name `"stream"`.
const RESOURCE_TYPE_STREAM_LEN: i64 = 6;

/// Byte length of the open stream-filter type name `"stream filter"`.
const RESOURCE_TYPE_STREAM_FILTER_LEN: i64 = 13;

/// Byte length of the closed-resource type name `"Unknown"`.
const RESOURCE_TYPE_UNKNOWN_LEN: i64 = 7;

/// Byte length of the `proc_open()` resource type name `"process"`.
const RESOURCE_TYPE_PROCESS_LEN: i64 = 7;

/// The Mixed high-word kind of a `proc_open()` process resource. It has no scope-exit
/// destructor in `__rt_mixed_free_deep`; the word only selects the `process` type name.
/// It sits past the PostgreSQL legacy subtypes 11..=14, which `__rt_mixed_free_deep` treats
/// as object-backed.
pub const PROCESS_RESOURCE_KIND: u64 = 15;

/// Bit 62 of a resource payload marks a payload owned by `eval()` (magician's
/// `EVAL_RESOURCE_PAYLOAD_BASE = 1 << 62`). Canonical user-space addresses stop well
/// below it on both targets, so no host resource can set it.
pub const EVAL_RESOURCE_PAYLOAD_BIT: u32 = 62;

/// Subtype magician stamps into an `eval()`-created stream context's Mixed cell, so the
/// compiled side can name it `stream-context` instead of falling through to `stream`.
pub const EVAL_STREAM_CONTEXT_SUBTYPE: i64 = 10;

use elephc_builtin_contract::PGSQL_LEGACY_RESOURCE_TYPES;

/// Selects the literal for a pre-8.1 PostgreSQL resource and preserves the normal fallback.
fn emit_pgsql_names(e: &mut Emitter) {
    let arm = e.target.arch == Arch::AArch64;
    let fallback = "__rt_resource_type_name_standard";
    for (code, symbol, _) in PGSQL_LEGACY_RESOURCE_TYPES {
        let target = format!("__rt_name{symbol}");
        e.instruction(&format!("cmp {}, {code}", if arm { "x3" } else { "rcx" })); // compare this resource's subtype
        e.instruction(&format!("{} {target}", if arm { "b.eq" } else { "je" })); // return the matching extension literal
    }
    abi::emit_jump(e, fallback);
    for (_, symbol, text) in PGSQL_LEGACY_RESOURCE_TYPES {
        e.label(&format!("__rt_name{symbol}"));
        let (ptr, len) = abi::string_result_regs(e);
        abi::emit_symbol_address(e, ptr, symbol);
        abi::emit_load_int_immediate(e, len, text.len() as i64);
        e.instruction("ret");                                                   // return the static type name and byte length
    }
    e.label(fallback);
}

/// Resolves a native resource payload to its PHP resource type name.
///
/// # Inputs
/// - `x0` / `rax`: native resource payload, or the `-id` sentinel of a closed handle.
///   Bit 62 set marks an `eval()`-owned payload (`EVAL_RESOURCE_PAYLOAD_BIT`).
/// - `x3` / `rcx`: resource subtype, where 9 identifies a stream filter, 15 a process
///   and 10 an eval-created stream context; a negative subtype on an eval payload means
///   the eval side closed the handle.
///
/// # Outputs
/// - `x1` / `rax`: pointer to the type-name bytes (the target's string-result pointer register)
/// - `x2` / `rdx`: type-name byte length (the target's string-result length register)
///
/// # ABI details
/// - Leaf helper: no nested `bl`/`call`, so it ends with `ret` on both targets.
/// - Clobbers the string-result register pair and the target scratch register.
/// - Reads the subtype input without modifying it.
pub fn emit_resource_type_name(emitter: &mut Emitter, pgsql: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_resource_type_name_x86_64(emitter, pgsql);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: resource_type_name (PHP type label for a resource payload) ---");
    emitter.label_global("__rt_resource_type_name");

    abi::emit_load_int_immediate(emitter, "x9", DEFAULT_CONTEXT_PAYLOAD);
    emitter.instruction("cmp x0, x9");                                          // recognize PHP's implicit default stream context
    emitter.instruction("b.eq __rt_resource_type_name_context");                // the reserved context has its own type label
    emitter.instruction("tbnz x0, #63, __rt_resource_type_name_closed");        // a negative payload is the -id sentinel an explicit close stamped
    emitter.instruction("cmp x3, #9");                                          // stream-filter resources carry subtype 9 in their Mixed cell
    emitter.instruction("b.eq __rt_resource_type_name_filter");                 // preserve PHP's distinct stream filter resource name
    emitter.instruction(&format!("cmp x3, #{PROCESS_RESOURCE_KIND}"));          // proc_open() resources carry the process kind
    emitter.instruction("b.eq __rt_resource_type_name_process");                // report PHP's process resource name
    emitter.instruction(&format!(
        "tbnz x0, #{EVAL_RESOURCE_PAYLOAD_BIT}, __rt_resource_type_name_eval"
    ));                                                                         // an eval-owned payload names itself from the magician subtype
    if pgsql {
        emit_pgsql_names(emitter);
    }
    emitter.label("__rt_resource_type_name_stream");
    abi::emit_symbol_address(emitter, "x1", "_resource_type_stream");
    abi::emit_load_int_immediate(emitter, "x2", RESOURCE_TYPE_STREAM_LEN);       // an open resource reports the type it was created with
    emitter.instruction("ret");                                                 // return the open type name without touching any other register

    emitter.label("__rt_resource_type_name_closed");
    abi::emit_symbol_address(emitter, "x1", "_resource_type_unknown");
    abi::emit_load_int_immediate(emitter, "x2", RESOURCE_TYPE_UNKNOWN_LEN);     // PHP renames every closed resource to Unknown, whatever it was
    emitter.instruction("ret");                                                 // return the closed type name without touching any other register

    emitter.label("__rt_resource_type_name_filter");
    abi::emit_symbol_address(emitter, "x1", "_resource_type_stream_filter");
    abi::emit_load_int_immediate(emitter, "x2", RESOURCE_TYPE_STREAM_FILTER_LEN); // byte length of stream filter
    emitter.instruction("ret");                                                 // return the open stream-filter type name

    emitter.label("__rt_resource_type_name_context");
    abi::emit_symbol_address(emitter, "x1", "_resource_type_stream_context");
    abi::emit_load_int_immediate(emitter, "x2", 14);                           // byte length of stream-context
    emitter.instruction("ret");                                                 // return the implicit context type name

    emitter.label("__rt_resource_type_name_process");
    abi::emit_symbol_address(emitter, "x1", "_resource_type_process");
    abi::emit_load_int_immediate(emitter, "x2", RESOURCE_TYPE_PROCESS_LEN);     // byte length of process
    emitter.instruction("ret");                                                 // return the open process type name

    emitter.label("__rt_resource_type_name_eval");
    emitter.instruction(&format!("cmp x3, #{EVAL_STREAM_CONTEXT_SUBTYPE}"));      // magician stamps an eval stream context with subtype 10
    emitter.instruction("b.eq __rt_resource_type_name_context");                // name it stream-context like the host default context
    emitter.instruction("tbnz x3, #63, __rt_resource_type_name_closed");        // a negative subtype is an eval-side close: report Unknown
    abi::emit_jump(emitter, "__rt_resource_type_name_stream");                  // any other eval payload is a plain stream
}

/// x86_64 counterpart of `emit_resource_type_name`.
///
/// The sign test must run BEFORE the symbol load, because `rax` is both the payload
/// input and the string-result pointer output on this target.
fn emit_resource_type_name_x86_64(emitter: &mut Emitter, pgsql: bool) {
    emitter.blank();
    emitter.comment("--- runtime: resource_type_name (PHP type label for a resource payload) ---");
    emitter.label_global("__rt_resource_type_name");

    abi::emit_load_int_immediate(emitter, "r10", DEFAULT_CONTEXT_PAYLOAD);
    emitter.instruction("cmp rax, r10");                                        // recognize PHP's implicit default stream context
    emitter.instruction("je __rt_resource_type_name_context_x86");              // the reserved context has its own type label
    emitter.instruction("test rax, rax");                                       // inspect the payload sign before rax is reused as the result pointer
    emitter.instruction("js __rt_resource_type_name_closed_x86");               // a negative payload is the -id sentinel an explicit close stamped
    emitter.instruction("cmp rcx, 9");                                          // stream-filter resources carry subtype 9 in their Mixed cell
    emitter.instruction("je __rt_resource_type_name_filter_x86");               // preserve PHP's distinct stream filter resource name
    emitter.instruction(&format!("cmp rcx, {PROCESS_RESOURCE_KIND}"));          // proc_open() resources carry the process kind
    emitter.instruction("je __rt_resource_type_name_process_x86");              // report PHP's process resource name
    emitter.instruction(&format!("bt rax, {EVAL_RESOURCE_PAYLOAD_BIT}"));         // bit 62 marks an eval-owned payload
    emitter.instruction("jc __rt_resource_type_name_eval_x86");                   // an eval-owned payload names itself from the magician subtype
    if pgsql {
        emit_pgsql_names(emitter);
    }
    emitter.label("__rt_resource_type_name_stream_x86");
    abi::emit_symbol_address(emitter, "rax", "_resource_type_stream");
    abi::emit_load_int_immediate(emitter, "rdx", RESOURCE_TYPE_STREAM_LEN);     // an open resource reports the type it was created with
    emitter.instruction("ret");                                                 // return the open type name without touching any other register

    emitter.label("__rt_resource_type_name_closed_x86");
    abi::emit_symbol_address(emitter, "rax", "_resource_type_unknown");
    abi::emit_load_int_immediate(emitter, "rdx", RESOURCE_TYPE_UNKNOWN_LEN);    // PHP renames every closed resource to Unknown, whatever it was
    emitter.instruction("ret");                                                 // return the closed type name without touching any other register

    emitter.label("__rt_resource_type_name_filter_x86");
    abi::emit_symbol_address(emitter, "rax", "_resource_type_stream_filter");
    abi::emit_load_int_immediate(emitter, "rdx", RESOURCE_TYPE_STREAM_FILTER_LEN); // byte length of stream filter
    emitter.instruction("ret");                                                 // return the open stream-filter type name

    emitter.label("__rt_resource_type_name_context_x86");
    abi::emit_symbol_address(emitter, "rax", "_resource_type_stream_context");
    abi::emit_load_int_immediate(emitter, "rdx", 14);                           // byte length of stream-context
    emitter.instruction("ret");                                                 // return the implicit context type name

    emitter.label("__rt_resource_type_name_process_x86");
    abi::emit_symbol_address(emitter, "rax", "_resource_type_process");
    abi::emit_load_int_immediate(emitter, "rdx", RESOURCE_TYPE_PROCESS_LEN);    // byte length of process
    emitter.instruction("ret");                                                 // return the open process type name

    emitter.label("__rt_resource_type_name_eval_x86");
    emitter.instruction(&format!("cmp rcx, {EVAL_STREAM_CONTEXT_SUBTYPE}"));      // magician stamps an eval stream context with subtype 10
    emitter.instruction("je __rt_resource_type_name_context_x86");              // name it stream-context like the host default context
    emitter.instruction("test rcx, rcx");                                        // a negative subtype is an eval-side close
    emitter.instruction("js __rt_resource_type_name_closed_x86");               // report Unknown
    abi::emit_jump(emitter, "__rt_resource_type_name_stream_x86");               // any other eval payload is a plain stream
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// The advertised lengths must equal the literals `data::fixed` defines, or the
    /// display sites would print truncated or over-long names.
    #[test]
    fn the_advertised_lengths_match_the_literal_bytes() {
        assert_eq!(RESOURCE_TYPE_STREAM_LEN as usize, "stream".len());
        assert_eq!(RESOURCE_TYPE_STREAM_FILTER_LEN as usize, "stream filter".len());
        assert_eq!(RESOURCE_TYPE_UNKNOWN_LEN as usize, "Unknown".len());
        assert_eq!(RESOURCE_TYPE_PROCESS_LEN as usize, "process".len());
    }

    /// Every legacy type has a distinct branch and returns the correct literal.
    #[test]
    fn pgsql_names_dispatch_on_their_registered_subtypes() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_resource_type_name(&mut emitter, true);
            let asm = emitter.output();
            for (code, symbol, name) in PGSQL_LEGACY_RESOURCE_TYPES {
                let jump = match target.arch {
                    Arch::AArch64 => format!("    cmp x3, {code}\n    b.eq __rt_name{symbol}\n"),
                    Arch::X86_64 => format!("    cmp rcx, {code}\n    je __rt_name{symbol}\n"),
                };
                assert!(asm.contains(&jump), "missing {name} branch on {target:?}");
                let (_, body) = asm.split_once(&format!("__rt_name{symbol}:\n")).unwrap();
                assert!(body.split_once("    ret\n").unwrap().0.contains(symbol));
            }
        }
    }

    /// Pins the whole AArch64 body as an ordered, exact-line block.
    ///
    /// Full lines, not substrings: `contains("mov x2, #6")` also matches `mov x2, #64`,
    /// so a length or symbol swap would sail through a substring pin.
    #[test]
    fn aarch64_emits_the_full_open_and_closed_arms() {
        let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        emit_resource_type_name(&mut emitter, false);
        let asm = emitter.output();
        let expected = concat!(
            "__rt_resource_type_name:\n",
            "    movz x9, #0xffff\n",
            "    movk x9, #0xffff, lsl #16\n",
            "    movk x9, #0xffff, lsl #32\n",
            "    movk x9, #0x3fff, lsl #48\n",
            "    cmp x0, x9\n",
            "    b.eq __rt_resource_type_name_context\n",
            "    tbnz x0, #63, __rt_resource_type_name_closed\n",
            "    cmp x3, #9\n",
            "    b.eq __rt_resource_type_name_filter\n",
            "    cmp x3, #15\n",
            "    b.eq __rt_resource_type_name_process\n",
            "    tbnz x0, #62, __rt_resource_type_name_eval\n",
            "__rt_resource_type_name_stream:\n",
            "    adrp x1, _resource_type_stream@PAGE\n",
            "    add x1, x1, _resource_type_stream@PAGEOFF\n",
            "    mov x2, #6\n",
            "    ret\n",
            "__rt_resource_type_name_closed:\n",
            "    adrp x1, _resource_type_unknown@PAGE\n",
            "    add x1, x1, _resource_type_unknown@PAGEOFF\n",
            "    mov x2, #7\n",
            "    ret\n",
            "__rt_resource_type_name_filter:\n",
            "    adrp x1, _resource_type_stream_filter@PAGE\n",
            "    add x1, x1, _resource_type_stream_filter@PAGEOFF\n",
            "    mov x2, #13\n",
            "    ret\n",
            "__rt_resource_type_name_context:\n",
            "    adrp x1, _resource_type_stream_context@PAGE\n",
            "    add x1, x1, _resource_type_stream_context@PAGEOFF\n",
            "    mov x2, #14\n",
            "    ret\n",
            "__rt_resource_type_name_process:\n",
            "    adrp x1, _resource_type_process@PAGE\n",
            "    add x1, x1, _resource_type_process@PAGEOFF\n",
            "    mov x2, #7\n",
            "    ret\n",
            "__rt_resource_type_name_eval:\n",
            "    cmp x3, #10\n",
            "    b.eq __rt_resource_type_name_context\n",
            "    tbnz x3, #63, __rt_resource_type_name_closed\n",
            "    b __rt_resource_type_name_stream\n",
        );
        assert!(asm.contains(expected), "expected resource labels missing:\n{asm}");
    }

    /// Pins the whole x86_64 body as an ordered, exact-line block, so the two targets
    /// cannot drift the way an aarch64-only pin has let them drift before.
    #[test]
    fn x86_64_emits_the_full_open_and_closed_arms() {
        let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        emit_resource_type_name(&mut emitter, false);
        let asm = emitter.output();
        let expected = concat!(
            "__rt_resource_type_name:\n",
            "    mov r10, 4611686018427387903\n",
            "    cmp rax, r10\n",
            "    je __rt_resource_type_name_context_x86\n",
            "    test rax, rax\n",
            "    js __rt_resource_type_name_closed_x86\n",
            "    cmp rcx, 9\n",
            "    je __rt_resource_type_name_filter_x86\n",
            "    cmp rcx, 15\n",
            "    je __rt_resource_type_name_process_x86\n",
            "    bt rax, 62\n",
            "    jc __rt_resource_type_name_eval_x86\n",
            "__rt_resource_type_name_stream_x86:\n",
            "    lea rax, [rip + _resource_type_stream]\n",
            "    mov rdx, 6\n",
            "    ret\n",
            "__rt_resource_type_name_closed_x86:\n",
            "    lea rax, [rip + _resource_type_unknown]\n",
            "    mov rdx, 7\n",
            "    ret\n",
            "__rt_resource_type_name_filter_x86:\n",
            "    lea rax, [rip + _resource_type_stream_filter]\n",
            "    mov rdx, 13\n",
            "    ret\n",
            "__rt_resource_type_name_context_x86:\n",
            "    lea rax, [rip + _resource_type_stream_context]\n",
            "    mov rdx, 14\n",
            "    ret\n",
            "__rt_resource_type_name_process_x86:\n",
            "    lea rax, [rip + _resource_type_process]\n",
            "    mov rdx, 7\n",
            "    ret\n",
            "__rt_resource_type_name_eval_x86:\n",
            "    cmp rcx, 10\n",
            "    je __rt_resource_type_name_context_x86\n",
            "    test rcx, rcx\n",
            "    js __rt_resource_type_name_closed_x86\n",
            "    jmp __rt_resource_type_name_stream_x86\n",
        );
        assert!(asm.contains(expected), "expected resource labels missing:\n{asm}");
    }

    /// Each named arm must reference its own literal without leaking another type name.
    #[test]
    fn each_arm_references_only_its_type_literal_on_either_target() {
        for (target, closed_label, filter_label) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "__rt_resource_type_name_closed:\n",
                "__rt_resource_type_name_filter:\n",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "__rt_resource_type_name_closed_x86:\n",
                "__rt_resource_type_name_filter_x86:\n",
            ),
        ] {
            let mut emitter = Emitter::new(target);
            emit_resource_type_name(&mut emitter, false);
            let asm = emitter.output();
            let (open_arm, closed_and_context) = asm
                .split_once(closed_label)
                .unwrap_or_else(|| panic!("missing closed arm for {target:?}:\n{asm}"));
            let (closed_arm, filter_and_context) = closed_and_context
                .split_once(filter_label)
                .unwrap_or_else(|| panic!("missing filter arm for {target:?}:\n{asm}"));
            let context_label = match target.arch {
                Arch::AArch64 => "__rt_resource_type_name_context:\n",
                Arch::X86_64 => "__rt_resource_type_name_context_x86:\n",
            };
            let (filter_arm, context_arm) = filter_and_context
                .split_once(context_label)
                .unwrap_or_else(|| panic!("missing context arm for {target:?}:\n{asm}"));
            assert!(
                !open_arm.contains("_resource_type_unknown"),
                "the open arm must not name the closed literal ({target:?}):\n{open_arm}"
            );
            assert!(
                open_arm.contains("_resource_type_stream"),
                "the open arm must name the open literal ({target:?}):\n{open_arm}"
            );
            assert!(
                !closed_arm.contains("_resource_type_stream"),
                "the closed arm must not name the open literal ({target:?}):\n{closed_arm}"
            );
            assert!(
                closed_arm.contains("_resource_type_unknown"),
                "the closed arm must name the closed literal ({target:?}):\n{closed_arm}"
            );
            assert!(
                filter_arm.contains("_resource_type_stream_filter"),
                "the filter arm must name the stream-filter literal ({target:?}):\n{filter_arm}"
            );
            assert!(
                !filter_arm.contains("_resource_type_unknown"),
                "the filter arm must not name the closed literal ({target:?}):\n{filter_arm}"
            );
            assert!(
                context_arm.contains("_resource_type_stream_context"),
                "the context arm must name the context literal ({target:?}):\n{context_arm}"
            );
        }
    }

    /// The helper must stay a leaf on AArch64: a body containing `bl` would have to end
    /// `b __rt_next` instead of `ret`, and both call sites invoke it mid-render with a
    /// live `x30`.
    #[test]
    fn aarch64_stays_a_leaf_helper() {
        let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        emit_resource_type_name(&mut emitter, false);
        let asm = emitter.output();
        assert!(!asm.contains("    bl "), "must contain no nested call:\n{asm}");
        assert!(asm.contains("    ret\n"), "must return with ret:\n{asm}");
    }

    /// An eval-owned payload (bit 62 set) must dispatch on the magician-stamped subtype:
    /// 10 names `stream-context`, a negative subtype names `Unknown`, anything else stays
    /// `stream`. Without this arm, `eval("return stream_context_create();")` would report
    /// `stream` where host PHP reports `stream-context`.
    #[test]
    fn eval_owned_payloads_dispatch_on_the_magician_subtype_on_either_target() {
        for (target, gate, eval_label, expected_arm) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "    tbnz x0, #62, __rt_resource_type_name_eval\n",
                "__rt_resource_type_name_eval:\n",
                concat!(
                    "    cmp x3, #10\n",
                    "    b.eq __rt_resource_type_name_context\n",
                    "    tbnz x3, #63, __rt_resource_type_name_closed\n",
                    "    b __rt_resource_type_name_stream\n",
                ),
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "    bt rax, 62\n    jc __rt_resource_type_name_eval_x86\n",
                "__rt_resource_type_name_eval_x86:\n",
                concat!(
                    "    cmp rcx, 10\n",
                    "    je __rt_resource_type_name_context_x86\n",
                    "    test rcx, rcx\n",
                    "    js __rt_resource_type_name_closed_x86\n",
                    "    jmp __rt_resource_type_name_stream_x86\n",
                ),
            ),
        ] {
            let mut emitter = Emitter::new(target);
            emit_resource_type_name(&mut emitter, false);
            let asm = emitter.output();
            assert!(asm.contains(gate), "missing eval bit-62 gate ({target:?}):\n{asm}");
            let (_, eval_arm) = asm
                .split_once(eval_label)
                .unwrap_or_else(|| panic!("missing eval arm ({target:?}):\n{asm}"));
            assert!(
                eval_arm.contains(expected_arm),
                "eval arm must name context/Unknown/stream from the subtype ({target:?}):\n{eval_arm}"
            );
        }
    }

    /// The helper must never consult the resource-id registry: reading `_resource_id_next`
    /// here would mint an id for a handle that is merely being displayed and shift the id
    /// the next `fopen()` is owed.
    #[test]
    fn the_helper_never_touches_the_resource_id_registry_on_either_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_resource_type_name(&mut emitter, false);
            let asm = emitter.output();
            assert!(
                !asm.contains("_resource_id_next")
                    && !asm.contains("_resource_id_keys")
                    && !asm.contains("_resource_id_vals"),
                "the type-name helper must not reach the id registry ({target:?}):\n{asm}"
            );
        }
    }
}
