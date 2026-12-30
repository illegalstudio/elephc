//! Purpose:
//! Owns emitted raw-pointer access, validation and exact byte-copy helpers.
//!
//! Called from:
//! - Compiler EIR pointer builtin lowering.
//! - Compiler runtime orchestration through thin compatibility re-exports.
//!
//! Key details:
//! - The compiler validates PHP types and selects an operation.
//! - Memoir alone emits instructions that dereference raw addresses.
//! - String reads allocate Memoir-owned payloads and copy the requested bytes exactly.

use crate::{Arch, Emitter, RawFloatWidth, RawIntegerWidth, abi};

const PTR_READ_STRING_NEG_LEN_MSG_LEN: usize =
    "Fatal error: ptr_read_string() length must be non-negative\n".len();

/// Emits one integer load through the canonical integer result pointer.
pub fn emit_integer_load(emitter: &mut impl Emitter, width: RawIntegerWidth) {
    match (emitter.arch(), width) {
        (Arch::AArch64, RawIntegerWidth::Byte) => {
            emitter.instruction("ldrb w0, [x0]");
        }
        (Arch::AArch64, RawIntegerWidth::Half) => {
            emitter.instruction("ldrh w0, [x0]");
        }
        (Arch::AArch64, RawIntegerWidth::Word32) => {
            emitter.instruction("ldr w0, [x0]");
        }
        (Arch::AArch64, RawIntegerWidth::Word64) => {
            emitter.instruction("ldr x0, [x0]");
        }
        (Arch::X86_64, RawIntegerWidth::Byte) => {
            emitter.instruction("movzx eax, BYTE PTR [rax]");
        }
        (Arch::X86_64, RawIntegerWidth::Half) => {
            emitter.instruction("movzx eax, WORD PTR [rax]");
        }
        (Arch::X86_64, RawIntegerWidth::Word32) => {
            emitter.instruction("mov eax, DWORD PTR [rax]");
        }
        (Arch::X86_64, RawIntegerWidth::Word64) => {
            emitter.instruction("mov rax, QWORD PTR [rax]");
        }
    }
}

/// Emits one integer store after the compiler pushed its validated destination pointer.
pub fn emit_integer_store(emitter: &mut impl Emitter, width: RawIntegerWidth) {
    match (emitter.arch(), width) {
        (Arch::AArch64, RawIntegerWidth::Byte) => {
            emitter.instruction("mov w10, w0");
            abi::emit_pop_reg(emitter, "x0");
            emitter.instruction("strb w10, [x0]");
        }
        (Arch::AArch64, RawIntegerWidth::Half) => {
            emitter.instruction("mov w10, w0");
            abi::emit_pop_reg(emitter, "x0");
            emitter.instruction("strh w10, [x0]");
        }
        (Arch::AArch64, RawIntegerWidth::Word32) => {
            emitter.instruction("mov w10, w0");
            abi::emit_pop_reg(emitter, "x0");
            emitter.instruction("str w10, [x0]");
        }
        (Arch::AArch64, RawIntegerWidth::Word64) => {
            emitter.instruction("mov x10, x0");
            abi::emit_pop_reg(emitter, "x0");
            emitter.instruction("str x10, [x0]");
        }
        (Arch::X86_64, RawIntegerWidth::Byte) => {
            emitter.instruction("mov cl, al");
            abi::emit_pop_reg(emitter, "rax");
            emitter.instruction("mov BYTE PTR [rax], cl");
        }
        (Arch::X86_64, RawIntegerWidth::Half) => {
            emitter.instruction("mov cx, ax");
            abi::emit_pop_reg(emitter, "rax");
            emitter.instruction("mov WORD PTR [rax], cx");
        }
        (Arch::X86_64, RawIntegerWidth::Word32) => {
            emitter.instruction("mov ecx, eax");
            abi::emit_pop_reg(emitter, "rax");
            emitter.instruction("mov DWORD PTR [rax], ecx");
        }
        (Arch::X86_64, RawIntegerWidth::Word64) => {
            emitter.instruction("mov rcx, rax");
            abi::emit_pop_reg(emitter, "rax");
            emitter.instruction("mov QWORD PTR [rax], rcx");
        }
    }
}

/// Emits one floating-point load and widens a single to the PHP double result shape.
pub fn emit_float_load(emitter: &mut impl Emitter, width: RawFloatWidth) {
    match (emitter.arch(), width) {
        (Arch::AArch64, RawFloatWidth::Single) => {
            emitter.instruction("ldr s0, [x0]");
            emitter.instruction("fcvt d0, s0");
        }
        (Arch::AArch64, RawFloatWidth::Double) => {
            emitter.instruction("ldr d0, [x0]");
        }
        (Arch::X86_64, RawFloatWidth::Single) => {
            emitter.instruction("movss xmm0, DWORD PTR [rax]");
            emitter.instruction("cvtss2sd xmm0, xmm0");
        }
        (Arch::X86_64, RawFloatWidth::Double) => {
            emitter.instruction("movsd xmm0, QWORD PTR [rax]");
        }
    }
}

/// Emits one floating-point store after the compiler pushed its validated destination pointer.
pub fn emit_float_store(emitter: &mut impl Emitter, width: RawFloatWidth) {
    match (emitter.arch(), width) {
        (Arch::AArch64, RawFloatWidth::Single) => {
            emitter.instruction("fcvt s0, d0");
            abi::emit_pop_reg(emitter, "x0");
            emitter.instruction("str s0, [x0]");
        }
        (Arch::AArch64, RawFloatWidth::Double) => {
            abi::emit_pop_reg(emitter, "x0");
            emitter.instruction("str d0, [x0]");
        }
        (Arch::X86_64, RawFloatWidth::Single) => {
            emitter.instruction("cvtsd2ss xmm0, xmm0");
            abi::emit_pop_reg(emitter, "rax");
            emitter.instruction("movss DWORD PTR [rax], xmm0");
        }
        (Arch::X86_64, RawFloatWidth::Double) => {
            abi::emit_pop_reg(emitter, "rax");
            emitter.instruction("movsd QWORD PTR [rax], xmm0");
        }
    }
}

/// Emits the runtime null-pointer guard used before every generated dereference.
pub fn emit_ptr_check_nonnull(emitter: &mut impl Emitter) {
    emitter.blank();
    if emitter.arch() == Arch::AArch64 {
        emitter.raw("    .p2align 2");
    }
    emitter.comment("--- runtime: ptr_check_nonnull ---");
    emitter.label_global("__rt_ptr_check_nonnull");
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #0");
            emitter.instruction("b.ne __rt_ptr_check_nonnull_ok");
            if emitter.phpext_output() {
                abi::emit_cdylib_exit_escape(emitter);
            }
            emitter.instruction("mov x0, #2");
            abi::emit_symbol_address(emitter, "x1", "_ptr_null_err_msg");
            emitter.instruction("mov x2, #38");
            emitter.syscall(4);
            abi::emit_cdylib_exit_escape(emitter);
            emitter.instruction("mov x0, #1");
            emitter.syscall(1);
            emitter.label("__rt_ptr_check_nonnull_ok");
            emitter.instruction("ret");
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");
            emitter.instruction("jnz __rt_ptr_check_nonnull_ok");
            if emitter.phpext_output() {
                abi::emit_cdylib_exit_escape(emitter);
            }
            emitter.instruction("mov edi, 2");
            abi::emit_symbol_address(emitter, "rsi", "_ptr_null_err_msg");
            emitter.instruction("mov edx, 38");
            emitter.instruction("mov eax, 1");
            emitter.instruction("syscall");
            abi::emit_cdylib_exit_escape(emitter);
            emitter.instruction("mov edi, 1");
            emitter.instruction("mov eax, 231");
            emitter.instruction("syscall");
            emitter.label("__rt_ptr_check_nonnull_ok");
            emitter.instruction("ret");
        }
    }
}

/// Emits the runtime helper that copies raw bytes into a fresh owned PHP string payload.
pub fn emit_ptr_read_string(emitter: &mut impl Emitter) {
    emitter.blank();
    if emitter.arch() == Arch::AArch64 {
        emitter.raw("    .p2align 2");
    }
    emitter.comment("--- runtime: ptr_read_string ---");
    emitter.label_global("__rt_ptr_read_string");
    match emitter.arch() {
        Arch::AArch64 => emit_ptr_read_string_aarch64(emitter),
        Arch::X86_64 => emit_ptr_read_string_x86_64(emitter),
    }
}

/// Emits the aarch64 raw-byte read, owned allocation and negative-length diagnostic.
fn emit_ptr_read_string_aarch64(emitter: &mut impl Emitter) {
    emitter.instruction("cmp x1, #0");
    emitter.instruction("b.lt __rt_ptr_read_string_neg_len");
    emitter.instruction("cbz x1, __rt_ptr_read_string_empty");
    emitter.instruction("sub sp, sp, #32");
    emitter.instruction("stp x29, x30, [sp, #16]");
    emitter.instruction("add x29, sp, #16");
    emitter.instruction("str x0, [sp, #0]");
    emitter.instruction("str x1, [sp, #8]");
    super::c_strings::emit_copy_raw_bytes_aarch64(emitter);
    emitter.instruction("ldp x29, x30, [sp, #16]");
    emitter.instruction("add sp, sp, #32");
    emitter.instruction("ret");
    emitter.label("__rt_ptr_read_string_empty");
    emitter.instruction("mov x1, #0");
    emitter.instruction("mov x2, #0");
    emitter.instruction("ret");
    emitter.label("__rt_ptr_read_string_neg_len");
    emitter.instruction("mov x0, #2");
    abi::emit_symbol_address(emitter, "x1", "_ptr_read_string_len_err_msg");
    emitter.instruction(&format!("mov x2, #{}", PTR_READ_STRING_NEG_LEN_MSG_LEN));
    emitter.syscall(4);
    emitter.instruction("mov x0, #1");
    emitter.syscall(1);
}

/// Emits the x86_64 raw-byte read, owned allocation and negative-length diagnostic.
fn emit_ptr_read_string_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction("cmp rdx, 0");
    emitter.instruction("jl __rt_ptr_read_string_neg_len_x86");
    emitter.instruction("test rdx, rdx");
    emitter.instruction("jz __rt_ptr_read_string_empty_x86");
    emitter.instruction("push rbp");
    emitter.instruction("mov rbp, rsp");
    emitter.instruction("sub rsp, 16");
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");
    super::c_strings::emit_copy_raw_bytes_x86_64(emitter);
    emitter.instruction("add rsp, 16");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");
    emitter.label("__rt_ptr_read_string_empty_x86");
    emitter.instruction("xor eax, eax");
    emitter.instruction("xor edx, edx");
    emitter.instruction("ret");
    emitter.label("__rt_ptr_read_string_neg_len_x86");
    emitter.instruction("mov edi, 2");
    abi::emit_symbol_address(emitter, "rsi", "_ptr_read_string_len_err_msg");
    emitter.instruction(&format!("mov edx, {}", PTR_READ_STRING_NEG_LEN_MSG_LEN));
    emitter.instruction("mov eax, 1");
    emitter.instruction("syscall");
    emitter.instruction("mov edi, 1");
    emitter.instruction("mov eax, 231");
    emitter.instruction("syscall");
}

/// Emits the runtime helper that copies borrowed PHP string bytes into raw memory.
pub fn emit_ptr_write_string(emitter: &mut impl Emitter) {
    emitter.blank();
    if emitter.arch() == Arch::AArch64 {
        emitter.raw("    .p2align 2");
    }
    emitter.comment("--- runtime: ptr_write_string ---");
    emitter.label_global("__rt_ptr_write_string");
    match emitter.arch() {
        Arch::AArch64 => emit_ptr_write_string_aarch64(emitter),
        Arch::X86_64 => emit_ptr_write_string_x86_64(emitter),
    }
}

/// Emits the aarch64 exact borrowed-byte copy into raw memory.
fn emit_ptr_write_string_aarch64(emitter: &mut impl Emitter) {
    emitter.instruction("mov x9, x0");
    emitter.instruction("mov x10, x1");
    emitter.instruction("mov x11, x2");
    emitter.instruction("mov x12, x2");
    emitter.label("__rt_ptr_write_string_loop");
    emitter.instruction("cbz x11, __rt_ptr_write_string_done");
    emitter.instruction("ldrb w13, [x10], #1");
    emitter.instruction("strb w13, [x9], #1");
    emitter.instruction("sub x11, x11, #1");
    emitter.instruction("b __rt_ptr_write_string_loop");
    emitter.label("__rt_ptr_write_string_done");
    emitter.instruction("mov x0, x12");
    emitter.instruction("ret");
}

/// Emits the x86_64 exact borrowed-byte copy into raw memory.
fn emit_ptr_write_string_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction("mov r8, rdi");
    emitter.instruction("mov r9, rax");
    emitter.instruction("mov rcx, rdx");
    emitter.instruction("mov r10, rdx");
    emitter.label("__rt_ptr_write_string_loop_x86");
    emitter.instruction("test rcx, rcx");
    emitter.instruction("jz __rt_ptr_write_string_done_x86");
    emitter.instruction("mov r11b, BYTE PTR [r9]");
    emitter.instruction("mov BYTE PTR [r8], r11b");
    emitter.instruction("add r9, 1");
    emitter.instruction("add r8, 1");
    emitter.instruction("sub rcx, 1");
    emitter.instruction("jmp __rt_ptr_write_string_loop_x86");
    emitter.label("__rt_ptr_write_string_done_x86");
    emitter.instruction("mov rax, r10");
    emitter.instruction("ret");
}
