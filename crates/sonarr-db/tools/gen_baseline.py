#!/usr/bin/env python3
"""Write migrations/<kind>/baseline/upstream_v<N>.sql from an emulated db.

Usage: gen_baseline.py <migration_dir> <main|log> <emulated.db> <out.sql>
                       [--purpose baseline|fixture] [--source TEXT]

The version list (and so N) is read from the emulated database's VersionInfo,
so databases emulated with ``emulate.py --max-version`` / ``--start`` produce
the matching file. ``--purpose fixture`` marks the output as a test fixture
(a schema an upstream build leaves behind, which this app never creates).
"""
import argparse
import sqlite3

_ap = argparse.ArgumentParser()
_ap.add_argument("migdir")
_ap.add_argument("kind", choices=["main", "log"])
_ap.add_argument("db")
_ap.add_argument("out")
_ap.add_argument("--purpose", choices=["baseline", "fixture"], default="baseline")
_ap.add_argument("--source", default=None)
_args = _ap.parse_args()
MIGDIR, KIND, DB, OUT = _args.migdir, _args.kind, _args.db, _args.out

c = sqlite3.connect(DB)
versions = sorted(c.execute('SELECT "Version", "Description" FROM "VersionInfo"'))
latest = versions[-1][0]
rows = list(
    c.execute(
        "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE name NOT LIKE 'sqlite_%' "
        "ORDER BY CASE WHEN tbl_name='VersionInfo' THEN 0 ELSE 1 END, tbl_name, CASE type WHEN 'table' THEN 0 ELSE 1 END, name"
    )
)
dbname = "sonarr.db" if KIND == "main" else "logs.db"
out = []
out.append("-- Upstream Sonarr baseline schema for %s at upstream migration version %d." % (dbname, latest))
out.append("--")
out.append("-- GENERATED: produced by replaying every upstream FluentMigrator migration")
out.append("-- (src/NzbDrone.Core/Datastore/Migration/*.cs, %s path) against SQLite with" % ("MainDbUpgrade" if KIND == "main" else "LogDbUpgrade"))
out.append("-- the semantics of FluentMigrator's SQLite generator and Sonarr's")
if _args.purpose == "baseline":
    out.append("-- NzbDroneSQLiteProcessor (table rebuilds drop column DEFAULTs). Do not edit by")
    out.append("-- hand; our own schema changes go in ../NNNN_description.sql forward migrations.")
    if _args.source:
        out.append("-- Source: %s." % _args.source)
    out.append("--")
    out.append("-- Executed once, in a single transaction, when a fresh database is created.")
else:
    out.append("-- NzbDroneSQLiteProcessor (table rebuilds drop column DEFAULTs).")
    if _args.source:
        out.append("-- Source: %s." % _args.source)
    out.append("-- Do not edit by hand (see crates/sonarr-db/SCHEMA.md, \"Regenerating\").")
    out.append("--")
    out.append("-- TEST FIXTURE ONLY: the database an upstream build leaves behind at this")
    out.append("-- version. The app never creates it; tests start from it to exercise the")
    out.append("-- upgrade to the current baseline.")
out.append("")
cur = None
for typ, name, tbl, sql in rows:
    if tbl != cur:
        out.append("")
        cur = tbl
    out.append(sql + ";")
out.append("")
if KIND == "main":
    out.append("-- Seed rows inserted by upstream *migrations* on a fresh database (not by app startup):")
    out.append("-- migration 51 (download_client_import): completed download handling on for new installs.")
    out.append("INSERT INTO \"Config\" (\"Key\", \"Value\") VALUES ('enablecompleteddownloadhandling', 'True');")
    out.append("-- migration 70 (delay_profile) inserts the default delay profile; 156 sets BypassIfHighestQuality on all rows.")
    out.append(
        'INSERT INTO "DelayProfiles" ("EnableUsenet", "EnableTorrent", "PreferredProtocol", "UsenetDelay", "TorrentDelay", "Order", "Tags", '
        '"BypassIfHighestQuality", "BypassIfAboveCustomFormatScore", "MinimumCustomFormatScore") VALUES (1, 1, 1, 0, 0, 2147483647, \'[]\', 1, 0, NULL);'
    )
    out.append("")
out.append("-- FluentMigrator bookkeeping: one row per applied upstream migration (Description is the C# class name).")
out.append('INSERT INTO "VersionInfo" ("Version", "AppliedOn", "Description") VALUES')
vals = ["(%d, strftime('%%Y-%%m-%%dT%%H:%%M:%%S', 'now'), '%s')" % (v, d) for v, d in versions]
out.append(",\n".join(vals) + ";")
open(OUT, "w").write("\n".join(out) + "\n")
print(latest, len(versions))
