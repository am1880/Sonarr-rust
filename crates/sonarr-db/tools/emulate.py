#!/usr/bin/env python3
"""Emulate upstream Sonarr's FluentMigrator migrations against SQLite.

Parses the fluent-builder statements in each migration's MainDbUpgrade /
LogDbUpgrade and replays them with the semantics of FluentMigrator's SQLite
generator plus Sonarr's NzbDroneSQLiteProcessor (table rebuild on
alter/delete/rename column, which drops DEFAULTs because the schema dumper
does not parse them).

Usage: emulate.py <migration_dir> <main|log> <out.db>
                  [--sql out.sql] [--max-version N] [--start <stable_migration_dir>]

  --max-version N   stop after migration N: the schema of a database that
                    upstream left at version N.
  --start DIR       first replay every migration in DIR (e.g. the stable v4
                    branch's Migration directory), then the migrations of
                    <migration_dir> that DIR lacks, in version order. This is
                    what upstream's FluentMigrator runner does when a build of
                    <migration_dir> opens a database created by DIR's build: it
                    applies every migration missing from VersionInfo, including
                    numbers below the database's current maximum.
"""
import argparse
import os
import re
import sqlite3

_ap = argparse.ArgumentParser()
_ap.add_argument("migdir")
_ap.add_argument("kind", choices=["main", "log"])
_ap.add_argument("out")
_ap.add_argument("--sql")
_ap.add_argument("--max-version", type=int)
_ap.add_argument("--start")
_args = _ap.parse_args()

MIGDIR = _args.migdir
KIND = _args.kind
OUT = _args.out
SQL_OUT = _args.sql
MAX_VERSION = _args.max_version
START_DIR = _args.start

REVIEW = []  # things needing manual review
EMITTED = []  # sql statements emitted (for the baseline file)


# ---------------------------------------------------------------- C# lexing
def strip_comments(src):
    out = []
    i = 0
    n = len(src)
    while i < n:
        c = src[i]
        if src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        if src.startswith("/*", i):
            j = src.find("*/", i)
            i = n if j < 0 else j + 2
            continue
        if src.startswith('@"', i) or src.startswith('$@"', i) or src.startswith('@$"', i):
            start = i
            i = src.find('"', i) + 1
            while i < n:
                if src[i] == '"':
                    if i + 1 < n and src[i + 1] == '"':
                        i += 2
                        continue
                    i += 1
                    break
                i += 1
            out.append(src[start:i])
            continue
        if c == '"' or src.startswith('$"', i):
            start = i
            i = src.find('"', i) + 1
            while i < n and src[i] != '"':
                if src[i] == "\\":
                    i += 1
                i += 1
            i += 1
            out.append(src[start:i])
            continue
        if c == "'":
            start = i
            i += 1
            while i < n and src[i] != "'":
                if src[i] == "\\":
                    i += 1
                i += 1
            i += 1
            out.append(src[start:i])
            continue
        out.append(c)
        i += 1
    return "".join(out)


def skip_string(src, i):
    """i points at start of a string literal; return index after it."""
    n = len(src)
    if src.startswith('@"', i) or src.startswith('$@"', i) or src.startswith('@$"', i):
        i = src.find('"', i) + 1
        while i < n:
            if src[i] == '"':
                if i + 1 < n and src[i + 1] == '"':
                    i += 2
                    continue
                return i + 1
            i += 1
        return n
    if src[i] == "'":
        i += 1
        while src[i] != "'":
            if src[i] == "\\":
                i += 1
            i += 1
        return i + 1
    i = src.find('"', i) + 1
    while src[i] != '"':
        if src[i] == "\\":
            i += 1
        i += 1
    return i + 1


def is_string_start(src, i):
    return src[i] in "\"'" or src.startswith('@"', i) or src.startswith('$"', i) or src.startswith('$@"', i) or src.startswith('@$"', i)


def match_brace(src, i):
    """src[i] is an opening bracket; return index of matching close."""
    pairs = {"(": ")", "{": "}", "[": "]"}
    stack = [pairs[src[i]]]
    i += 1
    while stack:
        if is_string_start(src, i):
            i = skip_string(src, i)
            continue
        c = src[i]
        if c in pairs:
            stack.append(pairs[c])
        elif c in ")}]":
            if c != stack[-1]:
                raise ValueError("bracket mismatch")
            stack.pop()
        i += 1
    return i - 1


def method_body(src, name):
    m = re.search(r"void\s+" + name + r"\s*\(\s*\)", src)
    if not m:
        return None
    i = src.index("{", m.end())
    j = match_brace(src, i)
    return src[i + 1 : j]


def split_statements(body):
    stmts = []
    i = 0
    start = 0
    n = len(body)
    while i < n:
        if is_string_start(body, i):
            i = skip_string(body, i)
            continue
        c = body[i]
        if c in "({[":
            j = match_brace(body, i)
            # block statement like if (...) { ... }
            if c == "{" and body[start:i].strip() and not body[start:i].rstrip().endswith(("=", "new", "(", ",")) and not re.search(r"new\s*$", body[start:i]):
                stmts.append(body[start : j + 1].strip())
                start = j + 1
            i = j + 1
            continue
        if c == ";":
            stmts.append(body[start:i].strip())
            start = i + 1
        i += 1
    rest = body[start:].strip()
    if rest:
        stmts.append(rest)
    return [s for s in stmts if s]


# ---------------------------------------------------------------- expressions
CONSTS = {
    "int.MaxValue": 2147483647,
    "ProcessorIdConstants.SQLite": "SQLite",
    "ProcessorIdConstants.PostgreSQL": "Postgres",
    "DBNull.Value": None,
    "(string)null": None,
    "(int)Language.English": 1,
}


class Ref:
    def __init__(self, name):
        self.name = name

    def __repr__(self):
        return "Ref(%s)" % self.name


def parse_string(tok):
    if tok.startswith("$"):
        raise ValueError("interpolated string: " + tok)
    if tok.startswith("@"):
        return tok[2:-1].replace('""', '"')
    body = tok[1:-1]
    out = []
    i = 0
    while i < len(body):
        if body[i] == "\\":
            nx = body[i + 1]
            out.append({"n": "\n", "t": "\t", "\\": "\\", '"': '"', "'": "'", "r": "\r", "0": "\0"}[nx])
            i += 2
        else:
            out.append(body[i])
            i += 1
    return "".join(out)


def split_top(s, sep=","):
    parts = []
    i = 0
    start = 0
    while i < len(s):
        if is_string_start(s, i):
            i = skip_string(s, i)
            continue
        if s[i] in "({[":
            i = match_brace(s, i) + 1
            continue
        if s[i] == sep:
            parts.append(s[start:i])
            start = i + 1
        i += 1
    parts.append(s[start:])
    return [p.strip() for p in parts if p.strip()]


def parse_expr(s):
    s = s.strip()
    plus = split_top(s, "+")
    if len(plus) > 1:
        vals = [parse_expr(p) for p in plus]
        if all(isinstance(v, str) for v in vals):
            return "".join(vals)
        raise ValueError("non-string concat: " + s)
    if is_string_start(s, 0):
        end = skip_string(s, 0)
        if end != len(s):
            raise ValueError("trailing after string: " + s)
        return parse_string(s)
    if s in ("true", "false"):
        return s == "true"
    if s == "null":
        return None
    if re.fullmatch(r"-?\d+", s):
        return int(s)
    if re.fullmatch(r"-?\d+\.\d+", s):
        return float(s)
    if s in CONSTS:
        return CONSTS[s]
    m = re.fullmatch(r"new\s*\{(.*)\}", s, re.S)
    if m:
        d = {}
        for part in split_top(m.group(1)):
            k, v = part.split("=", 1)
            d[k.strip()] = parse_expr(v)
        return d
    if re.fullmatch(r"[A-Za-z_][A-Za-z0-9_.]*", s):
        return Ref(s)
    raise ValueError("cannot parse expr: " + s)


def parse_chain(stmt):
    """Return list of (name, [args]) for a fluent chain."""
    calls = []
    i = 0
    s = stmt.strip()
    n = len(s)
    while i < n:
        m = re.match(r"\s*\.?\s*([A-Za-z_][A-Za-z0-9_]*)\s*", s[i:])
        if not m:
            raise ValueError("chain parse error at: " + s[i:])
        name = m.group(1)
        i += m.end()
        args = None
        if i < n and s[i] == "(":
            j = match_brace(s, i)
            inner = s[i + 1 : j]
            args = [parse_expr(a) for a in split_top(inner)]
            i = j + 1
        calls.append((name, args))
        while i < n and s[i].isspace():
            i += 1
    return calls


# ---------------------------------------------------------------- schema model
TYPES = {
    "AsString": "TEXT",
    "AsAnsiString": "TEXT",
    "AsFixedLengthString": "TEXT",
    "AsInt16": "INTEGER",
    "AsInt32": "INTEGER",
    "AsInt64": "INTEGER",
    "AsByte": "INTEGER",
    "AsBoolean": "INTEGER",
    "AsDateTime": "DATETIME",
    "AsDateTime2": "DATETIME",
    "AsDateTimeOffset": "DATETIME",
    "AsDate": "DATETIME",
    "AsTime": "DATETIME",
    "AsDouble": "NUMERIC",
    "AsDecimal": "NUMERIC",
    "AsFloat": "NUMERIC",
    "AsGuid": "UNIQUEIDENTIFIER",
    "AsBinary": "BLOB",
}

UNDEF = object()


class Col:
    def __init__(self, name):
        self.name = name
        self.type = None
        self.nullable = False
        self.default = UNDEF
        self.pk = False
        self.identity = False

    def ddl(self):
        parts = [q(self.name), self.type or ""]
        if self.pk and self.identity:
            parts.append("PRIMARY KEY AUTOINCREMENT")
        if not self.nullable:
            parts.append("NOT NULL")
        if self.default is not UNDEF:
            parts.append("DEFAULT " + quote_value(self.default))
        return " ".join(p for p in parts if p)


def q(name):
    return '"' + name.replace('"', '""') + '"'


def quote_value(v):
    if v is None:
        return "NULL"
    if isinstance(v, bool):
        return "1" if v else "0"
    if isinstance(v, (int, float)):
        return str(v)
    if isinstance(v, str):
        return "'" + v.replace("'", "''") + "'"
    if isinstance(v, Ref):
        raise ValueError("unresolved ref value " + v.name)
    raise ValueError("cannot quote %r" % (v,))


class DB:
    def __init__(self, path):
        if os.path.exists(path):
            os.remove(path)
        self.conn = sqlite3.connect(path)
        self.conn.isolation_level = None

    def exec(self, sql, record=True):
        self.conn.execute(sql)
        if record:
            EMITTED.append(sql)

    def create_table(self, name, cols):
        self.exec("CREATE TABLE %s (%s)" % (q(name), ", ".join(c.ddl() for c in cols)))

    def create_index(self, name, table, cols, unique):
        colsql = ", ".join("%s %s" % (q(c), "DESC" if d else "ASC") for c, d in cols)
        self.exec("CREATE %sINDEX %s ON %s (%s)" % ("UNIQUE " if unique else "", q(name), q(table), colsql))

    def read_table(self, name):
        """Emulate SqliteSchemaDumper: columns w/o defaults, plus indexes."""
        row = self.conn.execute("SELECT sql FROM sqlite_master WHERE type='table' AND name=?", (name,)).fetchone()
        if not row:
            raise ValueError("no table " + name)
        sql = row[0].upper()
        cols = []
        for cid, cname, ctype, notnull, dflt, pk in self.conn.execute("PRAGMA table_info(%s)" % q(name)):
            c = Col(cname)
            c.type = ctype or None
            c.pk = bool(pk)
            c.identity = bool(pk) and "AUTOINCREMENT" in sql
            c.nullable = not notnull and not pk
            cols.append(c)
        idx = []
        for iname, isql in self.conn.execute(
            "SELECT name, sql FROM sqlite_master WHERE tbl_name=? AND type='index' AND name NOT LIKE 'sqlite_auto%'", (name,)
        ):
            unique = isql.upper().startswith("CREATE UNIQUE")
            icols = []
            for _, _, icname, desc, *_ in self.conn.execute("PRAGMA index_xinfo(%s)" % q(iname)):
                if icname is None:
                    continue
                icols.append([icname, bool(desc)])
            # index_xinfo lists key columns first then aux; keep key ones
            keycount = len([1 for r in self.conn.execute("PRAGMA index_info(%s)" % q(iname))])
            idx.append({"name": iname, "unique": unique, "cols": icols[:keycount]})
        return cols, idx

    def rebuild(self, name, cols, idx, fetch=None):
        tmp = name + "_temp"
        uid = 0
        while self.conn.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?", (tmp,)).fetchone():
            tmp = name + "_temp" + str(uid)
            uid += 1
        self.create_table(tmp, cols)
        ins = ", ".join(q(c.name) for c in cols)
        sel = ", ".join(q(c) for c in (fetch or [c.name for c in cols]))
        self.exec("INSERT INTO %s (%s) SELECT %s FROM %s" % (q(tmp), ins, sel, q(name)))
        self.exec("DROP TABLE %s" % q(name))
        self.exec("ALTER TABLE %s RENAME TO %s" % (q(tmp), q(name)))
        for i in idx:
            self.create_index(i["name"], name, i["cols"], i["unique"])


def apply_col_call(col, name, args, ctx):
    if name in TYPES:
        col.type = TYPES[name]
    elif name == "Nullable":
        col.nullable = True
    elif name == "NotNullable":
        col.nullable = False
    elif name == "WithDefaultValue":
        col.default = args[0]
    elif name == "PrimaryKey":
        col.pk = True
    elif name == "Identity":
        col.identity = True
    elif name in ("Unique", "Indexed"):
        iname = args[0] if args else "IX_%s_%s" % (ctx["table"], col.name)
        ctx["post"].append(("index", iname, ctx["table"], [[col.name, False]], name == "Unique"))
    else:
        raise ValueError("unknown column call " + name)


def run_chain(db, calls, version):
    root = calls[0][0]
    if root == "IfDatabase":
        target = calls[0][1][0]
        target = target if isinstance(target, str) else target.name
        if target.lower() not in ("sqlite",):
            return
        calls = calls[1:]
        root = calls[0][0]
    if root not in ("Create", "Alter", "Delete", "Rename", "Execute", "Insert", "Update"):
        raise ValueError("not a fluent chain")
    verb = calls[1][0]
    rest = calls[2:]
    key = root + "." + verb

    if key == "Create.TableForModel" or key == "Create.Table":
        table = calls[1][1][0]
        cols = []
        ctx = {"table": table, "post": []}
        if verb == "TableForModel":
            idc = Col("Id")
            idc.type = "INTEGER"
            idc.pk = True
            idc.identity = True
            cols.append(idc)
        cur = None
        for name, args in rest:
            if name == "WithColumn":
                cur = Col(args[0])
                cols.append(cur)
            else:
                apply_col_call(cur, name, args, ctx)
        db.create_table(table, cols)
        run_post(db, ctx)
        return

    if key == "Alter.Table":
        table = calls[1][1][0]
        ctx = {"table": table, "post": []}
        pending = []  # list of (mode, Col)
        for name, args in rest:
            if name in ("AddColumn", "AlterColumn"):
                pending.append((name, Col(args[0])))
            else:
                apply_col_call(pending[-1][1], name, args, ctx)
        for mode, col in pending:
            if mode == "AddColumn":
                db.exec("ALTER TABLE %s ADD COLUMN %s" % (q(table), col.ddl()))
            else:
                alter_column(db, table, col)
        run_post(db, ctx)
        return

    if key in ("Create.Column", "Alter.Column"):
        cname = calls[1][1][0]
        col = Col(cname)
        table = None
        ctx = {"table": None, "post": []}
        for name, args in rest:
            if name == "OnTable":
                table = args[0]
                ctx["table"] = table
            else:
                apply_col_call(col, name, args, ctx)
        if key == "Create.Column":
            db.exec("ALTER TABLE %s ADD COLUMN %s" % (q(table), col.ddl()))
        else:
            alter_column(db, table, col)
        run_post(db, ctx)
        return

    if key == "Delete.Column":
        names = [calls[1][1][0]]
        table = None
        for name, args in rest:
            if name == "Column":
                names.append(args[0])
            elif name == "FromTable":
                table = args[0]
            elif name == "InSchema":
                pass
            else:
                raise ValueError("Delete.Column: " + name)
        cols, idx = db.read_table(table)
        missing = [n for n in names if n not in [c.name for c in cols]]
        if missing:
            raise ValueError("delete missing column %s.%s" % (table, missing))
        cols = [c for c in cols if c.name not in names]
        idx = [i for i in idx if not any(c[0] in names for c in i["cols"])]
        db.rebuild(table, cols, idx)
        return

    if key == "Delete.Table":
        db.exec("DROP TABLE %s" % q(calls[1][1][0]))
        return

    if key == "Rename.Table":
        old = calls[1][1][0]
        new = [a for n, a in rest if n == "To"][0][0]
        db.exec("ALTER TABLE %s RENAME TO %s" % (q(old), q(new)))
        return

    if key == "Rename.Column":
        old = calls[1][1][0]
        table = new = None
        for name, args in rest:
            if name == "OnTable":
                table = args[0]
            elif name == "To":
                new = args[0]
        cols, idx = db.read_table(table)
        fetch = [c.name for c in cols]
        for c in cols:
            if c.name == old:
                c.name = new
        for i in idx:
            if i["name"].startswith("IX_"):
                i["name"] = re.sub(r"(?<=_)" + re.escape(old) + r"(?=_|$)", new, i["name"])
            for ic in i["cols"]:
                if ic[0] == old:
                    ic[0] = new
        db.rebuild(table, cols, idx, fetch)
        return

    if key == "Create.Index":
        iname = calls[1][1][0] if calls[1][1] else None
        table = None
        cols = []
        unique = False
        for name, args in rest:
            if name == "OnTable":
                table = args[0]
            elif name == "OnColumn":
                cols.append([args[0], False])
            elif name == "Ascending":
                cols[-1][1] = False
            elif name == "Descending":
                cols[-1][1] = True
            elif name == "WithOptions":
                pass
            elif name == "Unique":
                unique = True
            else:
                raise ValueError("Create.Index " + name)
        if not iname:
            iname = "IX_%s_%s" % (table, "_".join(c[0] for c in cols))
        db.create_index(iname, table, cols, unique)
        return

    if key == "Delete.Index":
        iname = calls[1][1][0] if calls[1][1] else None
        table = None
        cols = []
        for name, args in rest:
            if name == "OnTable":
                table = args[0]
            elif name == "OnColumn":
                cols.append(args[0])
            elif name == "OnColumns":
                cols.extend(args)
            else:
                raise ValueError("Delete.Index " + name)
        if not iname:
            iname = "IX_%s_%s" % (table, "_".join(cols))
        db.exec("DROP INDEX %s" % q(iname))
        return

    if key == "Execute.Sql":
        db.conn.executescript(calls[1][1][0])
        EMITTED.append(calls[1][1][0].rstrip().rstrip(";"))
        return

    if key == "Execute.WithConnection":
        REVIEW.append("%d WithConnection %s" % (version, calls[1][1][0].name))
        return

    if key == "Insert.IntoTable":
        table = calls[1][1][0]
        for name, args in rest:
            if name != "Row":
                raise ValueError("Insert " + name)
            row = args[0]
            db.exec(
                "INSERT INTO %s (%s) VALUES (%s)"
                % (q(table), ", ".join(q(k) for k in row), ", ".join(quote_value(v) for v in row.values()))
            )
        return

    if key == "Update.Table":
        table = calls[1][1][0]
        sets = where = None
        allrows = False
        for name, args in rest:
            if name == "Set":
                sets = args[0]
            elif name == "Where":
                where = args[0]
            elif name == "AllRows":
                allrows = True
            else:
                raise ValueError("Update " + name)
        sql = "UPDATE %s SET %s" % (q(table), ", ".join("%s = %s" % (q(k), quote_value(v)) for k, v in sets.items()))
        if where:
            sql += " WHERE " + " AND ".join(
                ("%s IS NULL" % q(k)) if v is None else "%s = %s" % (q(k), quote_value(v)) for k, v in where.items()
            )
        db.exec(sql)
        return

    if key == "Delete.FromTable":
        table = calls[1][1][0]
        for name, args in rest:
            if name == "AllRows":
                db.exec("DELETE FROM %s" % q(table))
            elif name == "IsNull":
                db.exec("DELETE FROM %s WHERE %s IS NULL" % (q(table), q(args[0])))
            elif name == "Row":
                where = args[0]
                db.exec(
                    "DELETE FROM %s WHERE %s"
                    % (q(table), " AND ".join(("%s IS NULL" % q(k)) if v is None else "%s = %s" % (q(k), quote_value(v)) for k, v in where.items()))
                )
            else:
                raise ValueError("Delete.FromTable " + name)
        return

    raise ValueError("unhandled " + key)


def alter_column(db, table, col):
    cols, idx = db.read_table(table)
    pos = [i for i, c in enumerate(cols) if c.name == col.name]
    if not pos:
        raise ValueError("alter missing column %s.%s" % (table, col.name))
    cols[pos[0]] = col
    db.rebuild(table, cols, idx)


def run_post(db, ctx):
    for kind, iname, table, cols, unique in ctx["post"]:
        db.create_index(iname, table, cols, unique)


# ---------------------------------------------------------------- driver
def load_migrations(migdir):
    files = []
    for f in os.listdir(migdir):
        if not f.endswith(".cs"):
            continue
        src = open(os.path.join(migdir, f), encoding="utf-8-sig").read()
        m = re.search(r"\[Migration\((\d+)\)\]", src)
        if not m:
            continue
        cls = re.search(r"public class (\w+)", src).group(1)
        files.append((int(m.group(1)), cls, f, src))
    files.sort()
    return files


def main():
    files = load_migrations(MIGDIR)
    if START_DIR:
        base = load_migrations(START_DIR)
        have = {v for v, *_ in base}
        files = base + [m for m in files if m[0] not in have]
    if MAX_VERSION is not None:
        files = [m for m in files if m[0] <= MAX_VERSION]
    db = DB(OUT)
    # FluentMigrator VersionInfo table
    db.exec('CREATE TABLE "VersionInfo" ("Version" INTEGER NOT NULL, "AppliedOn" DATETIME, "Description" TEXT)', record=False)
    db.exec('CREATE UNIQUE INDEX "UC_Version" ON "VersionInfo" ("Version" ASC)', record=False)
    method = "MainDbUpgrade" if KIND == "main" else "LogDbUpgrade"
    for version, cls, f, src in files:
        src = strip_comments(src)
        body = method_body(src, method)
        EMITTED.append("-- %d %s" % (version, cls))
        if body:
            stmts = split_statements(body)
            expanded = []
            for stmt in stmts:
                m = re.match(r'if \(!Schema\.Table\("(\w+)"\)\.Column\("(\w+)"\)\.Exists\(\)\)\s*\{(.*)\}$', stmt, re.S)
                if m:
                    exists = db.conn.execute("SELECT 1 FROM pragma_table_info(?) WHERE name=?", (m.group(1), m.group(2))).fetchone()
                    REVIEW.append("%d CONDITIONAL column %s.%s exists=%s" % (version, m.group(1), m.group(2), bool(exists)))
                    if not exists:
                        expanded.extend(split_statements(m.group(3)))
                    continue
                expanded.append(stmt)
            for stmt in expanded:
                try:
                    calls = parse_chain(stmt)
                except Exception as e:  # noqa
                    REVIEW.append("%d UNPARSED %s :: %s" % (version, stmt[:200].replace("\n", " "), e))
                    continue
                if calls[0][0] not in ("IfDatabase", "Create", "Alter", "Delete", "Rename", "Execute", "Insert", "Update"):
                    REVIEW.append("%d NONFLUENT %s" % (version, stmt[:200].replace("\n", " ")))
                    continue
                try:
                    run_chain(db, calls, version)
                except Exception as e:  # noqa
                    REVIEW.append("%d FAILED %s :: %s" % (version, stmt[:300].replace("\n", " "), e))
        db.conn.execute(
            "INSERT INTO VersionInfo (Version, AppliedOn, Description) VALUES (?, ?, ?)",
            (version, "2026-01-01T00:00:00", cls),
        )
    for r in REVIEW:
        print("REVIEW:", r)
    if SQL_OUT:
        with open(SQL_OUT, "w") as fh:
            fh.write(";\n".join(EMITTED) + ";\n")


main()
