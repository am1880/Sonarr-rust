"""Capture responses for every line of an endpoints file.

usage: capture.py BASE_URL API_KEY ENDPOINTS_FILE OUT_JSON [VAR=VALUE ...]
"""
import json
import sys

import requests

base, key, epfile, out = sys.argv[1:5]
subs = dict(a.split("=", 1) for a in sys.argv[5:])
res = {}
for line in open(epfile):
    line = line.strip()
    if not line or line.startswith("#"):
        continue
    method = "GET"
    if line.split(" ", 1)[0] in ("GET", "POST", "PUT", "DELETE"):
        method, line = line.split(" ", 1)
    label = f"{method} {line}" if method != "GET" else line
    headers = {"X-Api-Key": key}
    path = line
    if path.startswith("{NOKEY}"):
        headers = {}
        path = path[len("{NOKEY}"):]
    elif path.startswith("{BADKEY}"):
        headers = {"X-Api-Key": "0" * 32}
        path = path[len("{BADKEY}"):]
    for k, v in subs.items():
        path = path.replace("{" + k + "}", v)
    if not path.startswith("/"):
        path = "/api/v3/" + path
    try:
        r = requests.request(method, base + path, headers=headers, timeout=120, allow_redirects=False)
    except Exception as e:  # noqa
        res[label] = {"status": -1, "error": str(e)}
        continue
    ct = r.headers.get("Content-Type", "")
    entry = {"status": r.status_code, "contentType": ct.split(";")[0].strip()}
    if "json" in ct:
        try:
            entry["json"] = r.json()
        except ValueError:
            entry["text"] = r.text
    elif ct.startswith("image") or "octet" in ct:
        entry["bytes"] = len(r.content)
    else:
        # Decode as UTF-8 whatever the charset says (upstream's iCal feed
        # is UTF-8 sent as plain `text/calendar`).
        entry["text"] = r.content.decode("utf-8", "replace")
    if r.status_code in (301, 302, 307, 308):
        entry["location"] = r.headers.get("Location")
    res[label] = entry
    print(r.status_code, label, file=sys.stderr)
json.dump(res, open(out, "w"), indent=1, sort_keys=True)
