//! Purpose:
//! Emits the `__rt_closure_part` runtime helper, which reads one fact of a callable descriptor
//! for the reflection prelude: what it calls, and what it captured.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`, for the
//!   `CoreBuiltinOp::ClosurePart` lowering.
//!
//! Key details:
//! - Negative selectors read the header: -1 kind, -2 name, -3 receiver, -4 method, -5 auxiliary
//!   name (a closure's compiled function name), -6 capture count.
//! - Selector `2 * i` reads the name of capture `i` and `2 * i + 1` its current value, through
//!   the reference cell when it was captured by reference.
//! - The result is always an owned Mixed cell; an absent name or an unbound receiver is null. A
//!   closure created outside an object holds the null sentinel as its receiver.

use crate::codegen_support::callable_descriptor::{
    CALLABLE_DESC_ENVIRONMENT_OFFSET, CALLABLE_DESC_INVOCATION_OFFSET, CALLABLE_DESC_KIND_MASK,
    CALLABLE_DESC_NAME_OFFSET, CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET,
};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::NULL_SENTINEL;
use crate::codegen_support::abi;

/// Emits `__rt_closure_part` for the active target.
///
/// Input: `x0`/`rax` = a Mixed cell holding a callable descriptor, `x1`/`rsi` = the selector.
/// Output: `x0`/`rax` = an owned Mixed cell.
pub(crate) fn emit_closure_part(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

/// Implements the read with the AArch64 runtime convention.
fn emit_aarch64(emitter: &mut Emitter) {
    let env = CALLABLE_DESC_ENVIRONMENT_OFFSET;
    emitter.blank();
    emitter.comment("--- runtime: closure_part ---");
    emitter.label_global("__rt_closure_part");
    emitter.instruction("sub sp, sp, #32");                                     // reserve the selector slot and frame linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame
    emitter.instruction("str x1, [sp]");                                        // keep the selector across the unboxing call
    emitter.instruction("bl __rt_mixed_unbox");                                 // x1 = the callable descriptor
    emitter.instruction("mov x9, x1");                                          // keep the descriptor out of the argument registers
    emitter.instruction("ldr x10, [sp]");                                       // reload the selector
    emitter.instruction("tbnz x10, #63, __rt_closure_part_header");             // negative selectors read the header

    // -- a capture: locate its binding metadata, then its name or its slot --
    emitter.instruction(&format!("ldr x11, [x9, #{env}]"));                     // x11 = environment record
    emitter.instruction("ldr x12, [x11, #16]");                                 // x12 = capture binding table
    emitter.instruction("lsr x13, x10, #1");                                    // x13 = capture index
    emitter.instruction("add x12, x12, x13, lsl #5");                           // x12 = this capture's 32-byte binding
    emitter.instruction("tbnz x10, #0, __rt_closure_part_value");               // odd selectors read the value
    emitter.instruction("ldp x1, x2, [x12]");                                   // load the captured variable's name
    emitter.instruction("b __rt_closure_part_string");                          // box the name
    emitter.label("__rt_closure_part_value");
    emitter.instruction("add x14, x9, x13, lsl #4");                            // skip the preceding 16-byte capture slots
    emitter.instruction(&format!("add x14, x14, #{CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET}")); // x14 = this capture's slot
    emitter.instruction("ldr x15, [x12, #24]");                                 // load the by-reference flag
    emitter.instruction("cbz x15, __rt_closure_part_slot");                     // a by-value capture is stored in place
    emitter.instruction("ldr x14, [x14]");                                      // follow the shared reference cell
    emitter.label("__rt_closure_part_slot");
    emitter.instruction("ldp x1, x2, [x14]");                                   // load both payload words
    emitter.instruction("ldr x0, [x12, #16]");                                  // x0 = capture type tag
    emitter.instruction("cmp x0, #16");                                         // does the slot carry its own tag?
    emitter.instruction("b.eq __rt_closure_part_tagged");                       // take the tag from the second word
    emitter.instruction("cmp x0, #3");                                          // is it a scalar or a string?
    emitter.instruction("b.ls __rt_closure_part_box");                          // those need no null check
    emitter.instruction("cbz x1, __rt_closure_part_null");                      // an unbound pointer reads as null
    abi::emit_load_int_immediate(emitter, "x15", NULL_SENTINEL);
    emitter.instruction("cmp x1, x15");                                         // does the slot hold PHP null itself?
    emitter.instruction("b.eq __rt_closure_part_null");                         // it carries no pointer to follow
    emitter.instruction("cmp x0, #7");                                          // is the capture itself a Mixed cell?
    emitter.instruction("b.ne __rt_closure_part_box");                          // concrete heap values box directly
    emitter.instruction("mov x0, x1");                                          // pass the captured cell
    emitter.instruction("bl __rt_mixed_unbox");                                 // read the payload the cell holds now
    emitter.instruction("b __rt_closure_part_box");                             // box it for the caller
    emitter.label("__rt_closure_part_tagged");
    emitter.instruction("mov x0, x2");                                          // the second word is the value's tag
    emitter.instruction("mov x2, #0");                                          // tagged scalars use one payload word
    emitter.instruction("b __rt_closure_part_box");                             // box the tagged scalar

    // -- the header --
    emitter.label("__rt_closure_part_header");
    emitter.instruction("cmn x10, #1");                                         // is the kind requested?
    emitter.instruction("b.ne __rt_closure_part_name");                         // no: try the name
    emitter.instruction("ldr x1, [x9]");                                        // load the kind word
    emitter.instruction(&format!("and x1, x1, #{CALLABLE_DESC_KIND_MASK}"));    // drop the origin flags
    emitter.instruction("b __rt_closure_part_int");                             // box the kind
    emitter.label("__rt_closure_part_name");
    emitter.instruction("cmn x10, #2");                                         // is the callable's name requested?
    emitter.instruction("b.ne __rt_closure_part_count");                        // no: try the capture count
    emitter.instruction(&format!("ldp x1, x2, [x9, #{CALLABLE_DESC_NAME_OFFSET}]")); // load the callable's name
    emitter.instruction("b __rt_closure_part_string");                          // box the name
    emitter.label("__rt_closure_part_count");
    emitter.instruction("cmn x10, #6");                                         // is the capture count requested?
    emitter.instruction("b.ne __rt_closure_part_target");                       // no: read an invocation name
    emitter.instruction("mov x1, #0");                                          // a descriptor without environment captured nothing
    emitter.instruction(&format!("ldr x11, [x9, #{env}]"));                     // x11 = environment record
    emitter.instruction("cbz x11, __rt_closure_part_int");                      // answer zero without one
    emitter.instruction("ldr x1, [x11]");                                       // load the capture count
    emitter.instruction("b __rt_closure_part_int");                             // box the count
    emitter.label("__rt_closure_part_target");
    emitter.instruction(&format!("ldr x11, [x9, #{CALLABLE_DESC_INVOCATION_OFFSET}]")); // x11 = invocation record
    emitter.instruction("mov x12, #-3");                                        // selector of the first invocation name
    emitter.instruction("sub x12, x12, x10");                                   // x12 = invocation name index
    emitter.instruction("add x11, x11, x12, lsl #4");                           // skip the preceding pointer/length pairs
    emitter.instruction("ldp x1, x2, [x11, #8]");                               // load the selected name

    // -- box the answer --
    emitter.label("__rt_closure_part_string");
    emitter.instruction("cbz x1, __rt_closure_part_null");                      // an absent name reads as null
    emitter.instruction("mov x0, #1");                                          // string tag
    emitter.instruction("b __rt_closure_part_box");                             // the boxing helper copies the bytes
    emitter.label("__rt_closure_part_int");
    emitter.instruction("mov x0, #0");                                          // integer tag
    emitter.instruction("mov x2, #0");                                          // integers use one payload word
    emitter.instruction("b __rt_closure_part_box");                             // box the integer
    emitter.label("__rt_closure_part_null");
    emitter.instruction("mov x0, #8");                                          // null tag
    emitter.instruction("mov x1, #0");                                          // null has no payload
    emitter.instruction("mov x2, #0");                                          // clear the unused word
    emitter.label("__rt_closure_part_box");
    emitter.instruction("bl __rt_mixed_from_value");                            // retain or copy the payload into an owned cell
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the owned Mixed cell
}

/// Implements the read with the x86_64 runtime convention.
fn emit_x86_64(emitter: &mut Emitter) {
    let env = CALLABLE_DESC_ENVIRONMENT_OFFSET;
    let name = CALLABLE_DESC_NAME_OFFSET;
    emitter.blank();
    emitter.comment("--- runtime: closure_part ---");
    emitter.label_global("__rt_closure_part");
    emitter.instruction("push rbp");                                            // save the caller's frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("sub rsp, 16");                                         // reserve the selector slot with SysV alignment
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // keep the selector across the unboxing call
    emitter.instruction("call __rt_mixed_unbox");                               // rdi = the callable descriptor
    emitter.instruction("mov r9, rdi");                                         // keep the descriptor out of the payload registers
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the selector
    emitter.instruction("test r10, r10");                                       // is the selector negative?
    emitter.instruction("js __rt_closure_part_header");                         // negative selectors read the header

    // -- a capture: locate its binding metadata, then its name or its slot --
    emitter.instruction(&format!("mov r11, QWORD PTR [r9 + {env}]"));           // r11 = environment record
    emitter.instruction("mov r11, QWORD PTR [r11 + 16]");                       // r11 = capture binding table
    emitter.instruction("mov rcx, r10");                                        // copy the selector
    emitter.instruction("shr rcx, 1");                                          // rcx = capture index
    emitter.instruction("mov rax, rcx");                                        // copy the index to scale it
    emitter.instruction("shl rax, 5");                                          // bindings are 32 bytes
    emitter.instruction("add r11, rax");                                        // r11 = this capture's binding
    emitter.instruction("test r10, 1");                                         // does the selector ask for the value?
    emitter.instruction("jnz __rt_closure_part_value");                         // odd selectors read the value
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the captured variable's name pointer
    emitter.instruction("mov rsi, QWORD PTR [r11 + 8]");                        // load the name length
    emitter.instruction("jmp __rt_closure_part_string");                        // box the name
    emitter.label("__rt_closure_part_value");
    emitter.instruction("shl rcx, 4");                                          // capture slots are 16 bytes
    emitter.instruction(&format!("lea r8, [r9 + rcx + {CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET}]")); // r8 = this capture's slot
    emitter.instruction("cmp QWORD PTR [r11 + 24], 0");                         // was it captured by reference?
    emitter.instruction("je __rt_closure_part_slot");                           // a by-value capture is stored in place
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // follow the shared reference cell
    emitter.label("__rt_closure_part_slot");
    emitter.instruction("mov rdi, QWORD PTR [r8]");                             // load the low payload word
    emitter.instruction("mov rsi, QWORD PTR [r8 + 8]");                         // load the high payload word
    emitter.instruction("mov rax, QWORD PTR [r11 + 16]");                       // rax = capture type tag
    emitter.instruction("cmp rax, 16");                                         // does the slot carry its own tag?
    emitter.instruction("je __rt_closure_part_tagged");                         // take the tag from the second word
    emitter.instruction("cmp rax, 3");                                          // is it a scalar or a string?
    emitter.instruction("jbe __rt_closure_part_box");                           // those need no null check
    emitter.instruction("test rdi, rdi");                                       // is the pointer unbound?
    emitter.instruction("jz __rt_closure_part_null");                           // an unbound pointer reads as null
    abi::emit_load_int_immediate(emitter, "r11", NULL_SENTINEL);
    emitter.instruction("cmp rdi, r11");                                        // does the slot hold PHP null itself?
    emitter.instruction("je __rt_closure_part_null");                           // it carries no pointer to follow
    emitter.instruction("cmp rax, 7");                                          // is the capture itself a Mixed cell?
    emitter.instruction("jne __rt_closure_part_box");                           // concrete heap values box directly
    emitter.instruction("mov rax, rdi");                                        // pass the captured cell
    emitter.instruction("call __rt_mixed_unbox");                               // read the payload the cell holds now
    emitter.instruction("mov rsi, rdx");                                        // the boxing helper takes the high word in rsi
    emitter.instruction("jmp __rt_closure_part_box");                           // box it for the caller
    emitter.label("__rt_closure_part_tagged");
    emitter.instruction("mov rax, rsi");                                        // the second word is the value's tag
    emitter.instruction("xor esi, esi");                                        // tagged scalars use one payload word
    emitter.instruction("jmp __rt_closure_part_box");                           // box the tagged scalar

    // -- the header --
    emitter.label("__rt_closure_part_header");
    emitter.instruction("cmp r10, -1");                                         // is the kind requested?
    emitter.instruction("jne __rt_closure_part_name");                          // no: try the name
    emitter.instruction("mov rdi, QWORD PTR [r9]");                             // load the kind word
    emitter.instruction(&format!("and edi, {CALLABLE_DESC_KIND_MASK}"));        // drop the origin flags
    emitter.instruction("jmp __rt_closure_part_int");                           // box the kind
    emitter.label("__rt_closure_part_name");
    emitter.instruction("cmp r10, -2");                                         // is the callable's name requested?
    emitter.instruction("jne __rt_closure_part_count");                         // no: try the capture count
    emitter.instruction(&format!("mov rdi, QWORD PTR [r9 + {name}]"));          // load the callable's name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [r9 + {}]", name + 8));    // load the name length
    emitter.instruction("jmp __rt_closure_part_string");                        // box the name
    emitter.label("__rt_closure_part_count");
    emitter.instruction("cmp r10, -6");                                         // is the capture count requested?
    emitter.instruction("jne __rt_closure_part_target");                        // no: read an invocation name
    emitter.instruction("xor edi, edi");                                        // a descriptor without environment captured nothing
    emitter.instruction(&format!("mov r11, QWORD PTR [r9 + {env}]"));           // r11 = environment record
    emitter.instruction("test r11, r11");                                       // is there an environment?
    emitter.instruction("jz __rt_closure_part_int");                            // answer zero without one
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the capture count
    emitter.instruction("jmp __rt_closure_part_int");                           // box the count
    emitter.label("__rt_closure_part_target");
    emitter.instruction(&format!("mov r11, QWORD PTR [r9 + {CALLABLE_DESC_INVOCATION_OFFSET}]")); // r11 = invocation record
    emitter.instruction("mov rcx, -3");                                         // selector of the first invocation name
    emitter.instruction("sub rcx, r10");                                        // rcx = invocation name index
    emitter.instruction("shl rcx, 4");                                          // names are pointer/length pairs
    emitter.instruction("mov rdi, QWORD PTR [r11 + rcx + 8]");                  // load the selected name pointer
    emitter.instruction("mov rsi, QWORD PTR [r11 + rcx + 16]");                 // load the selected name length

    // -- box the answer --
    emitter.label("__rt_closure_part_string");
    emitter.instruction("test rdi, rdi");                                       // is the name absent?
    emitter.instruction("jz __rt_closure_part_null");                           // an absent name reads as null
    emitter.instruction("mov eax, 1");                                          // string tag
    emitter.instruction("jmp __rt_closure_part_box");                           // the boxing helper copies the bytes
    emitter.label("__rt_closure_part_int");
    emitter.instruction("xor eax, eax");                                        // integer tag
    emitter.instruction("xor esi, esi");                                        // integers use one payload word
    emitter.instruction("jmp __rt_closure_part_box");                           // box the integer
    emitter.label("__rt_closure_part_null");
    emitter.instruction("mov eax, 8");                                          // null tag
    emitter.instruction("xor edi, edi");                                        // null has no payload
    emitter.instruction("xor esi, esi");                                        // clear the unused word
    emitter.label("__rt_closure_part_box");
    emitter.instruction("call __rt_mixed_from_value");                          // retain or copy the payload into an owned cell
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller's frame pointer
    emitter.instruction("ret");                                                 // return the owned Mixed cell
}
