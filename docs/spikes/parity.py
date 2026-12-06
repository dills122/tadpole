from bench import *
from concurrent.futures import ThreadPoolExecutor
def test(root,tool,case):
 r=init(root);p=root/'out'/'task with space';p.parent.mkdir()
 (r/'dir').mkdir()
 (r/'dir/file').write_text('one\ntwo\n')
 (r/'program').write_text('#!/bin/sh\n');(r/'program').chmod(0o755)
 (r/'link').symlink_to('dir/file')
 (r/'.gitignore').write_text('.env\nprivate/\n.claude/\nbuild/\n')
 if case=='build':
  (r/'main.c').write_text('int main(void){return VALUE;}\n')
  (r/'Makefile').write_text('build/app: main.c\n\tmkdir -p build\n\tcc -DVALUE=$(VALUE) main.c -o build/app\n')
 h=commit(r)
 args=['-b','topic',p,h]
 if case=='dirty':
  (r/'dir/file').write_text('staged\n');g(r,'add','dir/file');(r/'dir/file').write_text('unstaged\n')
  for k in ['.env','dir/other','private/token','.claude/settings','build/.env']:
   f=r/k;f.parent.mkdir(exist_ok=True);f.write_text('synthetic sentinel')
 if case=='hidden':
  g(r,'update-index','--assume-unchanged','dir/file');(r/'dir/file').write_text('hidden\n')
 if case in ['eol','filter']:
  # Source bytes match the raw blob. Checkout policy now differs.
  if case=='eol':(r/'.git/info/attributes').write_text('dir/file text eol=crlf\n')
  else:
   g(r,'config','filter.probe.smudge','sed s/one/ONE/g')
   g(r,'config','filter.probe.clean','sed s/ONE/one/g')
   (r/'.git/info/attributes').write_text('dir/file filter=probe\n')
 if case=='other':
  (r/'dir/file').write_text('new\n');(r/'added').write_text('later');commit(r,'second')
 if case=='xattr':cmd(r,'xattr','-w','com.example.probe','synthetic',r/'dir/file')
 if case in ['hook','hookfail','disabled']:
  hook=r/'.git/hooks/post-checkout'
  hook.write_text('#!/bin/sh\nprintf "%s %s %s %s\\n" "$PWD" "$1" "$2" "$3" >> "'+str(root/'hooks')+'"\nexit '+('9' if case=='hookfail' else '0')+'\n')
  hook.chmod(0o755)
 if case=='no-checkout':args.insert(0,'--no-checkout')
 if case=='claude':args=['--no-track','-B','topic',p,h+'^{commit}']
 if case=='collision':p.mkdir();(p/'keep').write_text('keep')
 if case=='build':cmd(r,'make','VALUE=7')
 if case=='parallel':
  def run(i):
   dst=p.parent/str(i);a=add(r,tool,['-b','branch'+str(i),dst,h],check=False)
   return [a.returncode, (dst/'dir/file').exists() and g(dst,'rev-parse','HEAD')==h and not g(dst,'status','--porcelain')]
  with ThreadPoolExecutor(5) as pool:return dict(runs=list(pool.map(run,range(5))))
 if case in ['disabled','claude']:
  # Real Git dispatch to an external subcommand carries -C and -c.
  if tool!='git':(root/('git-'+tool)).symlink_to(D/tool)
  a=cmd(root,'git','-C',r,'-c','safe.bareRepository=explicit','-c','core.hooksPath=/dev/null','-c','core.fsmonitor=false','worktree' if tool=='git' else tool,'add',*args,extra={'PATH':str(root)+':'+env['PATH']},check=False)
 else:a=add(r,tool,args,check=False)
 result=dict(rc=a.returncode,branch=bool(g(r,'branch','--list','topic')),registered=(p/'.git').exists())
 if case=='collision':result['keep']=(p/'keep').read_text()
 if case in ['hook','hookfail','disabled']:
  result['hooks']=(root/'hooks').read_text().replace(str(p),'TARGET').replace(str(root),'ROOT').splitlines() if (root/'hooks').exists() else []
 if not (p/'dir/file').exists():return result
 result.update(file=(p/'dir/file').read_bytes().hex(),mode=oct((p/'program').stat().st_mode&0o777),link=os.readlink(p/'link'),status=g(p,'status','--porcelain'),head_ok=g(p,'rev-parse','HEAD')==h,index_ok=g(p,'write-tree')==g(r,'rev-parse',h+'^{tree}'))
 if case=='dirty':
  result['imported']=[k for k in ['.env','dir/other','private/token','.claude/settings','build/.env'] if (p/k).exists()]
  result['source_ok']=(r/'dir/file').read_text()=='unstaged\n' and g(r,'show',':dir/file')=='staged'
 if case=='xattr':result['xattr']=cmd(p,'xattr','-p','com.example.probe','dir/file',check=False).returncode==0
 if case=='build':
  result['imported_app']=(p/'build/app').exists();cmd(p,'make','VALUE=11')
  result['app_exit']=cmd(p,p/'build/app',check=False).returncode
 if case=='lifecycle':
  q=p.parent/'sibling';add(r,tool,['--detach',q,h])
  (p/'dir/file').write_text('edited');g(p,'mv','program','renamed');(p/'link').unlink()
  result['diff']=bool(g(p,'diff'));commit(p,'edits')
  result['isolated']=all(g(z,'rev-parse','HEAD')==h and not g(z,'status','--porcelain') and (z/'dir/file').read_text()=='one\ntwo\n' for z in (r,q))
  g(r,'worktree','remove',str(p));result['removed']=not p.exists()
 return result
for case in ['lifecycle','dirty','hidden','other','eol','filter','hook','hookfail','disabled','no-checkout','claude','collision','xattr','parallel','build']:
 for tool in ['git','direct','seed']:
  with tempfile.TemporaryDirectory(dir=D) as b:
   try:v=test(Path(b),tool,case)
   except Exception as e:v={'error':str(e).replace(b,'ROOT')[:400]}
   print(json.dumps(dict(case=case,tool=tool,result=v)),flush=True)
