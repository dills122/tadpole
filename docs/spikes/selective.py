"""Proof for one controlled fixture, flat trusted paths and fixed Git config only."""
from bench import *
with tempfile.TemporaryDirectory(dir=D) as tmp:
 root=Path(tmp);r=init(root)
 for k in ['windows','filter','dirty','moved','meta','changed']:(r/k).write_text('one\n')
 (r/'payload').write_bytes(data(1,8*M))
 (r/'link').symlink_to('payload')
 (r/'.gitignore').write_text('private/\n')
 g(r,'config','filter.probe.smudge','sed s/one/ONE/g')
 g(r,'config','filter.probe.clean','sed s/ONE/one/g')
 old=commit(r)
 (r/'.gitattributes').write_text('windows text eol=crlf\nfilter filter=probe\n')
 (r/'moved').rename(r/'new name')
 (r/'changed').write_text('two\n');(r/'changed').chmod(0o755)
 new=commit(r,'target')
 g(r,'reset','--hard',old)
 (r/'private').mkdir();(r/'private/token').write_text('sentinel')
 cmd(r,'xattr','-w','com.example.test','synthetic','meta')
 ordinary=root/'git';w=root/'mixed'
 add(r,'git',['--detach',ordinary,new])
 g(r,'worktree','add','--detach','--no-checkout',str(w),new)
 g(w,'read-tree','HEAD')
 names=g(w,'ls-files','-z').rstrip('\0').split('\0')
 reused=[];missing=[];rejected=[]
 for name in names:
  src=r/name;dst=w/name
  if src.is_file() and not src.is_symlink() and not g(w,'check-attr','--cached','--all','--',name) and not (set(cmd(r,'xattr',name).stdout.splitlines()) - (set() if 'strict' in sys.argv else {b'com.apple.provenance'})) and g(w,'ls-files','-s','--',name).startswith('100644 '):
   if name=='dirty':src.write_text('late write\n') # deterministic change between selection and clone
   clone(src,dst)
   if g(w,'hash-object','--no-filters','--',name)==g(w,'rev-parse','HEAD:'+name) and dst.stat().st_mode&0o777==0o644:
    reused.append(name);continue
   rejected.append(name);dst.unlink()
  missing.append(name)
 g(w,'checkout-index','-u','--',*missing)
 g(w,'update-index','--refresh')
 def signature(p):
  return (os.readlink(p),) if p.is_symlink() else (p.read_bytes(),p.stat().st_mode&0o777,cmd(p.parent,'xattr',p.name).stdout)
 assert all(signature(ordinary/k)==signature(w/k) for k in names)
 assert not (w/'private').exists() and not g(w,'status','--porcelain') and g(w,'write-tree')==g(ordinary,'write-tree')
 shared=len(blocks(r/'payload')&blocks(w/'payload'))*4096
 print(json.dumps(dict(old=old,new=new,reused=reused,delegated=missing,rejected=rejected,shared=shared,parity=True)))
 assert shared==8*M and rejected==['dirty']
