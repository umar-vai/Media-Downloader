import shutil
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))

import yt_dlp  # noqa: E402

from media_core import throttle  # noqa: E402

SEGMENTS = 40
SEGMENT = b"\x47" + b"\0" * 20000


class _Server:
    """An HLS site that refuses everything for a moment once too many pieces are asked for."""

    def __init__(self, tolerated: int = 100, always_refuse: bool = False) -> None:
        self.tolerated = tolerated
        self.always_refuse = always_refuse
        self.lock = threading.Lock()
        self.active = self.peak = self.refusals = 0
        self.blocked_until = 0.0
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def reply(self, status, body=b""):
                self.send_response(status)
                if status == 429:
                    self.send_header("Retry-After", "1")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                if self.path.endswith(".m3u8"):
                    lines = "".join(f"#EXTINF:4,\ns{i}.ts\n" for i in range(SEGMENTS))
                    self.reply(200, f"#EXTM3U\n#EXT-X-TARGETDURATION:4\n{lines}#EXT-X-ENDLIST\n".encode())
                    return
                with outer.lock:
                    outer.active += 1
                    outer.peak = max(outer.peak, outer.active)
                    if outer.active > outer.tolerated:
                        outer.blocked_until = time.monotonic() + 0.5
                    refuse = outer.always_refuse or time.monotonic() < outer.blocked_until
                    outer.refusals += refuse
                time.sleep(0.02)
                with outer.lock:
                    outer.active -= 1
                self.reply(429) if refuse else self.reply(200, SEGMENT)

        self.http = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.http.daemon_threads = True
        threading.Thread(target=self.http.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.http.server_port}/index.m3u8"

    def close(self) -> None:
        self.http.shutdown()
        self.http.server_close()


class ThrottleTests(unittest.TestCase):
    def setUp(self):
        throttle.reset()
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder, ignore_errors=True)

    def _serve(self, **kwargs) -> _Server:
        server = _Server(**kwargs)
        self.addCleanup(server.close)
        return server

    def _download(self, url, name="video", check_cancel=lambda: None, waits=None):
        options = {
            "quiet": True, "noprogress": True, "no_warnings": True, "fixup": "never",
            "outtmpl": str(self.folder / f"{name}.%(ext)s"), "hls_prefer_native": True,
            "concurrent_fragment_downloads": 16, "fragment_retries": 2, "skip_unavailable_fragments": False,
            "compat_opts": {"prefer-legacy-http-handler"},
        }
        with yt_dlp.YoutubeDL(options) as ydl:
            throttle.install(ydl, check_cancel, (waits if waits is not None else []).append)
            ydl.download([url])
        return self.folder / f"{name}.mp4"

    def test_two_downloads_share_one_limit_per_server(self):
        server = self._serve()
        results = []
        workers = [threading.Thread(target=lambda n=n: results.append(self._download(server.url, n)))
                   for n in ("one", "two")]
        for worker in workers:
            worker.start()
        for worker in workers:
            worker.join(60)
        self.assertEqual([path.stat().st_size for path in results], [SEGMENTS * len(SEGMENT)] * 2)
        self.assertLessEqual(server.peak, throttle.MAX_PER_HOST)

    def test_waits_out_a_refusal_and_keeps_every_piece(self):
        server = self._serve(tolerated=3)
        waits = []
        path = self._download(server.url, waits=waits)
        self.assertEqual(path.stat().st_size, SEGMENTS * len(SEGMENT))
        self.assertGreater(server.refusals, 0)
        self.assertIn(1, waits)

    def test_gives_up_when_the_server_never_stops_refusing(self):
        server = self._serve(always_refuse=True)
        with mock.patch.object(throttle, "GIVE_UP_AFTER", 2.0):
            with self.assertRaisesRegex(throttle.RateLimited, "429"):
                self._download(server.url)
        self.assertLess(server.refusals, 60)

    def test_cancel_is_noticed_during_the_wait(self):
        class Stop(RuntimeError):
            pass

        server = self._serve(always_refuse=True)
        stop = threading.Event()

        def check():
            if stop.is_set():
                raise Stop()

        threading.Timer(0.6, stop.set).start()
        started = time.monotonic()
        with self.assertRaises(Stop):
            self._download(server.url, check_cancel=check)
        self.assertLess(time.monotonic() - started, 5)


if __name__ == "__main__":
    unittest.main()
