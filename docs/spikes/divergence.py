"""Does reuse persist when all agents start ahead of the main checkout?"""
from bench import *
for tool in ['git','direct','seed','pinned']:
 with tempfile.TemporaryDirectory(dir=D) as tmp:
  root=Path(tmp);r=init(root);out=root/'out';out.mkdir()
  for j in range(20):(r/str(j)).write_bytes(data(j,8*M if j==0 else 256*1024))
  old=commit(r)
  (r/'0').write_bytes(data('replacement',8*M));new=commit(r,'different')
  g(r,'reset','--hard',old)
  base=set().union(*(blocks(r/str(j)) for j in range(20)))
  if tool=='pinned':
   # One ordinary Git checkout at the exact target, counted against the proposal.
   add(r,'git',['--detach',out/'reference',new])
  alloc=[];changed=set()
  for i in range(5):
   p=out/str(i)
   args=['-b','test'+str(i),p,new]
   if tool=='pinned':add(r,'direct',['--from',out/'reference',*args])
   else:add(r,tool,args)
   assert g(p,'rev-parse','HEAD')==new and not g(p,'status','--porcelain')
   assert (p/'0').read_bytes()==data('replacement',8*M)
   changed|=blocks(p/'0')
   alloc.append(len((treeblocks(out)|treeblocks(r/'.git/worktrees'))-base)*4096)
  print(json.dumps(dict(tool=tool,old=old,new=new,alloc=alloc,distinct_changed_bytes=len(changed)*4096)),flush=True)
