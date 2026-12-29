<?php
$payload = str_repeat("abcdefgh", 9000 + $argc);
$url = "data:," . $payload;
// md5() keeps its 8 MB argument in the concat scratch for the whole statement.
$out = md5(str_repeat("x", 8350000 + $argc)) . file_get_contents($url);
echo strlen($out), "\n";
