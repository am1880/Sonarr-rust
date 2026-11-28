"""Structural diff of two captures (see capture.py).

usage: apidiff.py UPSTREAM.json OURS.json [--ignore FILE] [--only REGEX] [--full]

Reports, per endpoint, status / content-type differences and, for JSON bodies,
missing keys, extra keys, type differences (int vs float, null vs value, ...)
and value differences.  List indices are folded to [*] so one systematic
difference prints once with a count.  An ignore file holds lines of
`ENDPOINT_REGEX<TAB>PATH_REGEX` (PATH_REGEX matched against the folded path;
an empty path regex ignores the whole endpoint).
"""
import json
import re
import sys
from collections import defaultdict

args = sys.argv[1:]
a_file, b_file = args[0], args[1]
ignore = []
only = None
full = "--full" in args
if "--ignore" in args:
    for line in open(args[args.index("--ignore") + 1]):
        line = line.rstrip("\n")
        if not line.strip() or line.startswith("#"):
            continue
        ep, _, path = line.partition("\t")
        ignore.append((re.compile(ep), re.compile(path) if path else None))
if "--only" in args:
    only = re.compile(args[args.index("--only") + 1])

A = json.load(open(a_file))
B = json.load(open(b_file))


def tname(v):
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "bool"
    if isinstance(v, int):
        return "int"
    if isinstance(v, float):
        return "float"
    if isinstance(v, str):
        return "str"
    if isinstance(v, list):
        return "list"
    return "object"


def short(v):
    s = json.dumps(v, sort_keys=True)
    return s if len(s) < 140 or full else s[:137] + "..."


def key_of(item):
    """Stable identity for list elements so reordering is reported, not cascaded."""
    if isinstance(item, dict):
        for k in ("id", "name", "implementation", "key", "label", "value", "title", "path"):
            if k in item and isinstance(item[k], (str, int)) and item[k] != "" and not isinstance(item[k], bool):
                return (k, item[k])
    return None


def walk(a, b, path, out):
    ta, tb = tname(a), tname(b)
    if ta != tb:
        if {ta, tb} == {"int", "float"} and a == b:
            out.append((path, "type", f"{ta} {short(a)} vs {tb} {short(b)}"))
        else:
            out.append((path, "type", f"{ta} {short(a)} vs {tb} {short(b)}"))
        return
    if ta == "object":
        for k in a:
            if k not in b:
                out.append((f"{path}.{k}", "missing", short(a[k])))
            else:
                walk(a[k], b[k], f"{path}.{k}", out)
        for k in b:
            if k not in a:
                out.append((f"{path}.{k}", "extra", short(b[k])))
    elif ta == "list":
        if len(a) != len(b):
            out.append((path, "length", f"{len(a)} vs {len(b)}"))
        ka = [key_of(x) for x in a]
        kb = [key_of(x) for x in b]
        if all(ka) and all(kb) and len(set(ka)) == len(ka) and len(set(kb)) == len(kb) and ka != kb:
            if set(ka) == set(kb):
                out.append((path, "order", f"{[k[1] for k in ka][:12]} vs {[k[1] for k in kb][:12]}"))
            else:
                ma = [k[1] for k in ka if k not in set(kb)]
                mb = [k[1] for k in kb if k not in set(ka)]
                if ma:
                    out.append((path, "missing-items", short(ma)))
                if mb:
                    out.append((path, "extra-items", short(mb)))
            bm = dict(zip(kb, b))
            for k, x in zip(ka, a):
                if k in bm:
                    walk(x, bm[k], f"{path}[{k[1]}]" if k[0] == "name" else f"{path}[*]", out)
            return
        for x, y in zip(a, b):
            k = key_of(x)
            walk(x, y, f"{path}[{k[1]}]" if k and k[0] == "name" and k == key_of(y) else f"{path}[*]", out)
    elif a != b:
        out.append((path, "value", f"{short(a)} vs {short(b)}"))


def ignored(ep, path):
    for e, p in ignore:
        if e.search(ep) and (p is None or p.search(path)):
            return True
    return False


def utf8(t):
    """Undo a latin-1 decode of UTF-8 bytes (older captures)."""
    try:
        return t.encode("latin-1").decode("utf-8")
    except (UnicodeEncodeError, UnicodeDecodeError):
        return t


def text_diff(a, b):
    a, b = utf8(a), utf8(b)
    la = [l for l in a.splitlines() if not l.startswith("DTSTAMP")]
    lb = [l for l in b.splitlines() if not l.startswith("DTSTAMP")]
    if la == lb:
        return []
    import difflib
    d = [l for l in difflib.unified_diff(la, lb, "upstream", "ours", lineterm="", n=0) if not l.startswith(("---", "+++"))]
    return [("", "text", "\n      " + "\n      ".join(d[:40]) + (f"\n      ... {len(d) - 40} more" if len(d) > 40 else ""))]


total = 0
for ep in sorted(set(A) | set(B)):
    if only and not only.search(ep):
        continue
    if any(p is None and e.search(ep) for e, p in ignore):
        continue
    if ep not in A or ep not in B:
        print(f"## {ep}: only in {'upstream' if ep in A else 'ours'}")
        continue
    a, b = A[ep], B[ep]
    out = []
    if a.get("status") != b.get("status"):
        out.append(("", "status", f"{a.get('status')} vs {b.get('status')}"))
    if a.get("contentType") != b.get("contentType"):
        out.append(("", "content-type", f"{a.get('contentType')} vs {b.get('contentType')}"))
    if "json" in a and "json" in b:
        walk(a["json"], b["json"], "$", out)
    elif "text" in a and "text" in b:
        out += text_diff(a["text"], b["text"])
    elif ("json" in a) != ("json" in b):
        out.append(("", "body", f"{short(a.get('json', a.get('text')))} vs {short(b.get('json', b.get('text')))}"))
    out = [o for o in out if not ignored(ep, o[0])]
    if not out:
        continue
    agg = defaultdict(list)
    for p, kind, msg in out:
        agg[(p, kind)].append(msg)
    print(f"## {ep}")
    for (p, kind), msgs in agg.items():
        n = f" (x{len(msgs)})" if len(msgs) > 1 else ""
        print(f"  {kind:13} {p}{n}: {msgs[0]}")
        total += 1
print(f"\n{total} difference groups")
