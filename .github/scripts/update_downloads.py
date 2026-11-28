#!/usr/bin/env python3
"""Writes the image's total download count into README.md.

GitHub has no API for a container image's download count; the number is
only on the package's web page, and only a public package's page can be
read without signing in. While the package is private (or the page changes
shape) this does nothing and exits successfully.
"""
import re
import sys
import urllib.request

PAGE = "https://github.com/am1880/Sonarr-rust/pkgs/container/sonarr-rust"
START, END = "<!-- downloads:start -->", "<!-- downloads:end -->"


def main() -> int:
    try:
        request = urllib.request.Request(PAGE, headers={"User-Agent": "Mozilla/5.0"})
        with urllib.request.urlopen(request, timeout=30) as response:
            html = response.read().decode("utf-8", "replace")
    except Exception as error:  # private package, or GitHub unreachable
        print(f"package page not readable ({error}); leaving the README alone")
        return 0

    match = re.search(r"Total downloads</span>\s*<h3[^>]*title=\"([\d,]+)\"", html)
    if not match:
        print("no download count found on the package page; leaving the README alone")
        return 0
    count = int(match.group(1).replace(",", ""))

    with open("README.md", encoding="utf-8") as handle:
        readme = handle.read()
    badge = f"https://img.shields.io/badge/image_downloads-{count:,}-brightgreen"
    block = f"{START}\n[![Image downloads]({badge})]({PAGE})\n{END}"
    updated, replaced = re.subn(
        re.escape(START) + r".*?" + re.escape(END), block, readme, flags=re.S
    )
    if not replaced:
        print("README has no downloads markers")
        return 1
    if updated != readme:
        with open("README.md", "w", encoding="utf-8") as handle:
            handle.write(updated)
        print(f"README updated: {count:,} downloads")
    return 0


if __name__ == "__main__":
    sys.exit(main())
