from __future__ import annotations

import threading
import unittest
from unittest.mock import patch

from media_core.engine import Cancelled, analyze_url, safe_filename


class MediaCoreEngineTests(unittest.TestCase):
    def test_safe_filename(self):
        self.assertEqual(safe_filename('A: bad / name?.mp4'), 'A_ bad _ name')

    @patch("media_core.engine.resolve_with_installed_browser")
    @patch("media_core.engine.extraction_attempts")
    def test_browser_fallback_is_used_after_extractor_failure(self, attempts, browser):
        attempts.return_value = []
        browser.return_value = {
            "title": "Fallback media",
            "formats": [{"url": "https://cdn.example/video.mp4", "height": 720}],
        }
        summary, info = analyze_url(
            "https://example.com/watch/1",
            cancel_event=threading.Event(),
        )
        self.assertEqual(summary["title"], "Fallback media")
        self.assertEqual(info["formats"][0]["height"], 720)

    def test_cancelled_analysis_stops_before_network(self):
        event = threading.Event()
        event.set()
        with self.assertRaises(Cancelled):
            analyze_url("https://example.com/watch/1", cancel_event=event)


if __name__ == "__main__":
    unittest.main()


class DownloadEndToEndTests(unittest.TestCase):
    """Runs a real yt-dlp download against a local HLS stream, so an engine call that
    no longer exists in yt-dlp (e.g. a renamed method) fails here, not for users."""

    def test_local_hls_download(self):
        import functools
        import http.server
        import subprocess
        import tempfile
        from pathlib import Path

        from media_core.engine import download_from_analysis, get_ffmpeg_exe

        ffmpeg = get_ffmpeg_exe()
        if not ffmpeg:
            self.skipTest("ffmpeg not available")
        with tempfile.TemporaryDirectory() as tmp:
            srv, out = Path(tmp, "srv"), Path(tmp, "out")
            srv.mkdir()
            subprocess.run(
                [ffmpeg, "-loglevel", "error", "-y", "-f", "lavfi", "-i",
                 "testsrc=duration=2:size=160x120:rate=15", "-c:v", "libx264",
                 "-f", "hls", "-hls_time", "1", "-hls_playlist_type", "vod", str(srv / "t.m3u8")],
                check=True,
            )

            class Quiet(http.server.SimpleHTTPRequestHandler):
                def log_message(self, *args):
                    pass

            server = http.server.ThreadingHTTPServer(
                ("127.0.0.1", 0), functools.partial(Quiet, directory=str(srv))
            )
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                path = download_from_analysis(
                    url=f"http://127.0.0.1:{server.server_port}/t.m3u8",
                    cached_info={},
                    download_dir=out,
                    filename="e2e",
                    mode="video",
                    video_quality="Best available",
                    audio_format="mp3",
                    audio_quality="192",
                    cancel_event=threading.Event(),
                )
            finally:
                server.shutdown()
                server.server_close()
            self.assertTrue(path.exists())
            self.assertGreater(path.stat().st_size, 0)
            # The MPEG-TS -> MP4 fix-up writes the title too, so no second full copy is made.
            probe = subprocess.run([ffmpeg, "-hide_banner", "-i", str(path)], capture_output=True, text=True)
            self.assertRegex(probe.stderr, r"(?m)^\s+title\s+: e2e$")


    def test_split_hls_keeps_the_declared_audio_group_and_start_offset(self):
        import functools
        import http.server
        import re
        import subprocess
        import tempfile
        from pathlib import Path

        from media_core import engine

        ffmpeg = engine.get_ffmpeg_exe()
        with tempfile.TemporaryDirectory() as tmp:
            streams, output = Path(tmp, "streams"), Path(tmp, "downloads")
            streams.mkdir()

            def make_track(name, *args):
                subprocess.run(
                    [ffmpeg, "-hide_banner", "-loglevel", "error", "-y", *args, "-f", "hls",
                     "-hls_time", "1", "-hls_playlist_type", "vod", str(streams / name)],
                    check=True,
                )

            make_track(
                "video.m3u8", "-f", "lavfi", "-i", "testsrc2=duration=2:size=160x120:rate=15",
                "-an", "-c:v", "libx264", "-g", "15", "-sc_threshold", "0", "-bf", "0",
            )
            make_track(
                "audio.m3u8", "-itsoffset", "0.7", "-f", "lavfi", "-i",
                "sine=frequency=440:sample_rate=48000:duration=1.3", "-vn", "-c:a", "aac",
            )
            make_track(
                "other.m3u8", "-f", "lavfi", "-i", "sine=frequency=200:sample_rate=48000:duration=2",
                "-vn", "-c:a", "aac",
            )
            (streams / "master.m3u8").write_text(
                '#EXTM3U\n#EXT-X-VERSION:3\n'
                '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="main",NAME="English",DEFAULT=YES,'
                'AUTOSELECT=YES,LANGUAGE="en",URI="audio.m3u8"\n'
                '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="other",NAME="Other",DEFAULT=YES,'
                'AUTOSELECT=YES,LANGUAGE="fr",URI="other.m3u8"\n'
                '#EXT-X-STREAM-INF:BANDWIDTH=300000,RESOLUTION=160x120,'
                'CODECS="avc1.64000b,mp4a.40.2",AUDIO="main"\nvideo.m3u8\n',
                encoding="utf-8",
            )

            class Quiet(http.server.SimpleHTTPRequestHandler):
                def log_message(self, *_args):
                    pass

            server = http.server.ThreadingHTTPServer(
                ("127.0.0.1", 0), functools.partial(Quiet, directory=str(streams))
            )
            threading.Thread(target=server.serve_forever, daemon=True).start()
            try:
                url = f"http://127.0.0.1:{server.server_port}/master.m3u8"
                path = engine.download_from_analysis(
                    url=url, cached_info={}, download_dir=output, filename="Split stream",
                    mode="video", video_quality="Best available", audio_format="mp3",
                    audio_quality="192", cancel_event=threading.Event(),
                )
            finally:
                server.shutdown()
                server.server_close()

            self.assertEqual(list(output.iterdir()), [path])
            # One ffmpeg run per track: with both in one run, the video and audio filters log from
            # their own threads and a line of one can land in the middle of a line of the other.
            def first_pts(filter_name):
                track, option = ("0:a:0", "-af") if filter_name == "ashowinfo" else ("0:v:0", "-vf")
                timing = subprocess.run(
                    [ffmpeg, "-nostdin", "-hide_banner", "-i", str(path), "-map", track,
                     option, filter_name, "-f", "null", "-"],
                    capture_output=True, text=True, check=True,
                ).stderr
                match = re.search(
                    rf"Parsed_{filter_name}_.*?\bn:\s*0\s+pts:\s*-?\d+\s+pts_time:\s*(-?[\d.]+)", timing
                )
                self.assertIsNotNone(match, timing)
                return float(match.group(1))

            self.assertAlmostEqual(first_pts("ashowinfo") - first_pts("showinfo"), 0.679, delta=0.04)


class HlsProgressTests(unittest.TestCase):
    """yt-dlp's byte total for HLS is a guess from the first fragments. It used to drive the
    percentage, so a 1.2 GB video sat at 98.5% after 60 MB. Fragments must drive it now."""

    def _run(self, events):
        import tempfile
        from pathlib import Path

        from media_core import engine

        progress: list[float] = []
        metrics: list[dict] = []

        class FakeYDL:
            def __init__(self, params):
                self.params = params
                self._pps = {"post_process": []}
                self.format_selector = lambda _context: iter(())

            def add_post_processor(self, pp, when="post_process"):
                pass

            def __enter__(self):
                return self

            def __exit__(self, *exc):
                return False

            def process_ie_result(self, info, download=True):
                for data in events:
                    for hook in self.params["progress_hooks"]:
                        hook(dict(data))
                output = Path(self.params["paths"]["home"]) / self.params["outtmpl"].replace("%(ext)s", "mp4")
                output.write_bytes(b"x" * 10)
                for hook in self.params["post_hooks"]:
                    hook(str(output))

        with tempfile.TemporaryDirectory() as tmp, patch.object(engine.yt_dlp, "YoutubeDL", FakeYDL):
            engine.download_from_analysis(
                url="https://example.com/master.m3u8",
                cached_info={"title": "t", "formats": [{"format_id": "hls", "url": "https://example.com/master.m3u8"}]},
                download_dir=Path(tmp),
                filename="t",
                mode="video",
                video_quality="Best available",
                audio_format="mp3",
                audio_quality="192",
                cancel_event=threading.Event(),
                on_progress=lambda value, detail: progress.append(value),
                on_metrics=metrics.append,
            )
        return progress, metrics

    def test_fragment_count_drives_percentage(self):
        info = {"format_id": "hls"}
        progress, metrics = self._run([
            # 60 MB in, but the estimate wrongly says the file is only 61 MB.
            {"status": "downloading", "info_dict": info, "downloaded_bytes": 60_000_000,
             "total_bytes_estimate": 61_000_000, "fragment_index": 5, "fragment_count": 100, "speed": 2e6},
            {"status": "downloading", "info_dict": info, "downloaded_bytes": 600_000_000,
             "total_bytes_estimate": 1_200_000_000, "fragment_index": 50, "fragment_count": 100, "speed": 2e6},
        ])
        self.assertAlmostEqual(progress[0], 0.05, places=3)
        self.assertAlmostEqual(progress[1], 0.50, places=3)
        self.assertTrue(metrics[0]["total_is_estimate"])

    def test_bare_estimate_never_reaches_finishing(self):
        info = {"format_id": "x"}
        progress, metrics = self._run([
            {"status": "downloading", "info_dict": info, "downloaded_bytes": 99, "total_bytes_estimate": 100},
        ])
        self.assertLessEqual(progress[0], 0.9)
        self.assertTrue(metrics[0]["total_is_estimate"])

    def test_exact_total_is_not_marked_estimate(self):
        info = {"format_id": "x"}
        progress, metrics = self._run([
            {"status": "downloading", "info_dict": info, "downloaded_bytes": 50, "total_bytes": 100},
        ])
        self.assertAlmostEqual(progress[0], 0.5, places=3)
        self.assertFalse(metrics[0]["total_is_estimate"])
