//! Purpose:
//! Defines the generator interface, the per-case context (typed variable tracking) and the registry of generators.
//!
//! Called from:
//! - `main.rs` (selecting generators and producing cases) and `program.rs` (rendering cases).
//!
//! Key details:
//! - A `Case` is a list of top-level declarations plus the statements of one function `cN(int $n)`; the
//!   statement list is what the minimiser deletes from, so generators emit mostly flat statements.
//! - Adding a generator means writing one module exposing `pub fn generate(&mut Ctx)` and registering it in `GENERATORS`.
//! - `Ctx` tracks the PHP type of every local so expression builders in `expr.rs` stay type-correct.

pub mod callables;
pub mod expr;
pub mod flow;
pub mod hashes;
pub mod objects;
pub mod values;

use crate::prng::Rng;

/// The static PHP type of a generated local variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
    /// `int`
    Int,
    /// `float`
    Float,
    /// `string`
    Str,
    /// `bool`
    Bool,
    /// `array<int,int>` with arbitrary integer keys.
    List,
    /// `array<string,int>`
    Map,
}

/// One generated test case: declarations and the body of its function.
#[derive(Clone, Debug, Default)]
pub struct Case {
    /// Case index (used for the `case <i>:` output label and unique names).
    pub index: u64,
    /// Name of the generator that produced the case.
    pub generator: String,
    /// Top-level declarations (functions, classes, enums) needed by the body.
    pub decls: Vec<String>,
    /// Statements of the function body, one deletable unit each.
    pub stmts: Vec<String>,
    /// Number of statements the prescreen removed because elephc refused them.
    pub dropped: usize,
    /// FNV-1a hash of the program text as the generator wrote it (what `--emit` prints), taken before the prescreen
    /// drops statements; the identity of the case in a baseline.
    pub hash: u64,
}

/// A registered generator.
pub struct GeneratorInfo {
    /// Name used by `--gen`.
    pub name: &'static str,
    /// Fills the context with declarations and statements.
    pub run: fn(&mut Ctx),
}

/// All generators, in priority order.
pub const GENERATORS: &[GeneratorInfo] = &[
    GeneratorInfo { name: "callables", run: callables::generate },
    GeneratorInfo { name: "hashes", run: hashes::generate },
    GeneratorInfo { name: "values", run: values::generate },
    GeneratorInfo { name: "flow", run: flow::generate },
    GeneratorInfo { name: "objects", run: objects::generate },
];

/// Generation context for a single case.
pub struct Ctx {
    /// Random stream of this case.
    pub rng: Rng,
    /// Unique prefix for every name the case declares (`c12`).
    pub p: String,
    /// Typed local variables in scope of the case function.
    pub vars: Vec<(String, Ty)>,
    /// Body statements emitted so far.
    pub stmts: Vec<String>,
    /// Top-level declarations emitted so far.
    pub decls: Vec<String>,
    /// Name of the opaque integer variable in scope (`$n` in case functions, a parameter inside callbacks).
    pub n_var: String,
    next_var: usize,
}

impl Ctx {
    /// Creates a context for case `index` of run `seed`.
    pub fn new(seed: u64, index: u64) -> Ctx {
        Ctx {
            rng: Rng::for_case(seed, index),
            p: format!("c{index}"),
            vars: Vec::new(),
            stmts: Vec::new(),
            decls: Vec::new(),
            n_var: "$n".to_string(),
            next_var: 0,
        }
    }

    /// Returns a fresh variable name (`$v3`).
    pub fn fresh(&mut self) -> String {
        let n = self.next_var;
        self.next_var += 1;
        format!("$v{n}")
    }

    /// Emits one body statement.
    pub fn emit(&mut self, s: impl Into<String>) {
        self.stmts.push(s.into());
    }

    /// Emits a dump of the given PHP expression.
    pub fn dump(&mut self, e: &str) {
        self.stmts.push(format!("d({e});"));
    }

    /// Declares a top-level item.
    pub fn decl(&mut self, s: impl Into<String>) {
        self.decls.push(s.into());
    }

    /// Assigns an expression to a fresh typed local and returns its name.
    pub fn bind(&mut self, ty: Ty, e: &str) -> String {
        let v = self.fresh();
        self.stmts.push(format!("{v} = {e};"));
        self.vars.push((v.clone(), ty));
        v
    }

    /// Assigns an expression to a fresh local that is not registered for expression building.
    pub fn bind_raw(&mut self, e: &str) -> String {
        let v = self.fresh();
        self.stmts.push(format!("{v} = {e};"));
        v
    }

    /// Picks an existing local of the given type, if any.
    pub fn var_of(&mut self, ty: Ty) -> Option<String> {
        let c: Vec<&String> = self.vars.iter().filter(|(_, t)| *t == ty).map(|(n, _)| n).collect();
        if c.is_empty() {
            None
        } else {
            let i = self.rng.below(c.len());
            Some(c[i].clone())
        }
    }

    /// Wraps two same-typed expressions so the choice depends on the runtime argument count.
    pub fn opaque(&self, a: &str, b: &str) -> String {
        format!("({} > 2 ? {a} : {b})", self.n_var)
    }

    /// Finishes the context into a case.
    pub fn finish(self, generator: &str, index: u64) -> Case {
        let mut case = Case { index, generator: generator.to_string(), decls: self.decls, stmts: self.stmts, dropped: 0, hash: 0 };
        case.hash = crate::baseline::fnv1a(&crate::program::render(std::slice::from_ref(&case)));
        case
    }
}

/// Generates case `index` of run `seed` with the named generator.
pub fn generate_case(seed: u64, index: u64, generator: &str) -> Case {
    let info = GENERATORS.iter().find(|g| g.name == generator).expect("known generator");
    let mut ctx = Ctx::new(seed, index);
    (info.run)(&mut ctx);
    ctx.finish(generator, index)
}

/// Chooses the generator of case `index` given the enabled names (round-robin for a mix).
pub fn generator_for(index: u64, enabled: &[String]) -> String {
    enabled[(index as usize) % enabled.len()].clone()
}
