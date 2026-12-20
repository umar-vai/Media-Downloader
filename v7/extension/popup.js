const api = typeof browser !== "undefined" ? browser : chrome;
const msg = document.getElementById("msg");
async function send(message) {
  msg.className = "";
  msg.textContent = "Sending...";
  const r = await api.runtime.sendMessage(message);
  msg.textContent = r && r.ok ? "Added to Media Downloader." : (r && r.error) || "Could not send it. Is Media Downloader running?";
  msg.className = r && r.ok ? "good" : "bad";
}
(async () => {
  const [tab] = await api.tabs.query({active: true, currentWindow: true});
  if (!tab) return;
  document.getElementById("page").onclick = () => send({type: "md-send-page", url: tab.url});
  const site = document.getElementById("site");
  const state = await api.runtime.sendMessage({type: "md-site-state", url: tab.url});
  if (state && state.host) site.textContent = state.blocked ? `Blocked on ${state.host} (edit in options)` : `Never use on ${state.host}`;
  site.onclick = async () => {
    if (state && state.blocked) { api.runtime.openOptionsPage(); return; }
    await api.runtime.sendMessage({type: "md-block-site", url: tab.url});
    site.textContent = "Blocked. Reload the page.";
  };
  const data = await api.runtime.sendMessage({type: "md-menu", tabId: tab.id});
  const list = document.getElementById("list");
  if (!data || !data.groups || !data.groups.length) return;
  list.textContent = "";
  // One list: the stream the page is playing (the master playlist with every quality first).
  if (/(^|\.)pornhub\.(com|org)$/.test(new URL(tab.url).hostname)) return;  // signed CDN streams: use "Send this page"
  const groups = data.groups;
  const best = groups.find(g => !g.drm && g.master) || groups.find(g => !g.drm) || groups[0];
  for (const group of [best]) {
    const head = document.createElement("div");
    head.className = "group now";
    const a = document.createElement("span"); a.textContent = "Download";
    const b = document.createElement("span"); b.textContent = group.meta;
    head.append(a, b);
    list.appendChild(head);
    for (const item of group.items) {
      const button = document.createElement("button");
      button.className = "item";
      const label = document.createElement("span"); label.textContent = item.label;
      const detail = document.createElement("small"); detail.textContent = item.detail || "";
      button.append(label, detail);
      if (item.disabled) button.disabled = true;
      else button.onclick = () => send({type: "md-send", item, pageUrl: tab.url, title: tab.title});
      list.appendChild(button);
    }
  }
})();
