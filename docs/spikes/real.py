"""Build pinned public Go repository. Shared compiler cache is already warm."""
from bench import *
go=shutil.which('go')
for tool in ['git','direct','seed']:
 with tempfile.TemporaryDirectory(dir=D) as tmp:
  root=Path(tmp);r=root/'repo';out=root/'out';out.mkdir()
  g(root,'clone','-q','--no-hardlinks',str(D/'0'),str(r))
  h=g(r,'rev-parse','HEAD')
  assert h=='0f6852cebe494a29dd5fe28eb5077bdb8fda912c'
  (r/'.git/info/exclude').write_text('/build/\n')
  files=g(r,'ls-files','-z').rstrip('\0').split('\0')
  original=treeblocks(r)
  def mapped():return len((treeblocks(out)|treeblocks(r/'.git/worktrees'))-original)*4096
  paths=[out/str(i) for i in range(5)]
  for i,p in enumerate(paths):
   add(r,tool,['-b','probe'+str(i),p,h])
   assert all((r/k).read_bytes()==(p/k).read_bytes() for k in files)
  clean=mapped()
  hashes=[]
  for p in paths:
   cmd(p,go,'build','-trimpath','-buildvcs=false','-o','build/tool','.',extra={'GOMODCACHE':str(D/'mod'),'GOCACHE':str(D/'cache'),'GOPROXY':'off','GOTOOLCHAIN':'local'})
   hashes.append(hashlib.sha256((p/'build/tool').read_bytes()).hexdigest())
   assert not g(p,'status','--porcelain')
  assert len(set(hashes))==1
  print(json.dumps(dict(tool=tool,head=h,files=len(files),clean=clean,built=mapped(),binary_hash=hashes[0],binary_bytes=(p/'build/tool').stat().st_size)),flush=True)
