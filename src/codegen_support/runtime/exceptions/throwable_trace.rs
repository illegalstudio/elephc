//! Purpose:
//! Connects the runtime to Memoir’s Throwable trace capture and rendering.
//!
//! Called from:
//! - Runtime exception helper emission.
//!
//! Key details:
//! - Assembly tests pin register and process state preservation independently of the emitter.

pub use elephc_memoir::values::throwable_trace::emit_throwable_trace;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::{emit::Emitter, platform::{Arch, Target}};

    /// Process globals the capture borrows, with the frame slot that keeps the caller's value.
    const STATE: [(&str, usize); 7] = [
        ("_print_r_ptr", 40),
        ("_print_r_cap", 48),
        ("_print_r_off", 56),
        ("_print_r_mode", 64),
        ("_concat_off", 72),
        ("_rt_fatal_route", 80),
        ("_gc_release_suppressed", 88),
    ];
    /// First frame slot of the callee-saved register area.
    const SAVED_REGISTERS: usize = 96;
    /// Frame size covering every slot above on both architectures.
    const FRAME: usize = 256;

    /// Returns every callee-saved register a frame reader may overwrite.
    fn callee_saved(emitter: &Emitter) -> &'static [&'static str] {
        match emitter.target.arch {
            Arch::AArch64 => &[
                "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27", "x28", "d8", "d9",
                "d10", "d11", "d12", "d13", "d14", "d15",
            ],
            Arch::X86_64 => &["rbx", "r12", "r13", "r14", "r15"],
        }
    }

    const TARGETS: [&str; 5] =
        ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

    /// Renders the module for one target, optionally with PIC data references.
    fn render(name: &str, pic: bool) -> String {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        emitter.pic_data_refs = pic;
        emit_throwable_trace(&mut emitter);
        emitter.output()
    }

    /// Returns one global helper's body.
    fn body<'a>(assembly: &'a str, symbol: &str) -> &'a str {
        let start = assembly.find(&format!("\n{symbol}:\n")).unwrap_or_else(|| panic!("{symbol}"));
        let rest = &assembly[start + 1..];
        &rest[..rest.find("--- runtime:").unwrap_or(rest.len())]
    }

    /// Every supported target exports the capture, the readers, the release and the renderer.
    #[test]
    fn throwable_trace_helpers_exist_on_every_target() {
        for name in TARGETS {
            for pic in [false, true] {
                let assembly = render(name, pic);
                for symbol in [
                    "__rt_throwable_word_address",
                    "__rt_throwable_trace_cell",
                    "__rt_throwable_capture_trace",
                    "__rt_throwable_trace_borrowed",
                    "__rt_throwable_get_trace_string",
                    "__rt_throwable_release_trace",
                    "__rt_throwable_to_string",
                ] {
                    assert!(assembly.contains(&format!(".globl {symbol}\n")), "{name}: {symbol}");
                }
            }
        }
    }

    /// The class id survives the symbol loads that precede its two uses: AArch64 loads go through
    /// `x9`, so an id kept there turned every lookup into "no metadata".
    #[test]
    fn word_lookup_keeps_the_class_id_clear_of_symbol_scratch() {
        for name in TARGETS {
            let assembly = render(name, false);
            let lookup = body(&assembly, "__rt_throwable_word_address");
            let (load, id) = match Target::parse(name).unwrap().arch {
                Arch::AArch64 => ("ldr x11, [x0]\n", "x11"),
                Arch::X86_64 => ("mov r10, QWORD PTR [rax]\n", "r10"),
            };
            let live = &lookup[lookup.find(load).unwrap() + load.len()..];
            let writes = live.lines().filter(|line| {
                line.trim_start().split_once(' ').is_some_and(|(operation, operands)| {
                    operation != "cmp" && operands.starts_with(&format!("{id},"))
                })
            });
            assert_eq!(writes.count(), 0, "{name}: {id} is overwritten\n{lookup}");
        }
    }

    /// The frame readers clobber callee-saved registers, so the capture restores each of them.
    #[test]
    fn capture_preserves_every_callee_saved_register() {
        for name in TARGETS {
            let assembly = render(name, false);
            let capture = body(&assembly, "__rt_throwable_capture_trace");
            let emitter = Emitter::new(Target::parse(name).unwrap());
            for (index, register) in callee_saved(&emitter).iter().enumerate() {
                let slot = SAVED_REGISTERS + index * 8;
                assert!(slot <= FRAME - 16, "{name}: {register} is outside the frame");
                let (save, restore) = match emitter.target.arch {
                    Arch::AArch64 => (
                        format!("stur {register}, [x29, #-{slot}]"),
                        format!("ldur {register}, [x29, #-{slot}]"),
                    ),
                    Arch::X86_64 => (
                        format!("mov QWORD PTR [rbp - {slot}], {register}"),
                        format!("mov {register}, QWORD PTR [rbp - {slot}]"),
                    ),
                };
                let walk = capture.find("__rt_uncaught_write_trace").unwrap();
                assert!(capture.find(&save).unwrap() < walk, "{name}: {register}");
                assert!(capture.rfind(&restore).unwrap() > walk, "{name}: {register}");
            }
        }
    }

    /// Both capture users put the caller's capture, concat, route and collector state back.
    #[test]
    fn capture_state_is_parked_and_restored() {
        for name in TARGETS {
            let assembly = render(name, false);
            for symbol in ["__rt_throwable_capture_trace", "__rt_throwable_to_string"] {
                let helper = body(&assembly, symbol);
                let finish = helper.rfind("__rt_pr_finish").unwrap();
                for (state, _) in STATE {
                    assert!(helper.find(state).unwrap() < finish, "{name}: {symbol} parks {state}");
                    assert!(helper[finish..].contains(state), "{name}: {symbol} restores {state}");
                }
            }
        }
    }
}
