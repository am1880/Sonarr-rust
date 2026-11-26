#!/usr/bin/env python3
"""Generate Rust DTOs from upstream Sonarr's openapi.json (v3).

usage: gen_dtos.py <upstream checkout> <output .rs>
"""
import json
import os
import re
import sys

UP = sys.argv[1]
OUT = sys.argv[2]
spec = json.load(open(os.path.join(UP, "src/Sonarr.Api.V3/openapi.json")))
schemas = spec["components"]["schemas"]

# ---- C# sources: enums and class hierarchy ---------------------------------
cs_files = []
for root in ["src/Sonarr.Api.V3", "src/Sonarr.Http", "src/NzbDrone.Core", "src/NzbDrone.Common"]:
    for dp, _, fns in os.walk(os.path.join(UP, root)):
        for fn in fns:
            if fn.endswith(".cs"):
                cs_files.append(os.path.join(dp, fn))

enum_src = {}
class_base = {}
for f in sorted(cs_files):
    txt = open(f, encoding="utf-8-sig", errors="replace").read()
    for m in re.finditer(r"\benum\s+(\w+)\s*(?::\s*\w+\s*)?\{(.*?)\}", txt, re.S):
        name, body = m.group(1), m.group(2)
        if name in enum_src and "Sonarr.Api.V3" not in f:
            continue
        enum_src[name] = (f, body)
    for m in re.finditer(r"\bclass\s+(\w+)(?:<[^>]*>)?\s*:\s*([\w<>, ]+)", txt):
        if "Sonarr.Api.V3" in f or "Sonarr.Http" in f:
            class_base[m.group(1)] = m.group(2)


def parse_enum(body):
    body = re.sub(r"//.*", "", body)
    body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
    body = re.sub(r"\[[^\]]*\]", "", body)
    members = []
    nxt = 0
    for part in body.split(","):
        part = part.strip()
        if not part:
            continue
        if "=" in part:
            n, v = [x.strip() for x in part.split("=", 1)]
            try:
                val = int(v, 0)
            except ValueError:
                val = None
                for mn, mv in members:
                    if mn == v:
                        val = mv
                if val is None:
                    raise ValueError(v)
        else:
            n, val = part, nxt
        members.append((n, val))
        nxt = val + 1
    return members


def is_rest_resource(cls, depth=0):
    if depth > 10 or cls not in class_base:
        return False
    bases = class_base[cls]
    if "RestResource" in bases:
        return True
    for b in re.split(r"[,<> ]+", bases):
        if b and b != cls and is_rest_resource(b, depth + 1):
            return True
    return False


# Id written even when 0 ([JsonIgnore(Condition = Never)])
ID_ALWAYS = {"CustomFormatResource", "AutoTaggingResource", "LanguageResource"}

KEYWORDS = {"type", "ref", "override", "move", "match", "loop", "self", "static", "final",
            "use", "mod", "impl", "where", "async", "await", "dyn", "crate", "fn", "box", "in", "as"}

# Generic PagingResource<T> is hand-written.
SKIP = {n for n in schemas if n.endswith("PagingResource")}


def snake(name):
    s = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    s = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", s)
    s = s.lower()
    if s in KEYWORDS:
        s = "r#" + s
    return s


def pascal(name):
    if name[0].isdigit():
        name = "V" + name
    name = name[0].upper() + name[1:]
    if len(name) > 1 and name.isupper():
        name = name[0] + name[1:].lower()
    return name


def ref_name(r):
    return r.split("/")[-1]


def rust_type(prop):
    """Returns (type, attrs) for a property."""
    nullable = prop.get("nullable", False)
    if "$ref" in prop:
        rn = ref_name(prop["$ref"])
        if "enum" in schemas[rn]:
            return rn, []
        return f"Option<{rn}>", ["skip_opt"]
    t = prop.get("type")
    fmt = prop.get("format")
    if prop == {} or (t is None and "items" not in prop):
        return "Option<serde_json::Value>", ["skip_opt"]
    if t == "integer":
        base = "i64" if fmt == "int64" else "i32"
    elif t == "number":
        base = "f64"
    elif t == "boolean":
        base = "bool"
    elif t == "string":
        if fmt == "date-time":
            if nullable:
                return "Option<DateTime<Utc>>", ["skip_opt", 'with = "crate::json::utc_opt"']
            return "DateTime<Utc>", ['with = "crate::json::utc"']
        if fmt == "date-span":
            if nullable:
                return "Option<TimeSpan>", ["skip_opt"]
            return "TimeSpan", []
        return ("Option<String>", ["skip_opt"]) if nullable else ("String", [])
    elif t == "array":
        it = prop["items"]
        if "$ref" in it:
            inner = ref_name(it["$ref"])
        elif it.get("type") == "object":
            inner = "serde_json::Map<String, serde_json::Value>"
        else:
            inner, _ = rust_type({**it, "nullable": False})
        return f"Option<Vec<{inner}>>", ["skip_opt"]
    elif t == "object":
        return "Option<BTreeMap<String, Option<String>>>", ["skip_opt"]
    else:
        raise ValueError(prop)
    if nullable:
        return f"Option<{base}>", ["skip_opt"]
    return base, []


def doc_for(name):
    return f"/// Upstream `{name}` (openapi `#/components/schemas/{name}`)."


out = []
out.append("//! Resource types (DTOs) for every schema in upstream\n"
           "//! `src/Sonarr.Api.V3/openapi.json`.\n//!\n"
           "//! Generated from the openapi document (field names, nullability, enum\n"
           "//! strings) plus upstream C# sources (enum integer values, `RestResource`\n"
           "//! id handling); `hand:` comments mark deliberate additions.\n"
           "//!\n//! Serialisation follows upstream `STJson`: `null` members are omitted\n"
           "//! (`Option::None`), `RestResource.Id` is omitted when 0, dates are\n"
           "//! `yyyy-MM-ddTHH:mm:ssZ`, enums are camelCase strings.\n")
out.append("use std::collections::BTreeMap;\n\nuse chrono::{DateTime, Utc};\nuse serde::{Deserialize, Serialize};\n\nuse crate::json::TimeSpan;\n")

for name in sorted(schemas):
    sc = schemas[name]
    if name in SKIP:
        continue
    if "enum" in sc:
        wire = sc["enum"]
        src = enum_src.get(name)
        members = parse_enum(src[1]) if src else None
        lines = ["api_enum! {"]
        lines.append("    " + doc_for(name))
        lines.append(f"    pub enum {name} {{")
        for w in wire:
            val = None
            cs_name = None
            if members:
                for mn, mv in members:
                    if mn.lower() == w.lower():
                        val, cs_name = mv, mn
            if val is None:
                print(f"warn: enum {name}.{w} has no C# value", file=sys.stderr)
                val = wire.index(w)
            var = pascal(cs_name or w)
            lines.append(f"        {var} = ({json.dumps(w)}, {val}),")
        lines.append("    }")
        lines.append("}")
        out.append("\n".join(lines) + "\n")
        continue
    props = sc.get("properties", {})
    rest = is_rest_resource(name)
    lines = [doc_for(name)]
    lines.append("#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]")
    lines.append("#[serde(default)]")
    lines.append(f"pub struct {name} {{")
    for pname, prop in props.items():
        ty, attrs = rust_type(prop)
        ser = [f"rename = {json.dumps(pname)}"]
        if pname == "id" and rest and name not in ID_ALWAYS and ty == "i32":
            ser.append('skip_serializing_if = "crate::json::is_zero"')
        for a in attrs:
            if a == "skip_opt":
                ser.append('skip_serializing_if = "Option::is_none"')
            else:
                ser.append(a)
        if prop.get("description"):
            lines.append(f"    /// {prop['description']}")
        if prop.get("deprecated"):
            lines.append("    /// Deprecated upstream.")
        lines.append(f"    #[serde({', '.join(ser)})]")
        lines.append(f"    pub {snake(pname)}: {ty},")
    if name == "EpisodeResource":
        lines.append("    /// hand: `[JsonIgnore(Condition = WhenWritingDefault)]`, `[SwaggerIgnore]` upstream.")
        lines.append('    #[serde(rename = "grabbed", skip_serializing_if = "crate::json::is_false")]')
        lines.append("    pub grabbed: bool,")
    lines.append("}")
    out.append("\n".join(lines) + "\n")

open(OUT, "w").write("\n".join(out))
print("ok", file=sys.stderr)
