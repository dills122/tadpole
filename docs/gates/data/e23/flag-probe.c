// E23 raw probe: does any clonefile(2) flag bit strip extended attributes?
// Usage: flag-probe <existing empty directory, canonical path>
// Synthetic data only. Prints one line per flag bit: result, errno and the
// names of the xattrs on the clone.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <errno.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/clonefile.h>
#include <sys/xattr.h>

int main(int argc, char **argv) {
  if (argc != 2) return 2;
  char src[1024];
  snprintf(src, sizeof src, "%s/src", argv[1]);
  int fd = open(src, O_CREAT | O_WRONLY | O_TRUNC, 0644);
  if (fd < 0 || write(fd, "synthetic probe data\n", 21) != 21) return 3;
  close(fd);
  if (setxattr(src, "com.example.probe", "v", 1, 0, 0) != 0) return 4;
  for (unsigned flags = 0; flags <= 0x80; flags = flags ? flags << 1 : 1) {
    char dst[1024];
    snprintf(dst, sizeof dst, "%s/dst_%02x", argv[1], flags);
    int rc = clonefile(src, dst, flags);
    int e = errno;
    printf("flags=0x%02x rc=%d errno=%d", flags, rc, rc ? e : 0);
    if (rc == 0) {
      char names[1024];
      ssize_t n = listxattr(dst, names, sizeof names, 0);
      printf(" xattrs=[");
      for (ssize_t i = 0; i < n; i += strlen(names + i) + 1) printf("%s%s", i ? "," : "", names + i);
      printf("]");
    }
    printf("\n");
  }
  return 0;
}
