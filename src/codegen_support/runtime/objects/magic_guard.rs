//! Purpose:
//! Emits the recursion guards of `__get`, `__isset` and `__unset`: PHP does not call one of them
//! again for the object and the name it is already running for.
//!
//! Called from:
//! - Property accesses that fall back to a magic method, before and after the call.
//! - `__rt_throw_current`, which drops the guards of the frames an exception leaves.
//! - The release of a fiber, which drops those of the frames that die with it.
//!
//! Key details:
//! - A guard is a node of `_magic_guard_head`, newest first: next, receiver, name, kind, the stack
//!   address it was set at and the fiber whose stack that is. Retired nodes are kept for reuse.
//! - Guards belong to the object, not to the stack: every fiber sees all of them, as in PHP.
//! - A short name is copied into the node, because the caller's may sit in a shared buffer.
//! - `__set` keeps its own chain (`super::magic_set_guard`).

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// The guarded magic methods, by the number a node records.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MagicGuardKind {
    Get = 0,
    Isset = 1,
    Unset = 2,
}

/// The register `__rt_magic_guard_enter` answers in: one when the method may be called, else zero.
///
/// x9 is no choice on AArch64, because the frame epilogue uses it.
pub(crate) fn magic_guard_answer_reg(arch: Arch) -> &'static str {
    match arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    }
}

/// Offsets inside a guard node.
const NEXT: usize = 0;
const RECEIVER: usize = 8;
const NAME: usize = 16;
const LENGTH: usize = 24;
const KIND: usize = 32;
const STACK: usize = 40;
const FIBER: usize = 48;
const COPY: usize = 56;
/// Longest name a node copies.
const COPY_LIMIT: usize = 104;
/// Size of a node.
const NODE: usize = COPY + COPY_LIMIT;

/// Emits the guard helpers for the active target.
pub(crate) fn emit_magic_guard(emitter: &mut Emitter) {
    emit_find(emitter);
    emit_enter(emitter);
    emit_leave(emitter);
    emit_drop(emitter);
    emit_undefined(emitter);
    if emitter.lazy_objects {
        emit_active(emitter);
    }
}

/// Emits `__rt_magic_guard_find(receiver, name, length, kind)`.
///
/// Answers the matching node or zero in x9 / r10 and preserves every argument register.
fn emit_find(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: magic_guard_find ---");
    emitter.label_global("__rt_magic_guard_find");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_magic_guard_head");
            emitter.instruction("ldr x9, [x9]");                                // start with the newest guard
            emitter.label("__rt_magic_guard_find_scan");
            emitter.instruction("cbz x9, __rt_magic_guard_find_done");          // no guard matches
            emitter.instruction(&format!("ldr x10, [x9, #{RECEIVER}]"));        // the object this guard was set on
            emitter.instruction("cmp x10, x0");                                 // is it the same object?
            emitter.instruction("b.ne __rt_magic_guard_find_next");             // no: try an older guard
            emitter.instruction(&format!("ldr x10, [x9, #{KIND}]"));            // the magic method it guards
            emitter.instruction("cmp x10, x3");                                 // is it the same method?
            emitter.instruction("b.ne __rt_magic_guard_find_next");             // no: try an older guard
            emitter.instruction(&format!("ldr x10, [x9, #{LENGTH}]"));          // the length of its name
            emitter.instruction("cmp x10, x2");                                 // can the names be equal?
            emitter.instruction("b.ne __rt_magic_guard_find_next");             // no: try an older guard
            emitter.instruction(&format!("ldr x10, [x9, #{NAME}]"));            // the bytes of its name
            emitter.instruction("mov x11, #0");                                 // compare from the first byte
            emitter.label("__rt_magic_guard_find_bytes");
            emitter.instruction("cmp x11, x2");                                 // were all bytes equal?
            emitter.instruction("b.eq __rt_magic_guard_find_done");             // this is the guard
            emitter.instruction("ldrb w12, [x10, x11]");                        // a byte of the guarded name
            emitter.instruction("ldrb w13, [x1, x11]");                         // the same byte of the requested one
            emitter.instruction("cmp w12, w13");                                // do they differ?
            emitter.instruction("b.ne __rt_magic_guard_find_next");             // yes: try an older guard
            emitter.instruction("add x11, x11, #1");                            // go to the next byte
            emitter.instruction("b __rt_magic_guard_find_bytes");               // compare it
            emitter.label("__rt_magic_guard_find_next");
            emitter.instruction(&format!("ldr x9, [x9, #{NEXT}]"));             // the guard set before this one
            emitter.instruction("b __rt_magic_guard_find_scan");                // look at it
            emitter.label("__rt_magic_guard_find_done");
        }
        Arch::X86_64 => {
            emitter.instruction("push r8");                                     // free a register for name bytes
            abi::emit_symbol_address(emitter, "r10", "_magic_guard_head");
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // start with the newest guard
            emitter.label("__rt_magic_guard_find_scan");
            emitter.instruction("test r10, r10");                               // is there a guard left?
            emitter.instruction("jz __rt_magic_guard_find_done");               // no guard matches
            emitter.instruction(&format!("cmp QWORD PTR [r10 + {RECEIVER}], rdi")); // was it set on the same object?
            emitter.instruction("jne __rt_magic_guard_find_next");              // no: try an older guard
            emitter.instruction(&format!("cmp QWORD PTR [r10 + {KIND}], rcx")); // does it guard the same method?
            emitter.instruction("jne __rt_magic_guard_find_next");              // no: try an older guard
            emitter.instruction(&format!("cmp QWORD PTR [r10 + {LENGTH}], rdx")); // can the names be equal?
            emitter.instruction("jne __rt_magic_guard_find_next");              // no: try an older guard
            emitter.instruction(&format!("mov r11, QWORD PTR [r10 + {NAME}]")); // the bytes of its name
            emitter.instruction("xor eax, eax");                                // compare from the first byte
            emitter.label("__rt_magic_guard_find_bytes");
            emitter.instruction("cmp rax, rdx");                                // were all bytes equal?
            emitter.instruction("je __rt_magic_guard_find_done");               // this is the guard
            emitter.instruction("mov r8b, BYTE PTR [r11 + rax]");               // a byte of the guarded name
            emitter.instruction("cmp r8b, BYTE PTR [rsi + rax]");               // does the requested one differ?
            emitter.instruction("jne __rt_magic_guard_find_next");              // yes: try an older guard
            emitter.instruction("inc rax");                                     // go to the next byte
            emitter.instruction("jmp __rt_magic_guard_find_bytes");             // compare it
            emitter.label("__rt_magic_guard_find_next");
            emitter.instruction(&format!("mov r10, QWORD PTR [r10 + {NEXT}]")); // the guard set before this one
            emitter.instruction("jmp __rt_magic_guard_find_scan");              // look at it
            emitter.label("__rt_magic_guard_find_done");
            emitter.instruction("pop r8");                                      // restore the borrowed register
        }
    }
    abi::emit_return(emitter);
}

/// Emits `__rt_magic_guard_enter(receiver, name, length, kind)`.
///
/// Answers in x10 / r10 whether the caller may call the magic method, whose guard is then set.
/// Every argument register survives. In a program with lazy objects, the object an initialized
/// proxy forwards a guarded access to counts as guarded for that one access.
fn emit_enter(emitter: &mut Emitter) {
    let target = emitter.target;
    let arguments: Vec<&'static str> = (0..4).map(|index| abi::int_arg_reg_name(target, index)).collect();
    let arm = target.arch == Arch::AArch64;
    let (node, scratch) = if arm { ("x9", "x10") } else { ("r10", "r11") };
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.comment("--- runtime: magic_guard_enter ---");
    emitter.label_global("__rt_magic_guard_enter");
    abi::emit_frame_prologue(emitter, 64);
    for (index, argument) in arguments.iter().enumerate() {
        abi::store_at_offset(emitter, argument, 8 + index * 8);
    }
    if emitter.lazy_objects {
        abi::emit_symbol_address(emitter, scratch, "_magic_guard_forwarded");
        abi::emit_load_from_address(emitter, node, scratch, 0);
        abi::emit_store_zero_to_address(emitter, scratch, 0);
        if arm {
            emitter.instruction("cmp x9, x0");                                  // did a guarded access on the proxy lead here?
            emitter.instruction("b.eq __rt_magic_guard_enter_guarded");         // then its instance is guarded as well
        } else {
            emitter.instruction("cmp r10, rdi");                                // did a guarded access on the proxy lead here?
            emitter.instruction("je __rt_magic_guard_enter_guarded");           // then its instance is guarded as well
        }
    }
    abi::emit_call_label(emitter, "__rt_magic_guard_find");
    if arm {
        emitter.instruction("cbnz x9, __rt_magic_guard_enter_guarded");         // the method already runs for this name
    } else {
        emitter.instruction("test r10, r10");                                   // does the method already run for this name?
        emitter.instruction("jnz __rt_magic_guard_enter_guarded");              // then it is not called again
    }
    abi::emit_symbol_address(emitter, scratch, "_magic_guard_free");
    abi::emit_load_from_address(emitter, result, scratch, 0);
    abi::emit_branch_if_zero_wide(emitter, result, "__rt_magic_guard_enter_allocate");
    abi::emit_load_from_address(emitter, node, result, NEXT);
    abi::emit_store_to_address(emitter, node, scratch, 0);
    abi::emit_jump(emitter, "__rt_magic_guard_enter_fill");
    emitter.label("__rt_magic_guard_enter_allocate");
    abi::emit_load_int_immediate(emitter, arguments[0], NODE as i64);
    if !arm {
        emitter.instruction("and rsp, -16");                                    // align the C call whatever the caller's depth is
    }
    emitter.bl_c("malloc");
    if !arm {
        emitter.instruction("lea rsp, [rbp - 48]");                             // return to this frame's own stack
    }
    emitter.label("__rt_magic_guard_enter_fill");
    abi::emit_reg_move(emitter, node, result);
    for (index, field) in [RECEIVER, NAME, LENGTH, KIND].into_iter().enumerate() {
        abi::load_at_offset(emitter, arguments[index], 8 + index * 8);
        abi::emit_store_to_address(emitter, arguments[index], node, field);
    }
    abi::emit_store_to_address(emitter, abi::frame_pointer_reg(emitter), node, STACK);
    abi::emit_symbol_address(emitter, scratch, "_fiber_current");
    abi::emit_load_from_address(emitter, scratch, scratch, 0);
    abi::emit_store_to_address(emitter, scratch, node, FIBER);
    abi::emit_symbol_address(emitter, scratch, "_magic_guard_head");
    abi::emit_load_from_address(emitter, result, scratch, 0);
    abi::emit_store_to_address(emitter, result, node, NEXT);
    abi::emit_store_to_address(emitter, node, scratch, 0);

    // -- keep a copy of a short name --
    if arm {
        emitter.instruction(&format!("cmp x2, #{COPY_LIMIT}"));                 // does the name fit in the node?
        emitter.instruction("b.hi __rt_magic_guard_enter_entered");             // no: use the caller's bytes
        emitter.instruction(&format!("add x10, x9, #{COPY}"));                  // where the copy starts
        emitter.instruction(&format!("str x10, [x9, #{NAME}]"));                // the node names its own bytes
        emitter.instruction("mov x11, #0");                                     // copy from the first byte
        emitter.label("__rt_magic_guard_enter_copy");
        emitter.instruction("cmp x11, x2");                                     // is the copy complete?
        emitter.instruction("b.eq __rt_magic_guard_enter_entered");             // yes: the guard is set
        emitter.instruction("ldrb w12, [x1, x11]");                             // read a byte of the name
        emitter.instruction("strb w12, [x10, x11]");                            // keep it
        emitter.instruction("add x11, x11, #1");                                // go to the next byte
        emitter.instruction("b __rt_magic_guard_enter_copy");                   // copy it
        emitter.label("__rt_magic_guard_enter_guarded");
        emitter.instruction("mov x10, #0");                                     // the caller must use the property itself
        emitter.instruction("b __rt_magic_guard_enter_done");                   // leave without a new guard
        emitter.label("__rt_magic_guard_enter_entered");
        emitter.instruction("mov x10, #1");                                     // the caller may call the method
        emitter.label("__rt_magic_guard_enter_done");
        for (index, argument) in arguments.iter().enumerate() {
            abi::load_at_offset(emitter, argument, 8 + index * 8);
        }
    } else {
        emitter.instruction(&format!("cmp rdx, {COPY_LIMIT}"));                 // does the name fit in the node?
        emitter.instruction("ja __rt_magic_guard_enter_entered");               // no: use the caller's bytes
        emitter.instruction(&format!("lea r11, [r10 + {COPY}]"));               // where the copy starts
        emitter.instruction(&format!("mov QWORD PTR [r10 + {NAME}], r11"));     // the node names its own bytes
        emitter.instruction("xor eax, eax");                                    // copy from the first byte
        emitter.label("__rt_magic_guard_enter_copy");
        emitter.instruction("cmp rax, rdx");                                    // is the copy complete?
        emitter.instruction("je __rt_magic_guard_enter_entered");               // yes: the guard is set
        emitter.instruction("mov cl, BYTE PTR [rsi + rax]");                    // read a byte of the name
        emitter.instruction("mov BYTE PTR [r11 + rax], cl");                    // keep it
        emitter.instruction("inc rax");                                         // go to the next byte
        emitter.instruction("jmp __rt_magic_guard_enter_copy");                 // copy it
        emitter.label("__rt_magic_guard_enter_guarded");
        emitter.instruction("xor r10d, r10d");                                  // the caller must use the property itself
        emitter.instruction("jmp __rt_magic_guard_enter_done");                 // leave without a new guard
        emitter.label("__rt_magic_guard_enter_entered");
        emitter.instruction("mov r10d, 1");                                     // the caller may call the method
        emitter.label("__rt_magic_guard_enter_done");
        for (index, argument) in arguments.iter().enumerate() {
            abi::load_at_offset(emitter, argument, 8 + index * 8);
        }
    }
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// Emits `__rt_magic_guard_leave()`: retires the newest guard of the running fiber.
///
/// Every register that can hold the result of the call it follows survives.
fn emit_leave(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: magic_guard_leave ---");
    emitter.label_global("__rt_magic_guard_leave");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x11", "_fiber_current");
            emitter.instruction("ldr x11, [x11]");                              // the running fiber, zero outside any
            abi::emit_symbol_address(emitter, "x9", "_magic_guard_head");
            emitter.label("__rt_magic_guard_leave_scan");
            emitter.instruction("ldr x10, [x9]");                               // the node behind this link
            emitter.instruction("cbz x10, __rt_magic_guard_leave_done");        // nothing to retire
            emitter.instruction(&format!("ldr x12, [x10, #{FIBER}]"));          // the fiber it was set in
            emitter.instruction("cmp x12, x11");                                // is it the running one?
            emitter.instruction("b.eq __rt_magic_guard_leave_found");           // yes: retire it
            emitter.instruction("mov x9, x10");                                 // a node starts with its own link
            emitter.instruction("b __rt_magic_guard_leave_scan");               // look at the older one
            emitter.label("__rt_magic_guard_leave_found");
            emitter.instruction("ldr x12, [x10]");                              // the guard set before it
            emitter.instruction("str x12, [x9]");                               // take it out of the chain
            abi::emit_symbol_address(emitter, "x9", "_magic_guard_free");
            emitter.instruction("ldr x12, [x9]");                               // the nodes that wait for reuse
            emitter.instruction("str x12, [x10]");                              // put it in front of them
            emitter.instruction("str x10, [x9]");                               // it is the first to be used again
            emitter.label("__rt_magic_guard_leave_done");
        }
        Arch::X86_64 => {
            emitter.instruction("push r8");                                     // keep the caller's value
            emitter.instruction("push r9");                                     // keep the caller's value
            emitter.instruction("push r11");                                    // keep the ownership marker of the result
            abi::emit_symbol_address(emitter, "r8", "_fiber_current");
            emitter.instruction("mov r8, QWORD PTR [r8]");                      // the running fiber, zero outside any
            abi::emit_symbol_address(emitter, "r10", "_magic_guard_head");
            emitter.label("__rt_magic_guard_leave_scan");
            emitter.instruction("mov r11, QWORD PTR [r10]");                    // the node behind this link
            emitter.instruction("test r11, r11");                               // is there one?
            emitter.instruction("jz __rt_magic_guard_leave_done");              // nothing to retire
            emitter.instruction(&format!("cmp QWORD PTR [r11 + {FIBER}], r8")); // was it set in the running fiber?
            emitter.instruction("je __rt_magic_guard_leave_found");             // yes: retire it
            emitter.instruction("mov r10, r11");                                // a node starts with its own link
            emitter.instruction("jmp __rt_magic_guard_leave_scan");             // look at the older one
            emitter.label("__rt_magic_guard_leave_found");
            emitter.instruction("mov r9, QWORD PTR [r11]");                     // the guard set before it
            emitter.instruction("mov QWORD PTR [r10], r9");                     // take it out of the chain
            abi::emit_symbol_address(emitter, "r10", "_magic_guard_free");
            emitter.instruction("mov r9, QWORD PTR [r10]");                     // the nodes that wait for reuse
            emitter.instruction("mov QWORD PTR [r11], r9");                     // put it in front of them
            emitter.instruction("mov QWORD PTR [r10], r11");                    // it is the first to be used again
            emitter.label("__rt_magic_guard_leave_done");
            emitter.instruction("pop r11");                                     // restore the ownership marker
            emitter.instruction("pop r9");                                      // restore the caller's value
            emitter.instruction("pop r8");                                      // restore the caller's value
        }
    }
    abi::emit_return(emitter);
}

/// Emits `__rt_magic_guard_drop(low, high)`: retires the guards set by frames between two stack
/// addresses, which are gone. Every argument register survives.
fn emit_drop(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: magic_guard_drop ---");
    emitter.label_global("__rt_magic_guard_drop");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_magic_guard_head");
            abi::emit_symbol_address(emitter, "x13", "_magic_guard_free");
            emitter.label("__rt_magic_guard_drop_scan");
            emitter.instruction("ldr x10, [x9]");                               // the node behind this link
            emitter.instruction("cbz x10, __rt_magic_guard_drop_done");         // all guards were looked at
            emitter.instruction(&format!("ldr x12, [x10, #{STACK}]"));          // the stack address it was set at
            emitter.instruction("cmp x12, x0");                                 // is it below the range?
            emitter.instruction("b.lo __rt_magic_guard_drop_keep");             // yes: keep it
            emitter.instruction("cmp x12, x1");                                 // is it above the range?
            emitter.instruction("b.hs __rt_magic_guard_drop_keep");             // yes: keep it
            emitter.instruction("ldr x12, [x10]");                              // the guard set before it
            emitter.instruction("str x12, [x9]");                               // take it out of the chain
            emitter.instruction("ldr x12, [x13]");                              // the nodes that wait for reuse
            emitter.instruction("str x12, [x10]");                              // put it in front of them
            emitter.instruction("str x10, [x13]");                              // it is the first to be used again
            emitter.instruction("b __rt_magic_guard_drop_scan");                // the link now names the older one
            emitter.label("__rt_magic_guard_drop_keep");
            emitter.instruction("mov x9, x10");                                 // a node starts with its own link
            emitter.instruction("b __rt_magic_guard_drop_scan");                // look at the older one
            emitter.label("__rt_magic_guard_drop_done");
        }
        Arch::X86_64 => {
            emitter.instruction("push r8");                                     // free a register for the list of free nodes
            abi::emit_symbol_address(emitter, "r10", "_magic_guard_head");
            abi::emit_symbol_address(emitter, "r8", "_magic_guard_free");
            emitter.label("__rt_magic_guard_drop_scan");
            emitter.instruction("mov r11, QWORD PTR [r10]");                    // the node behind this link
            emitter.instruction("test r11, r11");                               // is there one?
            emitter.instruction("jz __rt_magic_guard_drop_done");               // all guards were looked at
            emitter.instruction(&format!("cmp QWORD PTR [r11 + {STACK}], rdi")); // was it set below the range?
            emitter.instruction("jb __rt_magic_guard_drop_keep");               // yes: keep it
            emitter.instruction(&format!("cmp QWORD PTR [r11 + {STACK}], rsi")); // was it set above the range?
            emitter.instruction("jae __rt_magic_guard_drop_keep");              // yes: keep it
            emitter.instruction("mov rax, QWORD PTR [r11]");                    // the guard set before it
            emitter.instruction("mov QWORD PTR [r10], rax");                    // take it out of the chain
            emitter.instruction("mov rax, QWORD PTR [r8]");                     // the nodes that wait for reuse
            emitter.instruction("mov QWORD PTR [r11], rax");                    // put it in front of them
            emitter.instruction("mov QWORD PTR [r8], r11");                     // it is the first to be used again
            emitter.instruction("jmp __rt_magic_guard_drop_scan");              // the link now names the older one
            emitter.label("__rt_magic_guard_drop_keep");
            emitter.instruction("mov r10, r11");                                // a node starts with its own link
            emitter.instruction("jmp __rt_magic_guard_drop_scan");              // look at the older one
            emitter.label("__rt_magic_guard_drop_done");
            emitter.instruction("pop r8");                                      // restore the borrowed register
        }
    }
    abi::emit_return(emitter);
}

/// Emits `__rt_magic_guard_active(receiver, name, length, kind)`, which answers whether the method
/// runs for both. `__set`, number 3, is looked up by asking its own chain for a guard.
fn emit_active(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    emitter.blank();
    emitter.comment("--- runtime: magic_guard_active ---");
    emitter.label_global("__rt_magic_guard_active");
    abi::emit_frame_prologue(emitter, 16);
    if arm {
        emitter.instruction("cmp x3, #3");                                      // is `__set` asked about?
        emitter.instruction("b.eq __rt_magic_guard_active_set");                // its guards are kept elsewhere
    } else {
        emitter.instruction("cmp rcx, 3");                                      // is `__set` asked about?
        emitter.instruction("je __rt_magic_guard_active_set");                  // its guards are kept elsewhere
    }
    abi::emit_call_label(emitter, "__rt_magic_guard_find");
    if arm {
        emitter.instruction("cmp x9, #0");                                      // was a guard found?
        emitter.instruction("cset x0, ne");                                     // answer one or zero
    } else {
        emitter.instruction("xor eax, eax");                                    // prepare the answer
        emitter.instruction("test r10, r10");                                   // was a guard found?
        emitter.instruction("setne al");                                        // answer one or zero
    }
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
    emitter.label("__rt_magic_guard_active_set");
    if arm {
        emitter.instruction("sub sp, sp, #32");                                 // room for a guard node
        emitter.instruction("mov x3, sp");                                      // pass its address
    } else {
        emitter.instruction("sub rsp, 32");                                     // room for a guard node
        emitter.instruction("mov rcx, rsp");                                    // pass its address
    }
    abi::emit_call_label(emitter, "__rt_magic_set_guard_push");
    if arm {
        emitter.instruction("cbz x0, __rt_magic_guard_active_found");           // a refused guard means the method runs
        emitter.instruction("mov x0, sp");                                      // it was free: take the new guard out again
    } else {
        emitter.instruction("test eax, eax");                                   // was the guard refused?
        emitter.instruction("jz __rt_magic_guard_active_found");                // then the method runs
        emitter.instruction("mov rdi, rsp");                                    // it was free: take the new guard out again
    }
    abi::emit_call_label(emitter, "__rt_magic_set_guard_pop");
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
    abi::emit_jump(emitter, "__rt_magic_guard_active_done");
    emitter.label("__rt_magic_guard_active_found");
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 1);
    emitter.label("__rt_magic_guard_active_done");
    if arm {
        emitter.instruction("add sp, sp, #32");                                 // give the node's space back
    } else {
        emitter.instruction("add rsp, 32");                                     // give the node's space back
    }
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// The two constant parts of the warning `__rt_magic_guard_undefined` raises.
const UNDEFINED_PREFIX: &str = "Warning: Undefined property: ";

/// Emits `__rt_magic_guard_undefined(receiver, name, length)`: the warning of a guarded `__get`.
fn emit_undefined(emitter: &mut Emitter) {
    let target = emitter.target;
    let arm = target.arch == Arch::AArch64;
    let (text, length) = if arm { ("x1", "x2") } else { ("rdi", "rsi") };
    let (class, table) = if arm { ("x9", "x10") } else { ("r10", "r11") };
    emitter.blank();
    emitter.comment("--- runtime: magic_guard_undefined ---");
    emitter.label_global("__rt_magic_guard_undefined");
    abi::emit_frame_prologue(emitter, 48);
    for index in 0..3 {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(target, index), 8 + index * 8);
    }
    abi::emit_symbol_address(emitter, text, "_magic_guard_undefined_prefix");
    abi::emit_load_int_immediate(emitter, length, UNDEFINED_PREFIX.len() as i64);
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::load_at_offset(emitter, class, 8);
    abi::emit_load_from_address(emitter, class, class, 0);
    abi::emit_symbol_address(emitter, table, "_class_name_entries");
    if arm {
        emitter.instruction("add x10, x10, x9, lsl #4");                        // the row of the object's class
    } else {
        emitter.instruction("shl r10, 4");                                      // a row holds a pointer and a length
        emitter.instruction("add r11, r10");                                    // the row of the object's class
    }
    abi::emit_load_from_address(emitter, text, table, 0);
    abi::emit_load_from_address(emitter, length, table, 8);
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::emit_symbol_address(emitter, text, "_magic_guard_undefined_member");
    abi::emit_load_int_immediate(emitter, length, 3);
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::load_at_offset(emitter, text, 16);
    abi::load_at_offset(emitter, length, 24);
    abi::emit_call_label(emitter, "__rt_diag_warning_fragment");
    abi::emit_symbol_address(emitter, text, "_magic_guard_undefined_end");
    abi::emit_load_int_immediate(emitter, length, 1);
    abi::emit_call_label(emitter, "__rt_diag_warning");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// The text of that warning.
pub(crate) fn magic_guard_text() -> String {
    [("prefix", UNDEFINED_PREFIX), ("member", "::$"), ("end", "\\n")]
        .iter()
        .map(|(part, text)| {
            format!(".globl _magic_guard_undefined_{part}\n_magic_guard_undefined_{part}:\n    .ascii \"{text}\"\n")
        })
        .collect()
}

/// The guard chain, its free nodes and the one-access mark of a forwarding proxy.
pub(crate) fn magic_guard_data(target: crate::codegen_support::platform::Target) -> String {
    ["_magic_guard_head", "_magic_guard_free", "_magic_guard_forwarded"]
        .iter()
        .map(|symbol| crate::codegen_support::data_section::comm_directive(symbol, 8, target))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target gets every helper, and only a lazy program reads the forwarding mark.
    #[test]
    fn emits_guards_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for lazy in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emitter.lazy_objects = lazy;
                emit_magic_guard(&mut emitter);
                let asm = emitter.output();
                for helper in ["find", "enter", "leave", "drop", "undefined"] {
                    assert!(asm.contains(&format!("__rt_magic_guard_{helper}:")), "{name} {helper}");
                }
                assert_eq!(asm.contains("_magic_guard_forwarded"), lazy, "{name}");
            }
        }
    }
}
