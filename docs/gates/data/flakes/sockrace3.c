// Mirrors the Swift client/daemon: reader THREAD with a blocking read() on the client fd; main thread writes the
// request; server accept thread -> serve thread: read request, then shutdown(SHUT_RDWR) [mode 0] or close [mode 1]
// (server fd never closed in mode 0, like TestDaemon). A stall = the client read does not return within 2 s.
#include <sys/socket.h>
#include <sys/un.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <time.h>
static int mode;
struct S { int lfd; };
static void *serve(void *arg) {
    int fd = (int)(long)arg; char b[256]; ssize_t n = read(fd, b, sizeof b);
    if (n > 0) { if (mode == 0) shutdown(fd, SHUT_RDWR); else if (mode == 1) close(fd); else { shutdown(fd, SHUT_RDWR); close(fd); } }
    if (mode == 0) while ((n = read(fd, b, sizeof b)) > 0) {}
    return 0;
}
static void *acceptor(void *arg) {
    int lfd = (int)(long)arg;
    for (;;) { int fd = accept(lfd, 0, 0); if (fd < 0) return 0; pthread_t t; pthread_create(&t, 0, serve, (void*)(long)fd); pthread_detach(t); }
}
struct R { int fd; volatile int done; };
static void *reader(void *arg) { struct R *r = arg; char b[64]; read(r->fd, b, sizeof b); r->done = 1; return 0; }
int main(int argc, char **argv) {
    int iters = atoi(argv[1]); mode = atoi(argv[2]); int stalls = 0;
    for (int i = 0; i < iters; i++) {
        char path[104]; snprintf(path, sizeof path, "/tmp/flakes/c/t%d.sock", getpid()); unlink(path);
        int lfd = socket(AF_UNIX, SOCK_STREAM, 0);
        struct sockaddr_un a = {0}; a.sun_family = AF_UNIX; strcpy(a.sun_path, path);
        bind(lfd, (struct sockaddr*)&a, sizeof a); listen(lfd, 8);
        pthread_t at; pthread_create(&at, 0, acceptor, (void*)(long)lfd); pthread_detach(at);
        int c = socket(AF_UNIX, SOCK_STREAM, 0);
        if (connect(c, (struct sockaddr*)&a, sizeof a) != 0) { perror("connect"); return 2; }
        struct R *r = calloc(1, sizeof *r); r->fd = c;
        pthread_t rt; pthread_create(&rt, 0, reader, r); pthread_detach(rt);
        write(c, "x\n", 2);
        struct timespec t0, t1; clock_gettime(CLOCK_MONOTONIC, &t0);
        while (!r->done) { usleep(20); clock_gettime(CLOCK_MONOTONIC, &t1);
            if ((t1.tv_sec - t0.tv_sec) * 1000 + (t1.tv_nsec - t0.tv_nsec) / 1000000 > 2000) { stalls++; fprintf(stderr, "STALL iter %d\n", i); break; } }
        if (r->done) { close(c); free(r); }  /* a stuck reader keeps its fd: abandon */
        close(lfd); unlink(path);
    }
    printf("mode=%d iters=%d stalls=%d\n", mode, iters, stalls);
    return 0;
}
