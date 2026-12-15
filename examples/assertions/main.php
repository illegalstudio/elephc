<?php

// assert() checks an invariant while zend.assertions is above 0, the default
// for development. A failing assertion throws AssertionError; its message is
// the description, or the source of the assertion when none is given.
// Build with `--ini zend.assertions=-1` and every assert() call, arguments
// included, is compiled away as on a production php.ini.

final class Account
{
    private int $balance = 0;

    public function deposit(int $amount): void
    {
        assert($amount > 0, "deposits must be positive");
        $this->balance += $amount;
    }

    public function withdraw(int $amount): void
    {
        assert($amount <= $this->balance);
        $this->balance -= $amount;
    }

    public function balance(): int
    {
        return $this->balance;
    }
}

$account = new Account();
$account->deposit(100);
$account->withdraw(30);
echo "Balance: ", $account->balance(), "\n";

foreach ([fn () => $account->deposit(-5), fn () => $account->withdraw(500)] as $operation) {
    try {
        $operation();
    } catch (AssertionError $error) {
        echo "Refused: ", $error->getMessage(), "\n";
    }
}

// A Throwable description is thrown as it is, so an assertion can raise the
// exception the caller already handles.
try {
    assert($account->balance() > 1000, new DomainException("not enough funds"));
} catch (DomainException $error) {
    echo "Domain error: ", $error->getMessage(), "\n";
}

// The directives move at run time too. zend.assertions=0 skips the call and
// its arguments; the deprecated assert.* switches still work, with a deprecation.
ini_set("zend.assertions", "0");
var_dump(assert(false));
ini_set("zend.assertions", "1");
echo "Assertions: ", ini_get("zend.assertions"), "\n";
