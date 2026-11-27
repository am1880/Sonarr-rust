# Benchmark results

Measured with [`bench.js`](bench.js) on one 4-core Linux VM (15 GB RAM),
client and both servers on the same box. Library: the same 10 series /
3,133 episodes, added through each server's API. Upstream is the official
Sonarr **4.0.20** linux-x64 build; ours is `cargo build --release -p sonarr`
(glibc). Calendar window 2026-11-01 – 2026-12-31. Latency is the client-side
p50 of 300 sequential requests over one keep-alive connection (ms); rps is
requests/second with 16 keep-alive connections for 5 s; KB is the
uncompressed body.

**before** = the server prior to this round's performance work,
**after** = this round. All three columns of a table come from the same
machine within a few minutes.

## Run 1: fresh libraries (the original benchmark setup), quiet machine

Our fresh library has no scene mappings (this build does not fetch them
yet), so `/series` carries empty `alternateTitles` (77.2 KB vs 78.2 KB).

| Endpoint | before p50 / rps / KB | after p50 / rps / KB | upstream p50 / rps / KB |
|---|---|---|---|
| `/ping` | 0.12 / 28064 / 0 | 0.09 / 29831 / 0 | 0.6 / 6455 / 0 |
| `/system/status` | 0.11 / 33171 / 0.9 | 0.08 / 32363 / 0.9 | 0.86 / 1356 / 0.9 |
| `/series` (all) | 9.48 / 438 / 78.5 | **5.5 / 606** / 77.2 | 7.76 / 376 / 78.2 |
| `/series/{id}` | 5.89 / 729 / 14.9 | **1.69 / 1926** / 14.9 | 2.71 / 687 / 15.3 |
| `/episode?seriesId` (largest, 890 eps) | 13.51 / 86 / 533.2 | **8.71 / 303** / 533.2 | 8.75 / 319 / 533.2 |
| `/calendar` (60 days) | 1.69 / 1982 / 71.2 | 1.72 / 2062 / **55.9** | 4.0 / 549 / 55.9 |
| `/wanted/missing` (50) | 24.64 / 67 / 349.1 | **8.31 / 260 / 273.6** | 20.83 / 83 / 273.8 |
| `/qualityprofile` | 0.93 / 4440 / 42.6 | 0.81 / 5319 / **32.5** | 1.28 / 2134 / 32.5 |
| `/history` (20) | 0.29 / 13054 / 0.1 | 0.27 / 13189 / 0.1 | 1.25 / 1156 / 0.1 |
| `/queue` | 0.96 / 4676 / 0.1 | 1.09 / 4981 / 0.1 | 0.94 / 2538 / 0.1 |

Start-up and memory (same run, fresh data directories):

| | ours | upstream |
|---|---|---|
| Install size | 31 MB | 232 MB |
| Cold start (empty `/config`) | 49 ms | 3,099 ms |
| Warm start | 32 ms | 1,463 ms |
| RSS idle, empty / with library | 27 / 55 MB | 197 / 391 MB |
| RSS after the load runs | 89 MB | 1,978 MB |
| CPU seconds for all load runs | 146 | 167 |

## Run 2: realistic library (11,721 scene mappings in both databases)

Upstream's scene mappings copied into our database, so both servers hold the
same data, as a real migrated `/config` would. Machine moderately loaded
(other builds running), so absolute numbers are noisier.

| Endpoint | before p50 / rps | after p50 / rps | upstream p50 / rps |
|---|---|---|---|
| `/series` (all) | 76.22 / 13 | **5.88 / 515** | 6.77 / 395 |
| `/series/{id}` | 75.1 / 14 | **2.34 / 1207** | 2.98 / 805 |
| `/episode?seriesId` | 13.91 / 87 | **7.81 / 317** | 8.47 / 270 |
| `/calendar` | 2.15 / 1921 | 1.59 / 2109 | 4.76 / 578 |
| `/wanted/missing` | 24.59 / 68 | **8.21 / 227** | 21.88 / 82 |
| `/qualityprofile` | 0.81 / 4496 | 0.81 / 5030 | 1.38 / 2076 |

Before, every `/series` and `/series/{id}` request read and grouped all
scene mappings (and `/series/{id}` the statistics of every series).

## Caveats

- Single machine; the Node client shares the 4 cores with the server under
  test, which caps throughput figures for everyone. Compare columns within a
  table, not across machines.
- Run-to-run noise is about ±10 % (more under background load); the
  `/episode` endpoint is at parity with upstream (ahead in run 2, within
  noise behind on throughput in run 1).
- Both servers log at their default `debug` level (a line per request).
- Bodies were compared with `--dump`: after this round the field sets of
  every endpoint above match upstream v4; remaining value differences are the
  media paths, `added` timestamps and cover `lastWrite` ticks.
