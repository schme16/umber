#!/usr/bin/env python3
"""Print a benchmark result as a table, or two side by side: bench-table.py before.json [after.json]"""
import json, sys

runs = [json.load(open(p)) for p in sys.argv[1:]]

def flat(d, prefix=""):
    out = {}
    for k, v in d.items():
        if isinstance(v, dict):
            out.update(flat(v, f"{prefix}{k}."))
        elif isinstance(v, (int, float)) and not isinstance(v, bool):
            out[prefix + k] = v
    return out

rows = [flat(r) for r in runs]
keys = []
for r in rows:
    keys += [k for k in r if k not in keys]
w = max(len(k) for k in keys)
for k in keys:
    vals = [r.get(k) for r in rows]
    cells = "".join(f"{'' if v is None else v:>12}" for v in vals)
    change = ""
    if len(vals) == 2 and all(isinstance(v, (int, float)) for v in vals) and vals[0]:
        change = f"{(vals[1] - vals[0]) / vals[0] * 100:+8.0f}%"
    print(f"{k:<{w}}{cells}{change}")
