<?php

declare(strict_types=1);

namespace Dom;

/**
 * elephc AOT SHIM — mirrors \Dom\CharacterData from php-src 8.5 ext-dom.
 * Type-resolution stub; see Node.php for the compliance contract.
 */
class CharacterData extends Node
{
    public ?Element $previousElementSibling = null;
    public ?Element $nextElementSibling = null;
    public string $data = '';
    public int $length = 0;
}
