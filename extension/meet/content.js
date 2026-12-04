// Glyph for Google Meet: reads who is speaking from Meet's live captions and
// sends speaker changes to the Glyph app. Captions are switched on (and,
// by default, hidden from view) because Meet only names speakers there.
// Meet's markup is obfuscated, so everything here keys off roles, aria
// labels and structure, never class names.
(() => {
  const NAME_MAX = 60;
  let lastName = null;
  let lastText = "";
  let lastSent = 0;
  let captionsTried = false;
  let hide = true;
  const participants = new Set();

  chrome.storage.local.get({ hideCaptions: true }, (v) => {
    hide = v.hideCaptions;
    applyHide();
  });
  chrome.storage.onChanged.addListener((c) => {
    if (c.hideCaptions) {
      hide = c.hideCaptions.newValue;
      applyHide();
    }
  });

  function applyHide() {
    let st = document.getElementById("glyph-hide-captions");
    if (!st) {
      st = document.createElement("style");
      st.id = "glyph-hide-captions";
      document.documentElement.appendChild(st);
    }
    // Keep the captions in the page (we read them) but out of sight.
    st.textContent = hide
      ? `[role="region"][aria-label*="aption" i]{opacity:0!important;pointer-events:none!important;}`
      : "";
  }

  const inCall = () =>
    !!document.querySelector('[aria-label*="Leave call" i], [aria-label*="leave the call" i]');

  function captionsRegion() {
    return document.querySelector('[role="region"][aria-label*="aption" i]');
  }

  // Turn captions on once per call, by the captions button.
  function ensureCaptions() {
    if (captionsTried || captionsRegion()) return;
    const btn = [...document.querySelectorAll("button[aria-label]")].find((b) =>
      /turn on captions|captions \(c\)|show captions/i.test(b.getAttribute("aria-label") || "")
    );
    if (btn && btn.getAttribute("aria-pressed") !== "true") {
      btn.click();
      captionsTried = true;
    }
  }

  // Short visible text leaves under `el`, in order.
  function leaves(el) {
    const out = [];
    const walk = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    let n;
    while ((n = walk.nextNode())) {
      const t = n.textContent.trim();
      if (t) out.push({ node: n, text: t });
    }
    return out;
  }

  // The newest caption block's speaker + text. Each block shows an avatar
  // image, the speaker's name, then the words.
  function currentCaption(region) {
    const imgs = region.querySelectorAll("img");
    const img = imgs[imgs.length - 1];
    if (!img) return null;
    let block = img.parentElement;
    // Climb until the block holds both a name and some words.
    for (let i = 0; i < 4 && block && leaves(block).length < 2; i++) block = block.parentElement;
    if (!block) return null;
    const ls = leaves(block);
    const name = ls.find((l) => l.text.length <= NAME_MAX)?.text;
    if (!name) return null;
    const text = ls.filter((l) => l.text !== name).map((l) => l.text).join(" ");
    return { name, text };
  }

  function collectParticipants() {
    document.querySelectorAll("[data-participant-id]").forEach((tile) => {
      const name = leaves(tile).find((l) => l.text.length <= NAME_MAX && !/^\d/.test(l.text))?.text;
      // Your own tile reads "Name (You)": not a participant to name.
      if (name && !/^you$/i.test(name) && !/\(you\)\s*$/i.test(name)) participants.add(name);
    });
  }

  function send(events) {
    try {
      chrome.runtime.sendMessage({
        type: "meet-events",
        events,
        participants: [...participants],
        captions: !!captionsRegion(),
      });
    } catch {
      /* extension reloaded; page refresh fixes it */
    }
  }

  function tick() {
    if (!inCall()) return;
    ensureCaptions();
    collectParticipants();
    const region = captionsRegion();
    const cap = region && currentCaption(region);
    const now = Date.now();
    if (cap) {
      const isSelf = /^you$/i.test(cap.name);
      if (isSelf === false) participants.add(cap.name);
      const changed = cap.name !== lastName;
      // Same speaker still talking: refresh every 5 s so their span stays alive.
      const talking = cap.text !== lastText && now - lastSent > 5000;
      if (changed || talking) {
        send([{ t: now, name: isSelf ? "You" : cap.name, self: isSelf }]);
        lastSent = now;
      }
      lastName = cap.name;
      lastText = cap.text;
    } else if (now - lastSent > 15000) {
      send([]); // keep participants + status fresh
      lastSent = now;
    }
  }

  setInterval(tick, 400);
  applyHide();
})();
