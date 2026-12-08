"""Tiny test of summarize2.py with an aborted variant and a missing pair record.
Run: python3 -I docs/spikes/rust-target-2/test_summarize2.py"""
import json, subprocess, sys, tempfile
from pathlib import Path

here = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory() as d:
    rec = {'label': 'FX', 'pair': 1, 'stages': {}, 'probes': {}, 'checks': {},
           'variants': {'D': {'a': {'cost_mib': 5.0, 's12': {'rc': 101, 'cpu_s': 0.0}, 's3': {}, 'bins': {}},
                              'seed': {'seed_ok': False, 'reason': 'x'}, 'aborted': 'seed refused or cold build failed'}}}
    (Path(d) / 'FX-pair1.json').write_text(json.dumps(rec))          # pair 2 record missing on purpose
    r = subprocess.run([sys.executable, '-I', str(here / 'summarize2.py'), d, 'FX'], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr[-800:]
    assert (Path(d) / 'summary.json').exists(), 'summary.json not written'
    assert '| FX | D | 1 | 5.0 (cold) | no data' in r.stdout, 'aborted variant row missing'
    assert '| FX | D | 2 | no data' in r.stdout, 'missing record row missing'
    j = json.loads((Path(d) / 'summary.json').read_text())
    assert j['FX-D-pair1']['lines']['L1']['pass'] is False and 'verdict' in j
print('PASS aborted variant and missing record render as no-data rows; summary.json written')
