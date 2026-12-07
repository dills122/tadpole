// E7 probe: can an unprivileged process create / list / delete an APFS snapshot on a user-mounted image volume?
#include <sys/snapshot.h>
#include <fcntl.h>
#include <stdio.h>
#include <string.h>
#include <errno.h>
#include <unistd.h>
#include <sys/attr.h>
int main(int argc, char **argv) {
  if (argc < 3) { fprintf(stderr, "usage: snapprobe <mount> <name>\n"); return 2; }
  int fd = open(argv[1], O_RDONLY);
  if (fd < 0) { printf("open: %s\n", strerror(errno)); return 1; }
  int r = fs_snapshot_create(fd, argv[2], 0);
  printf("fs_snapshot_create uid=%d r=%d errno=%d (%s)\n", (int)getuid(), r, r ? errno : 0, r ? strerror(errno) : "ok");
  if (r == 0) {
    r = fs_snapshot_delete(fd, argv[2], 0);
    printf("fs_snapshot_delete r=%d errno=%d (%s)\n", r, r?errno:0, r?strerror(errno):"ok");
  }
  close(fd);
  return 0;
}
