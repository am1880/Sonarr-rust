import json
import sys
import time

import requests

BASE, KEY, W, FEED = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4]
S = requests.Session()
S.headers["X-Api-Key"] = KEY


def call(method, path, body=None, ok=(200, 201, 202), **params):
    r = S.request(method, BASE + "/api/v3" + path, json=body, params=params)
    if r.status_code not in ok:
        print("FAIL", method, path, r.status_code, r.text[:800])
        return None
    return r.json() if r.text else None


def get(p, **kw):
    return call("GET", p, **kw)


def post(p, b, **kw):
    return call("POST", p, b, **kw)


def put(p, b, **kw):
    return call("PUT", p, b, **kw)


def wait_cmds():
    for _ in range(300):
        cmds = get("/command") or []
        if not [c for c in cmds if c["status"] in ("queued", "started")]:
            return
        time.sleep(1)


def provider(kind, impl, name, fields=None, **extra):
    schema = [s for s in get(f"/{kind}/schema") if s["implementation"] == impl]
    if not schema:
        print("no schema", kind, impl)
        return None
    s = schema[0]
    s["name"] = name
    for f in s["fields"]:
        if fields and f["name"] in fields:
            f["value"] = fields[f["name"]]
    s.update(extra)
    r = post(f"/{kind}", s, forceSave="true")
    print(kind, impl, "->", r and r.get("id"))
    return r
