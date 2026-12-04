# Chrome Web Store listing: Glyph for Google Meet

Status: draft, 2026-12-05. Not submitted.

## Package
- Build: `extension/meet/store/package.sh` writes `extension/meet/store/dist/glyph-meet-<version>.zip` (manifest, js, html, icons; no README, no store/).
- Bump `version` in `manifest.json` for every resubmission.

## Manifest check (MV3)
| Item | State |
|---|---|
| manifest_version 3, service worker background | OK |
| Permissions | `storage` only. Minimal. |
| Host permission `http://127.0.0.1:47821/*` | Needed; justify (below). Loopback only, no remote host. |
| Content script `https://meet.google.com/*` | Narrow match, OK. No `<all_urls>`, no `tabs`, no `scripting`. |
| Icons 16/48/128 | Fixed 5 Dec: added icon16.png and icon48.png (resized with sips), `action.default_icon` set. |
| homepage_url | Added `https://oltaflock.ai/glyph` (page must exist before submitting). |
| Remote code | None. All JS ships in the package. |
| Store icon | Use the 128 px icon; Google recommends 96x96 artwork inside 128 with transparent padding. Re-export from the brand kit if the current one fills edge to edge. |

## Listing text
**Title:** Glyph for Google Meet

**Short description (max 132 chars):**
Puts real speaker names in your Glyph meeting notes. Reads Meet captions locally and talks only to the Glyph app on your Mac.

**Long description:**
Glyph is a Mac meeting notetaker by Oltaflock AI. This companion extension tells Glyph who is speaking during a Google Meet call, so your transcript and notes say "Priya" and "Sam" instead of "Speaker 2".

How it works
- On a Meet call it turns on Meet's live captions (hidden by default) and reads the speaker name on each caption block.
- When the speaker changes it sends the name and a timestamp to the Glyph app running on your own Mac (127.0.0.1).
- Glyph matches those names to its own transcript after the call.

Privacy
- Nothing is sent to Oltaflock or any server. The only destination is the Glyph app on the same computer.
- Caption text is not stored or sent. Only speaker display names and times.
- Works only on meet.google.com.

Requires the Glyph Mac app (glyph licence sold separately at oltaflock.ai/glyph). Chrome, Edge, Arc and Brave on macOS.

**Category:** Productivity (Workflow and planning, or Communication if offered)
**Language:** English

## Single purpose statement
Glyph for Google Meet has one purpose: to label speakers in Glyph meeting notes by sending the name of the current Google Meet speaker to the Glyph Mac app on the user's own computer.

## Permission justifications
- **storage:** Saves the user's one setting (whether captions stay hidden) and the connection state shown in the popup.
- **Host permission http://127.0.0.1:47821/\*:** The Glyph desktop app listens on this loopback port. The extension posts speaker-change events here and pings it to show "Connected". This address is the user's own machine; no remote host is contacted.
- **Content script on https://meet.google.com/\*:** Required to read the speaker name from Meet's caption area and switch captions on. It runs only on Meet pages.
- **Remote code:** No, I am not using remote code.

## Privacy practices tab (data-use disclosure)
- Data collected: **Personally identifiable information** (speaker display names as shown in Meet). Tick also **Website content** if the reviewer form treats caption DOM as content; we read it but keep only the name. Nothing else (no auth, location, history, activity, financial, health data).
- Use: sent only to the Glyph app on 127.0.0.1 to label notes. Never sent to Oltaflock or third parties.
- Certify all three: not sold to third parties; not used for unrelated purposes; not used for creditworthiness or lending.
- Privacy policy URL: https://oltaflock.ai/glyph/privacy (from `privacy-policy.md`).

## Screenshots (1280x800 PNG, 1 to 5)
1. Meet call with the popup open: "Glyph app: Connected", "Captions found: Yes", "Speaking now: <name>".
2. Glyph Mac app transcript with real names on each line after the call.
3. Glyph notes view showing action items attributed by name.
4. Popup settings (hide captions toggle).
5. Simple diagram: Meet tab -> 127.0.0.1 -> Glyph app, "nothing leaves your Mac".
Use test accounts with fake names; no client faces or names. Optional small promo tile 440x280.

## Submission steps
1. Go to https://chrome.google.com/webstore/devconsole and sign in with the Oltaflock Google account (not a personal one).
2. Register as developer: pay the one-time fee (US$5 per Google's docs; confirm on the registration screen). Choose a trader account (business) and enter Oltaflock AI LLP details; verify the contact email.
3. Run `extension/meet/store/package.sh`; click **New item**, upload the zip.
4. Fill Store listing (text above, icon, screenshots), Privacy practices (above), Distribution: Public or Unlisted. Suggest **Unlisted** for v1 so only Glyph buyers get the link.
5. Submit for review. Most items clear in a few days; host permissions and content scripts can push it past a week. Google says most reviews finish within 3 weeks.
6. After approval, put the store link in the Glyph app onboarding and README.

Sources: [Register your developer account](https://developer.chrome.com/docs/webstore/register), [Chromium blog on the $5 fee](https://blog.chromium.org/2020/03/new-developer-dashboard-and.html), [Developer agreement](https://developer.chrome.com/webstore/terms).
