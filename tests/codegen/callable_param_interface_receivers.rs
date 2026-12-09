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

/// An object with no `__invoke` bound to a `callable` constructor parameter is php's catchable
/// `TypeError`, not an abort of the process (php -n: `TypeError` for every one of these).
#[test]
fn test_dynamic_new_of_callable_constructor_with_non_invokable_object_throws_type_error() {
    let source = format!(
        "{DECLARATIONS}{}",
        r#"
foreach ([
  fn() => make("Cb", new RealEm)->r,
  fn() => makeBase("Cb2", new class extends Base {})->r,
  fn() => (new Holder(new RealEm))->build('Cb')->r,
] as $i => $f) {
  try { echo $i, ": ", $f(), "\n"; } catch (TypeError $e) { echo $i, ": TypeError\n"; }
}
echo "after\n";
"#
    );
    assert_eq!(
        compile_and_run(&source),
        "0: 0: TypeError\n1: 1: TypeError\n2: 2: TypeError\nafter\n"
    );
}

/// Every callable shape handed to a `callable` constructor parameter through `new $class(...)`
/// or a wrapper function (an invokable object, a method array, a Closure, a function name) is
/// bound for the call and released after it, and a value that names no callable is php's
/// catchable `TypeError` (php -n printed every line below, `inv a` ... `TE`).
#[test]
fn test_dynamic_new_of_callable_constructor_releases_every_bound_descriptor() {
    let source = r#"<?php
class Inv { public function __invoke($x) { return "inv $x"; } }
class Cb { public $r; public function __construct(callable $c) { $this->r = $c("a"); } }
function mk(string $c, Inv $i) { return new $c($i); }
$cls = $argc > 5 ? "Other" : "Cb";
$o = new $cls(new Inv);
echo $o->r, "\n";
echo mk("Cb", new Inv)->r, "\n";
$f = function($x) { return "cl $x"; };
echo (new $cls($f))->r, "\n";
echo (new $cls('strtoupper'))->r, "\n";
echo (new $cls([new Inv, '__invoke']))->r, "\n";
try { new $cls(new stdClass); } catch (TypeError $e) { echo "TE\n"; }
try { new $cls("nofunc"); } catch (TypeError $e) { echo "TE\n"; }
try { new $cls(5); } catch (TypeError $e) { echo "TE\n"; }
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "inv a\ninv a\ncl a\nA\ninv a\nTE\nTE\nTE\n", "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A constructor with an OPTIONAL parameter beside the interface-typed argument is built through
/// the planned fixed-class branch (the argument count differs from the parameter count), which
/// lowers the argument against that constructor's own signature. A `callable` parameter there
/// boxes the receiver, and the box used to carry the receiver's class as its type: the backend
/// then looked `__invoke` up in a class table that holds no interfaces and refused the whole
/// function ("invokable object with unknown class 'Em'"), as Doctrine's `FilterCollection::enable`
/// and `DefaultRepositoryFactory::createRepository` were refused. php -n printed every line.
#[test]
fn test_planned_dynamic_new_binds_interface_typed_argument_to_callable_with_optional_parameter() {
    let source = r#"<?php
interface Em { public function name(): string; }
class RealEm implements Em { public function name(): string { return "real"; } }
class InvEm implements Em { public function name(): string { return "inv"; } public function __invoke($x) { return "invoked $x"; } }
class CbOpt { public $r; public function __construct(callable $c, $extra = "none") { $this->r = $c("a") . ":" . $extra; } }
class RepoOpt { public $r; public function __construct(public Em $em, $extra = "none") { $this->r = $em->name() . ":" . $extra; } }
class Holder {
    public function __construct(private Em $em) {}
    public function build(string $cls) { return new $cls($this->em); }
}
foreach (["CbOpt", "RepoOpt"] as $cls) {
    foreach ([new InvEm, new RealEm] as $em) {
        try { echo $cls, ": ", (new Holder($em))->build($cls)->r, "\n"; } catch (TypeError $e) { echo $cls, ": TypeError\n"; }
    }
}
echo "after\n";
"#;
    assert_eq!(
        compile_and_run(source),
        "CbOpt: invoked a:none\nCbOpt: CbOpt: TypeError\nRepoOpt: inv:none\nRepoOpt: real:none\nafter\n"
    );
}

/// A builtin named as a string literal is linked for a declared `callable` even when no
/// signature resolves the callee: a runtime-dispatched method (a receiver the checker cannot
/// pin to one class, a runtime method name) and a variable function all bind the literal to a
/// `callable` parameter. php -n printed every line below.
#[test]
fn test_builtin_literals_reach_declared_callables_through_unresolved_callees() {
    let source = r#"<?php
class Holder { public function run(callable $c) { return $c("abc"); } }
class Other { public function run(callable $c) { return "other"; } }
function mk(callable $c) { return $c("xy"); }
$h = $argc > 9 ? new Other : new Holder;
echo $h->run('strtoupper'), "\n";
$m = $argc > 9 ? "nomethod" : "run";
echo $h->$m('ucfirst'), "\n";
echo $h->run('strrev'), "\n";
echo $h->run('md5'), "\n";
echo $h->run('crc32'), "\n";
$f = $argc > 9 ? 'strlen' : 'mk';
echo $f('strtoupper'), "\n";
"#;
    assert_eq!(
        compile_and_run(source),
        "ABC\nAbc\ncba\n900150983cd24fb0d6963f7d28e17f72\n891568578\nXY\n"
    );
}
