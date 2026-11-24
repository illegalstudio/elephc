//! Purpose:
//! Pins `new $class(...)` with an object typed by an interface, an abstract class or a nullable
//! of one, over classes whose constructor takes a `callable` and classes whose constructor takes
//! the interface (Doctrine's `new $filterClass($this->em)` and
//! `new $repositoryClassName($entityManager, $metadata)`).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A callable parameter binds the object's RUNTIME `__invoke`: an interface has no class
//!   record to resolve it from at compile time, which the backend used to refuse.
//! - Every expected output is what `php -n` printed for the same program.
//! - The constructors that take the interface run under heap debugging and must be leak-free.
//!   The ones that bind a `callable` to a fresh object go through the generic dynamic-`new`
//!   opcode, which leaves the bound descriptor and its receiver alive past the call
//!   (`new $cls(new Invokable)`: two blocks, identical in the pre-merge compiler); that defect
//!   is separate from the resolution pinned here, so those fixtures check output only.

use crate::support::*;

/// The declarations shared by both fixtures.
const DECLARATIONS: &str = r#"<?php
interface Em { public function name(): string; }
class RealEm implements Em { public function name(): string { return "real"; } }
class InvEm implements Em { public function name(): string { return "inv"; } public function __invoke($x) { return "invoked $x"; } }
abstract class Base { }
class Sub extends Base { public function __invoke($x) { return "sub $x"; } }
class Repo { public function __construct(public Em $em) {} }
class Cb { public $r; public function __construct(callable $c) { $this->r = $c("a"); } }
class Cb2 { public $r; public function __construct(callable $c) { $this->r = $c("b"); } }
class Holder { public function __construct(private readonly Em $em) {} public function build(string $cls) { return new $cls($this->em); } }
function make(string $cls, Em $em) { return new $cls($em); }
function makeBase(string $cls, Base $b) { return new $cls($b); }
function makeNullable(string $cls, ?Em $b) { return new $cls($b); }
function makeUnion(string $cls, Em|Base $b) { return new $cls($b); }
"#;

/// The class that takes the object as `Em` is built from the interface-typed argument, leak-free.
#[test]
fn test_dynamic_new_of_interface_constructor_with_interface_typed_argument() {
    let source = format!(
        "{DECLARATIONS}{}",
        r#"
foreach ([
  fn() => make("Repo", new RealEm)->em->name(),
  fn() => make("Repo", new InvEm)->em->name(),
  fn() => (new Holder(new RealEm))->build('Repo')->em->name(),
  fn() => makeNullable("Repo", new RealEm)->em->name(),
] as $i => $f) { echo $i, ": ", $f(), "\n"; }
"#
    );
    let output = compile_and_run_with_heap_debug(&source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "0: real\n1: inv\n2: real\n3: real\n", "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The class that takes a `callable` binds the runtime class's `__invoke`.
#[test]
fn test_dynamic_new_binds_invoke_of_interface_typed_argument() {
    let source = format!(
        "{DECLARATIONS}{}",
        r#"
foreach ([
  fn() => make("Cb", new InvEm)->r,
  fn() => makeBase("Cb2", new Sub)->r,
  fn() => makeNullable("Cb", new InvEm)->r,
  fn() => makeUnion("Cb2", new Sub)->r,
  fn() => (new Holder(new InvEm))->build('Cb')->r,
] as $i => $f) { echo $i, ": ", $f(), "\n"; }
"#
    );
    assert_eq!(
        compile_and_run(&source),
        "0: invoked a\n1: sub b\n2: invoked a\n3: sub b\n4: invoked a\n"
    );
}
