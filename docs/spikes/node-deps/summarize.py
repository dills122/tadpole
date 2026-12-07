"""Print markdown tables from data/*.json (counts and bytes only).

usage: python3 -I summarize.py [data-file ...]   (default: every R*.json)
"""
import json, os, statistics, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
M = 1048576


def mib(x):
    return f'{x / M:.1f}'


def load(names):
    out = {}
    for n in names:
        d = json.load(open(HERE / 'data' / n))
        out[n] = d
    return out


def table(rows, head):
    print('| ' + ' | '.join(head) + ' |')
    print('|' + '---|' * len(head))
    for r in rows:
        print('| ' + ' | '.join(str(c) for c in r) + ' |')
    print()


def main():
    names = sys.argv[1:] or sorted(p.name for p in (HERE / 'data').glob('R*.json'))
    for n, d in load(names).items():
        recs = d['records']
        env = next(r for r in recs if r['tag'] == 'env')
        print(f"### {d['label']} ({d['pm']}, {env['pm']} {env['pm_version']}, node {env['node']}) from `{n}`\n")
        arms = {}
        for r in recs:
            if 'bytes_total' in r and r['tag'] in arms or 'bytes_total' in r:
                arms.setdefault(r['tag'], []).append(r)
        rows = []
        for tag, rs in arms.items():
            pr = [x['bytes_private'] for x in rs]
            sh = [x['bytes_shared'] for x in rs]
            fd = [x.get('free_delta_bytes') for x in rs if x.get('free_delta_bytes') is not None]
            lg = rs[0]['logical_bytes']
            rows.append([tag, len(rs), mib(statistics.median(pr)), f'{mib(min(pr))} to {mib(max(pr))}',
                         mib(statistics.median(sh)),
                         f'{mib(statistics.median(fd))} ({mib(min(fd))} to {mib(max(fd))})' if fd else '',
                         mib(lg), rs[0]['files'], rs[0]['unmeasurable']])
        table(rows, ['arm', 'n', 'private MiB (median)', 'private range', 'shared MiB', 'free-space delta MiB',
                     'logical MiB', 'files', 'unmeasurable'])
        for r in recs:
            t = r['tag']
            if t in ('env', 'prime') or 'bytes_total' in r:
                continue
            body = {k: v for k, v in r.items() if k not in ('label', 'tag', 'key_fields')}
            print(f'- `{t}`: `{json.dumps(body, sort_keys=True)}`')
        print()


if __name__ == '__main__':
    main()
