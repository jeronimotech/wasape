"""Fetch the public WhatsApp Web bundle into a temporary directory and return
selected module sources as text.

Nothing is executed: scripts are read as text and deleted when the call
returns. Callers keep only the data they extract (see tokens.py, protos.py).
Stdlib only.
"""

from __future__ import annotations

import pathlib
import re
import sys
import tempfile
import time
import urllib.request
from dataclasses import dataclass
from typing import Callable, Collection

BASE_URL = "https://web.whatsapp.com/"
HEADERS = {
    "User-Agent": (
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 "
        "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
    ),
    "Accept": "text/html,application/xhtml+xml",
    "Accept-Language": "en-US,en;q=0.9",
    "Sec-Fetch-Mode": "navigate",
    "Sec-Fetch-Dest": "document",
    "Sec-Fetch-Site": "none",
    "Upgrade-Insecure-Requests": "1",
}
SCRIPT_RE = re.compile(r'src="(https://static\.whatsapp\.net/rsrc\.php/[^"]+\.js)"')
REVISION_RE = re.compile(r'"client_revision":(\d+)')
MODULE_RE = re.compile(r'__d\("([A-Za-z0-9_.$]+)"')
ATTEMPTS = 10
RETRY_SECONDS = 20


@dataclass
class Bundle:
    client_revision: int | None
    modules: dict[str, str]


def _fetch(url: str) -> bytes:
    req = urllib.request.Request(url, headers=HEADERS)
    with urllib.request.urlopen(req, timeout=60) as resp:
        return resp.read()


def fetch_modules(want: Callable[[str], bool], expected: Collection[str] = ()) -> Bundle:
    """Returns the source text of every module whose name satisfies `want`.

    Some responses reference only part of the scripts. If a module in
    `expected` is missing, the page is fetched again; if it never shows up,
    this exits instead of returning a partial bundle.
    """
    missing: list[str] = []
    for attempt in range(1, ATTEMPTS + 1):
        if attempt > 1:
            time.sleep(RETRY_SECONDS)
        bundle = _fetch_once(want)
        missing = sorted(set(expected) - set(bundle.modules))
        if not missing:
            return bundle
        print(f"attempt {attempt}/{ATTEMPTS}: page without {len(missing)} known modules", file=sys.stderr)
    raise SystemExit(f"modules missing in {ATTEMPTS} attempts, removed or renamed: {', '.join(missing)}")


def _fetch_once(want: Callable[[str], bool]) -> Bundle:
    html = _fetch(BASE_URL).decode("utf-8", "replace")
    rev = REVISION_RE.search(html)
    scripts = sorted(set(SCRIPT_RE.findall(html)))
    if not scripts:
        raise SystemExit("no scripts found in the page; the page layout changed")

    modules: dict[str, str] = {}
    with tempfile.TemporaryDirectory(prefix="wa-web-") as tmp:
        for i, url in enumerate(scripts):
            path = pathlib.Path(tmp) / f"{i}.js"
            path.write_bytes(_fetch(url))
            text = path.read_text("utf-8", "replace")
            starts = [(m.start(), m.group(1)) for m in MODULE_RE.finditer(text)]
            for k, (start, name) in enumerate(starts):
                if name in modules or not want(name):
                    continue
                end = starts[k + 1][0] if k + 1 < len(starts) else len(text)
                modules[name] = text[start:end]
    return Bundle(int(rev.group(1)) if rev else None, modules)
