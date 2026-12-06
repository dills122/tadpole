from bench import *
def report(**v):print(json.dumps(v),flush=True)
def shared(a,b):return len(blocks(a)&blocks(b))*4096
with tempfile.TemporaryDirectory(dir=D) as temp:
 root=Path(temp);r=init(root);f=r/'blob';f.write_bytes(data('blob',8*M));h=commit(r)
 for op in ['reset','read-reset','refresh-reset','refresh','direct']:
  w=root/op;q=w/'blob'
  if op=='direct':add(r,op,['--detach',w,h])
  else:
   g(r,'worktree','add','--detach','--no-checkout',str(w),h);clone(f,q)
   if op!='reset':g(w,'read-tree','HEAD')
   if op.startswith('refresh'):g(w,'update-index','--refresh')
   if op.endswith('reset'):g(w,'reset','--hard','HEAD')
  report(case='index',op=op,head=h,shared=shared(f,q),clean=not g(w,'status','--porcelain'),identical=q.read_bytes()==f.read_bytes())
  if op=='direct':
   with q.open('r+b') as fh:fh.write(b'X'*32)
   report(case='write',shared=shared(f,q),same_inode=q.stat().st_ino==f.stat().st_ino)
   g(w,'restore','blob');report(case='restore',shared=shared(f,q),identical=f.read_bytes()==q.read_bytes())
 # Independent clone survives source deletion. Hard link demonstrates shared writes.
 a=root/'original';a.write_bytes(b'original');os.link(a,root/'hard');clone(a,root/'cow')
 with (root/'hard').open('r+b') as fh:fh.write(b'edited!!')
 report(case='hardlink',source=a.read_text(),clone=(root/'cow').read_text())
 a.unlink();(root/'hard').unlink();report(case='remove-source',clone=(root/'cow').read_text())
for tool in ('git','direct','seed'):
 with tempfile.TemporaryDirectory(dir=D) as temp:
  root=Path(temp);r=init(root);f=r/'file';f.write_bytes(b'line\n');old=commit(r)
  (r/'.gitattributes').write_text('file text eol=crlf\n');new=commit(r,'policy')
  g(r,'reset','--hard',old)
  w=root/'new';add(r,tool,['-b','new',w,new])
  report(case='committed-policy',tool=tool,old=old,new=new,same_blob=g(r,'rev-parse',old+':file')==g(r,'rev-parse',new+':file'),text=(w/'file').read_bytes().hex(),clean=not g(w,'status','--porcelain'))
