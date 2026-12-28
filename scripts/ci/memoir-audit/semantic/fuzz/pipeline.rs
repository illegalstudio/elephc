//! Purpose: turn ownership traces into runnable PHP with a separate Rust oracle.
//! Called from: pipeline.sh with generated inputs or saved libFuzzer corpus files.
//! Key details: each step exposes all live aliases before and after mutations.

use std::{env, fmt::Write, fs, path::Path, process::Command};

/// Generate valid operations with fixed bounds so neither backend depends on PHP warnings.
fn program(bytes: &[u8]) -> (String, String) {
    let mut php = String::from("<?php\n$a=[1,2]; $b=$a; $c=$b;\n");
    let mut expected = String::new();
    let mut state = [[1u32, 2]; 3];
    for &byte in bytes.iter().take(32) {
        let i = (byte as usize >> 3) % 3;
        let j = (i + 1 + (byte as usize >> 7)) % 3;
        let k = (byte as usize >> 5) & 1;
        let n = 1 + (byte as u32 >> 4);
        let [a, b] = [i, j].map(|idx| ["$a", "$b", "$c"][idx]);
        match byte & 7 {
            0 | 1 => {
                writeln!(php, "{a}={b};").unwrap();
                state[i] = state[j];
            }
            2 | 3 => {
                writeln!(php, "{a}[{k}]+={n};").unwrap();
                state[i][k] += n;
            }
            4 => {
                writeln!(php, "{a}=[{n},{b}[{k}]];").unwrap();
                state[i] = [n, state[j][k]];
            }
            5 => {
                writeln!(php, "$tmp={a}; {a}={b}; {b}=$tmp; unset($tmp);").unwrap();
                state.swap(i, j);
            }
            6 => {
                writeln!(php, "{a}[{k}]={b}[{k}];").unwrap();
                state[i][k] = state[j][k];
            }
            _ => {
                writeln!(php, "unset({a}); {a}=[1,2];").unwrap();
                state[i] = [1, 2];
            }
        }
        for (var, [left, right]) in ["$a", "$b", "$c"].into_iter().zip(state) {
            writeln!(php, "echo {var}[0], ',', {var}[1], '|';").unwrap();
            write!(expected, "{left},{right}|").unwrap();
        }
    }
    php.push_str("unset($a,$b,$c);\n");
    (php, expected)
}

/// Compare the real compiler, assembler, linker and runtime with the reference state.
fn check(compiler: &str, dir: &Path, input: &[u8]) {
    let (source, expected) = program(input);
    let path = dir.join("trace.php");
    fs::write(&path, &source).unwrap();
    fs::write(dir.join("input"), input).unwrap();
    for opt in ["on", "off"] {
        let binary = dir.join(format!("trace-{opt}"));
        let build = Command::new(compiler)
            .arg("build")
            .arg(&path)
            .args(["--heap-debug", "--heap-size", "8388608", "--ir-opt", opt, "-o"])
            .arg(&binary)
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "{source}\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let result = Command::new(&binary).output().unwrap();
        let log = String::from_utf8_lossy(&result.stderr);
        assert!(
            result.status.success() && log.contains("HEAP DEBUG: leak summary: clean"),
            "ir-opt={opt} {source}\n{log}"
        );
        assert_eq!(
            String::from_utf8_lossy(&result.stdout),
            expected,
            "ir-opt={opt} {source}"
        );
    }
}

/// Always include the seed that visits each operation. Permit replay without a generator.
fn main() {
    let mut args = env::args().skip(1);
    let compiler = args.next().unwrap();
    let dir = args.next().unwrap();
    let dir = Path::new(&dir);
    let inputs = args.collect::<Vec<_>>();
    if inputs.is_empty() {
        let mut seed = u64::from_str_radix(
            &env::var("GITHUB_SHA").unwrap_or_else(|_| "123456789abcdef0".into())[..16],
            16,
        )
        .unwrap()
            | 1;
        for i in 0..8 {
            let bytes = std::array::from_fn::<_, 16, _>(|j| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                if i == 0 {
                    j as u8
                } else {
                    seed as u8
                }
            });
            check(&compiler, dir, &bytes);
        }
    } else {
        for path in inputs {
            check(&compiler, dir, &fs::read(path).unwrap());
        }
    }
}
