"""Disposable macOS study only. D must contain the two pinned tools."""
import os,sys,ctypes,fcntl,struct,time,subprocess,json,shutil,tempfile,hashlib
from pathlib import Path
D=Path(os.environ['D']).resolve()
assert str(D).startswith('/private/tmp/cow-study.') and (D/'seed').is_file()
M=1048576
(D/'home').mkdir(exist_ok=True)
env=dict(PATH='/usr/bin:/bin:/usr/sbin:/sbin',HOME=str(D/'home'),TMPDIR=str(D),GIT_CONFIG_GLOBAL='/dev/null',GIT_CONFIG_NOSYSTEM='1',GIT_TERMINAL_PROMPT='0',GIT_AUTHOR_DATE='2026-12-05T00:00:00Z',GIT_COMMITTER_DATE='2026-12-05T00:00:00Z',LC_ALL='C')
def cmd(root,*args,check=True,extra=None):
 p=subprocess.run(list(map(str,args)),cwd=root,env={**env,**(extra or {})},capture_output=True,timeout=120)
 if check and p.returncode: raise RuntimeError((args,p.returncode,p.stderr[-500:]))
 return p
def g(root,*args): return cmd(root,'git',*args).stdout.decode().strip()
def init(base):
 r=base/'repo';r.mkdir();g(r,'init','-qb','main')
 for k,v in [('user.name','Probe'),('user.email','probe@example.invalid'),('gc.auto','0')]:g(r,'config',k,v)
 return r
def commit(r,msg='fixture'):
 g(r,'add','-A');g(r,'commit','-qm',msg);return g(r,'rev-parse','HEAD')
def clone(a,b):
 if ctypes.CDLL(None,use_errno=True).clonefile(os.fsencode(a),os.fsencode(b),0):raise OSError(ctypes.get_errno())
def blocks(p):
 # Only dense, uncompressed fixture files on one 4096-byte block volume.
 size=p.stat().st_size;pos=0;out=set()
 with p.open('rb') as f:
  while pos<size:
   _,length,offset=struct.unpack('=Iqq',fcntl.fcntl(f,65,struct.pack('=Iqq',0,size-pos,pos)))
   assert length>0 and offset>=0 and offset%4096==0,(p,pos,length,offset)
   length=min(length,size-pos)
   out.update(range(offset//4096,(offset+length+4095)//4096));pos+=length
 return out
def treeblocks(root):
 b=set()
 for p in root.rglob('*'):
  if p.is_file() and not p.is_symlink():b.update(blocks(p))
 return b
def add(r,tool,args,**kw):
 return cmd(r,*(['git','worktree'] if tool=='git' else [D/tool]),'add',*args,**kw)
def free():return shutil.disk_usage(D).free
def data(key,n):return hashlib.shake_256(str(key).encode()).digest(n)
def fixture(r,shape):
 (r/'src').mkdir();(r/'.gitignore').write_text('build/\n')
 count,size=(20,8*M) if shape=='large' else (2000,2048)
 for j in range(count):(r/'src'/str(j)).write_bytes(data(j,size))
 return count,commit(r)
def cohort(base,r,shape,tool,trial,count,head):
 out=base/'out';out.mkdir()
 source=treeblocks(r/'src')|blocks(r/'.gitignore')
 start=free();ts=[];row=dict(shape=shape,tool=tool,trial=trial,head=head,ms=ts)
 def measure(label):
  delta=start-free()
  b=treeblocks(out)|treeblocks(r/'.git/worktrees')
  row[label]=dict(volume=delta,mapped=len(b-source)*4096)
 branch='branch' in sys.argv;row['route']='branch' if branch else 'detach'
 paths=[out/str(i) for i in range(5)]
 for p in paths:
  topic=tool+str(trial)+'-'+p.name if branch else ''
  flags=['-b',topic] if branch else ['--detach']
  t=time.perf_counter()
  if tool=='native':
   g(r,'worktree','add','--no-checkout',*flags,str(p),head)
   for part in ['src','.gitignore']:clone(r/part,p/part)
   g(p,'read-tree','HEAD');g(p,'update-index','--refresh')
  else:add(r,tool,[*flags,p,head])
  assert not g(p,'status','--porcelain')
  ts.append(round((time.perf_counter()-t)*1000,2))
  assert g(p,'rev-parse','HEAD')==head and g(p,'branch','--show-current')==topic
 row['seed_count']=g(r,'worktree','list','--porcelain').count('worktree ')-6
 measure('clean')
 for i,p in enumerate(paths):
  for j in range(count//20):
   f=p/'src'/str(j)
   with f.open('r+b') as h:h.write(bytes([i])*32)
  assert len(g(p,'status','--porcelain').splitlines())==count//20
 measure('inplace')
 for i,p in enumerate(paths):
  for j in range(count//20):
   f=p/'src'/str(j);b=f.read_bytes();assert b[:32]==bytes([i])*32
   a=f.with_suffix('.tmp');a.write_bytes(b);a.replace(f)
 measure('atomic')
 for i,p in enumerate(paths):
  (p/'build').mkdir();(p/'build/output').write_bytes(data(i+9999,32*M))
 measure('output')
 assert not g(r,'status','--porcelain')
 for p in paths:g(r,'worktree','remove','--force',str(p))
 measure('retained')
 for line in g(r,'worktree','list','--porcelain').splitlines():
  if line.startswith('worktree '+str(out)+'/'):g(r,'worktree','remove','--force','--force',line[9:])
 shutil.rmtree(out);row['cleanup_volume']=start-free()
 assert g(r,'worktree','list','--porcelain').count('worktree ')==1
 print(json.dumps(row),flush=True)
if __name__=='__main__':
 for shape in ['large','small']:
  with tempfile.TemporaryDirectory(dir=D) as b:
   base=Path(b);r=init(base);count,head=fixture(r,shape)
   tools=['git','direct','seed','native']
   if 'branch' in sys.argv:tools.remove('native')
   for i in range(3):
    for tool in tools[i:]+tools[:i]:cohort(base,r,shape,tool,i,count,head)
