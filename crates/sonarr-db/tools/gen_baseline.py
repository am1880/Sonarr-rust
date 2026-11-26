#!/usr/bin/env python3
"""Write migrations/<kind>/baseline/upstream_v<N>.sql from an emulated db."""
import os
import re
import sqlite3
import sys

MIGDIR, KIND, DB, OUT = sys.argv[1:5]

versions = []
for f in os.listdir(MIGDIR):
    if not f.endswith(".cs"):
        continue
    src = open(os.path.join(MIGDIR, f), encoding="utf-8-sig").read()
    m = re.search(r"\[Migration\((\d+)\)\]", src)
    if m:
        versions.append((int(m.group(1)), re.search(r"public class (\w+)", src).group(1)))
versions.sort()
latest = versions[-1][0]

c = sqlite3.connect(DB)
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
out.append("-- NzbDroneSQLiteProcessor (table rebuilds drop column DEFAULTs). Do not edit by")
out.append("-- hand; our own schema changes go in ../NNNN_description.sql forward migrations.")
out.append("--")
out.append("-- Executed once, in a single transaction, when a fresh database is created.")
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
