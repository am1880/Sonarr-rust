# apidiff: API v3 compared against a real upstream Sonarr

Differential test of this build against real upstream Sonarr on the **same
data folder**: populate an upstream instance through its own API, record
every GET endpoint, start this build on a copy of upstream's data folder
(it backs up and upgrades the database), record the same endpoints, and
diff them structurally. A second pass replays writes (PUT/POST/DELETE,
including validation failures) on fresh copies of both and diffs the
responses and the resulting state.

Requires Python 3 with `requests`, `ffmpeg` (tiny real video files), and an
upstream Sonarr v4 build (official tarball, `Sonarr -nobrowser -data=DIR`,
or the `lscr.io/linuxserver/sonarr` image). Nothing here contains captured
data or keys; keep captures out of the repository.

## Steps

```sh
T=tools/apidiff W=/some/scratch/dir            # W: data dirs, media, captures
mkdir -p $W/up $W/media/{tv,anime,daily} $W/downloads $W/blackhole
python3 $T/fakefeed.py 21101 $W/posts.log &   # fake Newznab/Torznab, webhook and list sink
SONARR__SERVER__PORT=21100 Sonarr -nobrowser -data=$W/up &
KEY=$(grep -o '<ApiKey>[^<]*' $W/up/config.xml | cut -d'>' -f2)

# 1. populate upstream through its API (series via SkyHook, profiles, custom
#    formats, providers, files on disk, imports, grabs, failures, ...)
python3 $T/populate.py  http://localhost:21100 $KEY $W 21101
python3 $T/populate2.py http://localhost:21100 $KEY $W 21101
# stop upstream (POST /api/v3/system/shutdown), then snapshot its data folder
cp -a $W/up $W/snap

# 2. GETs: upstream on a copy, then ours on another copy
cp -a $W/snap $W/upA   # start upstream on upA, then:
python3 $T/capture.py http://localhost:21100 $KEY $T/endpoints.txt $W/up.json W=$W
cp -a $W/snap $W/ours  # start this build on ours (port 21102), then:
python3 $T/capture.py http://localhost:21102 $KEY $T/endpoints.txt $W/ours.json W=$W
python3 $T/apidiff.py $W/up.json $W/ours.json --ignore $T/ignore.tsv

# 3. writes: fresh copies again, one run each
python3 $T/writes.py http://localhost:21100 $KEY $W/upw.json $W
python3 $T/writes.py http://localhost:21102 $KEY $W/oursw.json $W
python3 $T/apidiff.py $W/upw.json $W/oursw.json --ignore $T/ignore.tsv
```

`apidiff.py` ignores key order, folds list indices (`[*]`, or `[name]` for
provider fields) so one systematic difference prints once with a count,
matches list items by `id`/`name`/`implementation` so a reordering is
reported as `order`, and reports `missing` / `extra` keys, `type`
differences (including `int` vs `float`), `value` differences and status /
content-type differences. `--only REGEX` limits it to some endpoints,
`--full` prints values untruncated.

`ignore.tsv` lists what legitimately differs: runtime and environment
values, and the deliberate schema-241 (upstream develop) additions this
build carries. Anything else in the output is a bug until explained.
