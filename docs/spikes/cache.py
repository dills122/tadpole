"""Narrow cache demonstration. Trusted local single-file C input, same host and compiler."""
from bench import *
with tempfile.TemporaryDirectory(dir=D) as tmp:
 root=Path(tmp);r=init(root);cache=root/'store';cache.mkdir()
 (r/'main.c').write_text('int main(void){return VALUE;}\n')
 (r/'.gitignore').write_text('build/\n')
 (r/'build').mkdir();(r/'build/.env').write_text('sentinel')
 h=commit(r);manifest={};version=cmd(r,'cc','--version').stdout.decode()
 def sha(p):return hashlib.sha256(p.read_bytes()).hexdigest()
 for i,value in enumerate([7,7,11,11,7]):
  w=root/str(i);add(r,'git',['--detach',w,h]);(w/'build').mkdir()
  dest=w/'build/app';flags=['-DVALUE='+str(value)]
  key=hashlib.sha256(json.dumps([sha(w/'main.c'),version,os.uname().machine,flags]).encode()).hexdigest()
  artifact=cache/key
  if i==4:artifact.write_bytes(b'tampered')
  hit=key in manifest;bad=False
  if hit:
   clone(artifact,dest)
   if sha(dest)!=manifest[key]:
    dest.unlink();artifact.unlink();bad=True;hit=False
  if not hit:
   cmd(w,'cc',*flags,'main.c','-o',dest)
   clone(dest,artifact);manifest[key]=sha(dest)
  rc=cmd(w,dest,check=False).returncode
  shared=len(blocks(dest)&blocks(artifact))*4096
  assert rc==value and not (w/'build/.env').exists() and shared>0
  print(json.dumps(dict(head=h,value=value,hit=hit,tamper_rejected=bad,exit=rc,shared=shared,private_absent=True)))
