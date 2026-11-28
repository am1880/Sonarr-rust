"""Fake Newznab/Torznab indexer for populating upstream. Port from argv[1]."""
import hashlib
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs

PORT = int(sys.argv[1])
CAPS = """<?xml version="1.0" encoding="UTF-8"?>
<caps><server version="1.0" title="fake"/><limits max="100" default="100"/>
<searching><search available="yes" supportedParams="q"/><tv-search available="yes" supportedParams="q,season,ep,tvdbid,rid"/>
<movie-search available="no"/></searching>
<categories><category id="5000" name="TV"><subcat id="5030" name="SD"/><subcat id="5040" name="HD"/><subcat id="5070" name="Anime"/></category></categories></caps>"""

RELEASES = [
    "Breaking.Bad.S01E02.720p.HDTV.x264-CTU",
    "Breaking.Bad.S01E03.1080p.WEB-DL.DD5.1.H.264-NTb",
    "Breaking.Bad.S01E04.720p.BluRay.x264-DEMAND",
    "Breaking.Bad.S01.1080p.BluRay.x264-ROVERS",
    "Breaking.Bad.S02E01.HDTV.XviD-FQM",
]


def b(x):
    if isinstance(x, int):
        return b"i%de" % x
    if isinstance(x, bytes):
        return b"%d:%s" % (len(x), x)
    if isinstance(x, str):
        return b(x.encode())
    if isinstance(x, list):
        return b"l" + b"".join(b(i) for i in x) + b"e"
    if isinstance(x, dict):
        return b"d" + b"".join(b(k) + b(v) for k, v in sorted(x.items())) + b"e"


def torrent(name):
    info = {"length": 1000, "name": name + ".mkv", "piece length": 16384, "pieces": hashlib.sha1(name.encode()).digest()}
    return b({"announce": "udp://tracker.example:80", "info": info})


def nzb(name):
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
<file poster="a@b.c" date="1600000000" subject="&quot;{name}.mkv&quot; yEnc (1/1)">
<groups><group>alt.binaries.test</group></groups>
<segments><segment bytes="1000" number="1">abc@def</segment></segments></file></nzb>""".encode()


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, body, ct):
        self.send_response(200)
        self.send_header("Content-Type", ct)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n)
        with open(sys.argv[2] if len(sys.argv) > 2 else "/dev/null", "ab") as f:
            f.write(self.path.encode() + b" " + body + b"\n")
        self.send(b"{}", "application/json")

    do_PUT = do_POST

    def do_GET(self):
        u = urlparse(self.path)
        if u.path == "/list.json":
            return self.send(b'[{"tvdbId": 75760, "title": "How I Met Your Mother"}]', "application/json")
        q = parse_qs(u.query)
        torz = u.path.startswith("/torznab")
        if u.path.endswith("/get"):
            name = q.get("id", ["x"])[0]
            if torz:
                return self.send(torrent(name), "application/x-bittorrent")
            return self.send(nzb(name), "application/x-nzb")
        t = q.get("t", ["search"])[0]
        if t == "caps":
            return self.send(CAPS.encode(), "application/xml")
        base = f"http://127.0.0.1:{PORT}{'/torznab' if torz else '/newznab'}"
        items = []
        for i, r in enumerate(RELEASES):
            size = 1500000000 + i * 1000
            link = f"{base}/api/get?id={r}"
            attrs = f'<newznab:attr name="size" value="{size}"/><newznab:attr name="tvdbid" value="81189"/>'
            enc = "application/x-bittorrent" if torz else "application/x-nzb"
            if torz:
                attrs = (f'<torznab:attr name="seeders" value="{10+i}"/><torznab:attr name="peers" value="{20+i}"/>'
                         f'<torznab:attr name="size" value="{size}"/><torznab:attr name="tvdbid" value="81189"/>')
            items.append(f"""<item><title>{r}</title><guid isPermaLink="true">{base}/details/{i}</guid>
<link>{link}</link><comments>{base}/details/{i}</comments>
<pubDate>Mon, 0{i+1} Jun 2026 10:00:00 +0000</pubDate><category>5040</category><size>{size}</size>
<enclosure url="{link.replace('&', '&amp;')}" length="{size}" type="{enc}"/>{attrs}</item>""")
        body = f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/" xmlns:torznab="http://torznab.com/schemas/2015/feed">
<channel><title>fake</title>{''.join(items)}</channel></rss>"""
        self.send(body.encode(), "application/rss+xml")


ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()
