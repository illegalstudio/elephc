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

/// Exercise distinct PHP lifetimes with a shared state and a numeric output oracle.
fn lifetimes(bytes: &[u8]) -> (String, String) {
    let mut php = String::from(r#"<?php
class TraceBox { public function __construct(public int $n) {} }
function traceValues(int $n): Generator { yield $n; yield $n + 1; }
$obj = new TraceBox(1);
$alias = $obj;
$x = 2;
$ref =& $x;
"#);
    let mut expected = String::new();
    let (mut object, mut scalar) = (1u32, 2u32);
    for &byte in bytes.iter().take(16) {
        let n = 1 + u32::from(byte >> 3);
        match byte % 6 {
            0 => {
                writeln!(php, "$alias->n += {n};").unwrap();
                object += n;
            }
            1 => {
                writeln!(php, "$ref += {n};").unwrap();
                scalar += n;
            }
            2 => {
                writeln!(php, "$f = function() use ($obj): int {{ return $obj->n + {n}; }}; echo $f(), '|'; unset($f);").unwrap();
                write!(expected, "{}|", object + n).unwrap();
            }
            3 => {
                writeln!(php, "try {{ throw new Exception('e{n}'); }} catch (Exception $e) {{ echo $e->getMessage(), '|'; }} unset($e);").unwrap();
                write!(expected, "e{n}|").unwrap();
            }
            4 => {
                writeln!(php, "foreach (traceValues({n}) as $v) {{ echo $v, '|'; }}").unwrap();
                write!(expected, "{n}|{}|", n + 1).unwrap();
            }
            _ => {
                writeln!(php, "echo eval('return {n} + 1;'), '|';").unwrap();
                write!(expected, "{}|", n + 1).unwrap();
            }
        }
        php.push_str("echo $obj->n, ',', $x, '|';\n");
        write!(expected, "{object},{scalar}|").unwrap();
    }
    php.push_str("unset($alias, $obj, $ref, $x);\n");
    (php, expected)
}

/// Fixed regressions use their issue names as replayable corpus entries.
const REGRESSIONS: &[(&str, &str, &str)] = &[
    ("variadic_throw", include_str!("variadic_throw.php"), "drop|caught"),
    ("cow_swap", include_str!("cow_swap.php"), "1,14|"),
    ("issue_2866", include_str!("issue_2866.php"), "caught\n"),
    ("issue_1063", include_str!("issue_1063.php"), "done\n"),
    ("issue_1071", include_str!("issue_1071.php"), "55555e"),
    ("issue_1114", include_str!("issue_1114.php"), "1000\n"),
    ("issue_1115", include_str!("issue_1115.php"), "200\n"),
    ("issue_1208", include_str!("issue_1208.php"), "abcdeabcdeabcdeabcdeabcdeabcdeabcdeabcde"),
    ("issue_1553", include_str!("issue_1553.php"), "50\n"),
    ("issue_2001", include_str!("issue_2001.php"), "3:9,1,s|e"),
    ("issue_2464", include_str!("issue_2464.php"), "9\n9\n"),
    ("issue_2514", include_str!("issue_2514.php"), "caughtcaughtcaught"),
    ("issue_2783", include_str!("issue_2783.php"), "file|file|file|file|file|file|file|file|file|file|file|file|file|file|file|file|"),
    ("issue_2808", include_str!("issue_2808.php"), "registered"),
    ("issue_2836", include_str!("issue_2836.php"), "drop|caught"),
    ("issue_2899", include_str!("issue_2899.php"), "refused\n"),
    ("issue_2923", include_str!("issue_2923.php"), "72040\n"),
    ("issue_2977", include_str!("issue_2977.php"), "67"),
    ("issue_3217", include_str!("issue_3217.php"), "line"),
];

/// Extension fixtures need their catalog packages before replay.
const EXTENSION_REGRESSIONS: &[(&str, &str, &str)] = &[
    ("issue_2437", include_str!("issue_2437.php"), "v(): Argument #2 must be of type SimpleXMLElement, null given\n"),
    ("issue_2483", include_str!("issue_2483.php"), "XXb"),
];

/// Compare the real compiler, assembler, linker and runtime with the reference state.
fn check(compiler: &str, dir: &Path, input: &[u8]) {
    if let Some(&(_, source, expected)) = REGRESSIONS.iter().chain(EXTENSION_REGRESSIONS).find(|(name, _, _)| name.as_bytes() == input) {
        return run_case(compiler, dir, input, source, expected);
    }
    let (source, expected) = program(input);
    run_case(compiler, dir, input, &source, &expected);
    let (source, expected) = lifetimes(input);
    run_case(compiler, dir, input, &source, &expected);
}

/// Check a complete PHP fixture against its output and heap contract in both IR modes.
fn run_case(compiler: &str, dir: &Path, input: &[u8], source: &str, expected: &str) {
    let native_example = match input {
        b"issue_2437" => Some("xml"),
        b"issue_2483" => Some("eval_regex"),
        _ => None,
    };
    if let Some(example) = native_example {
        for file in ["elephc.toml", "elephc.lock"] {
            fs::copy(Path::new("examples").join(example).join(file), dir.join(file)).unwrap();
        }
    }
    let path = dir.join("trace.php");
    fs::write(&path, source).unwrap();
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
    if native_example.is_some() {
        for file in ["elephc.toml", "elephc.lock"] { fs::remove_file(dir.join(file)).unwrap(); }
    }

}

/// Always include the seed that visits each operation. Permit replay without a generator.
fn main() {
    let mut args = env::args().skip(1);
    let compiler = args.next().unwrap();
    let dir = args.next().unwrap();
    let dir = Path::new(&dir);
    let inputs = args.collect::<Vec<_>>();
    if inputs == ["--extensions"] {
        for &(name, source, expected) in EXTENSION_REGRESSIONS {
            run_case(&compiler, dir, name.as_bytes(), source, expected);
        }
        return;
    }
    if inputs.is_empty() {
        for &(name, source, expected) in REGRESSIONS {
            run_case(&compiler, dir, name.as_bytes(), source, expected);
        }
        let mut seed = u64::from_str_radix(
            &env::var("GITHUB_SHA").unwrap_or_else(|_| "123456789abcdef0".into())[..16],
            16,
        )
        .unwrap()
            | 1;
        let corpus = env::var_os("MEMOIR_PIPELINE_CORPUS").map(std::path::PathBuf::from);
        if let Some(path) = &corpus {
            fs::create_dir_all(path).unwrap();
            let mut entries = fs::read_dir(path).unwrap().map(|e| e.unwrap().path())
                .filter(|p| p.is_file()).collect::<Vec<_>>();
            entries.sort();
            // Bound PR time while rotating which historical inputs are revisited.
            if !entries.is_empty() {
                let offset = seed as usize % entries.len();
                for i in 0..entries.len().min(8) {
                    check(&compiler, dir, &fs::read(&entries[(offset + i) % entries.len()]).unwrap());
                }
            }
        }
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
            if let Some(path) = &corpus {
                let name = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
                fs::write(path.join(name), bytes).unwrap();
            }
        }
    } else {
        for path in inputs {
            check(&compiler, dir, &fs::read(path).unwrap());
        }
    }
}
