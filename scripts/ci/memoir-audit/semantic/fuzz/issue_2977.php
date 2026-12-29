<?php
function bump(?int &$v): void { $v = $v === null ? 7 : $v + 1; }
function run(?int $x): void { bump($x); echo $x; }
run(5);
run(null);
