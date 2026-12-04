# Glyph for Google Meet

Status: **exploring** (built 5 Dec 2026, needs a first real Meet call)

Chrome extension that tells the Glyph Mac app who is speaking in Google Meet,
so transcripts and notes carry real names instead of "Them" / "Speaker 2".

## How it works
1. On a Meet call it switches Meet's live captions on (hidden from view by
   default; untick in the popup to see them). Meet names the speaker on
   every caption block.
2. Each time the speaker changes it posts `{t, name, self}` to Glyph at
   `http://127.0.0.1:47821/meet/events`. Nothing leaves the Mac.
3. When a recording stops, Glyph saves the events beside the WAV
   (`rec-<ts>.meet.json`). After transcription each line takes the name that
   was speaking at that time (`rec-<ts>.names.json`), and notes use the names.

## Install (developer mode)
1. Chrome → `chrome://extensions` → turn on **Developer mode**.
2. **Load unpacked** → choose this folder (`extension/meet`).
3. Pin it. On a Meet call the popup should show *Glyph app: Connected* and
   *Captions found: Yes*, and *Speaking now* should follow whoever talks.

## Limits
- Chrome-family browsers only (Chrome, Arc, Edge, Brave); not Safari.
- Meet changes its markup sometimes; selectors use roles / aria labels /
  structure, not class names, to survive that. If *Speaking now* stays "—"
  while captions show, the caption reader needs updating.
- Hindi speech: caption *text* may be poor, but only the speaker *name* is used.
