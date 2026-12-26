//! Purpose:
//! Emits `__rt_obj_loose_eq`, the runtime implementation of PHP's `==` between two
//! objects: the same instance, or the same class with every declared property
//! loosely equal. The same walk emits `__rt_obj_order`, PHP's `<=>` between two objects, where
//! the first property that differs decides and other classes are not comparable.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::compare`.
//! - `__rt_mixed_loose_eq` and `__rt_php_compare` once both operands have the object tag.
//!
//! Key details:
//! - Properties are read through `__rt_obj_prop_count` / `__rt_obj_prop_value`, the
//!   same per-class descriptor `var_dump`, `print_r` and `var_export` walk, so the
//!   set of compared properties is exactly the set elephc considers to exist.
//! - `__rt_obj_prop_match` pairs properties by name, because dynamic properties may have been
//!   added in another order.
//! - Classes declared by `eval()` share the native class id of `stdClass` or a compiled parent,
//!   so with the eval bridge linked `__elephc_eval_objects_share_class` decides.
//! - `__rt_obj_prop_value` hands back an OWNED boxed cell per property, so both
//!   sides are released after each comparison; the walker itself only borrows the
//!   two receivers.
//! - Enum cases are singletons, so the leading pointer-identity check gives PHP's
//!   "enum cases compare by identity" for free before any property walk starts.

use super::convert_entry::{emit_reread_after_conversion, EntrySlot};
use super::Walk;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_obj_loose_eq` and `__rt_obj_order` for the active target.
///
/// Input: AArch64 `x0`/`x1` = the two object pointers, `x2` = recursion depth;
/// x86_64 `rdi`/`rsi`/`rdx`. Output in `x0` / `rax`: 1 when loosely equal, or for the ordering
/// one of the [`Walk`] codes.
///
/// `eval_bridge` tells whether the program links the registry of eval-declared classes.
pub fn emit_obj_walks(emitter: &mut Emitter, eval_bridge: bool) {
    for walk in [Walk::Equality, Walk::Ordering] {
        match emitter.target.arch {
            Arch::AArch64 => emit_obj_walk_aarch64(emitter, walk, eval_bridge),
            Arch::X86_64 => emit_obj_walk_x86_64(emitter, walk, eval_bridge),
        }
    }
}

/// Emits the AArch64 object comparison walker.
///
/// Frame (208 bytes): `[sp,#160]` held dynamic property key with its guard at `[sp,#176]`,
/// `[sp,#0]` left object, `[sp,#8]` right object, `[sp,#16]`
/// depth, `[sp,#24]` property count, `[sp,#32]` current index, `[sp,#40]` /
/// `[sp,#48]` the two owned property cells, `[sp,#56]` the comparison result,
/// `[sp,#64]` the cycle-test seed flag, `[sp,#72]` the right property index, and
/// `[sp,#80]` the saved `x29`/`x30` pair, followed by two 32-byte owner guards.
fn emit_obj_walk_aarch64(emitter: &mut Emitter, walk: Walk, eval_bridge: bool) {
    let p = walk.object_prefix();
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", walk.object_symbol().trim_start_matches("__rt_")));
    emitter.label_global(walk.object_symbol());

    // -- set up the walk frame --
    emitter.instruction("sub sp, sp, #208");                                    // allocate the object comparison frame
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the object comparison frame pointer
    emitter.instruction("str xzr, [sp, #64]");                                  // this frame has not seeded the cycle test's remembered object
    emitter.instruction("cmp x0, x1");                                          // is this the very same instance?
    emitter.instruction(&format!("b.eq {p}_true"));                             // an instance is always loosely equal to itself
    emitter.instruction(&format!("cbz x0, {p}_false"));                         // a missing left receiver cannot match
    emitter.instruction(&format!("cbz x1, {p}_false"));                         // a missing right receiver cannot match
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save both receivers for the property walk
    emitter.instruction("str x2, [sp, #16]");                                   // save the current recursion depth
    emitter.instruction("ldr x9, [x0]");                                        // load the left runtime class id
    emitter.instruction("ldr x10, [x1]");                                       // load the right runtime class id
    emitter.instruction("cmp x9, x10");                                         // PHP requires the same class before comparing properties
    emitter.instruction(&format!("b.ne {p}_false"));                            // different classes are never loosely equal
    if eval_bridge {
        emitter.instruction("ldp x0, x1, [sp]");                                // pass both receivers to the eval class registry
        let same_class = emitter.target.extern_symbol("__elephc_eval_objects_share_class");
        abi::emit_call_label(emitter, &same_class); // compare the PHP classes the eval registry knows
        emitter.instruction(&format!("cbz x0, {p}_false"));                     // two eval classes can share a native class id
        emitter.instruction("ldr x0, [sp]");                                    // reload the left receiver
        emitter.instruction("ldr x2, [sp, #16]");                               // reload the recursion depth
    }
    // -- comparing an object that is already being compared further up is PHP's nesting Error --
    super::stack_error::emit_guard_enter(emitter, "x0", "x2", "[sp, #64]", p);
    emitter.instruction("bl __rt_obj_prop_count");                              // count the left receiver's renderable properties
    emitter.instruction("str x0, [sp, #24]");                                   // save the property count
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the right receiver
    emitter.instruction("bl __rt_obj_prop_count");                              // count the right receiver's renderable properties
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the left property count
    emitter.instruction("cmp x9, x0");                                          // do both receivers have as many properties?
    emitter.instruction(&format!("b.ne {p}_sizes"));                            // different counts already decide the comparison
    emitter.instruction("mov x11, #0");                                         // start the property walk at index zero
    emitter.instruction("str x11, [sp, #32]");                                  // save the initial property index

    emitter.label(&format!("{p}_loop"));
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload the current property index
    emitter.instruction("ldr x12, [sp, #24]");                                  // reload the property count
    emitter.instruction("cmp x11, x12");                                        // has every property been compared?
    emitter.instruction(&format!("b.ge {p}_true"));                             // all properties matched loosely
    emitter.instruction("ldp x0, x1, [sp]");                                    // pass both receivers
    emitter.instruction("mov x2, x11");                                         // pass the left property index
    emitter.instruction("bl __rt_obj_prop_match");                              // find the right property of the same name
    emitter.instruction(&format!("tbnz x0, #63, {p}_false"));                   // the right receiver lacks this property
    emitter.instruction("str x0, [sp, #72]");                                   // save the right property index
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload the left property index
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the left receiver
    emitter.instruction("mov x1, x11");                                         // pass the current property index
    emitter.instruction("bl __rt_obj_prop_value");                              // read the left property as an owned boxed cell
    emitter.instruction("str x0, [sp, #40]");                                   // save the owned left property cell
    abi::emit_guard_owned_at_stack(emitter, "x0", "__rt_exception_release_owned", 96);
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the right receiver
    emitter.instruction("ldr x1, [sp, #72]");                                   // pass the matching property index
    emitter.instruction("bl __rt_obj_prop_value");                              // read the right property as an owned boxed cell
    emitter.instruction("str x0, [sp, #48]");                                   // save the owned right property cell
    abi::emit_guard_owned_at_stack(emitter, "x0", "__rt_exception_release_owned", 128);
    // -- a conversion can move a dynamic property, so hold its name --
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass the left receiver
    emitter.instruction("ldr x1, [sp, #32]");                                   // pass the left property index
    emitter.instruction("ldr x2, [sp, #40]");                                   // pass the left value cell
    emitter.instruction("ldr x3, [sp, #48]");                                   // pass the right value cell
    abi::emit_call_label(emitter, "__rt_obj_prop_hold_key"); // x0 = owned key box, or 0
    emitter.instruction("str x0, [sp, #160]");                                  // save the held key
    abi::emit_guard_owned_at_stack(emitter, "x0", "__rt_exception_release_owned", 176);
    emit_reread_after_conversion(
        emitter,
        &format!("{p}_prop"),
        EntrySlot { slot: "[sp, #40]", record: 96 },
        EntrySlot { slot: "[sp, #48]", record: 128 },
        |emitter, left| {
            let (receiver, index) = if left { ("[sp, #0]", "[sp, #32]") } else { ("[sp, #8]", "[sp, #72]") };
            // -- read the other property again --
            emitter.instruction(&format!("ldr x0, {receiver}"));                // reload that receiver
            emitter.instruction(&format!("ldr x1, {index}"));                   // reload its property index
            emitter.instruction("ldr x2, [sp, #160]");                          // pass the held key, if any
            emitter.instruction("bl __rt_obj_prop_reread");                     // read its current value as an owned boxed cell
        },
    );
    emitter.instruction("ldr x0, [sp, #40]");                                   // reload the left property cell
    emitter.instruction("ldr x1, [sp, #48]");                                   // reload the right property cell
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the current recursion depth
    abi::emit_call_label(emitter, walk.value_symbol()); // compare the two property values
    emitter.instruction("str x0, [sp, #56]");                                   // save the property comparison result
    abi::emit_unguard_owned_at_stack(emitter, 176);
    emitter.instruction("ldr x0, [sp, #160]");                                  // reload the held key
    emitter.instruction("bl __rt_decref_mixed");                                // release it; 0 is ignored
    abi::emit_unguard_owned_at_stack(emitter, 96);
    emitter.instruction("ldr x0, [sp, #40]");                                   // reload the owned left property cell
    emitter.instruction("bl __rt_decref_mixed");                                // release the left property copy
    abi::emit_unguard_owned_at_stack(emitter, 128);
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the owned right property cell
    emitter.instruction("bl __rt_decref_mixed");                                // release the right property copy
    emitter.instruction("ldr x0, [sp, #56]");                                   // reload the property comparison result
    walk.emit_leave_on_difference(emitter, p);
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload the current property index
    emitter.instruction("add x11, x11, #1");                                    // advance to the next declared property
    emitter.instruction("str x11, [sp, #32]");                                  // save the advanced property index
    emitter.instruction(&format!("b {p}_loop"));                                // keep walking the property descriptor

    walk.emit_results(emitter, p);
    emitter.label(&format!("{p}_done"));
    super::stack_error::emit_guard_leave(emitter, "[sp, #64]", "[sp, #0]", p);
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #208");                                    // release the object comparison frame
    emitter.instruction("ret");                                                 // return the comparison result
}

/// Emits the x86_64 object comparison walker.
///
/// Frame (208 bytes below `rbp`): `[rbp-8]` left object, `[rbp-16]` right object,
/// `[rbp-24]` depth, `[rbp-32]` property count, `[rbp-40]` current index,
/// `[rbp-48]` / `[rbp-56]` the two owned property cells, `[rbp-64]` the comparison
/// result, `[rbp-72]` the cycle-test seed flag, `[rbp-80]` the right property index, `[rbp-88]` the held dynamic property key.
/// The bottom 96 bytes hold three owned-cell exception guards.
fn emit_obj_walk_x86_64(emitter: &mut Emitter, walk: Walk, eval_bridge: bool) {
    let p = walk.object_prefix();
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", walk.object_symbol().trim_start_matches("__rt_")));
    emitter.label_global(walk.object_symbol());

    // -- set up the walk frame --
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the object comparison frame pointer
    emitter.instruction("sub rsp, 208");                                        // allocate the aligned object comparison frame
    emitter.instruction("mov QWORD PTR [rbp - 72], 0");                         // this frame has not seeded the cycle test's remembered object
    emitter.instruction("cmp rdi, rsi");                                        // is this the very same instance?
    emitter.instruction(&format!("je {p}_true"));                               // an instance is always loosely equal to itself
    emitter.instruction("test rdi, rdi");                                       // is the left receiver missing?
    emitter.instruction(&format!("jz {p}_false"));                              // a missing left receiver cannot match
    emitter.instruction("test rsi, rsi");                                       // is the right receiver missing?
    emitter.instruction(&format!("jz {p}_false"));                              // a missing right receiver cannot match
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the left receiver
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the right receiver
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the current recursion depth
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the left runtime class id
    emitter.instruction("mov r11, QWORD PTR [rsi]");                            // load the right runtime class id
    emitter.instruction("cmp r10, r11");                                        // PHP requires the same class before comparing properties
    emitter.instruction(&format!("jne {p}_false"));                             // different classes are never loosely equal
    if eval_bridge {
        let same_class = emitter.target.extern_symbol("__elephc_eval_objects_share_class");
        abi::emit_call_label(emitter, &same_class); // compare the PHP classes the eval registry knows
        emitter.instruction("test rax, rax");                                   // do both receivers have the same PHP class?
        emitter.instruction(&format!("jz {p}_false"));                          // two eval classes can share a native class id
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the left receiver
        emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                   // reload the recursion depth
    }
    // -- comparing an object that is already being compared further up is PHP's nesting Error --
    super::stack_error::emit_guard_enter(emitter, "rdi", "rdx", "QWORD PTR [rbp - 72]", p);
    abi::emit_call_label(emitter, "__rt_obj_prop_count"); // count the left receiver's renderable properties
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the property count
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // reload the right receiver
    abi::emit_call_label(emitter, "__rt_obj_prop_count"); // count the right receiver's renderable properties
    emitter.instruction("cmp QWORD PTR [rbp - 32], rax");                       // do both receivers have as many properties?
    emitter.instruction(&format!("jne {p}_sizes"));                             // different counts already decide the comparison
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // start the property walk at index zero

    emitter.label(&format!("{p}_loop"));
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the current property index
    emitter.instruction("cmp r10, QWORD PTR [rbp - 32]");                       // has every property been compared?
    emitter.instruction(&format!("jge {p}_true"));                              // all properties matched loosely
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the left receiver
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the right receiver
    emitter.instruction("mov rdx, r10");                                        // pass the left property index
    abi::emit_call_label(emitter, "__rt_obj_prop_match"); // find the right property of the same name
    emitter.instruction("test rax, rax");                                       // was a property of the same name found?
    emitter.instruction(&format!("js {p}_false"));                              // the right receiver lacks this property
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // save the right property index
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the left property index
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the left receiver
    emitter.instruction("mov rsi, r10");                                        // pass the current property index
    abi::emit_call_label(emitter, "__rt_obj_prop_value"); // read the left property as an owned boxed cell
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // save the owned left property cell
    abi::emit_guard_owned_at_stack(emitter, "rax", "__rt_exception_release_owned", 0);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // reload the right receiver
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");                       // pass the matching property index
    abi::emit_call_label(emitter, "__rt_obj_prop_value"); // read the right property as an owned boxed cell
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the owned right property cell
    abi::emit_guard_owned_at_stack(emitter, "rax", "__rt_exception_release_owned", 32);
    // -- a conversion can move a dynamic property, so hold its name --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the left receiver
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // pass the left property index
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // pass the left value cell
    emitter.instruction("mov rcx, QWORD PTR [rbp - 56]");                       // pass the right value cell
    abi::emit_call_label(emitter, "__rt_obj_prop_hold_key"); // rax = owned key box, or 0
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // save the held key
    abi::emit_guard_owned_at_stack(emitter, "rax", "__rt_exception_release_owned", 64);
    emit_reread_after_conversion(
        emitter,
        &format!("{p}_prop"),
        EntrySlot { slot: "QWORD PTR [rbp - 48]", record: 0 },
        EntrySlot { slot: "QWORD PTR [rbp - 56]", record: 32 },
        |emitter, left| {
            let (receiver, index) = if left { ("[rbp - 8]", "[rbp - 40]") } else { ("[rbp - 16]", "[rbp - 80]") };
            // -- read the other property again --
            emitter.instruction(&format!("mov rdi, QWORD PTR {receiver}"));     // reload that receiver
            emitter.instruction(&format!("mov rsi, QWORD PTR {index}"));        // reload its property index
            emitter.instruction("mov rdx, QWORD PTR [rbp - 88]");               // pass the held key, if any
            abi::emit_call_label(emitter, "__rt_obj_prop_reread"); // read its current value as an owned boxed cell
        },
    );
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // reload the left property cell
    emitter.instruction("mov rsi, QWORD PTR [rbp - 56]");                       // reload the right property cell
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the current recursion depth
    abi::emit_call_label(emitter, walk.value_symbol()); // compare the two property values
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // save the property comparison result
    abi::emit_unguard_owned_at_stack(emitter, 64);
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // reload the held key
    abi::emit_call_label(emitter, "__rt_decref_mixed"); // release it; 0 is ignored
    abi::emit_unguard_owned_at_stack(emitter, 0);
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // reload the owned left property cell
    abi::emit_call_label(emitter, "__rt_decref_mixed"); // release the left property copy
    abi::emit_unguard_owned_at_stack(emitter, 32);
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the owned right property cell
    abi::emit_call_label(emitter, "__rt_decref_mixed"); // release the right property copy
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // reload the property comparison result
    walk.emit_leave_on_difference(emitter, p);
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the current property index
    emitter.instruction("add r10, 1");                                          // advance to the next declared property
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save the advanced property index
    emitter.instruction(&format!("jmp {p}_loop"));                              // keep walking the property descriptor

    walk.emit_results(emitter, p);
    emitter.label(&format!("{p}_done"));
    super::stack_error::emit_guard_leave(emitter, "QWORD PTR [rbp - 72]", "QWORD PTR [rbp - 8]", p);
    // -- restore the frame and return --
    emitter.instruction("add rsp, 208");                                        // release the object comparison frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the comparison result
}
