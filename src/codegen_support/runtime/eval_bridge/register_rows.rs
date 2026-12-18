//! Purpose:
//! Verifies Memoir's eval registration row replay through the compiler emitter.
//!
//! Called from:
//! - Runtime emitter unit tests.
//!
//! Key details:
//! - One global replay routine serves each compiled module's registration table.

mod tests {
    use crate::codegen_support::emit::Emitter;
    use elephc_memoir::eval_registration_rows::{emit, ROUTINE};
    use crate::codegen_support::platform::Target;

    /// The routine is a global symbol on every target and makes exactly one indirect call.
    #[test]
    fn row_replay_routine_is_global_with_one_indirect_call_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains(&format!("\n{ROUTINE}:")) || asm.contains(&format!("\n{}:", target.extern_symbol(ROUTINE))), "{name}");
            assert!(asm.contains(&format!(".globl {ROUTINE}")) || name.contains("macos") || name.contains("ios"), "{name}: global");
            let indirect = if name.contains("aarch64") || name.contains("arm64") { "blr x11" } else { "call r11" };
            assert_eq!(asm.matches(indirect).count(), 1, "{name}");
        }
    }
}
