# Media Downloader 7: where this code comes from

Media Downloader 7's download manager is a fork of
[Mister Download Manager](https://github.com/anefzaoui/misterdownloadmanager) by Ahmed Nefzaoui,
taken at commit `bc0153a5ea3e0114834c523ea4f33beed1d89ac8`, and is released under the same
licence, the GNU General Public License, version 3 or later (see `LICENSE`). `ATTRIBUTION.md`
lists the third-party work it carries, unchanged.

What Media Downloader changed:

- the name, icon and links (`tools/rebrand.py`, which can be run again after taking newer
  upstream code); the update check looks at `umar-vai/Media-Downloader`, and crash reports are
  not sent anywhere;
- the Tasks menu starts Media Downloader's own screen recorder, audio recorder and media editor
  (`crates/app/src/ourtools.rs`, which runs `MediaDownloaderTools.exe`, built from
  `desktop_downloader/tools_launcher.py`).
