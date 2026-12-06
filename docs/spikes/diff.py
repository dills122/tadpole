import json
for l in open('spikes/results/parity.jsonl'):
 a=json.loads(l);v=a['result']
 if a['tool']=='git':base=v
 if 'error' in v:print(a)
 elif v!=base:print(a['case'],a['tool'],{k:[base.get(k),v.get(k)] for k in set(v)|set(base) if v.get(k)!=base.get(k)})
