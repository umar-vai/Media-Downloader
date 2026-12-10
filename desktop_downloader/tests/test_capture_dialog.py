from __future__ import annotations

import gc
import os
import sys
import tempfile
import tkinter as tk
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from capture_dialog import CaptureApi, CaptureDialog  # noqa: E402


class FakeBackend:
    def __init__(self) -> None:
        self.calls: list[tuple] = []
        self.remember: list[dict] = []
        self.snap: dict | None = {"status": "running", "progress": 0.5, "name": "a.zip", "detail": "", "result_path": ""}
        self.metrics = {"total_bytes": 2048, "downloaded_bytes": 1024, "speed_bps": 512, "eta_seconds": 2}

    def api(self) -> CaptureApi:
        return CaptureApi(
            start=lambda n, f, later, rem: (self.remember.append(rem), self.calls.append(("start", n, f, later)))
            and "rid1",
            state=lambda _rid: (self.snap, self.metrics),
            pause=lambda r: self.calls.append(("pause", r)),
            resume=lambda r: self.calls.append(("resume", r)),
            cancel=lambda r: self.calls.append(("cancel", r)),
            retry=lambda r: self.calls.append(("retry", r)),
            deleted=lambda r, p: self.calls.append(("deleted", r, p)),
        )


class CaptureDialogTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        try:
            cls.root = tk.Tk()
        except tk.TclError as exc:  # no display on this machine
            raise unittest.SkipTest(str(exc))
        cls.root.withdraw()

    def tearDown(self) -> None:
        # Free the closed windows' Tk variables now, on this thread: collected later on another
        # thread (a test's web server), they stall it with "main thread is not in main loop".
        gc.collect()

    @classmethod
    def tearDownClass(cls) -> None:
        gc.collect()
        cls.root.destroy()

    def make(self, backend: FakeBackend, folder: str, name: str = "movie.zip") -> CaptureDialog:
        return CaptureDialog(self.root, backend.api(), name=name, folder=folder, source="example.com",
                             size_bytes=2048, is_file=True)

    def test_download_now_turns_into_progress_window_and_finishes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            backend = FakeBackend()
            dialog = self.make(backend, tmp)
            dialog.name_var.set("episode 5")  # user renamed it without the extension
            dialog._begin(False)
            self.assertEqual(backend.calls[0], ("start", "episode 5.zip", tmp, False))
            self.assertEqual(dialog._mode, "progress")
            self.assertTrue(dialog.winfo_exists())  # the window stays open
            dialog._refresh()
            self.assertIn("50%", dialog.state_label.cget("text"))
            dialog._pause()
            self.assertEqual(backend.calls[-1], ("pause", "rid1"))

            target = Path(tmp) / "episode 5.zip"
            target.write_bytes(b"x" * 10)
            backend.snap = {"status": "completed", "progress": 1.0, "name": "episode 5.zip", "detail": "",
                            "result_path": str(target)}
            dialog._refresh()
            self.assertEqual(dialog._mode, "ended")
            self.assertEqual(dialog.path_var.get(), str(target))
            self.assertEqual(dialog.title(), "Download complete")
            self.assertEqual(dialog._last_status, "done")
            dialog._on_close()

    def test_site_without_complete_window_just_closes_when_done(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            backend = FakeBackend()
            dialog = CaptureDialog(self.root, backend.api(), name="a.zip", folder=tmp, source="example.com",
                                   is_file=True, host="example.com", show_done=False)
            self.assertFalse(dialog.show_done.get())
            dialog._begin(False)
            self.assertEqual(backend.remember[-1]["done"], False)
            self.assertEqual(dialog._mode, "progress")   # the progress window is still shown
            target = Path(tmp) / "a.zip"
            target.write_bytes(b"x")
            backend.snap = {"status": "completed", "progress": 1.0, "name": "a.zip", "detail": "",
                            "result_path": str(target)}
            dialog._refresh()
            self.assertFalse(dialog.winfo_exists())

    def test_real_name_replaces_the_guess_unless_the_user_typed_one(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            backend = FakeBackend()
            dialog = self.make(backend, tmp, name="dl.php")
            dialog.suggest_name("dl.php", "Report 2026.pdf", 4096)
            self.assertEqual(dialog.name_var.get(), "Report 2026.pdf")
            dialog.name_var.set("my own.pdf")
            dialog.suggest_name("dl.php", "Other.pdf")
            self.assertEqual(dialog.name_var.get(), "my own.pdf")
            dialog._on_close()

    def test_download_later_closes_window_and_holds(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            backend = FakeBackend()
            dialog = self.make(backend, tmp)
            dialog._begin(True)
            self.assertEqual(backend.calls[0], ("start", "movie.zip", tmp, True))
            self.assertFalse(dialog.winfo_exists())

    def test_cancel_in_prompt_starts_nothing(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            backend = FakeBackend()
            dialog = self.make(backend, tmp)
            dialog._on_close()
            self.assertEqual(backend.calls, [])

    def test_empty_name_is_refused(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            backend = FakeBackend()
            dialog = self.make(backend, tmp)
            dialog.name_var.set("   ")
            dialog._begin(False)
            self.assertEqual(backend.calls, [])
            self.assertEqual(dialog._mode, "prompt")
            dialog._on_close()


if __name__ == "__main__":
    unittest.main()
