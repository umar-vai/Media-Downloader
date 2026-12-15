const api = typeof browser !== "undefined" ? browser : chrome;
const token = document.getElementById("token");
const overlay = document.getElementById("overlay");
const blocked = document.getElementById("blocked");
const capture = document.getElementById("capture");
const types = document.getElementById("types");
const minsize = document.getElementById("minsize");
const DEFAULT_TYPES = "zip rar 7z tar gz tgz bz2 xz iso img bin exe msi msix apk dmg deb rpm pdf doc docx " +
  "xls xlsx ppt pptx epub torrent mp4 mkv webm mov avi wmv flv m4v 3gp mp3 m4a aac flac wav ogg opus wma";
api.runtime.sendMessage({type: "ping"}).then(r => {
  const text = document.getElementById("pairstate");
  api.storage.local.get("token").then(d => {
    if (r && r.port && d.token) text.textContent = "Connected to Media Downloader. Downloads are handed over automatically.";
    else if (d.token) text.textContent = "Paired. Start Media Downloader to use it (the browser downloads normally meanwhile).";
    else text.textContent = "Not paired yet: in Media Downloader choose Help → Install browser extension, then reload this extension.";
  });
}).catch(() => {});
api.storage.local.get(["token", "overlay", "blocked", "capture", "captureTypes", "minSizeKb"]).then(d => {
  token.value = d.token || "";
  overlay.checked = d.overlay !== false;
  blocked.value = d.blocked || "";
  capture.checked = d.capture !== false;
  types.value = typeof d.captureTypes === "string" ? d.captureTypes : DEFAULT_TYPES;
  minsize.value = String(Math.max(0, Number(d.minSizeKb) || 0));
});
document.getElementById("resettypes").onclick = () => { types.value = DEFAULT_TYPES; };
document.getElementById("save").onclick = async () => {
  await api.storage.local.set({token: token.value.trim(), overlay: overlay.checked, blocked: blocked.value.trim(),
                               capture: capture.checked, captureTypes: types.value.trim(),
                               minSizeKb: Math.max(0, Number(minsize.value) || 0)});
  document.getElementById("state").textContent = "Saved.";
};
