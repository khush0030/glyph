# Google OAuth app verification for Glyph

Status: draft, 2026-12-05. Nothing submitted.

## Why
The consent screen is in **Testing**, so Google expires refresh tokens after 7 days and caps users at 100 test users. Moving to **In production** fixes the expiry, but with sensitive scopes users see the "Google hasn't verified this app" warning until verification passes.

## Scopes Glyph requests today
From `src-tauri/src/calendar/google.rs` line 28 (`SCOPE`), shared by Gmail (`src-tauri/src/gmail/mod.rs`):

| Scope | Used for | Class |
|---|---|---|
| `openid` | sign-in identity | Non-sensitive |
| `email` | show which account is connected | Non-sensitive |
| `https://www.googleapis.com/auth/calendar.readonly` | `calendarList` (minAccessRole=writer) + `calendars/{id}/events` | **Sensitive** |
| `https://www.googleapis.com/auth/gmail.send` | `users/me/messages/send` (email notes to attendees) | **Sensitive** (not restricted) |

**Restricted scopes: none.** `gmail.send` is listed by Google as Sensitive because it cannot read the mailbox. Restricted Gmail scopes are the read/modify ones (`gmail.readonly`, `gmail.modify`, `gmail.compose`, `mail.google.com`, etc.). So **no CASA security assessment** is needed today. Risk to watch: if anyone adds Gmail read, drafts (`gmail.compose`) or full-mail access later, Glyph becomes restricted, needs a yearly CASA assessment by a third-party lab (commonly quoted from roughly US$500 for tier 2 up to several thousand dollars per year) and a longer review. Keep Gmail to `gmail.send` only.

Sources: [Gmail API scopes](https://developers.google.com/workspace/gmail/api/auth/scopes), [Restricted scope verification](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification), [OAuth verification FAQ](https://support.google.com/cloud/answer/13463817), [Calendar API scopes](https://developers.google.com/workspace/calendar/api/auth) (verify calendar classification here before submitting).

### Minimum set and code changes (recommended, not made)
1. Replace `calendar.readonly` with the two granular read-only scopes `calendar.calendarlist.readonly` + `calendar.events.readonly` if the Calendar scopes page still offers them; they cover exactly the two endpoints used and read better to reviewers. Both are still sensitive, so this reduces risk, not cost. If they are unavailable, keep `calendar.readonly`.
2. Ask for `gmail.send` **incrementally**, only when the user first clicks "email notes" (`include_granted_scopes=true`). Calendar-only users then never see a Gmail consent line, and the existing "insufficient scope, reconnect" path in `gmail/mod.rs` already handles the upgrade.
3. Keep `openid email`.

## Consent screen (Google Auth Platform > Branding)
- App name: **Glyph** (not "Glyph by Oltaflock" unless the logo carries both)
- User support email: [glyph@oltaflock.ai, to create]
- App logo: 120x120 PNG, Glyph mark from the brand kit (logo triggers branding review; fine since we verify anyway)
- Home page: https://oltaflock.ai/glyph (must describe the app and link the privacy policy, hosted on a verified domain)
- Privacy policy: https://oltaflock.ai/glyph/privacy (`privacy-policy.md`; it already includes the Limited Use statement)
- Terms of service: https://oltaflock.ai/glyph/terms (optional, recommended)
- Authorised domains: `oltaflock.ai` (verify ownership in Google Search Console with the same Google account)
- Developer contact: Oltaflock admin email
- Audience: External, publishing status **In production**
- Client type: Desktop app (installed app, PKCE, loopback redirect; already what the code does)

## Scope justification text
- **calendar.readonly:** "Glyph is a desktop meeting notetaker. It reads the user's calendar list and upcoming events to show the next meeting, name the recording after the event title and list attendees in the notes. Glyph never creates, edits or deletes events. Data is stored only on the user's Mac and is never sent to our servers (we have none)."
- **gmail.send:** "After a meeting the user can click 'Email notes' to send the meeting summary to attendees from their own Gmail account. Glyph only sends the single message the user reviewed and approved. It does not read, search or store any mail. A narrower scope does not exist for sending."

## Demo video (2 to 3 min, YouTube Unlisted, English, real UI)
1. 0:00 Show the app name and OAuth client ID in Google Cloud console briefly (reviewers match it).
2. 0:15 Open Glyph, Settings > Connect Google. Show the full consent screen with the browser URL bar visible, including the client ID in the URL and both scopes listed.
3. 0:45 Calendar: show upcoming meetings populated from Google Calendar, attendees on an event. Say "read only, Glyph cannot change events."
4. 1:15 Record a short test meeting, stop, show notes titled from the event.
5. 1:45 Click Email notes, show the draft the user approves, send, then show it arriving in the recipient inbox. Say "Glyph cannot read the mailbox."
6. 2:20 Show where data lives (local folder) and Disconnect Google, which revokes the token.
Use a test Google account with fake meetings.

## Timeline and cost
- Brand verification: 2 to 3 business days.
- Sensitive scope verification: usually a few days to 4 to 6 weeks, with back-and-forth emails. Google fee: none.
- CASA: not required (no restricted scopes). Cost: US$0 as scoped today.
- Desktop/installed apps get no exemption from verification for sensitive scopes. Unverified apps in production work but show the warning and a 100-user lifetime cap on new users.

## Decision note: keep Google sign-in in v1?
Option A, **Mac Calendar only for v1** (EventKit): Mac Calendar already syncs Google accounts via System Settings > Internet Accounts. No OAuth, no verification, no 7-day expiry, works offline, and fits the local-first pitch. Loses: Gmail send (fallback: open a prefilled `mailto:` in Mail, or copy notes), and users who do not add Google to Internet Accounts.

Option B, keep Google sign-in and verify: better attendee emails and one-click send, but 1 to 6 weeks of review before launch, an "unverified app" warning until then, and ongoing obligation to re-verify on any scope change.

**Recommendation:** ship v1 with Mac Calendar as the default and `mailto:` for sending, hide Google sign-in behind a setting (or remove it), and start verification in parallel with the reduced scopes above. Turn Google sign-in back on when verification passes.
