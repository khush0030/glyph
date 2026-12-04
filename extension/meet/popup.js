const $ = (id) => document.getElementById(id);
const mark = (el, ok, yes, no) => {
  el.textContent = ok ? yes : no;
  el.className = ok ? "ok" : "bad";
};

chrome.runtime.sendMessage({ type: "ping" }, (st) => {
  mark($("glyph"), st?.glyph, "Connected", "Not running");
  mark($("rec"), st?.recording, "Yes", "No");
});
chrome.storage.session.get("status", ({ status }) => {
  const fresh = status && Date.now() - status.at < 30000;
  mark($("cap"), fresh && status.captions, "Yes", fresh ? "No" : "Not in a call");
  $("who").textContent = (fresh && status.speaker) || "—";
});
chrome.storage.local.get({ hideCaptions: true }, (v) => ($("hide").checked = v.hideCaptions));
$("hide").addEventListener("change", (e) => chrome.storage.local.set({ hideCaptions: e.target.checked }));
