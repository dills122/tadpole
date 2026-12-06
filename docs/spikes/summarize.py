from statistics import median
from pathlib import Path
import json
M=2**20
def r(x):return f'{x/M:.2f}'
print('# Measured cohorts · 2026-12-05\n')
print('MiB across five live worktrees, including extra seeds. Mapped file data excludes shared original blocks and filesystem metadata. Times are milliseconds per creation through first clean status. First is median of 3 first adds. Later pools 12 adds. All pools 15 adds. Each storage cell is median of 3 trials. Output includes atomic saves. Retained is after removing the 5 targets, before removing seeds.\n')
for file,route in [('bench','Detached'),('branch','New branch')]:
 rows=[json.loads(x) for x in Path('spikes/results/'+file+'.jsonl').read_text().splitlines()]
 print('## '+route+'\n')
 print('| Shape | Tool | First ms | Later ms | All ms | Time / Git | Clean | In-place | Atomic | Output | Saved vs Git | Retained |')
 print('|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|')
 groups=[]
 for shape in ['large','small']:
  for tool in ['git','direct','seed','native']:
   a=[z for z in rows if z['shape']==shape and z['tool']==tool]
   if not a:continue
   groups.append((shape,tool,a))
   times=[median([v for x in a for v in x['ms'][i:j]]) for i,j in [(0,1),(1,5),(0,5)]]
   v=[median(x[k]['mapped'] for x in a) for k in ['clean','inplace','atomic','output','retained']]
   if tool=='git':t0=times[2];v0=v[3]
   print('| '+' | '.join([shape,tool,*[f'{x:.0f}' for x in times],f'{times[2]/t0:.2f}',*map(r,v[:4]),f'{1-v[3]/v0:.1%}',r(v[4])])+' |')
 print('\nVolume deltas in MiB. Negative values indicate net space freed during the measurement. Ranges are min to max. Cleanup includes seed removal.\n')
 print('| Shape | Tool | Clean median | Output median | Output range | Cleanup range | Timing range ms |')
 print('|---|---|---:|---:|---:|---:|---:|')
 for shape,tool,a in groups:
  t=[v for x in a for v in x['ms']]
  o=[x['output']['volume'] for x in a];c=[x['cleanup_volume'] for x in a]
  print('| '+' | '.join([shape,tool,r(median(x['clean']['volume'] for x in a)),r(median(o)),r(min(o))+' … '+r(max(o)),r(min(c))+' … '+r(max(c)),f'{min(t):.0f} … {max(t):.0f}'])+' |')
 print()
