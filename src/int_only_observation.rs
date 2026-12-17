//! Purpose:
//! The single list of ways a PHP int can be observed, and which of them keep an int in a raw
//! slot. It decides, in one place, when an integer that may overflow must stay boxed so it can
//! promote to float like php.
//!
//! Called from:
//! - `crate::ir_passes::checked_int_sink`, which classifies every use of a checked-arithmetic
//!   result through [`Observation::of_ir_use`].
//! - `crate::types::checker::ref_param_overflow`, which classifies every occurrence of a
//!   by-reference `int` parameter (and of the caller variables handed to it) through the AST
//!   variants, so a reference cell follows the rule a local follows.
//!
//! Key details:
//! - [`Observation::is_int_only`] is an exhaustive `match`: a new variant cannot be added
//!   without deciding it here, which is what stops locals and reference cells drifting apart.
//! - The two classifiers see different things (SSA uses of one result in the IR, syntactic
//!   contexts of one variable in the AST), so the enum names the CONTEXT and each side maps
//!   what it sees onto it. A context the AST side cannot prove is reported as `Other`, which is
//!   never int-only.
//! - Array index and comparison operands are int-only here as they are for a local: the checker
//!   types the read as `int`, so lowering loads it as a raw scalar and the slot proof accepts
//!   it (`checked_int_sink::accept_slot_reader`).

use crate::ir::Op;

/// A context in which a PHP int is observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Observation {
    /// `(int)$x`: php converts a promoted float back to an int itself.
    IntCast,
    /// A declared-return `int` boundary, which throws php's own `TypeError` on a float.
    ReturnBoundary,
    /// A store into concrete int storage (a raw local, static or reference cell).
    IntStore,
    /// Ownership traffic around a value, with no observation of its own.
    Scaffold,
    /// A statement-level `$x++` / `$x--`.
    StatementIncDec,
    /// `$x = $x op e` / `$x op= e` with `op` in `+ - *`.
    SelfUpdate,
    /// An operand of `<`, `>`, `<=`, `>=`, `==`, `!=`, `===`, `!==`.
    Comparison,
    /// `$a[$x]`, an implicit int conversion of the key.
    ArrayIndex,
    /// Output, a call argument, a return, a concatenation, a capture, a reference binding, a
    /// store into mixed storage, or anything else this classification cannot prove is an int.
    Other,
}

impl Observation {
    /// Returns whether an observation keeps the int in a raw slot with no box.
    pub(crate) fn is_int_only(self) -> bool {
        match self {
            Self::IntCast
            | Self::ReturnBoundary
            | Self::IntStore
            | Self::Scaffold
            | Self::StatementIncDec
            | Self::SelfUpdate
            | Self::Comparison
            | Self::ArrayIndex => true,
            Self::Other => false,
        }
    }

    /// Maps one IR use of a checked-arithmetic result onto its observation context.
    ///
    /// Only the opcode is classified here; the pass still checks the operand shape (the cast
    /// target, the storage representation) that makes the use an integer one.
    pub(crate) fn of_ir_use(op: Op) -> Self {
        match op {
            Op::Cast => Self::IntCast,
            Op::ReturnBoundaryMixedToInt => Self::ReturnBoundary,
            Op::StoreLocal | Op::StoreStaticLocal | Op::InitStaticLocal | Op::StoreRefCell => {
                Self::IntStore
            }
            Op::Acquire | Op::Release => Self::Scaffold,
            _ => Self::Other,
        }
    }
}
