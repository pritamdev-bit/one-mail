# One Mail: Project Plan

**One Mail** is a desktop app for **Windows, macOS and Linux** (no Electron) that shows email from many accounts in one unified inbox. *(App named "One Mail" on 2026-12-06; the working folder/repo is still `multi-email-client-app`.)*

> **Research update (2026-12-06):** Provider presets, Tauri guidance, and crate choices below were verified against primary sources (official provider docs, Tauri v2 docs, docs.rs/crates.io). Full evidence, citations, discrepancies (D1–D18), and still-unresolved items (U1–U11) are in [`research/provider-crates-tauri-verification.md`](research/provider-crates-tauri-verification.md). Facts marked **UNVERIFIED** in this plan were not settled by that research and must be confirmed before coding against them.

---

## 1. Goals and scope

**Goal:** Add several email accounts from different providers and read and send mail from all of them in one app.

**Accounts to support**

| Provider | Count (yours) | Login method |
|---|---|---|
| Gmail | 4 | **OAuth2** ("Sign in with Google", XOAUTH2) — decided 2026-12-06; Google discourages app passwords and may not offer them (see §4) |
| Zoho Mail | 1 | Account password, or app-specific password **only if 2FA is enabled** |
| Yahoo Mail | for users | App password (not available for all accounts) |
| iCloud Mail | for users | App-specific password (requires two-factor authentication) |
| Outlook.com (Outlook/Hotmail/Live) | for users | **OAuth2 only** — basic auth and app passwords disabled, cannot be re-enabled |

Gmail uses OAuth2 from Phase 1 (not app passwords): the app opens Google's browser sign-in, receives tokens via a loopback redirect, stores the refresh token (git-ignored `dev-oauth.json` for the Phase 1 spike; OS keychain from Phase 2), and logs in to IMAP/SMTP with SASL XOAUTH2. Caveat: while the Google OAuth app is in *Testing* mode, refresh tokens expire after 7 days — the user just signs in again. Publishing later requires Google's sensitive-scope verification for the `https://mail.google.com/` scope (§9/§12 Q4).

**Out of scope (decided):** Proton Mail. It has no public IMAP and needs a paid plan plus Proton Mail Bridge. *(Note: this rationale was not re-verified in the 2026-12-06 research — U10. The exclusion decision stands regardless.)*

**Non-goals for now:** calendar, contacts, AI features, mobile apps, Exchange/EWS, POP3.

---

## 2. The core idea (read this first)

Every provider above speaks **IMAP** (read mail) and **SMTP** (send mail). So the app needs **one mail engine** and many sets of account details, not one integration per provider.

```
Account configs ─► Sync engine (IMAP) ─► Local SQLite ─► UI (unified inbox)
                                      └► SMTP (sending)
```

- The **unified inbox** is just a database query across all accounts, sorted by date.
- Providers differ only in a few things: server addresses and security modes, how the user logs in (password vs app password vs OAuth2/XOAUTH2), username conventions (these can differ between IMAP and SMTP — see iCloud in §4), and small quirks/conditional setup steps. All of this lives in a **provider preset** (data, not code) — see the verified preset table in §4.
- The UI never talks to a mail server. It reads from the local database and sends commands to the backend.

---

## 3. Tech stack

| Layer | Choice | Why |
|---|---|---|
| App shell | **Tauri v2** (pin `tauri = "2"`) | No Electron. Uses the system webview, so the app is small. Targets Windows, macOS and Linux. A Tauri 3.0 alpha exists on crates.io — do not install the alpha from `max_version`; use the stable 2.x line (2.13.0 at research time) and re-check (D15). |
| UI | React + TypeScript | Matches your existing skills. `create-tauri-app` has an official React + TypeScript template. |
| UI build tool | **Vite** (decided) | Tauri needs static files. Vite + React + TS via `create-tauri-app` is the supported simple path. Next.js is possible only as a manual static export (`output: 'export'`, no SSR/API routes, no official template) and its Tauri guide is pinned to Next.js 14.2.3 — not chosen (D14). |
| Backend | Rust | Tauri's native side. Handles mail, storage and keychain. |
| Local DB | SQLite | One file, fast, works offline. Library choice (`rusqlite` vs `sqlx`) still open — see crates below. |
| Secrets | OS keychain via `keyring` | Passwords and tokens never go in the database. |

**Prerequisites (verified, Tauri v2 docs):** Rust via rustup (current stable) on all platforms; Node.js LTS for the JS frontend. Windows: Microsoft C++ Build Tools ("Desktop development with C++") + Edge WebView2 (preinstalled on Windows 10 1803+; VBSCRIPT only needed for MSI bundles). macOS: Xcode (launch once after installing). Linux: distro packages (Debian example: `libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`).

**Trade-off to accept:** the mail logic is in Rust. To keep Rust small, the backend only does **connect, fetch, store, send**. Everything else (layout, filtering, view state) stays in TypeScript.

**Crates (verified 2026-12-06 on docs.rs/crates.io — re-check against the versions Phase 0 actually installs):**

- IMAP: **`async-imap` 0.12.0** — preferred choice. Current, async; `Session::{select, fetch, uid_fetch, uid_search, uid_store, list, status, idle}` confirmed — covers Phase 3 incremental sync and Phase 5 IDLE. Pick the runtime feature matching the app runtime (`runtime-tokio` or `runtime-async-std`). (`imap` is **not** an equivalent alternative: stable 2.4.1 is from Jan 2021 and frozen; 3.x is alpha-only — D11.)
- Parsing messages: **`mail-parser` 1.0.4** — v1 API is `MessageParser::new().parse(raw)` → `Message` (`subject()`, `body_text(0)`, `text_body`/`html_body`/`attachments`); older remembered examples will not compile (D12). Its crates.io-listed `rust_version` (1.98) looks unusually high — re-check at install time (U5).
- Sending: **`lettre` 0.11.25** — `Message::builder()`, `SmtpTransport`/`AsyncSmtpTransport`, `Transport::send`. AUTH mechanisms include Plain, Login, and **Xoauth2** (needed for Phase 6); how a bearer token is passed through `Credentials` was not read — confirm before Phase 6 (U6).
- Keychain: **`keyring` 4.2.0** — v4 changed shape: enable the `v1` feature and use `keyring::v1::Entry` (`new`, `set_password`, `get_password`, `delete_credential`, `store_status`); use explicit `keyring::v1::Entry` paths because the crate root re-exports both `cli::*` and `v1::*`. Alternative for more store control: `keyring-core` + store crates (D10).
- Database: **`rusqlite` 0.43.0** (synchronous; plan for `spawn_blocking` inside Tauri's async runtime) **or `sqlx` 0.9.1** (async-native, but compile-time-checked `query!` macros add build requirements — U7). Decide in Phase 2/3 prototyping; FTS5 feature flags for Phase 5 search are unverified for both (U8).
- Rust version floors differ per crate (lettre 1.85+, async-imap/keyring 1.88, rusqlite 1.89, sqlx 1.94; Tauri's updater plugin wants ≥1.94 — D16). Phase 0 installs current stable rustup and records each floor.

> **Rule for this project:** before writing code against any crate or Tauri API, confirm the method exists on docs.rs and in IDE autocomplete. Do not code from memory.

---

## 4. Provider presets

Stored as data. Adding a provider means adding a preset, not changing the engine.

Values below were verified 2026-12-06 against each provider's official docs (full citations in `research/provider-crates-tauri-verification.md` §2). Anything marked **UNVERIFIED** must still be confirmed live (see §10/§11) before it is coded against.

| Provider | IMAP | SMTP | Auth | Username |
|---|---|---|---|---|
| Gmail | `imap.gmail.com:993` implicit SSL/TLS | `smtp.gmail.com:465` implicit SSL/TLS **or** `:587` STARTTLS | **OAuth2/XOAUTH2** (scope `https://mail.google.com/`; `async-imap` `Authenticator`, `lettre` `Mechanism::Xoauth2` for sending). App passwords exist as a Google fallback (require 2-Step Verification, may be unavailable on some accounts, revoked on Google password change) but are **not used** by this app (D6) | Full email address (both protocols) |
| Zoho | Personal/free: `imap.zoho.com:993` SSL. Paid org: `imappro.zoho.TLD:993` SSL — TLD varies by data center (`.com`, `.in`, `.eu`, `.com.cn`, `.jp`, `.com.au`) | Personal/free: `smtp.zoho.com` `465` SSL / `587` TLS. Paid org: `smtppro.zoho.TLD`, same ports (regional SMTP hostnames **UNVERIFIED** — U9, copy from the account's Zoho server-details section) | Account password; **application-specific password only if 2FA is enabled** (SAML-login users always need one) | Full Zoho Mail address |
| Yahoo | `imap.mail.yahoo.com:993` SSL | `smtp.mail.yahoo.com:465` or `587` — Yahoo states "Requires SSL: Yes" for both; the 587 security mode (implicit TLS vs STARTTLS) is **UNVERIFIED** — do not assume implicit TLS on 587 (U3/D9) | App password (not available for all accounts; survives main-password changes — delete to revoke) | Full email address |
| iCloud | `imap.mail.me.com:993` SSL required (try TLS on SSL error) | `smtp.mail.me.com:587` SSL required (try TLS/STARTTLS on error) — not plain "STARTTLS" as previously assumed (D5) | App-specific password (requires two-factor authentication; all revoked when the primary Apple password changes) | **IMAP: usually just the name part** (`johnappleseed`, not `@icloud.com`); full address as fallback. **SMTP: full address** (D4) |
| Outlook.com | `outlook.office365.com:993` SSL/TLS (**not** `imap-mail.outlook.com` — D1) | `smtp-mail.outlook.com:587` STARTTLS | **OAuth2/Modern Auth only** (SASL XOAUTH2); basic auth and app passwords disabled and cannot be re-enabled — no app-password fallback, despite a stale sentence on Microsoft's support page (D3) | Full email address |

Zoho's preset is **two axes**, not one (D8): account type (personal/free `imap.`/`smtp.` vs paid domain-hosted `imappro.`/`smtppro.`) × data-center TLD. Zoho states the authoritative server details are shown per-account in webmail settings — the Add Account flow should have the user pick account type/region (or copy those details), not hardcode a single Zoho host. Its IMAP page also contradicts itself on free plans (lists free-org servers, but says IMAP Access is unavailable for newly signed-up free users) — **UNVERIFIED** until tested on a real account (U1). Use the full account address as the Zoho username; Zoho's own table/text disagree on the literal form for `@zohomail.com` accounts (U2/D18).

Because iCloud usernames differ per protocol (D4), a preset/account must carry **separate IMAP and SMTP usernames** (or encode a "try short name, then full address" login sequence for iCloud IMAP).

### What the user must do in each provider

- **Gmail:** *No IMAP-enable step* — for personal accounts IMAP is always on since Jan 2025. OAuth2 setup (one-time, developer side): create a Google Cloud project, enable the Gmail API, configure the OAuth consent screen (External; scope `https://mail.google.com/`; add your account as a test user), and create a **Desktop app** OAuth client ID/secret. The user then clicks "Sign in with Google" in the app, approves in the browser, and the app receives tokens via a loopback redirect (`http://127.0.0.1:<port>/` — any port works for Desktop clients). No 2-Step/App-password step is needed from the user.
- **Zoho:** Enable IMAP first — Zoho Mail webmail → Settings → Mail Accounts → primary address → check **IMAP Access** → Save. Then: if 2FA is enabled, generate an app-specific password (Zoho Accounts → Security → App passwords); if not, the account password is used. The Add Account steps must branch on 2FA status (D7). Also confirm the account's server details in its webmail settings (§4 Zoho note).
- **Yahoo:** Account Security page → "Create app password" under External connections (use a browser signed in to Yahoo for several days; not in Incognito; not available for all accounts).
- **iCloud:** Turn on two-factor authentication, then at account.apple.com → Sign-In and Security → App-Specific Passwords, create one for this app.
- **Outlook:** Two parts. (1) *Manual step (previously omitted — D2):* the user must enable IMAP in Outlook.com settings → Mail → Forwarding and IMAP → "Let devices and apps use IMAP" ON → Save, because POP/IMAP access is disabled by default. (2) Phase 6: the app opens a browser sign-in and uses OAuth2 (Entra registration, scopes `IMAP.AccessAsUser.All` / `SMTP.Send` / `offline_access`, SASL XOAUTH2).

The Add Account screen should show these steps for the selected provider, branching where noted (Zoho 2FA, iCloud username, Outlook IMAP-enable).

#### First-time Zoho connection guide (planned UX, added 2026-12-06)

Most users will not know Zoho's quirks (IMAP off by default, region/type-dependent hosts, 2FA-conditional app passwords). The first time a user connects a Zoho account, One Mail should walk them through it as a calm, beautiful **step-by-step guide** inside the Add Account flow — not a wall of text, and not repeated once the account is connected (the compact setup-steps text remains for later visits):

1. **Enable IMAP in Zoho webmail** — open Zoho Mail settings (deep-link button) → Mail Accounts → primary address → check **IMAP Access** → Save. Note: leave “Auto-Expunge Emails” and “Include Archived emails” off (recommended defaults; neither is needed to connect). If the IMAP section is missing entirely, explain the free-plan restriction (U1) instead of dead-ending.
2. **Pick your account type & region** — short cards/select: *Personal/free* (`.com`, or India `.in` for `@zohomail.in`) vs *Paid org* (domain-hosted) + data-center region (US/IN/EU/CN/JP/AU). Hint: Zoho webmail's own server-configuration details are authoritative if unsure which applies.
3. **Password step (branch on 2FA):** ask “Do you have two-factor authentication on?” — **Yes:** deep-link to Zoho Accounts → Security → App passwords, instruct to generate one named “One Mail”, copy it (shown once), and paste it here (regular passwords are rejected with `AUTHENTICATIONFAILED` when 2FA is on — confirmed live 2026-12-06). **No:** use the regular Zoho account password.
4. **Test & finish** — email + password fields with a show/hide eye toggle, **Test connection**, then **Add account**; on failure, show the provider error verbatim with a hint tied to the likely step (host/variant vs credentials vs IMAP disabled).

Design requirements for the guide: numbered steps with icons and generous spacing in the existing theme (tokens only — it must also work in the Phase 8 themes), password field with a visible eye toggle on dark backgrounds, deep links open in the system browser, and the guide collapses to the current compact help text after first successful connection.

---

## 5. Architecture

```
┌────────────────────── Tauri app ──────────────────────┐
│  UI (React + TypeScript)                              │
│    unified inbox · message view · compose · accounts  │
│             │  calls commands / listens for events    │
│  ───────────┼──────────────────────────────────────   │
│  Rust backend                                         │
│    account manager ── keychain                        │
│    sync engine ────── IMAP connections (one/account)  │
│    sender ─────────── SMTP                            │
│    store ──────────── SQLite                          │
└───────────────────────────────────────────────────────┘
```

**Rules**

1. The UI reads only from the backend and the local database.
2. Each account syncs independently, so a failing account never blocks the others.
3. The engine asks an account for "credentials to log in". The account decides whether that is a password or an OAuth token.
4. Security mode (implicit TLS vs STARTTLS) and username are per-protocol preset fields — IMAP and SMTP for the same account can differ (e.g. iCloud usernames, D4; Yahoo 587, U3). Never derive one protocol's settings from the other's.

---

## 6. Data model

### Account

```
Account {
  id
  provider        // "gmail" | "zoho" | "yahoo" | "icloud" | "outlook"
  email
  display_name
  imap_host, imap_port, imap_security   // security: "implicit-tls" | "starttls"
  smtp_host, smtp_port, smtp_security   // security mode is per-protocol (§5 rule 4)
  imap_username                         // usually = email; iCloud login typically uses the name part before "@" (D4)
  smtp_username                         // usually = email; iCloud uses the full address (D4)
  preset_variant                        // e.g. Zoho: account type (personal/free vs paid org) + data-center TLD (D8)
  auth_type       // "password" | "oauth2"  // Zoho: app-specific password only when 2FA on (D7); Outlook: oauth2 only (D3)
  color           // for telling accounts apart in the unified inbox
}
```

The secret (password or refresh token) is stored in the OS keychain, keyed by `account.id`, via `keyring` with the `v1` feature (`keyring::v1::Entry`, D10). It is never stored in this table.

### SQLite tables (first version)

```sql
accounts (id, provider, email, display_name, imap_host, imap_port, imap_security,
          smtp_host, smtp_port, smtp_security, imap_username, smtp_username,
          preset_variant, auth_type, color)

mailboxes (id, account_id, name, uid_validity, last_uid)

messages (id, account_id, mailbox_id, uid,
          message_id_header, subject, from_name, from_addr,
          to_addrs, date, snippet, is_read, has_attachments,
          body_text, body_html)

-- unique on (mailbox_id, uid)
-- index on (date DESC) for the unified inbox
```

### Unified inbox query

```sql
SELECT * FROM messages
WHERE mailbox_id IN (inbox mailboxes of all accounts)
ORDER BY date DESC
LIMIT 50;
```

### How incremental sync works

- Each message in a mailbox has a **UID**. UIDs only increase.
- Store `last_uid` per mailbox. On each sync, ask the server only for UIDs greater than `last_uid`.
- Store `uid_validity` too. If the server reports a different value, the mailbox was reset, so discard that mailbox's cache and sync it again.

*(Verified: `async-imap` 0.12.0 `Session` provides `select`, `uid_fetch`, `uid_search`, `status` (STATUS reports UIDVALIDITY/UIDNEXT) — the API surface this design needs exists. Per-provider server behaviour is still a §11 test item.)*

---

## 7. Build phases

Each phase ends with something you can run. Do not start the next phase until "Done when" is true.

### Phase 0: Environment

- Install Rust (rustup, current stable — note the per-crate version floors in §3, D16), Node LTS, and the Tauri platform prerequisites per OS (§3: Windows C++ Build Tools + WebView2; macOS Xcode; Linux webkit/base packages).
- Create the Tauri v2 + React + TypeScript project with `create-tauri-app` (Vite template); pin `tauri = "2"` and never resolve the 3.0 alpha (D15). Re-check the Tauri Vite guide against the Vite version actually scaffolded — the guide is version-pinned ("accurate as of Vite 8", D14).
- Record the actually-installed versions of Tauri, Vite, and each crate (§3) with their Rust floors; re-run the §10 checks against those versions rather than assuming the research-time versions.
- Run the default app on your machine.

**Done when:** the default Tauri window opens.

### Phase 1 (v0): One account, read-only

- OAuth2 (decided 2026-12-06 instead of app passwords, D6): put the Gmail address + Google OAuth client ID/secret in a git-ignored local `dev-config.toml` (see `dev-config.example.toml` for the Google Cloud setup). The app's "Sign in with Google" opens the browser, catches the loopback redirect, exchanges the code, and caches access/refresh tokens in git-ignored `dev-oauth.json` (Phase 2 moves tokens to the keychain). *(Testing-mode caveat: refresh tokens expire after 7 days until the OAuth app is published/verified.)*
- Rust (`async-imap`, implicit-TLS stream to `imap.gmail.com:993`, `authenticate("XOAUTH2", …)` via the `Authenticator` trait): fetch the latest 50 message headers from INBOX.
- Send them to the UI and show subject, sender and date in a list.

**Done when:** your real Gmail inbox headers appear in the window.
**Simplest version first:** no database, no keychain, no UI polish.

### Phase 2 (v1): Multiple accounts and secure storage

- Add the `accounts` table and the provider presets (§4, including per-protocol security mode/username fields and Zoho's two-axis variant).
- Build the Add Account screen: pick a provider, enter email and app password, see the setup steps — branching where the provider requires it: Zoho (account type/region + 2FA on/off, D7/D8), iCloud (short-name IMAP username with full-address fallback, D4). For Zoho specifically, show the beautiful **first-time connection guide** (§4: enable IMAP → pick type/region → 2FA-branch app-password generation → test), not just static help text.
- Store passwords in the OS keychain via `keyring` v4 with the `v1` feature (`keyring::v1::Entry`, D10); check `Entry::store_status()` at startup. Test on real Windows/macOS/Linux stores early (§9).
- Add a "Test connection" button that logs in and reports success or the error. Use it to settle the open probes: Yahoo 587 security mode (U3), iCloud short-username login (D4), and the test account's Zoho server details/username form (U1/U2/U9).
- Fetch from all accounts and merge the list by date. Color-code each row by account.
- Support Gmail, Zoho, Yahoo and iCloud.
- Decide `rusqlite` vs `sqlx` by prototyping here (U7/U8): rusqlite is synchronous (needs `spawn_blocking` under Tauri's async runtime); sqlx is async-native but its compile-time `query!` macros may need a live DB/cache at build time. Check FTS5 availability for Phase 5 either way.

**Done when:** your 4 Gmail accounts and your Zoho account all show in one list, and no password exists in any plain-text file.

*(Status 2026-12-06 — implemented, live multi-provider verification pending: `rusqlite` (bundled) chosen over `sqlx` (U7 moot unless revisited); bundled FTS5 verified by unit test `bundled_sqlite_has_fts5` (U8 resolved for rusqlite). Accounts table + presets (Gmail/Zoho/Yahoo/iCloud incl. Zoho variants) in SQLite `one-mail.db`; passwords/refresh tokens only in OS keychain via `keyring` v1 — Windows Credential Manager entry verified live with the seeded Gmail account (seeded once from the Phase 1 sign-in). Add/Test/Delete account commands + color-banded unified inbox implemented. Still to verify live: the other 2 Gmail accounts (2 of 4 added and syncing), Yahoo 587 (U3), iCloud short-username login (D4), and Linux keychain behaviour. **Zoho verified live 2026-12-06:** existing free Indian personal account (`@zohomail.in`) works via the Personal/free—India variant (`imap.zoho.in` — host pattern live-validated, U9); IMAP Access toggle was present and effective, so the free-plan caveat (U1) does not block this account; with 2FA on, the regular password was rejected (`AUTHENTICATIONFAILED`) and an app-specific password succeeded (D7 confirmed live).)*

### Phase 3 (v2): Local cache and incremental sync

- Create the `mailboxes` and `messages` tables.
- Sync new messages only (using `last_uid`) via `async-imap` `uid_search`/`uid_fetch` (verified to exist, §6 note).
- The UI reads from SQLite, so the app opens instantly and works offline.
- Show per-account sync status and errors.

**Done when:** after the first sync, closing and reopening shows mail immediately, and the next sync fetches only new messages.

*(Status 2026-12-06 — implemented and live-verified on the real accounts: `mailboxes`/`messages` tables added to `one-mail.db` (unique `(mailbox_id, uid)`, timestamp indexes). `sync_all_accounts` does UID-delta sync per account (`UID SEARCH` → `UID FETCH` headers only; first sync takes the latest `limit`=50, later syncs only UIDs > `last_uid`; a `uid_validity` change clears that mailbox's cache and restarts its sequence — covered by unit test `cache_upsert_dedupes_and_uidvalidity_resets`). The UI is cache-first (`get_cached_messages` renders instantly/offline) and syncs in the background on startup/Refresh, with per-account errors collected without blocking others and a “Synced N new messages / Inbox is up to date” status. Live check on startup: 105 messages cached across the 2 Gmail + Zoho accounts with `last_uid` persisted per mailbox. Body/snippet columns exist but stay empty until Phase 4 fetches bodies on demand.)*

### Phase 4 (v3): Read, send and reply

- Open a message and fetch its body on demand; parse with `mail-parser` 1.0.4's `MessageParser` v1 API (`parse`, `text_body`/`html_body`/`attachments`, D12) — do not code from older examples.
- Render HTML mail safely (see Security). *(Design decision still open (U11): Tauri's CSP governs the app's own pages only when configured; pick sandboxed iframe vs sanitizer + CSP explicitly and test it — no Tauri-docs prescription was found.)*
- Show attachments and let the user save them.
- Compose, reply and send over SMTP with `lettre` using the account chosen in the compose window (per-account security mode/username from §4 — e.g. Gmail 465 implicit TLS or 587 STARTTLS).
- Mark messages read and unread (`async-imap` `uid_store`/`store`, verified), and sync that flag back to the server.

**Done when:** you can read an HTML newsletter safely and send a reply from each provider type.

*(Status 2026-12-06 — implemented, live read/send checks pending the user's clicks: `fetch_message_detail` fetches `BODY.PEEK[]` on demand via `uid_fetch`, parses with `mail-parser` v1 (`body_text(0)`/`body_html(0)`/`attachments()`), caches bodies + generated snippet + `has_attachments`, and marks the message read on the server (`+FLAGS.SILENT (\Seen)`) — subsequent opens serve the cached body when there are no attachments. **HTML safety decision (U11 resolved):** DOMParser sanitizer (scripts/styles/embeds/forms/handlers/`javascript:` URLs stripped) rendered in a **sandboxed iframe** (`sandbox=""`, no scripts/popups). Rendering is **automatic** (no manual HTML/Text/Images toggles — user request 2026-12-06): HTML body if present (remote images loaded), else markdown-looking plain text rendered via `marked` + the same sanitizer, else plain text. Attachments list in the reading pane; **Save** writes the decoded bytes to the OS Downloads folder (de-duplicated filename). `set_message_read` toggles `\Seen` server + cache. `send_email` via `lettre` async SMTP: password accounts use PLAIN/LOGIN with `smtp_username` + keychain password (implicit TLS 465 or STARTTLS 587 per preset); Gmail OAuth uses XOAUTH2 with the access token as the `Credentials` secret (**U6 resolved** from lettre source). Compose modal (From select/To/Cc/Bcc/Subject/Body, comma- or semicolon-separated recipients, attachments up to 12 MB total) + Reply prefill from the reading pane. Known limits: plain-text sending only, no threading headers, sent mail is not yet APPENDed to a Sent mailbox (Phase 5 folders), inline `cid:` images are not resolved. Live checks still needed: open a message (HTML + text), save an attachment, send a test mail to yourself from Gmail and from Zoho.)*

### Phase 5 (v4): Everyday features

- Live updates using IMAP IDLE via `async-imap` `Session::idle()` (verified, with `unsolicited_responses`), with a polling (`noop()`) fallback. Design reconnect for *routine* session expiry, not just failures: Gmail IMAP sessions last ~24h and OAuth sessions only as long as the access token (~1h) (D17).
- Folder list per account (Sent, Drafts, Trash, Archive).
- Search across all accounts (start with SQLite full-text search on the local cache).
- Delete and archive.
- Unread counts per account and in total.

**Done when:** new mail appears within seconds without pressing refresh.

*(Status 2026-12-07 — implemented; folder sync + FTS live-verified in the local DB, IDLE/move UI checks pending the user's clicks: per-account folder sync (Inbox/Sent/Drafts/Trash/Archive via provider mailbox candidates, `folder` column + startup migration; first sync caps non-inbox folders at the latest 20) — DB-verified: all 3 accounts × 5 folders created, 236 messages cached, FTS5 index = 236 rows with MATCH returning hits. Search = FTS5 external-content table (`messages_fts`, triggers) + `search_messages` command (quoted prefix terms, bm25 ranking, account/folder-scoped); unit test `fts_index_tracks_inserts_updates_and_deletes`. `move_message`: UID MOVE with COPY+`\Deleted`+EXPUNGE fallback, destination UID reconciled via Message-ID search/cache diff; `expunge` target permanently deletes from Trash. `set_message_flagged` powers Starred (flagged in any folder except Trash — your cache's flagged messages were all in Sent, which an inbox-only definition missed). Sync also UID-searches FLAGGED per folder and fetches flagged headers older than the cached window (else old starred mail never appears), and reconciles server-side unstars by clearing cached flags not in the server's FLAGGED set. Window-external flagged rows are tagged `flagged_only` (one-time backfill marks flagged rows outside the newest-50 of their mailbox): they show in Starred/Search but not in folder windows or unread counts, so an old starred message does not stray into the Inbox list. Full syncs (manual Refresh/startup) also reconcile deletions — the server's full UID list per folder is compared with the cache and rows expunged/moved server-side (webmail/phone) are removed; the IDLE watcher additionally reconciles the INBOX on every push (new mail/read/star/expunge all converge in seconds), other folders reconcile periodically (~30 min silent tick) and on manual Refresh. Gmail's Archive maps to All Mail, so Archive/Starred queries dedupe All-Mail rows that have an Inbox copy (by Message-ID, or subject+timestamp+sender for older rows fetched before MESSAGE-ID was requested) — Archive then shows only genuinely archived mail. `get_unread_counts` powers sidebar badges + title total. Live updates: one IDLE watcher task per account (`start_live_watchers`, idempotent) — INBOX IDLE with 25-min cycles ending in DONE/logout/reconnect-with-fresh-token (routine Gmail OAuth expiry D17 is the normal path), NOOP 60 s polling fallback when IDLE is not advertised; pushes emit `mail-changed`, and the UI silently re-syncs the delta (no spinner/status flash). Remaining live checks: send mail to yourself with the app open (IDLE push → list updates), archive/delete/restore a message, star toggle, search sanity, Trash permanently-delete, Zoho IDLE support.)*

### Phase 6: OAuth2 and Outlook

- Register the app with Microsoft Entra to get a client ID. Verified contract (Microsoft Learn): scopes `https://outlook.office.com/IMAP.AccessAsUser.All` (IMAP), `https://outlook.office.com/SMTP.Send` (SMTP AUTH), plus `offline_access` for refresh tokens; authenticate with SASL XOAUTH2 — `AUTHENTICATE XOAUTH2 <base64("user="+user+"^Aauth=Bearer "+token+"^A^A")>` for IMAP, `AUTH XOAUTH2 ...` for SMTP. Servers: `outlook.office365.com:993`, `smtp-mail.outlook.com:587` (D1).
- Add Account must first show the manual step: enable "Let devices and apps use IMAP" in Outlook.com settings (disabled by default, D2). Do **not** implement any app-password/basic-auth fallback — disabled and cannot be re-enabled (D3).
- Sign-in flow: open the system browser, user logs in, the app receives a token.
- Store the refresh token in the keychain and refresh access tokens in the background.
- Log in to IMAP (`async-imap` `Client::authenticate` + `Authenticator` trait — signatures verified and already implemented for Gmail in Phase 1) and SMTP (`lettre` `Mechanism::Xoauth2` — exists; how the token maps through `Credentials` **UNVERIFIED**, confirm on docs.rs, U6) with the access token instead of a password.
- Gmail OAuth2 was already built in Phase 1 (same XOAUTH2 pattern); this phase extends the shared OAuth layer with Outlook's Entra registration/scopes and token-refresh handling for both providers.

**Done when:** an Outlook.com account works end to end, including after the access token expires.

*(Status 2026-12-07 — implemented, live verification pending the user's Entra app registration: Outlook preset added (`outlook.office365.com:993` implicit TLS, `smtp-mail.outlook.com:587` STARTTLS, D1); shared loopback listener generalized from the Google flow (`start_oauth_listener`), with `begin/complete/cancel_outlook_sign_in` against `login.microsoftonline.com/common` (redirect `http://localhost:<ephemeral>/` — port ignored for loopback per RFC 8252/Microsoft docs; scopes `https://outlook.office.com/IMAP.AccessAsUser.All` + `SMTP.Send` + `offline_access openid profile`); account email read from the ID token (`jwt_claim_email`); sign-in tokens staged in git-ignored `dev-outlook-oauth.json` then copied to the keychain by Add Account (provider-aware). Token refresh is provider-branched (`refresh_access_token`) and persists Microsoft's rotated refresh tokens back to the keychain. Credentials come from git-ignored `dev-config.toml` (`outlook_client_id`/`outlook_client_secret`) like Gmail's — the app is registered as a confidential client for this dev setup (no public-client flow; revisit for public distribution in Phase 7). Add Account shows the manual IMAP-enable step (D2) and “Sign in with Microsoft”. Remaining live checks: register the Entra app, enable IMAP in Outlook.com settings, sign in, sync/read/send, and confirm refresh after the ~1h access-token expiry.)*

### Phase 7: Packaging and release

- Build installers with `tauri build` (Tauri v2 bundling docs): Windows Installer/Store, macOS App Bundle/DMG/App Store, Linux Debian/RPM/AppImage/Flatpak/Snapcraft/AUR.
- Code signing is required on most platforms; macOS distribution outside the App Store requires **both signing and notarization** (Windows: remember the VBSCRIPT-for-MSI caveat, §3).
- Auto-update, if wanted: the Tauri updater plugin — update signing **cannot be disabled** (public key in `tauri.conf.json`, private key via `TAURI_SIGNING_PRIVATE_KEY`, `updater:default` permission in capabilities; plugin wants Rust ≥1.94, D16).
- Test on a clean machine for each OS.

**Done when:** a fresh Windows, Mac and Linux machine can each install the app and add an account.

*(Status 2026-12-09 — Windows v1.0.0 built and verified: NSIS per-user installer (`One Mail_1.0.0_x64-setup.exe`, ~3.8 MiB, unsigned) produced by `npm run tauri build`; the release exe (run from outside `target/`) verified loading under the new strict CSP, with tray/background mode, badge, and IDLE watchers working. Bundle metadata set (Productivity category, publisher/descriptions, currentUser install mode), updater artifacts enabled (`createUpdaterArtifacts`, minisign keypair generated locally, public key in config, endpoint = latest GitHub release `latest.json`), and Settings → Updates wired (check / install with progress / restart, verified error handling on the release build when no release exists; on Linux non-AppImage installs it shows "handled by your package manager" instead of a Check button). `.github/workflows/release.yml` builds Windows/macOS(universal)/Linux on tags. Remaining: publish a tagged release (requires the repo secrets below), macOS/Linux verification on CI, and code signing/notarization (budget-gated; unsigned Windows shows SmartScreen, unsigned macOS cannot auto-update).)*

### Phase 8 (finishing touch): Themes

The **last finishing touch** before release (decided 2026-12-06): a theme system with switchable themes (see §16). The current orange dark theme stays **primary** — it is the default on first launch and the look all previous phases are built against. No feature work waits on this: earlier phases simply avoid hardcoding colors when touching styles, so theming stays a CSS-variable swap.

- Define all colors as CSS custom properties switched by a theme attribute (e.g. `data-theme="dark" | "monochrome" | "light"` on the app root); components must not hardcode hex values.
- Ship three themes (§16): **Dark (primary, current orange)**, **Monochrome**, **Light (orange)**.
- Add a theme switcher in the UI (decide placement in this phase; sidebar footer is the natural spot) and persist the choice (localStorage or a settings store), restored on launch. Default: Dark, regardless of OS appearance.
- Verify every state in every theme — hover, focus rings, selected account/tab, unread dots, errors, scrollbars, dropdowns/menus — for contrast (body text ≥4.5:1, large text ≥3:1) and never colour alone for meaning (unread also uses bold text).

**Done when:** all three themes are switchable from the UI, the choice persists across restarts, Dark remains the first-launch default, and every reachable state is legible in each theme.

*(Status 2026-12-09 — implemented. All colors are now `data-theme`-switched CSS tokens on `<html>` (including scrollbars, shadows, overlays and hover tints); the switcher lives in Settings → Appearance with native radio rows and palette swatches; the choice persists in localStorage and is applied before first paint (no flash). Verified on the release build: all three themes render (inbox + Settings captured), Light survives a full restart, and Dark is restored as default. Contrast measured for text/background pairs: body text ≥15:1 and muted ≥4.8:1 in every theme; `--faint` secondary text stays at the pre-existing ~4.1–4.4:1 level (below the 4.5 body-text target, same as the approved Dark baseline), and accent-as-small-text in Light uses a darker `--accent-text` (#c13c27, 4.9:1) while identity accents keep #e94f37. Hover/focus/disabled/error/empty/loading states are token-driven and were spot-checked, not each individually captured.)*

---

## 8. Security

1. **Secrets:** passwords and tokens go only in the OS keychain (`keyring` v4, `v1` feature / `keyring::v1::Entry` — D10). Never in SQLite, logs or config files.
2. **HTML email is untrusted.** Render it in a sandboxed container with scripts disabled and a strict content policy. *(Mechanism is an open design decision (U11): Tauri's CSP only applies if configured in `tauri.conf.json` and governs the app's own pages — it does not by itself sandbox message HTML. Choose sandboxed iframe vs sanitizer + CSP in Phase 4 and test it.)*
3. **Block remote images by default** (they are used as tracking pixels). Add a "load images" button per message or per sender.
4. **Links:** open them in the system browser, never inside the app window. Show the real destination before opening.
5. **Least privilege (corrected mechanism, D13):** Tauri v2 capabilities/permissions (`src-tauri/capabilities/`, `<plugin>:default` / `<plugin>:<command>` identifiers) gate plugin/core commands — but **app-registered commands are allowed for all windows/webviews by default**. To restrict them, declare them via `AppManifest::commands` in `build.rs` (`tauri_build::Attributes::new().app_manifest(...)`). Name this in Phase 0/2; do not assume capabilities alone lock down app commands.
6. **TLS only:** never fall back to an unencrypted IMAP or SMTP connection. Use the per-protocol security mode from the preset (§4) — implicit TLS vs STARTTLS is not interchangeable (e.g. Yahoo 587, U3).
7. **Logging:** never log message bodies, passwords or tokens.

---

## 9. Known risks and quirks

| Risk | Plan |
|---|---|
| Outlook needs OAuth2 and an Entra app registration, **and** users must manually enable IMAP in Outlook.com settings (disabled by default, D2). Basic auth/app passwords are permanently disabled (D3) | Leave it until Phase 6. Everything else works without it. Add Account shows the IMAP-enable step. No app-password fallback. |
| Gmail app passwords are discouraged by Google and may not be offered at all on some accounts (D6) — solved by using OAuth2 from Phase 1. Remaining OAuth risks: refresh tokens for *Testing*-mode Google apps expire after 7 days, and the sensitive `https://mail.google.com/` scope needs Google verification before public distribution | Spike: re-run "Sign in with Google" when the refresh token expires. Before publishing (§12 Q4), complete Google's OAuth verification for the mail scope or users will hit warnings/limits. |
| Gmail IMAP exposes labels as folders, so one message can appear in several folders *(still unverified — U10)* | Sync only INBOX first, and decide on All Mail handling later. |
| Zoho host is two axes — account type (personal/free vs paid org) × data-center TLD — and Zoho's docs contradict themselves on free-plan IMAP (U1) | Let the user pick account type/region or copy the server details shown in their Zoho webmail settings; treat those displayed values as authoritative (D8). Regional SMTP hostnames unverified (U9). |
| App passwords / app-specific passwords have provider-specific preconditions: Gmail needs 2-Step Verification, Zoho's are only needed with 2FA on, iCloud needs two-factor on, Yahoo's aren't available for all accounts | Show clear, branching setup steps on the Add Account screen (§4). |
| Linux keychain support varies by desktop environment (stores: macOS Keychain Services, Windows Credential Manager, \*nix Secret Service; `Entry::store_status()` exists for runtime checks) | Test early on at least one Linux distro in Phase 2. |
| System webview differs per OS, so rendering can differ | Test the UI on all three OSes during Phase 2, not at the end. |
| Providers can change auth rules (Microsoft already did; Google is doing it now, D6) | Keep auth behind the `auth_type` field so a provider can be switched without touching the sync engine. |
| Long-lived IMAP connections drop — and Gmail sessions expire routinely (~24h; OAuth ~ token validity, ~1h, D17) | Add reconnect with backoff in Phase 5; assume routine re-auth, not just failure recovery. |
| Dependency/version drift: Tauri 3.0 alpha exists (D15), guide pages are version-pinned (D14), crate APIs break across majors (`mail-parser` v1, `keyring` v4 — D10/D12), Rust floors differ per crate (D16), `imap` stable is frozen (D11) | Pin Tauri 2.x; re-run §10 checks against actually-installed versions in Phase 0; prefer `async-imap`. |

---

## 10. Verification checklist

Baseline verified 2026-12-06 against primary sources — see `research/provider-crates-tauri-verification.md`. Before writing each piece of code, re-confirm in the real environment:

- [x] Crate versions and method names, checked on docs.rs (research §4: `async-imap` 0.12.0, `mail-parser` 1.0.4, `lettre` 0.11.25, `keyring` 4.2.0 `v1`, `rusqlite` 0.43.0, `sqlx` 0.9.1) — **re-check against the versions Phase 0 actually installs, plus IDE autocomplete while coding**
- [x] Tauri APIs and config format for the v2 line (research §3; pin `tauri = "2"`, D15) — re-check the version-pinned guides against scaffolded Vite/Next versions (D14)
- [x] Each provider's host, port and security mode, checked on the provider's official page (research §1–§2, now in §4) — except the items below
- [x] Each provider's current rules for app passwords or OAuth (research §2: Gmail discourages app passwords; Outlook forbids them; Zoho's conditional on 2FA; Yahoo's survive password changes while Google's/Apple's are revoked)
- [ ] Keychain behavior on Windows, macOS and Linux — stores and `store_status()` verified on docs.rs; live behaviour per OS/desktop environment still to test in Phase 2
- [ ] **UNVERIFIED items to settle before coding against them** (research §7): Zoho free-plan IMAP + exact username/SMTP regional hosts (U1/U2/U9 — copy the test account's displayed Zoho server details); Yahoo 587 security mode (U3 — probe in Phase 2); `lettre` XOAUTH2 credential mapping (U6 — read on docs.rs before Phase 6; U4 `async-imap Authenticator` now verified + implemented in Phase 1); `mail-parser`'s stated Rust 1.98 floor (U5); `sqlx` macro build requirements + FTS5 flags for both DB crates (U7/U8 — Phase 2 prototype); email-HTML sandboxing mechanism (U11 — Phase 4 decision)

---

## 11. Testing

- **Per provider:** a "connect, list INBOX, send one test mail to yourself" check for Gmail, Zoho, Yahoo and iCloud, using the §4 presets. Specifically probe: Yahoo port 587 security mode (U3), iCloud IMAP short-username login with full-address fallback (D4), Zoho's displayed server details + username form on the test account (D8/U1/U2/U9), and Outlook's IMAP-enabled setting once Phase 6 exists (D2). Record what actually worked back into the preset/open questions.
- **Sync:** test with an empty mailbox, a large mailbox, and a mailbox that gets new mail mid-sync; also a session left open past Gmail's ~24h IMAP / ~1h OAuth expiry (D17).
- **Failure cases:** wrong password, no internet, revoked app password, expired OAuth token. Each should show a clear message on that account only. Note revocation differs by provider: Google revokes app passwords on Google-password change, Apple revokes all app-specific passwords on primary-password change, Yahoo app passwords survive a main-password change (delete manually) — error/help text should match.
- **HTML safety:** test with an email containing scripts, remote images and tricky links — against whichever sandboxing mechanism Phase 4 chose (U11).
- **Cross-platform:** run the full flow on Windows, macOS and Linux at the end of Phases 2, 4 and 7 — including keychain store behaviour per OS (§10).

---

## 12. Open questions

1. How comfortable are you with Rust? This decides how much logic stays in TypeScript.
2. ~~Should Gmail eventually use OAuth2 instead of app passwords?~~ **Decided 2026-12-06: Yes — OAuth2 built in Phase 1** (Google discourages app passwords and may not offer them, D6; the XOAUTH2 layer is shared with Outlook in Phase 6). Remaining sub-question: when publishing (§12 Q4), complete Google's verification for the sensitive `https://mail.google.com/` scope (Testing-mode refresh tokens expire after 7 days).
3. Should the app sync all folders or only INBOX at first?
4. Do you want to publish this app for others (which needs signing and an OAuth app review), or keep it for personal use?
5. `rusqlite` vs `sqlx` for the local DB? *(Decide by Phase 2/3 prototype — sync vs async trade-off, sqlx macro build needs (U7), FTS5 for Phase 5 search (U8).)*
6. How should untrusted HTML email be rendered — sandboxed iframe vs sanitizer + CSP? *(Open design decision, U11; Tauri CSP alone doesn't solve it.)*

---

## 13. Suggested first step

Start **Phase 0 and Phase 1**: create the Tauri project and show your Gmail inbox headers. This proves the whole chain (UI to Rust to IMAP to UI) before anything else is added. *(Phase 1 status 2026-12-06: Phase 0 done; Phase 1 built with Gmail OAuth2 — see `dev-config.example.toml` for the one-time Google Cloud setup, then click "Sign in with Google" in the app.)*

---

## 14. Research basis and unresolved items

- Full primary-source research (2026-12-06): [`research/provider-crates-tauri-verification.md`](research/provider-crates-tauri-verification.md) — §1 corrected preset table, §2 per-provider evidence, §3 Tauri, §4 crates, §5 discrepancies **D1–D18** (each cross-referenced in this plan), §7 unresolved items **U1–U11** (summarised here), §8 source list.
- Still **UNVERIFIED** — do not code against these until settled (§10/§11):
  - **U1/U2/U9** Zoho: free-plan IMAP availability contradiction; exact `@zohomail.com` username form; regional (non-`.com`) SMTP hostnames. Settle from the test account's displayed Zoho server-details.
  - **U3** Yahoo SMTP 587: implicit TLS or STARTTLS in practice.
  - **U6** OAuth wiring: `lettre` XOAUTH2 credential mapping — **resolved in Phase 4** from lettre source (`Credentials::new(user, access_token)` + `Mechanism::Xoauth2`). *(U4 resolved: `async-imap` `Authenticator` signatures verified on docs.rs and implemented for Gmail XOAUTH2 in Phase 1.)*
  - **U5** `mail-parser` 1.0.4's stated Rust 1.98 floor — re-check at install.
  - **U7/U8** `sqlx` compile-time macro DB/cache requirements; SQLite FTS5 feature flags (`rusqlite`/`sqlx`).
  - **U10** Plan claims not flagged "verify", hence not re-checked: Proton Mail Bridge rationale (§1) and Gmail labels-as-folders (§9).
  - **U11** Email-HTML sandboxing approach — **resolved in Phase 4:** DOMParser sanitizer + sandboxed iframe (scripts/popups blocked, remote images off by default).

---

## 15. Design system (approved 2026-12-06)

Implemented from a supplied UI target image using the **ui-taste** skill (supplied target takes precedence; no regeneration):

- **Palette:** cream text `#f6f7eb` on black main/inbox `#0F0F0F`, sidebar `#222222`, accent red `#e94f37` (unread dots, selected states, chevrons, logo, search/filter icons). Muted text is cream at reduced opacity. *(Sidebar/main colors revised 2026-12-06 from the target's `#393e41`/`#1e1e24` at the user's request.)*
- **Type:** IBM Plex Mono (400/500/600/700) throughout, loaded from Google Fonts in `index.html` (fallback: system monospace; bundle the font locally before offline distribution, Phase 7).
- **Layout:** left sidebar (~25%) with logo + Compose, provider groups (Gmail/Zoho/Outlook/iCloud/Yahoo, collapsible, accent icons), selected account = black row with red left bar, “+ Add account” pinned at the bottom. Main area: account selector + search top bar, “Inbox · N unread” title, tabs (Inbox/Starred/Sent/Drafts) + Filter, then date-grouped rows (red unread dot, sender, bold subject, time/date right-aligned, tabular numerals).
- **Real behaviour behind the visuals:** account selector and sidebar rows filter the unified inbox by account; search filters loaded messages; Filter toggles unread-only; unread counts/dots come from real IMAP `FLAGS` (fetched in Phase 2 unified fetch). Starred/Sent/Drafts/Trash/Archive are real synced folders since Phase 5; Compose shipped in Phase 4. Message **snippets** (shown in the target) await Phase 4 on-demand body fetching (Phase 3 caches headers only).
- **Window:** default 1400×900 (min 980×620) matching the target's proportions; narrow widths stack the sidebar above the inbox.
- **Themes:** the palette above is the **primary Dark theme** — it stays the default. Monochrome and Light (orange) themes are planned as the final finishing touch (Phase 8, §16); layout, type, and component structure stay identical across themes, only the color tokens change.

---

## 16. Themes (final finishing touch — Phase 8)

Planned 2026-12-06. Themes change **only color tokens** — layout, IBM Plex Mono type, and components stay identical. The current theme is primary and is the first-launch default; the user's choice persists.

| # | Theme | Definition |
|---|---|---|
| 1 | **Dark (primary)** | The current orange dark theme: inbox `#0F0F0F`, sidebar `#222222`, text `#f6f7eb`, accent `#e94f37`. Built and in use since the 2026-12-06 redesign; stays the default. |
| 2 | **Monochrome** | Grayscale version of the same layout: blacks/grays/white only, **no orange**. The accent role is taken by neutral contrast (e.g. cream/white for selection, unread dots, and focus; mid-grays for borders/hover). Unread/selected states must remain distinguishable without colour (dot + bold + background steps). |
| 3 | **Light (orange)** | The current orange theme in light colors: light surfaces (cream `#f6f7eb`-family backgrounds, white/light-gray sidebar), dark text (`#1e1e24`-family), **accent stays `#e94f37`** for unread dots, selection, chevrons, logo, and focus. |

Implementation notes for Phase 8:

- One token set per theme (backgrounds, sidebar, panel/input/search surfaces, text/muted/faint, accent, lines, scrollbar thumb/track, selection) switched via `data-theme` on the app root; scrollbars themed per theme too (see the slim-scrollbar tokens).
- Persist the selected theme and restore it on launch; first launch = Dark (primary), independent of OS light/dark setting.
- Check contrast and every state (hover/focus/selected/error/disabled/empty/loading) in all three themes before calling Phase 8 done.
