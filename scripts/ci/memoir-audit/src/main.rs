//! Purpose: enforce Memoir ownership, codegen isolation and native archive policy.
//! Called from: CI and local development via the standalone manifest.
//! Key details: source and archive checks can run independently. Errors fail closed.

use policy::*;
use scan::Scan;
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Compile each static expression once per call site.
macro_rules! rx {
    ($expr:expr) => {{
        static R: std::sync::LazyLock<regex::Regex> =
            std::sync::LazyLock::new(|| regex::Regex::new($expr).expect("invalid audit pattern"));
        (&*R)
    }};
}

/// Use backreferences only where an identity must match across operations.
macro_rules! fancy {
    ($expr:expr) => {{
        static R: std::sync::OnceLock<fancy_regex::Regex> = std::sync::OnceLock::new();
        R.get_or_init(|| fancy_regex::Regex::new($expr).expect("invalid audit pattern"))
    }};
}

mod assembly;
mod bridges;
mod cargo;
mod contracts;
mod owners;
mod policy;
mod rules;
mod scan;
mod syntax;
#[cfg(test)]
mod tests;

#[derive(Default, Debug)]
struct Report(Vec<(&'static str, usize, String)>);
impl Report {
    /// Attach source line and an actionable policy violation to this file.
    fn add(&mut self, code: &'static str, line: usize, why: impl Into<String>) {
        self.0.push((code, line, why.into()))
    }
    /// Convert a byte offset to a one-based diagnostic line.
    fn at(&mut self, code: &'static str, s: &str, pos: usize, why: impl Into<String>) {
        self.add(
            code,
            s.as_bytes()[..pos.min(s.len())]
                .iter()
                .filter(|&&b| b == b'\n')
                .count()
                + 1,
            why,
        )
    }
    /// Print the same diagnostic shape for checkout and archive jobs.
    fn show(self, file: &str) -> bool {
        let bad = !self.0.is_empty();
        for (code, line, message) in self.0 {
            let suffix = if line == 0 {
                String::new()
            } else {
                format!(":{line}")
            };
            eprintln!("{file}{suffix}: [{code}] {message}")
        }
        bad
    }
}

/// List production trees without relying on git or following symlink cycles.
fn files(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
    for item in fs::read_dir(dir)? {
        let item = item?;
        let p = item.path();
        if item.file_type()?.is_dir() {
            files(root, &p, out)?
        } else if matches!(
            p.extension().and_then(|x| x.to_str()),
            Some("rs" | "S" | "s" | "asm" | "c")
        ) {
            out.insert(
                p.strip_prefix(root)?
                    .to_str()
                    .ok_or("invalid path")?
                    .replace('\\', "/"),
                fs::read_to_string(p)?,
            );
        }
    }
    Ok(())
}

/// Check each input once and fail when a reviewed consumer disappears.
fn checkout(root: &Path) -> Result<bool> {
    let metadata = cargo::run(Command::new("cargo").current_dir(root).args([
        "metadata",
        "--no-deps",
        "--locked",
        "--format-version",
        "1",
    ]))?;
    let mut bad = cargo::metadata(root, &serde_json::from_str(&metadata)?).show("Cargo.toml");
    bridges::verify(root)?;
    let mut tree = BTreeMap::new();
    for dir in ["src", "crates/elephc-magician/src", "crates/elephc-memoir/src"] {
        files(root, &root.join(dir), &mut tree)?
    }
    let mut symbols: HashSet<String> = LEGACY_CENTRALIZED_MEMORY_SYMBOLS
        .iter()
        .map(|s| s.to_string())
        .collect();
    for (path, s) in &tree {
        if path.starts_with("crates/elephc-memoir/") {
            assembly::discover(s, &mut symbols)?
        }
    }
    let catalog = contracts::load()?;
    for path in catalog
        .keys()
        .chain(contracts::operands().keys())
        .chain(contracts::calls().keys())
    {
        if !tree.contains_key(*path) {
            return Err(format!("missing reviewed source {path}").into());
        }
    }
    for (path, s) in &tree {
        bad |= audit_file(path, s, catalog.get(path.as_str()), &symbols)?.show(path)
    }
    Ok(bad)
}

/// Use the same rule dispatch for the checkout and in-memory regressions.
fn audit_file(
    p: &str,
    s: &str,
    contract: Option<&contracts::Contract>,
    symbols: &HashSet<String>,
) -> Result<Report> {
    let mut r = Report::default();
    if let Some(c) = contract {
        contracts::audit(&mut r, p, s, c)?;
        contracts::repeated(&mut r, p, s, c)?
    }
    if p.ends_with(".rs") {
        let scan = Scan::new(s);
        if scan.error {
            r.add("rust-source", 0, "unterminated Rust literal or comment")
        }
        if p.starts_with("crates/elephc-memoir/") {
            owners::boundary(&mut r, p, &scan)
        } else {
            if p == "crates/elephc-magician/src/context/core.rs" {
                owners::fields(&mut r, &scan)
            }
            if p.starts_with("src/") {
                contracts::check_operands(&mut r, p, s)
            }
            let prod = scan.production();
            let t = Scan::new(&prod);
            owners::raw(&mut r, p, &t);
            assembly::access(&mut r, p, &t, symbols);
            rules::check(&mut r, p, s, &t)?;
        }
        for message in syntax::check(p, s) {
            r.add("rust-ownership", 0, message);
        }
    } else if p.ends_with(".c") {
        if p.starts_with("src/phpext/") {
            assembly::hosted(&mut r, s)
        }
    } else {
        assembly::template(&mut r, p, s)
    }
    Ok(r)
}

#[derive(Default)]
struct Options {
    root: PathBuf,
    archives: Vec<PathBuf>,
    only: bool,
}

/// Preserve combined checkout runs and repeated archive arguments.
fn parse(args: impl IntoIterator<Item = String>) -> Result<Options> {
    let mut o = Options {
        root: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."),
        ..Default::default()
    };
    let mut args = args.into_iter();
    while let Some(k) = args.next() {
        match k.as_str() {
            "--archive-only" => o.only = true,
            "--root" => o.root = args.next().ok_or("missing root")?.into(),
            "--magician-archive" => o.archives.push(args.next().ok_or("missing archive")?.into()),
            _ => return Err(format!("unknown option {k}").into()),
        }
    }
    if o.only && o.archives.is_empty() {
        return Err("--archive-only requires --magician-archive".into());
    }
    Ok(o)
}

/// Run every requested audit even when another check has findings.
fn run() -> Result<bool> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.iter().any(|a| matches!(a.as_str(), "-h" | "--help")) {
        println!("memoir-audit [--root DIR] [--archive-only] [--magician-archive FILE]...");
        return Ok(false);
    }
    let o = parse(args)?;
    let mut bad = !o.only && checkout(&o.root.canonicalize()?)?;
    for p in &o.archives {
        bad |= cargo::archive(p)?.show(&p.display().to_string())
    }
    if !bad {
        println!("Memoir boundary checks passed.")
    }
    Ok(bad)
}

/// Exit 1 for policy violations, 2 for unavailable inputs or tooling.
fn main() -> ExitCode {
    match run() {
        Ok(bad) => ExitCode::from(bad as u8),
        Err(e) => {
            eprintln!("Memoir audit could not complete: {e}");
            ExitCode::from(2)
        }
    }
}
