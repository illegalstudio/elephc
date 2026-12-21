//! Purpose: specialize the portable assembler for the compiler emitter.
//! Called from: portable runtime helpers.
//! Key details: compiler and memory operations share registers and local labels.

use crate::codegen_support::emit::Emitter;
pub(crate) use elephc_memoir::portable::Cond;
pub(crate) type Asm<'a> = elephc_memoir::portable::Asm<'a, Emitter>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies one operation of each kind emits the matching instruction on both targets.
    #[test]
    fn operations_emit_equivalent_instructions_on_both_targets() {
        for (name, expected) in [
            ("macos-aarch64", ["ldrb w10, [x9, x11]", "rev w10, w10", "b.hs demo_end", "udiv x17, x10, x16"]),
            ("linux-x86_64", ["movzx r9d, BYTE PTR [r8 + r10]", "bswap r9d", "jae demo_end", "div rcx"]),
        ] {
            let mut emitter = Emitter::new(Target::parse(name).expect("supported target"));
            let mut asm = Asm::new(&mut emitter, "demo");
            let [base, value, index, rem, ..] = asm.t;
            asm.ldrb(value, base, index);
            asm.byte_swap(value, 4);
            asm.br(Cond::Hs, value, index, "end");
            asm.divmod10(value, rem);
            asm.label("end");
            let assembly = emitter.output();
            for instruction in expected {
                assert!(assembly.contains(instruction), "{name}: {instruction}\n{assembly}");
            }
        }
    }
}
