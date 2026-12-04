// Relays speaker changes from the Meet tab to the Glyph app on this Mac
// (127.0.0.1 only). Keeps a small status for the popup.
const GLYPH = "http://127.0.0.1:47821";

async function post(body) {
  try {
    const r = await fetch(`${GLYPH}/meet/events`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    const j = await r.json();
    return { glyph: true, recording: !!j.recording };
  } catch {
    return { glyph: false, recording: false };
  }
}

chrome.runtime.onMessage.addListener((msg, _sender, reply) => {
  if (msg?.type === "meet-events") {
    post({ events: msg.events ?? [], participants: msg.participants ?? [] }).then(async (st) => {
      await chrome.storage.session.set({
        status: {
          ...st,
          inCall: true,
          speaker: msg.events?.at(-1)?.name ?? (await chrome.storage.session.get("status")).status?.speaker ?? null,
          captions: msg.captions ?? null,
          at: Date.now(),
        },
      });
      reply(st);
    });
    return true; // async reply
  }
  if (msg?.type === "ping") {
    fetch(`${GLYPH}/meet/ping`)
      .then((r) => r.json())
      .then((j) => reply({ glyph: true, recording: !!j.recording }))
      .catch(() => reply({ glyph: false, recording: false }));
    return true;
  }
});
