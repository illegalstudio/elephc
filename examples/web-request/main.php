<?php
// elephc-web Phase 2: request input via standard PHP superglobals.
//
// Compile: cargo run -- build --web examples/web-request/main.php
// Run:     ./examples/web-request/main --listen 127.0.0.1:8080
// Try:     curl 'http://127.0.0.1:8080/hello?name=ada'
//          curl -d 'msg=hi' http://127.0.0.1:8080/
//          curl -d '{"x":1}' -H 'Content-Type: application/json' http://127.0.0.1:8080/
//          curl -X PUT -F title=Notes -F file=@README.md http://127.0.0.1:8080/
//
// Each request re-runs this script from a fresh state; $_SERVER/$_GET/$_POST are
// rebuilt per request and are readable inside any function. Whatever you echo
// becomes the response body.

echo "Method: " . $_SERVER['REQUEST_METHOD'] . "\n";
echo "URI:    " . $_SERVER['REQUEST_URI'] . "\n";

if (isset($_GET['name'])) {
    echo "Hello, " . $_GET['name'] . "!\n";
}

if (isset($_POST['msg'])) {
    echo "You said: " . $_POST['msg'] . "\n";
}

// PHP fills $_POST for POST only; request_parse_body() reads the form of any other method.
if ($_SERVER['REQUEST_METHOD'] === 'PUT') {
    try {
        [$fields, $files] = request_parse_body(['max_input_vars' => 50]);
        echo "Fields: " . json_encode($fields) . "\n";
        foreach ($files as $name => $file) {
            echo "File:   $name = {$file['name']} ({$file['size']} bytes)\n";
        }
    } catch (RequestParseBodyException $e) {
        http_response_code(400);
        echo "Bad form: " . $e->getMessage() . "\n";
    }
    exit;
}

$raw = file_get_contents('php://input');
if ($raw !== false && $raw !== '') {
    echo "Raw body: " . $raw . "\n";
}
