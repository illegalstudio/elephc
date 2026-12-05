<?php

function ios_readline_prompt(): string|false {
    return readline("> ");
}

#[Export]
function ios_readline_link_smoke(): int {
    readline_clear_history();
    readline_add_history("ios");
    return count(readline_list_history());
}
