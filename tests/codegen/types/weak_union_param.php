<?php
// A boxed value bound to a bool or scalar-union parameter in coercive mode.
function fb(bool $x) { var_dump($x); }
function fis(int|string $x) { var_dump($x); }
function ffs(float|string $x) { var_dump($x); }
function fif(int|float $x) { var_dump($x); }
function fib(int|bool $x) { var_dump($x); }
class O { public function __toString() { return "o"; } }
function vals(): array { return [true, false, null, 0, 5, -3, 1.5, 2.0, "", "abc", "12", "1.5", " 7", "7 ", "1e2", [], [1], new O, new stdClass]; }
function say(TypeError $e) { echo "TE: ", explode(", called", $e->getMessage())[0], "\n"; }
set_error_handler(function ($no, $msg) { echo "[$msg]"; return true; });
$vs = vals();
foreach ($vs as $i => $v) { echo "fb $i: "; try { fb($v); } catch (TypeError $e) { say($e); } }
foreach ($vs as $i => $v) { echo "fis $i: "; try { fis($v); } catch (TypeError $e) { say($e); } }
foreach ($vs as $i => $v) { echo "ffs $i: "; try { ffs($v); } catch (TypeError $e) { say($e); } }
foreach ($vs as $i => $v) { echo "fif $i: "; try { fif($v); } catch (TypeError $e) { say($e); } }
foreach ($vs as $i => $v) { echo "fib $i: "; try { fib($v); } catch (TypeError $e) { say($e); } }
