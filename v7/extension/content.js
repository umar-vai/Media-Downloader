(() => {
  if (window.__mediaDownloaderConnector) return;
  window.__mediaDownloaderConnector = true;
  const api = typeof browser !== "undefined" ? browser : chrome;
  const MIN_W = 200, MIN_H = 110, HIDE_AFTER = 2600;

  // Alt+click on a link: the browser keeps that download (Media Downloader does not take it).
  document.addEventListener("click", event => {
    if (!event.altKey) return;
    const link = event.target && event.target.closest ? event.target.closest("a[href]") : null;
    if (link) { try { api.runtime.sendMessage({type: "md-bypass"}); } catch (e) {} }
  }, true);

  // The background may ask this frame to read a playlist that only the player's origin can load.
  // Firefox/Zen: content.fetch() runs as the page (its Origin, Referer and cookies); the plain
  // fetch() of a content script runs as the extension and many player CDNs refuse that.
  const pageFetch = (typeof content !== "undefined" && content && typeof content.fetch === "function")
    ? content.fetch.bind(content) : fetch;
  api.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
    if (msg && msg.type === "md-fetch") {
      pageFetch(msg.url, {credentials: "include"}).then(r => r.ok ? r.text() : "").then(text => sendResponse({text}), () => sendResponse({text: ""}));
      return true;
    }
    if (msg && msg.type === "md-autoplay") {
      // The app asked this tab to find the stream: start the player muted.
      const videos = Array.from(document.querySelectorAll("video"));
      for (const v of videos) {
        try { v.muted = true; if (v.paused) Promise.resolve(v.play()).catch(() => {}); } catch (e) {}
      }
      if (!videos.length || videos.every(v => v.paused)) {
        const selectors = [".jw-icon-display", ".jw-display-icon-container", ".vjs-big-play-button",
          ".plyr__control--overlaid", ".art-control-play", ".play-button", ".play-btn", "[aria-label*=play i]"];
        for (const s of selectors) {
          const el = document.querySelector(s);
          if (el) { try { el.click(); } catch (e) {} break; }
        }
      }
    }
  });

  let enabled = false, host = null, root = null, button = null, menu = null, note = null;
  let target = null, shownUntil = 0, menuOpen = false, timer = 0, lastMove = 0, count = 0;
  let pointerX = -1, pointerY = -1, pointerAt = 0;
  let medias = [];

  // ---------------------------------------------------------------- the video's own link
  // Facebook, Instagram, YouTube, X, TikTok... stream videos in small byte-range pieces
  // (often video and audio apart), which cannot be downloaded as one file. Their own link
  // (the reel/post/watch page) can: the app reads it and lists every quality with sound.
  const SITES = [
    {re: /(^|\.)youtube(-nocookie)?\.com$|(^|\.)youtu\.be$/, link: /\/watch\?(.*&)?v=|\/shorts\/|\/live\/|\/embed\//, page: /\/watch\?|\/shorts\/|\/live\/|\/embed\//},
    {re: /(^|\.)facebook\.com$|(^|\.)fb\.watch$/, link: /\/reel\/\d|\/videos\/|\/watch\/?\?v=|\/share\/[rv]\/|story_fbid=|\/posts\//, page: /\/reel\/\d|\/videos\/|\/watch\/?\?v=|story_fbid=/},
    {re: /(^|\.)instagram\.com$/, link: /\/(p|reel|reels|tv)\/[\w-]+/, page: /\/(p|reel|reels|tv)\/[\w-]+/},
    {re: /(^|\.)(twitter|x)\.com$/, link: /\/status\/\d+/, page: /\/status\/\d+/},
    {re: /(^|\.)tiktok\.com$/, link: /\/video\/\d+|\/photo\/\d+/, page: /\/video\/\d+/},
    {re: /(^|\.)threads\.(net|com)$/, link: /\/post\/[\w-]+/, page: /\/post\/[\w-]+/},
    {re: /(^|\.)reddit\.com$/, link: /\/comments\/\w+/, page: /\/comments\/\w+/},
    {re: /(^|\.)eporner\.com$/, link: /\/(video-|hd-porn\/)\w+/, page: /^\/(video-|hd-porn\/|embed\/)\w+/},
    {re: /(^|\.)xvideos\d*\.com$|(^|\.)xnxx\.com$/, link: /\/video[.\d]\w*/, page: /^\/video[.\d]\w*/},
    {re: /(^|\.)xhamster\d*\.(com|desi)$/, link: /\/videos\/[\w-]+/, page: /^\/videos\/[\w-]+/},
    {re: /(^|\.)pornhub\.(com|org)$/, link: /\/view_video\.php\?viewkey=/, page: /^\/view_video\.php\?viewkey=/, pageOnly: true},
    {re: /(^|\.)spankbang\.com$/, link: /\/\w+\/video\//, page: /^\/\w+\/video\//},
    {re: /(^|\.)(vimeo|dailymotion|twitch|bilibili|pinterest|linkedin|rumble|streamable|vk|ok|soundcloud|bitchute|9gag|imgur|tumblr|snapchat|likee|kick)\.(com|tv|ru|be|tw)$/, link: null, page: null},
  ];

  const FEED_ITEMS = "ytd-rich-item-renderer, ytd-video-renderer, ytd-compact-video-renderer, ytd-reel-item-renderer, ytd-playlist-panel-video-renderer";

  // A chat (Instagram's Direct, Facebook's Messenger): its address is no video's own page, and
  // the video plays from a blob: the tracks the browser fetched are the way (background.js).
  function chatPage() {
    const h = location.hostname.toLowerCase(), p = location.pathname;
    return (/(^|\.)instagram\.com$/.test(h) && /^\/direct\//.test(p))
      || (/(^|\.)(facebook|messenger)\.com$/.test(h) && /^\/(messages|t)\//.test(p));
  }

  function siteFor(host) {
    return SITES.find(site => site.re.test(host)) || null;
  }
  // Signed CDN streams cannot be downloaded by the app: only the video's own link is offered.
  function pageOnly() {
    const site = siteFor(location.hostname.toLowerCase());
    return !!(site && site.pageOnly);
  }

  function videoLink(el) {
    const site = siteFor(location.hostname.toLowerCase());
    const here = location.href.split("#")[0];
    if (!site) return {url: here, known: false};
    // On a video's own page (a watch page, a reel, a post, an embed) the address is the link,
    // unless this video is one of the previews in a list on that page.
    const inList = el && el.closest && el.closest(FEED_ITEMS);
    if (!site.link || (site.page && site.page.test(location.pathname + location.search) && !inList)) {
      return {url: here, known: true};
    }
    // Feeds show many videos: take the link of the post that holds this one.
    let node = el;
    for (let depth = 0; node && depth < 25; depth++, node = node.parentElement) {
      const anchors = node.querySelectorAll ? node.querySelectorAll("a[href]") : [];
      for (const a of anchors) {
        const href = a.href || "";
        if (site.link.test(href) && !/[?&](comment_id|reply_comment_id)=/.test(href)) {
          try { const u = new URL(href, location.href); u.hash = ""; return {url: u.href, known: true}; } catch (e) {}
        }
      }
    }
    return {url: here, known: true};
  }

  function ask(message) {
    return new Promise(resolve => {
      try { Promise.resolve(api.runtime.sendMessage(message)).then(resolve, () => resolve(null)); }
      catch (e) { resolve(null); }
    });
  }

  function collect() {
    const found = Array.from(document.querySelectorAll("video, audio"));
    medias = found;
  }

  // ---------------------------------------------------------------- links written in the page
  // Like IDM/NDM: many players have their file or playlist in the HTML, so it is listed as
  // soon as the page loads instead of waiting for the player to request it.
  const MEDIA_LINK_RE = /\.(m3u8|mpd|mp4|webm|mkv|mov|m4v|m4a|mp3|ogg|opus|flac|wav)(\?|#|$)/i;
  const SCRIPT_PLAYLIST_RE = /https?:\\?\/\\?\/[^"'\s<>()]+?\.(?:m3u8|mpd)(?:\?[^"'\s<>()]*)?/gi;
  // The same without its site: "/hls/master.m3u8" or "//cdn.site/master.m3u8", in quotes.
  const SCRIPT_PATH_RE = /["'`](?:\\?\/){1,2}[^"'`\s<>(){}]+?\.(?:m3u8|mpd)(?:\?[^"'`\s<>()]*)?(?=\\?["'`])/gi;
  const DATA_ATTRS = ["data-src", "data-url", "data-file", "data-video", "data-video-src", "data-stream", "data-hls", "data-source",
    "data-setup", "data-config", "data-options", "data-player", "data-item"];
  const reported = new Set();
  // As written in a script or an attribute ("https:\/\/a\/b.m3u8?x=1\u0026y=2"): unescaped.
  // A sign left escaped makes a signed address wrong, and its playlist unreadable.
  function absolute(url) {
    const plain = String(url).replace(/\\+u([0-9a-f]{4})/gi, (all, code) => String.fromCharCode(parseInt(code, 16)))
      .replace(/\\+\//g, "/").replace(/\\+$/, "").replace(/&amp;/g, "&");
    try { return new URL(plain, location.href).href; } catch (e) { return ""; }
  }
  function playlistsIn(text) {
    return (text.match(SCRIPT_PLAYLIST_RE) || []).concat((text.match(SCRIPT_PATH_RE) || []).map(m => m.slice(1)));
  }
  function scanPage() {
    if (!enabled) return;
    const urls = [];
    const add = url => {
      const href = absolute(url || "");
      if (href && /^https?:/i.test(href) && MEDIA_LINK_RE.test(href) && !reported.has(href)) { reported.add(href); urls.push(href); }
    };
    for (const el of document.querySelectorAll("video[src], audio[src], video source[src], audio source[src]")) {
      const player = el.closest("video, audio");
      if (player && player.tagName === "VIDEO") {
        // Thumbnail hover previews are small videos too: only real players count.
        const r = player.getBoundingClientRect();
        if (r.width < MIN_W || r.height < MIN_H) continue;
      }
      add(el.getAttribute("src"));
    }
    for (const el of document.querySelectorAll('meta[property="og:video"], meta[property="og:video:url"], meta[property="og:video:secure_url"], meta[name="twitter:player:stream"], meta[itemprop="contentUrl"]')) {
      add(el.getAttribute("content"));
    }
    for (const el of document.querySelectorAll('script[type="application/ld+json"]')) {
      const found = (el.textContent || "").match(/"contentUrl"\s*:\s*"[^"]+"/g) || [];
      for (const item of found) add(item.replace(/^"contentUrl"\s*:\s*"/, "").replace(/"$/, ""));
    }
    for (const el of document.querySelectorAll("script:not([src])")) {
      const text = el.textContent || "";
      if (text.length > 400000 || !/m3u8|mpd/i.test(text)) continue;
      for (const m of playlistsIn(text)) add(m);
    }
    // Players set up by an attribute: data-src="....m3u8", data-setup='{"sources": [...]}'.
    for (const el of document.querySelectorAll(DATA_ATTRS.map(a => `[${a}*=".m3u8"],[${a}*=".mpd"]`).join(","))) {
      for (const a of DATA_ATTRS) {
        const text = el.getAttribute(a) || "";
        if (!/\.(m3u8|mpd)/i.test(text)) continue;
        if (/[{\["']/.test(text)) { for (const m of playlistsIn(text)) add(m); } else add(text.trim());
      }
    }
    if (urls.length) ask({type: "md-found", urls});
  }

  // ---------------------------------------------------------------- read qualities early
  const prefetched = new Set();
  let dwellTimer = 0;
  function prefetch(el) {
    if (!enabled) return;
    const video = videoLink(el);
    if (!video.known || prefetched.has(video.url)) return;
    if (chatPage() && video.url === location.href.split("#")[0]) return;
    const site = siteFor(location.hostname.toLowerCase());
    // A feed page where this video has no link of its own: nothing to read yet.
    if (site && site.link && video.url === location.href.split("#")[0]
        && !(site.page && site.page.test(location.pathname + location.search))) return;
    prefetched.add(video.url);
    const analyze = () => ask({type: "md-analyze", url: video.url, pageUrl: location.href, prefetch: true}).then(r => {
      if (!r || !r.ok) prefetched.delete(video.url);
    });
    if (pageOnly() && video.url === location.href.split("#")[0]) {
      pageQualities().then(list => {
        if (list.length) publishCount(list.length);
        else { prefetched.delete(video.url); analyze(); }
      });
      return;
    }
    analyze();
  }

  function qualifies(el) {
    if (!el || !el.isConnected) return false;
    const r = el.getBoundingClientRect();
    if (el.tagName === "AUDIO") return el.controls && r.width >= 120 && r.height >= 20;
    if (r.width < MIN_W || r.height < MIN_H) return false;
    const style = getComputedStyle(el);
    return style.visibility !== "hidden" && style.display !== "none" && Number(style.opacity || 1) > 0.05;
  }

  function mediaAt(x, y) {
    let best = null, area = 0;
    for (const el of medias) {
      if (!qualifies(el)) continue;
      const r = el.getBoundingClientRect();
      if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom && r.width * r.height > area) { best = el; area = r.width * r.height; }
    }
    return best;
  }

  // The app's icon (v7/assets/logo/logo.svg), drawn here: a page's rules can't block it.
  const LOGO = `<svg viewBox="0 0 256 256" aria-hidden="true"><rect width="256" height="256" rx="58" fill="#0B1F17"/><g fill="#9AE66E">${
    [[41, 40], [67, 72], [93, 104], [119, 136], [145, 104], [171, 72], [197, 40]]
      .map(([x, h]) => `<rect x="${x}" y="44" width="18" height="${h}" rx="9"/>`).join("")
  }<rect x="56" y="200" width="144" height="18" rx="9"/></g></svg>`;

  function build() {
    host = document.createElement("md-download-button");
    host.style.cssText = "all:initial;position:fixed;left:0;top:0;width:0;height:0;z-index:2147483647;";
    root = host.attachShadow({mode: "open"});
    root.innerHTML = `
<style>
  :host{all:initial}
  *{box-sizing:border-box;font-family:"Segoe UI",system-ui,sans-serif}
  .btn,.menu,.note{--ease-out:cubic-bezier(.23,1,.32,1)}
  .menu{
    --field:#fff;--text:#1b1b1b;--muted:#636363;--line:#dcdcdc;--hover:#e5f1fb;--down:#cce4f7;
    --accent:#0078d4}
  @media (prefers-color-scheme:dark){.menu{
    --field:#2b2b2b;--text:#f0f0f0;--muted:#b0b0b0;--line:#3d3d3d;--hover:#333b44;--down:#19344f;
    --accent:#4f9be8}}
  /* The app's own icon and nothing else. Its pale edge keeps it readable on a dark picture. */
  .btn{position:fixed;width:34px;height:34px;border-radius:8px;cursor:pointer;user-select:none;
    box-shadow:0 0 0 1px rgba(255,255,255,.3),0 2px 8px rgba(0,0,0,.35);
    visibility:hidden;opacity:0;pointer-events:none;
    transition:opacity 150ms var(--ease-out),visibility 0s 150ms,transform 160ms var(--ease-out),box-shadow 120ms ease}
  .btn.on{visibility:visible;opacity:1;pointer-events:auto;transition-delay:0s}
  .btn:active{transform:scale(.95)}
  .btn svg{display:block;width:100%;height:100%}
  /* What happened after a click: beside the icon for a moment. */
  .note{position:fixed;display:flex;align-items:center;height:34px;max-width:min(320px,calc(100vw - 60px));padding:0 12px;border-radius:8px;
    background:#0b1f17;color:#fff;font-size:13px;box-shadow:0 0 0 1px rgba(255,255,255,.3),0 2px 8px rgba(0,0,0,.35);
    visibility:hidden;opacity:0;pointer-events:none;transform:translateX(4px);
    transition:opacity 120ms var(--ease-out),transform 120ms var(--ease-out),visibility 0s 120ms}
  .note.on{visibility:visible;opacity:1;transform:none;transition-duration:180ms,180ms,0s;transition-delay:0s}
  .note span{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  /* Grows out of the button: from its top right corner. Leaves faster than it comes. */
  .menu{position:fixed;width:360px;max-width:calc(100vw - 16px);overflow:auto;border-radius:6px;background:var(--field);color:var(--text);
    border:1px solid var(--line);box-shadow:0 8px 24px rgba(0,0,0,.28);padding:4px;font-size:13px;
    visibility:hidden;opacity:0;pointer-events:none;transform:scale(.97);transform-origin:top right;
    transition:opacity 100ms var(--ease-out),transform 100ms var(--ease-out),visibility 0s 100ms}
  .menu.on{visibility:visible;opacity:1;pointer-events:auto;transform:none;transition-duration:150ms,150ms,0s;transition-delay:0s}
  .group{padding:8px 8px 6px;font-size:13px;font-weight:600;display:flex;justify-content:space-between;align-items:baseline;gap:12px}
  .group .name{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .group .meta{flex:none;max-width:45%;font-size:12px;font-weight:400;color:var(--muted);font-variant-numeric:tabular-nums;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .item{display:flex;justify-content:space-between;align-items:center;gap:10px;min-height:32px;padding:6px 8px;border-radius:4px;cursor:pointer}
  .item:active{background:var(--down)}
  .item.best .label{font-weight:600}
  .item.disabled{cursor:default;color:var(--muted)}
  .item.disabled:active{background:none}
  .label{white-space:nowrap;font-variant-numeric:tabular-nums}
  .detail{color:var(--muted);font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  .sep{height:1px;background:var(--line);margin:4px 8px}
  .muted{padding:8px;color:var(--muted);line-height:1.4}
  .btn:focus-visible{outline:2px solid #fff;outline-offset:2px}
  .item:focus-visible{outline:2px solid var(--accent);outline-offset:-2px}
  @media (hover:hover) and (pointer:fine){
    .btn:hover{box-shadow:0 0 0 1.5px rgba(255,255,255,.85),0 2px 10px rgba(0,0,0,.45)}
    .item:hover:not(.disabled,:active){background:var(--hover)}
  }
  @media (prefers-reduced-motion:reduce){
    .btn:active,.menu,.note{transform:none}
  }
</style>
<div class="btn" part="button" role="button" tabindex="0" aria-haspopup="menu" aria-label="Download with Media Downloader" title="Download with Media Downloader">${LOGO}</div>
<div class="note" role="status"><span></span></div>
<div class="menu" role="menu"></div>`;
    button = root.querySelector(".btn");
    menu = root.querySelector(".menu");
    note = root.querySelector(".note");
    for (const type of ["pointerdown", "mousedown", "mouseup", "click", "dblclick", "contextmenu", "touchstart"]) {
      host.addEventListener(type, e => e.stopPropagation());
    }
    button.addEventListener("click", e => { e.preventDefault(); menuOpen ? closeMenu() : openMenu(); });
    // The keyboard: Enter or Space presses what has the focus, and the page doesn't hear it.
    root.addEventListener("keydown", e => {
      const on = e.target.closest && e.target.closest(".btn,.item[tabindex]");
      if (!on || (e.key !== "Enter" && e.key !== " ")) return;
      e.preventDefault(); e.stopPropagation(); on.click();
    });
    mount();
  }

  function mount() {
    const fs = document.fullscreenElement || document.webkitFullscreenElement;
    const parent = fs && fs.tagName !== "VIDEO" ? fs : document.documentElement;
    if (host && host.parentNode !== parent) parent.appendChild(host);
  }

  function place() {
    if (!target || !qualifies(target)) return false;
    const r = target.getBoundingClientRect();
    const vw = document.documentElement.clientWidth || innerWidth;
    const bw = 34;
    const left = Math.max(4, Math.min(r.right - bw - 10, vw - bw - 4));
    const top = Math.max(4, r.top + 10);
    button.style.left = left + "px";
    button.style.top = top + "px";
    // Beside the icon, or beside it on the other side of a narrow player.
    const nw = note.offsetWidth;
    note.style.left = (left - nw - 8 >= 4 ? left - nw - 8 : Math.min(left + bw + 8, Math.max(4, vw - nw - 4))) + "px";
    note.style.top = top + "px";
    if (menuOpen) {
      const mw = Math.min(360, vw - 16);
      menu.style.left = Math.max(8, Math.min(left + bw - mw, vw - mw - 8)) + "px";
      menu.style.top = (top + 40) + "px";
      menu.style.maxHeight = Math.max(160, innerHeight - top - 56) + "px";
    }
    return true;
  }

  function show(el, ms) {
    if (!enabled || !el) return;
    if (!host) build();
    if (target !== el && menuOpen) closeMenu();
    target = el;
    shownUntil = Math.max(shownUntil, Date.now() + (ms || HIDE_AFTER));
    mount();
    if (place()) button.classList.add("on");
    if (!timer) timer = setInterval(tick, 200);
  }

  function hide() {
    if (button) { button.classList.remove("on"); note.classList.remove("on"); }
    closeMenu();
    clearInterval(timer); timer = 0; target = null;
  }

  function tick() {
    if (menuOpen) { if (!place()) hide(); return; }
    if (!place()) { hide(); return; }
    const now = Date.now();
    const r = target.getBoundingClientRect();
    const over = pointerX >= r.left && pointerX <= r.right && pointerY >= r.top && pointerY <= r.bottom;
    if (over && now - pointerAt < 6000) shownUntil = Math.max(shownUntil, now + 600); // stay while the pointer is on the player
    if (now > shownUntil) hide();
  }

  function setCount(n) {
    count = n || 0;
  }

  let noteTimer = 0;
  function flash(text, ms) {
    if (!button) return;
    clearTimeout(noteTimer);
    note.firstChild.textContent = text;
    note.title = text;
    note.classList.add("on");
    shownUntil = Date.now() + ms;
    if (target) place();
    noteTimer = setTimeout(() => note.classList.remove("on"), ms - 200);
  }

  function row(cls, label, detail) {
    const div = document.createElement("div");
    div.className = "item " + cls;
    div.setAttribute("role", "menuitem");
    if (/\bdisabled\b/.test(cls)) div.setAttribute("aria-disabled", "true"); else div.tabIndex = 0;
    const a = document.createElement("span"); a.className = "label"; a.textContent = label;
    const b = document.createElement("span"); b.className = "detail"; b.textContent = detail || "";
    div.append(a, b);
    return div;
  }

  async function send(message) {
    closeMenu();
    flash("Sending…", 15000);
    const result = await ask(message);
    if (result && result.ok) flash("✓ Sent", 2000);
    else flash((result && result.error) || "Could not send. Reload the page and try again.", 5000);
  }

  let renderSeq = 0;

  function groupHead(label, metaText) {
    const head = document.createElement("div");
    head.className = "group";
    const name = document.createElement("span"); name.className = "name"; name.textContent = label;
    const meta = document.createElement("span"); meta.className = "meta"; meta.textContent = metaText || "";
    head.append(name, meta);
    return head;
  }

  function fmtLength(sec) {
    sec = Math.round(Number(sec) || 0);
    if (!sec) return "";
    const h = Math.floor(sec / 3600), m = Math.floor((sec % 3600) / 60), s = sec % 60;
    return (h ? h + ":" + String(m).padStart(2, "0") : m) + ":" + String(s).padStart(2, "0");
  }

  // Titles: a site that hides its title makes the app answer "Untitled"; the tab title is
  // better, and a file named "Untitled" would clash with every other such video.
  const PLACEHOLDER_RE = /^(untitled( video)?|no title|video|media|browser media|media[ _]download|download|watch|player|embed|index|master|playlist|stream|videoplayback)$/i;
  function goodTitle(text) {
    text = String(text || "").replace(/\s+/g, " ").trim();
    return text && !PLACEHOLDER_RE.test(text) ? text.slice(0, 180) : "";
  }
  function pageTitle() {
    const meta = document.querySelector('meta[property="og:title"], meta[name="twitter:title"]');
    for (const raw of [document.title, meta && meta.getAttribute("content")]) {
      let text = String(raw || "").replace(/\s+/g, " ").trim();
      const parts = text.split(/\s+[-|–—]\s+/);
      if (parts.length > 1 && parts[parts.length - 1].length <= 30) text = parts.slice(0, -1).join(" - ");
      text = goodTitle(text.replace(/^\(\d+\)\s*/, "").replace(/^watch\s+/i, ""));
      if (text) return text;
    }
    return "";
  }
  function heightOf(label) {
    const m = /(\d{3,4})p\b/.exec(String(label || ""));
    return m ? Number(m[1]) : 0;
  }
  function sep() { return Object.assign(document.createElement("div"), {className: "sep"}); }

  // ---------------------------------------------------------------- qualities written in the page
  // Pornhub lists every quality of the video (a playlist link each) in the page's own player
  // settings ("mediaDefinitions"). Reading them here needs no network access from the app,
  // which some networks block for pornhub.com while the browser works.
  function parseMediaDefinitions(text) {
    const key = text.indexOf('"mediaDefinitions"');
    if (key < 0) return [];
    const start = text.indexOf("[", key);
    if (start < 0) return [];
    let depth = 0, inStr = false, esc = false, end = -1;
    for (let i = start; i < text.length; i++) {
      const ch = text[i];
      if (inStr) { if (esc) esc = false; else if (ch === "\\") esc = true; else if (ch === '"') inStr = false; continue; }
      if (ch === '"') inStr = true;
      else if (ch === "[") depth++;
      else if (ch === "]") { depth--; if (depth === 0) { end = i; break; } }
    }
    if (end < 0) return [];
    try { const list = JSON.parse(text.slice(start, end + 1)); return Array.isArray(list) ? list : []; }
    catch (e) { return []; }
  }

  // [{height, url}] best first, one per height; only playlist (HLS) entries.
  function qualityList(defs) {
    const byHeight = new Map();
    for (const d of defs) {
      if (!d || String(d.format || "").toLowerCase() !== "hls") continue;
      const url = String(d.videoUrl || "");
      if (!/^https?:\/\//i.test(url)) continue;
      const heights = (Array.isArray(d.quality) ? d.quality : [d.quality]).map(Number).filter(h => h > 0);
      for (const h of heights) if (!byHeight.has(h)) byHeight.set(h, url);
    }
    return [...byHeight.entries()].sort((a, b) => b[0] - a[0]).map(([height, url]) => ({height, url}));
  }

  async function pageQualities() {
    const here = location.href.split("#")[0];
    let list = [];
    for (const el of document.querySelectorAll("script:not([src])")) {
      const text = el.textContent || "";
      if (!text.includes("mediaDefinitions")) continue;
      list = qualityList(parseMediaDefinitions(text));
      if (list.length) break;
    }
    if (!list.length) {
      try {
        const r = await fetch(here, {credentials: "include"});
        list = qualityList(parseMediaDefinitions(await r.text()));
      } catch (e) {}
    }
    return list;
  }

  function publishCount(n) {
    if (n === count) return;  // an unchanged count must not echo back and redraw the menu
    setCount(n);
    ask({type: "md-qcount", n});
  }

  function localItems(list, title) {
    const here = location.href.split("#")[0];
    // Pornhub's CDN answers "request incorrect" (410/412) unless the Referer is just the site
    // ("https://www.pornhub.com/", what the browser's own player sends) and no Origin header is
    // present; the full page address as Referer, or an Origin, is refused.
    const base = {referer: location.origin + "/", pageUrl: here, title, kind: "media",
      headers: {"User-Agent": navigator.userAgent}};
    const top = list[0];
    return [{...base, url: top.url, quality: "Best available", best: true,
        label: "Best quality · " + top.height + "p", detail: "Highest resolution this video offers"},
      ...list.map(q => ({...base, url: q.url, quality: q.height + "p", label: q.height + "p", detail: ""}))];
  }

  // ---------------------------------------------------------------- qualities without playing
  // Some players ask for the video's playlist only once it plays, and some playlists written in
  // the page can't be read as they are. When the menu opens on such a video, the qualities are
  // looked for: the playlist again, then the app reads the page, then the player is started
  // muted for a moment, stopped as soon as its playlist is caught, and put back as it was.
  let finding = null;   // {target, page, done, stopped, analysis}

  const usable = g => !g.drm && !g.items.every(i => i.disabled);
  const everyQuality = groups => groups.some(g => g.master && usable(g));
  const wait = ms => new Promise(resolve => setTimeout(resolve, ms));

  // The best of what was caught: every quality, then what could be read, then the rest.
  function bestStream(groups) {
    return groups.find(g => usable(g) && g.master) || groups.find(g => usable(g) && (g.kind !== "hls" || g.read))
      || groups.find(usable) || groups[0] || null;
  }
  // Nothing yet, a playlist that couldn't be read, or one the player hasn't asked for itself.
  function unsure(stream) {
    return !stream || (!stream.drm && stream.kind === "hls" && !stream.master && (!stream.read || stream.inPage));
  }

  async function findQualities(url) {
    const job = finding = {target, page: location.href, done: false, stopped: false, analysis: null};
    try {
      const data = await ask({type: "md-reread"});
      if (job.stopped || everyQuality((data && data.groups) || [])) return;
      let app = null;
      const analysis = ask({type: "md-analyze", url, pageUrl: location.href}).then(r => { app = r; });
      const appFound = () => !!(app && app.ok && (app.qualities || []).length);
      await Promise.race([analysis, wait(3000)]);
      if (job.stopped || appFound()) return;
      await playForAMoment(job, appFound);
    } finally {
      job.done = true;
      if (menuOpen && finding === job && !job.stopped) renderMenu();
    }
  }

  const PLAY_BUTTONS = [".jw-icon-display", ".jw-display-icon-container", ".vjs-big-play-button", ".plyr__control--overlaid",
    ".art-control-play", ".play-button", ".play-btn", "[class*=big-play i]", "[class*=play-button i]", "button[aria-label*=play i]"];

  async function playForAMoment(job, appFound) {
    const video = job.target;
    if (!video || video.tagName !== "VIDEO" || !video.isConnected || !video.paused) return;
    const before = new Map([[video, {muted: video.muted, time: video.currentTime}]]);
    // Every video the player starts meanwhile stays silent (it may swap in a new element).
    const quiet = e => {
      const el = e.target;
      if (!(el instanceof HTMLMediaElement)) return;
      if (!before.has(el)) before.set(el, {muted: el.muted, time: 0});
      if (!el.muted) el.muted = true;
    };
    // The user takes over (presses play, seeks): the video is theirs from then on.
    let theirs = false;
    const took = e => {
      if (!e.isTrusted || e.composedPath().includes(host)) return;
      const r = video.getBoundingClientRect();
      if (e.type === "keydown" ? e.key === " " || e.key === "k"
        : e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom) theirs = true;
    };
    for (const type of ["play", "playing", "volumechange"]) document.addEventListener(type, quiet, true);
    for (const type of ["pointerdown", "keydown"]) document.addEventListener(type, took, true);
    try {
      video.muted = true;
      try { Promise.resolve(video.play()).catch(() => {}); } catch (e) {}
      const started = Date.now();
      let clicked = false, caughtAt = 0;
      while (Date.now() - started < 9000) {
        await wait(300);
        if (job.stopped || theirs || appFound()) return;
        const data = await ask({type: "md-menu"});
        const groups = (data && data.groups) || [];
        if (everyQuality(groups)) return;
        // One quality only: the playlist of all of them may still follow.
        if (groups.some(g => usable(g) && !g.inPage && (g.kind !== "hls" || g.read))) {
          caughtAt = caughtAt || Date.now();
          if (Date.now() - caughtAt > 2000) return;
        } else if (!clicked && Date.now() - started > 1500) {
          // This player starts only from its own button.
          clicked = true;
          for (let box = video.parentElement, i = 0; box && i < 5; box = box.parentElement, i++) {
            const el = box.querySelector(PLAY_BUTTONS.join(","));
            if (el) { try { el.click(); } catch (e) {} break; }
          }
        }
      }
    } finally {
      for (const type of ["play", "playing", "volumechange"]) document.removeEventListener(type, quiet, true);
      for (const type of ["pointerdown", "keydown"]) document.removeEventListener(type, took, true);
      for (const [el, was] of before) {
        try {
          if (!theirs) {
            el.pause();
            if (el.currentTime !== was.time && el.readyState > 0) el.currentTime = was.time;
          }
          el.muted = was.muted;
        } catch (e) {}
      }
    }
  }

  // One list for the video: the stream the player already loaded is shown at once (like
  // IDM/NDM); on video sites the app also reads the video's own link and its list replaces
  // the captured one only when it offers a higher quality. A failed lookup is shown only
  // when nothing was captured.
  async function renderMenu() {
    const seq = ++renderSeq;
    const data = await ask({type: "md-menu"});
    if (!menuOpen || seq !== renderSeq) return;
    menu.textContent = "";
    const groups = (data && data.groups) || [];
    const video = videoLink(target);
    // In a feed the captured streams may belong to another post: use them on the video's own page.
    const ownPage = !video.known || video.url === location.href.split("#")[0];
    const stream = ownPage && !pageOnly() ? bestStream(groups) : null;
    // Instagram / Facebook: a video opened over the feed or from a chat plays from a blob: and
    // the link found near it may be another post's. The tracks the browser is playing now are
    // this video: they are offered first, and a failed lookup no longer hides them.
    const metaSite = /(^|\.)(instagram|facebook|messenger)\.com$/i.test(location.hostname);
    const blobSrc = !!(target && /^blob:/i.test(target.currentSrc || target.src || ""));
    const playing = !stream && metaSite && blobSrc ? (groups.find(g => !g.drm && g.kind === "pair") || null) : null;
    let items = stream ? stream.items.slice() : (playing ? playing.items.slice() : []);
    let local = null;
    if (pageOnly() && ownPage) {
      const list = await pageQualities();
      if (!menuOpen || seq !== renderSeq) return;
      if (list.length) { local = list; publishCount(list.length); items = localItems(list, pageTitle()); }
    }
    const src = target && (target.currentSrc || target.src);
    if (!items.length && src && /^https?:/i.test(src) && !pageOnly()) {
      const audio = target.tagName === "AUDIO";
      items = [{url: src, referer: location.href, quality: "Best available", best: true, mode: audio ? "Audio" : "",
        label: (audio ? "Audio" : "Video") + " file", detail: ""}];
    }
    const inChat = (chatPage() && video.url === location.href.split("#")[0]) || (playing && !video.known);
    // Not a site the app knows, and not all is known yet: look (see findQualities), once.
    if (finding && (finding.target !== target || finding.page !== location.href)) { finding.stopped = true; finding = null; }
    const direct = items.length && !stream;   // the player's own file: nothing more to find
    const look = !video.known && !inChat && !direct && target && target.tagName === "VIDEO" && unsure(stream);
    if (look && !finding) findQualities(video.url);
    const searching = look && finding && !finding.done;
    if (stream && !stream.master && stream.kind === "hls" && items[0] && !heightOf(items[0].label) && target && target.videoHeight) {
      items[0] = {...items[0], label: items[0].label + " · " + target.videoHeight + "p"};
    }
    let host = "";
    try { host = new URL(video.url).hostname.replace(/^www\./, ""); } catch (e) {}
    const head = groupHead("", "");
    menu.appendChild(head);
    const body = document.createElement("div");
    menu.appendChild(body);
    let shownTitle = pageTitle() || goodTitle(stream && stream.title);
    const setTitle = (title, duration) => {
      if (title) shownTitle = title;
      head.firstChild.textContent = head.title = shownTitle || host || location.hostname;
      head.lastChild.textContent = [shownTitle ? host : "", fmtLength(duration)].filter(Boolean).join(" · ");
    };
    setTitle("", stream && stream.duration);

    const showItems = list => {
      body.textContent = "";
      for (const item of list) {
        const el = row((item.best ? "best " : "") + (item.disabled ? "disabled" : ""), item.label, item.detail);
        if (!item.disabled) el.addEventListener("click", () => send({type: "md-send", item: {...item, title: goodTitle(item.title) || shownTitle}}));
        body.appendChild(el);
      }
      place();
    };
    const capturedBest = Math.max(0, ...items.map(i => heightOf(i.label)));

    async function lookUp(waiting) {
      if (waiting) {
        body.textContent = "";
        const wait = document.createElement("div");
        wait.className = "muted";
        wait.textContent = "Finding qualities…";
        body.appendChild(wait);
        place();
      }
      const r = await ask({type: "md-analyze", url: video.url, pageUrl: location.href});
      if (!menuOpen || seq !== renderSeq) return;
      if (r && r.ok) {
        const title = goodTitle(r.title) || shownTitle;
        const base = {url: video.url, referer: location.href, pageUrl: video.url, title};
        const qualities = Array.isArray(r.qualities) ? r.qualities : [];
        if (pageOnly() && ownPage) setCount(qualities.length);
        const list = [{...base, quality: "Best available", best: true,
          label: "Best quality" + (qualities[0] ? " · " + qualities[0] : ""), detail: "video + audio"}];
        for (const q of qualities) list.push({...base, quality: q, label: q, detail: ""});
        list.push({...base, quality: "Best available", mode: "Audio", label: "Audio only", detail: "MP3"});
        if (playing && items.length) {
          // The playing video stays first; the link's qualities follow it.
          showItems(items.concat(list));
        } else if (!items.length || heightOf(list[0].label) > capturedBest) {
          setTitle(title, r.duration);
          showItems(list);
        } else {
          setTitle(title, (stream && stream.duration) || r.duration);
        }
        return;
      }
      if (items.length) return;  // the captured stream is enough: no error
      body.textContent = "";
      const fail = row("disabled", "Could not read this video", (r && r.error) || "");
      fail.title = (r && r.error) || "";
      body.appendChild(fail);
      const retry = row("", "Try again", "");
      retry.addEventListener("click", () => lookUp(true));
      body.appendChild(retry);
      const anyway = row("", "Send the link to the app anyway", "");
      anyway.addEventListener("click", () => send({type: "md-send", item: {url: video.url, referer: location.href,
        pageUrl: video.url, quality: "Best available", title: shownTitle}}));
      body.appendChild(anyway);
      if (metaSite && blobSrc) body.appendChild(row("disabled", "Or play the video for a moment", "then click the icon again: the video playing is caught"));
      place();
    }

    if (items.length && !(searching && !stream.read)) showItems(items);
    if (searching) {
      const more = document.createElement("div");
      more.className = "muted";
      more.textContent = items.length && stream.read ? "Looking for more qualities…" : "Finding qualities…";
      body.appendChild(more);
    } else if (inChat && !items.length) {
      body.textContent = "";
      body.appendChild(row("disabled", "Play the video for a moment", "then click the icon again: chat videos are caught while they play"));
    } else if (!inChat && !local && (video.known || !items.length || look)) lookUp(!items.length);
    menu.appendChild(sep());
    const page = row("foot", "Send page link instead", "app finds the best quality");
    page.addEventListener("click", () => send({type: "md-send-page"}));
    menu.appendChild(page);
    const block = row("foot", "Never show on this site", "");
    block.addEventListener("click", async () => { await ask({type: "md-block-site"}); enabled = false; hide(); });
    menu.appendChild(block);
    place();
  }

  function openMenu() {
    menuOpen = true;
    menu.classList.add("on");
    menu.textContent = "";
    const loading = document.createElement("div"); loading.className = "muted"; loading.textContent = "Loading…";
    menu.appendChild(loading);
    place();
    renderMenu();
  }

  function closeMenu() {
    menuOpen = false;
    if (finding && !finding.done) finding.stopped = true;
    finding = null;
    if (menu) menu.classList.remove("on");
    shownUntil = Date.now() + 1200;
  }

  function onMove(e) {
    const now = Date.now();
    pointerX = e.clientX; pointerY = e.clientY; pointerAt = now;
    if (now - lastMove < 80) return;
    lastMove = now;
    const el = mediaAt(e.clientX, e.clientY);
    if (el) {
      show(el);
      clearTimeout(dwellTimer);
      dwellTimer = setTimeout(() => { if (target === el) prefetch(el); }, 450);
    }
  }

  async function start() {
    let state = await ask({type: "md-hello"});
    // No answer at all: the browser has only just started and the extension is still loading.
    for (let i = 0; !state && i < 5; i++) { await wait(500 * (i + 1)); state = await ask({type: "md-hello"}); }
    enabled = !!(state && state.enabled);
    if (!enabled) { hide(); return; }
    collect();
    if (start.done) return;
    start.done = true;
    let pendingScan = 0, pendingPageScan = 0;
    new MutationObserver(() => {
      if (!pendingScan) pendingScan = setTimeout(() => { pendingScan = 0; collect(); }, 400);
      if (!pendingPageScan) pendingPageScan = setTimeout(() => { pendingPageScan = 0; scanPage(); }, 1200);
    }).observe(document.documentElement, {childList: true, subtree: true});
    if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", () => { collect(); scanPage(); }, {once: true});
    else scanPage();
    document.addEventListener("mousemove", onMove, {capture: true, passive: true});
    if (window === window.top) {
      // On a video's own page (a YouTube watch page, a reel...) read the qualities as soon as
      // the page opens, so the menu is ready on the first click instead of after 3-4 seconds.
      // Single-page sites change the address without a reload: check it every second.
      let lastPage = "";
      const early = () => {
        const here = location.href.split("#")[0];
        if (here === lastPage || !enabled) return;
        lastPage = here;
        const site = siteFor(location.hostname.toLowerCase());
        if (site && site.page && site.page.test(location.pathname + location.search)) prefetch(null);
      };
      early();
      setInterval(early, 1000);
    }
    document.addEventListener("playing", e => {
      if (!(e.target instanceof HTMLMediaElement)) return;
      collect();
      if (qualifies(e.target)) { show(e.target, 4000); prefetch(e.target); }
      scanPage();
    }, true);
    document.addEventListener("pointerdown", e => { if (menuOpen && !e.composedPath().includes(host)) closeMenu(); }, true);
    document.addEventListener("keydown", e => { if (e.key === "Escape" && menuOpen) closeMenu(); }, true);
    document.addEventListener("fullscreenchange", mount);
    document.addEventListener("webkitfullscreenchange", mount);
    addEventListener("scroll", () => { if (target) place(); }, {capture: true, passive: true});
    addEventListener("resize", () => { if (target) place(); });
    api.runtime.onMessage.addListener(msg => {
      if (!msg || msg.type !== "md-streams-changed") return;
      const grew = (msg.count || 0) > count;
      if (pageOnly()) {
        // The badge counts the qualities of this page's video, not the player's requests.
        const here = videoLink(target).url === location.href.split("#")[0];
        if (here && msg.count) setCount(msg.count);
        return;  // the list comes from the page itself: never rebuild it under the pointer
      }
      setCount(msg.count);
      if (menuOpen) renderMenu();
      else if (grew && target) show(target, 3000);
    });
    api.storage.onChanged.addListener((changes, area) => {
      if (area === "local" && (changes.blocked || changes.overlay)) start();
    });
    const data = await ask({type: "md-menu"});
    if (!pageOnly()) setCount(data && data.groups ? data.groups.filter(g => !g.items.every(i => i.disabled)).length : 0);
  }

  start();
})();
