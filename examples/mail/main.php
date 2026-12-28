<?php
// Sends mail with mail(). The project's elephc.toml sets sendmail_path to `cat`, so the
// messages are printed instead of delivered:
//
//   elephc build examples/mail/main.php
//   ./examples/mail/main

// Headers can be an array; a list of values repeats the header.
$sent = mail(
    "ada@example.com",
    "Report ready",
    "The nightly report is ready.",
    ["From" => "reports@example.com", "X-Tag" => ["nightly", "report"]],
);
echo "sent: ", $sent ? "yes" : "no", "\n\n";

// Text from a form cannot add headers: a line break in the subject becomes a space.
$subject = "Hello\nBcc: everyone@example.com";
mail("ada@example.com", $subject, "Only one recipient.");
echo "\n";

// An array of headers is checked before anything is sent.
try {
    mail("ada@example.com", "Hello", "Hi", ["Reply-To" => "me@example.com\r\nBcc: x@example.com"]);
} catch (ValueError $e) {
    echo "refused: ", $e->getMessage(), "\n";
}
