<?php
function v(SimpleXMLElement ...$n): void { echo "body\n"; }
$root = new SimpleXMLElement('<r/>');
try { v($root, $root->missing->child); } catch (TypeError $e) { echo explode(", called", $e->getMessage())[0], "\n"; }
