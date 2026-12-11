// macOS test-only interposer. Loaded ONLY into an ad-hoc-signed scratch CLI.
// Deterministic SIGKILL at atomic placements; ENOSPC and copy corruption seams.
// No production hooks, arbitrary paths or signals: every target must be below HOME.
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define INTERPOSE(replacement, original) \
    __attribute__((used)) static struct { const void *a; const void *b; } \
    ip_##original __attribute__((section("__DATA,__interpose"))) = \
    { (const void *)&replacement, (const void *)&original }

static int inside(const char *path) {
    const char *home = getenv("HOME");
    return home && path && strncmp(path, home, strlen(home)) == 0 && path[strlen(home)] == '/';
}
static int match(const char *path) {
    const char *needle = getenv("REHEARSE_MATCH");
    return inside(path) && needle && strstr(path, needle);
}
static void hit(void) {
    const char *path = getenv("REHEARSE_HIT");
    if (inside(path)) {
        int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
        if (fd >= 0) { (void)write(fd, "hit\n", 4); (void)close(fd); }
    }
}
static int fault_rename(const char *src, const char *dst) {
    static unsigned count = 0;
    const char *mode = getenv("REHEARSE_FAULT");
    const char *nth = getenv("REHEARSE_NTH");
    if (mode && match(dst) && ++count == (unsigned)(nth ? atoi(nth) : 1)) {
        hit();
        if (!strcmp(mode, "kill-before")) { kill(getpid(), SIGKILL); _exit(99); }
        if (!strcmp(mode, "enospc")) { errno = ENOSPC; return -1; }
        int result = rename(src, dst);
        if (result == 0 && !strcmp(mode, "kill-after")) { kill(getpid(), SIGKILL); _exit(99); }
        return result;
    }
    return rename(src, dst);
}
static int fault_close(int fd) {
    const char *mode = getenv("REHEARSE_FAULT");
    char path[1024];
    if (mode && !strcmp(mode, "checksum") && fcntl(fd, F_GETPATH, path) == 0 && match(path)) {
        int flags = fcntl(fd, F_GETFL);
        if (flags >= 0 && (flags & O_ACCMODE) != O_RDONLY) {
            // Change the closed copy after sync, before copy_checked reads it back.
            (void)pwrite(fd, "X", 1, 0);
            hit();
        }
    }
    return close(fd);
}
INTERPOSE(fault_rename, rename);
INTERPOSE(fault_close, close);
