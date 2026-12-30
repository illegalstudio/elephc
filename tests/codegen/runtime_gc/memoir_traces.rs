//! Purpose: exercise compiled array ownership with reproducible generated PHP.
//! Called from: the runtime codegen integration suite.
//! Key details: keep mutations that cover new ownership transitions and compare every read.

use crate::support::compile_and_run_with_heap_debug;
use std::collections::BTreeSet;
use std::fmt::Write;

/// Mutate traces while recording whether the array being changed is still shared.
#[test]
fn test_memoir_generated_cow_traces() {
    let mut corpus = vec![vec![0u8, 1, 2, 3, 4, 5]];
    let mut coverage = BTreeSet::new();
    let mut seed = 0x75af9341u32;
    let mut php = String::from("<?php\n");
    let mut expected = String::new();
    for _ in 0..128 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let mut candidate = corpus[seed as usize % corpus.len()].clone();
        let i = (seed >> 8) as usize % candidate.len();
        candidate[i] = ((seed >> 16) % 6) as u8;
        let mut values = [1, 2];
        let mut shared = false;
        let mut previous = 6;
        let mut program = String::from("$a = [1]; $b = [2];\n");
        let mut oracle = String::new();
        let mut novel = false;
        for &op in &candidate {
            novel |= coverage.insert((previous, op, shared));
            previous = op;
            program.push_str(
                [
                    "$a = $b;",
                    "$b = $a;",
                    "$a[0] += 3;",
                    "$b[0] += 7;",
                    "$a = [5];",
                    "$b = [8];",
                ][op as usize],
            );
            match op {
                0 => values[0] = values[1],
                1 => values[1] = values[0],
                2 => values[0] += 3,
                3 => values[1] += 7,
                4 => values[0] = 5,
                _ => values[1] = 8,
            }
            shared = op < 2;
            program.push_str("echo $a[0], ',', $b[0], '|';\n");
            write!(oracle, "{},{}|", values[0], values[1]).unwrap();
        }
        if novel {
            corpus.push(candidate);
            php.push_str(&program);
            expected.push_str(&oracle);
        }
    }
    assert!(coverage.len() >= 40, "insufficient transition coverage");
    let out = compile_and_run_with_heap_debug(&php);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}
