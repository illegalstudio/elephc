//! Purpose:
//! Emits the `__rt_mixed_count` runtime helper for `count()` on a boxed Mixed receiver.
//! Provides quiet container-aware counting for JSON-decoded mixed values.
//!
//! Called from:
//! - `crate::runtime::arrays::emit_mixed_count()`.
//!
//! Key details:
//! - Boxed indexed arrays and hashes read the entry count from their payload header.
//! - Objects resolve in two steps: the runtime's OWN list types by class id, then any PHP
//!   class declaring `Countable`, through the dense `_class_count_ptrs` table. Without the
//!   second step a `Countable` written in PHP — the synthetic builtins like `ArrayObject`
//!   included — counted as 0 while `$o->count()` on the SAME object answered correctly.
//! - Non-countable tags return zero. That is a KNOWN divergence, not a modelling
//!   choice: PHP 8 throws a `TypeError` and stops. See the note on the emitter below
//!   for the measurement and for why the checker's strict union rule depends on it.

use elephc_abi::abi;
use elephc_abi::emit::Emitter;
use elephc_core::platform::Arch;
use crate::sentinels::emit_branch_if_null_container;

/// Emits the `__rt_mixed_count` runtime helper for `count()` on a boxed Mixed receiver.
/// Dispatches to the target-specific implementation.
pub fn emit_mixed_count(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_mixed_count_x86_64(emitter);
        return;
    }
    emit_mixed_count_aarch64(emitter);
}

/// Emits `__rt_mixed_count` for ARM64.
///
/// Input: `x0` = pointer to boxed Mixed.
/// Output: `x0` = count (int), or 0 if the Mixed is not a countable container.
///
/// Behavior:
/// - Tag 4 (indexed array) or tag 5 (associative array): reads the count from the
///   payload header at offset 0 and returns it in `x0`.
/// - Tag 6 (object): the runtime's own list types dispatch by class id; any other class
///   reaches its `Countable::count` through `_class_count_ptrs`, and only a class that
///   declares no such interface still returns 0.
/// - Any other tag (including null): returns 0 silently. ⚠️ This does NOT match PHP.
///   PHP 8 raises `TypeError: count(): Argument #1 ($value) must be of type
///   Countable|array, <type> given` and stops; the quiet return dates from PHP 7.2's
///   warning. Measured against 8.5: `count(false)` is fatal, elephc answers 0 and
///   carries on. The checker hides most of it by refusing a union unless EVERY member
///   is countable — which is also why `file()` cannot be given its `array|false`
///   return type without this being fixed first.
fn emit_mixed_count_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_count ---");
    emitter.label_global("__rt_mixed_count");

    // x0 = Mixed* receiver. Output: x0 = count.
    emitter.instruction("cbz x0, __rt_mixed_count_zero");                       // null Mixed → 0
    emitter.instruction("ldr x9, [x0]");                                        // load tag from mixed[0]
    emitter.instruction("cmp x9, #4");                                          // tag = 4 (indexed array)?
    emitter.instruction("b.eq __rt_mixed_count_payload");                       // share the payload-header read with the assoc path
    emitter.instruction("cmp x9, #5");                                          // tag = 5 (associative array)?
    emitter.instruction("b.eq __rt_mixed_count_payload");                       // share the payload-header read with the indexed path
    emitter.instruction("cmp x9, #6");                                          // tag = 6 (object)?
    emitter.instruction("b.eq __rt_mixed_count_object");                        // runtime-managed Countable objects need object dispatch
    emitter.instruction("b __rt_mixed_count_zero");                             // any other tag → 0 (quiet PHP "not countable")

    emitter.label("__rt_mixed_count_payload");
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the boxed payload pointer (array or hash)
    emit_branch_if_null_container(emitter, "x9", "x10", "__rt_mixed_count_zero");
    emitter.instruction("ldr x0, [x9]");                                        // count lives at offset 0 of both array and hash headers
    emitter.instruction("ret");                                                 // return count in x0

    emitter.label("__rt_mixed_count_object");
    emitter.instruction("ldr x10, [x0, #8]");                                   // load object payload from the Mixed cell
    emit_branch_if_null_container(emitter, "x10", "x11", "__rt_mixed_count_zero");
    emitter.instruction("ldr x11, [x10]");                                      // load object class id
    abi::emit_symbol_address(emitter, "x12", "_spl_fixed_array_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplFixedArray class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplFixedArray object?
    emitter.instruction("b.eq __rt_mixed_count_spl_fixed");                     // count fixed-array storage through the SPL helper
    abi::emit_symbol_address(emitter, "x12", "_spl_dll_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplDoublyLinkedList class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplDoublyLinkedList object?
    emitter.instruction("b.eq __rt_mixed_count_spl_dll");                       // count list storage through the shared list helper
    abi::emit_symbol_address(emitter, "x12", "_spl_stack_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplStack class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplStack object?
    emitter.instruction("b.eq __rt_mixed_count_spl_dll");                       // SplStack shares doubly-linked-list storage
    abi::emit_symbol_address(emitter, "x12", "_spl_queue_class_id");
    emitter.instruction("ldr x12, [x12]");                                      // load SplQueue class id
    emitter.instruction("cmp x11, x12");                                        // is this a SplQueue object?
    emitter.instruction("b.eq __rt_mixed_count_spl_dll");                       // SplQueue shares doubly-linked-list storage
    emitter.instruction("b __rt_mixed_count_php_countable");                    // anything else may still be a PHP-level Countable
    emitter.label("__rt_mixed_count_spl_fixed");
    emitter.instruction("mov x0, x10");                                         // pass the unboxed SplFixedArray receiver
    emitter.instruction("b __rt_spl_fixed_count");                              // tail-call the fixed-array counter
    emitter.label("__rt_mixed_count_spl_dll");
    emitter.instruction("mov x0, x10");                                         // pass the unboxed SPL list receiver
    emitter.instruction("b __rt_spl_dll_count");                                // tail-call the list counter

    // Classes above are the runtime's OWN list types, recognised by class id. Everything else is a
    // PHP class, whose `Countable::count` is reachable only through the dense method table — this
    // is the whole reason a synthetic `ArrayObject` used to count as 0.
    emitter.label("__rt_mixed_count_php_countable");
    emitter.instruction("tbnz x11, #63, __rt_mixed_count_not_countable");       // synthetic negative ids cannot index metadata
    abi::emit_load_symbol_to_reg(emitter, "x12", "_class_iface_method_count", 0);
    emitter.instruction("cmp x11, x12");                                        // is the id within the dense table?
    emitter.instruction("b.hs __rt_mixed_count_not_countable");                 // out-of-range ids have no entry
    abi::emit_symbol_address(emitter, "x12", "_class_count_ptrs");
    emitter.instruction("ldr x12, [x12, x11, lsl #3]");                         // resolve the concrete or inherited `count`
    emitter.instruction("cbz x12, __rt_mixed_count_not_countable");             // 0 means the class is not Countable
    emitter.instruction("mov x0, x10");                                         // pass the unboxed receiver
    emitter.instruction("br x12");                                              // tail-call count(), which returns its int in x0

    // An object that reaches here is not countable at all. Returning 0 would be indistinguishable
    // from an empty container, so the caller could never raise PHP's TypeError; -1 is a count no
    // container can produce, and `count()` turns it into that error.
    emitter.label("__rt_mixed_count_not_countable");
    emitter.instruction("mov x0, #-1");                                         // sentinel: the receiver is an object, but not Countable
    emitter.instruction("ret");                                                 // return -1 in x0

    emitter.label("__rt_mixed_count_zero");
    emitter.instruction("mov x0, #0");                                          // not a container → return 0
    emitter.instruction("ret");                                                 // return 0 in x0
}

/// Emits `__rt_mixed_count` for x86_64.
///
/// Input: `rax` = pointer to boxed Mixed (single-arg int-result ABI).
/// Output: `rax` = count (int), or 0 if the Mixed is not a countable container.
///
/// Behavior:
/// - Tag 4 (indexed array) or tag 5 (associative array): reads the count from the
///   payload header at offset 0 and returns it in `rax`.
/// - Tag 6 (object): the runtime's own list types dispatch by class id; any other class
///   reaches its `Countable::count` through `_class_count_ptrs`, and only a class that
///   declares no such interface still returns 0.
/// - Any other tag (including null): returns 0 silently. ⚠️ This does NOT match PHP.
///   PHP 8 raises `TypeError: count(): Argument #1 ($value) must be of type
///   Countable|array, <type> given` and stops; the quiet return dates from PHP 7.2's
///   warning. Measured against 8.5: `count(false)` is fatal, elephc answers 0 and
///   carries on. The checker hides most of it by refusing a union unless EVERY member
///   is countable — which is also why `file()` cannot be given its `array|false`
///   return type without this being fixed first.
fn emit_mixed_count_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mixed_count ---");
    emitter.label_global("__rt_mixed_count");

    // rax = Mixed* receiver (single-arg int-result ABI). Output: rax = count.
    emitter.instruction("test rax, rax");                                       // null Mixed → 0
    emitter.instruction("je __rt_mixed_count_zero");                            // branch on the current mixed count helper condition
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load tag from mixed[0]
    emitter.instruction("cmp r10, 4");                                          // tag = 4 (indexed array)?
    emitter.instruction("je __rt_mixed_count_payload");                         // branch on the current mixed count helper condition
    emitter.instruction("cmp r10, 5");                                          // tag = 5 (associative array)?
    emitter.instruction("je __rt_mixed_count_payload");                         // branch on the shared array/hash payload path
    emitter.instruction("cmp r10, 6");                                          // tag = 6 (object)?
    emitter.instruction("je __rt_mixed_count_object");                          // runtime-managed Countable objects need object dispatch
    emitter.instruction("jmp __rt_mixed_count_zero");                           // any other tag → 0

    emitter.label("__rt_mixed_count_payload");
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // load the boxed payload pointer
    emit_branch_if_null_container(emitter, "r10", "r11", "__rt_mixed_count_zero");
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // count lives at offset 0 of both array and hash headers
    emitter.instruction("ret");                                                 // return count in rax

    emitter.label("__rt_mixed_count_object");
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // load object payload from the Mixed cell
    emit_branch_if_null_container(emitter, "r10", "r11", "__rt_mixed_count_zero");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load object class id
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_fixed_array_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplFixedArray object?
    emitter.instruction("je __rt_mixed_count_spl_fixed");                       // count fixed-array storage through the SPL helper
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_dll_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplDoublyLinkedList object?
    emitter.instruction("je __rt_mixed_count_spl_dll");                         // count list storage through the shared list helper
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_stack_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplStack object?
    emitter.instruction("je __rt_mixed_count_spl_dll");                         // SplStack shares doubly-linked-list storage
    abi::emit_load_symbol_to_reg(emitter, "r12", "_spl_queue_class_id", 0);
    emitter.instruction("cmp r11, r12");                                        // is this a SplQueue object?
    emitter.instruction("je __rt_mixed_count_spl_dll");                         // SplQueue shares doubly-linked-list storage
    emitter.instruction("jmp __rt_mixed_count_php_countable");                  // anything else may still be a PHP-level Countable
    emitter.label("__rt_mixed_count_spl_fixed");
    emitter.instruction("mov rdi, r10");                                        // pass the unboxed SplFixedArray receiver
    emitter.instruction("jmp __rt_spl_fixed_count");                            // tail-call the fixed-array counter
    emitter.label("__rt_mixed_count_spl_dll");
    emitter.instruction("mov rdi, r10");                                        // pass the unboxed SPL list receiver
    emitter.instruction("jmp __rt_spl_dll_count");                              // tail-call the list counter

    // See the ARM64 path: the ids above are the runtime's own list types, everything else is a PHP
    // class whose `Countable::count` is only reachable through the dense method table.
    emitter.label("__rt_mixed_count_php_countable");
    emitter.instruction("test r11, r11");                                       // reject negative synthetic class ids
    emitter.instruction("js __rt_mixed_count_not_countable");                   // synthetic ids cannot index metadata
    emitter.instruction("cmp r11, QWORD PTR [rip + _class_iface_method_count]"); // is the id within the dense table?
    emitter.instruction("jae __rt_mixed_count_not_countable");                  // out-of-range ids have no entry
    emitter.instruction("lea r12, [rip + _class_count_ptrs]");                  // dense Countable::count table
    emitter.instruction("mov r12, QWORD PTR [r12 + r11 * 8]");                  // resolve the concrete or inherited `count`
    emitter.instruction("test r12, r12");                                       // 0 means the class is not Countable
    emitter.instruction("jz __rt_mixed_count_not_countable");                   // report it rather than pass for an empty container
    emitter.instruction("mov rdi, r10");                                        // pass the unboxed receiver
    emitter.instruction("jmp r12");                                             // tail-call count(), which returns its int in rax

    // See the ARM64 path: -1 is a count no container can produce, so `count()` can tell a
    // non-countable object apart from an empty one and raise PHP's TypeError.
    emitter.label("__rt_mixed_count_not_countable");
    emitter.instruction("mov rax, -1");                                         // sentinel: the receiver is an object, but not Countable
    emitter.instruction("ret");                                                 // return -1 in rax

    emitter.label("__rt_mixed_count_zero");
    emitter.instruction("xor rax, rax");                                        // not a container → return 0
    emitter.instruction("ret");                                                 // return 0 in rax
}
