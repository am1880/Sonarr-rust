"""Replay a fixed set of writes and record every response plus the resulting GET state.

usage: writes.py BASE_URL API_KEY OUT_JSON MEDIA_DIR
Output has the same shape as capture.py so apidiff.py can compare it.
"""
import copy
import json
import sys

import requests

base, key, out, W = sys.argv[1:5]
S = requests.Session()
S.headers["X-Api-Key"] = key
res = {}
seq = [0]


def rec(label, method, path, body=None, **params):
    seq[0] += 1
    r = S.request(method, base + "/api/v3/" + path, json=body, params=params, timeout=120)
    e = {"status": r.status_code, "contentType": r.headers.get("Content-Type", "").split(";")[0]}
    try:
        e["json"] = r.json()
    except ValueError:
        e["text"] = r.text
    res[f"{seq[0]:03d} {method} {label}"] = e
    print(r.status_code, method, label, file=sys.stderr)
    return e.get("json")


def get(path, **params):
    return S.get(base + "/api/v3/" + path, params=params, timeout=120).json()


# ---- series edits
s = get("series/1")
s.update(monitored=False, tags=[1, 2], qualityProfileId=1, seasonFolder=True, monitorNewItems="none")
s["seasons"][1]["monitored"] = False
rec("series/1 edit", "PUT", "series/1", s)
s = get("series/4")
s.update(monitored=True, seriesType="standard", path=s["path"])
for x in s["seasons"]:
    x["monitored"] = x["seasonNumber"] == 1
rec("series/4 monitor season 1", "PUT", "series/4", s)
s = get("series/3")
s["qualityProfileId"] = 999
rec("series/3 bad profile", "PUT", "series/3", s)
rec("episode/monitor", "PUT", "episode/monitor", {"episodeIds": [1, 2, 3], "monitored": False})
e = get("episode/5")
e["monitored"] = False
rec("episode/5", "PUT", "episode/5", e)
rec("series/editor", "PUT", "series/editor", {"seriesIds": [2, 4], "monitored": True, "tags": [4], "applyTags": "add", "qualityProfileId": 4})
rec("series/editor remove tags", "PUT", "series/editor", {"seriesIds": [2], "tags": [4], "applyTags": "remove"})
rec("seasonpass", "POST", "seasonpass", {"series": [{"id": 3, "monitored": True}], "monitoringOptions": {"monitor": "latestSeason"}})
lk = get("series/lookup", term="tvdb:81189")[0]
lk.update(qualityProfileId=1, rootFolderPath=f"{W}/media/tv", addOptions={"monitor": "all"})
rec("series add duplicate", "POST", "series", lk)
rec("series add empty", "POST", "series", {})
rec("series/999 delete", "DELETE", "series/999")

# ---- config objects
for name, mod in [
    ("ui", {"firstDayOfWeek": 0, "timeFormat": "h(:mm)a", "theme": "light"}),
    ("naming", {"renameEpisodes": False, "multiEpisodeStyle": 2}),
    ("mediamanagement", {"recycleBinCleanupDays": 3, "extraFileExtensions": "srt"}),
    ("indexer", {"minimumAge": 0, "retention": 0, "rssSyncInterval": 15}),
    ("downloadclient", {"autoRedownloadFailed": True}),
    ("importlist", {"listSyncLevel": "disabled", "listSyncTag": 0}),
]:
    c = get(f"config/{name}")
    c.update(mod)
    rec(f"config/{name}", "PUT", f"config/{name}/{c['id']}", c)
c = get("config/indexer")
c["rssSyncInterval"] = 3
rec("config/indexer invalid", "PUT", "config/indexer/1", c)
c = get("config/naming")
c["standardEpisodeFormat"] = "{Series Title}"
rec("config/naming invalid", "PUT", "config/naming/1", c)
h = get("config/host")
h.update(password="a", passwordConfirmation="b")
rec("config/host mismatch", "PUT", "config/host/1", h)
h = get("config/host")
h.update(backupRetention=10, logLevel="info")
rec("config/host", "PUT", "config/host/1", h)

# ---- tags
t = rec("tag create", "POST", "tag", {"label": "Brand New"})
tid = t["id"] if isinstance(t, dict) and "id" in t else 0
rec("tag rename", "PUT", f"tag/{tid}", {"id": tid, "label": "renamed"})
rec("tag duplicate", "POST", "tag", {"label": "hd"})
rec("tag empty", "POST", "tag", {"label": ""})
rec("tag delete", "DELETE", f"tag/{tid}")
rec("tag delete in use", "DELETE", "tag/1")

# ---- providers
sch = [x for x in get("downloadclient/schema") if x["implementation"] == "UsenetBlackhole"][0]
sch["name"] = "New Blackhole"
for f in sch["fields"]:
    if f["name"] == "nzbFolder":
        f["value"] = f"{W}/blackhole"
    if f["name"] == "watchFolder":
        f["value"] = f"{W}/downloads"
d = rec("downloadclient create", "POST", "downloadclient", sch)
did = d.get("id", 0) if isinstance(d, dict) else 0
if did:
    d["priority"] = 9
    d["name"] = "Renamed Blackhole"
    rec("downloadclient update", "PUT", f"downloadclient/{did}", d)
dup = copy.deepcopy(sch)
rec("downloadclient duplicate name", "POST", "downloadclient", dict(dup, name="Usenet Blackhole"))
bad = copy.deepcopy(sch)
bad["name"] = "Bad"
for f in bad["fields"]:
    if f["name"] == "nzbFolder":
        f["value"] = "/nonexistent/folder"
rec("downloadclient invalid folder", "POST", "downloadclient", bad)
rec("downloadclient no impl", "POST", "downloadclient", {"name": "x", "implementation": "Nope", "configContract": "Nope", "fields": []})
if did:
    rec("downloadclient delete", "DELETE", f"downloadclient/{did}")
rec("downloadclient/999 delete", "DELETE", "downloadclient/999")
ix = get("indexer/2")  # fake newznab; secrets come back masked
ix["priority"] = 11
rec("indexer masked update", "PUT", "indexer/2", ix, forceSave="true")
nz = [x for x in get("indexer/schema") if x["implementation"] == "Newznab"][0]
nz["name"] = "No URL"
rec("indexer invalid", "POST", "indexer", nz)
wh = [x for x in get("notification/schema") if x["implementation"] == "Webhook"][0]
wh.update(name="Bad hook", onGrab=True)
for f in wh["fields"]:
    if f["name"] == "url":
        f["value"] = "not a url"
rec("notification invalid", "POST", "notification", wh)
rec("indexer test existing", "POST", "indexer/test", get("indexer/2"))
rec("notification bulk", "PUT", "indexer/bulk", {"ids": [1, 4], "tags": [3], "applyTags": "add", "priority": 40})

# ---- profiles
qp = get("qualityprofile/1")
qp2 = copy.deepcopy(qp)
del qp2["id"]
rec("qualityprofile duplicate name", "POST", "qualityprofile", qp2)
qp2["name"] = "Copied Any"
n = rec("qualityprofile create", "POST", "qualityprofile", qp2)
qp["cutoff"] = 99999
rec("qualityprofile bad cutoff", "PUT", "qualityprofile/1", qp)
rec("qualityprofile delete in use", "DELETE", "qualityprofile/4")
if isinstance(n, dict) and "id" in n:
    rec("qualityprofile delete", "DELETE", f"qualityprofile/{n['id']}")
rec("customformat no specs", "POST", "customformat", {"name": "Empty", "specifications": []})
rec("customformat duplicate", "POST", "customformat", {"name": "x265", "specifications": get("customformat/1")["specifications"]})
cf = get("customformat/2")
cf["name"] = "German Renamed"
rec("customformat update", "PUT", "customformat/2", cf)
rec("releaseprofile empty", "POST", "releaseprofile", {"name": "x", "required": [], "ignored": []})
rp = get("releaseprofile/1")
rp["ignored"] = ["HC"]
rec("releaseprofile update", "PUT", "releaseprofile/1", rp)
rec("delayprofile create", "POST", "delayprofile", {"enableUsenet": True, "enableTorrent": False, "preferredProtocol": "usenet", "usenetDelay": 0, "torrentDelay": 0, "tags": [4], "order": 5})
rec("delayprofile no tags", "POST", "delayprofile", {"enableUsenet": True, "enableTorrent": True, "preferredProtocol": "usenet", "tags": []})
rec("delayprofile reorder", "PUT", "delayprofile/reorder/3", None, afterId=1)
rec("rootfolder missing", "POST", "rootfolder", {"path": "/definitely/not/here"})
rec("rootfolder duplicate", "POST", "rootfolder", {"path": f"{W}/media/tv"})
rec("rootfolder relative", "POST", "rootfolder", {"path": "relative/path"})
rec("importlistexclusion duplicate", "POST", "importlistexclusion", {"tvdbId": 121361, "title": "Game of Thrones"})
rec("importlistexclusion create", "POST", "importlistexclusion", {"tvdbId": 1234, "title": "Some Show"})
rec("remotepathmapping invalid", "POST", "remotepathmapping", {"host": "", "remotePath": "", "localPath": ""})
rec("autotagging no specs", "POST", "autotagging", {"name": "x", "tags": [1], "specifications": []})
rec("qualitydefinition update", "PUT", "qualitydefinition/4", dict(get("qualitydefinition/4"), title="Renamed Q", minSize=1))
rec("command unknown", "POST", "command", {"name": "NoSuchCommand"})
rec("command missing body", "POST", "command", None)
rec("customfilter create", "POST", "customfilter", {"type": "episodes", "label": "f", "filters": []})

# ---- resulting state
for p in ["series", "series/1", "series/2", "series/3", "series/4", "episode/1", "episode/5", "config/ui", "config/naming", "config/mediamanagement",
          "config/indexer", "config/downloadclient", "config/importlist", "config/host", "tag", "tag/detail", "downloadclient", "indexer",
          "qualityprofile", "customformat", "releaseprofile", "delayprofile", "rootfolder", "importlistexclusion", "qualitydefinition", "customfilter"]:
    r = S.get(base + "/api/v3/" + p, timeout=120)
    res[f"state {p}"] = {"status": r.status_code, "contentType": r.headers.get("Content-Type", "").split(";")[0], "json": r.json()}
json.dump(res, open(out, "w"), indent=1, sort_keys=True)
