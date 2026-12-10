"""Per-site download rules: send links from a host to a folder and/or a fixed quality.

Rules are typed one per line in Settings, for example::

    example.com => D:\\Videos\\Example | 1080p
    youtube.com => D:\\Music
    other.com | 480p
"""

from __future__ import annotations

import os
import re
from dataclasses import dataclass
from pathlib import Path
from urllib.parse import urlsplit

QUALITIES = {"Best available", "1080p", "720p", "480p", "360p"}


@dataclass(frozen=True)
class Rule:
    host: str
    folder: str = ""
    quality: str = ""


def parse_rules(text: str) -> list[Rule]:
    rules: list[Rule] = []
    for raw in str(text or "").splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        folder, quality = "", ""
        if "|" in line:
            line, _, tail = line.rpartition("|")
            quality = tail.strip()
            if quality.lower() == "best":
                quality = "Best available"
            if quality not in QUALITIES:
                match = next((q for q in QUALITIES if q.lower() == quality.lower()), "")
                quality = match
        if "=>" in line:
            host_part, _, folder = line.partition("=>")
        else:
            host_part = line
        host = host_part.strip().lower()
        host = re.sub(r"^https?://", "", host).split("/")[0].removeprefix("www.")
        if not host:
            continue
        rules.append(Rule(host=host, folder=folder.strip().strip('"'), quality=quality))
    return rules


def _host(url: str) -> str:
    try:
        return (urlsplit(url).hostname or "").lower().removeprefix("www.")
    except ValueError:
        return ""


def match_rule(url: str, rules: list[Rule]) -> Rule | None:
    host = _host(url)
    if not host:
        return None
    best: Rule | None = None
    for rule in rules:
        if host == rule.host or host.endswith("." + rule.host):
            if best is None or len(rule.host) > len(best.host):
                best = rule
    return best


def missing_drive(folder: str | Path) -> str:
    """The drive (``H:``) or network share a folder lives on when it is not there, else ``""``."""
    anchor = Path(folder).expanduser().anchor
    if not anchor.rstrip("\\/") or os.path.isdir(anchor):
        return ""
    return anchor.rstrip("\\/")


def available_folder(folder: Path, fallback: Path) -> tuple[Path, str]:
    """``(folder, "")``, or ``(fallback, note)`` while the folder's drive is not there.

    The saved setting is left alone, so the folder is used again when the drive is back.
    """
    drive = missing_drive(folder)
    if not drive:
        return folder, ""
    return fallback, f"{drive} not found - using Downloads"


def resolve_target(
    url: str,
    *,
    rules: list[Rule],
    default_dir: Path,
    default_quality: str,
    organize_by_site: bool = False,
    platform: str = "",
) -> tuple[Path, str]:
    """Return ``(download_dir, video_quality)`` for a link after applying rules."""
    rule = match_rule(url, rules)
    folder = default_dir
    quality = default_quality
    if rule is not None:
        if rule.folder:
            folder = Path(rule.folder).expanduser()
        if rule.quality:
            quality = rule.quality
        return folder, quality
    if organize_by_site:
        label = re.sub(r'[<>:"/\\|?*\x00-\x1f]+', "_", platform or _host(url)).strip(" ._")
        if label:
            folder = default_dir / label
    return folder, quality


# ----------------------------------------------------------------- quiet "Download complete"
def parse_sites(text: str) -> list[str]:
    """Websites typed as ``a.com, b.com`` (or one per line), cleaned and without repeats."""
    sites: list[str] = []
    for part in re.split(r"[,;\s]+", str(text or "")):
        host = re.sub(r"^https?://", "", part.strip().lower()).split("/")[0].removeprefix("www.")
        if host and host not in sites:
            sites.append(host)
    return sites


def site_listed(host: str, text: str) -> bool:
    """True when ``host`` (or a site it is part of, e.g. m.youtube.com in youtube.com) is listed."""
    host = str(host or "").lower().split(":")[0].removeprefix("www.")
    if not host:
        return False
    return any(host == site or host.endswith("." + site) for site in parse_sites(text))


def set_site(text: str, host: str, listed: bool) -> str:
    """The list with ``host`` added (``listed``) or removed, as ``a.com, b.com``."""
    host = str(host or "").lower().split(":")[0].removeprefix("www.")
    sites = parse_sites(text)
    if listed:
        if host and not site_listed(host, text):
            sites.append(host)
    else:
        sites = [s for s in sites if not (host == s or host.endswith("." + s))]
    return ", ".join(sites)
