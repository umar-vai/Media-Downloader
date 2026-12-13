"""Be polite to media servers, and wait when one says "429 Too Many Requests".

A streamed video arrives as hundreds of small pieces, and several downloads from one site used to
ask for dozens of them at once. The server then refused everything for a while, yt-dlp hammered it
with retries, and the download sat frozen at 30% or 98% with nothing on screen to say why.

All downloads of the app share one limit per server. A refusal lowers that limit, pauses every
request to the server for a moment, and then asks again for the same piece, so nothing that was
already downloaded is lost.
"""

from __future__ import annotations

import math
import threading
import time
import weakref
from typing import Any, Callable
from urllib.parse import urlsplit

from yt_dlp.networking.exceptions import HTTPError

MAX_PER_HOST = 6
# Waits after the 1st, 2nd, 3rd... refusal in a row. A Retry-After from the server wins.
BACKOFF = (5.0, 10.0, 20.0, 40.0, 60.0)
MAX_RETRY_AFTER = 300.0
# Nothing at all accepted for this long: stop and tell the user.
GIVE_UP_AFTER = 600.0
# A slot is never waited for longer than this, so a response someone forgot to close
# cannot freeze the downloads.
SLOT_PATIENCE = 60.0
# This many pieces in a row must succeed before one more parallel request is allowed.
RECOVER_EVERY = 25


class RateLimited(RuntimeError):
    """The server kept refusing. Trying other ways to reach it would only make that last longer."""


class _Host:
    def __init__(self) -> None:
        self.changed = threading.Condition()
        self.limit = MAX_PER_HOST
        self.active = 0
        self.resume_at = 0.0
        self.strikes = 0
        self.refused_since = 0.0
        self.successes = 0

    def acquire(self, check_cancel: Callable[[], None], on_wait: Callable[[int], None]) -> None:
        started = time.monotonic()
        announced = -1
        while True:
            check_cancel()
            with self.changed:
                now = time.monotonic()
                pause = self.resume_at - now
                if pause <= 0 and (self.active < self.limit or now - started > SLOT_PATIENCE):
                    self.active += 1
                    return
                if pause <= 0:
                    self.changed.wait(0.2)
                    continue
                started = now
            seconds = math.ceil(pause)
            if seconds != announced:
                announced = seconds
                on_wait(seconds)
            time.sleep(min(0.2, pause))

    def release(self) -> None:
        with self.changed:
            self.active = max(0, self.active - 1)
            self.changed.notify()

    def succeeded(self) -> None:
        with self.changed:
            self.strikes = 0
            self.refused_since = 0.0
            self.successes += 1
            if self.successes >= RECOVER_EVERY and self.limit < MAX_PER_HOST:
                self.limit += 1
                self.successes = 0

    def refused(self, retry_after: float | None, since: float) -> bool:
        """Note a refusal. True means the server has refused for too long to keep waiting.

        Each download counts from its own start (``since``), so a later retry is patient again."""
        with self.changed:
            now = time.monotonic()
            self.refused_since = self.refused_since or now
            if now - max(self.refused_since, since) >= GIVE_UP_AFTER:
                return True
            # Requests already on their way all get refused together: that is one refusal.
            if now >= self.resume_at:
                pause = BACKOFF[min(self.strikes, len(BACKOFF) - 1)]
                if retry_after is not None:
                    pause = max(1.0, min(retry_after, MAX_RETRY_AFTER))
                self.resume_at = now + pause
                self.strikes += 1
                self.successes = 0
                self.limit = max(1, self.limit // 2)
            return False


_HOSTS: dict[str, _Host] = {}
_HOSTS_LOCK = threading.Lock()


def _host(url: str) -> _Host:
    name = urlsplit(url).netloc.lower()
    with _HOSTS_LOCK:
        return _HOSTS.setdefault(name, _Host())


def reset() -> None:
    with _HOSTS_LOCK:
        _HOSTS.clear()


def _retry_after(error: HTTPError) -> float | None:
    try:
        return float(error.response.headers.get("Retry-After"))
    except (AttributeError, TypeError, ValueError):
        return None


def _release_when_read(response: Any, host: _Host) -> None:
    """Give the slot back once the body has been read, closed or thrown away."""
    release = weakref.finalize(response, host.release)
    read, close = response.read, response.close
    try:
        remaining = int(response.headers.get("Content-Length"))
    except (TypeError, ValueError):
        remaining = None
    if response.headers.get("Content-Encoding"):
        remaining = None

    # The wrappers hold the response weakly: a reference cycle would delay the release.
    read_func = weakref.WeakMethod(read)
    close_func = weakref.WeakMethod(close)

    def tracked_read(amt: int | None = None) -> bytes:
        nonlocal remaining
        try:
            data = read_func()(amt)
        except BaseException:
            release()
            raise
        if remaining is not None:
            remaining -= len(data)
        if amt is None or not data or (remaining is not None and remaining <= 0):
            release()
        return data

    def tracked_close() -> None:
        release()
        close_func()()

    response.read = tracked_read
    response.close = tracked_close


def install(ydl: Any, check_cancel: Callable[[], None], on_wait: Callable[[int], None]) -> None:
    """Route every request this YoutubeDL makes through the shared per-server limit."""
    send = getattr(ydl, "urlopen", None)
    if send is None:
        return
    since = time.monotonic()
    gave_up = threading.Event()

    def give_up() -> RateLimited:
        gave_up.set()
        return RateLimited(
            "HTTP Error 429: Too Many Requests. The website kept refusing for "
            f"{int(GIVE_UP_AFTER // 60)} minutes. The downloaded part is kept; try again later."
        )

    def urlopen(request: Any) -> Any:
        url = request if isinstance(request, str) else getattr(request, "url", "")
        if not str(url).startswith(("http://", "https://")):
            return send(request)
        host = _host(str(url))
        while True:
            host.acquire(check_cancel, on_wait)
            # One piece gave up: the others of this download must not keep knocking.
            if gave_up.is_set():
                host.release()
                raise give_up()
            try:
                response = send(request)
            except HTTPError as error:
                host.release()
                retry_after = _retry_after(error)
                if error.status != 429 and not (error.status == 503 and retry_after is not None):
                    raise
                error.response.close()
                if host.refused(retry_after, since):
                    raise give_up() from error
                continue
            except BaseException:
                host.release()
                raise
            host.succeeded()
            _release_when_read(response, host)
            return response

    ydl.urlopen = urlopen
