//! Purpose:
//! Runs PHP 8.6's `SplObjectStorage::getHash()` semantics: custom hash keys and the
//! mutation guard that forbids touching any storage from inside an internal hash call.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop spl_object_storage`.
//!
//! Key details:
//! - The default hash is the 32-character `spl_object_hash()` shape, and a subclass
//!   override is used as the storage key, so two objects with the same hash share an entry.
//! - The guard is profile-gated: 8.6 throws the `Error`, 8.5 still allows the mutation.

use elephc::php_version::PhpVersion;

use crate::support::*;

/// Verifies that an overridden `getHash()` keys entries and keeps the first stored object.
#[test]
fn test_spl_object_storage_custom_hash_keys() {
    let out = compile_and_run(
        r#"<?php
class HashKeyed extends SplObjectStorage {
    public function getHash(object $object): string { return "k" . $object->id; }
}
class HashBox { public int $id = 0; public function __construct(int $id) { $this->id = $id; } }

$hashA = new HashBox(1);
$hashB = new HashBox(2);
$hashC = new HashBox(1);
$hashStorage = new HashKeyed();
$hashStorage->attach($hashA, "A");
$hashStorage->attach($hashB, "B");
$hashStorage->attach($hashC, "C");
$hashStorage->rewind();
echo $hashStorage->current() === $hashA ? "a" : "other", ":";
echo count($hashStorage), ":", $hashStorage[$hashA], ":", $hashStorage[$hashC], ":", $hashStorage[$hashB], ":";
echo $hashStorage->contains($hashC) ? "yes" : "no", ":";
$hashStorage->detach($hashC);
echo count($hashStorage), ":", $hashStorage->contains($hashA) ? "yes" : "no", ":";
$plain = new SplObjectStorage();
$plain->attach($hashA);
echo var_export($plain[$hashA], true), ":", strlen($plain->getHash($hashA)), "\n";
"#,
    );
    assert_eq!(out, "a:2:C:C:B:yes:1:no:NULL:32\n");
}

/// Verifies PHP 8.6's `getHash()` mutation guard across every mutating entry point.
#[test]
fn test_spl_object_storage_get_hash_mutation_guard_php86() {
    let out = compile_and_run_with_php_version(
        r#"<?php
class GuardBox { public int $id = 0; public function __construct(int $id) { $this->id = $id; } }

class OtherMutator extends SplObjectStorage {
    public SplObjectStorage $other;
    public function getHash(object $object): string {
        $this->other->attach(new GuardBox(99), "x");
        return "o" . $object->id;
    }
}
$otherMutator = new OtherMutator();
$otherMutator->other = new SplObjectStorage();
try { $otherMutator->attach(new GuardBox(1)); echo "other:accepted\n"; }
catch (\Error $error) { echo "other:", $error->getMessage(), ":", count($otherMutator), ":", count($otherMutator->other), "\n"; }

class SelfMutator extends SplObjectStorage {
    public bool $busy = false;
    public function getHash(object $object): string {
        if (!$this->busy) { $this->busy = true; $this->attach(new GuardBox(98)); }
        return "s" . $object->id;
    }
}
$selfMutator = new SelfMutator();
try { $selfMutator->attach(new GuardBox(2)); echo "self:accepted\n"; }
catch (\Error $error) { echo "self:", $error->getMessage(), ":", count($selfMutator), "\n"; }

class InfoMutator extends SplObjectStorage {
    public bool $busy = false;
    public function getHash(object $object): string {
        if (!$this->busy) { $this->busy = true; $this->setInfo("x"); }
        return "i" . $object->id;
    }
}
$infoMutator = new InfoMutator();
try { $infoMutator->attach(new GuardBox(3)); echo "info:accepted\n"; }
catch (\Error $error) { echo "info:", $error->getMessage(), ":", count($infoMutator), "\n"; }

class DimensionMutator extends SplObjectStorage {
    public bool $busy = false;
    public function getHash(object $object): string {
        if (!$this->busy) { $this->busy = true; $this[$object] = "x"; }
        return "d" . $object->id;
    }
}
$dimensionMutator = new DimensionMutator();
try { $dimensionMutator->attach(new GuardBox(4)); echo "dim:accepted\n"; }
catch (\Error $error) { echo "dim:", $error->getMessage(), ":", count($dimensionMutator), "\n"; }

class UnsetMutator extends SplObjectStorage {
    public bool $busy = false;
    public function getHash(object $object): string {
        if (!$this->busy) { $this->busy = true; unset($this[$object]); }
        return "u" . $object->id;
    }
}
$unsetMutator = new UnsetMutator();
try { $unsetMutator->attach(new GuardBox(5)); echo "unset:accepted\n"; }
catch (\Error $error) { echo "unset:", $error->getMessage(), ":", count($unsetMutator), "\n"; }

class DirectMutator extends SplObjectStorage {
    public bool $busy = false;
    public function getHash(object $object): string {
        if (!$this->busy) { $this->busy = true; $this->attach(new GuardBox(6)); }
        return "x" . $object->id;
    }
}
$directMutator = new DirectMutator();
$directMutator->getHash(new GuardBox(7));
echo "direct:", count($directMutator), "\n";
"#,
        PhpVersion::Php86,
    );
    assert_eq!(
        out,
        "other:Modification of SplObjectStorage during getHash() is prohibited:0:0\n\
         self:Modification of SplObjectStorage during getHash() is prohibited:0\n\
         info:Modification of SplObjectStorage during getHash() is prohibited:0\n\
         dim:Modification of SplObjectStorage during getHash() is prohibited:0\n\
         unset:Modification of SplObjectStorage during getHash() is prohibited:0\n\
         direct:1\n"
    );
}

/// Verifies PHP 8.5 still allows mutating a storage from inside an internal `getHash()`.
#[test]
fn test_spl_object_storage_get_hash_mutation_allowed_php85() {
    let out = compile_and_run_with_php_version(
        r#"<?php
class AllowedBox { public int $id = 0; public function __construct(int $id) { $this->id = $id; } }

class AllowedOther extends SplObjectStorage {
    public SplObjectStorage $other;
    public function getHash(object $object): string {
        $this->other->attach(new AllowedBox(99), "x");
        return "o" . $object->id;
    }
}
$allowedOther = new AllowedOther();
$allowedOther->other = new SplObjectStorage();
$allowedOther->attach(new AllowedBox(1));
echo "other:", count($allowedOther), ":", count($allowedOther->other), "\n";

class AllowedSelf extends SplObjectStorage {
    public bool $busy = false;
    public function getHash(object $object): string {
        if (!$this->busy) { $this->busy = true; $this->attach(new AllowedBox(98)); }
        return "s" . $object->id;
    }
}
$allowedSelf = new AllowedSelf();
$allowedSelf->attach(new AllowedBox(2));
echo "self:", count($allowedSelf), "\n";

class AllowedInfo extends SplObjectStorage {
    public bool $busy = false;
    public function getHash(object $object): string {
        if (!$this->busy) { $this->busy = true; $this->setInfo("x"); }
        return "i" . $object->id;
    }
}
$allowedInfo = new AllowedInfo();
$allowedInfo->attach(new AllowedBox(3));
echo "info:", count($allowedInfo), "\n";
"#,
        PhpVersion::Php85,
    );
    assert_eq!(out, "other:1:1\nself:2\ninfo:1\n");
}
