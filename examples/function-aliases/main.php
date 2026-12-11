<?php

// PHP keeps several historical function names as aliases of newer ones.
// elephc compiles each alias to the same native code as the function it names.

// doubleval() is floatval().
$price = doubleval("19.90 EUR");
echo "price: ", $price, "\n";

// key_exists() is array_key_exists(): it finds keys whose value is null.
$settings = ["debug" => null, "level" => 3];
echo "debug set: ", key_exists("debug", $settings) ? "yes" : "no", "\n";
echo "trace set: ", key_exists("trace", $settings) ? "yes" : "no", "\n";

// pos() is current(): it reads the element under the array's internal pointer.
$queue = ["first", "second", "third"];
next($queue);
echo "at pointer: ", pos($queue), "\n";

// strchr() is strstr().
$email = "user@example.com";
echo "domain: ", strchr($email, "@"), "\n";
echo "account: ", strchr($email, "@", true), "\n";

// fputs() is fwrite(); set_file_buffer() is stream_set_write_buffer().
$stream = fopen("php://memory", "w+");
set_file_buffer($stream, 0);
$written = fputs($stream, "written through an alias");
echo "bytes: ", $written, "\n";

// socket_get_status() is stream_get_meta_data(), on any stream.
$status = socket_get_status($stream);
echo "seekable: ", $status["seekable"] ? "yes" : "no", "\n";
rewind($stream);
echo "content: ", fread($stream, 64), "\n";
fclose($stream);

// diskfreespace() is disk_free_space().
echo "free space known: ", diskfreespace(".") > 0 ? "yes" : "no", "\n";

// Aliases are ordinary functions: they work as callables too.
echo "floats: ", implode(", ", array_map("doubleval", ["1.5", "2", "0.25"])), "\n";

// get_debug_type() names a value the way PHP's type errors do.
foreach ([1, 1.5, "text", [1], null, true, new ArrayObject()] as $value) {
    echo get_debug_type($value), " ";
}
echo "\n";

// uniqid() builds a time-based identifier: 13 hexadecimal digits after the prefix.
$id = uniqid("job_");
echo "id length: ", strlen($id), "\n";
