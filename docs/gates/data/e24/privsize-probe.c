#include <sys/stat.h>
#include <sys/attr.h>
#include <sys/clonefile.h>
#include <sys/statvfs.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#include <fcntl.h>
#include <unistd.h>
#include <stdlib.h>
static void q(const char*p){
  struct attrlist al; memset(&al,0,sizeof al); al.bitmapcount=ATTR_BIT_MAP_COUNT;
  al.forkattr = ATTR_CMNEXT_CLONEID|ATTR_CMNEXT_CLONE_REFCNT|ATTR_CMNEXT_PRIVATESIZE;
  struct { uint32_t len; off_t priv; uint64_t cid; uint32_t rc; } __attribute__((packed)) r; memset(&r,0,sizeof r);
  if(getattrlist(p,&al,&r,sizeof r,FSOPT_ATTR_CMN_EXTENDED|FSOPT_NOFOLLOW)){perror("ga");return;}
  struct log2phys l={0,1<<30,0}; int fd=open(p,O_RDONLY); fcntl(fd,F_LOG2PHYS_EXT,&l);
  struct stat st; fstat(fd,&st);
  printf("size=%lld blocks*512=%lld priv=%lld rc=%u\n",(long long)st.st_size,(long long)st.st_blocks*512,(long long)r.priv,r.rc); close(fd);
}
int main(){
  char d[]="/tmp/e24probe/XXXXXX"; mkdtemp(d); char buf[300000]; for(int i=0;i<300000;i++)buf[i]=rand();
  long sizes[]={5,4096,4097,16384,16385,100000,300000};
  struct statvfs sv; statvfs(d,&sv); printf("frsize=%lu bsize=%lu\n",sv.f_frsize,sv.f_bsize);
  for(int i=0;i<7;i++){char p[256]; snprintf(p,256,"%s/f%d",d,i); int fd=open(p,O_CREAT|O_WRONLY,0644); write(fd,buf,sizes[i]); fsync(fd); close(fd); q(p);}
  printf("%s\n",d); return 0;}
