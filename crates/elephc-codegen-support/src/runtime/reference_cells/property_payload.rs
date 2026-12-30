//! Purpose:
//! Resolves native property descriptors to payload slots and initialization markers.
//!
//! Called from:
//! - Serialization, value renderers and object-to-array projection emitters.
//!
//! Key details:
//! - Row flags describe physical indirection independently of the logical value tag.
//! - Reference cells carry their uninitialized sentinel in the low word.

use crate::{emit::Emitter, platform::Arch};
use crate::sentinels::SERPROP_REFERENCE_PROPERTY_FLAG;

/// Follows a flagged native cell and reads its marker without calling or acquiring owners.
pub fn resolve(
    emitter: &mut Emitter, address: &str, tag: &str, marker: &str, prefix: &str,
) {
    let reference = format!("{prefix}_reference");
    let done = format!("{prefix}_resolved");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("tst {tag}, #{SERPROP_REFERENCE_PROPERTY_FLAG}")); // distinguish a cell pointer from an inline value
            emitter.instruction(&format!("b.ne {reference}"));                  // indirect cells use their low-word sentinel
            emitter.instruction(&format!("ldr {marker}, [{address}, #8]"));     // inline slots carry their initialization marker in the high word
            emitter.instruction(&format!("b {done}"));                          // preserve the inline payload address
            emitter.label(&reference);
            emitter.instruction(&format!("ldr {address}, [{address}]"));        // follow the object's native reference-cell pointer
            emitter.instruction(&format!("ldr {marker}, [{address}]"));         // the low word is either the value or the uninitialized sentinel
            super::resolve_scalar_property(emitter, address, tag, marker, prefix);
            emitter.label(&done);
            emitter.instruction(&format!("and {tag}, {tag}, #255"));            // keep storage flags out of value dispatch
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {tag}, {SERPROP_REFERENCE_PROPERTY_FLAG}")); // distinguish a cell pointer from an inline value
            emitter.instruction(&format!("jnz {reference}"));                   // indirect cells use their low-word sentinel
            emitter.instruction(&format!("mov {marker}, QWORD PTR [{address} + 8]")); // inline slots carry their initialization marker in the high word
            emitter.instruction(&format!("jmp {done}"));                        // preserve the inline payload address
            emitter.label(&reference);
            emitter.instruction(&format!("mov {address}, QWORD PTR [{address}]")); // follow the object's native reference-cell pointer
            emitter.instruction(&format!("mov {marker}, QWORD PTR [{address}]")); // the low word is either the value or the uninitialized sentinel
            super::resolve_scalar_property(emitter, address, tag, marker, prefix);
            emitter.label(&done);
            emitter.instruction(&format!("and {tag}, 255"));                    // keep storage flags out of value dispatch
        }
    }
}


