<?php
function defaults(array &$items = [1, 2], string $text = "a", int $n = 1 % 0) { echo "unexpected"; }
for ($i = 0; $i < 3; $i++) {
    try { defaults(text: str_repeat("s", 2)); } catch (DivisionByZeroError $e) { echo "caught"; }
}
