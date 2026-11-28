"""Populate a real upstream Sonarr through its API. usage: populate.py BASE APIKEY WORKDIR FEEDPORT"""
import json
import os
import subprocess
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


# ---- tags
tags = {t: post("/tag", {"label": t})["id"] for t in ["hd", "anime", "daily", "kids", "unused"]}
# ---- root folders
for d in ["tv", "anime", "daily"]:
    post("/rootfolder", {"path": f"{W}/media/{d}"})

# ---- custom formats
cfs = {}


def cf(name, specs, include_rename=False):
    schema = {s["implementation"]: s for s in get("/customformat/schema")}
    out = []
    for impl, sname, negate, required, vals in specs:
        s = json.loads(json.dumps(schema[impl]))
        s["name"] = sname
        s["negate"] = negate
        s["required"] = required
        for f in s["fields"]:
            if f["name"] in vals:
                f["value"] = vals[f["name"]]
        out.append(s)
    r = post("/customformat", {"name": name, "includeCustomFormatWhenRenaming": include_rename, "specifications": out})
    cfs[name] = r["id"]


cf("x265", [("ReleaseTitleSpecification", "x265", False, True, {"value": r"[xh][ .]?265|\bHEVC\b"})], True)
cf("German", [("LanguageSpecification", "German", False, True, {"value": 4}),
              ("LanguageSpecification", "Not English", True, False, {"value": 1, "exceptLanguage": True})])
cf("WEB Tier", [("SourceSpecification", "WEBDL", False, False, {"value": 3}),
                ("SourceSpecification", "WEBRip", False, False, {"value": 4}),
                ("ResolutionSpecification", "1080p", False, True, {"value": 1080}),
                ("ReleaseGroupSpecification", "NTb", False, False, {"value": r"^NTb$"})])
cf("Big", [("SizeSpecification", "Big", False, True, {"min": 1.5, "max": 40})])
cf("Freeleech", [("IndexerFlagSpecification", "FL", False, True, {"value": 1})])
cf("Season Pack", [("ReleaseTypeSpecification", "Pack", False, True, {"value": 3})])

# ---- quality profiles
profiles = get("/qualityprofile")
hd = [p for p in profiles if p["name"] == "HD-1080p"][0]
hd["upgradeAllowed"] = True
hd["cutoff"] = 9  # Bluray-1080p? keep valid id; set to WEB 1080p group id below if exists
for it in hd["items"]:
    if it.get("quality", {}).get("id") == 7 or it.get("id") is not None and it.get("name") == "WEB 1080p":
        pass
hd["cutoff"] = next((it.get("id") or it["quality"]["id"]) for it in hd["items"] if it["allowed"])
hd["minFormatScore"] = 10
hd["cutoffFormatScore"] = 500
hd["minUpgradeFormatScore"] = 5
for fi in hd["formatItems"]:
    fi["score"] = {"x265": -1000, "German": -50, "WEB Tier": 100, "Big": 5, "Freeleech": 25, "Season Pack": 15}.get(fi["name"], 0)
put(f"/qualityprofile/{hd['id']}", hd)
any_p = [p for p in profiles if p["name"] == "Any"][0]
anime_p = json.loads(json.dumps(any_p))
del anime_p["id"]
anime_p["name"] = "Anime Custom"
anime_p["upgradeAllowed"] = False
for fi in anime_p["formatItems"]:
    fi["score"] = 7 if fi["name"] == "WEB Tier" else 0
qp_anime = post("/qualityprofile", anime_p)["id"]

# ---- quality definitions
qd = get("/qualitydefinition")
for d in qd:
    if d["quality"]["name"] == "HDTV-720p":
        d["title"] = "HDTV 720"
        d["minSize"] = 3.5
        d["maxSize"] = 120
        d["preferredSize"] = 95
    if d["quality"]["name"] == "Bluray-1080p":
        d["maxSize"] = None
        d["preferredSize"] = None
put("/qualitydefinition/update", qd)

# ---- release profiles / delay profiles
post("/releaseprofile", {"name": "No Hardsubs", "enabled": True, "required": [], "ignored": ["HC", "hardsub"], "indexerId": 0, "tags": [tags["anime"]]})
post("/releaseprofile", {"name": "Must have", "enabled": False, "required": ["PROPER", "/x26[45]/i"], "ignored": [], "indexerId": 0, "tags": []})
post("/delayprofile", {"enableUsenet": True, "enableTorrent": True, "preferredProtocol": "torrent", "usenetDelay": 60,
                       "torrentDelay": 120, "bypassIfHighestQuality": True, "bypassIfAboveCustomFormatScore": True,
                       "minimumCustomFormatScore": 50, "order": 1, "tags": [tags["anime"]]})
dp = get("/delayprofile/1")
dp["usenetDelay"] = 15
put("/delayprofile/1", dp)

# ---- indexers
F = f"http://127.0.0.1:{FEED}"
nz = provider("indexer", "Newznab", "Fake Newznab", {"baseUrl": F + "/newznab", "apiPath": "/api", "apiKey": "nzbsecretkey123", "categories": [5030, 5040], "animeCategories": [5070]},
              enableRss=True, enableAutomaticSearch=True, enableInteractiveSearch=True, priority=10, tags=[tags["hd"]], seasonSearchMaximumSingleEpisodeAge=0)
provider("indexer", "Torznab", "Fake Torznab", {"baseUrl": F + "/torznab", "apiPath": "/api", "apiKey": "torzsecret456", "minimumSeeders": 3, "seedCriteria.seedRatio": 1.5, "seedCriteria.seedTime": 60, "categories": [5040]},
         enableRss=True, enableAutomaticSearch=False, enableInteractiveSearch=True, priority=30)
provider("indexer", "Nyaa", "Nyaa", {"baseUrl": "https://nyaa.si", "additionalParameters": "&cats=1_0&filter=1"}, enableRss=False, tags=[tags["anime"]])
provider("indexer", "TorrentRssIndexer", "Some RSS", {"baseUrl": "http://127.0.0.1:1/rss", "cookie": "uid=1; pass=secretcookie", "allowZeroSize": True})
provider("indexer", "IPTorrents", "IPT", {"baseUrl": "https://iptorrents.com/t.rss?u=1;tp=secretpasskey;5"})
provider("indexer", "BroadcastheNet", "BTN", {"apiKey": "btnsecret"})
provider("indexer", "HDBits", "HDB", {"username": "hdbuser", "apiKey": "hdbsecret", "categories": [2], "codecs": [1], "mediums": [3]})

# ---- download clients
bh = provider("downloadclient", "UsenetBlackhole", "Usenet Blackhole", {"nzbFolder": f"{W}/blackhole", "watchFolder": f"{W}/downloads"}, enable=True, priority=1)
provider("downloadclient", "TorrentBlackhole", "Torrent Blackhole", {"torrentFolder": f"{W}/blackhole", "watchFolder": f"{W}/downloads", "saveMagnetFiles": True, "magnetFileExtension": ".magnet", "readOnly": False}, enable=True, priority=2)
provider("downloadclient", "Sabnzbd", "SAB", {"host": "127.0.0.1", "port": 1, "apiKey": "sabsecretkey", "username": "u", "password": "sabpass", "tvCategory": "tv", "recentTvPriority": 1}, enable=False, priority=3, tags=[tags["hd"]])
provider("downloadclient", "QBittorrent", "qBit", {"host": "127.0.0.1", "port": 2, "useSsl": True, "urlBase": "/qbt", "username": "admin", "password": "qbpass", "tvCategory": "tv-sonarr", "initialState": 2, "sequentialOrder": True},
         enable=False, priority=4, removeCompletedDownloads=False, removeFailedDownloads=False)
provider("downloadclient", "Transmission", "Transmission", {"host": "127.0.0.1", "port": 3, "password": "trpass", "tvDirectory": "/downloads/tv"}, enable=False, priority=5)
provider("downloadclient", "Nzbget", "NZBGet", {"host": "127.0.0.1", "port": 4, "username": "nzbget", "password": "tegbzn6789"}, enable=False, priority=6)
provider("downloadclient", "Deluge", "Deluge", {"host": "127.0.0.1", "port": 5, "password": "deluge"}, enable=False, priority=7)
provider("downloadclient", "RTorrent", "rTorrent", {"host": "127.0.0.1", "port": 6, "urlBase": "RPC2", "tvCategory": "sonarr"}, enable=False, priority=8)

# ---- remote path mappings
post("/remotepathmapping", {"host": "127.0.0.1", "remotePath": "/downloads/tv/", "localPath": f"{W}/downloads/"})
post("/remotepathmapping", {"host": "nas.local", "remotePath": "/volume1/dl/", "localPath": f"{W}/media/"})

# ---- notifications
common = dict(onGrab=True, onDownload=True, onUpgrade=True, onImportComplete=True, onRename=True, onSeriesAdd=True, onSeriesDelete=True,
              onEpisodeFileDelete=True, onEpisodeFileDeleteForUpgrade=True, onHealthIssue=True, includeHealthWarnings=True,
              onHealthRestored=True, onApplicationUpdate=True, onManualInteractionRequired=True)
provider("notification", "Webhook", "Hook", {"url": "http://127.0.0.1:1/hook", "method": 1, "username": "hookuser", "password": "hookpass", "headers": [{"key": "X-Token", "value": "abc"}]}, **common, tags=[tags["hd"]])
provider("notification", "Discord", "Discord", {"webHookUrl": "https://discord.com/api/webhooks/1/secret", "username": "sonarr", "grabFields": [0, 1, 2, 3, 5, 6, 7, 8, 9], "importFields": [0, 1, 2, 3, 4, 6, 7, 8, 9, 10, 12]}, onGrab=True, onDownload=True)
provider("notification", "Email", "Mail", {"server": "smtp.example.com", "port": 587, "useEncryption": 1, "username": "mailer", "password": "mailpass", "from": "sonarr@example.com", "to": ["me@example.com"], "cc": ["cc@example.com"]}, onGrab=True, onHealthIssue=True)
provider("notification", "Telegram", "Tele", {"botToken": "123:telegramsecret", "chatId": "-100123", "topicId": 5, "sendSilently": True, "includeLinks": [0, 2]}, onDownload=True)
provider("notification", "PlexServer", "Plex", {"host": "127.0.0.1", "port": 32400, "authToken": "plextokensecret", "updateLibrary": True, "mapFrom": "/tv", "mapTo": "/data/tv"}, onDownload=True, onUpgrade=True, onRename=True, onSeriesDelete=True)
provider("notification", "Ntfy", "ntfy", {"serverUrl": "https://ntfy.sh", "topics": ["sonarr-topic"], "priority": 4, "tags": ["tv"], "accessToken": "ntfysecret"}, onGrab=True)
provider("notification", "Pushover", "Pushover", {"apiKey": "poapikey", "userKey": "pouser", "devices": ["phone"], "priority": 1, "sound": "magic"}, onGrab=True)
provider("notification", "Xbmc", "Kodi", {"host": "127.0.0.1", "port": 8080, "username": "kodi", "password": "kodipass", "notify": True, "updateLibrary": True}, onDownload=True)

# ---- import lists
provider("importlist", "SonarrImport", "Other Sonarr", {"baseUrl": "http://127.0.0.1:1", "apiKey": "othersonarrkey", "profileIds": [1], "tagIds": [], "rootFolderPaths": []},
         enableAutomaticAdd=False, searchForMissingEpisodes=False, shouldMonitor="pilot", monitorNewItems="none", rootFolderPath=f"{W}/media/tv", qualityProfileId=hd["id"], seriesType="standard", seasonFolder=True, tags=[tags["kids"]])
provider("importlist", "CustomImport", "Custom JSON", {"baseUrl": "http://127.0.0.1:1/list.json"},
         enableAutomaticAdd=True, shouldMonitor="all", monitorNewItems="all", rootFolderPath=f"{W}/media/tv", qualityProfileId=hd["id"], seriesType="standard", seasonFolder=True, tags=[])
provider("importlist", "ImdbListImport", "IMDb", {"listId": "ls123456789"},
         enableAutomaticAdd=True, shouldMonitor="future", monitorNewItems="all", rootFolderPath=f"{W}/media/tv", qualityProfileId=hd["id"], seriesType="standard", seasonFolder=False, tags=[])
provider("importlist", "AniListImport", "AniList", {"username": "someone", "accessToken": "anilistsecret", "refreshToken": "anilistrefresh"},
         enableAutomaticAdd=True, shouldMonitor="firstSeason", monitorNewItems="none", rootFolderPath=f"{W}/media/anime", qualityProfileId=qp_anime, seriesType="anime", seasonFolder=True, tags=[tags["anime"]])
post("/importlistexclusion", {"tvdbId": 121361, "title": "Game of Thrones"})
post("/importlistexclusion", {"tvdbId": 73739, "title": "Lost"})
cfg = get("/config/importlist")
cfg["listSyncLevel"] = "keepAndUnmonitor"
put("/config/importlist", cfg)

# ---- metadata
for m in get("/metadata"):
    if m["implementation"] in ("XbmcMetadata", "RoksboxMetadata"):
        m["enable"] = True
        for f in m["fields"]:
            if f["name"] == "episodeImageThumb":
                f["value"] = False
        put(f"/metadata/{m['id']}", m)

# ---- auto tagging
at_schema = {s["implementation"]: s for s in get("/autotagging/schema")}


def at(name, remove, tagids, specs):
    out = []
    for impl, sname, negate, required, vals in specs:
        s = json.loads(json.dumps(at_schema[impl]))
        s.update(name=sname, negate=negate, required=required)
        for f in s["fields"]:
            if f["name"] in vals:
                f["value"] = vals[f["name"]]
        out.append(s)
    post("/autotagging", {"name": name, "removeTagsAutomatically": remove, "tags": tagids, "specifications": out})


at("Anime auto", True, [tags["anime"]], [("SeriesTypeSpecification", "anime", False, True, {"value": 2})])
at("Drama", False, [tags["kids"]], [("GenreSpecification", "drama", False, False, {"value": ["Drama", "Crime"]}),
                                     ("YearSpecification", "old", True, False, {"min": 1950, "max": 1990})])

# ---- config objects
n = get("/config/naming")
n.update(renameEpisodes=True, replaceIllegalCharacters=True, colonReplacementFormat=4, customColonReplacementFormat="-", multiEpisodeStyle=5,
         standardEpisodeFormat="{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle} [{Quality Full}]{[MediaInfo VideoCodec]}{-Release Group}",
         dailyEpisodeFormat="{Series Title} - {Air-Date} - {Episode Title} {Quality Full}",
         animeEpisodeFormat="{Series Title} - S{season:00}E{episode:00} - {absolute:000} - {Episode Title} [{Quality Title}]",
         seriesFolderFormat="{Series TitleYear} [tvdbid-{TvdbId}]", seasonFolderFormat="Season {season:00}", specialsFolderFormat="Specials")
put("/config/naming", n)
mm = get("/config/mediamanagement")
mm.update(autoUnmonitorPreviouslyDownloadedEpisodes=True, recycleBin=f"{W}/recycle", recycleBinCleanupDays=14, downloadPropersAndRepacks="doNotPrefer",
          createEmptySeriesFolders=True, deleteEmptyFolders=True, fileDate="localAirDate", rescanAfterRefresh="afterManual",
          setPermissionsLinux=True, chmodFolder="775", chownGroup="", episodeTitleRequired="never", skipFreeSpaceCheckWhenImporting=True,
          minimumFreeSpaceWhenImporting=200, copyUsingHardlinks=False, useScriptImport=False, importExtraFiles=True, extraFileExtensions="srt,nfo,txt",
          enableMediaInfo=True)
os.makedirs(f"{W}/recycle", exist_ok=True)
put("/config/mediamanagement", mm)
ic = get("/config/indexer")
ic.update(minimumAge=5, retention=3000, maximumSize=20000, rssSyncInterval=30)
put("/config/indexer", ic)
dc = get("/config/downloadclient")
dc.update(enableCompletedDownloadHandling=True, autoRedownloadFailed=False, autoRedownloadFailedFromInteractiveSearch=False, downloadClientWorkingFolders="_UNPACK_|_FAILED_|_tmp_")
put("/config/downloadclient", dc)
ui = get("/config/ui")
ui.update(firstDayOfWeek=1, calendarWeekColumnHeader="ddd D/M", shortDateFormat="DD MMM YYYY", longDateFormat="dddd, D MMMM YYYY",
          timeFormat="HH:mm", showRelativeDates=False, enableColorImpairedMode=True, theme="dark", uiLanguage=1)
put("/config/ui", ui)

# ---- series
qp_hd = hd["id"]


def add(term, root, stype, monitor, qp, tagids, season_folder=True, monitored=True):
    lk = get("/series/lookup", term=term)[0]
    lk.update(qualityProfileId=qp, rootFolderPath=f"{W}/media/{root}", seriesType=stype, seasonFolder=season_folder, monitored=monitored, tags=tagids,
              addOptions={"monitor": monitor, "searchForMissingEpisodes": False, "searchForCutoffUnmetEpisodes": False}, monitorNewItems="all")
    r = post("/series", lk)
    print("series", lk["title"], r and r["id"])
    return r


bb = add("tvdb:81189", "tv", "standard", "all", qp_hd, [tags["hd"]])
lwt = add("tvdb:278518", "daily", "daily", "future", qp_hd, [tags["daily"]])
opm = add("tvdb:293088", "anime", "anime", "firstSeason", qp_anime, [tags["anime"]])
ff = add("tvdb:78874", "tv", "standard", "none", qp_hd, [], season_folder=False, monitored=False)
wait_cmds()
time.sleep(3)
wait_cmds()
print("series done")
