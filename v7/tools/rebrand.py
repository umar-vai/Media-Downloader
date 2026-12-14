"""Rebrand the imported Mister Download Manager sources as Media Downloader (v7).

Run from the v7 folder: python tools/rebrand.py
It is idempotent: running it again changes nothing. LICENSE and ATTRIBUTION.md are never
touched, so the original author's copyright and credit stay as the GPL requires.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {"target", ".git", "fuzz"}
SKIP_FILES = {"LICENSE", "ATTRIBUTION.md", "rebrand.py", "NOTICE-v7.md"}
TEXT_EXT = {".rs", ".toml", ".tsv", ".json", ".js", ".mjs", ".html", ".css", ".ps1", ".sh",
            ".py", ".md", ".yml", ".yaml", ".iss", ".nsi", ".txt", ".svg", ".desktop", ".xml",
            ".plist", ".rc", ".manifest", ".in"}

OUR_REPO = "umar-vai/Media-Downloader"
OUR_SITE = f"https://github.com/{OUR_REPO}"

# Order matters: longer, more specific forms first.
PLAIN = [
    ("anefzaoui/misterdownloadmanager", OUR_REPO),
    ("https://crash.misterdownloadmanager.com/v1/report", ""),
    ("https://misterdownloadmanager.com", OUR_SITE),
    ("integration@misterdownloadmanager.com", "media-downloader@umar-vai.github.io"),
    ("misterdownloadmanager.com", "github.com/" + OUR_REPO),
    ("Mister Download Manager", "Media Downloader"),
    ("MisterDownloadManager", "MediaDownloader"),
    ("mister-download-manager", "media-downloader"),
    ("misterdownloadmanager", "mediadownloader"),
]

KEEP = "md7-keep"
WORD_MDM = re.compile(r"\bMDM\b")

# Rust string literals: raw strings r#"..."#, normal "..." with escapes. Char literals holding a
# quote ('"' and '\"') are matched first so they don't open a string.
RUST_TOKEN = re.compile(
    r"""'\\?"'"""                       # char literal of a double quote
    r"""|b?r(?P<h>#*)".*?"(?P=h)"""     # raw string
    r"""|b?"(?:\\.|[^"\\])*\"""",        # normal string
    re.S,
)


def replace_mdm_in_rust_strings(text: str) -> str:
    def sub(m: re.Match[str]) -> str:
        return WORD_MDM.sub("Media Downloader", m.group(0))

    return RUST_TOKEN.sub(sub, text)


def main() -> int:
    changed = 0
    for path in ROOT.rglob("*"):
        if not path.is_file() or path.name in SKIP_FILES:
            continue
        if any(part in SKIP_DIRS for part in path.relative_to(ROOT).parts):
            continue
        if path.suffix.lower() not in TEXT_EXT and path.name not in {"Cargo.lock"}:
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        lines = text.splitlines(keepends=True)
        for k, line in enumerate(lines):
            # The upstream credit (About, NOTICE) names the original project on purpose.
            if KEEP in line or "Based on Mister Download Manager" in line:
                continue
            for old, rep in PLAIN:
                line = line.replace(old, rep)
            lines[k] = line
        new = "".join(lines)
        if path.suffix == ".tsv":
            new = WORD_MDM.sub("Media Downloader", new)
        elif path.suffix == ".rs":
            new = replace_mdm_in_rust_strings(new)
        if new != text:
            path.write_text(new, encoding="utf-8", newline="")
            changed += 1
    # Files whose names carry the old brand.
    renamed = 0
    for path in sorted(ROOT.rglob("*"), key=lambda p: len(p.parts), reverse=True):
        if any(part in SKIP_DIRS for part in path.relative_to(ROOT).parts):
            continue
        name = path.name
        new_name = name
        for old, rep in PLAIN[5:]:
            new_name = new_name.replace(old, rep)
        if new_name != name:
            path.rename(path.with_name(new_name))
            renamed += 1
    print(f"rebrand: {changed} files edited, {renamed} renamed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
