// The Swift client's own teardown: UnixSocketConnection.close() = shutdown(fd, SHUT_RDWR) on the CLIENT socket while the
// client's reader thread is blocked in read() on it; the reader closes the fd after read returns. The server end stays open
// and silent (a live daemon). A stall = the reader does not return within 2 s of the shutdown.
// mode 0: reader is certainly blocked first (usleep 300 us); mode 1: shutdown immediately after starting the reader.
#include <sys/socket.h>
#include <sys/un.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <time.h>
static void *serve(void *arg) { int fd = (int)(long)arg; char b[64]; while (read(fd, b, sizeof b) > 0) {} close(fd); return 0; }
static void *acceptor(void *arg) { int l = (int)(long)arg; for (;;) { int fd = accept(l, 0, 0); if (fd < 0) return 0; pthread_t t; pthread_create(&t, 0, serve, (void*)(long)fd); pthread_detach(t); } }
struct R { int fd; volatile int done; };
static void *reader(void *arg) { struct R *r = arg; char b[64]; read(r->fd, b, sizeof b); r->done = 1; return 0; }
int main(int argc, char **argv) {
    int iters = atoi(argv[1]), mode = atoi(argv[2]), stalls = 0;
    char path[104]; snprintf(path, sizeof path, "/tmp/flakes/c/u%d.sock", getpid()); unlink(path);
    int l = socket(AF_UNIX, SOCK_STREAM, 0); struct sockaddr_un a = {0}; a.sun_family = AF_UNIX; strcpy(a.sun_path, path);
    bind(l, (struct sockaddr*)&a, sizeof a); listen(l, 64);
    pthread_t at; pthread_create(&at, 0, acceptor, (void*)(long)l); pthread_detach(at);
    for (int i = 0; i < iters; i++) {
        int c = socket(AF_UNIX, SOCK_STREAM, 0);
        if (connect(c, (struct sockaddr*)&a, sizeof a) != 0) { perror("connect"); return 2; }
        struct R *r = calloc(1, sizeof *r); r->fd = c;
        pthread_t rt; pthread_create(&rt, 0, reader, r); pthread_detach(rt);
        if (mode == 0) usleep(300);
        shutdown(c, SHUT_RDWR);
        struct timespec t0, t1; clock_gettime(CLOCK_MONOTONIC, &t0);
        while (!r->done) { usleep(20); clock_gettime(CLOCK_MONOTONIC, &t1);
            if ((t1.tv_sec - t0.tv_sec) * 1000 + (t1.tv_nsec - t0.tv_nsec) / 1000000 > 2000) { stalls++; fprintf(stderr, "STALL iter %d\n", i); break; } }
        if (r->done) { close(c); free(r); }
    }
    printf("self-shutdown mode=%d iters=%d stalls=%d\n", mode, iters, stalls);
    unlink(path); return 0;
}
