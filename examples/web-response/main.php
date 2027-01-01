<?php
// elephc-web Phase 3: response control (status + headers).
// Compile: cargo run -- build --web examples/web-response/main.php
// Run:     ./examples/web-response/main --listen 127.0.0.1:8080
// Try:     curl -i 'http://127.0.0.1:8080/?name=ada'    (200 + greeting)
//          curl -i 'http://127.0.0.1:8080/'             (400)
//          curl -i 'http://127.0.0.1:8080/?name=ada&plain=1'  (no X-Powered-By)
//          curl -i --compressed 'http://127.0.0.1:8080/?name=ada'  (gzip)

header('Content-Type: text/plain; charset=utf-8');

if (!isset($_GET['name'])) {
    http_response_code(400);
    echo "missing 'name' query parameter\n";
} else {
    http_response_code(200);
    header('X-Powered-By: elephc');
    if (isset($_GET['plain'])) {
        header_remove('X-Powered-By');
    }
    setcookie('visitor', $_GET['name'], ['path' => '/', 'httponly' => true, 'samesite' => 'Lax']);
    ob_start('ob_gzhandler');
    $pending = headers_list();
    echo "Hello, " . $_GET['name'] . "!\n";
    echo "Headers set by this script:\n";
    foreach ($pending as $line) {
        echo "  " . $line . "\n";
    }
    echo headers_sent() ? "Headers already sent\n" : "Headers still editable\n";
}
