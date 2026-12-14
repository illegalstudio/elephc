//! Purpose:
//! End-to-end tests for SPL file and directory iterator classes.
//! Covers Phase 8 metadata, file info/object behavior, directory snapshots, glob iteration, and recursive wrappers.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the SPL test module.
//!
//! Key details:
//! - Fixtures create and remove files under isolated codegen temp directories.
//! - Directory tests avoid relying on libc directory-entry ordering.

use crate::support::*;

/// Verifies that Phase 8 SPL classes are declared and implement expected contracts.
#[test]
fn test_filesystem_spl_classes_are_declared_and_implement_contracts() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function has_name(array $names, string $target): bool {
    foreach ($names as $name) {
        if ($name === $target) {
            return true;
        }
    }
    return false;
}

file_put_contents("meta.txt", "one\n");
$names = spl_classes();

var_dump(class_exists("SplFileInfo"));
var_dump(class_exists("SplFileObject"));
var_dump(class_exists("SplTempFileObject"));
var_dump(class_exists("DirectoryIterator"));
var_dump(class_exists("FilesystemIterator"));
var_dump(class_exists("GlobIterator"));
var_dump(class_exists("RecursiveDirectoryIterator"));
var_dump(class_exists("RecursiveCachingIterator"));
var_dump(has_name($names, "SplFileInfo"));
var_dump(has_name($names, "RecursiveCachingIterator"));

$info = new SplFileInfo("meta.txt");
var_dump($info instanceof Stringable);
$file = new SplFileObject("meta.txt");
var_dump($file instanceof SplFileInfo);
var_dump($file instanceof RecursiveIterator);
var_dump($file instanceof SeekableIterator);
var_dump(new SplTempFileObject() instanceof SplFileObject);
var_dump(new DirectoryIterator(".") instanceof Iterator);
var_dump(new FilesystemIterator(".") instanceof DirectoryIterator);
var_dump(new GlobIterator("*.txt") instanceof Countable);
var_dump(new RecursiveDirectoryIterator(".") instanceof RecursiveIterator);
var_dump(new RecursiveCachingIterator(new RecursiveArrayIterator([])) instanceof CachingIterator);
var_dump(SplFileObject::DROP_NEW_LINE);
var_dump(SplFileObject::READ_CSV);
var_dump(FilesystemIterator::CURRENT_AS_PATHNAME);
var_dump(FilesystemIterator::KEY_AS_FILENAME);
var_dump(FilesystemIterator::SKIP_DOTS);
var_dump(RecursiveDirectoryIterator::FOLLOW_SYMLINKS);
unlink("meta.txt");
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "int(1)\n",
            "int(8)\n",
            "int(32)\n",
            "int(256)\n",
            "int(4096)\n",
            "int(16384)\n",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies SplFileInfo path/stat helpers and SplFileObject line iteration.
#[test]
fn test_spl_file_info_and_file_object_behavior() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("docs");
file_put_contents("docs/a.txt", "one\ntwo\n");

$info = new SplFileInfo("docs/a.txt");
echo $info->getFilename();
echo "|";
echo $info->getExtension();
echo "|";
echo $info->getBasename(".txt");
echo "|";
echo $info->getPath();
echo "|";
echo $info->isFile() ? "file" : "no";
echo "|";
echo $info->getSize();
echo "\n";

$file = $info->openFile();
foreach ($file as $line => $text) {
    echo $line;
    echo ":";
    echo trim($text);
    echo ";";
}
echo "\n";

$file->seek(1);
echo trim($file->current());
echo "|";
$file->rewind();
echo trim($file->fgets());
echo "|";
echo $file->key();
echo "\n";

$csv = new SplFileObject("docs/a.txt");
$csv->setFlags(SplFileObject::READ_CSV);
$csv->setCsvControl("n");
$row = $csv->current();
echo count($row);
echo ":";
echo $row[0];
echo ":";
echo trim($row[1]);
echo "\n";

$tmp = new SplTempFileObject();
$tmp->fwrite("temp\nline\n");
$tmp->rewind();
echo trim($tmp->fgets());
echo "|";
echo trim($tmp->fgets());
echo "\n";

unlink("docs/a.txt");
rmdir("docs");
"#,
    );
    assert_eq!(
        out,
        "a.txt|txt|a|docs|file|8\n0:one;1:two;\ntwo|one|1\n2:o:e\ntemp|line\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Direct and dynamic construction report the same arity error after evaluating arguments.
#[test]
fn test_spl_file_info_direct_surplus_arguments() {
    let out = compile_and_run(
        r#"<?php
class InheritedInfo extends SplFileInfo {}
class CustomInfo extends SplFileInfo {
    public function __construct(string $dir, string $name) {
        parent::__construct($dir . "/" . $name);
    }
}
function mark(string $value): string {
    echo $value;
    return $value;
}

try {
    new SplFileInfo("file", "extra");
    echo "unreachable";
} catch (ArgumentCountError $e) {
    echo $e->getMessage(), "\n";
}
try {
    new SplFileInfo(mark("a"), mark("b"), mark("c"));
} catch (ArgumentCountError $e) {
    echo $e->getMessage(), "\n";
}
try {
    new InheritedInfo("file", "extra");
} catch (ArgumentCountError $e) {
    echo "inherited ", $e->getMessage(), "\n";
}
$class = InheritedInfo::class;
try {
    new $class("file", "extra");
} catch (ArgumentCountError $e) {
    echo "dynamic ", $e->getMessage(), "\n";
}
echo (new SplFileInfo("file"))->getPathname(), "\n";
echo (new CustomInfo("dir", "file"))->getPathname(), "\n";
"#,
    );
    let two = "SplFileInfo::__construct() expects exactly 1 argument, 2 given";
    let three = "SplFileInfo::__construct() expects exactly 1 argument, 3 given";
    assert_eq!(
        out,
        format!("{two}\nabc{three}\ninherited {two}\ndynamic {two}\nfile\ndir/file\n")
    );
}

/// Verifies surplus `SplFileInfo` constructor arguments stay rooted through argument evaluation
/// and error unwinding so destructors run after later argument side effects.
#[test]
fn test_spl_file_info_surplus_argument_temporary_cleanup_order() {
    let out = compile_and_run(
        r#"<?php
class Probe {
    public function __construct(public string $label) {
        echo "new:", $this->label, "\n";
    }
    public function __destruct() {
        echo "del:", $this->label, "\n";
    }
}
class InheritedInfo extends SplFileInfo {}
function mark(string $value): string {
    echo "mark:", $value, "\n";
    return $value;
}
function boom(): string {
    echo "mark:boom\n";
    throw new RuntimeException("boom");
}

try {
    new SplFileInfo(new Probe("first"), mark("second"));
} catch (ArgumentCountError $e) {
    echo "catch:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(new Probe("x"), new Probe("y"));
} catch (ArgumentCountError $e) {
    echo "catch:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(new Probe("guard"), boom());
} catch (RuntimeException $e) {
    echo "catch-rt:", $e->getMessage(), "\n";
}
try {
    new InheritedInfo("file", new Probe("mid"), mark("last"));
} catch (ArgumentCountError $e) {
    echo "catch:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(new Probe("spread"), ...[mark("after")]);
} catch (ArgumentCountError $e) {
    echo "catch:", $e->getMessage(), "\n";
}
"#,
    );
    let two = "SplFileInfo::__construct() expects exactly 1 argument, 2 given";
    let three = "SplFileInfo::__construct() expects exactly 1 argument, 3 given";
    assert_eq!(
        out,
        format!(
            concat!(
                "new:first\nmark:second\ndel:first\ncatch:{two}\n",
                "new:x\nnew:y\ndel:x\ndel:y\ncatch:{two}\n",
                "new:guard\nmark:boom\ndel:guard\ncatch-rt:boom\n",
                "new:mid\nmark:last\ndel:mid\ncatch:{three}\n",
                "new:spread\nmark:after\ndel:spread\ncatch:{two}\n",
            ),
            two = two,
            three = three,
        )
    );
}

/// Verifies dynamic unpacked positional arguments are counted before binding across both direct
/// and dynamic `SplFileInfo` construction paths, succeeding for 1 argument and throwing
/// `ArgumentCountError` otherwise.
#[test]
fn test_spl_file_info_unpacked_positional_arguments() {
    let out = compile_and_run(
        r#"<?php
class InheritedInfo extends SplFileInfo {}
class CustomInfo extends SplFileInfo {
    public function __construct(string $dir, string $name) {
        parent::__construct($dir . "/" . $name);
    }
}
function make_from_mixed(mixed $args): SplFileInfo {
    return new SplFileInfo(...$args);
}
function make_dynamic(string $class, mixed $args): object {
    return new $class(...$args);
}

$one = $argc > 0 ? ["file"] : ["other"];
$two = $argc > 0 ? ["dir", "file"] : ["other"];
$empty = $argc > 0 ? [] : ["extra"];
$extra = $argc > 0 ? ["extra"] : [];
$mixedOne = $argc > 0 ? ["mixed-file"] : [123, "bad"];
$mixedTwo = $argc > 0 ? [123, "extra"] : ["ok"];

echo "direct-1:", (new SplFileInfo(...$one))->getPathname(), "\n";
echo "prefix-0:", (new SplFileInfo("file", ...$empty))->getPathname(), "\n";
echo "multi-1:", (new SplFileInfo(...$empty, ...$one))->getPathname(), "\n";
echo "mixed-1:", make_from_mixed($mixedOne)->getPathname(), "\n";
echo "inherited-1:", (new InheritedInfo(...$one))->getPathname(), "\n";
echo "custom-2:", (new CustomInfo(...$two))->getPathname(), "\n";

$inherited = InheritedInfo::class;
$directClass = SplFileInfo::class;
echo "dyn-inherited-1:", (new $inherited(...$one))->getPathname(), "\n";
echo "dyn-prefix-0:", (new $inherited("file", ...$empty))->getPathname(), "\n";
echo "dyn-direct-1:", (new $directClass(...$one))->getPathname(), "\n";

try {
    new SplFileInfo(...$two);
} catch (ArgumentCountError $e) {
    echo "err-direct-2:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(...$empty);
} catch (ArgumentCountError $e) {
    echo "err-direct-0:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo("file", ...$extra);
} catch (ArgumentCountError $e) {
    echo "err-prefix-2:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(...$one, ...$extra);
} catch (ArgumentCountError $e) {
    echo "err-multi-2:", $e->getMessage(), "\n";
}
try {
    make_from_mixed($mixedTwo);
} catch (ArgumentCountError $e) {
    echo "err-mixed-2:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(...["file", "extra"]);
} catch (ArgumentCountError $e) {
    echo "err-static-2:", $e->getMessage(), "\n";
}
try {
    new $inherited(...$two);
} catch (ArgumentCountError $e) {
    echo "err-dyn-inherited-2:", $e->getMessage(), "\n";
}
try {
    new $inherited("file", ...$extra);
} catch (ArgumentCountError $e) {
    echo "err-dyn-prefix-2:", $e->getMessage(), "\n";
}
try {
    new $directClass(...$two);
} catch (ArgumentCountError $e) {
    echo "err-dyn-direct-2:", $e->getMessage(), "\n";
}
try {
    make_dynamic($inherited, $mixedTwo);
} catch (ArgumentCountError $e) {
    echo "err-dyn-mixed-2:", $e->getMessage(), "\n";
}
"#,
    );
    let zero = "SplFileInfo::__construct() expects exactly 1 argument, 0 given";
    let two = "SplFileInfo::__construct() expects exactly 1 argument, 2 given";
    assert_eq!(
        out,
        format!(
            concat!(
                "direct-1:file\n",
                "prefix-0:file\n",
                "multi-1:file\n",
                "mixed-1:mixed-file\n",
                "inherited-1:file\n",
                "custom-2:dir/file\n",
                "dyn-inherited-1:file\n",
                "dyn-prefix-0:file\n",
                "dyn-direct-1:file\n",
                "err-direct-2:{two}\n",
                "err-direct-0:{zero}\n",
                "err-prefix-2:{two}\n",
                "err-multi-2:{two}\n",
                "err-mixed-2:{two}\n",
                "err-static-2:{two}\n",
                "err-dyn-inherited-2:{two}\n",
                "err-dyn-prefix-2:{two}\n",
                "err-dyn-direct-2:{two}\n",
                "err-dyn-mixed-2:{two}\n",
            ),
            zero = zero,
            two = two,
        )
    );
}

/// Verifies invalid `SplFileInfo` spread sources throw PHP's `TypeError` before iteration on both
/// direct and dynamic paths (including when a positional filename is already supplied) while
/// preserving valid iterable unpacking and temporary lifetimes.
#[test]
fn test_spl_file_info_invalid_spread_sources_and_iterables() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class InheritedInfo extends SplFileInfo {}
class Probe implements Stringable {
    public function __construct(public string $label) {
        echo "new:", $this->label, "\n";
    }
    public function __toString(): string {
        echo "str:", $this->label, "\n";
        return $this->label;
    }
    public function __destruct() {
        echo "del:", $this->label, "\n";
    }
}
class IterProbe implements IteratorAggregate {
    public function __construct(public string $label, public array $items) {
        echo "new-iter:", $this->label, "\n";
    }
    public function getIterator(): Traversable {
        echo "get-iter:", $this->label, "\n";
        return new ArrayIterator($this->items);
    }
    public function __destruct() {
        echo "del-iter:", $this->label, "\n";
    }
}

function make_direct(mixed $args): SplFileInfo {
    return new SplFileInfo(...$args);
}
function make_direct_prefix(mixed $args): SplFileInfo {
    return new SplFileInfo("file", ...$args);
}
function make_inherited_prefix(mixed $args): InheritedInfo {
    return new InheritedInfo("file", ...$args);
}
function make_surplus_prefix(mixed $args): SplFileInfo {
    return new SplFileInfo("a", "b", ...$args);
}
function make_dynamic(string $class, mixed $args): object {
    return new $class(...$args);
}
function make_dynamic_prefix(string $class, mixed $args): object {
    return new $class("file", ...$args);
}
function mixed_probe(string $label): mixed {
    return new Probe($label);
}
function make_probe_prefix(mixed $args): SplFileInfo {
    return new SplFileInfo(mixed_probe("prefix"), ...$args);
}
function bad_probe(): mixed {
    return new Probe("bad");
}
function extra_iter(): mixed {
    return new IterProbe("extra", ["x"]);
}

try {
    make_direct(123);
} catch (TypeError $e) {
    echo "direct-123:", $e->getMessage(), "\n";
}
try {
    make_direct_prefix(123);
} catch (TypeError $e) {
    echo "prefix-123:", $e->getMessage(), "\n";
}
try {
    make_inherited_prefix(123);
} catch (TypeError $e) {
    echo "inherited-prefix-123:", $e->getMessage(), "\n";
}
try {
    make_surplus_prefix(123);
} catch (TypeError $e) {
    echo "surplus-123:", $e->getMessage(), "\n";
}
try {
    make_dynamic(SplFileInfo::class, 123);
} catch (TypeError $e) {
    echo "dyn-direct-123:", $e->getMessage(), "\n";
}
try {
    make_dynamic_prefix(SplFileInfo::class, 123);
} catch (TypeError $e) {
    echo "dyn-direct-prefix-123:", $e->getMessage(), "\n";
}
try {
    make_dynamic(InheritedInfo::class, 123);
} catch (TypeError $e) {
    echo "dyn-inherited-123:", $e->getMessage(), "\n";
}
try {
    make_dynamic_prefix(InheritedInfo::class, 123);
} catch (TypeError $e) {
    echo "dyn-inherited-prefix-123:", $e->getMessage(), "\n";
}
try {
    make_direct_prefix(null);
} catch (TypeError $e) {
    echo "prefix-null:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(...bad_probe());
} catch (TypeError $e) {
    echo "direct-probe:", $e->getMessage(), "\n";
}
try {
    make_probe_prefix(123);
} catch (TypeError $e) {
    echo "probe-prefix-123:", $e->getMessage(), "\n";
}

echo "array-iter:", make_direct(new ArrayIterator(["iter-file"]))->getPathname(), "\n";
$ok = make_direct(new IterProbe("ok", ["probe-file"]));
echo "iter-ok:", $ok->getPathname(), "\n";
$prefixOk = make_direct_prefix(new IterProbe("empty", []));
echo "iter-empty:", $prefixOk->getPathname(), "\n";
$dynPrefixOk = make_dynamic_prefix(InheritedInfo::class, new IterProbe("dyn-empty", []));
echo "dyn-iter-empty:", $dynPrefixOk->getPathname(), "\n";
try {
    new SplFileInfo("file", ...extra_iter());
} catch (ArgumentCountError $e) {
    echo "iter-extra:", $e->getMessage(), "\n";
}
"#,
    );
    let int_err = "Only arrays and Traversables can be unpacked, int given";
    let null_err = "Only arrays and Traversables can be unpacked, null given";
    let probe_err = "Only arrays and Traversables can be unpacked, Probe given";
    let two_err = "SplFileInfo::__construct() expects exactly 1 argument, 2 given";
    assert_eq!(
        out.stdout,
        format!(
            concat!(
                "direct-123:{int_err}\n",
                "prefix-123:{int_err}\n",
                "inherited-prefix-123:{int_err}\n",
                "surplus-123:{int_err}\n",
                "dyn-direct-123:{int_err}\n",
                "dyn-direct-prefix-123:{int_err}\n",
                "dyn-inherited-123:{int_err}\n",
                "dyn-inherited-prefix-123:{int_err}\n",
                "prefix-null:{null_err}\n",
                "new:bad\ndel:bad\ndirect-probe:{probe_err}\n",
                "new:prefix\ndel:prefix\nprobe-prefix-123:{int_err}\n",
                "array-iter:iter-file\n",
                "new-iter:ok\nget-iter:ok\ndel-iter:ok\niter-ok:probe-file\n",
                "new-iter:empty\nget-iter:empty\ndel-iter:empty\niter-empty:file\n",
                "new-iter:dyn-empty\nget-iter:dyn-empty\ndel-iter:dyn-empty\ndyn-iter-empty:file\n",
                "new-iter:extra\nget-iter:extra\ndel-iter:extra\niter-extra:{two_err}\n",
            ),
            int_err = int_err,
            null_err = null_err,
            probe_err = probe_err,
            two_err = two_err,
        ),
        "stderr: {}",
        out.stderr
    );
    assert!(
        !out.stderr.contains("foreach()"),
        "invalid spread should fail before iteration: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "stderr: {}",
        out.stderr
    );
}

/// Verifies `SplFileInfo` spread arguments evaluate and consume each iterator once at its argument
/// position before later expressions run on both direct and dynamic constructors while preserving
/// operand lifetimes cleanly.
#[test]
fn test_spl_file_info_spread_evaluation_order_and_lifetimes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class InheritedInfo extends SplFileInfo {}
class Probe implements Stringable {
    public function __construct(public string $label) {
        echo "new:", $this->label, "\n";
    }
    public function __toString(): string {
        echo "str:", $this->label, "\n";
        return $this->label;
    }
    public function __destruct() {
        echo "del:", $this->label, "\n";
    }
}
class CountingIter implements Iterator {
    private int $index = 0;
    public int $rewinds = 0;
    public function __construct(
        private string $label,
        private array $items,
        private string $throwAt = "",
    ) {
        echo "new-ci:", $this->label, "\n";
    }
    public function rewind(): void {
        $this->rewinds++;
        echo "rewind:", $this->label, ":", $this->rewinds, "\n";
        $this->index = 0;
    }
    public function valid(): bool {
        echo "valid:", $this->label, ":", $this->index, "\n";
        if ($this->throwAt === "valid") {
            throw new RuntimeException("boom-valid:" . $this->label);
        }
        return $this->index < count($this->items);
    }
    public function current(): mixed {
        echo "current:", $this->label, ":", $this->index, "\n";
        if ($this->throwAt === "current") {
            throw new RuntimeException("boom-current:" . $this->label);
        }
        return $this->items[$this->index];
    }
    public function key(): mixed {
        return $this->index;
    }
    public function next(): void {
        $this->index++;
    }
    public function __destruct() {
        echo "del-ci:", $this->label, "\n";
    }
}
class AggregateProbe implements IteratorAggregate {
    public function __construct(
        private string $label,
        private array $items,
        private bool $throwInGet = false,
    ) {
        echo "new-agg:", $this->label, "\n";
    }
    public function getIterator(): Traversable {
        echo "get-agg:", $this->label, "\n";
        if ($this->throwInGet) {
            throw new RuntimeException("boom-get:" . $this->label);
        }
        return new ArrayIterator($this->items);
    }
    public function __destruct() {
        echo "del-agg:", $this->label, "\n";
    }
}

function agg(string $label, array $items, bool $throwInGet = false): mixed {
    return new AggregateProbe($label, $items, $throwInGet);
}
function ci(string $label, array $items, string $throwAt = ""): mixed {
    return new CountingIter($label, $items, $throwAt);
}
function mixed_probe(string $label): mixed {
    return new Probe($label);
}
function bad_int(): mixed {
    return 123;
}
function later(string $tag, array $items = []): mixed {
    echo "later:", $tag, "\n";
    return $items;
}
function later_throw(string $tag): mixed {
    echo "later-throw:", $tag, "\n";
    throw new RuntimeException("boom-later:" . $tag);
}
function later_str(string $tag): string {
    echo "later-str:", $tag, "\n";
    return $tag;
}
function make_dynamic_valid_err(string $class): object {
    return new $class(...ci("dyn-err", ["x"], "valid"), ...later("never-dyn-1"));
}
function make_dynamic_prefix_err(string $class): object {
    return new $class(
        mixed_probe("dyn-prefix"),
        ...agg("dyn-get", [], true),
        ...later("never-dyn-2"),
    );
}
function make_dynamic_ok(string $class): object {
    return new $class(...ci("dyn-ok", ["dyn-file"]), ...later("dyn-ok", []));
}
function make_dynamic_extra(string $class): object {
    return new $class(...agg("dyn-extra", ["a"]), ...later("dyn-extra", ["b"]));
}
function make_dynamic_local_ok(string $class, mixed $first): object {
    return new $class(...$first, ...later("dyn-local", []));
}

try {
    new SplFileInfo(...agg("d-get", [], true), ...later("never-1"));
} catch (RuntimeException $e) {
    echo "c1:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(...ci("d-val", ["x"], "valid"), ...later("never-2"));
} catch (RuntimeException $e) {
    echo "c2:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(mixed_probe("p3"), ...ci("d-cur", ["x"], "current"), ...later("never-3"));
} catch (RuntimeException $e) {
    echo "c3:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(...bad_int(), ...later("never-4"));
} catch (TypeError $e) {
    echo "c4:", $e->getMessage(), "\n";
}
try {
    new SplFileInfo(...agg("d-stat-err", [], true), ...[later_str("never-5")]);
} catch (RuntimeException $e) {
    echo "c5:", $e->getMessage(), "\n";
}

$f6 = new SplFileInfo(...ci("d-ok", ["direct-file"]), ...later("6", []));
echo "p6:", $f6->getPathname(), "\n";

$f7 = new SplFileInfo(...agg("d-empty", []), ...[later_str("static-file")]);
echo "p7:", $f7->getPathname(), "\n";

$f8 = new SplFileInfo(...agg("d-probe-ok", [new Probe("elem8")]), ...later("8", []));
echo "p8:", $f8->getPathname(), "\n";

try {
    new SplFileInfo(...agg("d-probe-err", [new Probe("elem9")]), ...later_throw("9"));
} catch (RuntimeException $e) {
    echo "c9:", $e->getMessage(), "\n";
}
try {
    new InheritedInfo(...ci("inh-ok", ["a"]), ...later("10", ["b"]));
} catch (ArgumentCountError $e) {
    echo "c10:", $e->getMessage(), "\n";
}

try {
    make_dynamic_valid_err(SplFileInfo::class);
} catch (RuntimeException $e) {
    echo "c11:", $e->getMessage(), "\n";
}
try {
    make_dynamic_prefix_err(InheritedInfo::class);
} catch (RuntimeException $e) {
    echo "c12:", $e->getMessage(), "\n";
}
$f13 = make_dynamic_ok(SplFileInfo::class);
echo "p13:", $f13->getPathname(), "\n";
try {
    make_dynamic_extra(InheritedInfo::class);
} catch (ArgumentCountError $e) {
    echo "c14:", $e->getMessage(), "\n";
}
$localIter = new CountingIter("dyn-local", ["local-file"]);
$f15 = make_dynamic_local_ok(InheritedInfo::class, $localIter);
echo "p15:", $f15->getPathname(), ":", $localIter->rewinds, "\n";
$cls = SplFileInfo::class;
try {
    new $cls(...agg("dyn-probe", [new Probe("elem16")]), ...later_throw("16"));
} catch (RuntimeException $e) {
    echo "c16:", $e->getMessage(), "\n";
}
"#,
    );
    let two = "SplFileInfo::__construct() expects exactly 1 argument, 2 given";
    let int_err = "Only arrays and Traversables can be unpacked, int given";
    assert_eq!(
        out.stdout,
        format!(
            concat!(
                "new-agg:d-get\nget-agg:d-get\ndel-agg:d-get\nc1:boom-get:d-get\n",
                "new-ci:d-val\nrewind:d-val:1\nvalid:d-val:0\ndel-ci:d-val\nc2:boom-valid:d-val\n",
                "new:p3\nnew-ci:d-cur\nrewind:d-cur:1\nvalid:d-cur:0\ncurrent:d-cur:0\ndel-ci:d-cur\ndel:p3\nc3:boom-current:d-cur\n",
                "c4:{int_err}\n",
                "new-agg:d-stat-err\nget-agg:d-stat-err\ndel-agg:d-stat-err\nc5:boom-get:d-stat-err\n",
                "new-ci:d-ok\nrewind:d-ok:1\nvalid:d-ok:0\ncurrent:d-ok:0\nvalid:d-ok:1\ndel-ci:d-ok\nlater:6\np6:direct-file\n",
                "new-agg:d-empty\nget-agg:d-empty\ndel-agg:d-empty\nlater-str:static-file\np7:static-file\n",
                "new:elem8\nnew-agg:d-probe-ok\nget-agg:d-probe-ok\ndel-agg:d-probe-ok\nlater:8\nstr:elem8\ndel:elem8\np8:elem8\n",
                "new:elem9\nnew-agg:d-probe-err\nget-agg:d-probe-err\ndel-agg:d-probe-err\nlater-throw:9\ndel:elem9\nc9:boom-later:9\n",
                "new-ci:inh-ok\nrewind:inh-ok:1\nvalid:inh-ok:0\ncurrent:inh-ok:0\nvalid:inh-ok:1\ndel-ci:inh-ok\nlater:10\nc10:{two}\n",
                "new-ci:dyn-err\nrewind:dyn-err:1\nvalid:dyn-err:0\ndel-ci:dyn-err\nc11:boom-valid:dyn-err\n",
                "new:dyn-prefix\nnew-agg:dyn-get\nget-agg:dyn-get\ndel-agg:dyn-get\ndel:dyn-prefix\nc12:boom-get:dyn-get\n",
                "new-ci:dyn-ok\nrewind:dyn-ok:1\nvalid:dyn-ok:0\ncurrent:dyn-ok:0\nvalid:dyn-ok:1\ndel-ci:dyn-ok\nlater:dyn-ok\np13:dyn-file\n",
                "new-agg:dyn-extra\nget-agg:dyn-extra\ndel-agg:dyn-extra\nlater:dyn-extra\nc14:{two}\n",
                "new-ci:dyn-local\nrewind:dyn-local:1\nvalid:dyn-local:0\ncurrent:dyn-local:0\nvalid:dyn-local:1\nlater:dyn-local\np15:local-file:1\n",
                "new:elem16\nnew-agg:dyn-probe\nget-agg:dyn-probe\ndel-agg:dyn-probe\nlater-throw:16\ndel:elem16\nc16:boom-later:16\n",
                "del-ci:dyn-local\n",
            ),
            two = two,
            int_err = int_err,
        ),
        "stderr: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "stderr: {}",
        out.stderr
    );
}

/// Verifies SplFileInfo factories honor explicit and stored class-string overrides.
#[test]
fn test_spl_file_info_factory_class_overrides() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
class MyInfo extends SplFileInfo {}
class MyFile extends SplFileObject {}

mkdir("docs");
file_put_contents("docs/a.txt", "one\n");

$info = new SplFileInfo("docs/a.txt");
$direct = $info->getFileInfo(MyInfo::class);
var_dump($direct instanceof MyInfo);
var_dump($direct->getFilename());

$info->setInfoClass(MyInfo::class);
$fileInfo = $info->getFileInfo();
$pathInfo = $info->getPathInfo();
var_dump($fileInfo instanceof MyInfo);
var_dump($pathInfo instanceof MyInfo);
var_dump($pathInfo->getPathname());

$info->setFileClass(MyFile::class);
$file = $info->openFile("r");
var_dump($file instanceof MyFile);
echo trim($file->fgets());

unlink("docs/a.txt");
rmdir("docs");
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "string(5) \"a.txt\"\n",
            "bool(true)\n",
            "bool(true)\n",
            "string(4) \"docs\"\n",
            "bool(true)\n",
            "one",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies directory, filesystem, and glob iterators over real files.
#[test]
fn test_directory_filesystem_and_glob_iterators() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("tree");
mkdir("tree/sub");
file_put_contents("tree/a.txt", "a");
file_put_contents("tree/b.log", "b");
file_put_contents("tree/sub/c.txt", "c");

$dot = false;
$file = false;
$dir = new DirectoryIterator("tree");
foreach ($dir as $_) {
    if ($dir->isDot()) {
        $dot = true;
    }
    if ($dir->getFilename() === "a.txt" && $dir->isFile()) {
        $file = true;
    }
}
echo $dot ? "dot" : "nodot";
echo "|";
echo $file ? "file" : "nofile";
echo "\n";

$fs = new FilesystemIterator(
    "tree",
    FilesystemIterator::KEY_AS_FILENAME |
    FilesystemIterator::CURRENT_AS_PATHNAME |
    FilesystemIterator::SKIP_DOTS
);
$seenA = false;
$seenS = false;
foreach ($fs as $key => $path) {
    if ($key === "a.txt") {
        $seenA = $path === "tree/a.txt";
    }
    if ($key === "sub") {
        $seenS = $path === "tree/sub";
    }
}
echo $seenA ? "A" : "!";
echo $seenS ? "S" : "!";
echo "\n";

$glob = new GlobIterator(
    "tree/*.txt",
    FilesystemIterator::KEY_AS_FILENAME | FilesystemIterator::CURRENT_AS_PATHNAME
);
echo count($glob);
foreach ($glob as $key => $path) {
    echo "|";
    echo $key;
    echo "=";
    echo $path;
}
echo "\n";

unlink("tree/sub/c.txt");
rmdir("tree/sub");
unlink("tree/a.txt");
unlink("tree/b.log");
rmdir("tree");
"#,
    );
    assert_eq!(out, "dot|file\nAS\n1|a.txt=tree/a.txt\n");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies SplFileObject stream methods use byte offsets and preserve file position.
#[test]
fn test_spl_file_object_stream_position_methods() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("stream.txt", "abcdef\nsecond\n");
$file = new SplFileObject("stream.txt", "r+");
echo $file->fread(3);
echo "|";
echo $file->ftell();
$file->fseek(4);
echo "|";
echo $file->fread(2);
$file->fseek(0);
$file->fwrite("XY");
$file->fseek(0);
echo "|";
echo $file->fread(6);
$file->ftruncate(4);
$file->fseek(0);
echo "|";
echo $file->fread(10);
unlink("stream.txt");
"#,
    );
    assert_eq!(out, "abc|3|ef|XYcdef|XYcd");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies SplTempFileObject uses a writable stream for basic read/write cycles.
#[test]
fn test_spl_temp_file_object_stream_read_write() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$tmp = new SplTempFileObject(5);
echo $tmp->getPathname();
echo "|";
$tmp->fwrite("temp\nline\n");
$tmp->rewind();
echo trim($tmp->fgets());
echo "|";
echo trim($tmp->fgets());
echo "|";
$memory = new SplTempFileObject(-1);
echo $memory->getPathname();
"#,
    );
    assert_eq!(out, "php://temp/maxmemory:5|temp|line|php://memory");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies SplTempFileObject keeps small contents in memory with seek/read/write state.
#[test]
fn test_spl_temp_file_object_memory_buffer_before_spill() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$tmp = new SplTempFileObject(10);
echo $tmp->getPathname();
echo "|";
echo $tmp->ftell();
echo "|";
echo $tmp->fwrite("abc");
echo "|";
echo $tmp->ftell();
$tmp->fseek(1);
$tmp->fwrite("Z");
$tmp->rewind();
echo "|";
echo $tmp->fread(3);
$stat = $tmp->fstat();
echo "|";
echo $stat["size"];
echo "|";
echo count($stat);
"#,
    );
    assert_eq!(out, "php://temp/maxmemory:10|0|3|3|aZc|3|26");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies SplTempFileObject spills after maxMemory while preserving stream position.
#[test]
fn test_spl_temp_file_object_spills_after_threshold() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$tmp = new SplTempFileObject(3);
$tmp->fwrite("abc");
echo $tmp->ftell();
echo "|";
$tmp->fwrite("d");
echo $tmp->ftell();
$tmp->fseek(1);
$tmp->fwrite("YY");
$tmp->rewind();
echo "|";
echo $tmp->fread(4);
$tmp->ftruncate(2);
$tmp->rewind();
echo "|";
echo $tmp->fread(10);
"#,
    );
    assert_eq!(out, "3|4|aYYd|aY");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies negative maxMemory uses php://memory and never needs spill for large writes.
#[test]
fn test_spl_temp_file_object_negative_memory_uses_memory_stream() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$tmp = new SplTempFileObject(-1);
echo $tmp->getPathname();
$tmp->fwrite("first\nsecond\n");
$tmp->rewind();
echo "|";
echo trim($tmp->fgets());
echo "|";
echo trim($tmp->fgets());
echo "|";
echo $tmp->eof() ? "eof" : "more";
"#,
    );
    assert_eq!(out, "php://memory|first|second|eof");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies DirectoryIterator foreach values stay typed objects for method dispatch.
#[test]
fn test_directory_iterator_foreach_value_supports_direct_methods() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("tree");
file_put_contents("tree/a.txt", "a");

$seen = false;
foreach (new DirectoryIterator("tree") as $entry) {
    if (!$entry->isDot() && $entry->getFilename() === "a.txt" && $entry->isFile()) {
        $seen = true;
    }
}
echo $seen ? "entry" : "missing";

unlink("tree/a.txt");
rmdir("tree");
"#,
    );
    assert_eq!(out, "entry");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies FilesystemIterator foreach values support direct file-info methods in default mode.
#[test]
fn test_filesystem_iterator_foreach_value_supports_direct_methods() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("tree");
file_put_contents("tree/a.txt", "a");

$seen = false;
foreach (new FilesystemIterator("tree") as $entry) {
    if ($entry->getFilename() === "a.txt" && $entry->isFile()) {
        $seen = true;
    }
}
echo $seen ? "entry" : "missing";

unlink("tree/a.txt");
rmdir("tree");
"#,
    );
    assert_eq!(out, "entry");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies RecursiveDirectoryIterator honors FOLLOW_SYMLINKS for child detection.
#[test]
fn test_recursive_directory_iterator_follow_symlinks_flag() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("root");
mkdir("root/child");
file_put_contents("root/child/leaf.txt", "leaf");
symlink("child", "root/linkchild");

$plain = new RecursiveDirectoryIterator(
    "root",
    FilesystemIterator::KEY_AS_FILENAME | FilesystemIterator::SKIP_DOTS
);
$plainLinkHasChildren = false;
foreach ($plain as $key => $entry) {
    if ($key === "linkchild") {
        $plainLinkHasChildren = $plain->hasChildren();
    }
}

$follow = new RecursiveDirectoryIterator(
    "root",
    FilesystemIterator::KEY_AS_FILENAME |
    FilesystemIterator::SKIP_DOTS |
    RecursiveDirectoryIterator::FOLLOW_SYMLINKS
);
$followLinkHasChildren = false;
foreach ($follow as $key => $entry) {
    if ($key === "linkchild") {
        $followLinkHasChildren = $follow->hasChildren();
    }
}

echo $plainLinkHasChildren ? "plain" : "plain-no";
echo "|";
echo $followLinkHasChildren ? "follow" : "follow-no";

unlink("root/linkchild");
unlink("root/child/leaf.txt");
rmdir("root/child");
rmdir("root");
"#,
    );
    assert_eq!(out, "plain-no|follow");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies RecursiveDirectoryIterator and RecursiveCachingIterator child wrapping.
#[test]
fn test_recursive_directory_and_recursive_caching_iterators() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("root");
mkdir("root/child");
file_put_contents("root/child/leaf.txt", "leaf");
file_put_contents("root/top.txt", "top");

$it = new RecursiveDirectoryIterator(
    "root",
    FilesystemIterator::KEY_AS_FILENAME |
    FilesystemIterator::CURRENT_AS_PATHNAME |
    FilesystemIterator::SKIP_DOTS
);
foreach ($it as $key => $path) {
    if ($key === "child" && $it->hasChildren()) {
        echo "child:";
        $child = $it->getChildren();
        echo $child instanceof RecursiveDirectoryIterator ? "wrapped" : "missing";
        $child->rewind();
        echo ":";
        echo $child->key();
        echo "=";
        echo $child->current();
    }
}
echo "\n";

$cache = new RecursiveCachingIterator(new RecursiveArrayIterator(["keep" => ["leaf" => 7]]));
$cache->rewind();
echo $cache->hasChildren() ? "has" : "none";
$wrapped = $cache->getChildren();
$wrapped->rewind();
echo "|";
echo $wrapped->key();
echo "=";
echo $wrapped->current();
echo "\n";

unlink("root/child/leaf.txt");
rmdir("root/child");
unlink("root/top.txt");
rmdir("root");
"#,
    );
    assert_eq!(out, "child:wrapped:leaf.txt=root/child/leaf.txt\nhas|leaf=7\n");
    let _ = fs::remove_dir_all(&dir);
}
