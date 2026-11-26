#!/usr/bin/env python3
"""Generates crates/sonarr-notify/src/registry/schema_data.rs from upstream
settings classes ([FieldDefinition] attributes), provider classes (Name,
Link, overridden On* methods) and the English localization file.

Usage: python3 gen_schema.py <upstream>/src/NzbDrone.Core <output.rs>
then `cargo fmt`."""
import glob
import json
import os
import re
import sys

UP = sys.argv[1].rstrip('/')
OUT = sys.argv[2]
N = UP + '/Notifications'

PROVIDERS = [
    # implementation (class name), provider file
    ('Webhook', 'Webhook/Webhook.cs'),
    ('Discord', 'Discord/Discord.cs'),
    ('Slack', 'Slack/Slack.cs'),
    ('Telegram', 'Telegram/Telegram.cs'),
    ('Email', 'Email/Email.cs'),
    ('CustomScript', 'CustomScript/CustomScript.cs'),
    ('PlexServer', 'Plex/Server/PlexServer.cs'),
    ('MediaBrowser', 'MediaBrowser/MediaBrowser.cs'),
    ('Xbmc', 'Xbmc/Xbmc.cs'),
    ('Pushover', 'Pushover/Pushover.cs'),
    ('Gotify', 'Gotify/Gotify.cs'),
    ('Ntfy', 'Ntfy/Ntfy.cs'),
    ('Apprise', 'Apprise/Apprise.cs'),
    ('Notifiarr', 'Notifiarr/Notifiarr.cs'),
    ('PushBullet', 'PushBullet/PushBullet.cs'),
    ('MailGun', 'Mailgun/Mailgun.cs'),
    ('SendGrid', 'SendGrid/SendGrid.cs'),
    ('Signal', 'Signal/Signal.cs'),
    ('Simplepush', 'Simplepush/Simplepush.cs'),
    ('Prowl', 'Prowl/Prowl.cs'),
    ('Trakt', 'Trakt/Trakt.cs'),
    ('SynologyIndexer', 'Synology/SynologyIndexer.cs'),
]

EVENTS = ['Grab', 'Download', 'ImportComplete', 'Rename', 'SeriesAdd', 'SeriesDelete',
          'EpisodeFileDelete', 'HealthIssue', 'HealthRestored', 'ApplicationUpdate',
          'ManualInteractionRequired']

en = json.load(open(UP + '/Localization/Core/en.json', encoding='utf-8-sig'))
TOKEN_RE = re.compile(r'\{([a-zA-Z]+)\}')


def localize(key, tokens):
    if not key:
        return None
    value = en.get(key)
    if value is None:
        return key
    tokens = dict(tokens)
    tokens.setdefault('appName', 'Sonarr')
    return TOKEN_RE.sub(lambda m: str(tokens[m.group(1)]) if m.group(1) in tokens else m.group(0), value)


ALL_CS = glob.glob(UP + '/**/*.cs', recursive=True)
CS_TEXT = {}


def text(path):
    if path not in CS_TEXT:
        CS_TEXT[path] = open(path, encoding='utf-8-sig').read()
    return CS_TEXT[path]


def find_type(kind, name):
    pat = re.compile(r'\b' + kind + r'\s+' + re.escape(name) + r'\b')
    for p in sorted(ALL_CS, key=lambda p: (not p.startswith(N), p)):
        if pat.search(text(p)):
            return p
    raise SystemExit(f'{kind} {name} not found')


def split_args(s):
    out, depth, cur, q = [], 0, '', False
    for c in s:
        if c == '"':
            q = not q
        if not q and c in '([':
            depth += 1
        if not q and c in ')]':
            depth -= 1
        if c == ',' and depth == 0 and not q:
            out.append(cur.strip())
            cur = ''
        else:
            cur += c
    if cur.strip():
        out.append(cur.strip())
    return out


def unquote(v):
    v = v.strip()
    if v.startswith('"') and v.endswith('"'):
        return v[1:-1]
    return v


def parse_enum(name):
    path = find_type('enum', name)
    src = text(path)
    m = re.search(r'enum\s+' + re.escape(name) + r'\b[^{]*\{', src)
    start = m.end()
    end = src.index('}', start)
    body = src[start:end]
    first_line = src[:start].count('\n') + 1
    options = []
    pending = []
    next_value = 0
    lines = body.split('\n')
    for i, raw in enumerate(lines):
        line = raw.strip()
        lineno = first_line + i
        if not line or line.startswith('//'):
            continue
        if line.startswith('['):
            pending.append((line, lineno))
            continue
        m = re.match(r'(\w+)\s*(?:=\s*([^,]+))?,?', line)
        if not m:
            continue
        member = m.group(1)
        value = int(m.group(2).strip(), 0) if m.group(2) else next_value
        next_value = value + 1
        attrs = pending
        pending = []
        if any('Obsolete' in a for a, _ in attrs):
            continue
        fo = [(a, ln) for a, ln in attrs if a.startswith('[FieldOption')]
        if fo:
            a, ln = fo[0]
            inner = a[len('[FieldOption('):a.rindex(')')]
            args = split_args(inner) if inner else []
            label, hint, order = None, None, ln
            for arg in args:
                if '=' in arg and not arg.startswith('"'):
                    k, v = [x.strip() for x in arg.split('=', 1)]
                    if k == 'Label':
                        label = unquote(v)
                    elif k == 'Hint':
                        hint = unquote(v)
                else:
                    # positional (order, label)
                    v = arg.strip()
                    if v.startswith('"'):
                        label = unquote(v)
                    else:
                        order = int(v)
            name_ = localize(label, {}) if label else member.replace('_', ' ')
            options.append((value, name_, order, hint if hint is not None else f'({value})'))
        else:
            options.append((value, member.replace('_', ' '), value, None))
    options.sort(key=lambda o: o[2])
    return options


FIELD_TYPES = ['Textbox', 'Number', 'Password', 'Checkbox', 'Select', 'Path', 'FilePath', 'Tag',
               'Action', 'Url', 'Captcha', 'OAuth', 'Device', 'TagSelect', 'RootFolder',
               'QualityProfile', 'SeriesTag', 'KeyValueList']


def camel(name):
    return name[0].lower() + name[1:]


def parse_settings(cls, prefix='', fields=None):
    if fields is None:
        fields = []
    path = find_type('class', cls)
    src = text(path)
    m = re.search(r'class\s+' + re.escape(cls) + r'\b[^{]*\{', src)
    # class body: naive brace matching
    i = m.end()
    depth = 1
    while depth:
        if src[i] == '{':
            depth += 1
        elif src[i] == '}':
            depth -= 1
        i += 1
    body = src[m.end():i - 1]
    base = re.search(r'class\s+' + re.escape(cls) + r'\s*:\s*([\w<>]+)', src)
    lines = body.split('\n')
    attrs = []
    for raw in lines:
        line = raw.strip()
        if line.startswith('['):
            attrs.append(line)
            continue
        pm = re.match(r'public\s+(?:virtual\s+|override\s+)?([\w<>\[\]?,. ]+?)\s+(\w+)\s*\{\s*get;', line)
        if pm:
            ptype, pname = pm.group(1), pm.group(2)
            fd = [a for a in attrs if a.startswith('[FieldDefinition(')]
            tokens = {}
            for a in attrs:
                if a.startswith('[FieldToken('):
                    args = [unquote(x) for x in split_args(a[len('[FieldToken('):a.rindex(')')])]
                    tokens.setdefault(args[0].replace('TokenField.', ''), {}).setdefault(args[1], {})[args[2]] = args[3]
            attrs = []
            if not fd:
                continue
            a = fd[0]
            args = split_args(a[len('[FieldDefinition('):a.rindex(')')])
            f = {'order': int(args[0]), 'name': prefix + camel(pname), 'type': 'Textbox',
                 'advanced': False, 'privacy': 'Normal', 'hidden': None, 'ptype': ptype}
            for arg in args[1:]:
                k, v = [x.strip() for x in arg.split('=', 1)]
                if k in ('Label', 'HelpText', 'HelpTextWarning', 'HelpLink', 'Unit', 'Placeholder',
                         'Section', 'SelectOptionsProviderAction'):
                    f[k] = unquote(v)
                elif k == 'Type':
                    f['type'] = v.replace('FieldType.', '')
                elif k == 'Advanced':
                    f['advanced'] = v == 'true'
                elif k == 'Privacy':
                    f['privacy'] = v.replace('PrivacyLevel.', '')
                elif k == 'Hidden':
                    f['hidden'] = v.replace('HiddenType.', '')
                elif k == 'SelectOptions':
                    f['SelectOptions'] = re.match(r'typeof\((\w+)\)', v).group(1)
                else:
                    raise SystemExit(f'unknown arg {k} in {cls}')
            label_key = f.get('Label')
            for key, tf in (('Label', 'Label'), ('HelpText', 'HelpText'), ('HelpTextWarning', 'HelpTextWarning')):
                if f.get(key):
                    f[key] = localize(f[key], tokens.get(tf, {}).get(label_key, {}))
            if f['type'] not in FIELD_TYPES:
                raise SystemExit(f'unknown type {f["type"]}')
            if f.get('SelectOptions'):
                f['options'] = parse_enum(f['SelectOptions'])
            f['is_float'] = f['type'] == 'Number' and ptype in ('double', 'double?')
            fields.append(f)
            continue
        if line and not line.startswith('//'):
            attrs = []
    return fields


def provider_info(impl, rel):
    src = text(N + '/' + rel)
    m = re.search(r'class\s+' + impl + r'\s*:\s*(\w+)<(\w+)>', src)
    base, settings = m.group(1), m.group(2)
    nm = re.search(r'string Name\s*=>\s*"([^"]+)"', src)
    if nm:
        name = nm.group(1)
    else:
        name = localize(re.search(r'string Name\s*=>\s*_localizationService\.GetLocalizedString\("(\w+)"\)', src).group(1), {})
    lm = re.search(r'string Link\s*=>\s*"([^"]+)"', src)
    link = lm.group(1) if lm else None
    overrides = set(re.findall(r'override\s+void\s+On(\w+)\s*\(', src))
    if base != 'NotificationBase':
        bpath = find_type('class', base)
        overrides |= set(re.findall(r'override\s+void\s+On(\w+)\s*\(', text(bpath)))
    supports = [e for e in EVENTS if e in overrides]
    message = None
    mm = re.search(r'override ProviderMessage Message => new ProviderMessage\(_localizationService\.GetLocalizedString\("(\w+)"(?:, new Dictionary<string, object> \{ \{ "(\w+)", "(\w+)" \} \})?\), ProviderMessageType\.(\w+)\)', src)
    if mm:
        toks = {mm.group(2): mm.group(3)} if mm.group(2) else {}
        message = (localize(mm.group(1), toks), mm.group(4))
    return name, link, settings, supports, message


def rs(s):
    if s is None:
        return 'None'
    return 'Some(' + json.dumps(s, ensure_ascii=False) + ')'


def snake(name):
    return re.sub(r'(?<!^)(?=[A-Z])', '_', name).upper()


out = []
out.append('// @generated from upstream `Notifications/**/*Settings.cs` `[FieldDefinition]`\n'
           '// attributes, provider classes and `Localization/Core/en.json` (English).\n'
           '// Regenerate with `scripts/gen_schema.py` (see the crate README); do not\n'
           '// edit by hand.\n')
out.append('use super::{FieldDef, FieldType, ImplementationDef, OptionDef, PrivacyLevel};\nuse crate::NotificationEvent;\n')
for impl, rel in PROVIDERS:
    name, link, settings, supports, message = provider_info(impl, rel)
    fields = parse_settings(settings)
    fields.sort(key=lambda f: f['order'])
    c = snake(impl)
    for f in fields:
        if f.get('options'):
            opts = ', '.join(
                f'OptionDef {{ value: {v}, name: {json.dumps(n, ensure_ascii=False)}, order: {o}, hint: {rs(h)} }}'
                for v, n, o, h in f['options'])
            f['opts_const'] = f'{c}_{snake(f["name"][0].upper() + f["name"][1:]).replace(".", "_")}_OPTIONS'
            out.append(f'const {f["opts_const"]}: &[OptionDef] = &[{opts}];')
    out.append(f'const {c}_FIELDS: &[FieldDef] = &[')
    for f in fields:
        out.append('    FieldDef {')
        out.append(f'        order: {f["order"]},')
        out.append(f'        name: {json.dumps(f["name"])},')
        out.append(f'        label: {rs(f.get("Label"))},')
        out.append(f'        unit: {rs(f.get("Unit"))},')
        out.append(f'        help_text: {rs(f.get("HelpText"))},')
        out.append(f'        help_text_warning: {rs(f.get("HelpTextWarning"))},')
        out.append(f'        help_link: {rs(f.get("HelpLink"))},')
        out.append(f'        field_type: FieldType::{f["type"]},')
        out.append(f'        advanced: {"true" if f["advanced"] else "false"},')
        out.append(f'        privacy: PrivacyLevel::{f["privacy"]},')
        out.append(f'        section: {rs(f.get("Section"))},')
        out.append(f'        placeholder: {rs(f.get("Placeholder"))},')
        hidden = None if f['hidden'] in (None, 'Visible') else f['hidden'][0].lower() + f['hidden'][1:]
        out.append(f'        hidden: {rs(hidden)},')
        out.append(f'        is_float: {"true" if f["is_float"] else "false"},')
        out.append(f'        select_options: {f["opts_const"] if f.get("opts_const") else "&[]"},')
        out.append(f'        select_options_provider_action: {rs(f.get("SelectOptionsProviderAction"))},')
        out.append('    },')
    out.append('];')
    sup = ', '.join('NotificationEvent::' + e for e in supports)
    out.append(f'pub(super) const {c}: ImplementationDef = ImplementationDef {{')
    out.append(f'    implementation: {json.dumps(impl)},')
    out.append(f'    name: {json.dumps(name)},')
    out.append(f'    config_contract: {json.dumps(settings)},')
    out.append(f'    link: {rs(link)},')
    msg = 'None' if message is None else f'Some(({json.dumps(message[0], ensure_ascii=False)}, {json.dumps(message[1][0].lower() + message[1][1:])}))'
    out.append(f'    message: {msg},')
    out.append(f'    events: &[{sup}],')
    out.append(f'    fields: {c}_FIELDS,')
    out.append('};\n')

open(OUT, 'w').write('\n'.join(out) + '\n')
print('ok', len(PROVIDERS))
