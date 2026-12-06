#include <sys/attr.h>
#include <sys/clonefile.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#include <fcntl.h>
#include <unistd.h>
#include <stdlib.h>
static void q(const char*p){
  struct attrlist al; memset(&al,0,sizeof al); al.bitmapcount=ATTR_BIT_MAP_COUNT;
  al.forkattr = ATTR_CMNEXT_CLONEID|ATTR_CMNEXT_CLONE_REFCNT|ATTR_CMNEXT_PRIVATESIZE;
  struct { uint32_t len; uint64_t cloneid; uint32_t refcnt; off_t priv; } __attribute__((packed)) b;
  /* order: PRIVATESIZE(8), CLONEID(0x100), CLONE_REFCNT(0x1000) -- kernel order follows bit order */
  struct { uint32_t len; off_t priv; uint64_t cid; uint32_t rc; } __attribute__((packed)) r; memset(&r,0,sizeof r);
  int rc=getattrlist(p,&al,&r,sizeof r,FSOPT_ATTR_CMN_EXTENDED|FSOPT_NOFOLLOW);
  if(rc){perror("getattrlist");return;}
  printf("%s len=%u priv=%lld cloneid=%llu refcnt=%u\n",p,r.len,(long long)r.priv,(unsigned long long)r.cid,r.rc);
}
int main(int c,char**v){
  char d[]="/tmp/e24probe/XXXXXX"; mkdtemp(d); char a[256],b[256],h[256],e[256];
  snprintf(a,256,"%s/a",d);snprintf(b,256,"%s/b",d);snprintf(h,256,"%s/h",d);snprintf(e,256,"%s/e",d);
  int fd=open(a,O_CREAT|O_WRONLY,0644); char buf[65536]; for(int i=0;i<65536;i++)buf[i]=rand(); write(fd,buf,65536); fsync(fd); close(fd);
  q(a); clonefile(a,b,0); q(a); q(b); link(a,h); q(a);
  clonefile(a,e,0); q(e);
  
  /* partial edit of b */
  fd=open(b,O_WRONLY); pwrite(fd,"XXXXXXXX",8,4096); fsync(fd); close(fd);
  puts("after partial edit of b:"); q(a); q(b); q(e);
  /* edit e at offset 0 and a at 0 */
  fd=open(e,O_WRONLY); pwrite(fd,"YYYYYYYY",8,0); fsync(fd); close(fd);
  puts("after partial edit of e:"); q(a); q(b); q(e);
  unlink(h); unlink(e);
  puts("after unlink h,e:"); q(a); q(b);
  printf("dir %s\n",d); return 0; }
