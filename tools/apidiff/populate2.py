"""Phase 2: notifications, import lists, files, imports, grabs, history, host config."""
import os
import subprocess
import sys
import time

sys.argv = sys.argv[:5]
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "lib.py")).read())

tags = {t["label"]: t["id"] for t in get("/tag")}
hd = [p for p in get("/qualityprofile") if p["name"] == "HD-1080p"][0]
qp_anime = [p for p in get("/qualityprofile") if p["name"] == "Anime Custom"][0]["id"]
F = f"http://127.0.0.1:{FEED}"
off = dict(onGrab=False, onDownload=False, onUpgrade=False, onImportComplete=False, onRename=False, onSeriesAdd=False, onSeriesDelete=False,
           onEpisodeFileDelete=False, onEpisodeFileDeleteForUpgrade=False, onHealthIssue=False, includeHealthWarnings=False,
           onHealthRestored=False, onApplicationUpdate=False, onManualInteractionRequired=False)
common = {k: True for k in off}
provider("notification", "Webhook", "Hook", {"url": F + "/hook", "method": 1, "username": "hookuser", "password": "hookpass", "headers": [{"key": "X-Token", "value": "abc"}]}, **common, tags=[tags["hd"]])
provider("notification", "Discord", "Discord", {"webHookUrl": "https://discord.com/api/webhooks/1/secret", "username": "sonarr", "grabFields": [0, 1, 2, 3, 5, 6, 7, 8, 9], "importFields": [0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 12]}, **off)
provider("notification", "Email", "Mail", {"server": "smtp.example.com", "port": 587, "useEncryption": 1, "username": "mailer", "password": "mailpass", "from": "sonarr@example.com", "to": ["me@example.com"], "cc": ["cc@example.com"]}, **off)
provider("notification", "Telegram", "Tele", {"botToken": "123:telegramsecret", "chatId": "-100123", "topicId": 5, "sendSilently": True, "includeLinks": [0, 2]}, **off)
provider("notification", "PlexServer", "Plex", {"host": "127.0.0.1", "port": 32400, "authToken": "plextokensecret", "updateLibrary": True, "mapFrom": "/tv", "mapTo": "/data/tv"}, **off)
provider("notification", "Ntfy", "ntfy", {"serverUrl": "https://ntfy.sh", "topics": ["sonarr-topic"], "priority": 4, "tags": ["tv"], "accessToken": "ntfysecret"}, **off)
provider("notification", "Pushover", "Pushover", {"apiKey": "poapikey", "userKey": "pouser", "devices": ["phone"], "priority": 1, "sound": "magic"}, **off)
provider("notification", "Xbmc", "Kodi", {"host": "127.0.0.1", "port": 8080, "username": "kodi", "password": "kodipass", "notify": True, "updateLibrary": True}, **off)
provider("notification", "CustomScript", "Script", {"path": "/bin/true", "arguments": ""}, **dict(off, onGrab=True, onDownload=True))

provider("importlist", "CustomImport", "Custom JSON", {"baseUrl": F + "/list.json"},
         enableAutomaticAdd=True, shouldMonitor="all", monitorNewItems="all", rootFolderPath=f"{W}/media/tv", qualityProfileId=hd["id"], seriesType="standard", seasonFolder=True, tags=[])
provider("importlist", "ImdbListImport", "IMDb", {"listId": "ls123456789"},
         enableAutomaticAdd=False, shouldMonitor="future", monitorNewItems="all", rootFolderPath=f"{W}/media/tv", qualityProfileId=hd["id"], seriesType="standard", seasonFolder=False, tags=[])
provider("importlist", "AniListImport", "AniList", {"username": "someone", "accessToken": "anilistsecret", "refreshToken": "anilistrefresh"},
         enableAutomaticAdd=False, shouldMonitor="firstSeason", monitorNewItems="none", rootFolderPath=f"{W}/media/anime", qualityProfileId=qp_anime, seriesType="anime", seasonFolder=True, tags=[tags["anime"]])

# ---- custom filter
post("/customfilter", {"type": "series", "label": "Ended HD", "filters": [{"key": "status", "value": ["ended"], "type": "equal"}, {"key": "tags", "value": [tags["hd"]], "type": "contains"}]})


# ---- files
def mkvideo(path, res="1280x720", secs=3, codec="libx264"):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", f"testsrc=duration={secs}:size={res}:rate=24",
                    "-f", "lavfi", "-i", f"sine=duration={secs}", "-c:v", codec, "-preset", "ultrafast", "-c:a", "aac", "-shortest", path], check=True)


series = {s["title"]: s for s in get("/series")}
bb = series["Breaking Bad"]
opm = series["One-Punch Man"]
lwt = series["Last Week Tonight with John Oliver"]
bbp = bb["path"]
mkvideo(f"{bbp}/Season 01/Breaking.Bad.S01E01.Pilot.720p.HDTV.x264-CTU.mkv")
open(f"{bbp}/Season 01/Breaking.Bad.S01E01.Pilot.720p.HDTV.x264-CTU.en.srt", "w").write("1\n00:00:00,000 --> 00:00:01,000\nHello\n")
mkvideo(f"{bbp}/Season 01/Breaking.Bad.S01E05.Gray.Matter.1080p.BluRay.x265-DEMAND.mkv", "1920x1080", codec="libx265")
mkvideo(f"{bbp}/Season 02/Breaking.Bad.S02E01E02.720p.WEB-DL.DD5.1.H.264-NTb.mkv")
mkvideo(f"{opm['path']}/Season 1/[HorribleSubs] One Punch Man - 01 [1080p].mkv", "1920x1080")
mkvideo(f"{opm['path']}/Season 1/[HorribleSubs] One Punch Man - 02 [720p].mkv")
post("/command", {"name": "RescanSeries", "seriesId": bb["id"]})
post("/command", {"name": "RescanSeries", "seriesId": opm["id"]})
wait_cmds()

# manual import from downloads folder
dl = f"{W}/downloads/Breaking.Bad.S01E06.Crazy.Handful.of.Nothin.720p.HDTV.x264-CTU"
mkvideo(f"{dl}/Breaking.Bad.S01E06.Crazy.Handful.of.Nothin.720p.HDTV.x264-CTU.mkv")
open(f"{dl}/Breaking.Bad.S01E06.Crazy.Handful.of.Nothin.720p.HDTV.x264-CTU.nfo", "w").write("nfo")
mi = get("/manualimport", folder=dl, filterExistingFiles="true")
print("manualimport candidates", len(mi or []), [m.get("rejections") for m in mi or []])
files = []
for m in mi or []:
    if m.get("series") and m.get("episodes"):
        files.append({"path": m["path"], "seriesId": m["series"]["id"], "episodeIds": [e["id"] for e in m["episodes"]], "quality": m["quality"],
                      "languages": m["languages"], "releaseGroup": m.get("releaseGroup"), "indexerFlags": 0, "releaseType": m.get("releaseType", "singleEpisode"),
                      "downloadId": ""})
if files:
    post("/command", {"name": "ManualImport", "files": files, "importMode": "move"})
wait_cmds()

# ---- grab via fake newznab + blackhole, then fail one
eps = get("/episode", seriesId=bb["id"])
e102 = [e for e in eps if e["seasonNumber"] == 1 and e["episodeNumber"] == 2][0]
rel = get("/release", episodeId=e102["id"]) or []
print("releases", [(r["title"], r["indexer"], r.get("rejections")) for r in rel][:10])
grabbed = 0
for r in rel:
    if grabbed >= 2:
        break
    if r["protocol"] == "usenet":
        if post("/release", {"guid": r["guid"], "indexerId": r["indexerId"]}):
            grabbed += 1
for r in rel:
    if r["protocol"] == "torrent":
        post("/release", {"guid": r["guid"], "indexerId": r["indexerId"]})
        break
time.sleep(3)
hist = get("/history", pageSize=50)
print("history", [(h["eventType"], h["sourceTitle"]) for h in hist["records"]])
grabs = [h for h in hist["records"] if h["eventType"] == "grabbed"]
if grabs:
    post(f"/history/failed/{grabs[0]['id']}", None)
time.sleep(2)
post("/blocklist", None, ok=(200, 404, 405)) if False else None
wait_cmds()

# episode file delete + rename
efs = get("/episodefile", seriesId=bb["id"])
x265 = [f for f in efs if "x265" in f["relativePath"]]
post("/command", {"name": "RenameSeries", "seriesIds": [opm["id"]]})
rn = get("/rename", seriesId=bb["id"])
if rn:
    post("/command", {"name": "RenameFiles", "seriesId": bb["id"], "files": [rn[0]["episodeFileId"]]})
wait_cmds()
if x265:
    call("DELETE", f"/episodefile/{x265[0]['id']}")

# series edits: monitoring, episode monitor
e = [e for e in eps if e["seasonNumber"] == 3 and e["episodeNumber"] == 1][0]
put("/episode/monitor", {"episodeIds": [e["id"]], "monitored": False})
s = get(f"/series/{lwt['id']}")
s["seasons"][0]["monitored"] = True
s["tags"] = [tags["daily"], tags["kids"]]
put(f"/series/{lwt['id']}", s)

# backup, tasks to create command history
post("/command", {"name": "Backup"})
post("/command", {"name": "RefreshMonitoredDownloads"})
post("/command", {"name": "RssSync"})
wait_cmds()

# host config last: forms auth
h = get("/config/host")
h.update(authenticationMethod="forms", authenticationRequired="enabled", username="admin", password="hunter2pass", passwordConfirmation="hunter2pass",
         logLevel="debug", instanceName="Sonarr", backupInterval=3, backupRetention=21, analyticsEnabled=False, consoleLogLevel="",
         logSizeLimit=2)
put("/config/host", h)
print("done")
