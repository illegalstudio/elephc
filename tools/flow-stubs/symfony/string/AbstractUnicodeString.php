<?php

declare(strict_types=1);

namespace Symfony\Component\String;

/**
 * elephc AOT SHIM — mirrors \Symfony\Component\String\AbstractUnicodeString
 * from symfony/string 8.2.3. Type-resolution stub; see functions.php for the
 * compliance contract. Constant values mirror ext-intl's Normalizer form
 * constants (verified against PHP 8.5.10: NFD=4, NFKD=8, NFC=16, NFKC=32).
 */
abstract class AbstractUnicodeString extends AbstractString
{
    public const int NFD = 4;
    public const int NFKD = 8;
    public const int NFC = 16;
    public const int NFKC = 32;

    public function ascii(array $rules = []): self
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }

    public function normalize(int $form = self::NFC): static
    {
        throw new \LogicException('elephc AOT shim: symfony/string is a type-resolution stub.');
    }
}
