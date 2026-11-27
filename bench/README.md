# HTTP benchmark against upstream Sonarr

`bench.js` starts this server and an official upstream Sonarr build side by
side on the same machine, fills both with the same library through the API
(the same ten series, looked up through each server's own metadata source),
then measures start-up time, memory and ten API endpoints. Results so far are
in [`RESULTS.md`](RESULTS.md).

It needs only Node.js 18 or later. No upstream binaries are committed: download
upstream yourself.

## Setup

```sh
# 1. Our release build
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-target}
cargo build --release -p sonarr

# 2. An upstream build, unpacked into bench/work/Sonarr (any folder works,
#    see --upstream). Linux x64 example; take the current link for your
#    platform from https://sonarr.tv/#downloads-v4
mkdir -p bench/work && cd bench/work
curl -L -o sonarr.tar.gz 'https://services.sonarr.tv/v1/download/main/latest?version=4&os=linux&arch=x64'
tar xzf sonarr.tar.gz          # creates ./Sonarr/Sonarr
cd ../..
```

`bench/work/` is scratch space (data directories, media folders, results);
keep it out of commits.

## Running

```sh
node bench/bench.js                        # both servers, fresh data directories
node bench/bench.js --reuse                # keep existing data (no start-up timings,
                                           # no re-populating): repeatable runs
node bench/bench.js --only rust --reuse    # one server
```

Options:

| Option | Default | Meaning |
|---|---|---|
| `--upstream <dir>` | `bench/work/Sonarr` | folder holding upstream's `Sonarr` executable |
| `--rust <binary>` | `$CARGO_TARGET_DIR/release/sonarr` | our binary |
| `--work <dir>` | `bench/work` | data directories (`up-data`, `rs-data`), media roots, results |
| `--only upstream\|rust` | both | measure one server |
| `--reuse` | off | reuse data directories that already exist |
| `--requests <n>` | 300 | sequential requests per endpoint for the latency figures |
| `--seconds <n>` | 5 | length of the 16-connection throughput run per endpoint |
| `--filter <text>` | all | only endpoints whose label contains the text |
| `--cal-start`, `--cal-end` | today −26 / +34 days | calendar window |
| `--dump <dir>` | off | save each endpoint's body (and gzip sizes) for comparison |
| `--out <file>` | `<work>/results.json` | where the JSON results go |

The servers listen on ports 18001 (upstream) and 18002 (ours), with
`SONARR__AUTH__METHOD=External` and analytics off. Populating needs network
access to each server's metadata source (`skyhook.sonarr.tv`).

## What is measured

- **Start-up**: process start to the first `200` from `/ping`; cold = empty
  data directory (3 runs), warm = existing one (5 runs); medians.
- **Memory**: RSS of the process tree when idle (empty and with the library)
  and after the load runs.
- **Endpoints**: for each, 20 warm-up requests, then `--requests` sequential
  requests over one keep-alive connection (p50 / p95 latency, client side),
  then 16 keep-alive connections in parallel for `--seconds` (requests per
  second). `kb` is the uncompressed body size (the client sends no
  `Accept-Encoding`).

## Caveats

- One machine, client and server on the same box: the Node client competes
  with the server for CPU, and absolute numbers depend on the machine. Compare
  the two servers within one run, not across runs or machines.
- Both servers keep their default `LogLevel` (`debug`) and write a log line
  per request.
- Upstream's metadata and scene-mapping data are fetched at populate time, so
  the two libraries can differ slightly (e.g. scene mappings are only filled
  where the server has fetched them). `--dump` lets you compare the bodies.
- Run it on a quiet machine; background builds skew the latency figures badly.
