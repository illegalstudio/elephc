<?php

// Hashing — the full PHP hash family, backed by the pure-Rust elephc-crypto
// staticlib (no CommonCrypto/libcrypto system dependency on any target).

echo "--- one-shot digests ---\n";
echo "md5:        " . md5("hello") . "\n";
echo "sha1:       " . sha1("hello") . "\n";
echo "sha256:     " . hash("sha256", "hello") . "\n";
echo "sha3-256:   " . hash("sha3-256", "hello") . "\n";
echo "ripemd160:  " . hash("ripemd160", "hello") . "\n";
echo "crc32b:     " . hash("crc32b", "hello") . "\n";

// $binary = true returns the raw digest bytes; bin2hex renders them readable.
echo "raw sha256: " . bin2hex(hash("sha256", "hello", true)) . "\n";

echo "\n--- HMAC ---\n";
echo "hmac-sha256: " . hash_hmac("sha256", "the message", "the key") . "\n";

echo "\n--- timing-safe comparison ---\n";
$expected = hash("sha256", "secret");
echo "match:    " . (hash_equals($expected, hash("sha256", "secret")) ? "yes" : "no") . "\n";
echo "mismatch: " . (hash_equals($expected, hash("sha256", "guess")) ? "yes" : "no") . "\n";

echo "\n--- hashing a file ---\n";
file_put_contents("greeting.txt", "hello");
echo "hash_file(sha256): " . hash_file("sha256", "greeting.txt") . "\n";

echo "\n--- incremental hashing ---\n";
$ctx = hash_init("sha256");
hash_update($ctx, "hel");
hash_update($ctx, "lo");
echo "incremental sha256: " . hash_final($ctx) . "\n";

// hash_copy clones a context so two digests can share a common prefix.
$base = hash_init("sha256");
hash_update($base, "shared-");
$branch = hash_copy($base);
hash_update($base, "left");
hash_update($branch, "right");
echo "branch A: " . hash_final($base) . "\n";
echo "branch B: " . hash_final($branch) . "\n";

echo "\n--- HMAC streaming ---\n";
$mac = hash_init("sha256", HASH_HMAC, "the key");
hash_update($mac, "the ");
hash_update($mac, "message");
echo "streamed hmac:  " . hash_final($mac) . "\n";

echo "\n--- seeds (MurmurHash3, xxHash) ---\n";
echo "xxh32 seed 42:  " . hash("xxh32", "hello", false, ["seed" => 42]) . "\n";
echo "xxh64 seed 42:  " . hash("xxh64", "hello", options: ["seed" => 42]) . "\n";
echo "murmur3a seed:  " . hash("murmur3a", "hello", false, ["seed" => 1]) . "\n";

echo "\n--- key derivation ---\n";
echo "pbkdf2-sha256:  " . hash_pbkdf2("sha256", "password", "salt", 1000, 32) . "\n";
echo "hkdf-sha256:    " . bin2hex(hash_hkdf("sha256", "key material", 16, "info", "salt")) . "\n";

echo "\n--- crypt() password hashes ---\n";
// The salt names the algorithm; hashing again with the stored hash as the salt
// verifies a password. The hashes match PHP's on every target.
$stored = crypt("correct horse", '$6$rounds=5000$examplesalt$');
echo "sha512-crypt:   " . $stored . "\n";
echo "verify good:    " . (hash_equals($stored, crypt("correct horse", $stored)) ? "yes" : "no") . "\n";
echo "verify bad:     " . (hash_equals($stored, crypt("wrong horse", $stored)) ? "yes" : "no") . "\n";
echo "bcrypt:         " . crypt("correct horse", '$2y$05$abcdefghijklmnopqrstuu') . "\n";
echo "unknown salt:   " . crypt("correct horse", '$9$nope') . "\n";

echo "\n--- files and streams ---\n";
echo "md5_file:       " . md5_file("greeting.txt") . "\n";
echo "sha1_file:      " . sha1_file("greeting.txt") . "\n";
echo "hash_hmac_file: " . hash_hmac_file("sha256", "greeting.txt", "the key") . "\n";
$whole = hash_init("sha256");
hash_update_file($whole, "greeting.txt");
echo "update_file:    " . hash_final($whole) . "\n";
$partial = hash_init("sha256");
$stream = fopen("greeting.txt", "rb");
echo "bytes consumed: " . hash_update_stream($partial, $stream, 3) . "\n";
fclose($stream);
echo "first 3 bytes:  " . hash_final($partial) . "\n";
echo "hmac algos:     " . count(hash_hmac_algos()) . "\n";

// A context that is never finalized is auto-freed at scope exit: the runtime
// calls elephc_crypto_free through __rt_mixed_free_deep (tag-9 kind-2) when
// the Mixed box's refcount reaches zero. No leak, no double-free.
function leak_ctx(): void {
    $ctx = hash_init("sha256");
    hash_update($ctx, "abandoned");
    // No hash_final() — $ctx is auto-freed when the function returns.
}
leak_ctx();
echo "\n--- auto-free scope cleanup ---\n";
echo "unfinalized context freed without crash\n";

echo "\n--- supported algorithms ---\n";
echo "count: " . count(hash_algos()) . "\n";

// An unknown algorithm throws a catchable \ValueError.
try {
    hash("not-a-real-algo", "x");
} catch (\ValueError $e) {
    echo "caught: " . $e->getMessage() . "\n";
}
