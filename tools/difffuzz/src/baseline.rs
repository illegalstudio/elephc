//! Purpose:
//! The baseline of known differences: the identity of a case (a hash of its program text), the key of a baseline
//! entry, and reading and writing the baseline file.
//!
//! Called from:
//! - `main.rs` (load and write), `findings.rs` (known or new), `gen/mod.rs` (the hash of a generated case).
//!
//! Key details:
//! - The identity of a case is the 64-bit FNV-1a hash of the program text exactly as `--emit` prints it, before the
//!   prescreen drops statements. It does not depend on the seed or the index except through that text.
//! - A key is `<class> <hash16>`; the class is the one assigned before solo confirmation (the suspect class of the
//!   batch run), lowercased, or `refused` / `php-invalid`.
//! - The file has one entry per line, `<class> <hash16>  # seed=S case=I gen=G`; `#` lines and blank lines are
//!   ignored; any other malformed line is an error naming the file and the line.

use std::collections::BTreeMap;
use std::path::Path;

/// The class names a baseline file may use.
pub const CLASSES: [&str; 8] = ["mismatch", "crash", "timeout", "stderr", "compiler-crash", "compiler-timeout", "refused", "php-invalid"];

/// A loaded baseline: key (`<class> <hash16>`) to the comment kept for the listing of gone entries.
pub type Baseline = BTreeMap<String, String>;

/// 64-bit FNV-1a hash of `text`.
pub fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The key of a baseline entry.
pub fn key(class: &str, hash: u64) -> String {
    format!("{class} {hash:016x}")
}

/// One case that differs from php in a run, as the baseline describes it.
#[derive(Clone, Debug)]
pub struct Entry {
    /// Run seed.
    pub seed: u64,
    /// Case index.
    pub case: u64,
    /// Generator name.
    pub generator: String,
    /// True when the baseline held the key.
    pub known: bool,
}

impl Entry {
    /// The comment written after the key.
    pub fn comment(&self) -> String {
        format!("seed={} case={} gen={}", self.seed, self.case, self.generator)
    }
}

/// Parses the text of a baseline file; `name` is quoted in the errors.
pub fn parse(name: &str, text: &str) -> Result<Baseline, String> {
    let mut out = Baseline::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (body, comment) = match line.split_once('#') {
            Some((b, c)) => (b.trim(), c.trim()),
            None => (line, ""),
        };
        let fields: Vec<&str> = body.split_whitespace().collect();
        let at = |msg: String| format!("{name}:{}: {msg}", n + 1);
        let [class, hash] = fields[..] else {
            return Err(at(format!("expected '<class> <hash16>  # comment', got '{raw}'")));
        };
        if !CLASSES.contains(&class) {
            return Err(at(format!("unknown class '{class}' (known: {})", CLASSES.join(", "))));
        }
        if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(at(format!("'{hash}' is not 16 lowercase hex digits")));
        }
        out.insert(format!("{class} {hash}"), comment.to_string());
    }
    Ok(out)
}

/// Reads and parses the baseline file at `path`.
pub fn load(path: &Path) -> Result<Baseline, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("--baseline: cannot read {}: {e}", path.display()))?;
    parse(&path.display().to_string(), &text)
}

/// Header of every written baseline.
pub const HEADER: &str = "\
# difffuzz baseline: cases whose compiled output differs from php and are known.
# One entry per line: <class> <hash>  # seed=S case=I gen=G (the comment is for people; only class and hash count).
# The hash is a 64-bit FNV-1a of the program text as `difffuzz --seed S --case I --emit` prints it.
# Regenerate: run difffuzz with the same options as the CI gate and --write-baseline FILE, then replace this file by FILE.
# When an entry is new, the CI job log prints the proposed file between a BEGIN and an END marker line; copy what is
# between them (the header lines are comments and may be kept or dropped).
";

/// The text of the baseline describing `entries`: header, then one sorted line per entry.
pub fn render(entries: &BTreeMap<String, Entry>) -> String {
    let mut out = String::from(HEADER);
    for (k, e) in entries {
        out.push_str(&format!("{k}  # {}\n", e.comment()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gen::{generate_case, GENERATORS};
    use crate::program::render as render_program;

    /// The hash of a case is the FNV-1a of what `--emit` prints, the same on every generation, and two cases differ.
    #[test]
    fn case_hash_is_stable_and_distinguishes_cases() {
        let g = GENERATORS[0].name;
        let a = generate_case(7, 3, g);
        let b = generate_case(7, 3, g);
        let c = generate_case(7, 4, g);
        assert_eq!(a.hash, b.hash);
        assert_ne!(a.hash, c.hash);
        assert_eq!(a.hash, fnv1a(&render_program(std::slice::from_ref(&a))));
        assert_eq!(fnv1a(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a("a"), 0xaf63_dc4c_8601_ec8c);
    }

    /// Comments, blank lines and trailing comments are accepted; entries are keyed by class and hash.
    #[test]
    fn parse_accepts_comments_and_blank_lines() {
        let b = parse("f", "# header\n\nmismatch 00000000000000ff  # seed=1 case=2 gen=values\nrefused 0123456789abcdef\n").unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b["mismatch 00000000000000ff"], "seed=1 case=2 gen=values");
        assert!(parse("f", "").unwrap().is_empty());
    }

    /// A malformed line names the file and the line.
    #[test]
    fn parse_rejects_malformed_lines() {
        let e = parse("b.txt", "# ok\nmismatch\n").unwrap_err();
        assert!(e.starts_with("b.txt:2:"), "{e}");
        let e = parse("b.txt", "bogus 0123456789abcdef\n").unwrap_err();
        assert!(e.contains("b.txt:1:") && e.contains("bogus"), "{e}");
        assert!(parse("b.txt", "mismatch 0123\n").unwrap_err().contains("16"));
        assert!(parse("b.txt", "mismatch 0123456789ABCDEF\n").is_err());
        assert!(parse("b.txt", "mismatch 0123456789abcdef extra\n").is_err());
    }
}
