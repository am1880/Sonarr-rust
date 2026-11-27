#!/usr/bin/env node
// Side-by-side HTTP benchmark: this Rust server against an upstream Sonarr
// build. See bench/README.md. No dependencies beyond Node >= 18.
//
//   node bench/bench.js [--upstream <dir-with-Sonarr-binary>] [--rust <binary>]
//                       [--work <dir>] [--only upstream|rust] [--reuse]
//                       [--requests 300] [--seconds 5] [--out results.json]
//                       [--dump <dir>]
//
// --reuse keeps existing data directories (skips start-up timings and the
// populate step when the instance already has series), so repeated runs
// measure the same data without hitting the metadata source again.
// --dump writes each endpoint's response body to <dir>/<app>/<n>.json.
'use strict';
const { spawn, execSync } = require('child_process');
const fs = require('fs'), http = require('http'), path = require('path');

const args = process.argv.slice(2);
const opt = (name, def) => { const i = args.indexOf('--' + name); return i >= 0 ? args[i + 1] : def; };
const flag = name => args.includes('--' + name);
const work = path.resolve(opt('work', path.join(__dirname, 'work')));
const apps = {
  upstream: { bin: path.join(path.resolve(opt('upstream', path.join(work, 'Sonarr'))), 'Sonarr'), port: 18001, data: path.join(work, 'up-data') },
  rust: { bin: path.resolve(opt('rust', path.join(process.env.CARGO_TARGET_DIR || 'target', 'release/sonarr'))), port: 18002, data: path.join(work, 'rs-data') },
};
const only = opt('only');
const REQUESTS = Number(opt('requests', 300));
const SECONDS = Number(opt('seconds', 5));
const dump = opt('dump');

const sleep = ms => new Promise(r => setTimeout(r, ms));
const med = a => { const s = [...a].sort((x, y) => x - y); return s[Math.floor(s.length / 2)]; };
const pct = (a, p) => { const s = [...a].sort((x, y) => x - y); return s[Math.min(s.length - 1, Math.floor(s.length * p))]; };
function req(port, p, key, agent, method = 'GET', body, extraHeaders = {}) {
  return new Promise((res, rej) => {
    const t = process.hrtime.bigint();
    const headers = { 'X-Api-Key': key || '', ...extraHeaders, ...(body ? { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(body) } : {}) };
    const r = http.request({ host: '127.0.0.1', port, path: p, method, agent, headers }, resp => {
      let n = 0; const chunks = [];
      resp.on('data', c => { n += c.length; chunks.push(c); });
      resp.on('end', () => res({ status: resp.statusCode, ms: Number(process.hrtime.bigint() - t) / 1e6, bytes: n, body: Buffer.concat(chunks), headers: resp.headers }));
    });
    r.on('error', rej); if (body) r.write(body); r.end();
  });
}
function tree(pid) { // rss KiB and cpu seconds of pid + descendants
  const out = execSync('ps -eo pid,ppid,rss,cputimes --no-headers').toString().trim().split('\n').map(l => l.trim().split(/\s+/).map(Number));
  const kids = new Set([pid]); let grew = true;
  while (grew) { grew = false; for (const [p, pp] of out) if (kids.has(pp) && !kids.has(p)) { kids.add(p); grew = true; } }
  let rss = 0, cpu = 0; for (const [p, , r, c] of out) if (kids.has(p)) { rss += r; cpu += c; }
  return { rssMB: rss / 1024, cpu };
}
async function start(a) {
  const env = { ...process.env, SONARR__SERVER__PORT: String(a.port), SONARR__AUTH__METHOD: 'External', SONARR__LOG__ANALYTICSENABLED: 'False' };
  const t = process.hrtime.bigint();
  const child = spawn(a.bin, ['-nobrowser', `-data=${a.data}`], { env, stdio: 'ignore' });
  for (;;) {
    try { const r = await req(a.port, '/ping'); if (r.status === 200) break; } catch {}
    await sleep(5);
    if (Number(process.hrtime.bigint() - t) / 1e9 > 120) throw new Error('start timeout');
  }
  return { child, ms: Number(process.hrtime.bigint() - t) / 1e6 };
}
async function stop(child) { child.kill('SIGTERM'); await new Promise(r => child.on('exit', r)); await sleep(300); }
const keyOf = async a => { for (let i = 0; i < 200; i++) { try { const m = fs.readFileSync(path.join(a.data, 'config.xml'), 'utf8').match(/<ApiKey>(.*?)<\/ApiKey>/); if (m) return m[1]; } catch {} await sleep(100); } throw new Error('no api key'); };
const isoDay = d => d.toISOString().slice(0, 10) + 'T00:00:00Z';

(async () => {
  const R = {};
  const terms = ['breaking bad', 'the simpsons', 'game of thrones', 'the office us', 'doctor who 2005', 'stranger things', 'better call saul', 'the wire', 'south park', 'friends'];
  for (const [name, a] of Object.entries(apps)) {
    if (only && only !== name) continue;
    const r = R[name] = {};
    const reuse = flag('reuse') && fs.existsSync(path.join(a.data, 'config.xml'));
    if (!reuse) {
      r.installMB = Number(execSync(`du -sm ${name === 'upstream' ? path.dirname(a.bin) : a.bin}`).toString().split('\t')[0]);
      const cold = []; // fresh data dir: creates config + databases
      for (let i = 0; i < 3; i++) { fs.rmSync(a.data, { recursive: true, force: true }); fs.mkdirSync(a.data, { recursive: true }); const s = await start(a); cold.push(s.ms); await stop(s.child); }
      r.coldStartMs = med(cold);
      const warm = [];
      for (let i = 0; i < 5; i++) { const s = await start(a); warm.push(s.ms); await stop(s.child); }
      r.warmStartMs = med(warm);
    }
    const s = await start(a); const key = await keyOf(a); const pid = s.child.pid;
    let series = JSON.parse((await req(a.port, '/api/v3/series', key)).body);
    if (!series.length) {
      await sleep(20000);
      r.idleEmptyMB = tree(pid).rssMB;
      const tv = path.join(work, name + '-tv');
      fs.mkdirSync(tv, { recursive: true });
      await req(a.port, '/api/v3/rootfolder', key, null, 'POST', JSON.stringify({ path: tv }));
      let added = 0;
      for (const t of terms) {
        const l = await req(a.port, '/api/v3/series/lookup?term=' + encodeURIComponent(t), key);
        const list = JSON.parse(l.body); if (!Array.isArray(list) || !list.length) continue;
        const sObj = { ...list[0], qualityProfileId: 1, rootFolderPath: tv, monitored: true, seasonFolder: true, addOptions: { monitor: 'all', searchForMissingEpisodes: false, searchForCutoffUnmetEpisodes: false } };
        const p = await req(a.port, '/api/v3/series', key, null, 'POST', JSON.stringify(sObj)); if (p.status === 201) added++;
      }
      const t0 = Date.now();
      for (;;) { // wait for refresh/scan commands to finish
        await sleep(2000);
        const c = JSON.parse((await req(a.port, '/api/v3/command', key)).body);
        if (!c.some(x => x.status === 'queued' || x.status === 'started')) break;
        if (Date.now() - t0 > 600000) break;
      }
      r.refreshSeconds = (Date.now() - t0) / 1000; r.added = added;
      series = JSON.parse((await req(a.port, '/api/v3/series', key)).body);
      await sleep(10000);
    } else {
      await sleep(3000);
    }
    r.series = series.length;
    r.episodes = series.reduce((n, x) => n + (x.statistics?.totalEpisodeCount || 0), 0);
    const big = series.reduce((b, x) => ((x.statistics?.totalEpisodeCount || 0) > (b.statistics?.totalEpisodeCount || 0) ? x : b), series[0]);
    r.idleLoadedMB = tree(pid).rssMB;
    // Calendar window: the 60 days around today, so the result is non-empty.
    const now = Date.now();
    const calStart = isoDay(new Date(now - 26 * 86400e3)), calEnd = isoDay(new Date(now + 34 * 86400e3));
    const eps = {
      'GET /ping': '/ping',
      'GET /system/status': '/api/v3/system/status',
      'GET /series (all)': '/api/v3/series',
      'GET /series/{id}': `/api/v3/series/${big.id}`,
      'GET /episode?seriesId (largest)': `/api/v3/episode?seriesId=${big.id}`,
      'GET /calendar (60 days)': `/api/v3/calendar?start=${opt('cal-start', calStart)}&end=${opt('cal-end', calEnd)}&includeSeries=true`,
      'GET /wanted/missing (50)': '/api/v3/wanted/missing?page=1&pageSize=50&sortKey=airDateUtc&sortDirection=descending&includeSeries=true',
      'GET /qualityprofile': '/api/v3/qualityprofile',
      'GET /history (20)': '/api/v3/history?page=1&pageSize=20&sortKey=date&sortDirection=descending',
      'GET /queue': '/api/v3/queue?page=1&pageSize=20',
    };
    const filter = opt('filter');
    r.endpoints = {};
    const cpu0 = tree(pid).cpu;
    let n = 0;
    for (const [label, p] of Object.entries(eps)) {
      n++;
      if (filter && !label.includes(filter)) continue;
      if (dump) {
        fs.mkdirSync(path.join(dump, name), { recursive: true });
        fs.writeFileSync(path.join(dump, name, `${n}.json`), (await req(a.port, p, key)).body);
        const gz = await req(a.port, p, key, null, 'GET', undefined, { 'Accept-Encoding': 'gzip' });
        r.gzip = r.gzip || {}; r.gzip[label] = { encoding: gz.headers['content-encoding'] || 'identity', kb: +(gz.bytes / 1024).toFixed(1) };
      }
      const agent = new http.Agent({ keepAlive: true, maxSockets: 1 });
      for (let i = 0; i < 20; i++) await req(a.port, p, key, agent); // warm up
      const lat = []; let status = 0, bytes = 0;
      for (let i = 0; i < REQUESTS; i++) { const x = await req(a.port, p, key, agent); lat.push(x.ms); status = x.status; bytes = x.bytes; }
      agent.destroy();
      // throughput: 16 concurrent keep-alive connections
      const ag = new http.Agent({ keepAlive: true, maxSockets: 16 }); let done = 0, errs = 0; const end = Date.now() + SECONDS * 1000;
      await Promise.all(Array.from({ length: 16 }, async () => { while (Date.now() < end) { try { const x = await req(a.port, p, key, ag); x.status === 200 ? done++ : errs++; } catch { errs++; } } }));
      ag.destroy();
      r.endpoints[label] = { status, kb: +(bytes / 1024).toFixed(1), p50: +med(lat).toFixed(2), p95: +pct(lat, 0.95).toFixed(2), rps: Math.round(done / SECONDS), errs };
      console.error(name, label, JSON.stringify(r.endpoints[label]));
    }
    r.cpuSecondsUnderLoad = +(tree(pid).cpu - cpu0).toFixed(1);
    r.afterLoadMB = tree(pid).rssMB;
    await stop(s.child);
    console.error(name, 'done');
  }
  const out = opt('out', path.join(work, 'results.json'));
  fs.writeFileSync(out, JSON.stringify(R, null, 1));
  console.log(JSON.stringify(R, null, 1));
})().catch(e => { console.error('FAILED', e); process.exit(1); });
