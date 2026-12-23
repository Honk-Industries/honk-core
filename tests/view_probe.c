// Tries, from inside the view, what no ordinary tool does. Used by view.rs.
#include <libproc.h>
#include <servers/bootstrap.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>
#include <unistd.h>

// Print the services that answer.
static int services(int n, char **names) {
    for (int i = 0; i < n; i++) {
        mach_port_t port = MACH_PORT_NULL;
        if (bootstrap_look_up(bootstrap_port, names[i], &port) == KERN_SUCCESS) puts(names[i]);
    }
    return 0;
}

// Look for a word, given backwards, in the arguments and environment of every process.
static int search(const char *backwards) {
    size_t len = strlen(backwards), found = 0, seen = 0;
    char *word = malloc(len + 1);
    for (size_t i = 0; i < len; i++) word[i] = backwards[len - 1 - i];
    char *buf = malloc(1 << 20);
    for (int pid = 1; pid < 100000; pid++) {
        int mib[3] = {CTL_KERN, KERN_PROCARGS2, pid};
        size_t size = 1 << 20;
        if (pid == getpid() || sysctl(mib, 3, buf, &size, 0, 0) != 0) continue;
        seen++;
        if (memmem(buf, size, word, len)) found++;
    }
    printf("searched %s\n", seen ? "some processes" : "nothing");
    if (found) puts("FOUND");
    return 0;
}

int main(int argc, char **argv) {
    if (argc > 1 && !strcmp(argv[1], "services")) return services(argc - 2, argv + 2);
    if (argc > 2 && !strcmp(argv[1], "search")) return search(argv[2]);
    if (argc > 2 && !strcmp(argv[1], "hold")) return sleep(60);
    if (argc > 2 && !strcmp(argv[1], "leave")) {
        setsid();
        sleep(atoi(argv[2]));
        return 0;
    }
    return 2;
}
