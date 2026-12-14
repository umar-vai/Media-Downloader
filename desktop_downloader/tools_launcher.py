"""Media Downloader's tools on their own: the screen recorder, audio recorder and media editor.

Version 7's main window is the Rust app; it starts these as a separate program:

    MediaDownloaderTools.exe --tool screen
    MediaDownloaderTools.exe --tool audio
    MediaDownloaderTools.exe --tool editor [FILE]

Each tool keeps its settings in the same settings file as version 6, so nothing set up there is
lost. The program ends when its last window closes.
"""

from __future__ import annotations

import argparse
import sys
import tkinter as tk
from pathlib import Path
from tkinter import filedialog, messagebox
from typing import Any

import app as v6
import ui_kit as ui
from download_rules import available_folder

TITLE = "Media Downloader"
MEDIA_TYPES = [
    ("Media files", "*.mp4 *.mkv *.mov *.webm *.avi *.m4v *.mp3 *.m4a *.wav *.aac *.flac *.ogg *.opus"),
    ("All files", "*.*"),
]


class ToolsHost:
    """What the tool windows expect of their owner, without the downloader around them."""

    def __init__(self, root: tk.Tk, output: Path | None) -> None:
        self.root = root
        self.settings = v6.load_settings()
        configured = Path(str(self.settings.get("download_dir") or v6.DEFAULT_DOWNLOAD_DIR))
        self.base_dir = output or available_folder(configured, v6.DEFAULT_DOWNLOAD_DIR)[0]
        self.open_windows: set[Any] = set()

    def _track(self, window: tk.Toplevel) -> None:
        self.open_windows.add(window)

        def gone(event: Any) -> None:
            if event.widget is window:
                self.open_windows.discard(window)
                if not self.open_windows:
                    self.root.after(50, self.root.destroy)

        window.bind("<Destroy>", gone, add="+")

    def _saver(self, key: str):
        def save(values: dict[str, Any]) -> None:
            self.settings = v6.load_settings()
            self.settings[key] = values
            v6.save_settings(self.settings)
        return save

    def open_screen(self) -> None:
        from screen_recorder import ScreenRecorderWindow

        stored = self.settings.get("recorder")
        window = ScreenRecorderWindow(
            self.root,
            output_dir=self.base_dir / "Recordings",
            settings=stored if isinstance(stored, dict) else None,
            save_settings=self._saver("recorder"),
            open_in_editor=lambda path: self.open_editor(Path(path)),
        )
        self._track(window)

    def open_audio(self) -> None:
        from audio_recorder import AudioRecorderWindow

        stored = self.settings.get("audio_recorder")
        window = AudioRecorderWindow(
            self.root,
            output_dir=self.base_dir / "Recordings",
            settings=stored if isinstance(stored, dict) else None,
            save_settings=self._saver("audio_recorder"),
        )
        self._track(window)

    def open_editor(self, path: Path | None) -> None:
        from media_editor import MediaEditorWindow

        if path is None:
            chosen = filedialog.askopenfilename(title="Choose video or audio to edit",
                                                initialdir=str(self.base_dir), filetypes=MEDIA_TYPES)
            if not chosen:
                if not self.open_windows:
                    self.root.destroy()
                return
            path = Path(chosen)
        if not path.exists():
            messagebox.showerror(TITLE, f"The file could not be found:\n{path}")
            if not self.open_windows:
                self.root.destroy()
            return
        window = MediaEditorWindow(self.root, path, output_dir=self.base_dir)
        self._track(window)
        window.focus()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="MediaDownloaderTools")
    parser.add_argument("--tool", choices=["screen", "audio", "editor"], required=True)
    parser.add_argument("--output", type=Path, default=None, help="folder to save into")
    parser.add_argument("file", nargs="?", type=Path, default=None, help="file for the editor")
    args = parser.parse_args(argv)

    v6._enable_dpi_awareness()
    root = tk.Tk()
    root.withdraw()
    root.title(TITLE)
    ui.init(root)
    host = ToolsHost(root, args.output)
    try:
        if args.tool == "screen":
            host.open_screen()
        elif args.tool == "audio":
            host.open_audio()
        else:
            host.open_editor(args.file)
    except Exception as exc:  # shown, not swallowed: the user started this on purpose
        messagebox.showerror(TITLE, f"Could not open the {args.tool} tool.\n\n{exc}")
        return 1
    if host.open_windows:
        root.mainloop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
