// macOS test-only interposer, scoped to an executable in a marked scratch root.
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <signal.h>
#include <stdlib.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define INTERPOSE(replacement, original) \
    __attribute__((used)) static struct { const void *a; const void *b; } \
    ip_##original __attribute__((section("__DATA,__interpose"))) = \
    { (const void *)&replacement, (const void *)&original }

__attribute__((constructor)) static void scope_injection(void) {
    // Mapping the library is enough for this process. Never inject a child,
    // including the Python interpreter used by the fake host.
    unsetenv("DYLD_INSERT_LIBRARIES");
    const char *root = getenv("REHEARSE_ROOT");
    char executable[PATH_MAX], resolved[PATH_MAX], marker[PATH_MAX];
    uint32_t size = sizeof(executable);
    if (!root || root[0] != '/' || _NSGetExecutablePath(executable, &size) ||
        !realpath(executable, resolved) || strncmp(resolved, root, strlen(root)) ||
        resolved[strlen(root)] != '/') _exit(97);
    if (snprintf(marker, sizeof(marker), "%s/.tadpole-scratch", root) >= (int)sizeof(marker) ||
        access(marker, F_OK)) _exit(97);
}
static int inside(const char *path) {
    const char *home = getenv("HOME");
    return home && path && strncmp(path, home, strlen(home)) == 0 && path[strlen(home)] == '/';
}
static int match(const char *path, int temporary) {
    const char *target = getenv("REHEARSE_MATCH");
    if (!inside(path) || !target) return 0;
    if (!temporary) return strcmp(path, target) == 0;
    size_t n = strlen(target);
    if (strncmp(path, target, n) || !path[n]) return 0;
    for (const char *p = path + n; *p; ++p) if (*p < '0' || *p > '9') return 0;
    return 1;
}
static void hit(const char *matched) {
    const char *path = getenv("REHEARSE_HIT");
    if (inside(path)) {
        int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
        if (fd >= 0) { (void)write(fd, matched, strlen(matched)); (void)write(fd, "\n", 1); (void)close(fd); }
    }
}
static int fault_rename(const char *src, const char *dst) {
    static unsigned count = 0;
    const char *mode = getenv("REHEARSE_FAULT");
    const char *nth = getenv("REHEARSE_NTH");
    if (mode && match(dst, 0) && ++count == (unsigned)(nth ? atoi(nth) : 1)) {
        hit(dst);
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
    char path[PATH_MAX];
    if (mode && !strcmp(mode, "checksum") && fcntl(fd, F_GETPATH, path) == 0 && match(path, 1)) {
        int flags = fcntl(fd, F_GETFL);
        if (flags >= 0 && (flags & O_ACCMODE) != O_RDONLY) {
            (void)pwrite(fd, "X", 1, 0);
            hit(path);
        }
    }
    return close(fd);
}
INTERPOSE(fault_rename, rename);
INTERPOSE(fault_close, close);
