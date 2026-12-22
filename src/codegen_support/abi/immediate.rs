//! Purpose:
//! Describes legal 64-bit integer immediate operands and materialization costs.
//!
//! Called from:
//! - EIR constant allocation and integer instruction selection.
//!
//! Key details:
//! - x86_64 ALU immediates sign-extend 32 bits; AArch64 has separate arithmetic
//!   and logical encodings. Never truncate a PHP integer to fit an instruction.

use crate::codegen_support::platform::Arch;

/// Integer operation whose right operand may have an immediate encoding.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ImmediateOp {
    Add, Sub, Mul, And, Or, Xor, Compare,
}

/// Legal mnemonic and assembler operand for a 64-bit operation.
pub(crate) struct IntImmediate {
    pub mnemonic: &'static str,
    pub operand: String,
}

/// Selects a legal immediate form, including add/sub inversion for negative values.
pub(crate) fn select_int_immediate(arch: Arch, op: ImmediateOp, value: i64) -> Option<IntImmediate> {
    use ImmediateOp::*;
    let mnemonic = match (arch, op) {
        (_, Add) => "add",
        (_, Sub) => "sub",
        (Arch::X86_64, Mul) => "imul",
        (Arch::AArch64, Mul) => return None,
        (_, And) => "and",
        (Arch::AArch64, Or) => "orr",
        (Arch::X86_64, Or) => "or",
        (Arch::AArch64, Xor) => "eor",
        (Arch::X86_64, Xor) => "xor",
        (_, Compare) => "cmp",
    };
    if arch == Arch::X86_64 {
        return i32::try_from(value).ok().map(|_| IntImmediate {
            mnemonic, operand: value.to_string(),
        });
    }
    if matches!(op, And | Or | Xor) {
        return aarch64_logical_immediate(value as u64).then(|| IntImmediate {
            mnemonic, operand: format!("#0x{:x}", value as u64),
        });
    }
    let magnitude = value.unsigned_abs();
    let operand = if magnitude <= 4095 {
        format!("#{magnitude}")
    } else if magnitude & 4095 == 0 && magnitude >> 12 <= 4095 {
        format!("#{}, lsl #12", magnitude >> 12)
    } else {
        return None;
    };
    let mnemonic = if value < 0 {
        match op { Add => "sub", Sub => "add", Compare => "cmn", _ => unreachable!() }
    } else {
        mnemonic
    };
    Some(IntImmediate { mnemonic, operand })
}

/// Recognizes a repeated, rotated nonempty run of ones in a power-of-two element.
pub(crate) fn aarch64_logical_immediate(bits: u64) -> bool {
    if bits == 0 || bits == u64::MAX { return false; }
    for width in [2, 4, 8, 16, 32, 64] {
        let mask = u64::MAX >> (64 - width);
        let element = bits & mask;
        let mut repeated = element;
        let mut shift = width;
        while shift < 64 {
            repeated |= element << shift;
            shift += width;
        }
        if repeated != bits { continue; }
        // Exactly two transitions in the circular element means one run of
        // ones and one run of zeros, including masks that wrap across bit zero.
        let rotated = (element >> 1) | ((element & 1) << (width - 1));
        if (element ^ rotated).count_ones() == 2 { return true; }
    }
    false
}

/// Estimates the existing integer loader's instruction cost, charging wide x86 moves twice.
pub(crate) fn int_materialization_cost(arch: Arch, value: i64) -> u32 {
    match arch {
        Arch::X86_64 => if i32::try_from(value).is_ok() { 1 } else { 2 },
        Arch::AArch64 => aarch64_int_load_plan(value).instruction_count(),
    }
}

/// One 16-bit wide-move step of an AArch64 immediate chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WideMoveStep {
    /// `movz`, `movn` or `movk`.
    pub mnemonic: &'static str,
    /// The 16-bit operand as written (already inverted for `movn`).
    pub operand: u16,
    /// The `lsl` amount: 0, 16, 32 or 48.
    pub shift: u32,
}

/// Shortest AArch64 recipe for loading a 64-bit integer into an `x` register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum A64IntLoad {
    /// `mov reg, #value` with a decimal value in [-65536, 65535].
    SmallMov(i64),
    /// `mov reg, #0x<bits>` where the pattern is a bitmask (logical) immediate.
    Bitmask(u64),
    /// A `movz`/`movn` first step followed by `movk` steps.
    Chain(Vec<WideMoveStep>),
}

impl A64IntLoad {
    /// Number of instructions the recipe expands to.
    pub(crate) fn instruction_count(&self) -> u32 {
        match self {
            A64IntLoad::SmallMov(_) | A64IntLoad::Bitmask(_) => 1,
            A64IntLoad::Chain(steps) => steps.len() as u32,
        }
    }
}

/// Builds the `movz` chain: one step per non-zero halfword, no zero seed.
fn movz_chain(uval: u64) -> Vec<WideMoveStep> {
    let mut steps = Vec::new();
    for shift in [0u32, 16, 32, 48] {
        let half = ((uval >> shift) & 0xFFFF) as u16;
        if half != 0 {
            let mnemonic = if steps.is_empty() { "movz" } else { "movk" };
            steps.push(WideMoveStep { mnemonic, operand: half, shift });
        }
    }
    steps
}

/// Builds the `movn` chain: one step per halfword that is not `0xffff`.
fn movn_chain(uval: u64) -> Vec<WideMoveStep> {
    let mut steps = Vec::new();
    for shift in [0u32, 16, 32, 48] {
        let half = ((uval >> shift) & 0xFFFF) as u16;
        if half != 0xFFFF {
            let step = if steps.is_empty() {
                WideMoveStep { mnemonic: "movn", operand: !half, shift }
            } else {
                WideMoveStep { mnemonic: "movk", operand: half, shift }
            };
            steps.push(step);
        }
    }
    steps
}

/// Chooses the shortest way to load `value` on AArch64: the small `mov` range, a one-instruction
/// chain, a single bitmask `mov`, or the shorter of the `movz` and `movn` chains (`movz` on a tie).
pub(crate) fn aarch64_int_load_plan(value: i64) -> A64IntLoad {
    if (-65536..=65535).contains(&value) {
        return A64IntLoad::SmallMov(value);
    }
    let uval = value as u64;
    let movz = movz_chain(uval);
    let movn = movn_chain(uval);
    let best = if movn.len() < movz.len() { movn } else { movz };
    if best.len() == 1 {
        return A64IntLoad::Chain(best);
    }
    if aarch64_logical_immediate(uval) {
        return A64IntLoad::Bitmask(uval);
    }
    A64IntLoad::Chain(best)
}
