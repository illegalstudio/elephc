/* Calls a get_browser() export with and without elephc_init(), and stays alive when the
   library's browscap startup fails. */
#include "libbrowser.h"
#include <stdio.h>
#include <string.h>

/* Asks the library about one agent and prints the status and the answer. */
static void ask(const char *agent) {
    char *out = NULL;
    size_t length = 0;
    int status = browser(agent, strlen(agent), &out, &length);
    printf("%d:%.*s\n", status, (int)length, out != NULL ? out : "");
    if (out != NULL) elephc_free(out);
}

/* `init` initializes the library explicitly; otherwise the first export starts it lazily. */
int main(int argc, char **argv) {
    if (argc > 1 && strcmp(argv[1], "init") == 0) printf("init:%d\n", elephc_init());
    ask("exact agent");
    ask("Firefox/120.0");
    elephc_shutdown();
    puts("host alive");
    return 0;
}
