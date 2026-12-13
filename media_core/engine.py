from __future__ import annotations

import copy
import hashlib
import logging
import os
import re
import shutil
import threading
import time
import weakref
from pathlib import Path
from typing import Any, Callable
from urllib.parse import urljoin

import yt_dlp
from imageio_ffmpeg import get_ffmpeg_exe
from yt_dlp.networking import Request
from yt_dlp.utils import parse_m3u8_attributes

from . import options as engine_options
from . import throttle
from .browser_resolver import resolve_with_installed_browser
from .png_disguise import strip_png_disguise
from .sources import (
    browser_session_attempts,
    detect_platform,
    extraction_attempts,
    is_pornhub_url,
    platform_name,
    video_format_selector,
)


StatusCallback = Callable[[str], None]
ProgressCallback = Callable[[float, str], None]
MetricsCallback = Callable[[dict[str, Any]], None]


_WORKSPACES: weakref.WeakValueDictionary[Path, threading.Lock] = weakref.WeakValueDictionary()
_OUTPUT_LOCK = threading.Lock()
_LOG = logging.getLogger(__name__)


class Cancelled(RuntimeError):
    pass


def _check_cancel(cancel_event: threading.Event) -> None:
    if cancel_event.is_set():
        raise Cancelled("Operation cancelled.")


_PLACEHOLDER_TITLES = {
    "untitled", "untitled video", "no title", "video", "media", "browser media", "media download",
    "download", "watch", "player", "embed", "index", "master", "playlist", "stream", "videoplayback",
}


def is_placeholder_title(value: Any) -> bool:
    """A name that says nothing about the video ("Untitled", "Video", "master"...).

    Different videos get the same placeholder when a site hides its title, so such a name
    must never be taken as proof that the video is already downloaded."""
    text = re.sub(r"[\s._-]+", " ", str(value or "")).strip().lower()
    text = re.sub(r"\s*\(\d+\)$", "", text)
    return not text or text in _PLACEHOLDER_TITLES


# yt-dlp adds "-movflags +faststart" to every ffmpeg output. That moves the index to the front
# by rewriting the whole file a second time, which doubles the time a large video spends in
# "Merging" (players on this PC do not need it). A later -movflags wins, so turn it off.
_NO_FASTSTART = ["-movflags", "-faststart"]


class _StreamPlanPP(yt_dlp.postprocessor.PostProcessor):
    """Runs right before the download starts, once yt-dlp has chosen the formats, and tells
    the progress code how many streams (video + audio) will arrive and how big each is."""

    def __init__(self, on_plan: Callable[[dict[str, Any]], None]) -> None:
        super().__init__(None)
        self._on_plan = on_plan

    def run(self, info: dict[str, Any]) -> tuple[list[str], dict[str, Any]]:
        try:
            self._on_plan(info)
        except Cancelled:
            raise
        except Exception:
            pass
        return [], info


class _MetadataPP(yt_dlp.postprocessor.FFmpegMetadataPP):
    """Embeds metadata, but skips the extra full-file rewrite for a merged video: the merge
    step already wrote the same tags (see ``_merge_metadata_args``)."""

    merge_tagged = False
    # Files the HLS "MPEG-TS in MP4" fix-up already rewrote with the same tags.
    fixed_files: set[str] = set()

    def run(self, info: dict[str, Any]) -> tuple[list[str], dict[str, Any]]:
        if not info.get("chapters"):
            if self.merge_tagged and info.get("requested_formats"):
                return [], info
            if os.path.normcase(str(info.get("filepath") or "")) in self.fixed_files:
                return [], info
        return super().run(info)


def _file_identity(path: str) -> tuple[int, int, int] | None:
    """Changes when a file is replaced by a rewritten copy (yt-dlp's fix-ups use os.replace)."""
    try:
        st = os.stat(path)
    except (OSError, ValueError):
        return None
    return (st.st_ino, st.st_mtime_ns, st.st_size)


def _merge_metadata_args(info: dict[str, Any], fallback_title: str) -> list[str]:
    title = str(info.get("title") or "")
    if is_placeholder_title(title):
        title = fallback_title
    values = {
        "title": title,
        "artist": info.get("artist") or info.get("creator") or info.get("uploader") or info.get("channel"),
        "date": info.get("upload_date"),
        "comment": info.get("webpage_url"),
        "purl": info.get("webpage_url"),
    }
    args: list[str] = []
    for key, value in values.items():
        text = str(value or "").replace("\0", "").strip()
        if text:
            args += ["-metadata", f"{key}={text[:500]}"]
    return args


def safe_filename(value: str, fallback: str = "media_download") -> str:
    text = str(value or "").strip()
    text = re.sub(r"\.(mp3|m4a|mp4|webm|mkv|mov|wav|flac|opus|ogg)$", "", text, flags=re.I)
    text = re.sub(r'[<>:"/\\|?*\x00-\x1f]+', "_", text)
    text = re.sub(r"\s+", " ", text).strip(" ._")
    return (text[:150] or fallback).strip()


def _public_summary(url: str, info: dict[str, Any]) -> dict[str, Any]:
    formats = [item for item in (info.get("formats") or []) if isinstance(item, dict)]
    heights = sorted(
        {
            int(item.get("height") or 0)
            for item in formats
            if str(item.get("vcodec") or "") != "none" and int(item.get("height") or 0) > 0
        }
    )
    qualities = [f"{value}p" for value in heights]
    if "Best available" not in qualities:
        qualities.append("Best available")

    return {
        "url": url,
        "title": str(info.get("title") or info.get("description") or "Media"),
        "creator": str(info.get("channel") or info.get("uploader") or info.get("uploader_id") or ""),
        "duration": float(info.get("duration") or 0),
        "thumbnail": str(info.get("thumbnail") or ""),
        "platform": platform_name(url),
        "qualities": qualities,
        "format_count": len(formats),
        "filename": safe_filename(str(info.get("title") or "media_download")),
    }


def extraction_failure_hint(errors: list[str]) -> str:
    """Explain common extraction failures without exposing raw URLs or session cookies."""
    joined = " ".join(errors).lower()
    if any(word in joined for word in ("widevine", "drm protected", "drm-protected", "encrypted media")):
        return "This media appears DRM-protected; protected streams cannot be downloaded."
    if any(word in joined for word in ("429", "too many requests", "rate limit", "rate-limit")):
        return "The website is rate-limiting requests. Reduce simultaneous downloads and retry later."
    if any(word in joined for word in ("403", "401", "sign in", "login required", "cookies", "unauthorized", "forbidden")):
        return "The website may require an authorized browser session or is denying access."
    if any(word in joined for word in ("404", "410 gone", "video unavailable", "video has been removed")):
        return "The original video URL may be expired, removed, or unavailable."
    if any(word in joined for word in ("timed out", "timeout", "ssl", "tls", "connection reset", "connection aborted")):
        return "A connection or TLS failure prevented extraction. Check connectivity and retry."
    if any(word in joined for word in ("unsupported url", "no video formats", "no playable", "did not observe")):
        return "The player did not expose a supported media stream. Try a direct, public media URL."
    return "No supported media stream was detected. The page may require an interactive player."


_REPORT_HEADERS = {"referer": "Referer", "origin": "Origin", "user-agent": "User-Agent", "cookie": "Cookie"}


def info_from_browser_report(page_url: str, report: dict[str, Any]) -> dict[str, Any]:
    """Build an info dict from the streams the browser extension saw the page's player load."""
    streams: list[dict[str, Any]] = []
    formats: list[dict[str, Any]] = []
    for raw in list(report.get("streams") or [])[:12]:
        if not isinstance(raw, dict):
            continue
        stream_url = str(raw.get("url") or "")
        if not stream_url.startswith(("http://", "https://")) or raw.get("drm"):
            continue
        headers: dict[str, str] = {}
        for key, value in dict(raw.get("headers") or {}).items():
            name = _REPORT_HEADERS.get(str(key).strip().lower())
            text = str(value or "").strip()
            if name and text and len(text) <= 8192 and not any(ch in text for ch in "\r\n"):
                headers[name] = text
        referer = str(raw.get("referer") or "")
        if referer.startswith(("http://", "https://")):
            headers.setdefault("Referer", referer)
        kind = str(raw.get("kind") or "file")
        streams.append({"url": stream_url, "kind": kind, "master": bool(raw.get("master")), "http_headers": headers})
        lower = stream_url.lower().split("?", 1)[0]
        ext = lower.rsplit(".", 1)[-1] if "." in lower.rsplit("/", 1)[-1] else "mp4"
        formats.append(
            {
                "format_id": f"browser-{len(formats) + 1}",
                "url": stream_url,
                "ext": "mp4" if kind in {"hls", "dash"} else (ext if 1 <= len(ext) <= 5 else "mp4"),
                "protocol": {"hls": "m3u8_native", "dash": "http_dash_segments"}.get(kind, "https"),
                "http_headers": headers,
            }
        )
    title = " ".join(str(report.get("title") or "").split())[:180] or "Browser media"
    return {
        "id": f"browser-{abs(hash(page_url))}",
        "display_id": f"browser-{abs(hash(page_url))}",
        "title": title,
        "webpage_url": page_url,
        "original_url": page_url,
        "extractor": "BrowserExtension",
        "extractor_key": "BrowserExtension",
        "formats": formats,
        "_browser_streams": streams,
    }


def expand_browser_capture(
    page_url: str,
    info: dict[str, Any],
    *,
    cancel_event: threading.Event,
    on_status: StatusCallback | None = None,
) -> dict[str, Any]:
    """Turn a stream captured by the hidden browser into real formats.

    A captured HLS master playlist is read with yt-dlp (using the exact Referer/Origin/cookies
    the player used), which lists every quality (1080p, 720p, ...) and the separate audio
    track, so the chosen quality is downloaded with its sound."""
    streams = [item for item in (info.get("_browser_streams") or []) if isinstance(item, dict)]
    for stream in streams:
        if stream.get("kind") not in {"hls", "dash"} or stream.get("drm"):
            continue
        _check_cancel(cancel_event)
        if on_status:
            on_status("Reading stream qualities")
        headers = {str(k): str(v) for k, v in dict(stream.get("http_headers") or {}).items() if v}
        try:
            with yt_dlp.YoutubeDL(
                engine_options.apply_request_options({
                    "quiet": True,
                    "no_warnings": True,
                    "skip_download": True,
                    "noplaylist": True,
                    "cachedir": engine_options.cache_dir(),
                    "socket_timeout": 15,
                    "retries": 1,
                    "http_headers": headers,
                })
            ) as ydl:
                expanded = ydl.extract_info(str(stream.get("url")), download=False, force_generic_extractor=True) or {}
        except Exception:
            continue
        if not expanded.get("formats"):
            continue
        expanded["title"] = str(info.get("title") or expanded.get("title") or "Browser media")
        expanded["webpage_url"] = page_url
        expanded["original_url"] = page_url
        return expanded
    return info


def analyze_url(
    url: str,
    *,
    cancel_event: threading.Event,
    on_status: StatusCallback | None = None,
) -> tuple[dict[str, Any], dict[str, Any]]:
    if not detect_platform(url):
        raise ValueError("Please provide a valid http:// or https:// media URL.")

    attempts = extraction_attempts(url)
    quick = engine_options.quick_analysis()
    if quick:
        # The extension is waiting on a menu: the first transports are the ones that work.
        attempts = attempts[:3]
    errors: list[str] = []
    info: dict[str, Any] = {}

    for index, (attempt_url, network_options) in enumerate(attempts, start=1):
        _check_cancel(cancel_event)
        if on_status:
            on_status(f"Connection {index}/{len(attempts)}")

        options = dict(network_options or {})
        force_generic = bool(options.pop("_force_generic_extractor", False))
        try:
            with yt_dlp.YoutubeDL(
                engine_options.apply_request_options({
                    "quiet": True,
                    "no_warnings": True,
                    "skip_download": True,
                    "noplaylist": True,
                    "cachedir": engine_options.cache_dir(),
                    "socket_timeout": 12,
                    "retries": 0,
                    "fragment_retries": 0,
                    **options,
                })
            ) as ydl:
                info = ydl.extract_info(
                    attempt_url,
                    download=False,
                    force_generic_extractor=force_generic,
                ) or {}
            if info:
                break
        except Exception as exc:
            errors.append(f"Attempt {index}: {str(exc).strip()}")

    if not info and not quick:
        session_attempts = browser_session_attempts(url)
        for index, (attempt_url, session_options) in enumerate(session_attempts, start=1):
            _check_cancel(cancel_event)
            if on_status:
                on_status(f"Trying browser session {index}/{len(session_attempts)}")
            options = dict(session_options or {})
            force_generic = bool(options.pop("_force_generic_extractor", False))
            try:
                with yt_dlp.YoutubeDL(
                    engine_options.apply_request_options({
                        "quiet": True,
                        "no_warnings": True,
                        "skip_download": True,
                        "noplaylist": True,
                        "cachedir": engine_options.cache_dir(),
                        "socket_timeout": 18,
                        "retries": 1,
                        "fragment_retries": 1,
                        **options,
                    })
                ) as ydl:
                    info = ydl.extract_info(
                        attempt_url,
                        download=False,
                        force_generic_extractor=force_generic,
                    ) or {}
                if info:
                    break
            except Exception as exc:
                errors.append(f"Browser session {index}: {str(exc).strip()}")

    if not info:
        bridge = engine_options.browser_bridge()
        if callable(bridge):
            _check_cancel(cancel_event)
            if on_status:
                on_status("Opening the page in your browser to find the stream")
            try:
                report = bridge(url, cancel_event)
                if report and report.get("streams"):
                    info = info_from_browser_report(url, report)
                    info = expand_browser_capture(url, info, cancel_event=cancel_event, on_status=on_status)
                elif report is not None:
                    errors.append("Your browser: the player did not load a playable stream.")
            except Cancelled:
                raise
            except Exception as exc:
                errors.append(f"Your browser: {str(exc).strip()}")

    if not info and not quick:
        _check_cancel(cancel_event)
        if on_status:
            on_status("Trying installed-browser fallback")
        try:
            info = resolve_with_installed_browser(
                url,
                cancel_event=cancel_event,
                capture_seconds=25.0,
            )
            info = expand_browser_capture(url, info, cancel_event=cancel_event, on_status=on_status)
        except Cancelled:
            raise
        except Exception as exc:
            errors.append(f"Installed browser: {str(exc).strip()}")

    _check_cancel(cancel_event)
    if not info:
        if is_pornhub_url(url):
            raise RuntimeError(
                "Could not find a playable stream from this page. "
                + extraction_failure_hint(errors) + " "
                "Tried the site extractor, legacy HTTPS transport, installed-browser session cookies, "
                "and browser media capture. If the video plays in your normal browser, keep that browser "
                "profile available and Analyze again. DRM-protected streams are not supported."
            )
        raise RuntimeError(
            "Could not find a playable stream from this page. "
            + extraction_failure_hint(errors) + " "
            "Tried legacy HTTPS, the site/Generic extractor, installed-browser session cookies, "
            "and browser media capture. If the page plays only after selecting an episode/server or "
            "passing a browser challenge, open it once in Chrome/Edge and Analyze again. "
            "DRM-protected streams are not supported."
        )

    return _public_summary(url, info), info


def _files_with_stem(directory: Path, stem: str) -> list[Path]:
    """Files named ``<stem>.<ext>``. Compares names directly instead of using glob,
    because titles such as ``Song [Official] *Live*`` contain glob metacharacters
    and would never match (breaking duplicate detection and final-file lookup)."""
    found: list[Path] = []
    try:
        for path in directory.iterdir():
            if path.is_file() and path.stem == stem:
                found.append(path)
    except OSError:
        pass
    return found


def _available_name(directory: Path, requested: str, sidecars: tuple[str, ...] = ()) -> str:
    base = safe_filename(requested)
    candidate = base
    index = 2
    while (
        any(engine_options.is_final_media(path) for path in _files_with_stem(directory, candidate))
        or any((directory / (candidate + suffix)).exists() for suffix in sidecars)
    ):
        candidate = f"{base} ({index})"
        index += 1
    return candidate


def _format_size(value: float) -> str:
    size = float(value or 0)
    for unit in ("B", "KB", "MB", "GB"):
        if size < 1024 or unit == "GB":
            return f"{size:.0f} {unit}" if unit == "B" else f"{size:.1f} {unit}"
        size /= 1024
    return ""


def _format_eta(seconds: Any) -> str:
    try:
        total = max(0, int(seconds))
    except (TypeError, ValueError):
        return ""
    minutes, secs = divmod(total, 60)
    hours, minutes = divmod(minutes, 60)
    return f"{hours}:{minutes:02d}:{secs:02d}" if hours else f"{minutes}:{secs:02d}"


def _hls_manifest(item: dict[str, Any]) -> str:
    if item.get("protocol") in {"m3u8", "m3u8_native"}:
        return str(item.get("manifest_url") or "")
    return ""


def _hls_audio_renditions(ydl: yt_dlp.YoutubeDL, manifest: str, video: dict[str, Any]) -> set[str]:
    try:
        with ydl.urlopen(Request(manifest, headers=video.get("http_headers"))) as response:
            lines = response.read(1 << 20).decode("utf-8-sig", errors="replace").splitlines()
            base_url = response.url
    except yt_dlp.networking.exceptions.RequestError:
        return set()

    group = None
    renditions: list[dict[str, str]] = []
    variant = None
    for line in map(str.strip, lines):
        if line.startswith("#EXT-X-MEDIA:"):
            attrs = parse_m3u8_attributes(line)
            if attrs.get("TYPE") == "AUDIO" and attrs.get("URI"):
                renditions.append(attrs)
        elif line.startswith("#EXT-X-STREAM-INF:"):
            variant = parse_m3u8_attributes(line)
        elif line and not line.startswith("#") and variant is not None:
            if urljoin(base_url, line) == video.get("url"):
                group = variant.get("AUDIO")
            variant = None
    if group is None:
        return set()
    return {urljoin(base_url, item["URI"]) for item in renditions if item.get("GROUP-ID") == group}


def _match_hls_audio(ydl: yt_dlp.YoutubeDL) -> None:
    """Pair a selected HLS variant with the audio group declared by its master playlist."""
    selector = ydl.format_selector

    def select(context: dict[str, Any]):
        for selected in selector(context):
            pair = selected.get("requested_formats") or []
            if len(pair) != 2:
                yield selected
                continue
            video, audio = pair
            manifest = _hls_manifest(video)
            if not manifest:
                yield selected
                continue
            renditions = _hls_audio_renditions(ydl, manifest, video)
            if not renditions or audio.get("url") in renditions:
                yield selected
                continue
            compatible = [
                item for item in context["formats"]
                if item.get("vcodec") != "none" or item.get("url") in renditions
            ]
            yield from selector({**context, "formats": compatible})

    ydl.format_selector = select


def _clock_container(path: str) -> bytes:
    """Recognize HLS containers that carry a media timeline in the downloaded file."""
    try:
        with open(path, "rb") as media:
            header = media.read(377)
    except OSError:
        return b""
    if len(header) == 377 and header[::188] == b"GGG":
        return b"ts"
    if header[4:8] in {b"ftyp", b"styp"}:
        return b"mp4"
    return b""


def _download_from_analysis(
    *,
    url: str,
    cached_info: dict[str, Any],
    download_dir: Path,
    filename: str,
    mode: str,
    video_quality: str,
    audio_format: str,
    audio_quality: str,
    cancel_event: threading.Event,
    on_status: StatusCallback | None = None,
    on_progress: ProgressCallback | None = None,
    on_metrics: MetricsCallback | None = None,
    _safe_mode: int = 0,
) -> Path:
    download_dir = Path(download_dir).expanduser()
    download_dir.mkdir(parents=True, exist_ok=True)
    name = safe_filename(filename) if _safe_mode == 2 else "media"
    saved_files: list[Path] = []
    active_post_args: dict[str, list[str]] = {}
    active_paths: dict[str, str] = {}

    # Video+audio are downloaded as separate streams and then merged. A naive hook
    # reports each stream from 0-100% so the bar runs forward, snaps back and runs
    # again. Track every stream, weight it by its size and only ever move forward.
    stream_state: dict[str, dict[str, float]] = {}
    expected_streams = 1
    weights: dict[str, float] = {}
    if isinstance(cached_info, dict):
        requested = cached_info.get("requested_formats") or []
        if isinstance(requested, list) and len(requested) > 1:
            expected_streams = len(requested)
            for item in requested:
                if isinstance(item, dict):
                    weights[str(item.get("format_id") or "")] = float(
                        item.get("filesize") or item.get("filesize_approx") or 0
                    )
    best_progress = 0.0

    def on_plan(info: dict[str, Any]) -> None:
        # yt-dlp chose the formats: a video+audio download has two streams. Without this the
        # first finished stream looked like the whole file and the bar sat at 98.5%.
        nonlocal expected_streams
        requested = info.get("requested_formats") or []
        streams = requested or [info]
        # A format ID can refer to a different rendition after re-extraction.
        # Resume only when the stream URLs and format IDs still match.
        plan = "\0".join(f"{item.get('format_id')}\0{item.get('url')}" for item in streams)
        plan_id = hashlib.sha256(plan.encode("utf-8", "replace")).hexdigest()[:16]
        plan_dir = download_dir / plan_id
        active_paths.update(home=str(plan_dir), temp=str(plan_dir / "work"))
        if isinstance(requested, list) and len(requested) > 1:
            expected_streams = len(requested)
            weights.clear()
            for item in requested:
                if isinstance(item, dict):
                    weights[str(item.get("format_id") or "")] = float(
                        item.get("filesize") or item.get("filesize_approx") or 0
                    )

    plan_pp = _StreamPlanPP(on_plan)

    def overall_progress() -> float:
        nonlocal best_progress
        streams = list(stream_state.items())
        count = max(expected_streams, len(streams))
        weight_total = sum(weights.values()) if weights and all(weights.values()) else 0.0
        # The sound is a small part of the bytes but can take minutes, so no stream counts for
        # less than this: otherwise the bar said 98% with most of the audio still to come.
        shares = {key: max(size / weight_total, 0.12) for key, size in weights.items()} if weight_total else {}
        share_total = sum(shares.values())
        value = 0.0
        for key, state in streams:
            fraction = state["done"] if state.get("finished") else state["fraction"]
            weight = (shares.get(key, 0.0) / share_total) if share_total else 1.0 / count
            value += fraction * weight
        # leave headroom for the merge / conversion step
        value = min(value, 0.985)
        best_progress = max(best_progress, value)
        return best_progress

    def hook(data: dict[str, Any]) -> None:
        _check_cancel(cancel_event)
        status = data.get("status")
        info_dict = data.get("info_dict") or {}
        key = str(info_dict.get("format_id") or data.get("filename") or "stream")
        state = stream_state.setdefault(key, {"fraction": 0.0, "done": 1.0, "finished": 0.0})
        if status == "downloading":
            downloaded = int(data.get("downloaded_bytes") or 0)
            exact_total = int(data.get("total_bytes") or 0)
            total = exact_total or int(data.get("total_bytes_estimate") or 0)
            fragment_count = int(data.get("fragment_count") or 0)
            # HLS/DASH: yt-dlp's byte total is only a guess from the first fragments and can be
            # far too small, which pinned the bar at 98.5% after a few MB. The fragment count is
            # exact, so it drives the percentage whenever it is known.
            if fragment_count:
                fraction = float(data.get("fragment_index") or 0) / float(fragment_count)
            elif exact_total:
                fraction = downloaded / exact_total
            elif total:
                # A bare estimate never claims the stream is (almost) done.
                fraction = min(downloaded / total, 0.9)
            else:
                fraction = state["fraction"]
            state["fraction"] = max(state["fraction"], max(0.0, min(1.0, fraction)))
            speed = data.get("speed")
            eta = data.get("eta")
            bits: list[str] = []
            if speed:
                bits.append(f"{_format_size(float(speed))}/s")
            if total and downloaded:
                bits.append(f"{_format_size(downloaded)} of {_format_size(total)}")
            elif downloaded:
                bits.append(_format_size(downloaded))
            if eta is not None:
                bits.append(f"{_format_eta(eta)} left")
            state["downloaded"] = float(downloaded)
            state["total"] = float(total)
            state["estimated"] = 0.0 if exact_total else 1.0
            if on_metrics:
                # Video and audio arrive as separate streams: report the whole download, so
                # "downloaded of size" and the time left describe the file the user gets.
                done_all = sum(s["total"] if s.get("finished") and s.get("total") else s.get("downloaded", 0.0)
                               for s in stream_state.values())
                known_all = sum(s.get("total", 0.0) for s in stream_state.values())
                weight_all = sum(weights.values()) if weights and all(weights.values()) else 0.0
                total_all = max(known_all, weight_all)
                remaining = total_all - done_all
                if speed and total_all and remaining > 0:
                    eta_all: int | None = int(remaining / float(speed))
                else:
                    eta_all = int(eta) if eta is not None else None
                on_metrics(
                    {
                        "downloaded_bytes": int(done_all),
                        "total_bytes": int(total_all),
                        "speed_bps": float(speed or 0.0),
                        "eta_seconds": eta_all,
                        # The size is a guess until every unfinished stream reports an exact one.
                        "total_is_estimate": any(
                            s.get("estimated") and not s.get("finished") for s in stream_state.values()
                        ) or (not known_all and bool(weight_all)),
                    }
                )
            if on_progress:
                if len(stream_state) > 1 or expected_streams > 1:
                    index = list(stream_state).index(key) + 1
                    bits.insert(0, f"Part {index}/{max(expected_streams, len(stream_state))}")
                on_progress(overall_progress(), " • ".join(bits) or "Downloading")
        elif status == "finished":
            # Some sites hide each HLS segment behind a fake PNG image; ffmpeg then cannot merge
            # the streams at all. Clean the stream now, before yt-dlp merges it.
            finished_file = str(data.get("filename") or "")
            if finished_file:
                try:
                    if strip_png_disguise(finished_file) and on_status:
                        on_status("Removed fake image headers from the stream")
                except OSError:
                    pass
            state["fraction"] = 1.0
            state["finished"] = 1.0
            finished_bytes = float(data.get("total_bytes") or data.get("downloaded_bytes") or 0)
            if finished_bytes:
                state["total"] = state["downloaded"] = finished_bytes
            state["estimated"] = 0.0
            if on_progress:
                on_progress(overall_progress(), "Download finished")
            if on_status and len(stream_state) >= expected_streams:
                on_status("Finalizing file")

    def on_server_busy(seconds: int) -> None:
        if on_metrics:
            # Nothing is arriving: do not leave the old speed and time left on screen.
            done = sum(s.get("downloaded", 0.0) for s in stream_state.values())
            total = sum(s.get("total", 0.0) for s in stream_state.values())
            on_metrics({"downloaded_bytes": int(done), "total_bytes": int(total), "speed_bps": 0.0,
                        "eta_seconds": None, "total_is_estimate": True})
        if on_status:
            on_status(f"The website is limiting requests, continuing in {seconds} s")

    def post_hook(data: dict[str, Any]) -> None:
        _check_cancel(cancel_event)
        if data.get("postprocessor") == "FixupM3u8" and fixup_tags:
            # The fix-up writes the tags too (see "fixupm3u8+ffmpeg_o"); when it really rewrote
            # the file, the metadata step can skip its own full copy of the video.
            path = str((data.get("info_dict") or {}).get("filepath") or "")
            if data.get("status") == "started":
                fixup_before[path] = _file_identity(path)
            elif data.get("status") == "finished" and path:
                before = fixup_before.pop(path, None)
                after = _file_identity(path)
                if before is not None and after is not None and after != before:
                    fixed_files.add(os.path.normcase(path))
        if data.get("status") != "started":
            return
        if data.get("postprocessor") == "Merger":
            active_post_args.pop("merger+ffmpeg_i2", None)
            info = data.get("info_dict") or {}
            pair = info.get("requested_formats") or []
            files = info.get("__files_to_merge") or []
            if len(pair) == len(files) == 2:
                manifest = _hls_manifest(pair[0])
                if manifest and manifest == _hls_manifest(pair[1]):
                    container = _clock_container(files[0])
                    if container and container == _clock_container(files[1]):
                        # Keep inputs on the same HLS clock instead of starting both at zero.
                        active_post_args["merger+ffmpeg_i2"] = ["-isync", "0"]
        if on_status:
            names = {
                "Merger": "Merging video and audio",
                "FFmpegMerger": "Merging video and audio",
                "ExtractAudio": "Converting audio",
                "FFmpegExtractAudio": "Converting audio",
                "MoveFiles": "Saving file",
                "FixupM3u8": "Finishing video file",
            }
            on_status(names.get(str(data.get("postprocessor") or ""), "Processing file"))

    opts: dict[str, Any] = {
        "outtmpl": f"{name}.%(ext)s",
        "paths": {"home": str(download_dir), "temp": str(download_dir / "work")},
        "post_hooks": [lambda path: saved_files.append(Path(path))],
        "noplaylist": True,
        "quiet": True,
        "noprogress": True,
        "no_warnings": True,
        "cachedir": engine_options.cache_dir(),
        "socket_timeout": 30,
        # Reliability: patient retries with exponential back-off, resilient to flaky Wi-Fi and
        # antivirus briefly locking the .part file on Windows.
        "retries": 10,
        "fragment_retries": 15,
        "skip_unavailable_fragments": False,
        "extractor_retries": 3,
        "file_access_retries": 6,
        "retry_sleep_functions": {
            "http": lambda n: min(2 ** n, 20),
            "fragment": lambda n: min(1 + n, 10),
            "extractor": lambda n: min(2 ** n, 15),
            "file_access": lambda n: 0.5 * (n + 1),
        },
        # Speed: more parallel fragments (HLS/DASH) and a larger read buffer.
        "concurrent_fragment_downloads": 8,
        "buffersize": 1 << 18,
        "progress_hooks": [hook],
        "postprocessor_hooks": [post_hook],
        "overwrites": False,
        "continuedl": True,
        "ffmpeg_location": get_ffmpeg_exe(),
        "postprocessor_args": {"ffmpeg": list(_NO_FASTSTART)},
    }

    extra_opts, extra_processors = engine_options.download_extras(mode)
    opts.update(extra_opts)
    # Metadata: for a merged video the tags are written by the merge itself, which saves a
    # whole extra copy of the file. _MetadataPP still tags single files and chapter lists.
    metadata_pp: dict[str, Any] | None = None
    fixup_tags = False
    fixup_before: dict[str, tuple[int, int, int] | None] = {}
    fixed_files: set[str] = set()
    for processor in list(extra_processors):
        if processor.get("key") == "FFmpegMetadata":
            metadata_pp = processor
            extra_processors.remove(processor)
    if metadata_pp is not None and mode.lower() != "audio" and isinstance(cached_info, dict):
        tags = _merge_metadata_args(cached_info, str(filename or "")) if _safe_mode == 0 else []
        if tags:
            opts["postprocessor_args"]["merger+ffmpeg_o"] = [*tags, *_NO_FASTSTART]
            # A single HLS stream is copied once into a proper MP4 ("fix-up"): write the tags in
            # that same pass instead of copying the whole video again just for them.
            opts["postprocessor_args"]["fixupm3u8+ffmpeg_o"] = [*tags, *_NO_FASTSTART]
            fixup_tags = True

    def make_ydl(params: dict[str, Any]) -> yt_dlp.YoutubeDL:
        # Each attempt starts clean: streams left half-done (or "finished") by a failed attempt
        # must not count towards this one. The bar itself never moves backwards.
        nonlocal active_post_args, active_paths
        stream_state.clear()
        saved_files.clear()
        fixed_files.clear()
        fixup_before.clear()
        active_post_args = dict(opts["postprocessor_args"])
        active_paths = dict(opts["paths"])
        ydl = yt_dlp.YoutubeDL({**params, "postprocessor_args": active_post_args, "paths": active_paths})
        if mode.lower() != "audio":
            _match_hls_audio(ydl)
        throttle.install(ydl, lambda: _check_cancel(cancel_event), on_server_busy)
        ydl.add_post_processor(plan_pp, when="video")
        if metadata_pp is not None:
            pp = _MetadataPP(
                ydl,
                add_metadata=bool(metadata_pp.get("add_metadata", True)),
                add_chapters=bool(metadata_pp.get("add_chapters", True)),
            )
            pp.merge_tagged = "merger+ffmpeg_o" in opts["postprocessor_args"]
            pp.fixed_files = fixed_files
            # First, as before: metadata is written before thumbnails/subtitles are embedded.
            try:
                ydl._pps["post_process"].insert(0, pp)
            except Exception:
                ydl.add_post_processor(pp)
        return ydl
    if mode.lower() == "audio":
        codec = engine_options.AUDIO_CODECS.get(str(audio_format or "mp3").lower(), "mp3")
        opts.update(
            {
                "format": "bestaudio/best",
                "postprocessors": [
                    {
                        "key": "FFmpegExtractAudio",
                        "preferredcodec": codec,
                        "preferredquality": str(audio_quality or "192"),
                    },
                    *extra_processors,
                ],
            }
        )
    else:
        opts["format"] = video_format_selector(url, video_quality or "Best available", cached_info)
        opts["merge_output_format"] = "mp4"
        if extra_processors:
            opts["postprocessors"] = list(extra_processors)

    errors: list[str] = []
    downloaded_ok = False

    attempts = extraction_attempts(url)

    _check_cancel(cancel_event)
    if cached_info:
        try:
            if on_status:
                on_status("Using analyzed media data")
            cached_network_options: dict[str, Any] = {}
            if attempts:
                cached_network_options = dict(attempts[0][1] or {})
                cached_network_options.pop("_force_generic_extractor", None)
            with make_ydl(engine_options.apply_request_options({**opts, **cached_network_options})) as ydl:
                ydl.process_ie_result(copy.deepcopy(cached_info), download=True)
            downloaded_ok = True
        except (Cancelled, throttle.RateLimited):
            raise
        except Exception as exc:
            errors.append(f"Analyzed media: {str(exc).strip()}")

    if not downloaded_ok:
        _check_cancel(cancel_event)
        try:
            if on_status:
                on_status("Refreshing media information")
            _summary, refreshed_info = analyze_url(
                url,
                cancel_event=cancel_event,
                on_status=(
                    (lambda text: on_status(f"Refresh: {text}"))
                    if on_status
                    else None
                ),
            )
            if mode.lower() != "audio":
                opts["format"] = video_format_selector(url, video_quality or "Best available", refreshed_info)
            refreshed_network_options: dict[str, Any] = {}
            if attempts:
                refreshed_network_options = dict(attempts[0][1] or {})
                refreshed_network_options.pop("_force_generic_extractor", None)
            with make_ydl(engine_options.apply_request_options({**opts, **refreshed_network_options})) as ydl:
                ydl.process_ie_result(copy.deepcopy(refreshed_info), download=True)
            downloaded_ok = True
        except (Cancelled, throttle.RateLimited):
            raise
        except Exception as exc:
            errors.append(f"Fresh media info: {str(exc).strip()}")

    if not downloaded_ok:
        for index, (attempt_url, network_options) in enumerate(attempts, start=1):
            _check_cancel(cancel_event)
            if on_status:
                on_status(f"URL fallback {index}/{len(attempts)}")
            attempt_options = dict(network_options or {})
            force_generic = bool(attempt_options.pop("_force_generic_extractor", False))
            try:
                with make_ydl(engine_options.apply_request_options({**opts, **attempt_options})) as ydl:
                    ydl.extract_info(
                        attempt_url,
                        download=True,
                        force_generic_extractor=force_generic,
                    )
                downloaded_ok = True
                break
            except (Cancelled, throttle.RateLimited):
                raise
            except Exception as exc:
                errors.append(f"Fallback {index}: {str(exc).strip()}")

    _check_cancel(cancel_event)
    if not downloaded_ok:
        raise RuntimeError(
            "No compatible download path succeeded."
            + (f"\n" + "\n".join(errors[-5:]) if errors else "")
        )

    for path in saved_files:
        if (
            download_dir in path.resolve().parents
            and engine_options.is_final_media(path)
            and path.is_file()
            and path.stat().st_size > 0
        ):
            return path
    raise RuntimeError("Download finished, but the final file could not be located.")


def _kill_ffmpeg_for(marker: str) -> None:
    """Stop ffmpeg processes of this app that are writing the given download.

    yt-dlp runs ffmpeg itself for many HLS streams and only looks at the cancel flag when
    ffmpeg reports progress, so a cancel or pause could wait for the whole video."""
    try:
        import psutil
    except ImportError:
        return
    needle = marker.lower().replace("/", "\\")
    try:
        children = psutil.Process().children(recursive=True)
    except Exception:
        return
    for child in children:
        try:
            if "ffmpeg" not in (child.name() or "").lower():
                continue
            cmd = " ".join(child.cmdline()).lower().replace("/", "\\")
            if needle in cmd:
                child.kill()
        except Exception:
            continue


def _existing_download(directory: Path, filename: str, mode: str, info: dict[str, Any]) -> Path | None:
    if not engine_options.skip_existing() or is_placeholder_title(filename):
        return None
    wanted_audio = mode.lower() == "audio"
    expected_size = int(info.get("filesize") or info.get("filesize_approx") or 0)
    audio_suffixes = {".mp3", ".m4a", ".aac", ".flac", ".opus", ".ogg", ".wav"}
    for path in _files_with_stem(directory, safe_filename(filename)):
        try:
            size = path.stat().st_size
        except OSError:
            continue
        if (
            path.suffix.lower() in engine_options.MEDIA_SUFFIXES
            and size > 0
            and (path.suffix.lower() in audio_suffixes) == wanted_audio
            and (not expected_size or wanted_audio or 0.8 <= size / expected_size <= 1.25)
        ):
            return path
    return None


def _publish_download(produced: Path, folder: Path, filename: str) -> Path:
    """Move the finalized media and any explicitly requested subtitle sidecars."""
    sidecars = [
        path for path in produced.parent.iterdir()
        if path.name.startswith(produced.stem + ".") and path.is_file()
        and path.suffix.lower() in {".srt", ".vtt", ".ass", ".lrc"}
    ]
    suffixes = {path: path.name[len(produced.stem):] for path in sidecars}
    with _OUTPUT_LOCK:
        name = _available_name(folder, filename, tuple(suffixes.values()))
        target = folder / (name + produced.suffix)
        moved: list[tuple[Path, Path]] = []
        try:
            for sidecar, suffix in suffixes.items():
                destination = folder / (name + suffix)
                sidecar.rename(destination)
                moved.append((destination, sidecar))
            produced.rename(target)
        except OSError:
            for destination, sidecar in moved:
                destination.rename(sidecar)
            raise
        return target


def download_from_analysis(**kwargs: Any) -> Path:
    cancel_event: threading.Event = kwargs["cancel_event"]
    # A paused download keeps its private workspace so it can resume; a cancelled one does not.
    keep_partial: Callable[[], bool] | None = kwargs.pop("keep_partial", None)
    _check_cancel(cancel_event)
    folder = Path(kwargs["download_dir"]).expanduser()
    filename = str(kwargs["filename"])
    existing = _existing_download(folder, filename, kwargs["mode"], kwargs["cached_info"] or {})
    if existing:
        if status := kwargs.get("on_status"):
            status("Already downloaded — skipped")
        if progress := kwargs.get("on_progress"):
            progress(1.0, "Already downloaded")
        return existing

    identity = (str(kwargs[key]) for key in (
        "url", "filename", "mode", "video_quality", "audio_format", "audio_quality"
    ))
    digest = hashlib.sha256("\0".join(identity).encode("utf-8", "replace")).hexdigest()[:24]
    workspace = folder.resolve() / f".media-downloader-{digest}"
    with _OUTPUT_LOCK:
        workspace_lock = _WORKSPACES.setdefault(workspace, threading.Lock())
    while not workspace_lock.acquire(timeout=0.2):
        _check_cancel(cancel_event)

    stop = threading.Event()

    def watch() -> None:
        while not stop.wait(0.2):
            if cancel_event.is_set():
                for _ in range(10):
                    _kill_ffmpeg_for(str(workspace))
                    if stop.wait(0.5):
                        return
                return

    watcher = threading.Thread(target=watch, name="cancel-watch", daemon=True)
    try:
        _check_cancel(cancel_event)
        workspace.mkdir(parents=True, exist_ok=True)
        try:
            # Lets "remove from list" and "clean up" find this workspace by the download's title.
            (workspace / ".title").write_text(filename, encoding="utf-8")
        except OSError:
            pass
        watcher.start()
        # The same private directory is used for a retry or resume. Publishing only
        # happens after yt-dlp has finished all postprocessors.
        staged = {**kwargs, "download_dir": workspace}
        for safe_mode in range(3):
            if safe_mode == 2:
                staged["filename"] = "dl_" + digest[:10]
            try:
                produced = _download_from_analysis(**staged, _safe_mode=safe_mode)
                break
            except RuntimeError as exc:
                if safe_mode == 2 or "Error opening output files" not in str(exc) or cancel_event.is_set():
                    raise
        _check_cancel(cancel_event)
        target = _publish_download(produced, folder, filename)
        try:
            shutil.rmtree(workspace)
        except OSError:
            _LOG.warning("Could not clean completed download workspace %s", workspace.name, exc_info=True)
        if progress := kwargs.get("on_progress"):
            progress(1.0, "Complete")
        return target
    finally:
        stop.set()
        if watcher.ident is not None:
            watcher.join()
        if cancel_event.is_set() and not (keep_partial and keep_partial()):
            # ffmpeg may need a moment to let go of its files on Windows.
            for attempt in range(5):
                shutil.rmtree(workspace, ignore_errors=True)
                if not workspace.exists():
                    break
                time.sleep(0.3 * (attempt + 1))
        workspace_lock.release()
