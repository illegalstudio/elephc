//! Purpose:
//! Emits PHP-compatible `parse_url()` runtime helpers and target-specific byte scanners.
//! Owns component materialization, Mixed boxing, associative-array construction, and invalid-selector errors.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through the string runtime registry.
//!
//! Key details:
//! - AArch64 and x86_64 mirror the Magician scanner and preserve missing versus present-empty components.
//! - Component strings are copied before ASCII control bytes are replaced, so the input string is never mutated.

use elephc_memoir::values::throwable_storage;
use elephc_memoir::values::owned_payload::{StagedBox, render_staged_box};
use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

const COMPONENT_ERROR_PREFIX: &str =
    "parse_url(): Argument #2 ($component) must be a valid URL component identifier, ";
const COMPONENT_ERROR_SUFFIX: &str = " given";

const COMPONENT_KEYS: [(&str, &str); 8] = [
    ("_parse_url_key_scheme", "scheme"),
    ("_parse_url_key_host", "host"),
    ("_parse_url_key_port", "port"),
    ("_parse_url_key_user", "user"),
    ("_parse_url_key_pass", "pass"),
    ("_parse_url_key_path", "path"),
    ("_parse_url_key_query", "query"),
    ("_parse_url_key_fragment", "fragment"),
];

/// Emits the primary Mixed-returning `parse_url()` scanner and its private helpers.
pub fn emit_parse_url(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: parse_url ---");
    emitter.label_global("__rt_parse_url");
    let arch = emitter.target.arch;
    let (template, hash_slot) = match arch {
        Arch::AArch64 => (include_str!("parse_url/aarch64.s"), 184),
        Arch::X86_64 => (include_str!("parse_url/x86_64.s"), 192),
    };
    let boxed_string = render_staged_box(arch, StagedBox::StringPair(176));
    let boxed_hash = render_staged_box(
        arch, StagedBox::Pointer { slot: hash_slot, tag: elephc_memoir::ValueTag::ASSOC_ARRAY },
    );
    emitter.raw(&template.replace("{{OWNED_STRING_BOX}}", &boxed_string)
        .replace("{{OWNED_HASH_BOX}}", &boxed_hash));
    emit_parse_url_key_address(emitter);
    emit_parse_url_throw_component(emitter);
}

/// Emits the private component-index to key-pointer mapper used during hash construction.
fn emit_parse_url_key_address(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_parse_url_key_address");
    match emitter.target.arch {
        Arch::AArch64 => {
            for component in 0..COMPONENT_KEYS.len() - 1 {
                emitter.instruction(&format!("cmp x0, #{}", component));        // compare the requested component index with this key slot
                emitter.instruction(&format!("b.eq Lparse_url_key_{}", component)); // select the matching static component key
            }
            emitter.instruction("b Lparse_url_key_7");                          // component seven maps to the fragment key
            for (component, (symbol, key)) in COMPONENT_KEYS.iter().enumerate() {
                emitter.label(&format!("Lparse_url_key_{}", component));
                abi::emit_symbol_address(emitter, "x1", symbol);
                emitter.instruction(&format!("mov x2, #{}", key.len()));        // return the static component key length
                emitter.instruction("ret");                                     // return key pointer and length in the string result registers
            }
        }
        Arch::X86_64 => {
            for component in 0..COMPONENT_KEYS.len() - 1 {
                emitter.instruction(&format!("cmp rax, {}", component));        // compare the requested component index with this key slot
                emitter.instruction(&format!("je Lparse_url_key_{}", component)); // select the matching static component key
            }
            emitter.instruction("jmp Lparse_url_key_7");                        // component seven maps to the fragment key
            for (component, (symbol, key)) in COMPONENT_KEYS.iter().enumerate() {
                emitter.label(&format!("Lparse_url_key_{}", component));
                abi::emit_symbol_address(emitter, "rsi", symbol);
                emitter.instruction(&format!("mov rdx, {}", key.len()));        // return the static component key length
                emitter.instruction("ret");                                     // return key pointer and length in the hash-key registers
            }
        }
    }
}

/// Emits a dynamic `ValueError` thrower for component identifiers greater than seven.
fn emit_parse_url_throw_component(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_parse_url_throw_component");
    match emitter.target.arch {
        Arch::AArch64 => emit_parse_url_throw_component_aarch64(emitter),
        Arch::X86_64 => emit_parse_url_throw_component_x86_64(emitter),
    }
}

/// Emits the AArch64 dynamic component-selector `ValueError` construction path.
fn emit_parse_url_throw_component_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #64");                                     // reserve selector, message, and saved-register spill slots
    emitter.instruction("stp x29, x30, [sp, #48]");                             // preserve the caller frame and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the throw-helper frame
    emitter.instruction("bl __rt_itoa");                                        // format the invalid component identifier as decimal bytes
    emitter.instruction("stp x1, x2, [sp, #0]");                                // preserve the formatted identifier across concatenation
    abi::emit_symbol_address(emitter, "x1", "_parse_url_component_error_prefix");
    emitter.instruction(&format!("mov x2, #{}", COMPONENT_ERROR_PREFIX.len())); // load the fixed diagnostic prefix length
    emitter.instruction("ldp x3, x4, [sp, #0]");                                // append the formatted component identifier
    emitter.instruction("bl __rt_concat");                                      // form prefix plus numeric component text
    abi::emit_symbol_address(emitter, "x3", "_parse_url_component_error_suffix");
    emitter.instruction(&format!("mov x4, #{}", COMPONENT_ERROR_SUFFIX.len())); // load the fixed diagnostic suffix length
    emitter.instruction("bl __rt_concat");                                      // append the trailing ` given` text
    emitter.instruction("bl __rt_str_persist");                                 // give the exception object owned message storage
    emitter.instruction("stp x1, x2, [sp, #16]");                               // preserve message pointer and length during object allocation
    throwable_storage::emit_allocate(emitter);
    abi::emit_symbol_address(emitter, "x9", "_spl_value_error_class_id");
    emitter.instruction("ldr x9, [x9]");                                        // load the program-local ValueError class id
    elephc_memoir::values::object_storage::emit_store_class_id(emitter, "x9", "x0");
    emitter.instruction("ldp x10, x11, [sp, #16]");                             // reload the owned diagnostic message
    emitter.instruction(&format!("stp x10, x11, [x0, #{}]", throwable_storage::ThrowableField::MessagePointer.offset())); // install message pointer and byte length
    throwable_storage::emit_default_code(emitter, "x0");
    throwable_storage::emit_empty_previous(emitter, "x0");
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_address(emitter, "x9");
    emitter.instruction("str x0, [x9]");                                        // publish the active ValueError for the unwinder
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore the caller frame before unwinding
    emitter.instruction("add sp, sp, #64");                                     // discard the throw-helper frame
    emitter.instruction("b __rt_throw_current");                                // enter the catchable exception path without returning
}

/// Emits the x86_64 dynamic component-selector `ValueError` construction path.
fn emit_parse_url_throw_component_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish an aligned throw-helper frame
    emitter.instruction("sub rsp, 48");                                         // reserve numeric and message payload spill slots
    emitter.instruction("call __rt_itoa");                                      // format the invalid component identifier as decimal bytes
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // preserve formatted identifier pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // preserve formatted identifier length
    abi::emit_symbol_address(emitter, "rax", "_parse_url_component_error_prefix");
    emitter.instruction(&format!("mov rdx, {}", COMPONENT_ERROR_PREFIX.len())); // load the fixed diagnostic prefix length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // append the formatted component bytes
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the formatted component byte length
    emitter.instruction("call __rt_concat");                                    // form prefix plus numeric component text
    abi::emit_symbol_address(emitter, "rdi", "_parse_url_component_error_suffix");
    emitter.instruction(&format!("mov rsi, {}", COMPONENT_ERROR_SUFFIX.len())); // load the fixed diagnostic suffix length
    emitter.instruction("call __rt_concat");                                    // append the trailing ` given` text
    emitter.instruction("call __rt_str_persist");                               // give the exception object owned message storage
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve owned message pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // preserve owned message length
    throwable_storage::emit_allocate(emitter);
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_value_error_class_id", 0);
    elephc_memoir::values::object_storage::emit_store_class_id(emitter, "r10", "rax");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload owned diagnostic message pointer
    abi::emit_store_to_address(emitter, "r10", "rax", throwable_storage::ThrowableField::MessagePointer.offset());
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload diagnostic message byte length
    abi::emit_store_to_address(emitter, "r10", "rax", throwable_storage::ThrowableField::MessageLength.offset());
    throwable_storage::emit_default_code(emitter, "rax");
    throwable_storage::emit_empty_previous(emitter, "rax");
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, "rax");
    emitter.instruction("mov rsp, rbp");                                        // release the helper frame before unwinding
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_throw_current");                              // enter the catchable exception path without returning
}
