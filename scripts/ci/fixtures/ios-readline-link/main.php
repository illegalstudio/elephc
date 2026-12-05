<?php

// Library exports cannot reach the readline bridge (its foreign calls are opaque to the
// termination proof), so unexported functions reference it: the bridge is still linked
// and its symbols are resolved against the iOS archive.
function ios_readline_prompt(): string|false {
    return readline("> ");
}

function ios_readline_history_count(): int {
    readline_clear_history();
    readline_add_history("ios");
    return count(readline_list_history());
}

#[Export]
function ios_readline_link_smoke(): int {
    return 1;
}
