//! Purpose:
//! Owns the assembly text builder and target-aware syntax helpers used by all emitters.
//! Centralizes labels, directives, relocation forms, comments, and raw text output.
//!
//! Called from:
//! - `crate::codegen` and all shared `crate::codegen_support::*` emitters.
//!
//! Key details:
//! - Instruction comments are emitted by callers; this module preserves target syntax and output ordering.

use std::collections::HashSet;
use std::fmt::Write;

use elephc_core::linux_transform::{map_syscall, needs_at_fdcwd};
use elephc_core::platform::{Arch, Platform, Target};

mod row_capture;
pub use row_capture::{EVAL_REGISTER_ROWS_ROUTINE, EVAL_REGISTER_ROW_WORDS};

/// Returns how many stack-passed argument words a Rust-called x86_64 export takes, or `None`
/// when the label is not called from Rust and keeps the emitter's own register convention.
///
/// Every `__elephc_eval_*` global is declared in the eval bridge's `extern "C"` blocks
/// (`crates/elephc-magician/src/runtime_hooks/externs.rs`). The callable invokers already save
/// every callee-saved register they use (`codegen::runtime_callable_invoker`). The stack word
/// counts are the integer parameters past the sixth; a test checks them against the externs.
///
/// `name` is the TARGET-MANGLED symbol `label_c_global` emits, not the Rust-side name: Mach-O
/// prefixes an external symbol with `_`, so the same export arrives here as
/// `___elephc_eval_*`. Stripping the target's own prefix keeps the family match below
/// platform-independent — matching the raw name would silently skip the shim on macOS.
fn rust_called_export_stack_words(target: Target, name: &str) -> Option<usize> {
    let name = unmangled(target, name);
    if !name.starts_with("__elephc_eval_") || name.starts_with("__elephc_eval_callable_invoker_") {
        return None;
    }
    Some(match name {
        "__elephc_eval_value_method_call" | "__elephc_eval_value_static_property_set" => 1,
        "__elephc_eval_value_static_method_call" => 2,
        "__elephc_eval_reflection_owner_new" => 11,
        _ => 0,
    })
}

/// Strips the target's external-symbol prefix (`_` on Mach-O) from a mangled label.
fn unmangled(target: Target, name: &str) -> &str {
    let extern_prefix = target.extern_symbol("");
    name.strip_prefix(extern_prefix.as_str()).unwrap_or(name)
}

/// Returns whether a mangled label belongs to the eval bridge's `__elephc_eval_*` family.
///
/// `label_global` owns the register convention of that whole family: it shims the Rust-called
/// entries and deliberately leaves the callable invokers, which save what they use, alone.
fn is_eval_bridge_name(target: Target, name: &str) -> bool {
    unmangled(target, name).starts_with("__elephc_eval_")
}

/// Assembly emitter.
pub struct Emitter {
    buf: String,
    pub target: Target,
    pub platform: Platform,
    /// When `true`, the `emit_*_symbol_*` helpers in `codegen::abi::symbols`
    /// route global-symbol references through the GOT (`@GOTPCREL` on x86_64,
    /// `:got:` + `:got_lo12:` on AArch64) instead of using direct PC-relative
    /// addressing. Required for shared-library output, where the loader cannot
    /// resolve cross-object `R_X86_64_PC32` relocations at dlopen time.
    pub pic_data_refs: bool,
    /// Capacity of the shared `_concat_buf` result arena in bytes. The default
    /// matches the historical 64 KiB scratch buffer; runtime generation raises
    /// it to the program's configured heap budget so string producers can use
    /// the same memory ceiling as PHP instead of an artificial 64 KiB cap.
    pub concat_capacity: usize,
    /// When `true`, user frames publish exceptional cleanup activations and
    /// process-fatal runtime paths may unwind through the cdylib host boundary.
    /// This is deliberately independent from position-independent addressing:
    /// PIC is a relocation choice, while boundary recovery is an ABI contract.
    pub cdylib_boundary: bool,
    /// Routes final output to a malloc-only producer callback, never to the host stdout fd.
    pub phpext_output: bool,
    /// When `true`, macOS runtime emission is prepared for per-symbol dead
    /// stripping: `label()` records each internal label name in
    /// `internal_labels` so the final assembly can rename them to Mach-O
    /// assembler-local (`L`-prefixed) labels. Under the `.subsections_via_symbols`
    /// footer that keeps each `__rt_*` helper a single atom (local labels never
    /// start an atom) while remaining valid conditional-branch targets on every
    /// toolchain, so the linker's `-dead_strip` drops whole unreferenced helpers.
    /// Only set for the macOS executable runtime object; Linux uses per-section
    /// `--gc-sections` and cdylibs never dead-strip.
    pub dead_strip: bool,
    /// The platform-mangled symbol of the hosted-extension shutdown routine, when this module
    /// hosts PHP extensions. Every process-exit sequence calls it after flushing output, which
    /// is where php-src runs request shutdown (RSHUTDOWN) and then module shutdown (MSHUTDOWN).
    pub exit_hook: Option<String>,
    /// Names of internal (`label()`) labels recorded while `dead_strip` is set,
    /// used by `localize_internal_labels` to rewrite them `L`-prefixed.
    internal_labels: HashSet<String>,
    /// Whole functions emitted while another was being written, appended after every other
    /// line of text by [`Self::output`]. See [`Self::begin_out_of_line`].
    out_of_line: String,
    /// Active eval-inventory register-call capture, see [`row_capture`].
    row_capture: Option<row_capture::RowCapture>,
}

/// The caller's text, held aside while an out-of-line function is written.
///
/// Returned by [`Emitter::begin_out_of_line`] and consumed by [`Emitter::end_out_of_line`]. It
/// owns everything the caller had emitted so far, so dropping it without closing the scope would
/// lose that text rather than misplace it — hence `must_use`.
#[must_use = "an out-of-line function must be closed with `end_out_of_line`, or its caller's text is lost"]
pub struct OutOfLine {
    caller: String,
}

impl Emitter {
    /// Creates an emitter for the specified target platform.
    pub fn new(target: Target) -> Self {
        Self {
            buf: String::with_capacity(4096),
            target,
            platform: target.platform,
            pic_data_refs: false,
            concat_capacity: 65_536,
            cdylib_boundary: false,
            phpext_output: false,
            dead_strip: false,
            exit_hook: None,
            internal_labels: HashSet::new(),
            out_of_line: String::new(),
            row_capture: None,
        }
    }

    /// Returns a new emitter configured for position-independent data
    /// references. Used by `--emit cdylib` so global symbol accesses survive
    /// dynamic loading as a shared object.
    pub fn new_pic(target: Target) -> Self {
        let mut emitter = Self::new(target);
        emitter.pic_data_refs = true;
        emitter
    }

    /// Returns an emitter configured for the recoverable cdylib ABI.
    pub fn new_cdylib(target: Target) -> Self {
        let mut emitter = Self::new_pic(target);
        emitter.cdylib_boundary = true;
        emitter
    }

    /// Returns a non-PIC emitter configured for the recoverable library ABI.
    ///
    /// Static archives are relocated once by the consuming application's linker,
    /// so they keep direct PC-relative data references while publishing the same
    /// fatal-recovery boundary as a dynamically loaded library.
    pub fn new_staticlib(target: Target) -> Self {
        let mut emitter = Self::new(target);
        emitter.cdylib_boundary = true;
        emitter
    }

    /// Emits a single assembly instruction with standard indentation.
    pub fn instruction(&mut self, instr: &str) {
        let _ = writeln!(self.buf, "    {}", instr);
    }

    /// Emits a local label (name:).
    /// Under macOS per-symbol dead stripping (`dead_strip`), a named identifier
    /// label is recorded so the final assembly can rename it to a Mach-O
    /// assembler-local (`L`-prefixed) label: those never start an atom under
    /// `.subsections_via_symbols` (keeping each helper one strippable unit) yet
    /// stay valid conditional-branch targets on every toolchain — unlike
    /// `.alt_entry`, which older assemblers reject as "external" for conditional
    /// branches. Numeric (`1:`/`2:`) and already-`L` labels are assembler-local
    /// already, so they are left untouched.
    pub fn label(&mut self, name: &str) {
        if self.dead_strip
            && self.platform == Platform::MacOS
            && !name.starts_with('L')
            && !name.bytes().all(|b| b.is_ascii_digit())
        {
            self.internal_labels.insert(name.to_string());
        }
        let before = self.buf.len();
        let _ = writeln!(self.buf, "{}:", name);
        self.row_capture_inert_text(before);
    }

    /// Takes ownership of the recorded internal-label names, clearing the set.
    /// Called once after runtime emission to drive `localize_internal_labels`.
    pub fn take_internal_labels(&mut self) -> HashSet<String> {
        std::mem::take(&mut self.internal_labels)
    }

    /// Emits a label for an internal helper that is reached from *another* helper
    /// via an unconditional `b`/`bl` (never a conditional branch). Under macOS
    /// dead stripping it is marked `.alt_entry`: it stays inside its defining
    /// helper's atom (so that helper is not split and its own conditional
    /// branches remain intra-atom) yet remains a real symbol, so the cross-helper
    /// `b`/`bl` keeps the atom alive under `-dead_strip`. Unlike `label()` it is
    /// NOT recorded for `L`-localization, so the bare name still resolves. Only
    /// valid for `b`/`bl` targets — older assemblers reject conditional branches
    /// to `.alt_entry` labels.
    pub fn label_shared(&mut self, name: &str) {
        if self.dead_strip && self.platform == Platform::MacOS {
            let _ = writeln!(self.buf, ".alt_entry {}", name);
        }
        let _ = writeln!(self.buf, "{}:", name);
    }

    /// Emit a label that is visible across object files (for two-object linking).
    /// On Linux, places each global symbol in its own `.text.<name>` section so
    /// that `--gc-sections` can eliminate unreachable helpers at link time.
    pub fn label_global(&mut self, name: &str) {
        // An assembler-local name cannot be `.globl` ("non-local symbol required"). Catch
        // it here with the offending label instead of an assembler error thousands of
        // lines into the stream — entry points must mint via `next_global_label()`.
        debug_assert!(
            !name.starts_with(self.platform.local_label_prefix()),
            "label_global on assembler-local name {name}"
        );
        if self.platform == Platform::Linux {
            let _ = writeln!(self.buf, ".section .text.{},\"ax\",@progbits", name);
            let _ = writeln!(self.buf, ".globl {}", name);
            let _ = writeln!(self.buf, ".type {}, %function", name);
            let _ = writeln!(self.buf, "{}:", name);
        } else {
            let _ = writeln!(self.buf, ".globl {}", name);
            let _ = writeln!(self.buf, "{}:", name);
        }
        // SysV only. Win64 passes the first four integer arguments in
        // rcx/rdx/r8/r9, reserves 32 bytes of shadow space and makes rdi/rsi
        // caller-saved, so a shim built for SysV would corrupt the call rather
        // than fix it. Windows has no working backend yet; this gate keeps the
        // shim from silently becoming wrong when one lands.
        if self.target.arch == Arch::X86_64 && self.platform.uses_sysv_abi() {
            if let Some(stack_words) = rust_called_export_stack_words(self.target, name) {
                self.emit_sysv_callee_saved_shim(name, stack_words);
            }
        }
    }

    /// Makes a Rust-called export preserve rbx and r12-r15, which SysV requires of it.
    ///
    /// The x86_64 runtime and lowering use r12-r15 as scratch without saving them, and the
    /// register allocator only parks values in rbx (`ir_passes::regalloc::callee_int_pool`).
    /// That convention holds between emitted functions, but the eval bridge calls these
    /// exports from Rust, which keeps its own values in those registers across the call once
    /// optimized: `new SplFixedArray()` in eval came back with the bridge's r12 overwritten
    /// by `__rt_spl_fixed_new`'s loop counter. The shim saves the registers, copies the
    /// stack-passed arguments so the body sees the standard layout, and calls the body,
    /// which follows the export label.
    ///
    /// The body label is assembler-local (`.L` on ELF, `L` on Mach-O), so no exported or
    /// runtime symbol can collide with it: a plain `foo_sysv_body` clashed with a library
    /// export of that name. The SysV alignment audit keeps `.L` labels and walks the body as
    /// an entry reached by `call`, at the standard offset.
    fn emit_sysv_callee_saved_shim(&mut self, name: &str, stack_words: usize) {
        let body = format!("{}{}_sysv_body", self.platform.local_label_prefix(), name);
        self.emit_sysv_callee_saved_call(&body, stack_words);
        let _ = writeln!(self.buf, "{}:", body);
    }

    /// Emits a global entry that a foreign C host calls, preserving rbx and r12-r15 on SysV.
    ///
    /// The `--emit cdylib` / `--emit staticlib` export wrappers and lifecycle entries reach
    /// runtime helpers that use r12-r15 as scratch (`__rt_fread` through a stream filter, for
    /// one), so a C host got r13-r15 back clobbered. On x86_64 SysV this emits the same shim
    /// as [`Self::sysv_callee_saved_entry`] in front of the body that follows: every `ret` of
    /// the body, including those reached after a `_longjmp` landing, returns into the shim,
    /// which restores the host's registers. `stack_words` is how many 8-byte arguments the
    /// host passed on the stack. Other targets get the plain global label: AArch64 entries
    /// rely on every frame saving the x19-x28 it uses.
    ///
    /// The `__elephc_eval_*` family is left to `label_global`, which already shims its
    /// Rust-called entries (a second shim would define the body label twice) and leaves the
    /// self-saving callable invokers alone. Library exports cannot take that name: `exports`
    /// rejects the reserved prefixes.
    pub fn label_global_c_entry(&mut self, name: &str, stack_words: usize) {
        self.label_global(name);
        if self.target.arch != Arch::X86_64 || !self.platform.uses_sysv_abi() {
            return;
        }
        if is_eval_bridge_name(self.target, name) {
            debug_assert!(
                rust_called_export_stack_words(self.target, name).is_none_or(|words| words == stack_words),
                "{name}: the eval-bridge shim copies a different number of stack words"
            );
            return;
        }
        self.emit_sysv_callee_saved_shim(name, stack_words);
    }

    /// Emits the global `entry`, which Rust calls through a function pointer, running the
    /// argument-less `target` with rbx and r12-r15 preserved for it.
    ///
    /// The `--web` bridge calls the request handler, and in application mode the ready,
    /// request and shutdown callbacks, through function pointers from Rust. Those bodies
    /// follow the emitter's convention, not SysV's: the lowering uses r12-r15 as scratch.
    /// Once the bridge is optimized, its worker loop keeps values in r12-r14 across the
    /// handler call, so the worker died after its first request.
    ///
    /// SysV-only: Win64 passes the first four integer arguments in rcx/rdx/r8/r9, reserves
    /// 32 bytes of shadow space and keeps its state in different registers, so this wrapper
    /// would preserve the wrong ones there.
    pub fn sysv_callee_saved_entry(&mut self, entry: &str, target: &str) {
        debug_assert_eq!(self.target.arch, Arch::X86_64);
        debug_assert!(
            self.platform.uses_sysv_abi(),
            "the SysV callee-saved entry is not defined for {:?}",
            self.platform
        );
        self.label_global(entry);
        self.emit_sysv_callee_saved_call(target, 0);
    }

    /// Saves rbx and r12-r15, calls `target`, restores the registers and returns its result.
    ///
    /// `stack_words` copies that many caller stack arguments below the saved registers so the
    /// body sees them at the offsets its own prologue expects. The `--web` entry passes 0;
    /// the count exists because an export called from Rust with more than six integer
    /// arguments needs the same treatment.
    fn emit_sysv_callee_saved_call(&mut self, target: &str, stack_words: usize) {
        for reg in ["rbx", "r12", "r13", "r14", "r15"] {
            self.instruction(&format!("push {}", reg));                     // save a register Rust may keep a value in across this call
        }
        // The return address and five saves leave rsp 16-byte aligned; pad an odd copy count.
        let padding = if stack_words % 2 == 1 { 8 } else { 0 };
        if padding != 0 {
            self.instruction("sub rsp, 8");                                     // keep rsp 16-byte aligned at the body call
        }
        // Copying the last argument first keeps every source at the same offset from rsp.
        let source = 48 + padding + 8 * stack_words.saturating_sub(1);
        for _ in 0..stack_words {
            self.instruction(&format!("push QWORD PTR [rsp + {}]", source));   // copy a stack-passed argument below the saved registers
        }
        self.instruction(&format!("call {}", target));                          // run the body with the caller's registers saved
        let pushed = 8 * stack_words + padding;
        if pushed != 0 {
            self.instruction(&format!("add rsp, {}", pushed));                  // drop the copied arguments and the padding
        }
        for reg in ["r15", "r14", "r13", "r12", "rbx"] {
            self.instruction(&format!("pop {}", reg));                          // restore the caller's register
        }
        self.instruction("ret");                                                // return the body's rax/rdx/xmm0 result untouched
    }

    /// Starts writing a whole function that is needed WHILE another one is being written.
    ///
    /// Descriptor invokers and PHP-ABI wrappers are discovered mid-body — the first callable that
    /// needs one is where it gets emitted — and they used to be spliced into the caller's text at
    /// that point, behind a jump over them. That puts every later block of the caller as far away
    /// as the thunk is long, and a conditional branch only reaches ±1MB on AArch64: in a program
    /// using `eval`, the callable-argument normalizer carried 464 thunks between its `cmp`/`b.eq`
    /// dispatch and its own arms, ~283k instructions, and `as` refused it with "fixup value out of
    /// range". Every eval program failed to assemble on macos-aarch64.
    ///
    /// Linux never showed it, and that is the same mechanism rather than luck: `label_global` gives
    /// each symbol its own `.text.<name>` section there, so the thunk's bytes never sat between the
    /// caller's labels — but the caller's TAIL then continued in the thunk's section, which is what
    /// broke `--debug-info`'s function extents on every PDO program and needed a section reopen.
    ///
    /// Writing the thunk out of line answers both. Its text goes to a side buffer and lands after
    /// all other text in [`Self::output`], so the caller stays contiguous in its own section on
    /// every platform and nothing has to be put back. Scopes nest: a thunk that needs a thunk
    /// sets its own caller aside the same way.
    pub fn begin_out_of_line(&mut self) -> OutOfLine {
        self.row_capture_scope_opened();
        OutOfLine {
            caller: std::mem::take(&mut self.buf),
        }
    }

    /// Finishes an out-of-line function and resumes the caller exactly where it stopped.
    ///
    /// Each body is filed behind its own plain `.text`. A body that opens its own ELF section
    /// through `label_global` moves on from there; one that only has a local entry label would
    /// otherwise land inside whatever section the PREVIOUS out-of-line body left open — the very
    /// "tail filed under another function" mistake this whole mechanism exists to avoid.
    pub fn end_out_of_line(&mut self, scope: OutOfLine) {
        let body = std::mem::replace(&mut self.buf, scope.caller);
        self.row_capture_scope_closed();
        self.push_out_of_line(&body);
    }

    /// Files a body taken with [`Self::end_detached`] after all other text, as
    /// [`Self::end_out_of_line`] would have.
    pub fn push_out_of_line(&mut self, body: &str) {
        self.out_of_line.push_str(".text\n");
        self.out_of_line.push_str(body);
    }

    /// Finishes a detached scope opened by [`Self::begin_out_of_line`] and returns its text.
    ///
    /// Unlike [`Self::end_out_of_line`], the body is handed back to the caller instead of being
    /// filed after all other output, so a function emitter can place cold paths at the end of the
    /// SAME function (keeping its branches intra-function and its section intact).
    pub fn end_detached(&mut self, scope: OutOfLine) -> String {
        self.row_capture_scope_closed();
        std::mem::replace(&mut self.buf, scope.caller)
    }

    /// Returns the byte length of the text written to the current buffer so far.
    ///
    /// Used as a start marker for [`Self::rewrite_text_from`]; the offset stays valid across
    /// nested out-of-line scopes because each one restores the caller's buffer intact.
    pub fn text_len(&self) -> usize {
        self.buf.len()
    }

    /// Replaces the text written since `start` with `rewrite(text)` when it returns `Some`.
    ///
    /// Late machine peepholes run on one finished function region through this hook; `None`
    /// leaves the region untouched without copying it.
    pub fn rewrite_text_from(&mut self, start: usize, rewrite: impl FnOnce(&str) -> Option<String>) {
        if let Some(rewritten) = rewrite(&self.buf[start..]) {
            self.buf.truncate(start);
            self.buf.push_str(&rewritten);
        }
    }

    /// Appends already formatted assembly text verbatim.
    pub fn append_text(&mut self, text: &str) {
        self.buf.push_str(text);
    }

    /// Emits a line comment using the target's comment prefix.
    pub fn comment(&mut self, text: &str) {
        let before = self.buf.len();
        let _ = writeln!(
            self.buf,
            "    {} {}",
            self.target.line_comment_prefix(),
            text
        );
        self.row_capture_inert_text(before);
    }

    /// Emits a blank line for visual separation.
    pub fn blank(&mut self) {
        let before = self.buf.len();
        self.buf.push('\n');
        self.row_capture_inert_text(before);
    }

    /// Emits raw text directly to the output buffer without formatting.
    pub fn raw(&mut self, text: &str) {
        self.buf.push_str(text);
        self.buf.push('\n');
    }

    /// Emits the .text section prelude, including Intel syntax switch for x86_64.
    pub fn emit_text_prelude(&mut self) {
        if self.target.arch == Arch::X86_64 {
            self.raw(".intel_syntax noprefix");
        }
        self.raw(".text");
    }

    /// Returns the accumulated assembly output as a String, out-of-line functions last.
    ///
    /// Each out-of-line body already starts from a plain `.text` (see [`Self::end_out_of_line`]),
    /// which is what the caller's text — ending in any section — needs before the first of them.
    pub fn output(mut self) -> String {
        self.buf.push_str(&self.out_of_line);
        self.buf
    }

    // ── Platform-aware relocation helpers ─────────────────────────────

    /// Emit `adrp reg, sym@PAGE` (macOS) or `adrp reg, sym` (Linux).
    pub fn adrp(&mut self, reg: &str, sym: &str) {
        self.target
            .ensure_aarch64_backend("adrp relocation emission");
        match self.platform {
            Platform::MacOS => self.instruction(&format!("adrp {}, {}@PAGE", reg, sym)),
            Platform::Linux => self.instruction(&format!("adrp {}, {}", reg, sym)),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Emit `add dst, src, sym@PAGEOFF` (macOS) or `add dst, src, :lo12:sym` (Linux).
    pub fn add_lo12(&mut self, dst: &str, src: &str, sym: &str) {
        self.target
            .ensure_aarch64_backend("lo12 relocation emission");
        match self.platform {
            Platform::MacOS => self.instruction(&format!("add {}, {}, {}@PAGEOFF", dst, src, sym)),
            Platform::Linux => self.instruction(&format!("add {}, {}, :lo12:{}", dst, src, sym)),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Emit `ldr reg, [base, sym@PAGEOFF]` (macOS) or `ldr reg, [base, :lo12:sym]` (Linux).
    pub fn ldr_lo12(&mut self, reg: &str, base: &str, sym: &str) {
        self.target.ensure_aarch64_backend("lo12 load emission");
        match self.platform {
            Platform::MacOS => {
                self.instruction(&format!("ldr {}, [{}, {}@PAGEOFF]", reg, base, sym))
            }
            Platform::Linux => self.instruction(&format!("ldr {}, [{}, :lo12:{}]", reg, base, sym)),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Emit `adrp reg, sym@GOTPAGE` (macOS) or `adrp reg, :got:sym` (Linux).
    pub fn adrp_got(&mut self, reg: &str, sym: &str) {
        self.target
            .ensure_aarch64_backend("GOT page relocation emission");
        match self.platform {
            Platform::MacOS => self.instruction(&format!("adrp {}, {}@GOTPAGE", reg, sym)),
            Platform::Linux => self.instruction(&format!("adrp {}, :got:{}", reg, sym)),
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    /// Emit `ldr reg, [base, sym@GOTPAGEOFF]` (macOS) or `ldr reg, [base, :got_lo12:sym]` (Linux).
    pub fn ldr_got_lo12(&mut self, reg: &str, base: &str, sym: &str) {
        self.target.ensure_aarch64_backend("GOT lo12 load emission");
        match self.platform {
            Platform::MacOS => {
                self.instruction(&format!("ldr {}, [{}, {}@GOTPAGEOFF]", reg, base, sym))
            }
            Platform::Linux => {
                self.instruction(&format!("ldr {}, [{}, :got_lo12:{}]", reg, base, sym))
            }
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    // ── Platform-aware syscall helper ─────────────────────────────────

    /// Emit a complete syscall sequence: sets the syscall register and traps.
    /// On macOS: `mov x16, #N` + `svc #0x80`.
    /// On Linux: optional AT_FDCWD arg shift + `mov x8, #M` + `svc #0`.
    pub fn syscall(&mut self, macos_num: u32) {
        self.target.ensure_aarch64_backend("syscall emission");
        match self.platform {
            Platform::MacOS => {
                self.instruction(&format!("mov x16, #{}", macos_num));
                self.instruction("svc #0x80");
            }
            Platform::Linux => {
                let target = self.target;
                target.emit_linux_syscall(self, macos_num);
            }
            Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    // ── Platform-aware C symbol call ─────────────────────────────────

    /// Emit `bl _func` (macOS) or `bl func` (Linux) for C library calls.
    pub fn bl_c(&mut self, func: &str) {
        match (self.platform, self.target.arch) {
            (Platform::MacOS, Arch::AArch64) => self.instruction(&format!("bl _{}", func)),
            (Platform::Linux, Arch::AArch64) => self.instruction(&format!("bl {}", func)),
            (Platform::Linux, Arch::X86_64) => self.instruction(&format!("call {}", func)),
            (Platform::MacOS, Arch::X86_64) => {
                panic!("C symbol calls are not implemented yet for target macos-x86_64");
            }
            (Platform::Windows, _) => panic!("Windows target is not yet supported (see issue #379)"),
        }
    }

    // ── Platform-aware entry point ───────────────────────────────────

    /// Returns the program entry point symbol: `_main` (macOS) or `main` (Linux).
    pub fn entry_symbol(&self) -> &'static str {
        match self.target.arch {
            Arch::AArch64 => match self.platform {
                Platform::MacOS => "_main",
                Platform::Linux => "main",
                Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
            },
            Arch::X86_64 => "main",
        }
    }

    /// Emit the program entry point label: `_main` (macOS) or `main` (Linux).
    pub fn entry_label(&mut self) {
        let symbol = self.entry_symbol();
        self.label_global(symbol);
    }
}

/// Rewrites every whole-token occurrence of an internal label name to its
/// Mach-O assembler-local (`L`-prefixed) form, covering both the `name:`
/// definition and every branch/reference to it. Used by the macOS dead-strip
/// path: under `.subsections_via_symbols`, conditional branches may only target
/// assembler-local labels, and `L`-prefixed labels also do not start a new atom,
/// so each `__rt_*` helper stays a single dead-strippable unit. Matching is
/// whole-token (identifier runs of `[A-Za-z0-9_$]`), so a name is never rewritten
/// inside a longer identifier. Quoted assembly strings are copied verbatim within
/// their physical line, so user string constants cannot be changed when user
/// metadata references one of the localized labels and an unmatched quote cannot
/// suppress localization on later lines.
pub fn localize_internal_labels(asm: &str, internal: &HashSet<String>) -> String {
    if internal.is_empty() {
        return asm.to_string();
    }
    let bytes = asm.as_bytes();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut out = String::with_capacity(asm.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            let mut escaped = false;
            while i < bytes.len() {
                let byte = bytes[i];
                i += 1;
                if byte == b'\n' {
                    break;
                } else if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    break;
                }
            }
            out.push_str(&asm[start..i]);
        } else if is_ident(bytes[i]) {
            let start = i;
            while i < bytes.len() && is_ident(bytes[i]) {
                i += 1;
            }
            let token = &asm[start..i];
            if internal.contains(token) {
                out.push('L');
            }
            out.push_str(token);
        } else {
            let start = i;
            while i < bytes.len() && !is_ident(bytes[i]) && bytes[i] != b'"' {
                i += 1;
            }
            out.push_str(&asm[start..i]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies comment prefix is platform aware.
    #[test]
    fn test_comment_prefix_is_platform_aware() {
        let mut mac = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        mac.comment("-- block --");
        assert_eq!(mac.output(), "    ; -- block --\n");

        let mut linux = Emitter::new(Target::new(Platform::Linux, Arch::AArch64));
        linux.comment("-- block --");
        assert_eq!(linux.output(), "    // -- block --\n");

        let mut linux_x86 = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        linux_x86.comment("-- block --");
        assert_eq!(linux_x86.output(), "    # -- block --\n");
    }

    /// Verifies text prelude switches x86 to intel syntax.
    #[test]
    fn test_text_prelude_switches_x86_to_intel_syntax() {
        let mut mac = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        mac.emit_text_prelude();
        assert_eq!(mac.output(), ".text\n");

        let mut linux_x86 = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        linux_x86.emit_text_prelude();
        assert_eq!(linux_x86.output(), ".intel_syntax noprefix\n.text\n");
    }

    /// Verifies internal symbol references are localized without rewriting quoted user bytes.
    #[test]
    fn test_localize_internal_labels_preserves_assembly_strings() {
        let internal = HashSet::from(["_eir_branch_1".to_string()]);
        let asm = "    b _eir_branch_1\n_eir_branch_1:\n    .ascii \"_eir_branch_1\"\n";
        assert_eq!(
            localize_internal_labels(asm, &internal),
            "    b L_eir_branch_1\nL_eir_branch_1:\n    .ascii \"_eir_branch_1\"\n"
        );
    }

    /// Verifies an unmatched quote in one assembly line cannot hide labels on later lines.
    #[test]
    fn test_localize_internal_labels_bounds_unmatched_quotes_to_one_line() {
        let internal = HashSet::from(["_eir_branch_1".to_string()]);
        let asm = "    ; unmatched \" in comment\n    b _eir_branch_1\n_eir_branch_1:\n";
        assert_eq!(
            localize_internal_labels(asm, &internal),
            "    ; unmatched \" in comment\n    b L_eir_branch_1\nL_eir_branch_1:\n"
        );
    }


    /// Emits `_php_outer`, whose body is split by an out-of-line `_thunk`, and returns the text.
    ///
    /// `HEAD` and `TAIL` are the caller's instructions on either side of the point where the
    /// thunk was needed; `THUNK` is the thunk's body.
    fn caller_with_out_of_line_thunk(platform: Platform) -> String {
        let mut e = Emitter::new(Target::new(platform, Arch::AArch64));
        e.label_global("_php_outer");
        e.instruction("mov x0, #1 // HEAD");
        let scope = e.begin_out_of_line();
        e.label_global("_thunk");
        e.instruction("mov x0, #2 // THUNK");
        e.end_out_of_line(scope);
        e.instruction("mov x0, #3 // TAIL");
        e.output()
    }

    /// A thunk needed mid-body must not sit between its caller's instructions.
    ///
    /// Spliced inline behind a jump, every thunk pushed the caller's later labels further from its
    /// earlier branches, until the normalizer's `b.eq` to its own arm crossed 464 thunks (~1.1MB)
    /// and `as` refused the program: "fixup value out of range". On Mach-O nothing splits `__text`,
    /// so this is the platform where that distance was real.
    #[test]
    fn test_an_out_of_line_thunk_leaves_its_caller_contiguous_on_mach_o() {
        let out = caller_with_out_of_line_thunk(Platform::MacOS);
        let head = out.find("HEAD").expect("caller head");
        let tail = out.find("TAIL").expect("caller tail");
        let thunk = out.find("THUNK").expect("thunk body");
        assert!(head < tail && tail < thunk, "the thunk must follow its whole caller:\n{out}");
        assert!(!out[head..tail].contains("_thunk"), "the thunk was spliced into its caller:\n{out}");
        let text = out.rfind(".text").expect("out-of-line text is reopened");
        assert!(tail < text && text < thunk, "the thunk must follow a `.text`:\n{out}");
    }

    /// On ELF the caller keeps its own section without anything having to reopen it.
    ///
    /// Inline, `label_global` opened `.text._thunk` mid-caller, the caller's tail — epilogue and
    /// `ret` included — continued in the thunk's section, and `--debug-info`'s
    /// `Lelephc_fend_N - <fn>` extents stopped assembling, which is how every PDO program failed to
    /// build on Linux. That needed a section reopen after each thunk. Out of line, the caller's
    /// section is opened once and its tail is simply never displaced.
    #[test]
    fn test_an_out_of_line_thunk_needs_no_section_reopen_on_elf() {
        let out = caller_with_out_of_line_thunk(Platform::Linux);
        assert_eq!(
            out.matches(".section .text._php_outer").count(),
            1,
            "the caller's section must be opened exactly once:\n{out}"
        );
        let head = out.find("HEAD").expect("caller head");
        let tail = out.find("TAIL").expect("caller tail");
        assert!(!out[head..tail].contains(".section"), "the caller left its section:\n{out}");
        let thunk_section = out.find(".section .text._thunk").expect("the thunk keeps its own section");
        assert!(tail < thunk_section, "the thunk must follow its caller:\n{out}");
    }

    /// A thunk that needs a thunk sets its own caller aside the same way, and each body stays whole.
    #[test]
    fn test_out_of_line_scopes_nest_without_splitting_either_body() {
        let mut e = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        e.label_global("_php_outer");
        e.instruction("mov x0, #1 // CALLER_HEAD");
        let outer = e.begin_out_of_line();
        e.label_global("_outer_thunk");
        e.instruction("mov x0, #2 // OUTER_HEAD");
        let inner = e.begin_out_of_line();
        e.label_global("_inner_thunk");
        e.instruction("mov x0, #3 // INNER");
        e.end_out_of_line(inner);
        e.instruction("mov x0, #4 // OUTER_TAIL");
        e.end_out_of_line(outer);
        e.instruction("mov x0, #5 // CALLER_TAIL");
        let out = e.output();

        let at = |needle: &str| out.find(needle).unwrap_or_else(|| panic!("missing {needle}:\n{out}"));
        assert!(at("CALLER_HEAD") < at("CALLER_TAIL"), "{out}");
        assert!(at("CALLER_TAIL") < at("INNER") && at("CALLER_TAIL") < at("OUTER_HEAD"), "{out}");
        assert!(
            !out[at("OUTER_HEAD")..at("OUTER_TAIL")].contains("INNER"),
            "the inner thunk was spliced into the outer one:\n{out}"
        );
    }

    /// An emitter that never goes out of line produces exactly what it did before.
    ///
    /// Runtime objects are emitted this way and never defer anything, so their text must not grow
    /// a trailing `.text` — that would change every runtime object for no reason.
    #[test]
    fn test_an_emitter_without_out_of_line_functions_is_unchanged() {
        let mut e = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        e.label_global("_php_outer");
        e.instruction("ret");
        assert_eq!(e.output(), ".globl _php_outer\n_php_outer:\n    ret\n");
    }

    /// The web entry wrapper must save and restore exactly the registers Rust keeps state in,
    /// and must not be emitted where its SysV assumptions do not hold.
    #[test]
    fn test_sysv_callee_saved_entry_wraps_the_web_handler() {
        let mut linux = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        linux.sysv_callee_saved_entry("_elephc_web_handler_rust_entry", "_elephc_web_handler");
        let output = linux.output();
        let expected = "_elephc_web_handler_rust_entry:\n    push rbx\n    push r12\n    push r13\n    push r14\n    push r15\n    call _elephc_web_handler\n    pop r15\n    pop r14\n    pop r13\n    pop r12\n    pop rbx\n    ret\n";
        assert!(output.ends_with(expected), "{output}");

        // Darwin is SysV too, so the wrapper applies unchanged there.
        let mut darwin = Emitter::new(Target::new(Platform::MacOS, Arch::X86_64));
        darwin.sysv_callee_saved_entry("__elephc_web_handler_rust_entry", "__elephc_web_handler");
        assert!(darwin.output().contains("__elephc_web_handler_rust_entry:\n    push rbx\n"));
    }

    /// An x86_64 eval export saves rbx and r12-r15 for its Rust caller and hands the body its
    /// stack arguments where SysV puts them; other labels and AArch64 exports are left alone.
    #[test]
    fn test_x86_rust_called_exports_preserve_callee_saved_registers() {
        let shim = |name: &str| {
            let mut e = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
            e.label_global(name);
            e.output()
        };
        let saves = "    push rbx\n    push r12\n    push r13\n    push r14\n    push r15\n";
        let restores = "    pop r15\n    pop r14\n    pop r13\n    pop r12\n    pop rbx\n    ret\n";

        let plain = shim("__elephc_eval_value_add");
        assert!(plain.contains(&format!("__elephc_eval_value_add:\n{saves}    call .L__elephc_eval_value_add_sysv_body\n{restores}")), "{plain}");
        assert!(plain.ends_with(".L__elephc_eval_value_add_sysv_body:\n"), "{plain}");

        // One stack word: pad to keep alignment, then copy the caller's [rsp + 8] from above the
        // return address, five saves and the padding.
        let one = shim("__elephc_eval_value_method_call");
        assert!(one.contains(&format!("{saves}    sub rsp, 8\n    push QWORD PTR [rsp + 56]\n    call ")), "{one}");
        assert!(one.contains(&format!("    add rsp, 16\n{restores}")), "{one}");

        // Two words: no padding, and each copy reads the same offset as rsp moves down.
        let two = shim("__elephc_eval_value_static_method_call");
        let copy = "    push QWORD PTR [rsp + 56]\n";
        assert!(two.contains(&format!("{saves}{copy}{copy}    call ")), "{two}");
        assert!(two.contains(&format!("    add rsp, 16\n{restores}")), "{two}");

        for name in ["__elephc_eval_callable_invoker_7", "__rt_spl_fixed_new", "_php_main"] {
            assert!(!shim(name).contains("push rbx"), "{name} must keep the internal convention");
        }
        let mut arm = Emitter::new(Target::new(Platform::Linux, Arch::AArch64));
        arm.label_global("__elephc_eval_value_add");
        let arm = arm.output();
        assert!(!arm.contains("sysv_body"), "{arm}");

        // Darwin mangles the export with a leading `_`, and the shim must still apply: keying
        // on the unmangled name silently skipped it on macOS x86_64.
        let mut darwin = Emitter::new(Target::new(Platform::MacOS, Arch::X86_64));
        darwin.label_global("___elephc_eval_value_method_call");
        let darwin = darwin.output();
        assert!(
            darwin.contains("L___elephc_eval_value_method_call_sysv_body:"),
            "the Mach-O spelling of an eval export needs the shim too: {darwin}"
        );
        assert!(darwin.contains(&saves), "{darwin}");
    }

    /// Win64 does not use the SysV convention, so the shim must not be emitted there.
    ///
    /// It assumes six register arguments, no shadow space and the SysV callee-saved set;
    /// all three are wrong under Win64, so emitting it would corrupt the call rather than
    /// preserve registers.
    #[test]
    fn test_x86_win64_exports_do_not_get_the_sysv_shim() {
        let mut e = Emitter::new(Target::new(Platform::Windows, Arch::X86_64));
        e.label_global("__elephc_eval_value_method_call");
        let output = e.output();
        assert!(!output.contains("sysv_body"), "{output}");
        assert!(!output.contains("push rbx"), "{output}");
    }

    /// The shim's stack word counts match the eval bridge's `extern "C"` declarations: an
    /// export taking more than six integer arguments that the table missed would hand its body
    /// the shim's saved registers as arguments.
    #[test]
    fn test_rust_called_export_stack_words_match_the_eval_bridge_externs() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/elephc-magician/src");
        let mut files = vec![root];
        let mut checked = 0;
        while let Some(path) = files.pop() {
            if path.is_dir() {
                files.extend(std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let mut link_name = None;
            for (index, line) in source.lines().enumerate() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("#[link_name = \"") {
                    link_name = rest.split('"').next().map(str::to_string);
                    continue;
                }
                let Some(declared) = line.split("fn ").nth(1).filter(|_| line.contains("fn __elephc_eval_")) else {
                    continue;
                };
                let name = declared.split('(').next().unwrap().trim();
                let symbol = link_name.take().unwrap_or_else(|| name.to_string());
                let signature = source.lines().skip(index).take(40).collect::<Vec<_>>().join(" ");
                let (_, declared) = signature.split_once(&format!("fn {name}")).unwrap();
                let (_, rest) = declared.split_once('(').unwrap();
                let (params, tail) = rest.split_once(')').unwrap();
                // Rust definitions under the same prefix are called by the assembly, not from Rust.
                if tail.find('{').is_some_and(|brace| tail.find(';').is_none_or(|semi| brace < semi)) {
                    continue;
                }
                let integers = params
                    .split(',')
                    .filter(|param| param.contains(':'))
                    .filter(|param| {
                        let ty = param.split(':').nth(1).unwrap().trim();
                        ty != "f64" && ty != "f32"
                    })
                    .count();
                assert_eq!(
                    rust_called_export_stack_words(Target::new(Platform::Linux, Arch::X86_64), &symbol),
                    Some(integers.saturating_sub(6)),
                    "{symbol} in {} takes {integers} integer arguments",
                    path.display()
                );
                checked += 1;
            }
        }
        assert!(checked > 100, "only {checked} eval bridge externs found");
    }
}

/// Returns the register holding a tagged scalar's tag word; the payload word lives in the
/// integer result register. AArch64: `x1`. x86_64: `rdx` (mirrors the `Str` second word).
pub fn tagged_scalar_tag_reg(emitter: &Emitter) -> &'static str {
    match emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdx",
    }
}

/// Emits Linux ARM64 syscall code for a macOS syscall number (moved from the root's
/// `TargetToolchain` with the `Emitter`, split step 16).
pub trait TargetSyscallEmit {
    fn emit_linux_syscall(&self, emitter: &mut Emitter, macos_num: u32);
}

impl TargetSyscallEmit for Target {
    fn emit_linux_syscall(&self, emitter: &mut Emitter, macos_num: u32) {
        self.ensure_aarch64_backend("linux syscall emission");
        let linux_num = map_syscall(macos_num);

        if needs_at_fdcwd(macos_num) {
            match macos_num {
                128 => {
                    emitter.instruction("mov x3, x1");                          // shift new path to x3
                    emitter.instruction("mov x1, x0");                          // shift old path to x1
                    emitter.instruction("mov x2, #-100");                       // AT_FDCWD for new path dir
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD for old path dir
                }
                338 => {
                    emitter.instruction("mov x2, x1");                          // shift buf to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x3, #0");                          // flags = 0
                }
                340 => {
                    emitter.instruction("mov x2, x1");                          // shift buf to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x3, #0x100");                      // AT_SYMLINK_NOFOLLOW (lstat semantics)
                }
                5 => {
                    emitter.instruction("mov x3, x2");                          // shift mode to x3
                    emitter.instruction("mov x2, x1");                          // shift flags to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                }
                136 => {
                    emitter.instruction("mov x2, x1");                          // shift mode to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                }
                10 => {
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x2, #0");                          // flags = 0
                }
                137 => {
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x2, #0x200");                      // AT_REMOVEDIR
                }
                33 => {
                    emitter.instruction("mov x2, x1");                          // shift mode to x2
                    emitter.instruction("mov x1, x0");                          // shift path to x1
                    emitter.instruction("mov x0, #-100");                       // AT_FDCWD
                    emitter.instruction("mov x3, #0");                          // flags = 0
                }
                _ => unreachable!(),
            }
        }

        emitter.instruction(&format!("mov x8, #{}", linux_num));                // load the Linux syscall number into x8
        emitter.instruction("svc #0");                                          // invoke the Linux kernel supervisor call
    }
}

impl Emitter {
    /// Saves an internal exception boundary without reading the signal mask.
    ///
    /// The caller supplies the jump-buffer pointer in C argument zero. All supported
    /// libcs expose `_setjmp` and its matching `_longjmp`; `bl_c` handles symbol spelling.
    /// PCNTL dispatch restores its own mask before the runtime resumes a handler.
    pub fn save_exception_handler(&mut self) {
        self.bl_c("_setjmp");
    }

    /// Resumes an internal boundary without overwriting deliberate signal-mask changes.
    ///
    /// The caller supplies the jump-buffer pointer and nonzero result in C arguments
    /// zero and one, after restoring PCNTL dispatch state and unwinding owned values.
    pub fn resume_exception_handler(&mut self) {
        self.bl_c("_longjmp");
    }
}

