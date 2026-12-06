//! Purpose:
//! Collects runtime emitters for the compiler pointer extension.
//! The module owns re-export wiring for pointer formatting, null checks, and C-string conversion helpers.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` during the pointer runtime section.
//!
//! Key details:
//! - Pointer helpers must keep null checks and C-string conversions aligned with the pointer extension ABI.

mod cstr_to_str;
mod ptoa;
mod ptr_check_nonnull;
mod ptr_read_string;
mod ptr_write_string;
mod str_to_cstr;

pub(crate) use cstr_to_str::emit_cstr_to_str;
pub(crate) use ptoa::emit_ptoa;
pub(crate) use ptr_check_nonnull::emit_ptr_check_nonnull;
pub(crate) use ptr_read_string::emit_ptr_read_string;
pub(crate) use ptr_write_string::emit_ptr_write_string;
pub(crate) use str_to_cstr::emit_str_to_cstr;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::{emit::Emitter, platform::Target};
    use elephc_memoir::{RawFloatWidth, RawIntegerWidth};

    /// Memoir emits every raw-pointer access family for every supported target architecture.
    #[test]
    fn memoir_raw_pointer_emitters_cover_every_supported_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            elephc_memoir::interop::raw_pointers::emit_integer_load(
                &mut emitter,
                RawIntegerWidth::Byte,
            );
            elephc_memoir::interop::raw_pointers::emit_integer_store(
                &mut emitter,
                RawIntegerWidth::Word64,
            );
            elephc_memoir::interop::raw_pointers::emit_float_load(
                &mut emitter,
                RawFloatWidth::Single,
            );
            elephc_memoir::interop::raw_pointers::emit_float_store(
                &mut emitter,
                RawFloatWidth::Double,
            );
            emit_ptr_check_nonnull(&mut emitter);
            emit_ptr_read_string(&mut emitter);
            emit_ptr_write_string(&mut emitter);
            let assembly = emitter.output();
            if name == "linux-x86_64" {
                assert!(assembly.contains("movzx eax, BYTE PTR [rax]"), "{name}");
                assert!(assembly.contains("mov QWORD PTR [rax], rcx"), "{name}");
                assert!(assembly.contains("cvtss2sd xmm0, xmm0"), "{name}");
                assert!(assembly.contains("movsd QWORD PTR [rax], xmm0"), "{name}");
                assert!(assembly.contains("__rt_ptr_write_string_loop_x86"), "{name}");
            } else {
                assert!(assembly.contains("ldrb w0, [x0]"), "{name}");
                assert!(assembly.contains("str x10, [x0]"), "{name}");
                assert!(assembly.contains("fcvt d0, s0"), "{name}");
                assert!(assembly.contains("str d0, [x0]"), "{name}");
                assert!(assembly.contains("__rt_ptr_write_string_loop"), "{name}");
            }
            assert!(assembly.contains("__rt_ptr_check_nonnull"), "{name}");
            assert!(assembly.contains("__rt_ptr_read_string"), "{name}");
            assert!(assembly.contains("__rt_ptr_write_string"), "{name}");
        }
    }
}
