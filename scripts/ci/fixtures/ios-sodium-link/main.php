<?php
$key = sodium_crypto_secretbox_keygen();
$nonce = str_repeat('n', SODIUM_CRYPTO_SECRETBOX_NONCEBYTES);
$ciphertext = sodium_crypto_secretbox('link', $nonce, $key);
echo sodium_crypto_secretbox_open($ciphertext, $nonce, $key), "\n";

$hash = password_hash('link', PASSWORD_BCRYPT);
echo password_verify('link', $hash) ? "ok\n" : "no\n";

#[Export]
function ios_sodium_link_smoke(): int {
    return 0;
}
