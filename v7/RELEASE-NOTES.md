## Media Downloader 7.6.2

YouTube videos and Shorts download on every computer, and their links are read faster.

- **No more "HTTP Error 403: Forbidden" on YouTube.** On computers without a certain helper program, YouTube refused many of the links the app was given, so the same video downloaded on one computer and failed on another. The app now gets that helper (deno, about 44 MB) by itself, once, and if YouTube still refuses a link it takes another kind that isn't refused.
- **YouTube links are read faster:** the title and qualities come in about 2 to 3 seconds, instead of 7 to 10 before on some computers.
- **The first video on a new computer** no longer waits as long: the app gets yt-dlp as soon as it starts, not when you paste the first link.

For videos that failed before, press **Try again** after updating.

## Media Downloader 7.6.1

The screen recorder asks for the area each time, and tells the video's real size.

- **Area: choose anew each time.** A click on **Area** brings the crosshair at once, also when an area was chosen before. **Esc** keeps the one you had, and the earlier ones are under **Used before**.
- **Resolution, with the real size beside it.** **Video** now begins with a list from **Full size** and **4K** down to **180p**, each with the size the video will have, such as 720p: 1280 × 720. It lists only what the picture is large enough for.
- **Quality** is on its own: how sharp the picture is and how large the file gets.

## Media Downloader 7.6.0

The screen recorder is new from the ground up: a new engine for picture and sound, and a new window with every mode one click away.

- **Six ways to record.** Part of the screen, the whole screen, one window (also when others cover it), the area around the mouse, a webcam, or only sound. Pick a mode, press the red **REC**.
- **Choosing an area is exact.** A crosshair with a magnifier and the size; click to take the window under the pointer. The frame stays on the screen with its own small bar: change its size, move it, record, pause, take a screenshot or draw.
- **Shortcuts in every program** while the recorder is open: **F12** records and stops, **Shift+F12** pauses, **F11** takes a screenshot, **Ctrl+Shift+D** draws. Change them in General. If another program already has a key, the recorder says so.
- **Draw on the screen** while recording: pen, highlighter, line, arrow, box, ellipse, numbers, text, eraser and a white board.
- **More for the video:** rings around clicks, a light around the pointer, the webcam in a corner, your logo or text, a countdown, up to 60 frames a second, H.264 or H.265.
- **It stops by itself** after a time, at a size or when it is silent, and can then begin again, quit or shut Windows down. It can also begin at a time you set.
- **Your recordings in a list:** play, edit, show in the folder or delete.
- **The recorder no longer needs ffmpeg.** Before, recording could fail or save nothing because of it. Pictures and sound now come straight from Windows and go through the graphics card.
- **Pausing no longer freezes the app,** and nothing is lost when you quit in the middle: the recording is saved. After a crash an H.264 recording is repaired the next time you open the recorder.
- **Sound stays in step with the picture,** also with Bluetooth headsets. If a device is unplugged, the recording goes on.
- **The audio recorder** uses the new engine too.

H.265 files are smaller, but a crash in the middle loses them. Keep H.264 for long recordings.

## Media Downloader 7.5.6

Eporner videos that stopped halfway or failed now download.

- **Eporner works on connections that keep changing address.** With some providers, VPNs and proxies the site stops a video's link partway. The app now gets a fresh link and goes on from where it was.
- **No more false "Complete".** The site's short "not available" video is no longer saved in place of the real one. If a finished Eporner video is only about 640 KB, download it again.
- **Several downloads into one folder don't trip each other.** One finishing could make another fail with "unable to open for writing".
- **Passing problems are tried again.** When a site is overloaded or drops the connection for a moment, the download starts again by itself instead of failing for good.

For videos that failed before, press **Try again** after updating.

## Media Downloader 7.5.5

A smaller button on videos, a warning before the same download starts twice, and every quality without playing the video.

- **Only the app's icon on videos.** The wide "Download" button is gone: the browser extension now shows just the app's icon. Click it for the list of qualities, as before. "Sent" shows beside it for a moment.
- **The same link twice?** When a video or file is still downloading, waiting or stopped in the list and you send it again, the app says so and shows how far it is: **Show download** (or **Resume**), **Download again** or **Cancel**. No more "... (2)" copies by accident. This can be turned off in Options.
- **All the qualities without pressing play.** Some sites showed only "HLS stream" until the video was played. The extension now reads more kinds of players. When that isn't enough, clicking the icon starts the video silently for a moment, catches its qualities, and puts it back as it was.
- **The icon shows on pages opened right as the browser starts.** Before, such a page sometimes needed a reload.

Reload the extension (or restart the browser) after updating to get the changes on videos.

## Media Downloader 7.5.0

The editor works like a real video editor now, and the app has a new icon.

- **Space plays and pauses**, with sound, from wherever the playhead is. ← and → step one frame, Shift+← and Shift+→ one second, Home and End go to the start and the end.
- **Cut anywhere.** Press **C** (or B) for the cut tool: a line follows the pointer with its time, and a click cuts there. Ctrl+K cuts at the playhead. **V** (or A) goes back to selecting.
- **Pick up the pieces.** Click a clip to select it; Shift- or Ctrl-click, or drag across empty track, to select several. Drag clips to move them, drag their edges to shorten or lengthen them. Delete removes and leaves a gap; Shift+Delete closes the gap too.
- **Snap and Magnetic.** With **Snap** on (S), clips and the playhead catch on cuts, marks and each other. With **Magnetic** on, clips always sit end to end: no gaps, and dragging one reorders them.
- **Undo and Redo** (Ctrl+Z, Ctrl+Y), **zoom** (Ctrl+wheel, + and −, \ to fit the window) and a time ruler you can drag along. I and O mark a part to keep.
- **Crop by hand.** Choose **Free** (or a shape such as 1:1) under Crop and drag the box on the picture: its corners and sides to size it, its inside to move it. Thirds lines show while you drag, and its size in pixels below. Click **Done** to see the result.
- **A bigger editor window** that you can resize.
- **A new icon**: a sound wave coming down to a point, green on dark green.

## Media Downloader 7.4.0

The whole app is polished: every window, the recorders, the editor and the browser extension. The layout and the nine themes are the same.

- **Controls answer as you press them.** Buttons give a little when pressed, drop-down lists open out of their box, the line under the tabs slides to the next one, and a change of theme fades instead of flashing. When Windows' "Animation effects" setting is off, nothing moves.
- **Nothing moves without a reason.** The shine on the progress bar and the pulsing Updates badge are gone: a bar moves only as its download does.
- **The list fits its window.** All the columns show when the app opens, sizes and speeds line up on the right, and the widths you drag are kept. Double-click a column's edge to get the usual widths back. A click between two rows no longer clears the selection.
- **An empty list says why**, and offers the way on: add a download, clear the search or show all.
- **The keyboard works in more places.** The arrow keys, Page Up/Down, Home and End walk the list, with Shift to select on the way. Tab shows which control it is on.
- **Text is easier to read** in every theme, also on the selected row and over a half-filled progress bar. The white line under the toolbar in dark themes is gone.
- **The editor** starts with an Open button instead of a black box.
- **The browser extension** looks like the app, in light and dark, and its Download menu works with the keyboard. Reload the extension (or restart the browser) to get this.

## Media Downloader 7.3.7

- **A stream no longer stops partway with nothing happening.** An anime episode (a stream in pieces) could sit at "Receiving data... (543 of 688 pieces)" with no transfer rate and no time left, for good. A connection the server kept open without sending anything held its piece forever, and the download waited for it. Now a connection that stops sending (or sends only a trickle) for 30 seconds is dropped and its piece is asked again on a fresh one.
- **A shaky network no longer ends the download.** When the connection drops, times out or the Wi-Fi goes for a while, the pieces are asked again and again, with a short wait that grows to 30 seconds, for as long as 10 minutes with nothing coming. Before, a piece gave up after about 30 seconds and the whole download stopped. If it does stop, it starts again by itself from the pieces already here, instead of starting over from the video's page. A download that got further before failing again counts its automatic tries from the first.
- **Expired links are renewed.** When the site refuses a piece's link mid-download (403, 404, 410), the app reads the playlist again for fresh links and goes on.
- **The status says why nothing is coming:** "The site asked to slow down: waiting 40 s...", "Connection problem, trying again in 8 s..." or "No data for 20 s: waiting for the server...", instead of an unchanging "Receiving data...".

## Media Downloader 7.3.6

- **Many files from one site no longer fail together, on any site.** Downloading a whole season at once (12 episodes, each over several connections) made the site answer "too many requests" (HTTP 429), and after the first few episodes the rest stopped with "Error: A piece could not be downloaded". Now, when any site says this (or "busy", HTTP 503), every download from it waits together for as long as the site asks, then goes on with fewer connections at once, adding them back as the site answers again. A connection that is refused keeps waiting as long as other downloads from that site are still receiving; it only gives up when the site has refused for 5 minutes with nothing of ours going. This works for anime-style streams in pieces, for ordinary files, and for video pages downloaded through yt-dlp (which now waits and tries again too, instead of stopping at the first refusal).
- **The app remembers what each site allows.** How many connections a site took before it said "too many" is kept in `site-limits.json` in the app's folder. The next time, even after a restart, downloads from that site start at that number instead of being refused again. The number grows back on its own as the site answers, and a site not seen for 30 days is forgotten.
- **A failed download starts again by itself.** When a download fails for a reason that may pass (a busy site, a dropped connection, a time-out), it waits and starts again on its own, up to 5 times, keeping what it already downloaded: about a minute more each time for a busy site, 15 seconds doubling for the network. Its status shows when. A missing file (404), a refused sign-in or a full disk is not tried again. Downloads that already stopped this way: press **Try again**.

## Media Downloader 7.3.5

- **Anime episodes are saved under their own number.** On anime sites the episode list changes the video without loading a new page, so the tab kept the first episode's title: downloading episode 1 after opening episode 12 was named "... Episode 12 ...". The name now takes the episode number from the page address (".../ep-1"). Reload the browser extension (or restart the browser) to get this.
- **No second copy of a file you already have.** When a file with the same name is already in the folder it would be saved to, the app doesn't download it again. It shows **Already downloaded** instead, like the Download complete window: **Open**, **Open folder**, **Download again** and **Close**. This is checked again after you change the name or folder in Download file info.

## Media Downloader 7.3.4

- **Big files no longer stall at a few bytes a second.** Downloading a large file (several GB) to a slow drive, such as a USB hard disk, sat at "Receiving data..." with a transfer rate of a few bytes a second and a time left of thousands of hours. Windows was filling the whole file with zeros before the app could write the later parts. The app now asks Windows to skip that, so every connection starts writing at once. Downloads that are stuck this way get the fix too: press **Resume**.

## Media Downloader 7.3.3

- **Downloads go the same way as your browser.** When Windows is set to use a proxy (a VPN app such as Clash), the app's own downloads now use it too, as yt-dlp already did. Before, the app went around the proxy, so sites that tie a video link to the address that opened the page (Eporner) refused it: "The playlist could not be read: .../na.mp4/master.m3u8: status code 404", or a download stopped partway. With no proxy, or a proxy app that is closed, downloads go direct.
- **If the proxy doesn't answer for a site, the app goes direct** to that site for the next 10 minutes, instead of failing.
- **An expired Eporner stream is fetched again from its page, at full speed.** The app reads the page for a fresh MP4 link and downloads it over many connections, like any file. This also works for Eporner downloads added before this version: press **Resume**.

## Media Downloader 7.3.2

- **Eporner videos download again** on a slow or unsteady connection (a VPN or proxy). Before, one timeout or dropped connection ended the download with "The playlist could not be read" or "Read timed out". The app now tries again after a short pause. If the video caught from the player still can't be read, the app downloads it from the video's page instead, which gives fresh links. The same goes for other sites whose player streams from the site's own servers.

## Media Downloader 7.3.1

- **Google Drive downloads work again** when the file needs your Google account (a file shared with you, or one of several accounts signed in). Before, the download stopped at once with "The server sent a web page instead of the file": the app sent some of the browser's cookies twice, and Google answered with its sign-in page instead of the file. Each cookie now goes once.

## Media Downloader 7.3.0

- **Joining has its own progress bar**, as in IDM: once a streamed video's pieces are downloaded, the bar starts again from 0% and fills as the pieces are joined into the file ("Joining the pieces... 45%"). The same goes for joining a video with its sound (Instagram, Facebook).
- **Screen recorder: buttons on the recording area.** The bar over a chosen area has **● REC**, the area's size and **✕** (record the whole screen again). While recording it shows the time, **Pause/Resume**, **Stop** and the microphone's and system sound's levels. Drag the bar to move the area, as before.
- **Level meters before recording.** In the audio and screen recorders the **Microphone** and **System** meters move as soon as the window is open, so you can see the sound is heard before you press Record. Nothing is recorded until then.

## Media Downloader 7.2.2

- The progress window's **Transfer rate** is steady again for streamed videos whose sound is a separate track. In 7.2.1 it jumped between about 1 and 29 MB/s, because a piece's bytes were counted only when the whole piece had arrived; the download itself was not slower. **Downloaded** now also grows smoothly.

## Media Downloader 7.2.1

- The window opens again from the tray icon (click, or right-click → **Open Media Downloader**) and from the pinned taskbar icon. Before, once the window was closed to the tray, the app went on downloading in the background but no longer answered: Open and **Exit** in the tray did nothing, and the progress windows' **Pause**, **Cancel** and **Show details** did not work.
- Streamed videos whose sound is a separate track (many film sites) are downloaded by the app itself, piece by piece. **Resume** carries on from the pieces already downloaded, also after the computer was shut down. Before, such a download could start again from 0% and add the pieces to the end of the old file, which then grew far past its size and was broken.
- When a video's saved progress is broken, the download starts clean instead of making a broken file.
- **Browse...** in **Download file info** opens the folder window on top, not behind the download window.
- Moving the small windows (progress, Download complete) by dragging them is smooth.

## Media Downloader 7.2.0

- **Open folder** in **Download complete** (and in the list and the preview pane) opens the folder the file was saved in, with the file selected. Before, a folder whose path had spaces opened Documents instead.
- **Themes**: Options → General → Theme. Light, Dark, Monochrome, Neon, Inverse, Ocean, Forest, Sunset, or Follow Windows (light or dark with Windows). A theme is tried at once; OK keeps it, Cancel goes back.
- **Updates button** at the toolbar's right end, as in version 6: the app checks for a new version by itself (soon after it starts, then every few hours); when one is out the button turns coloured and says **Update to 7.x**; one click opens the window that downloads and installs it.
- Search moved to **Ctrl+F**: a search bar opens over the list (Esc or Close hides it).
- Videos from the browser: when a site gives no video to the signed-in browser's cookies (Instagram's "No video formats found", YouTube's sign-in checks), the app reads the page again without them. On Instagram and Facebook, a video opened over the feed or from a chat is offered from what the browser is playing, so the **Download** button works there too (extension 2.12.0).

After updating, open your browser's extensions page and click the reload icon on **Media Downloader Connector** once (or restart the browser).

## Media Downloader 7.1.2

- The browser extension works in every Chromium browser (Chrome, Edge, Brave, Arc, Opera, Vivaldi and others): it pairs with the app by itself again. Before, the **Download** button said "bad token" and the app stayed at "Browser: waiting for the extension". Chromium leaves out the extension's identity on some requests; the extension (2.11.2) now sends the kind of request that always carries it.

After updating, open your browser's extensions page and click the reload icon on **Media Downloader Connector** once (or restart the browser).

## Media Downloader 7.1.1

- The app shows **Browser connected** again: the extension (2.11.1) now checks in with the app every minute, so the status no longer stays at "waiting for the extension" after the app restarts (for example after an update).
- Chrome no longer shows **Warnings** for the extension (lines meant for Firefox were removed).

After updating, open your browser's extensions page and click the reload icon on **Media Downloader Connector** once (or restart the browser).

## Media Downloader 7.1

Version 7, written again: one small Rust program that starts at once and builds in minutes. It has the
look of 7.0 and everything 6.1.5 could do.

**Downloads**
- Files download over 8 connections and resume where they stopped, even after the app or Windows was closed.
- Videos from YouTube, Instagram, Facebook, X, TikTok and other sites download through yt-dlp, which the app fetches and keeps up to date. A download that stops moving is started again by itself.
- Instagram chat videos (Direct), reels and stories, and Facebook videos: play the video, click **Download**, and the app saves the video with its sound as one MP4.
- HLS streams (.m3u8) download in parallel pieces.

**From the browser**
- The **Download** button on every video, on every site: one click shows the qualities, a second click downloads.
- The browser's own downloads (zip, exe, pdf, mp4...) go to the app.

**Windows**
- Add URL checks a link by itself (picture, title, length, size and qualities); one click on **Download** starts it.
- The progress window has the animated bar, its pieces and connections.
- The **Download complete** window from 7.0.
- A preview pane on the right shows the selected download's picture and details (View → Preview pane, Alt+P).
- Simple options: the file's name, where to save it, a folder per website, and whether to show **Download complete**.
- Screen recorder, audio recorder and video editor.

**Updates**
- 7.1 updates itself from a list signed with our release key, as 7.0 did. 7.0 moves up to 7.1 by itself.
