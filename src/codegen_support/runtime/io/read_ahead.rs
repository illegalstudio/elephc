//! Purpose: expose Memoir read-ahead helpers to stream emitters.
//! Called from: buffered stream operations and runtime initialization.
//! Key details: descriptor storage and cursor layout belong to Memoir.

pub(crate) use elephc_memoir::buffers::read_ahead::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::{emit::Emitter, platform::Arch};
    use crate::codegen_support::platform::{Platform, Target};

    /// Returns every read-ahead helper emitted for `target` as one assembly listing.
    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        emit_read_ahead(&mut emitter);
        emitter.output()
    }

    /// Verifies each supported target emits the full read-ahead helper set, with refills
    /// reading through `__rt_fread_direct` rather than the `__rt_fread` dispatch.
    #[test]
    fn every_target_emits_the_read_ahead_helpers() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::parse("ios-arm64").unwrap(),
            Target::parse("ios-sim-arm64").unwrap(),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            for helper in [
                "__rt_ra_active",
                "__rt_ra_take",
                "__rt_ra_fill",
                "__rt_ra_read_into",
                "__rt_ra_fread",
                "__rt_ra_lseek",
                "__rt_ra_before_write",
                "__rt_ra_tell_adjust",
                "__rt_ra_release",
                "__rt_ra_retire_fd",
                "__rt_ra_release_all",
            ] {
                assert!(asm.contains(&format!("{helper}:")), "{target:?} must define {helper}");
            }
            assert!(asm.contains("__rt_fread_direct"), "{target:?}: refills must bypass the fread dispatch");
        }
    }
}
