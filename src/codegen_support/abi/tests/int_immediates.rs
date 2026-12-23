//! Purpose:
//! Regression tests for `emit_load_int_immediate`: exact emitted text, minimal instruction counts,
//! and value correctness of the AArch64 wide-immediate sequences.
//!
//! Called from:
//! - `crate::codegen_support::abi::tests` through Rust test harness
//!
//! Key details:
//! - A tiny evaluator interprets `mov`/`movz`/`movn`/`movk` so correctness never trusts the text.
//! - The bitmask predicate used by codegen is cross-checked against the in-tree encoder's.

use super::*;
use crate::codegen_support::abi::immediate::aarch64_logical_immediate;
use crate::linker::logical_immediate;

/// Emits `value` into `reg` on AArch64 and returns the instruction lines without indentation.
fn lines_for(reg: &str, value: i64) -> Vec<String> {
    let mut emitter = test_emitter();
    emit_load_int_immediate(&mut emitter, reg, value);
    emitter.output().lines().map(|line| line.trim().to_string()).collect()
}

/// Parses `#0x..`, `#-N` or `#N` into a 64-bit pattern.
fn parse_imm(text: &str) -> u64 {
    let text = text.trim().trim_start_matches('#');
    if let Some(hex) = text.strip_prefix("0x") {
        u64::from_str_radix(hex, 16).expect("hex immediate")
    } else {
        text.parse::<i64>().expect("decimal immediate") as u64
    }
}

/// Interprets one emitted load sequence into the final 64-bit register value.
fn evaluate(lines: &[String]) -> u64 {
    let mut reg = 0u64;
    for line in lines {
        let (op, rest) = line.split_once(' ').expect("instruction with operands");
        let operands: Vec<&str> = rest.split(',').map(str::trim).collect();
        let shift = operands.get(2).map_or(0, |text| {
            text.strip_prefix("lsl #").expect("lsl shift").parse::<u32>().expect("shift amount")
        });
        let value = parse_imm(operands[1]);
        match op {
            "mov" => reg = value,
            "movz" => reg = value << shift,
            "movn" => reg = !(value << shift),
            "movk" => reg = (reg & !(0xFFFFu64 << shift)) | (value << shift),
            other => panic!("unexpected mnemonic {other}"),
        }
    }
    reg
}

/// Independently computes the minimal instruction count the contract demands for `value`.
fn minimal_count(value: i64) -> usize {
    if (-65536..=65535).contains(&value) {
        return 1;
    }
    let uval = value as u64;
    let halves: Vec<u64> = (0..4).map(|i| (uval >> (16 * i)) & 0xFFFF).collect();
    let movz = halves.iter().filter(|&&h| h != 0).count();
    let movn = halves.iter().filter(|&&h| h != 0xFFFF).count();
    let best = movz.min(movn);
    if best == 1 || logical_immediate(uval, 64).is_some() {
        1
    } else {
        best
    }
}

/// Pins the exact AArch64 `x`-register text for the edge cases of the contract.
#[test]
fn test_aarch64_int_immediate_exact_sequences() {
    let cases: &[(i64, &[&str])] = &[
        (0, &["mov x9, #0"]),
        (65535, &["mov x9, #65535"]),
        (-1, &["mov x9, #-1"]),
        (-65536, &["mov x9, #-65536"]),
        (0x10000, &["movz x9, #0x1, lsl #16"]),
        (0x12345678, &["movz x9, #0x5678", "movk x9, #0x1234, lsl #16"]),
        (0x7ffffffffffffffe, &["mov x9, #0x7ffffffffffffffe"]),
        (0x7ffffffffffffffd, &["movn x9, #0x2", "movk x9, #0x7fff, lsl #48"]),
        (i64::MIN, &["movz x9, #0x8000, lsl #48"]),
        (i64::MAX, &["movn x9, #0x8000, lsl #48"]),
        (-65537, &["movn x9, #0x1, lsl #16"]),
        (0xffff0000ffff0000u64 as i64, &["mov x9, #0xffff0000ffff0000"]),
        (
            0x123456789abcdef0,
            &[
                "movz x9, #0xdef0",
                "movk x9, #0x9abc, lsl #16",
                "movk x9, #0x5678, lsl #32",
                "movk x9, #0x1234, lsl #48",
            ],
        ),
        (
            0xffff_0000_0002_0001u64 as i64,
            &["movz x9, #0x1", "movk x9, #0x2, lsl #16", "movk x9, #0xffff, lsl #48"],
        ),
    ];
    for (value, expected) in cases {
        assert_eq!(lines_for("x9", *value), *expected, "value {value:#x}");
        assert_eq!(lines_for("x9", *value).len(), minimal_count(*value), "count for {value:#x}");
    }
}

/// Non-`x` AArch64 registers and x86_64 keep their previous sequences byte for byte.
#[test]
fn test_int_immediate_other_registers_are_unchanged() {
    assert_eq!(
        lines_for("w9", 0x10000),
        ["movz w9, #0x0", "movk w9, #0x1, lsl #16"]
    );
    assert_eq!(
        lines_for("w9", 0x12345678),
        ["movz w9, #0x5678", "movk w9, #0x1234, lsl #16"]
    );
    let mut x86 = test_emitter_x86();
    emit_load_int_immediate(&mut x86, "rax", 0x7ffffffffffffffd);
    emit_load_int_immediate(&mut x86, "rax", 0x10000);
    assert_eq!(
        x86.output(),
        "    mov rax, 9223372036854775805\n    mov rax, 65536\n"
    );
}

/// Evaluates the emitted sequences for edge and pseudo-random values and compares the result.
#[test]
fn test_aarch64_int_immediates_evaluate_to_the_value() {
    let mut values: Vec<i64> = vec![
        0, 1, -1, 65535, 65536, -65536, -65537, 0x10000, 0x12345678, 0x7ffffffffffffffe,
        0x7ffffffffffffffd, i64::MIN, i64::MAX, i64::MIN + 1, 0xffff0000ffff0000u64 as i64,
        0x123456789abcdef0, 0x0000ffff0000ffff, 0xffff_0000_0002_0001u64 as i64, 4294967296,
        -281474976710657, 0x00ff00ff00ff00ff, 0x8000_0000, -0x8000_0000, 0x1_0000_0001,
    ];
    let mut state = 0x9e3779b97f4a7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..40 {
        let mut word = next();
        // Force some halfwords to the 0x0000 / 0xffff extremes the movn and movz chains exploit.
        for half in 0..4u32 {
            match next() % 4 {
                0 => word &= !(0xFFFFu64 << (16 * half)),
                1 => word |= 0xFFFFu64 << (16 * half),
                _ => {}
            }
        }
        values.push(word as i64);
    }
    assert!(values.len() >= 40);
    for value in values {
        let lines = lines_for("x10", value);
        assert_eq!(evaluate(&lines), value as u64, "value {value:#x}: {lines:?}");
        assert_eq!(lines.len(), minimal_count(value), "count for {value:#x}: {lines:?}");
        if lines.len() == 1 && lines[0].starts_with("mov x10, #0x") {
            assert!(
                logical_immediate(parse_imm(lines[0].rsplit(", ").next().unwrap()), 64).is_some(),
                "{value:#x} emitted as a bitmask mov but the encoder rejects it"
            );
        }
    }
}

/// The compiler's bitmask predicate agrees with the in-tree encoder's on every bitmask pattern
/// and on pseudo-random values.
#[test]
fn test_bitmask_predicates_agree() {
    for size in [2u32, 4, 8, 16, 32, 64] {
        for ones in 1..size {
            for rot in 0..size {
                let run = (1u64 << ones) - 1;
                let mask = if size == 64 { u64::MAX } else { (1u64 << size) - 1 };
                let element = if rot == 0 {
                    run
                } else {
                    ((run << rot) | (run >> (size - rot))) & mask
                };
                let mut pattern = 0u64;
                let mut shift = 0;
                while shift < 64 {
                    pattern |= element << shift;
                    shift += size;
                }
                assert!(aarch64_logical_immediate(pattern), "{pattern:#x}");
                assert!(logical_immediate(pattern, 64).is_some(), "{pattern:#x}");
            }
        }
    }
    let mut state = 0x1234_5678_9abc_def1u64;
    for _ in 0..20000 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        for candidate in [state, state & (state >> 3), state | (state << 5), !state] {
            assert_eq!(
                aarch64_logical_immediate(candidate),
                logical_immediate(candidate, 64).is_some(),
                "{candidate:#x}"
            );
        }
    }
}
