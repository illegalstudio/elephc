//! Purpose:
//! Emits object-to-associative-array projection for `get_object_vars()` and
//! explicit PHP object casts.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Both projections use serialize descriptors: lexical visibility filtering
//!   demangles accessible keys, while casts retain PHP's mangled keys for user objects.
//! - Builtin Reflection casts apply a per-class public-only view so synthetic private backing
//!   slots never escape; its modeled public `name` property is still projected.
//! - Protected filtering uses each descriptor row's declaring class, and copied
//!   dynamic-property names are normalized with PHP array-key semantics.
//! - A declared slot tagged Mixed (7) whose cell pointer is zero or the null sentinel (an
//!   untyped property that is null) projects canonical null instead of boxing a dangling cell.
//! - Incomplete objects use class id `-2` and own their original class name at
//!   offsets 8/16 plus an opaque boxed-Mixed property hash at offset 24.

use crate::codegen::UNINITIALIZED_TYPED_PROPERTY_SENTINEL;
use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::{
    emit_branch_if_null_container, emit_resolve_tagged_scalar_property_tag, NULL_SENTINEL,
    SERPROP_MIXED_REFERENCE_PROPERTY_FLAG, CANONICAL_SCALAR_PROPERTY_FLAG,
};

#[cfg(test)]
mod canonical_projection_tests {
    use super::*;

    /// A canonical scalar projection restores the managed cell before inspecting native alias owners.
    #[test]
    fn canonical_scalar_projection_restores_cell_identity_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = crate::codegen_support::platform::Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_object_to_hash(&mut emitter);
            let assembly = emitter.output();
            let (restore, owners) = if target.arch == Arch::AArch64 {
                ("ldr x17, [x17, x12]", "ldr w9, [x17, #-12]")
            } else {
                ("mov r10, QWORD PTR [r10 + r11]", "mov r9d, DWORD PTR [r10 - 12]")
            };
            let restore = assembly.find(restore).unwrap();
            let owners = assembly.find(owners).unwrap();
            assert!(restore < owners,
                "{name}: an interior wrapper-child address has no native cell owner header");
        }
    }
}

/// Emits `__rt_object_to_hash(object, cast_mode, scope_class_id)` for the active target.
///
/// `cast_mode == 0` exposes properties visible from `scope_class_id`, with `-1`
/// representing global scope. A non-zero mode exposes declared properties under
/// PHP's visibility-mangled cast keys, except Reflection classes' compiler-only
/// private slots. Both modes append dynamic
/// properties and expose the synthetic incomplete-class marker plus retained
/// opaque values.
pub(crate) fn emit_object_to_hash(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_object_to_hash_x86_64(emitter);
    } else {
        emit_object_to_hash_aarch64(emitter);
    }
    emit_hook_read(emitter);
}

/// Takes the object behind a lazy one: `get_object_vars()` initializes it, a cast does not.
fn emit_lazy_object(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::objects::lazy::emit_walk_entry;
    if !emitter.lazy_objects {
        return;
    }
    let object = abi::int_result_reg(emitter);
    let mode = if emitter.target.arch == Arch::AArch64 { "x1" } else { "rdx" };
    abi::emit_branch_if_zero_wide(emitter, mode, "__rt_object_to_hash_vars");
    emit_walk_entry(emitter, object, "behind", "__rt_object_to_hash_cast");
    abi::emit_jump(emitter, "__rt_object_to_hash_start");
    emitter.label("__rt_object_to_hash_vars");
    emit_walk_entry(emitter, object, "force", "__rt_object_to_hash_vars");
    emitter.label("__rt_object_to_hash_start");
}

/// Emits the test for a property hook in front of a row that is about to be read.
///
/// A row without hooks falls through. A cast passes over a property that stores no value; the
/// other projections read a hooked one through its getter, which the exception chain sees as the
/// borrower of the unfinished hash.
fn emit_hooked_row(emitter: &mut Emitter) {
    if !emitter.property_hooks {
        return;
    }
    let plain = "__rt_object_to_hash_unhooked";
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x0, [sp, #0]");                            // take the object that is being projected
            emitter.instruction("ldr x9, [x0]");                                // load its class id
            abi::emit_symbol_address(emitter, "x10", "_class_hook_rows_ptrs");
            emitter.instruction("ldr x10, [x10, x9, lsl #3]");                  // find the hook rows of its class
            emitter.instruction(&format!("cbz x10, {plain}"));                  // the class has no hooks
            emitter.instruction("ldr x9, [sp, #32]");                           // take the current row
            emitter.instruction("add x10, x10, x9, lsl #4");                    // hook rows are parallel to property rows
            emitter.instruction("ldp x1, x11, [x10]");                          // load the getter and the no-value mark
            emitter.instruction("ldr x9, [sp, #8]");                            // is this a cast?
            emitter.instruction("cbnz x9, __rt_object_to_hash_stored");         // it never calls a getter
            emitter.instruction("cbz x1, __rt_object_to_hash_stored");          // there is no getter to call
            emitter.instruction("ldr x9, [sp, #112]");                          // does a walker own the hash?
            emitter.instruction("cmp x9, #0");                                  // compare its one-row request
            emitter.instruction("add x2, sp, #16");                             // the hash must not leak when the getter throws
            emitter.instruction("csel x2, x2, xzr, eq");                        // a walker releases its own hash
            emitter.instruction("bl __rt_hook_read");                           // read the property through its getter
            emitter.instruction("b __rt_object_to_hash_value_ready");           // add the result under the property's name
            emitter.label("__rt_object_to_hash_stored");
            emitter.instruction("cbnz x11, __rt_object_to_hash_next");          // the property stores no value
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // take the object that is being projected
            emitter.instruction("mov r9, QWORD PTR [rdi]");                     // load its class id
            abi::emit_symbol_address(emitter, "r10", "_class_hook_rows_ptrs");
            emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");           // find the hook rows of its class
            emitter.instruction("test r10, r10");                               // does the class have hooks?
            emitter.instruction(&format!("jz {plain}"));                        // no: read the slot
            emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                // take the current row
            emitter.instruction("shl r9, 4");                                   // a hook row has two words
            emitter.instruction("add r10, r9");                                 // hook rows are parallel to property rows
            emitter.instruction("mov rsi, QWORD PTR [r10]");                    // load the getter
            emitter.instruction("cmp QWORD PTR [rbp - 16], 0");                 // is this a cast?
            emitter.instruction("jne __rt_object_to_hash_stored_x");            // it never calls a getter
            emitter.instruction("test rsi, rsi");                               // is there a getter?
            emitter.instruction("jz __rt_object_to_hash_stored_x");             // no: only a stored value can be read
            emitter.instruction("lea rdx, [rbp - 24]");                         // the hash must not leak when the getter throws
            emitter.instruction("xor eax, eax");                                // prepare the absence of an owned slot
            emitter.instruction("cmp QWORD PTR [rbp - 136], 0");                // does a walker own the hash?
            emitter.instruction("cmovne rdx, rax");                             // it releases the hash itself
            emitter.instruction("call __rt_hook_read");                         // read the property through its getter
            emitter.instruction("jmp __rt_object_to_hash_value_ready_x");       // add the result under the property's name
            emitter.label("__rt_object_to_hash_stored_x");
            emitter.instruction("cmp QWORD PTR [r10 + 8], 0");                  // does the property store a value?
            emitter.instruction("jne __rt_object_to_hash_next_x");              // no: pass over it
        }
    }
    emitter.label(plain);
}

/// Branches to `skipped` when row `row` of the object's class is a property that stores no value.
///
/// Clobbers the two scratch registers. Emits nothing for a program without
/// property hooks.
pub(crate) fn emit_branch_if_virtual_row(
    emitter: &mut Emitter,
    object: &str,
    row: &str,
    scratch: (&str, &str),
    label: &str,
    skipped: &str,
) {
    if !emitter.property_hooks {
        return;
    }
    let (rows, class) = scratch;
    let stored = format!("{label}_stored");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {class}, [{object}]"));           // load the object's class id
            abi::emit_symbol_address(emitter, rows, "_class_hook_rows_ptrs");
            emitter.instruction(&format!("ldr {rows}, [{rows}, {class}, lsl #3]")); // find the hook rows of its class
            emitter.instruction(&format!("cbz {rows}, {stored}"));              // every property of the class has a slot
            emitter.instruction(&format!("add {rows}, {rows}, {row}, lsl #4")); // hook rows are parallel to property rows
            emitter.instruction(&format!("ldr {rows}, [{rows}, #8]"));          // does this property store a value?
            emitter.instruction(&format!("cbnz {rows}, {skipped}"));            // no: pass over it
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {class}, QWORD PTR [{object}]")); // load the object's class id
            abi::emit_symbol_address(emitter, rows, "_class_hook_rows_ptrs");
            emitter.instruction(&format!("mov {rows}, QWORD PTR [{rows} + {class} * 8]")); // find the hook rows of its class
            emitter.instruction(&format!("test {rows}, {rows}"));               // does the class have hooks?
            emitter.instruction(&format!("jz {stored}"));                       // no: every property has a slot
            emitter.instruction(&format!("mov {class}, {row}"));                // take the row
            emitter.instruction(&format!("shl {class}, 4"));                    // a hook row has two words
            emitter.instruction(&format!("cmp QWORD PTR [{rows} + {class} + 8], 0")); // does this property store a value?
            emitter.instruction(&format!("jne {skipped}"));                     // no: pass over it
        }
    }
    emitter.label(&stored);
}

/// Emits `__rt_hook_read(object, getter adapter, address of an owned slot)`.
///
/// The slot, if its address is not zero, is released when the getter throws. Output: the owned Mixed result of the getter.
fn emit_hook_read(emitter: &mut Emitter) {
    if !emitter.property_hooks {
        return;
    }
    let target = emitter.target;
    let (getter, owner) = match target.arch {
        Arch::AArch64 => ("x12", "x11"),
        Arch::X86_64 => ("rax", "r11"),
    };
    emitter.blank();
    emitter.comment("--- runtime: hook_read ---");
    emitter.label_global("__rt_hook_read");
    let scope = super::user_call_scope::ScratchScope {
        prefix: 40,
        length: 48,
        record: 48,
        label: "__rt_hook_read",
    };
    abi::emit_frame_prologue(emitter, 176);
    for index in 0..3 {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(target, index), 8 + index * 8);
    }
    super::lazy::emit_zero(emitter, owner);
    abi::store_at_offset(emitter, owner, 32);
    abi::load_at_offset(emitter, owner, 24);
    let linked = "__rt_hook_read_linked";
    let absent = "__rt_hook_read_absent";
    abi::emit_branch_if_zero_wide(emitter, owner, absent);
    abi::emit_jump(emitter, linked);
    emitter.label(absent);
    abi::emit_frame_slot_address(emitter, owner, 32);
    emitter.label(linked);
    abi::emit_link_call_operand_owner_at_stack(emitter, owner, false, 0);
    super::user_call_scope::emit_keep_scratch(emitter, &scope);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 0), 8);
    abi::load_at_offset(emitter, getter, 16);
    abi::emit_call_reg(emitter, getter);
    abi::store_at_offset(emitter, abi::int_result_reg(emitter), 8);
    super::user_call_scope::emit_put_scratch_back(emitter, &scope);
    abi::emit_unlink_call_operand_owner_at_stack(emitter, 0);
    abi::load_at_offset(emitter, abi::int_result_reg(emitter), 8);
    abi::emit_frame_restore(emitter, 176);
    abi::emit_return(emitter);
}

/// Emits the AArch64 object projection helper.
fn emit_object_to_hash_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: object_to_hash ---");
    // -- one row: x3 = row to start from, x4 = hash that receives it --
    emitter.label_global("__rt_object_row_to_hash");
    emitter.instruction("mov x5, #1");                                          // stop after the first row that has a value
    emitter.instruction("b __rt_object_to_hash_body");                          // the walker has initialized the object already
    emitter.label_global("__rt_object_to_hash");
    emit_lazy_object(emitter);
    emitter.instruction("mov x5, #0");                                          // visit every row
    emitter.label_shared("__rt_object_to_hash_body");

    // Frame slots: object, mode, result, descriptor, index, count, scope,
    // key pointer/length, slot offset, tag, low/high payload, fp/lr.
    emitter.instruction("sub sp, sp, #144");                                    // reserve the object-projection helper frame
    emitter.instruction("stp x29, x30, [sp, #128]");                            // preserve the caller frame before nested runtime calls
    emitter.instruction("add x29, sp, #128");                                   // establish a stable frame for projection spill slots
    emitter.instruction("str x0, [sp, #0]");                                    // save the object pointer slot across nested runtime calls
    emitter.instruction("str x1, [sp, #8]");                                    // save the cast-mode slot across nested runtime calls
    emitter.instruction("str x2, [sp, #48]");                                   // save the lexical class id or global -1 sentinel
    emitter.instruction("str x5, [sp, #112]");                                  // save whether one row is enough
    emitter.instruction("cbz x0, __rt_object_to_hash_empty");                   // use `__rt_object_to_hash_empty` when the object or metadata is absent
    emitter.instruction("ldr x9, [x0]");                                        // load the current object/descriptor operand for `ldr x9, [x0]`
    emitter.instruction("cmn x9, #2");                                          // evaluate `cmn x9, #2` before selecting the projection branch
    emitter.instruction("b.eq __rt_object_to_hash_incomplete");                 // route class id -2 through `__rt_object_to_hash_incomplete`

    abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_count");
    emitter.instruction("ldr x10, [x10]");                                      // load the current object/descriptor operand for `ldr x10, [x10]`
    emitter.instruction("cmp x9, x10");                                         // evaluate `cmp x9, x10` before selecting the projection branch
    emitter.instruction("b.hs __rt_object_to_hash_empty");                      // use `__rt_object_to_hash_empty` when the object or metadata is absent
    // -- dispatch reviewed native property projections --
    abi::emit_symbol_address(emitter, "x11", "_class_array_projection_ptrs");
    emitter.instruction("ldr x11, [x11, x9, lsl #3]");                          // find a native projection for this class
    emitter.instruction("cbz x11, __rt_object_to_hash_regular");                // ordinary objects use their declared property metadata
    emitter.instruction("ldr x0, [sp, #0]");                                    // borrow the receiver for its native projection
    emitter.instruction("blr x11");                                             // obtain an owned PHP property hash
    emitter.instruction("str x0, [sp, #16]");                                   // preserve the native result through the common epilogue
    emitter.instruction("b __rt_object_to_hash_done");                          // return through the shared ownership boundary
    emitter.label("__rt_object_to_hash_regular");
    abi::emit_symbol_address(emitter, "x11", "_class_reflection_public_cast_flags");
    emitter.instruction("ldr x11, [x11, x9, lsl #3]");                          // select Reflection public-only cast projection policy
    emitter.instruction("str x11, [sp, #104]");                                 // retain the cast projection flag across property iteration
    abi::emit_symbol_address(emitter, "x11", "_class_serprop_ptrs");
    emitter.instruction("ldr x11, [x11, x9, lsl #3]");                          // load the current object/descriptor operand for `ldr x11, [x11, x9, lsl #3]`
    emitter.instruction("ldr x12, [x11]");                                      // load the current object/descriptor operand for `ldr x12, [x11]`
    emitter.instruction("str x11, [sp, #24]");                                  // save the descriptor-pointer slot across nested runtime calls
    emitter.instruction("str x12, [sp, #40]");                                  // save the declared-property count slot across nested runtime calls
    emitter.instruction("cbz x5, __rt_object_to_hash_fresh");                   // a whole projection starts an empty hash
    emitter.instruction("str x4, [sp, #16]");                                   // add to the walker's own hash
    emitter.instruction("str x3, [sp, #32]");                                   // continue where the walker stopped
    emitter.instruction("b __rt_object_to_hash_loop");                          // visit the next row
    emitter.label("__rt_object_to_hash_fresh");
    emitter.instruction("lsl x0, x12, #1");                                     // derive the current descriptor/property offset with `lsl x0, x12, #1`
    emitter.instruction("add x0, x0, #16");                                     // derive the current descriptor/property offset with `add x0, x0, #16`
    emitter.instruction("mov x1, #7");                                          // prepare the projection argument or result with `mov x1, #7`
    emitter.instruction("bl __rt_hash_new");                                    // call `__rt_hash_new` with the prepared projection arguments
    emitter.instruction("str x0, [sp, #16]");                                   // save the result-hash slot across nested runtime calls
    emitter.instruction("str xzr, [sp, #32]");                                  // save the descriptor-row index slot across nested runtime calls

    emitter.label("__rt_object_to_hash_loop");
    emitter.instruction("ldr x9, [sp, #32]");                                   // load the descriptor-row index slot for `ldr x9, [sp, #32]`
    emitter.instruction("ldr x10, [sp, #40]");                                  // load the declared-property count slot for `ldr x10, [sp, #40]`
    emitter.instruction("cmp x9, x10");                                         // evaluate `cmp x9, x10` before selecting the projection branch
    emitter.instruction("b.ge __rt_object_to_hash_dynamic");                    // continue at `__rt_object_to_hash_dynamic` after declared rows are exhausted
    emitter.instruction("ldr x11, [sp, #24]");                                  // load the descriptor-pointer slot for `ldr x11, [sp, #24]`
    emitter.instruction("lsl x12, x9, #5");                                     // derive the current descriptor/property offset with `lsl x12, x9, #5`
    emitter.instruction("add x11, x11, #8");                                    // derive the current descriptor/property offset with `add x11, x11, #8`
    emitter.instruction("add x11, x11, x12");                                   // derive the current descriptor/property offset with `add x11, x11, x12`
    emitter.instruction("ldr x13, [x11]");                                      // load the current object/descriptor operand for `ldr x13, [x11]`
    emitter.instruction("ldr x14, [x11, #8]");                                  // load the current object/descriptor operand for `ldr x14, [x11, #8]`
    emitter.instruction("ldr x15, [x11, #16]");                                 // load the current object/descriptor operand for `ldr x15, [x11, #16]`
    emitter.instruction("ldr x16, [x11, #24]");                                 // load the current object/descriptor operand for `ldr x16, [x11, #24]`
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload cast mode before selecting the property projection policy
    emitter.instruction("cbz x9, __rt_object_to_hash_visibility");              // get_object_vars keeps lexical PHP visibility
    emitter.instruction("ldr x9, [sp, #104]");                                  // check for Reflection classes' public-only cast view
    emitter.instruction("cbnz x9, __rt_object_to_hash_reflection_cast");        // exact Reflection objects omit all private backing rows
    emitter.instruction("ldr x10, [sp, #0]");                                   // load the runtime object before checking the row's declaring class
    emitter.instruction("ldr x10, [x10]");                                      // load the concrete runtime class id
    abi::emit_symbol_address(emitter, "x11", "_class_serprop_declaring_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // load the concrete class's property declaring-class ids
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload this descriptor row's property index
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // load this property row's declaring class id
    abi::emit_symbol_address(emitter, "x10", "_class_reflection_public_cast_flags");
    emitter.instruction("ldr x10, [x10, x11, lsl #3]");                         // is the declaring class a builtin Reflection class?
    emitter.instruction("cbz x10, __rt_object_to_hash_row_ready");              // preserve private properties declared by user subclasses
    emitter.instruction("ldrb w9, [x13]");                                      // inspect the first key byte for a private backing slot
    emitter.instruction("cbz w9, __rt_object_to_hash_next");                    // omit Reflection classes' synthetic private fields
    emitter.instruction("b __rt_object_to_hash_row_ready");                     // retain the declared public `name` property
    emitter.label("__rt_object_to_hash_reflection_cast");
    emitter.instruction("ldrb w9, [x13]");                                      // inspect the first key byte for private visibility
    emitter.instruction("cbz w9, __rt_object_to_hash_next");                    // exact Reflection objects omit their private backing slots
    emitter.instruction("b __rt_object_to_hash_row_ready");                     // retain their declared public properties
    emitter.label("__rt_object_to_hash_visibility");
    emitter.instruction("ldrb w9, [x13]");                                      // inspect the first key byte to distinguish public from mangled visibility
    emitter.instruction("cbnz w9, __rt_object_to_hash_row_ready");              // ordinary public names are globally visible without demangling
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the lexical class id for protected/private visibility
    emitter.instruction("cmp x9, #0");                                          // global scope is encoded as a negative class id
    emitter.instruction("b.lt __rt_object_to_hash_next");                       // global calls skip every protected or private property
    emitter.instruction("ldrb w10, [x13, #1]");                                 // inspect the mangled owner marker after the leading NUL
    emitter.instruction("cmp w10, #42");                                        // ASCII '*' denotes a protected property key
    emitter.instruction("b.ne __rt_object_to_hash_private");                    // other mangled keys carry a private declaring-class name
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the runtime object before resolving property declaration metadata
    emitter.instruction("ldr x10, [x10]");                                      // load the runtime object's dense class id
    abi::emit_symbol_address(emitter, "x11", "_class_serprop_declaring_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // select the runtime class's declaring-class id table
    emitter.instruction("ldr x10, [sp, #32]");                                  // reload the current serialize-property row index
    emitter.instruction("ldr x17, [x11, x10, lsl #3]");                         // load this property's declaring class id
    emitter.instruction("mov x10, x17");                                        // seed the first ancestry walk with the declaring class id
    emitter.label("__rt_object_to_hash_protected_declaring_walk");
    emitter.instruction("cmp x10, x9");                                         // is the lexical scope an ancestor of the declaring class?
    emitter.instruction("b.eq __rt_object_to_hash_protected_visible");          // related declaration ancestry grants protected visibility
    emitter.instruction("cmp x10, #0");                                         // stop before indexing the parent table with its -1 sentinel
    emitter.instruction("b.lt __rt_object_to_hash_protected_scope_start");      // try the reverse ancestry direction when needed
    abi::emit_symbol_address(emitter, "x11", "_class_parent_ids");
    emitter.instruction("ldr x10, [x11, x10, lsl #3]");                         // advance to the declaring class's parent class id
    emitter.instruction("b __rt_object_to_hash_protected_declaring_walk");      // continue walking declaration ancestors
    emitter.label("__rt_object_to_hash_protected_scope_start");
    emitter.instruction("mov x10, x9");                                         // seed the reverse walk with the lexical scope class id
    emitter.label("__rt_object_to_hash_protected_scope_walk");
    emitter.instruction("cmp x10, x17");                                        // is the declaring class an ancestor of lexical scope?
    emitter.instruction("b.eq __rt_object_to_hash_protected_visible");          // reverse ancestry also grants protected visibility
    emitter.instruction("cmp x10, #0");                                         // stop before indexing the parent table with -1
    emitter.instruction("b.lt __rt_object_to_hash_next");                       // unrelated scopes cannot observe the protected property
    abi::emit_symbol_address(emitter, "x12", "_class_parent_ids");
    emitter.instruction("ldr x10, [x12, x10, lsl #3]");                         // advance to the lexical scope's parent class id
    emitter.instruction("b __rt_object_to_hash_protected_scope_walk");          // continue walking lexical-scope ancestors
    emitter.label("__rt_object_to_hash_protected_visible");
    emitter.instruction("add x13, x13, #3");                                    // strip the protected NUL-star-NUL key prefix
    emitter.instruction("sub x14, x14, #3");                                    // expose only the plain protected property-name length
    emitter.instruction("b __rt_object_to_hash_row_ready");                     // insert the now-visible protected property
    emitter.label("__rt_object_to_hash_private");
    abi::emit_symbol_address(emitter, "x10", "_class_name_entries");
    emitter.instruction("add x10, x10, x9, lsl #4");                            // resolve lexical class-name metadata by dense class id
    emitter.instruction("ldr x11, [x10]");                                      // load the lexical class-name pointer
    emitter.instruction("ldr x12, [x10, #8]");                                  // load the lexical class-name byte length
    emitter.instruction("sub x10, x14, #2");                                    // private owner plus property text excludes two NUL separators
    emitter.instruction("cmp x10, x12");                                        // owner length must leave at least one property-name byte
    emitter.instruction("b.lt __rt_object_to_hash_next");                       // malformed or shorter keys cannot match lexical private scope
    emitter.instruction("add x13, x13, #1");                                    // advance from the leading NUL to the private owner text
    emitter.instruction("mov x10, #0");                                         // initialize the private owner byte comparator
    emitter.label("__rt_object_to_hash_private_compare");
    emitter.instruction("cmp x10, x12");                                        // have all lexical class-name bytes matched?
    emitter.instruction("b.ge __rt_object_to_hash_private_separator");          // validate the owner terminator after a full match
    emitter.instruction("ldrb w17, [x13, x10]");                                // load the next private declaring-class byte
    emitter.instruction("ldrb w9, [x11, x10]");                                 // load the matching lexical class-name byte
    emitter.instruction("cmp w17, w9");                                         // private visibility requires byte-identical declaring class names
    emitter.instruction("b.ne __rt_object_to_hash_next");                       // mismatched owners remain invisible in this lexical scope
    emitter.instruction("add x10, x10, #1");                                    // advance the private owner comparator
    emitter.instruction("b __rt_object_to_hash_private_compare");               // continue comparing owner bytes
    emitter.label("__rt_object_to_hash_private_separator");
    emitter.instruction("ldrb w9, [x13, x12]");                                 // inspect the NUL separator after the private owner
    emitter.instruction("cbnz w9, __rt_object_to_hash_next");                   // longer or different owner names do not grant private visibility
    emitter.instruction("add x13, x13, x12");                                   // advance from owner start to its terminating NUL
    emitter.instruction("add x13, x13, #1");                                    // advance to the plain private property name
    emitter.instruction("sub x14, x14, x12");                                   // remove the declaring-class bytes from key length
    emitter.instruction("sub x14, x14, #2");                                    // remove both NUL separators from key length
    emitter.label("__rt_object_to_hash_row_ready");
    emitter.instruction("str x13, [sp, #56]");                                  // save the property-key pointer slot across nested runtime calls
    emitter.instruction("str x14, [sp, #64]");                                  // save the property-key length slot across nested runtime calls
    emitter.instruction("str x15, [sp, #72]");                                  // save the property-storage offset slot across nested runtime calls
    emitter.instruction("str x16, [sp, #80]");                                  // save the property runtime-tag slot across nested runtime calls
    emit_hooked_row(emitter);
    emitter.instruction("ldr x15, [sp, #72]");                                  // recover the storage offset after the hook test
    emitter.instruction("ldr x16, [sp, #80]");                                  // recover the storage tag after the hook test
    emitter.instruction("ldr x17, [sp, #0]");                                   // load the object pointer slot for `ldr x17, [sp, #0]`
    emitter.instruction("add x17, x17, x15");                                   // derive the current descriptor/property offset with `add x17, x17, x15`
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "x17", "x16", "x11", "__rt_object_to_hash_slot");
    emitter.instruction("ldr x1, [x17]");                                       // load the current object/descriptor operand for `ldr x1, [x17]`
    emitter.instruction("ldr x2, [x17, #8]");                                   // load the current object/descriptor operand for `ldr x2, [x17, #8]`
    emitter.instruction("str x1, [sp, #88]");                                   // save the property low-word slot across nested runtime calls
    emitter.instruction("str x2, [sp, #96]");                                   // save the property high-word slot across nested runtime calls
    abi::emit_load_int_immediate(emitter, "x10", UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    emitter.instruction("cmp x11, x10");                                        // test the marker selected for inline or reference storage
    emitter.instruction("b.eq __rt_object_to_hash_next");                       // skip or advance the current property via `__rt_object_to_hash_next`
    emitter.instruction("mov x0, x16");                                         // prepare the projection argument or result with `mov x0, x16`
    emit_resolve_tagged_scalar_property_tag(emitter, "x0", "x2");
    // -- a Mixed slot that holds no cell (implicit or explicit null) projects canonical null --
    emitter.instruction("cmp x0, #7");                                          // does the slot hold a boxed Mixed cell pointer?
    emitter.instruction("b.ne __rt_object_to_hash_box");                        // other tags box their payload directly
    emitter.instruction("ldr x9, [sp, #80]");                                   // recover the declared row's canonical-reference capability
    emitter.instruction(&format!("tst x9, #{CANONICAL_SCALAR_PROPERTY_FLAG}")); // a scalar reaches Mixed dispatch only after canonical shape resolution
    emitter.instruction("b.eq __rt_object_to_hash_mixed_capability");           // ordinary Mixed slots retain their original promotion gate
    emitter.instruction("ldr x17, [sp, #0]");                                   // recover the physical receiver before inspecting native cell ownership
    emitter.instruction("ldr x12, [sp, #72]");                                  // recover this property's original byte offset
    emitter.instruction("ldr x17, [x17, x12]");                                 // restore the native cell rather than its interior child slot
    emitter.instruction("ldr x1, [x17]");                                       // restore the canonical wrapper for visible-owner projection
    emitter.instruction("b __rt_object_to_hash_owned_reference");               // share the existing wrapper without enabling raw scalar promotion
    emitter.label("__rt_object_to_hash_mixed_capability");
    emitter.instruction(&format!("tst x9, #{SERPROP_MIXED_REFERENCE_PROPERTY_FLAG}"));// constrained storage cannot acquire an unconstrained wrapper
    emitter.instruction("b.eq __rt_object_to_hash_wrapper_owners");             // ordinary and typed slots keep their existing projection policy
    emitter.label("__rt_object_to_hash_owned_reference");
    emitter.instruction("ldr x9, [sp, #0]");                                    // recover the native object whose slot may own a cell
    emitter.instruction("ldr x9, [x9]");                                        // select the class's physical GC descriptor
    abi::emit_symbol_address(emitter, "x10", "_class_gc_desc_ptrs");
    emitter.instruction("ldr x9, [x10, x9, lsl #3]");                           // load the per-slot storage ownership bytes
    emitter.instruction("ldr x12, [sp, #72]");                                  // recover this physical property's byte offset
    emitter.instruction("sub x12, x12, #8");                                    // exclude the class identifier word
    emitter.instruction("lsr x12, x12, #4");                                    // convert the byte offset to a property index
    emitter.instruction("ldrb w9, [x9, x12]");                                  // distinguish an owned native cell from inline or borrowed storage
    emitter.instruction("cmp w9, #11");                                         // only owned kind-eight cells have a managed cell header
    emitter.instruction("b.ne __rt_object_to_hash_wrapper_owners");             // inspect only the wrapper for other storage shapes
    emitter.instruction("ldr w9, [x17, #-12]");                                 // native aliases retain their shared cell rather than its wrapper
    emitter.instruction("ldr x10, [x17, #-8]");                                 // inspect collector-only cell ownership
    emitter.instruction("ubfx x10, x10, #18, #1");                              // isolate the artificial destructor pin
    emitter.instruction("sub w9, w9, w10");                                     // count only PHP-visible cell owners
    super::super::reference_cells::subtract_validation_pins(
        emitter, "x17", "x9", "x10", "x11", "__rt_object_to_hash_cell",
    );
    emitter.instruction("cmp w9, #1");                                          // a live native alias keeps the projected reference shared
    emitter.instruction("b.ls __rt_object_to_hash_wrapper_owners");             // singleton native cells need an independently shared wrapper
    emitter.instruction("mov x0, x17");                                         // promote the shared native slot before projecting its value
    emitter.instruction("bl __rt_reference_cell_promote_mixed");                // keep native aliases and projected PHP references on one child slot
    emitter.instruction("ldr x1, [x0]");                                        // reload the wrapper installed in the stable native cell
    emitter.instruction("b __rt_object_to_hash_shared_reference");              // acquire the projected owner's reference to that wrapper
    emitter.label("__rt_object_to_hash_wrapper_owners");
    emit_branch_if_null_container(emitter, "x1", "x9", "__rt_object_to_hash_null_slot");
    emitter.instruction("ldr x9, [x1]");                                        // inspect the existing Mixed box before selecting copy semantics
    emitter.instruction("cmp x9, #7");                                          // persistent references carry the nested Mixed tag
    emitter.instruction("b.ne __rt_object_to_hash_copy_value");                 // ordinary values get independent zval storage
    emitter.instruction("ldr x9, [x1, #16]");                                   // inspect the reference identity marker
    emitter.instruction("cmp x9, #1");                                          // only a persistent PHP reference preserves its binding
    emitter.instruction("b.ne __rt_object_to_hash_copy_value");                 // nested value boxes remain ordinary copies
    emitter.instruction("ldr w9, [x1, #-12]");                                  // inspect independently retained eval or projected aliases
    emitter.instruction("ldr x10, [x1, #-8]");                                  // exclude collector-only wrapper ownership
    emitter.instruction("ubfx x10, x10, #18, #1");                              // isolate the wrapper's artificial destructor pin
    emitter.instruction("sub w9, w9, w10");                                     // count only PHP-visible wrapper owners
    super::super::reference_cells::subtract_validation_pins(
        emitter, "x1", "x9", "x10", "x11", "__rt_object_to_hash_wrapper",
    );
    emitter.instruction("cmp w9, #1");                                          // singleton references project as ordinary copied values
    emitter.instruction("b.ls __rt_object_to_hash_copy_value");                 // avoid creating an alias after its last external owner disappeared
    emitter.label("__rt_object_to_hash_shared_reference");
    emitter.instruction("mov x0, x1");                                          // give the projected entry the original PHP reference
    emitter.instruction("bl __rt_incref");                                      // acquire the entry's independent wrapper owner
    emitter.instruction("b __rt_object_to_hash_value_ready");                   // transfer the retained reference to the result hash
    emitter.label("__rt_object_to_hash_copy_value");
    emitter.instruction("mov x0, x1");                                          // copy the actual value box rather than wrapping its address
    emitter.instruction("bl __rt_mixed_clone");                                 // preserve value copy-on-write without sharing mutable zval identity
    emitter.instruction("b __rt_object_to_hash_value_ready");                   // transfer the copied value to the result hash
    emitter.label("__rt_object_to_hash_null_slot");
    emitter.instruction("mov x0, #8");                                          // runtime tag 8 = canonical PHP null
    abi::emit_load_int_immediate(emitter, "x1", NULL_SENTINEL);                 // null payload uses the shared in-band sentinel
    emitter.instruction("mov x2, #0");                                          // null carries no high payload word
    emitter.label("__rt_object_to_hash_box");
    emitter.instruction("bl __rt_mixed_from_value");                            // call `__rt_mixed_from_value` with the prepared projection arguments
    emitter.label("__rt_object_to_hash_value_ready");
    emitter.instruction("mov x3, x0");                                          // prepare the projection argument or result with `mov x3, x0`
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the result-hash slot for `ldr x0, [sp, #16]`
    emitter.instruction("ldr x1, [sp, #56]");                                   // load the property-key pointer slot for `ldr x1, [sp, #56]`
    emitter.instruction("ldr x2, [sp, #64]");                                   // load the property-key length slot for `ldr x2, [sp, #64]`
    emitter.instruction("mov x4, xzr");                                         // prepare the projection argument or result with `mov x4, xzr`
    emitter.instruction("mov x5, #7");                                          // prepare the projection argument or result with `mov x5, #7`
    emitter.instruction("bl __rt_hash_set");                                    // call `__rt_hash_set` with the prepared projection arguments
    emitter.instruction("str x0, [sp, #16]");                                   // save the result-hash slot across nested runtime calls
    emitter.instruction("ldr x9, [sp, #112]");                                  // does the caller want one row only?
    emitter.instruction("cbz x9, __rt_object_to_hash_next");                    // no: go on with the other rows
    emitter.instruction("ldr x1, [sp, #32]");                                   // take the row that was just added
    emitter.instruction("add x1, x1, #1");                                      // the walker continues after it
    emitter.instruction("b __rt_object_to_hash_return");                        // hand the hash and the next row back
    emitter.label("__rt_object_to_hash_next");
    emitter.instruction("ldr x9, [sp, #32]");                                   // load the descriptor-row index slot for `ldr x9, [sp, #32]`
    emitter.instruction("add x9, x9, #1");                                      // derive the current descriptor/property offset with `add x9, x9, #1`
    emitter.instruction("str x9, [sp, #32]");                                   // save the descriptor-row index slot across nested runtime calls
    emitter.instruction("b __rt_object_to_hash_loop");                          // continue the descriptor scan at `__rt_object_to_hash_loop`

    emitter.label("__rt_object_to_hash_dynamic");
    emitter.instruction("ldr x9, [sp, #112]");                                  // does the caller want one row only?
    emitter.instruction("mov x1, #-1");                                         // no declared row is left for it
    emitter.instruction("cbnz x9, __rt_object_to_hash_return");                 // the walker visits dynamic properties itself
    emitter.instruction("ldr x9, [sp, #0]");                                    // load the object pointer slot for `ldr x9, [sp, #0]`
    super::lazy::emit_branch_if_uninitialized(emitter, "x9", "x10", "__rt_object_to_hash_done");
    emitter.instruction("ldr x10, [x9]");                                       // load the current object/descriptor operand for `ldr x10, [x9]`
    abi::emit_symbol_address(emitter, "x11", "_class_object_dynamic_prop_flags");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // load the current object/descriptor operand for `ldr x11, [x11, x10, lsl #3]`
    emitter.instruction("cbz x11, __rt_object_to_hash_done");                   // finish the projection through `__rt_object_to_hash_done`
    abi::emit_symbol_address(emitter, "x11", "_class_object_payload_sizes");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // load the current object/descriptor operand for `ldr x11, [x11, x10, lsl #3]`
    emitter.instruction("sub x11, x11, #8");                                    // derive the current descriptor/property offset with `sub x11, x11, #8`
    emitter.instruction("ldr x1, [x9, x11]");                                   // load the current object/descriptor operand for `ldr x1, [x9, x11]`
    emitter.instruction("cbz x1, __rt_object_to_hash_done");                    // finish the projection through `__rt_object_to_hash_done`
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the result-hash slot for `ldr x0, [sp, #16]`
    emitter.instruction("bl __rt_hash_project_spread");                         // copy dynamic properties while normalizing PHP array keys
    emitter.instruction("str x0, [sp, #16]");                                   // save the result-hash slot across nested runtime calls
    emitter.instruction("b __rt_object_to_hash_done");                          // finish the projection through `__rt_object_to_hash_done`

    emitter.label("__rt_object_to_hash_incomplete");
    emitter.instruction("ldr x12, [x0, #24]");                                  // load the current object/descriptor operand for `ldr x12, [x0, #24]`
    emitter.instruction("cbz x12, __rt_object_to_hash_empty");                  // use `__rt_object_to_hash_empty` when the object or metadata is absent
    emitter.instruction("ldr x9, [x12]");                                       // load the current object/descriptor operand for `ldr x9, [x12]`
    emitter.instruction("lsl x0, x9, #1");                                      // derive the current descriptor/property offset with `lsl x0, x9, #1`
    emitter.instruction("add x0, x0, #16");                                     // derive the current descriptor/property offset with `add x0, x0, #16`
    emitter.instruction("mov x1, #7");                                          // prepare the projection argument or result with `mov x1, #7`
    emitter.instruction("bl __rt_hash_new");                                    // call `__rt_hash_new` with the prepared projection arguments
    emitter.instruction("str x0, [sp, #16]");                                   // save the result-hash slot across nested runtime calls
    emitter.instruction("ldr x9, [sp, #0]");                                    // load the object pointer slot for `ldr x9, [sp, #0]`
    emitter.instruction("mov x0, #1");                                          // prepare the projection argument or result with `mov x0, #1`
    emitter.instruction("ldr x1, [x9, #8]");                                    // load the synthetic class-name pointer
    emitter.instruction("ldr x2, [x9, #16]");                                   // load the synthetic class-name length
    emitter.instruction("bl __rt_mixed_from_value");                            // persist and box the synthetic name
    emitter.instruction("mov x3, x0");                                          // prepare the projection argument or result with `mov x3, x0`
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the result-hash slot for `ldr x0, [sp, #16]`
    abi::emit_symbol_address(emitter, "x1", "_incomplete_class_property_name");
    emitter.instruction("mov x2, #27");                                         // prepare the projection argument or result with `mov x2, #27`
    emitter.instruction("mov x4, xzr");                                         // prepare the projection argument or result with `mov x4, xzr`
    emitter.instruction("mov x5, #7");                                          // prepare the projection argument or result with `mov x5, #7`
    emitter.instruction("bl __rt_hash_set");                                    // call `__rt_hash_set` with the prepared projection arguments
    emitter.instruction("str x0, [sp, #16]");                                   // save the result-hash slot across nested runtime calls
    emitter.instruction("ldr x1, [sp, #0]");                                    // load the object pointer slot for `ldr x1, [sp, #0]`
    emitter.instruction("ldr x1, [x1, #24]");                                   // load the current object/descriptor operand for `ldr x1, [x1, #24]`
    emitter.instruction("bl __rt_hash_project_spread");                         // copy retained incomplete-object properties with PHP array keys
    emitter.instruction("str x0, [sp, #16]");                                   // save the result-hash slot across nested runtime calls
    emitter.instruction("b __rt_object_to_hash_done");                          // finish the projection through `__rt_object_to_hash_done`

    emitter.label("__rt_object_to_hash_empty");
    emitter.instruction("mov x0, #16");                                         // prepare the projection argument or result with `mov x0, #16`
    emitter.instruction("mov x1, #7");                                          // prepare the projection argument or result with `mov x1, #7`
    emitter.instruction("bl __rt_hash_new");                                    // call `__rt_hash_new` with the prepared projection arguments
    emitter.instruction("str x0, [sp, #16]");                                   // save the result-hash slot across nested runtime calls
    emitter.label("__rt_object_to_hash_done");
    emitter.label("__rt_object_to_hash_return");
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the result-hash slot for `ldr x0, [sp, #16]`
    emitter.instruction("ldp x29, x30, [sp, #128]");                            // restore the caller frame before returning
    emitter.instruction("add sp, sp, #144");                                    // release the object-projection helper frame
    emitter.instruction("ret");                                                 // return the fresh associative property table
}

/// Emits the x86_64 System V object projection helper.
fn emit_object_to_hash_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: object_to_hash ---");
    // -- one row: rsi = row to start from, rdi = hash that receives it --
    emitter.label_global("__rt_object_row_to_hash");
    emitter.instruction("mov r8d, 1");                                          // stop after the first row that has a value
    emitter.instruction("jmp __rt_object_to_hash_body_x");                      // the walker has initialized the object already
    emitter.label_global("__rt_object_to_hash");
    emit_lazy_object(emitter);
    emitter.instruction("xor r8d, r8d");                                        // visit every row
    emitter.label_shared("__rt_object_to_hash_body_x");
    emitter.instruction("push rbp");                                            // preserve the caller frame before nested runtime calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame for projection spill slots
    emitter.instruction("sub rsp, 144");                                        // reserve the object-projection helper frame
    emitter.instruction("mov QWORD PTR [rbp - 96], r12");                       // save the saved r12 slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 104], r13");                      // save the saved r13 slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 112], r14");                      // save the saved r14 slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 120], r15");                      // save the saved r15 slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the object pointer slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the cast-mode slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // save the lexical class id or global -1 sentinel
    emitter.instruction("mov QWORD PTR [rbp - 136], r8");                       // save whether one row is enough
    emitter.instruction("test rax, rax");                                       // evaluate `test rax, rax` before selecting the projection branch
    emitter.instruction("jz __rt_object_to_hash_empty_x");                      // use `__rt_object_to_hash_empty_x` when the object or metadata is absent
    emitter.instruction("mov r9, QWORD PTR [rax]");                             // load the current object/descriptor operand for `mov r9, QWORD PTR [rax]`
    emitter.instruction("cmp r9, -2");                                          // evaluate `cmp r9, -2` before selecting the projection branch
    emitter.instruction("je __rt_object_to_hash_incomplete_x");                 // route class id -2 through `__rt_object_to_hash_incomplete_x`
    emitter.instruction("mov r10, QWORD PTR [rip + _class_gc_desc_count]");     // load the current object/descriptor operand for `mov r10, QWORD PTR [rip + _class_gc_desc_count]`
    emitter.instruction("cmp r9, r10");                                         // evaluate `cmp r9, r10` before selecting the projection branch
    emitter.instruction("jae __rt_object_to_hash_empty_x");                     // use `__rt_object_to_hash_empty_x` when the object or metadata is absent
    // -- dispatch reviewed native property projections --
    emitter.instruction("lea r10, [rip + _class_array_projection_ptrs]");       // find the native projection table
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // resolve the receiver class's adapter
    emitter.instruction("test r10, r10");                                       // detect ordinary property metadata dispatch
    emitter.instruction("jz __rt_object_to_hash_regular_x");                    // preserve ordinary object projection
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // borrow the receiver for its native projection
    emitter.instruction("call r10");                                            // obtain an owned PHP property hash
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // retain the native result through the common epilogue
    emitter.instruction("jmp __rt_object_to_hash_done_x");                      // return through the shared ownership boundary
    emitter.label("__rt_object_to_hash_regular_x");
    emitter.instruction("lea r10, [rip + _class_reflection_public_cast_flags]"); // materialize the Reflection public-only cast-policy table
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // select the Reflection public-only cast projection policy
    emitter.instruction("mov QWORD PTR [rbp - 128], r10");                      // retain the cast projection flag across property iteration
    emitter.instruction("lea r10, [rip + _class_serprop_ptrs]");                // materialize the metadata symbol used by `lea r10, [rip + _class_serprop_ptrs]`
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // load the current object/descriptor operand for `mov r10, QWORD PTR [r10 + r9 * 8]`
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the current object/descriptor operand for `mov r11, QWORD PTR [r10]`
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save the descriptor-pointer slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 48], r11");                       // save the declared-property count slot across nested runtime calls
    emitter.instruction("test r8, r8");                                         // does the walker bring its own hash?
    emitter.instruction("jz __rt_object_to_hash_fresh_x");                      // a whole projection starts an empty one
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // add to the walker's own hash
    emitter.instruction("mov QWORD PTR [rbp - 40], rsi");                       // continue where the walker stopped
    emitter.instruction("jmp __rt_object_to_hash_loop_x");                      // visit the next row
    emitter.label("__rt_object_to_hash_fresh_x");
    emitter.instruction("lea rdi, [r11 * 2 + 16]");                             // derive the fresh hash capacity with `lea rdi, [r11 * 2 + 16]`
    emitter.instruction("mov rsi, 7");                                          // prepare the projection argument or result with `mov rsi, 7`
    emitter.instruction("call __rt_hash_new");                                  // call `__rt_hash_new` with the prepared projection arguments
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result-hash slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // save the descriptor-row index slot across nested runtime calls

    emitter.label("__rt_object_to_hash_loop_x");
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // load the descriptor-row index slot for `mov r9, QWORD PTR [rbp - 40]`
    emitter.instruction("cmp r9, QWORD PTR [rbp - 48]");                        // evaluate `cmp r9, QWORD PTR [rbp - 48]` before selecting the projection branch
    emitter.instruction("jge __rt_object_to_hash_dynamic_x");                   // continue at `__rt_object_to_hash_dynamic_x` after declared rows are exhausted
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // load the descriptor-pointer slot for `mov r10, QWORD PTR [rbp - 32]`
    emitter.instruction("mov r11, r9");                                         // prepare the projection argument or result with `mov r11, r9`
    emitter.instruction("shl r11, 5");                                          // derive the current descriptor/property offset with `shl r11, 5`
    emitter.instruction("add r10, 8");                                          // derive the current descriptor/property offset with `add r10, 8`
    emitter.instruction("add r10, r11");                                        // derive the current descriptor/property offset with `add r10, r11`
    emitter.instruction("mov r12, QWORD PTR [r10]");                            // load the current object/descriptor operand for `mov r12, QWORD PTR [r10]`
    emitter.instruction("mov r13, QWORD PTR [r10 + 8]");                        // load the current object/descriptor operand for `mov r13, QWORD PTR [r10 + 8]`
    emitter.instruction("mov r14, QWORD PTR [r10 + 16]");                       // load the current object/descriptor operand for `mov r14, QWORD PTR [r10 + 16]`
    emitter.instruction("mov r15, QWORD PTR [r10 + 24]");                       // load the current object/descriptor operand for `mov r15, QWORD PTR [r10 + 24]`
    emitter.instruction("cmp QWORD PTR [rbp - 16], 0");                         // choose cast policy or get_object_vars visibility
    emitter.instruction("je __rt_object_to_hash_visibility_x");                 // get_object_vars keeps lexical PHP visibility
    emitter.instruction("cmp QWORD PTR [rbp - 128], 0");                        // check for exact Reflection classes' public-only cast view
    emitter.instruction("jne __rt_object_to_hash_reflection_cast_x");           // exact builtins omit all private backing rows
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // load the runtime object before checking the row's declaring class
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // load the concrete runtime class id
    abi::emit_symbol_address(emitter, "r10", "_class_serprop_declaring_ptrs");
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // load the concrete class's property declaring-class ids
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // reload this descriptor row's property index
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // load this property row's declaring class id
    abi::emit_symbol_address(emitter, "r9", "_class_reflection_public_cast_flags");
    emitter.instruction("mov r9, QWORD PTR [r9 + r10 * 8]");                    // is the declaring class a builtin Reflection class?
    emitter.instruction("test r9, r9");                                         // should this private backing row be hidden from casts?
    emitter.instruction("jz __rt_object_to_hash_row_ready_x");                  // preserve private properties declared by user subclasses
    emitter.instruction("cmp BYTE PTR [r12], 0");                               // inspect the first key byte for private visibility
    emitter.instruction("je __rt_object_to_hash_next_x");                       // omit inherited Reflection private backing slots
    emitter.instruction("jmp __rt_object_to_hash_row_ready_x");                 // retain public and user-owned properties
    emitter.label("__rt_object_to_hash_reflection_cast_x");
    emitter.instruction("cmp BYTE PTR [r12], 0");                               // inspect the first key byte for private visibility
    emitter.instruction("je __rt_object_to_hash_next_x");                       // exact Reflection objects omit their private backing slots
    emitter.instruction("jmp __rt_object_to_hash_row_ready_x");                 // retain their declared public properties
    emitter.label("__rt_object_to_hash_visibility_x");
    emitter.instruction("cmp BYTE PTR [r12], 0");                               // distinguish public names from visibility-mangled keys
    emitter.instruction("jne __rt_object_to_hash_row_ready_x");                 // ordinary public names are globally visible
    emitter.instruction("mov r8, QWORD PTR [rbp - 56]");                        // reload the lexical class id for protected/private visibility
    emitter.instruction("cmp r8, 0");                                           // global scope is encoded as a negative class id
    emitter.instruction("jl __rt_object_to_hash_next_x");                       // global calls skip every protected or private property
    emitter.instruction("cmp BYTE PTR [r12 + 1], 42");                          // ASCII '*' denotes a protected property key
    emitter.instruction("jne __rt_object_to_hash_private_x");                   // other mangled keys carry a private declaring-class name
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the runtime object before resolving declaration metadata
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // load the runtime object's dense class id
    emitter.instruction("lea r10, [rip + _class_serprop_declaring_ptrs]");      // materialize per-class property declaration metadata
    emitter.instruction("mov r10, QWORD PTR [r10 + r9 * 8]");                   // select the runtime class's declaring-class id table
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // reload the current serialize-property row index
    emitter.instruction("mov r11, QWORD PTR [r10 + r9 * 8]");                   // load this property's declaring class id
    emitter.instruction("mov QWORD PTR [rbp - 80], r11");                       // preserve the declaring class id across both ancestry walks
    emitter.instruction("mov r9, r11");                                         // seed the first ancestry walk with the declaring class id
    emitter.label("__rt_object_to_hash_protected_declaring_walk_x");
    emitter.instruction("cmp r9, r8");                                          // is lexical scope an ancestor of the declaring class?
    emitter.instruction("je __rt_object_to_hash_protected_visible_x");          // related declaration ancestry grants protected visibility
    emitter.instruction("cmp r9, 0");                                           // stop before indexing the parent table with -1
    emitter.instruction("jl __rt_object_to_hash_protected_scope_start_x");      // try the reverse ancestry direction when needed
    emitter.instruction("lea r10, [rip + _class_parent_ids]");                  // materialize the dense parent-id table
    emitter.instruction("mov r9, QWORD PTR [r10 + r9 * 8]");                    // advance to the declaring class's parent class id
    emitter.instruction("jmp __rt_object_to_hash_protected_declaring_walk_x");  // continue walking declaration ancestors
    emitter.label("__rt_object_to_hash_protected_scope_start_x");
    emitter.instruction("mov r9, r8");                                          // seed the reverse walk with the lexical scope class id
    emitter.label("__rt_object_to_hash_protected_scope_walk_x");
    emitter.instruction("cmp r9, QWORD PTR [rbp - 80]");                        // is the declaring class an ancestor of lexical scope?
    emitter.instruction("je __rt_object_to_hash_protected_visible_x");          // reverse ancestry also grants protected visibility
    emitter.instruction("cmp r9, 0");                                           // stop before indexing the parent table with -1
    emitter.instruction("jl __rt_object_to_hash_next_x");                       // unrelated scopes cannot observe the protected property
    emitter.instruction("lea r11, [rip + _class_parent_ids]");                  // materialize the dense parent-id table for reverse walking
    emitter.instruction("mov r9, QWORD PTR [r11 + r9 * 8]");                    // advance to the lexical scope's parent class id
    emitter.instruction("jmp __rt_object_to_hash_protected_scope_walk_x");      // continue walking lexical-scope ancestors
    emitter.label("__rt_object_to_hash_protected_visible_x");
    emitter.instruction("add r12, 3");                                          // strip the protected NUL-star-NUL key prefix
    emitter.instruction("sub r13, 3");                                          // expose only the plain protected property-name length
    emitter.instruction("jmp __rt_object_to_hash_row_ready_x");                 // insert the now-visible protected property
    emitter.label("__rt_object_to_hash_private_x");
    emitter.instruction("lea r9, [rip + _class_name_entries]");                 // materialize lexical class-name metadata
    emitter.instruction("shl r8, 4");                                           // scale lexical class id by the 16-byte name row
    emitter.instruction("add r9, r8");                                          // resolve the lexical class-name metadata row
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load the lexical class-name pointer
    emitter.instruction("mov r11, QWORD PTR [r9 + 8]");                         // load the lexical class-name byte length
    emitter.instruction("lea r9, [r13 - 2]");                                   // exclude both NUL separators from the mangled key length
    emitter.instruction("cmp r9, r11");                                         // owner length must leave room for the lexical class name
    emitter.instruction("jl __rt_object_to_hash_next_x");                       // malformed or shorter keys cannot match lexical private scope
    emitter.instruction("add r12, 1");                                          // advance from the leading NUL to private owner text
    emitter.instruction("xor r8d, r8d");                                        // initialize the private owner byte comparator
    emitter.label("__rt_object_to_hash_private_compare_x");
    emitter.instruction("cmp r8, r11");                                         // have all lexical class-name bytes matched?
    emitter.instruction("jge __rt_object_to_hash_private_separator_x");         // validate the owner terminator after a full match
    emitter.instruction("mov r9b, BYTE PTR [r12 + r8]");                        // load the next private declaring-class byte
    emitter.instruction("cmp r9b, BYTE PTR [r10 + r8]");                        // compare it with the lexical class-name byte
    emitter.instruction("jne __rt_object_to_hash_next_x");                      // mismatched owners remain invisible in this lexical scope
    emitter.instruction("add r8, 1");                                           // advance the private owner comparator
    emitter.instruction("jmp __rt_object_to_hash_private_compare_x");           // continue comparing owner bytes
    emitter.label("__rt_object_to_hash_private_separator_x");
    emitter.instruction("cmp BYTE PTR [r12 + r11], 0");                         // validate the NUL separator after the private owner
    emitter.instruction("jne __rt_object_to_hash_next_x");                      // longer or different owner names remain invisible
    emitter.instruction("add r12, r11");                                        // advance from owner start to its terminating NUL
    emitter.instruction("add r12, 1");                                          // advance to the plain private property name
    emitter.instruction("sub r13, r11");                                        // remove declaring-class bytes from key length
    emitter.instruction("sub r13, 2");                                          // remove both NUL separators from key length
    emitter.label("__rt_object_to_hash_row_ready_x");
    emitter.instruction("mov QWORD PTR [rbp - 64], r12");                       // save the property-key pointer slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 72], r13");                       // save the property-key length slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 80], r14");                       // save the property-storage offset slot across nested runtime calls
    emitter.instruction("mov QWORD PTR [rbp - 88], r15");                       // save the property runtime-tag slot across nested runtime calls
    emit_hooked_row(emitter);
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // load the object pointer slot for `mov r10, QWORD PTR [rbp - 8]`
    emitter.instruction("add r10, r14");                                        // derive the current descriptor/property offset with `add r10, r14`
    crate::codegen_support::runtime::reference_cells::resolve_property_payload(emitter, "r10", "r15", "r11", "__rt_object_to_hash_slot");
    emitter.instruction("mov rdi, QWORD PTR [r10]");                            // load the current object/descriptor operand for `mov rdi, QWORD PTR [r10]`
    emitter.instruction("mov rsi, QWORD PTR [r10 + 8]");                        // load the current object/descriptor operand for `mov rsi, QWORD PTR [r10 + 8]`
    abi::emit_load_int_immediate(emitter, "r9", UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    emitter.instruction("cmp r11, r9");                                         // test the marker selected for inline or reference storage
    emitter.instruction("je __rt_object_to_hash_next_x");                       // skip or advance the current property via `__rt_object_to_hash_next_x`
    emitter.instruction("mov rax, r15");                                        // prepare the projection argument or result with `mov rax, r15`
    emit_resolve_tagged_scalar_property_tag(emitter, "rax", "rsi");
    // -- a Mixed slot that holds no cell (implicit or explicit null) projects canonical null --
    emitter.instruction("cmp rax, 7");                                          // does the slot hold a boxed Mixed cell pointer?
    emitter.instruction("jne __rt_object_to_hash_box_x");                       // other tags box their payload directly
    emitter.instruction(&format!("test QWORD PTR [rbp - 88], {CANONICAL_SCALAR_PROPERTY_FLAG}"));// a scalar reaches Mixed dispatch only after canonical shape resolution
    emitter.instruction("jz __rt_object_to_hash_mixed_capability_x");           // ordinary Mixed slots retain their original promotion gate
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // recover the physical receiver before inspecting native cell ownership
    emitter.instruction("mov r11, QWORD PTR [rbp - 80]");                       // recover this property's original byte offset
    emitter.instruction("mov r10, QWORD PTR [r10 + r11]");                      // restore the native cell rather than its interior child slot
    emitter.instruction("mov rdi, QWORD PTR [r10]");                            // restore the canonical wrapper for visible-owner projection
    emitter.instruction("jmp __rt_object_to_hash_owned_reference_x");           // share the existing wrapper without enabling raw scalar promotion
    emitter.label("__rt_object_to_hash_mixed_capability_x");
    emitter.instruction(&format!("test QWORD PTR [rbp - 88], {SERPROP_MIXED_REFERENCE_PROPERTY_FLAG}"));// only unconstrained Mixed cells acquire a canonical wrapper
    emitter.instruction("jz __rt_object_to_hash_wrapper_owners_x");             // ordinary and typed slots keep their existing projection policy
    emitter.label("__rt_object_to_hash_owned_reference_x");
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // recover the native object whose slot may own a cell
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // select the class's physical GC descriptor
    abi::emit_symbol_address(emitter, "r11", "_class_gc_desc_ptrs");
    emitter.instruction("mov r9, QWORD PTR [r11 + r9 * 8]");                    // load the per-slot storage ownership bytes
    emitter.instruction("mov r11, QWORD PTR [rbp - 80]");                       // recover this physical property's byte offset
    emitter.instruction("sub r11, 8");                                          // exclude the class identifier word
    emitter.instruction("shr r11, 4");                                          // convert the byte offset to a property index
    emitter.instruction("cmp BYTE PTR [r9 + r11], 11");                         // only owned kind-eight cells have a managed cell header
    emitter.instruction("jne __rt_object_to_hash_wrapper_owners_x");            // inspect only the wrapper for other storage shapes
    emitter.instruction("mov r9d, DWORD PTR [r10 - 12]");                       // native aliases retain their shared cell rather than its wrapper
    emitter.instruction("mov r11, QWORD PTR [r10 - 8]");                        // inspect collector-only cell ownership
    emitter.instruction("shr r11, 18");                                         // position the artificial destructor pin
    emitter.instruction("and r11d, 1");                                         // isolate the artificial destructor pin
    emitter.instruction("sub r9d, r11d");                                       // count only PHP-visible cell owners
    super::super::reference_cells::subtract_validation_pins(
        emitter, "r10", "r9", "r11", "rcx", "__rt_object_to_hash_cell_x",
    );
    emitter.instruction("cmp r9d, 1");                                          // a live native alias keeps the projected reference shared
    emitter.instruction("jbe __rt_object_to_hash_wrapper_owners_x");            // singleton native cells need an independently shared wrapper
    emitter.instruction("mov rax, r10");                                        // promote the shared native slot before projecting its value
    emitter.instruction("call __rt_reference_cell_promote_mixed");              // keep native aliases and projected PHP references on one child slot
    emitter.instruction("mov rdi, QWORD PTR [rax]");                            // reload the wrapper installed in the stable native cell
    emitter.instruction("jmp __rt_object_to_hash_shared_reference_x");          // acquire the projected owner's reference to that wrapper
    emitter.label("__rt_object_to_hash_wrapper_owners_x");
    emit_branch_if_null_container(emitter, "rdi", "r11", "__rt_object_to_hash_null_slot_x");
    emitter.instruction("cmp QWORD PTR [rdi], 7");                              // persistent references carry the nested Mixed tag
    emitter.instruction("jne __rt_object_to_hash_copy_value_x");                // ordinary values get independent zval storage
    emitter.instruction("cmp QWORD PTR [rdi + 16], 1");                         // inspect the reference identity marker
    emitter.instruction("jne __rt_object_to_hash_copy_value_x");                // nested value boxes remain ordinary copies
    emitter.instruction("mov r9d, DWORD PTR [rdi - 12]");                       // inspect independently retained eval or projected aliases
    emitter.instruction("mov r11, QWORD PTR [rdi - 8]");                        // exclude collector-only wrapper ownership
    emitter.instruction("shr r11, 18");                                         // position the wrapper's artificial destructor pin
    emitter.instruction("and r11d, 1");                                         // isolate the artificial destructor pin
    emitter.instruction("sub r9d, r11d");                                       // count only PHP-visible wrapper owners
    super::super::reference_cells::subtract_validation_pins(
        emitter, "rdi", "r9", "r10", "r11", "__rt_object_to_hash_wrapper",
    );
    emitter.instruction("cmp r9d, 1");                                          // singleton references project as ordinary copied values
    emitter.instruction("jbe __rt_object_to_hash_copy_value_x");                // avoid creating an alias after its last external owner disappeared
    emitter.label("__rt_object_to_hash_shared_reference_x");
    emitter.instruction("mov rax, rdi");                                        // give the projected entry the original PHP reference
    emitter.instruction("call __rt_incref");                                    // acquire the entry's independent wrapper owner
    emitter.instruction("jmp __rt_object_to_hash_value_ready_x");               // transfer the retained reference to the result hash
    emitter.label("__rt_object_to_hash_copy_value_x");
    emitter.instruction("mov rax, rdi");                                        // copy the actual value box rather than wrapping its address
    emitter.instruction("call __rt_mixed_clone");                               // preserve value copy-on-write without sharing mutable zval identity
    emitter.instruction("jmp __rt_object_to_hash_value_ready_x");               // transfer the copied value to the result hash
    emitter.label("__rt_object_to_hash_null_slot_x");
    emitter.instruction("mov eax, 8");                                          // runtime tag 8 = canonical PHP null
    abi::emit_load_int_immediate(emitter, "rdi", NULL_SENTINEL);                // null payload uses the shared in-band sentinel
    emitter.instruction("xor esi, esi");                                        // null carries no high payload word
    emitter.label("__rt_object_to_hash_box_x");
    emitter.instruction("call __rt_mixed_from_value");                          // call `__rt_mixed_from_value` with the prepared projection arguments
    emitter.label("__rt_object_to_hash_value_ready_x");
    emitter.instruction("mov rcx, rax");                                        // prepare the projection argument or result with `mov rcx, rax`
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // load the result-hash slot for `mov rdi, QWORD PTR [rbp - 24]`
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");                       // load the property-key pointer slot for `mov rsi, QWORD PTR [rbp - 64]`
    emitter.instruction("mov rdx, QWORD PTR [rbp - 72]");                       // load the property-key length slot for `mov rdx, QWORD PTR [rbp - 72]`
    emitter.instruction("xor r8d, r8d");                                        // zero `r8d` before the runtime call
    emitter.instruction("mov r9, 7");                                           // prepare the projection argument or result with `mov r9, 7`
    emitter.instruction("call __rt_hash_set");                                  // call `__rt_hash_set` with the prepared projection arguments
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result-hash slot across nested runtime calls
    emitter.instruction("cmp QWORD PTR [rbp - 136], 0");                        // does the caller want one row only?
    emitter.instruction("je __rt_object_to_hash_next_x");                       // no: go on with the other rows
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // take the row that was just added
    emitter.instruction("add rdx, 1");                                          // the walker continues after it
    emitter.instruction("jmp __rt_object_to_hash_return_x");                    // hand the hash and the next row back
    emitter.label("__rt_object_to_hash_next_x");
    emitter.instruction("add QWORD PTR [rbp - 40], 1");                         // derive the current descriptor/property offset with `add QWORD PTR [rbp - 40], 1`
    emitter.instruction("jmp __rt_object_to_hash_loop_x");                      // continue the descriptor scan at `__rt_object_to_hash_loop_x`

    emitter.label("__rt_object_to_hash_dynamic_x");
    emitter.instruction("mov rdx, -1");                                         // no declared row is left for a walker
    emitter.instruction("cmp QWORD PTR [rbp - 136], 0");                        // does the caller want one row only?
    emitter.instruction("jne __rt_object_to_hash_return_x");                    // the walker visits dynamic properties itself
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // load the object pointer slot for `mov r10, QWORD PTR [rbp - 8]`
    super::lazy::emit_branch_if_uninitialized(emitter, "r10", "r11", "__rt_object_to_hash_done_x");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the current object/descriptor operand for `mov r11, QWORD PTR [r10]`
    emitter.instruction("lea r12, [rip + _class_object_dynamic_prop_flags]");   // materialize the metadata symbol used by `lea r12, [rip + _class_object_dynamic_prop_flags]`
    emitter.instruction("cmp QWORD PTR [r12 + r11 * 8], 0");                    // evaluate `cmp QWORD PTR [r12 + r11 * 8], 0` before selecting the projection branch
    emitter.instruction("je __rt_object_to_hash_done_x");                       // finish the projection through `__rt_object_to_hash_done_x`
    emitter.instruction("lea r12, [rip + _class_object_payload_sizes]");        // materialize the metadata symbol used by `lea r12, [rip + _class_object_payload_sizes]`
    emitter.instruction("mov r12, QWORD PTR [r12 + r11 * 8]");                  // load the current object/descriptor operand for `mov r12, QWORD PTR [r12 + r11 * 8]`
    emitter.instruction("sub r12, 8");                                          // derive the current descriptor/property offset with `sub r12, 8`
    emitter.instruction("mov rsi, QWORD PTR [r10 + r12]");                      // load the current object/descriptor operand for `mov rsi, QWORD PTR [r10 + r12]`
    emitter.instruction("test rsi, rsi");                                       // evaluate `test rsi, rsi` before selecting the projection branch
    emitter.instruction("jz __rt_object_to_hash_done_x");                       // finish the projection through `__rt_object_to_hash_done_x`
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // load the result-hash slot for `mov rdi, QWORD PTR [rbp - 24]`
    emitter.instruction("call __rt_hash_project_spread");                       // copy dynamic properties while normalizing PHP array keys
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result-hash slot across nested runtime calls
    emitter.instruction("jmp __rt_object_to_hash_done_x");                      // finish the projection through `__rt_object_to_hash_done_x`

    emitter.label("__rt_object_to_hash_incomplete_x");
    emitter.instruction("mov r10, QWORD PTR [rax + 24]");                       // load the current object/descriptor operand for `mov r10, QWORD PTR [rax + 24]`
    emitter.instruction("test r10, r10");                                       // evaluate `test r10, r10` before selecting the projection branch
    emitter.instruction("jz __rt_object_to_hash_empty_x");                      // use `__rt_object_to_hash_empty_x` when the object or metadata is absent
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the current object/descriptor operand for `mov r11, QWORD PTR [r10]`
    emitter.instruction("lea rdi, [r11 * 2 + 16]");                             // derive the fresh hash capacity with `lea rdi, [r11 * 2 + 16]`
    emitter.instruction("mov rsi, 7");                                          // prepare the projection argument or result with `mov rsi, 7`
    emitter.instruction("call __rt_hash_new");                                  // call `__rt_hash_new` with the prepared projection arguments
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result-hash slot across nested runtime calls
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // load the object pointer slot for `mov r10, QWORD PTR [rbp - 8]`
    emitter.instruction("mov rax, 1");                                          // prepare the projection argument or result with `mov rax, 1`
    emitter.instruction("mov rdi, QWORD PTR [r10 + 8]");                        // load the synthetic class-name pointer
    emitter.instruction("mov rsi, QWORD PTR [r10 + 16]");                       // load the synthetic class-name length
    emitter.instruction("call __rt_mixed_from_value");                          // persist and box the synthetic name
    emitter.instruction("mov rcx, rax");                                        // prepare the projection argument or result with `mov rcx, rax`
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // load the result-hash slot for `mov rdi, QWORD PTR [rbp - 24]`
    emitter.instruction("lea rsi, [rip + _incomplete_class_property_name]");    // materialize the metadata symbol used by `lea rsi, [rip + _incomplete_class_property_name]`
    emitter.instruction("mov rdx, 27");                                         // prepare the projection argument or result with `mov rdx, 27`
    emitter.instruction("xor r8d, r8d");                                        // zero `r8d` before the runtime call
    emitter.instruction("mov r9, 7");                                           // prepare the projection argument or result with `mov r9, 7`
    emitter.instruction("call __rt_hash_set");                                  // call `__rt_hash_set` with the prepared projection arguments
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result-hash slot across nested runtime calls
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // load the object pointer slot for `mov r10, QWORD PTR [rbp - 8]`
    emitter.instruction("mov rsi, QWORD PTR [r10 + 24]");                       // load the current object/descriptor operand for `mov rsi, QWORD PTR [r10 + 24]`
    emitter.instruction("mov rdi, rax");                                        // prepare the projection argument or result with `mov rdi, rax`
    emitter.instruction("call __rt_hash_project_spread");                       // copy retained incomplete-object properties with PHP array keys
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result-hash slot across nested runtime calls
    emitter.instruction("jmp __rt_object_to_hash_done_x");                      // finish the projection through `__rt_object_to_hash_done_x`

    emitter.label("__rt_object_to_hash_empty_x");
    emitter.instruction("mov rdi, 16");                                         // prepare the projection argument or result with `mov rdi, 16`
    emitter.instruction("mov rsi, 7");                                          // prepare the projection argument or result with `mov rsi, 7`
    emitter.instruction("call __rt_hash_new");                                  // call `__rt_hash_new` with the prepared projection arguments
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the result-hash slot across nested runtime calls
    emitter.label("__rt_object_to_hash_done_x");
    emitter.label("__rt_object_to_hash_return_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // load the result-hash slot for `mov rax, QWORD PTR [rbp - 24]`
    emitter.instruction("mov r12, QWORD PTR [rbp - 96]");                       // load the saved r12 slot for `mov r12, QWORD PTR [rbp - 96]`
    emitter.instruction("mov r13, QWORD PTR [rbp - 104]");                      // load the saved r13 slot for `mov r13, QWORD PTR [rbp - 104]`
    emitter.instruction("mov r14, QWORD PTR [rbp - 112]");                      // load the saved r14 slot for `mov r14, QWORD PTR [rbp - 112]`
    emitter.instruction("mov r15, QWORD PTR [rbp - 120]");                      // load the saved r15 slot for `mov r15, QWORD PTR [rbp - 120]`
    emitter.instruction("mov rsp, rbp");                                        // discard the x86_64 object-projection spill area
    emitter.instruction("pop rbp");                                             // restore the caller frame before returning
    emitter.instruction("ret");                                                 // return the fresh associative property table
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Both runtime architectures consult per-class cast policy before exposing visibility-mangled
    /// rows, keeping the Reflection public-only projection gate target-symmetric.
    #[test]
    fn reflection_cast_policy_is_emitted_for_both_architectures() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_object_to_hash(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("_class_reflection_public_cast_flags"));
            assert!(asm.contains("__rt_object_to_hash_visibility"));
            assert!(asm.contains("__rt_object_to_hash_next"));
        }
    }

    /// A Mixed-tagged declared slot with no cell projects canonical null on every target
    /// instead of boxing a dangling cell pointer.
    #[test]
    fn null_mixed_property_slots_project_canonical_null_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_object_to_hash(&mut emitter);
            let asm = emitter.output();
            let suffix = if name == "linux-x86_64" { "_x" } else { "" };
            let null_slot = asm.find(&format!("__rt_object_to_hash_null_slot{suffix}:")).unwrap();
            let boxing = asm.find(&format!("__rt_object_to_hash_box{suffix}:")).unwrap();
            assert!(null_slot < boxing, "{name}: the null arm must fall into the shared boxing call");
            let guard = &asm[..null_slot];
            assert!(guard.rfind(if suffix.is_empty() { "cmp x0, #7" } else { "cmp rax, 7" }).is_some(), "{name}");
        }
    }
}
