//! Purpose:
//! Defines the native Fiber and Generator payload and emits its initial storage.
//!
//! Called from:
//! - The shared coroutine constructor, GC traversal and deep object release.
//!
//! Key details:
//! - The caller provides the initial frame layout selected by the context-switch ABI.
//! - Payload initialization preserves the target's saved registers and failure edge.

use crate::{Arch, Emitter, abi};

/// Default usable stack bytes reserved for one Fiber, excluding its guard page.
pub const DEFAULT_FIBER_STACK_BYTES: i32 = 256 * 1024;
/// Bytes occupied by the complete AArch64 callee-saved context.
pub(crate) const AARCH64_SWITCH_SAVE_BYTES: i32 = 160;
/// Bytes occupied by the x86_64 callee-saved registers below the return address.
pub(crate) const X86_64_SWITCH_SAVE_BYTES: i32 = 48;
/// Bytes occupied by a fresh x86_64 Fiber frame, including its return address.
pub(crate) const X86_64_INITIAL_FRAME_BYTES: i32 = X86_64_SWITCH_SAVE_BYTES + 8;
/// Offset of the resume address inside a fresh x86_64 Fiber frame.
pub(crate) const X86_64_INITIAL_FRAME_RIP_OFFSET: i32 = X86_64_SWITCH_SAVE_BYTES;
/// Offset of the resume address inside a fresh AArch64 Fiber frame.
pub(crate) const AARCH64_INITIAL_FRAME_LR_OFFSET: i32 = 88;

/// Returns the target's complete initial Fiber frame size.
pub const fn initial_frame_bytes(arch: Arch) -> i32 {
    match arch {
        Arch::AArch64 => AARCH64_SWITCH_SAVE_BYTES,
        Arch::X86_64 => X86_64_INITIAL_FRAME_BYTES,
    }
}

/// Returns the entry-trampoline displacement inside the target's initial Fiber frame.
pub const fn initial_entry_offset(arch: Arch) -> i32 {
    match arch {
        Arch::AArch64 => AARCH64_INITIAL_FRAME_LR_OFFSET,
        Arch::X86_64 => X86_64_INITIAL_FRAME_RIP_OFFSET,
    }
}

/// Byte offset of the `state` field (0=NotStarted 1=Running 2=Suspended 3=Terminated).
pub(crate) const FIBER_STATE_OFFSET: i32 = 8;
/// Byte offset of the `stack_base` field (low address of the fiber stack region, includes guard page).
pub(crate) const FIBER_STACK_BASE_OFFSET: i32 = 16;
/// Byte offset of the `stack_top` field (high address; initial SP for a fresh fiber, 16-aligned).
pub(crate) const FIBER_STACK_TOP_OFFSET: i32 = 24;
/// Byte offset of the `stack_size` field (total bytes of the mmap'd stack region, required by munmap).
pub(crate) const FIBER_STACK_SIZE_OFFSET: i32 = 32;
/// Byte offset of the `saved_sp` field (SP saved when this fiber is not running; entry point for first switch).
pub(crate) const FIBER_SAVED_SP_OFFSET: i32 = 40;
/// Byte offset of the `callable` field (closure/function pointer supplied to the Fiber constructor).
pub(crate) const FIBER_CALLABLE_OFFSET: i32 = 48;
/// Byte offset of the `callable_wrapper` field (generated ABI adapter that runs the Fiber body on first switch).
pub(crate) const FIBER_CALLABLE_WRAPPER_OFFSET: i32 = 56;
/// Byte offset of the `caller` field (Fiber* of the resumer, NULL when the fiber has not been started).
pub(crate) const FIBER_CALLER_OFFSET: i32 = 64;
/// Byte offset of the low word of `transfer_value` (Mixed cell holding the value in transit between fibers).
pub(crate) const FIBER_TRANSFER_VALUE_OFFSET: i32 = 72;
/// Byte offset of the `pending_throw` field (Throwable* scheduled by Fiber::throw; cleared before re-raising).
pub(crate) const FIBER_PENDING_THROW_OFFSET: i32 = 88;
/// Byte offset of `own_exc_head` (saved _exc_handler_top for this fiber's exception handler chain).
pub(crate) const FIBER_OWN_EXC_HEAD_OFFSET: i32 = 96;
/// Byte offset of `own_call_frame` (saved _exc_call_frame_top for this fiber's cleanup chain).
pub(crate) const FIBER_OWN_CALL_FRAME_OFFSET: i32 = 104;
/// Byte offset of the saved runtime-name `__set` reentrancy chain for this fiber.
pub(crate) const FIBER_OWN_MAGIC_SET_GUARD_OFFSET: i32 = 232;
/// Byte offset of the saved deep-release GC suppression for this execution context.
pub(crate) const FIBER_OWN_GC_RELEASE_SUPPRESSED_OFFSET: i32 = 240;

/// Borrowed current coroutine. A zero value selects the main execution context.
pub const CURRENT_FIBER: crate::exception_state::StaticRecordHead =
    crate::exception_state::StaticRecordHead::new("_fiber_current");

/// Main-stack counterpart of the coroutine resume pointer.
pub const MAIN_SAVED_SP: &str = "_fiber_main_saved_sp";
/// Parked main-stack magic-set guard head, also cleared at web request reset.
pub const MAIN_SAVED_MAGIC_SET_GUARD: &str = "_fiber_main_saved_magic_set_guard";

/// The same four values are parked in either the main globals or the Fiber object.
const SUSPENDED_WORDS: [(&str, &str, i32, &str); 4] = [
    (
        crate::exception_state::HANDLER_CHAIN.symbol(),
        "_fiber_main_saved_exc",
        FIBER_OWN_EXC_HEAD_OFFSET,
        "x12",
    ),
    (
        crate::exception_state::CALL_FRAME_CHAIN.symbol(),
        "_fiber_main_saved_call_frame",
        FIBER_OWN_CALL_FRAME_OFFSET,
        "x13",
    ),
    ("_magic_set_guard_head", MAIN_SAVED_MAGIC_SET_GUARD, FIBER_OWN_MAGIC_SET_GUARD_OFFSET, "x14"),
    ("_gc_release_suppressed", "_fiber_main_saved_gc_release_suppressed", FIBER_OWN_GC_RELEASE_SUPPRESSED_OFFSET, "x14"),
];

/// Lists the saved main stack words in their fixed-data declaration order.
fn main_context_symbols() -> impl Iterator<Item = &'static str> {
    std::iter::once(MAIN_SAVED_SP).chain(SUSPENDED_WORDS.iter().map(|&(_, main, _, _)| main))
}

/// Declares parked main-context words in their historical order.
pub fn append_main_context_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for symbol in main_context_symbols() {
        crate::data::StaticStorage { symbol, bytes: 8 }.append(out, target);
    }
}

/// Saves the active ABI image and resumes the coroutine selected by the caller.
pub fn emit_switch_context(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_switch_aarch64(emitter),
        Arch::X86_64 => emit_switch_x86_64(emitter),
    }
}

/// Switches aligned AArch64 save areas including the FP and resume address.
fn emit_switch_aarch64(emitter: &mut impl Emitter) {
    // -- save callee-saved state on the current stack --
    emitter.instruction(&format!("sub sp, sp, #{}", AARCH64_SWITCH_SAVE_BYTES)); // reserve space for the full switch save area
    emitter.instruction("stp x19, x20, [sp]");                                  // save callee-saved general-purpose registers x19/x20
    emitter.instruction("stp x21, x22, [sp, #16]");                             // save callee-saved general-purpose registers x21/x22
    emitter.instruction("stp x23, x24, [sp, #32]");                             // save callee-saved general-purpose registers x23/x24
    emitter.instruction("stp x25, x26, [sp, #48]");                             // save callee-saved general-purpose registers x25/x26
    emitter.instruction("stp x27, x28, [sp, #64]");                             // save callee-saved general-purpose registers x27/x28
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save the frame pointer and the return address that ret will jump to on resume
    emitter.instruction("stp d8, d9, [sp, #96]");                               // save callee-saved floating-point registers d8/d9
    emitter.instruction("stp d10, d11, [sp, #112]");                            // save callee-saved floating-point registers d10/d11
    emitter.instruction("stp d12, d13, [sp, #128]");                            // save callee-saved floating-point registers d12/d13
    emitter.instruction("stp d14, d15, [sp, #144]");                            // save callee-saved floating-point registers d14/d15

    // -- determine the source context (current fiber, or main if NULL) --
    CURRENT_FIBER.emit_load(emitter, "x10");          // x10 = source fiber* (NULL means we're suspending the main thread)
    emitter.instruction("mov x11, sp");                                         // x11 = SP to remember as the source context's resume point
    emitter.instruction("cbz x10, __rt_fiber_switch_save_main_sp");             // when source is the main thread, save into the main-thread slot

    // -- source = a fiber: persist its SP, exception chain head, and call-frame chain head into the object --
    emitter.instruction(&format!("str x11, [x10, #{}]", FIBER_SAVED_SP_OFFSET)); // source_fiber->saved_sp = SP
    SuspendedContext::Fiber("x10").emit_save(emitter);
    emitter.instruction("b __rt_fiber_switch_load_target");                     // skip the main-thread save path

    // -- source = main thread: persist its SP, exception chain head, and call-frame chain head into globals --
    emitter.label("__rt_fiber_switch_save_main_sp");
    abi::emit_store_reg_to_symbol(emitter, "x11", MAIN_SAVED_SP, 0);   // _fiber_main_saved_sp = SP
    SuspendedContext::Main.emit_save(emitter);

    // -- swap _fiber_current to the target and load its context --
    emitter.label("__rt_fiber_switch_load_target");
    CURRENT_FIBER.emit_publish(emitter, "x0");          // _fiber_current = target fiber* (or NULL = main)
    emitter.instruction("cbz x0, __rt_fiber_switch_load_main");                 // restore main-thread state when target is NULL

    // -- target = a fiber: load its SP, exception chain head, and call-frame chain head from the object --
    SuspendedContext::Fiber("x0").emit_restore(emitter);
    crate::stacks::emit_adopt_fiber_floor(emitter);
    emitter.instruction(&format!("ldr x11, [x0, #{}]", FIBER_SAVED_SP_OFFSET)); // x11 = target fiber's saved SP
    emitter.instruction("mov sp, x11");                                         // adopt the target fiber's stack
    emitter.instruction("b __rt_fiber_switch_restore");                         // proceed to restore callee-saved registers

    // -- target = main thread: load saved SP, exception chain head, and call-frame chain head from globals --
    emitter.label("__rt_fiber_switch_load_main");
    SuspendedContext::Main.emit_restore(emitter);
    crate::stacks::emit_restore_main_floor(emitter, "x14");
    abi::emit_load_symbol_to_reg(emitter, "x11", MAIN_SAVED_SP, 0);    // x11 = main thread's saved SP
    emitter.instruction("mov sp, x11");                                         // adopt the main thread's stack

    // -- restore callee-saved state from the target's stack and return into it --
    emitter.label("__rt_fiber_switch_restore");
    emitter.instruction("ldp x19, x20, [sp]");                                  // restore callee-saved general-purpose registers x19/x20
    emitter.instruction("ldp x21, x22, [sp, #16]");                             // restore callee-saved general-purpose registers x21/x22
    emitter.instruction("ldp x23, x24, [sp, #32]");                             // restore callee-saved general-purpose registers x23/x24
    emitter.instruction("ldp x25, x26, [sp, #48]");                             // restore callee-saved general-purpose registers x25/x26
    emitter.instruction("ldp x27, x28, [sp, #64]");                             // restore callee-saved general-purpose registers x27/x28
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the target's frame pointer and the resume return address
    emitter.instruction("ldp d8, d9, [sp, #96]");                               // restore callee-saved floating-point registers d8/d9
    emitter.instruction("ldp d10, d11, [sp, #112]");                            // restore callee-saved floating-point registers d10/d11
    emitter.instruction("ldp d12, d13, [sp, #128]");                            // restore callee-saved floating-point registers d12/d13
    emitter.instruction("ldp d14, d15, [sp, #144]");                            // restore callee-saved floating-point registers d14/d15
    emitter.instruction(&format!("add sp, sp, #{}", AARCH64_SWITCH_SAVE_BYTES)); // release the switch save area on the target's stack
    emitter.instruction("ret");                                                 // resume the target context where it last yielded
}

/// Switches SysV save areas ending at the existing call return address.
fn emit_switch_x86_64(emitter: &mut impl Emitter) {
    // -- save callee-saved state on the current stack --
    emitter.instruction("push rbx");                                            // preserve the source context's callee-saved base register
    emitter.instruction("push rbp");                                            // preserve the source context's frame pointer
    emitter.instruction("push r12");                                            // preserve the first source context callee-saved scratch register
    emitter.instruction("push r13");                                            // preserve the second source context callee-saved scratch register
    emitter.instruction("push r14");                                            // preserve the third source context callee-saved scratch register
    emitter.instruction("push r15");                                            // preserve the fourth source context callee-saved scratch register

    // -- determine the source context (current fiber, or main if NULL) --
    CURRENT_FIBER.emit_load(emitter, "r10");          // r10 = source fiber* (NULL means we're suspending the main thread)
    emitter.instruction("mov r11, rsp");                                        // r11 = SP to remember as the source context's resume point
    emitter.instruction("test r10, r10");                                       // is the current execution context the main thread?
    emitter.instruction("jz __rt_fiber_switch_save_main_sp");                   // when source is main, save into the main-thread slot

    // -- source = a fiber: persist its SP and exception/call-frame chain heads --
    emitter.instruction(&format!("mov QWORD PTR [r10 + {}], r11", FIBER_SAVED_SP_OFFSET)); // source_fiber->saved_sp = SP
    SuspendedContext::Fiber("r10").emit_save(emitter);
    emitter.instruction("jmp __rt_fiber_switch_load_target");                   // skip the main-thread save path

    // -- source = main thread: persist its SP and exception/call-frame chain heads --
    emitter.label("__rt_fiber_switch_save_main_sp");
    abi::emit_store_reg_to_symbol(emitter, "rsp", MAIN_SAVED_SP, 0);   // _fiber_main_saved_sp = source resume SP
    SuspendedContext::Main.emit_save(emitter);

    // -- swap _fiber_current to the target and load its context --
    emitter.label("__rt_fiber_switch_load_target");
    CURRENT_FIBER.emit_publish(emitter, "rdi");         // _fiber_current = target fiber* (or NULL = main)
    emitter.instruction("test rdi, rdi");                                       // is the target the main thread?
    emitter.instruction("jz __rt_fiber_switch_load_main");                      // restore main-thread state when target is NULL

    // -- target = a fiber: load its SP and exception/call-frame chain heads --
    SuspendedContext::Fiber("rdi").emit_restore(emitter);
    crate::stacks::emit_adopt_fiber_floor(emitter);
    emitter.instruction(&format!("mov rsp, QWORD PTR [rdi + {}]", FIBER_SAVED_SP_OFFSET)); // adopt the target fiber's saved stack pointer
    emitter.instruction("jmp __rt_fiber_switch_restore");                       // proceed to restore callee-saved registers

    // -- target = main thread: load saved SP and exception/call-frame chain heads --
    emitter.label("__rt_fiber_switch_load_main");
    SuspendedContext::Main.emit_restore(emitter);
    crate::stacks::emit_restore_main_floor(emitter, "rax");
    abi::emit_load_symbol_to_reg(emitter, "rsp", MAIN_SAVED_SP, 0);    // adopt the main thread's saved stack pointer

    // -- restore callee-saved state from the target stack and return into it --
    emitter.label("__rt_fiber_switch_restore");
    emitter.instruction("pop r15");                                             // restore the fourth target callee-saved scratch register
    emitter.instruction("pop r14");                                             // restore the third target callee-saved scratch register
    emitter.instruction("pop r13");                                             // restore the second target callee-saved scratch register
    emitter.instruction("pop r12");                                             // restore the first target callee-saved scratch register
    emitter.instruction("pop rbp");                                             // restore the target frame pointer
    emitter.instruction("pop rbx");                                             // restore the target callee-saved base register
    emitter.instruction("ret");                                                 // resume the target context using its saved return address
}

/// Storage where the native runtime chains are parked while their stack is inactive.
#[derive(Clone, Copy)]
pub enum SuspendedContext<'a> {
    /// Main-thread execution stores its saved chains in runtime globals.
    Main,
    /// A suspended Fiber stores its saved chains in the Fiber object.
    Fiber(&'a str),
}

impl SuspendedContext<'_> {
    /// Parks the current stack's runtime chains before switching to another stack.
    pub fn emit_save(self, emitter: &mut impl Emitter) {
        for (active, main, fiber, arm_register) in SUSPENDED_WORDS {
            let register = if emitter.arch() == Arch::AArch64 { arm_register } else { "r11" };
            emitter.emit_load_symbol_to_reg(register, active, 0);
            match self {
                Self::Main => emitter.emit_store_reg_to_symbol(register, main, 0),
                Self::Fiber(base) => emitter.emit_store_to_address(register, base, fiber as usize),
            }
        }
    }

    /// Restores the selected stack's runtime chains before adopting its saved SP.
    pub fn emit_restore(self, emitter: &mut impl Emitter) {
        for (active, main, fiber, arm_register) in SUSPENDED_WORDS {
            let register = if emitter.arch() == Arch::AArch64 { arm_register } else { "r11" };
            match self {
                Self::Main => emitter.emit_load_symbol_to_reg(register, main, 0),
                Self::Fiber(base) => emitter.emit_load_from_address(register, base, fiber as usize),
            }
            emitter.emit_store_reg_to_symbol(register, active, 0);
        }
    }
}
/// Byte offset of the first `start_args` slot (up to 7 Mixed pointers passed to Fiber::start; parallels AArch64 int arg regs).
pub(crate) const FIBER_START_ARGS_OFFSET: i32 = 112;
/// Maximum number of `start_args` slots (one per AArch64 integer argument register minus `$this`).
pub(crate) const FIBER_START_ARGS_MAX: i32 = 7;
/// Byte offset of `user_arg_max` (controls how many start_args slots start() may write).
pub(crate) const FIBER_USER_ARG_MAX_OFFSET: i32 = 168;
/// Byte offset storing how many start_args slots were supplied by the most recent start() call.
pub(crate) const FIBER_START_ARG_COUNT_OFFSET: i32 = 176;
/// Byte offset of the first reserved legacy float slot.
pub(crate) const FIBER_FLOAT_ARGS_OFFSET: i32 = 184;
/// Maximum number of reserved legacy float slots.
pub const FIBER_FLOAT_ARGS_MAX: i32 = 6;
/// Total size of the Fiber object payload in bytes (heap-allocated; class_id at offset 0, followed by all runtime-managed fields).
pub(crate) const FIBER_OBJECT_SIZE: i32 = 248;

/// Byte offset of `gen_last_key`: boxed Mixed of the most recent yield key.
pub(crate) const GEN_LAST_KEY_OFFSET: i32 = 184;
/// Byte offset of `gen_last_value`: boxed Mixed of the most recent yield value.
pub(crate) const GEN_LAST_VALUE_OFFSET: i32 = 192;
/// Byte offset of `gen_return_value`: boxed Mixed of the body `return` value.
pub(crate) const GEN_RETURN_VALUE_OFFSET: i32 = 200;
/// Byte offset of `gen_auto_key`: next auto-increment integer key (raw i64).
pub(crate) const GEN_AUTO_KEY_OFFSET: i32 = 208;
/// Byte offset of `gen_delegated_iter`: inner iterator for `yield from`.
pub(crate) const GEN_DELEGATED_ITER_OFFSET: i32 = 216;

/// Borrowed force-close marker in the zeroed legacy argument area.
pub(crate) const FORCE_CLOSE_OFFSET: i32 =
    FIBER_FLOAT_ARGS_OFFSET + (FIBER_FLOAT_ARGS_MAX - 1) * 8;

/// Maximum visible arguments that fit in a native coroutine start record.
pub const MAX_START_ARGUMENTS: usize = FIBER_START_ARGS_MAX as usize;

/// Stable lifecycle states stored in a native Fiber or Generator payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoroutineState {
    /// The coroutine body has not started.
    NotStarted,
    /// The coroutine body is currently executing.
    Running,
    /// The coroutine is parked at a suspension point.
    Suspended,
    /// The coroutine body completed or escaped.
    Terminated,
}

impl CoroutineState {
    /// Returns Memoir's private lifecycle representation.
    const fn raw(self) -> i64 {
        match self {
            Self::NotStarted => 0,
            Self::Running => 1,
            Self::Suspended => 2,
            Self::Terminated => 3,
        }
    }
}

/// Scalar or pointer fields exposed to coroutine semantic emitters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoroutineField {
    /// Callable descriptor owned by the coroutine.
    Callable,
    /// Generated entry wrapper borrowed by the trampoline.
    CallableWrapper,
    /// Coroutine that resumes after the current suspension.
    Caller,
    /// Activation chain parked by the suspended coroutine.
    OwnCallFrame,
    /// Maximum number of caller-visible start arguments.
    UserArgumentMax,
    /// Number of start arguments supplied for the active invocation.
    StartArgumentCount,
}

impl CoroutineField {
    /// Resolves the private payload offset.
    const fn offset(self) -> usize {
        match self {
            Self::Callable => FIBER_CALLABLE_OFFSET as usize,
            Self::CallableWrapper => FIBER_CALLABLE_WRAPPER_OFFSET as usize,
            Self::OwnCallFrame => FIBER_OWN_CALL_FRAME_OFFSET as usize,
            Self::Caller => FIBER_CALLER_OFFSET as usize,
            Self::UserArgumentMax => FIBER_USER_ARG_MAX_OFFSET as usize,
            Self::StartArgumentCount => FIBER_START_ARG_COUNT_OFFSET as usize,
        }
    }
}

/// Generator scalar fields stored in the shared coroutine payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GeneratorField {
    /// Next implicit integer yield key.
    AutoKey,
    /// Delegated iterator used by `yield from`.
    DelegatedIterator,
}

impl GeneratorField {
    /// Resolves the private generator-field offset.
    const fn offset(self) -> usize {
        match self {
            Self::AutoKey => GEN_AUTO_KEY_OFFSET as usize,
            Self::DelegatedIterator => GEN_DELEGATED_ITER_OFFSET as usize,
        }
    }
}

/// Loads the coroutine lifecycle state.
pub fn emit_load_state(emitter: &mut impl crate::Emitter, destination: &str, coroutine: &str) {
    emitter.emit_load_from_address(destination, coroutine, FIBER_STATE_OFFSET as usize);
}

/// Loads a typed lifecycle value into a register for a runtime helper argument.
pub fn emit_load_state_value(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    state: CoroutineState,
) {
    emitter.emit_load_int_immediate(destination, state.raw());
}

/// Stores a typed coroutine lifecycle state.
pub fn emit_store_state(
    emitter: &mut impl crate::Emitter,
    coroutine: &str,
    scratch: &str,
    state: CoroutineState,
) {
    emitter.emit_load_int_immediate(scratch, state.raw());
    emitter.emit_store_to_address(scratch, coroutine, FIBER_STATE_OFFSET as usize);
}

/// Compares an already loaded lifecycle word with a typed state.
pub fn emit_compare_loaded_state(
    emitter: &mut impl crate::Emitter,
    loaded: &str,
    state: CoroutineState,
) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("cmp {loaded}, #{}", state.raw())), // compare the loaded lifecycle with the selected semantic state
        Arch::X86_64 => emitter.instruction(&format!("cmp {loaded}, {}", state.raw())), // compare the loaded lifecycle with the selected semantic state
    }
}

/// Loads a scalar or pointer coroutine field.
pub fn emit_load_field(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    coroutine: &str,
    field: CoroutineField,
) {
    emitter.emit_load_from_address(destination, coroutine, field.offset());
}

/// Stores a scalar or pointer coroutine field.
pub fn emit_store_field(
    emitter: &mut impl crate::Emitter,
    source: &str,
    coroutine: &str,
    field: CoroutineField,
) {
    emitter.emit_store_to_address(source, coroutine, field.offset());
}

/// Loads a generator scalar field.
pub fn emit_load_generator_field(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    generator: &str,
    field: GeneratorField,
) {
    emitter.emit_load_from_address(destination, generator, field.offset());
}

/// Stores a generator scalar field.
pub fn emit_store_generator_field(
    emitter: &mut impl crate::Emitter,
    source: &str,
    generator: &str,
    field: GeneratorField,
) {
    emitter.emit_store_to_address(source, generator, field.offset());
}

/// Loads one boxed start argument by its checked compile-time index.
pub fn emit_load_start_argument(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    coroutine: &str,
    index: usize,
) {
    debug_assert!(index < MAX_START_ARGUMENTS);
    emitter.emit_load_from_address(
        destination,
        coroutine,
        FIBER_START_ARGS_OFFSET as usize + index * 8,
    );
}

/// Stores one boxed start argument by its checked compile-time index.
pub fn emit_store_start_argument(
    emitter: &mut impl crate::Emitter,
    source: &str,
    coroutine: &str,
    index: usize,
) {
    debug_assert!(index < MAX_START_ARGUMENTS);
    emitter.emit_store_to_address(
        source,
        coroutine,
        FIBER_START_ARGS_OFFSET as usize + index * 8,
    );
}

/// Loads one boxed start argument by a runtime-checked logical index.
pub fn emit_load_indexed_start_argument(
    emitter: &mut impl crate::Emitter,
    destination: &str,
    coroutine: &str,
    index: &str,
    scratch: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {scratch}, {coroutine}, #{FIBER_START_ARGS_OFFSET}")); // select the coroutine start-argument region
            emitter.instruction(&format!("ldr {destination}, [{scratch}, {index}, lsl #3]")); // load the checked boxed start argument
        }
        Arch::X86_64 => {
            emitter.instruction(&format!(
                "mov {destination}, QWORD PTR [{coroutine} + {index} * 8 + {FIBER_START_ARGS_OFFSET}]"
            ));                                                                 // load the checked boxed start argument
        }
    }
}

/// Loads the complete native coroutine payload size.
pub fn emit_load_payload_bytes(emitter: &mut impl crate::Emitter, destination: &str) {
    emitter.emit_load_int_immediate(destination, i64::from(FIBER_OBJECT_SIZE));
}

/// Loads the coroutine transfer value without changing its owner.
pub fn emit_borrow_transfer(emitter: &mut impl crate::Emitter, fiber: &str, destination: &str) {
    emitter.emit_load_from_address(destination, fiber, FIBER_TRANSFER_VALUE_OFFSET as usize);
}

/// Publishes a prepared value into the transfer slot. The caller supplies its owner.
pub fn emit_publish_transfer(emitter: &mut impl crate::Emitter, fiber: &str, value: &str) {
    emitter.emit_store_to_address(value, fiber, FIBER_TRANSFER_VALUE_OFFSET as usize);
}

/// Clears the unused high word of the transfer slot after a terminal publication.
pub fn emit_clear_transfer_high(emitter: &mut impl crate::Emitter, fiber: &str) {
    emitter.emit_store_zero_to_address(fiber, FIBER_TRANSFER_VALUE_OFFSET as usize + 8);
}

/// Clears both words after the transfer owner leaves the coroutine.
pub fn emit_clear_transfer(emitter: &mut impl crate::Emitter, fiber: &str) {
    emitter.emit_store_zero_to_address(fiber, FIBER_TRANSFER_VALUE_OFFSET as usize);
    emit_clear_transfer_high(emitter, fiber);
}

/// Moves the transfer owner out of the coroutine and leaves the slot empty.
pub fn emit_take_transfer(emitter: &mut impl crate::Emitter, fiber: &str, destination: &str) {
    emit_borrow_transfer(emitter, fiber, destination);
    emit_clear_transfer(emitter, fiber);
}

/// Parks an independently owned exception in the coroutine.
pub fn emit_publish_pending_throw(emitter: &mut impl crate::Emitter, fiber: &str, value: &str) {
    emitter.emit_store_to_address(value, fiber, FIBER_PENDING_THROW_OFFSET as usize);
}

/// Moves a parked exception to the caller, branching away when no owner was parked.
pub fn emit_take_pending_throw(
    emitter: &mut impl crate::Emitter, fiber: &str, destination: &str, absent: &str,
) {
    emitter.emit_load_from_address(destination, fiber, FIBER_PENDING_THROW_OFFSET as usize);
    match emitter.arch() {
        crate::Arch::AArch64 => emitter.instruction(&format!("cbz {destination}, {absent}")), // a null slot has no exception owner
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("test {destination}, {destination}")); // inspect the loaded exception pointer
            emitter.instruction(&format!("je {absent}"));                       // a null slot has no exception owner
        }
    }
    emitter.emit_store_zero_to_address(fiber, FIBER_PENDING_THROW_OFFSET as usize);
}

/// Publishes the borrowed marker while the force-close caller holds its owner.
pub fn emit_publish_force_close(emitter: &mut impl crate::Emitter, fiber: &str, marker: &str) {
    emitter.emit_store_to_address(marker, fiber, FORCE_CLOSE_OFFSET as usize);
}

/// Unpublishes the marker before the force-close caller releases its owner.
pub fn emit_clear_force_close(emitter: &mut impl crate::Emitter, fiber: &str) {
    emitter.emit_store_zero_to_address(fiber, FORCE_CLOSE_OFFSET as usize);
}

/// Borrows the marker while preparing the coroutine's independent pending-throw owner.
pub fn emit_borrow_force_close(emitter: &mut impl crate::Emitter, fiber: &str, destination: &str) {
    emitter.emit_load_from_address(destination, fiber, FORCE_CLOSE_OFFSET as usize);
}

/// Branches when the borrowed force-close marker is absent.
pub fn emit_branch_without_force_close(emitter: &mut impl crate::Emitter, fiber: &str, done: &str) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emit_borrow_force_close(emitter, fiber, "x9");
            emitter.instruction(&format!("cbz x9, {done}"));                    // continue when no cancellation marker is installed
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("cmp QWORD PTR [{fiber} + {FORCE_CLOSE_OFFSET}], 0")); // inspect the borrowed marker
            emitter.instruction(&format!("je {done}"));                         // continue when no cancellation marker is installed
        }
    }
}

/// An owned boxed value stored in a Generator coroutine.
#[derive(Clone, Copy)]
pub enum GeneratorOwner {
    /// Last yielded key.
    Key,
    /// Last yielded value.
    Value,
    /// Value returned by the body.
    Return,
}

impl GeneratorOwner {
    /// Resolves the storage slot inside the native Generator payload.
    fn offset(self) -> usize {
        match self {
            Self::Key => GEN_LAST_KEY_OFFSET as usize,
            Self::Value => GEN_LAST_VALUE_OFFSET as usize,
            Self::Return => GEN_RETURN_VALUE_OFFSET as usize,
        }
    }

    /// Reads the boxed owner without changing the Generator.
    pub fn emit_borrow(self, emitter: &mut impl crate::Emitter, generator: &str, destination: &str) {
        emitter.emit_load_from_address(destination, generator, self.offset());
    }

    /// Lends the caller an independent reference to a boxed Generator slot.
    pub fn emit_retain(self, emitter: &mut impl crate::Emitter, generator: &str) {
        self.emit_borrow(emitter, generator, emitter.int_result_reg());
        emitter.emit_call_label("__rt_incref");
    }

    /// Returns an independent owner through the tail call used by a Generator accessor.
    pub fn emit_tail_retain(self, emitter: &mut impl crate::Emitter, generator: &str) {
        self.emit_borrow(emitter, generator, emitter.int_result_reg());
        emitter.emit_jump("__rt_incref");
    }

    /// Publishes an owner into a fresh Generator slot.
    pub fn emit_publish(self, emitter: &mut impl crate::Emitter, generator: &str, value: &str) {
        emitter.emit_store_to_address(value, generator, self.offset());
    }

    /// Publishes the new owner before retiring the old one, which can run PHP.
    pub fn emit_replace(
        self, emitter: &mut impl crate::Emitter, generator: &str, value: &str, previous: &str,
    ) {
        self.emit_borrow(emitter, generator, previous);
        self.emit_publish(emitter, generator, value);
        emitter.emit_reg_move(emitter.int_result_reg(), previous);
        emitter.emit_call_label("__rt_decref_mixed");
    }
}

/// Switches a coroutine and retires the boxed result when its value is not needed.
pub fn emit_ignore_switch_result(emitter: &mut impl crate::Emitter, switch: &str) {
    emitter.emit_call_label(switch);
    crate::values::mixed_transfer::emit_discard_owned_box(emitter);
}

/// Stages the incoming key while replacing the previous yielded value can run PHP.
pub struct GeneratorYieldKey;

impl GeneratorYieldKey {
    const SLOT: usize = crate::owner_records::RECORD_BYTES;
    const BYTES: usize = Self::SLOT + 16;

    /// Roots the incoming key, including a null slot for an implicit key.
    pub fn emit_stage(emitter: &mut impl Emitter, key: &str) {
        emitter.emit_reserve_temporary_stack(Self::BYTES);
        emitter.emit_store_to_sp(key, Self::SLOT);
        let address = emitter.tertiary_scratch_reg();
        emitter.emit_temporary_stack_address(address, Self::SLOT);
        crate::owner_records::publish_stack(emitter, address, 0, crate::owner_records::Context {
            head: crate::exception_state::CALL_FRAME_CHAIN.symbol(),
            cleanup: "__rt_cleanup_call_operand_owner",
            visitor: "__rt_gc_operand_frame_owners",
        });
    }

    /// Detaches the rooted key into the result register before it is published or defaulted.
    pub fn emit_take(emitter: &mut impl Emitter) {
        crate::frame_owners::emit_take_stack(emitter, crate::RecordOffset::new(Self::SLOT));
        emitter.emit_temporary_stack_address(emitter.secondary_scratch_reg(), 0);
        crate::owner_records::unlink_record(emitter, crate::exception_state::CALL_FRAME_CHAIN.symbol());
        emitter.emit_release_temporary_stack(Self::BYTES);
    }
}

/// Allocates and initializes the coroutine payload and the first frame of its native stack.
pub fn emit_payload_and_stack(emitter: &mut impl Emitter) {
    let initial_frame_bytes = initial_frame_bytes(emitter.arch());
    let initial_entry_offset = initial_entry_offset(emitter.arch());
    match emitter.arch() {
        Arch::AArch64 => emit_arm64(emitter, initial_frame_bytes, initial_entry_offset),
        Arch::X86_64 => emit_x86_64(emitter, initial_frame_bytes, initial_entry_offset),
    }
}

/// Emits the AArch64 payload and initial native stack in the constructor's saved registers.
fn emit_arm64(
    emitter: &mut impl Emitter,
    initial_frame_bytes: i32,
    initial_entry_offset: i32,
) {
    // -- allocate the Fiber object payload --
    emitter.instruction(&format!("mov x0, #{}", FIBER_OBJECT_SIZE));            // size in bytes for the Fiber object payload
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::OBJECT_KIND); // allocate and classify the Fiber object payload
    emitter.instruction("mov x21, x0");                                         // x21 = Fiber object pointer (kept until return)
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new Fiber object to its PHP object handle (x0 still holds it)
    emitter.instruction("str x20, [x21]");                                      // store the runtime class_id at the object header

    // -- zero-initialise every Fiber field before populating the meaningful ones --
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_STATE_OFFSET));   // state placeholder (overwritten below with NotStarted)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_STACK_BASE_OFFSET)); // stack_base placeholder (overwritten after stack alloc)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_STACK_TOP_OFFSET)); // stack_top placeholder (overwritten after stack alloc)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_STACK_SIZE_OFFSET)); // stack_size placeholder (overwritten after stack alloc)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_SAVED_SP_OFFSET)); // saved_sp placeholder (overwritten after fake-frame setup)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_CALLABLE_OFFSET)); // callable.lo placeholder (overwritten with x19 below)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_CALLABLE_WRAPPER_OFFSET)); // callable wrapper placeholder (overwritten with x22 below)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_CALLER_OFFSET));  // caller starts NULL (no resumer until start/resume)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_TRANSFER_VALUE_OFFSET)); // transfer_value.lo cleared
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_TRANSFER_VALUE_OFFSET + 8)); // transfer_value.hi cleared
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_PENDING_THROW_OFFSET)); // pending_throw cleared
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_OWN_EXC_HEAD_OFFSET)); // own_exc_head cleared (no installed handlers yet)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_OWN_CALL_FRAME_OFFSET)); // own_call_frame cleared (no activation records on the fresh fiber stack yet)
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_OWN_MAGIC_SET_GUARD_OFFSET)); // no active magic-set recursion guard on a fresh fiber
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_OWN_GC_RELEASE_SUPPRESSED_OFFSET)); // a fresh coroutine has no suspended deep release
    for i in 0..FIBER_START_ARGS_MAX {
        emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_START_ARGS_OFFSET + i * 8)); // start_args[i] cleared
    }
    emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_START_ARG_COUNT_OFFSET)); // start_arg_count cleared until Fiber::start() copies values
    for i in 0..FIBER_FLOAT_ARGS_MAX {
        emitter.instruction(&format!("str xzr, [x21, #{}]", FIBER_FLOAT_ARGS_OFFSET + i * 8)); // clear reserved legacy float slot storage
    }
    // user_arg_max defaults to FIBER_START_ARGS_MAX so start() may fill every
    // visible start_args slot. Captures now live in callable descriptors.
    emitter.instruction(&format!("mov x9, #{}", FIBER_START_ARGS_MAX));         // default user_arg_max = full slot count
    emitter.instruction(&format!("str x9, [x21, #{}]", FIBER_USER_ARG_MAX_OFFSET)); // user_arg_max stored on the freshly built fiber

    // -- record the captured callable --
    emitter.instruction(&format!("str x19, [x21, #{}]", FIBER_CALLABLE_OFFSET)); // callable.lo = descriptor pointer
    emitter.instruction(&format!("str x22, [x21, #{}]", FIBER_CALLABLE_WRAPPER_OFFSET)); // callable wrapper = Fiber entry ABI adapter

    // -- allocate the per-fiber stack via mmap; alloc returns base/top/total --
    emitter.instruction(&format!("mov x0, #{}", DEFAULT_FIBER_STACK_BYTES));    // request the default usable fiber stack size in bytes
    emitter.instruction("bl __rt_fiber_alloc_stack");                           // x0 = stack_base (mapping start), x1 = stack_top, x2 = total mapped length
    emitter.instruction("cbz x0, __rt_fiber_construct_stack_failed");           // abort construction if mmap failed instead of writing a fake frame at NULL
    emitter.instruction(&format!("str x0, [x21, #{}]", FIBER_STACK_BASE_OFFSET)); // stack_base = mmap mapping start (includes the guard page)
    emitter.instruction(&format!("str x1, [x21, #{}]", FIBER_STACK_TOP_OFFSET)); // stack_top = initial SP target (16-byte aligned high address)
    emitter.instruction(&format!("str x2, [x21, #{}]", FIBER_STACK_SIZE_OFFSET)); // stack_size = total mapped length, needed verbatim by munmap on free

    // -- carve out a fake initial frame at the very top of the stack --
    emitter.instruction(&format!("sub x10, x1, #{}", initial_frame_bytes));     // x10 = initial saved_sp (room for the switch save area)
    emitter.instruction(&format!("str x10, [x21, #{}]", FIBER_SAVED_SP_OFFSET)); // saved_sp points at the bottom of the fake frame

    // -- zero the fake frame so callee-saved registers come back as zero on first switch --
    emitter.instruction("mov x11, x10");                                        // x11 = cursor through the fake frame
    emitter.instruction(&format!("mov x12, #{}", initial_frame_bytes / 16));    // number of 16-byte chunks to zero
    emitter.label("__rt_fiber_construct_zero_loop");
    emitter.instruction("stp xzr, xzr, [x11], #16");                            // zero a 16-byte slice and advance the cursor
    emitter.instruction("subs x12, x12, #1");                                   // decrement the chunk counter
    emitter.instruction("b.ne __rt_fiber_construct_zero_loop");                 // continue until the entire frame is zero

    // -- install __rt_fiber_entry as the saved x30 so the first switch returns into it --
    abi::emit_symbol_address(emitter, "x9", "__rt_fiber_entry");                // x9 = absolute address of the entry trampoline
    emitter.instruction(&format!("str x9, [x10, #{}]", initial_entry_offset));  // saved x30 slot = entry trampoline address
}

/// Emits the X86_64 payload and initial native stack in the constructor's saved registers.
fn emit_x86_64(
    emitter: &mut impl Emitter,
    initial_frame_bytes: i32,
    initial_entry_offset: i32,
) {
    // -- allocate the Fiber object payload --
    emitter.instruction(&format!("mov rax, {}", FIBER_OBJECT_SIZE));            // size in bytes for the Fiber object payload
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::OBJECT_KIND); // allocate and classify the Fiber object payload
    emitter.instruction("mov r14, rax");                                        // r14 = Fiber object pointer kept until return
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new Fiber object to its PHP object handle (rax still holds it)
    emitter.instruction("mov QWORD PTR [r14], r13");                            // store the runtime class_id at the object header

    // -- zero-initialise every Fiber field before populating meaningful ones --
    emitter.instruction("lea r10, [r14 + 8]");                                  // r10 = first runtime-managed Fiber field after class_id
    emitter.instruction(&format!("mov r11, {}", (FIBER_OBJECT_SIZE - 8) / 8));  // r11 = number of qword fields to clear
    emitter.label("__rt_fiber_construct_zero_object_loop");
    emitter.instruction("mov QWORD PTR [r10], 0");                              // clear the current runtime-managed Fiber qword field
    emitter.instruction("add r10, 8");                                          // advance to the next qword field
    emitter.instruction("sub r11, 1");                                          // consume one field from the clear count
    emitter.instruction("jne __rt_fiber_construct_zero_object_loop");           // continue until every runtime-managed field is zeroed

    emitter.instruction(&format!("mov r10, {}", FIBER_START_ARGS_MAX));         // default user_arg_max = full slot count
    emitter.instruction(&format!("mov QWORD PTR [r14 + {}], r10", FIBER_USER_ARG_MAX_OFFSET)); // user_arg_max stored on the freshly built fiber
    emitter.instruction(&format!("mov QWORD PTR [r14 + {}], r12", FIBER_CALLABLE_OFFSET)); // callable.lo = descriptor pointer
    emitter.instruction(&format!("mov QWORD PTR [r14 + {}], r15", FIBER_CALLABLE_WRAPPER_OFFSET)); // callable wrapper = Fiber entry ABI adapter

    // -- allocate the per-fiber stack via mmap; alloc returns base/top/total --
    emitter.instruction(&format!("mov edi, {}", DEFAULT_FIBER_STACK_BYTES));    // request the default usable fiber stack size in bytes
    emitter.instruction("call __rt_fiber_alloc_stack");                         // rax = stack_base, rdx = stack_top, rcx = total mapped length
    emitter.instruction("test rax, rax");                                       // did mmap return a real stack mapping?
    emitter.instruction("jz __rt_fiber_construct_stack_failed");                // abort construction before writing a fake frame at NULL
    emitter.instruction(&format!("mov QWORD PTR [r14 + {}], rax", FIBER_STACK_BASE_OFFSET)); // stack_base = mmap mapping start
    emitter.instruction(&format!("mov QWORD PTR [r14 + {}], rdx", FIBER_STACK_TOP_OFFSET)); // stack_top = initial SP target
    emitter.instruction(&format!("mov QWORD PTR [r14 + {}], rcx", FIBER_STACK_SIZE_OFFSET)); // stack_size = total mapped length

    // -- carve out and zero a fake initial frame at the top of the stack --
    emitter.instruction(&format!("lea r10, [rdx - {}]", initial_frame_bytes));  // r10 = initial saved_sp for the switch restore path
    emitter.instruction(&format!("mov QWORD PTR [r14 + {}], r10", FIBER_SAVED_SP_OFFSET)); // saved_sp points at the fake switch frame
    emitter.instruction("mov r11, r10");                                        // r11 = cursor through the fake frame
    emitter.instruction(&format!("mov rcx, {}", initial_frame_bytes / 8));      // rcx = number of qwords to zero in the fake frame
    emitter.label("__rt_fiber_construct_zero_frame_loop");
    emitter.instruction("mov QWORD PTR [r11], 0");                              // zero one saved-register or saved-return slot
    emitter.instruction("add r11, 8");                                          // advance to the next fake-frame qword
    emitter.instruction("sub rcx, 1");                                          // consume one fake-frame qword
    emitter.instruction("jne __rt_fiber_construct_zero_frame_loop");            // continue until the fake frame is zeroed
    abi::emit_symbol_address(emitter, "r11", "__rt_fiber_entry");              // r11 = absolute address of the entry trampoline
    emitter.instruction(&format!("mov QWORD PTR [r10 + {}], r11", initial_entry_offset)); // saved return address = entry trampoline
}

/// Allocates a one-word unwind sentinel without assigning it a PHP object handle.
pub fn emit_unwind_marker(emitter: &mut impl crate::Emitter) {
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::OBJECT_KIND);
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction("mov x9, #-3");                                 // keep the sentinel outside catchable PHP class ids
            emitter.instruction("str x9, [x0]");                                // publish the one-word marker payload
        }
        crate::Arch::X86_64 => {
            emitter.instruction("mov QWORD PTR [rax], -3");                     // publish the one-word marker payload
        }
    }
}

/// Allocates an Error throwable owner and transfers three staged words from the current stack.
pub fn emit_compact_error(emitter: &mut impl crate::Emitter) {
    crate::values::throwable_storage::emit_allocate(emitter);
    // -- store the class and immutable message metadata in their existing order --
    for offset in [0, 8, 16] {
        match emitter.arch() {
            crate::Arch::AArch64 => {
                emitter.instruction(&format!("ldr x9, [sp, #{offset}]"));       // recover one staged error word
                emitter.instruction(&format!("str x9, [x0, #{offset}]"));       // publish the word in the compact payload
            }
            crate::Arch::X86_64 => {
                emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {offset}]")); // recover one staged error word
                emitter.instruction(&format!("mov QWORD PTR [rax + {offset}], r10")); // publish the word in the compact payload
            }
        }
    }
    let payload = emitter.int_result_reg();
    crate::values::throwable_storage::emit_default_code(emitter, payload);
    crate::values::throwable_storage::emit_empty_previous(emitter, payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Initial Fiber frames keep their target alignment and trampoline placement.
    #[test]
    fn initial_fiber_frame_geometry_is_self_consistent() {
        for arch in [Arch::AArch64, Arch::X86_64] {
            let bytes = initial_frame_bytes(arch);
            let entry = initial_entry_offset(arch);
            assert_eq!(bytes % 8, 0);
            assert!(entry >= 0);
            assert!(entry + 8 <= bytes);
        }
        assert_eq!(AARCH64_SWITCH_SAVE_BYTES % 16, 0);
        assert_eq!(X86_64_INITIAL_FRAME_BYTES, X86_64_SWITCH_SAVE_BYTES + 8);
        assert!(DEFAULT_FIBER_STACK_BYTES > AARCH64_SWITCH_SAVE_BYTES);
    }

    /// Native coroutine fields remain inside the single payload owned by Memoir.
    #[test]
    fn coroutine_payload_geometry_is_self_consistent() {
        assert_eq!(FIBER_OBJECT_SIZE, FIBER_OWN_GC_RELEASE_SUPPRESSED_OFFSET + 8);
        assert_eq!(
            FIBER_USER_ARG_MAX_OFFSET,
            FIBER_START_ARGS_OFFSET + FIBER_START_ARGS_MAX * 8
        );
        assert_eq!(MAX_START_ARGUMENTS, FIBER_START_ARGS_MAX as usize);
        assert!(GEN_LAST_KEY_OFFSET >= FIBER_FLOAT_ARGS_OFFSET);
        assert!(GEN_DELEGATED_ITER_OFFSET + 8 <= FIBER_OWN_MAGIC_SET_GUARD_OFFSET);
        assert!(FORCE_CLOSE_OFFSET + 8 <= FIBER_OWN_MAGIC_SET_GUARD_OFFSET);
    }
}
