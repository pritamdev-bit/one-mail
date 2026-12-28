# One Mail

A multi-account desktop email client for **Windows and Linux** — every account in one unified inbox, with a local cache so it opens instantly and works offline. Built with **Tauri v2 + React + TypeScript** (frontend) and **Rust** (IMAP/SMTP backend, SQLite storage, OS keychain secrets). No Electron.

See [`plan.md`](plan.md) for the full project plan, design system, and phase roadmap, and [`research/provider-crates-tauri-verification.md`](research/provider-crates-tauri-verification.md) for the primary-source research behind the provider presets and crate choices.

## Status

| Phase | State |
|---|---|
| 0 — Tauri + React + TS scaffold | ✅ |
| 1 — Gmail OAuth2 + INBOX headers | ✅ |
| 2 — Multiple accounts + secure storage | ✅ (Gmail ×2 and Zoho verified live; Yahoo/iCloud presets implemented) |
| 3 — Local cache + incremental sync | ✅ |
| 4 — Read, send, reply, forward | ✅ |
| 5 — Everyday features (IDLE, folders, search, delete/archive) | ✅ (folder sync + FTS verified live; IDLE/move UI checks pending) |
| 6 — Outlook.com OAuth2 | 🚧 implemented, UI parked as "Coming soon" pending live Entra verification |
| 7 — Packaging, signing, auto-update | 🚧 Windows/Linux installers built (unsigned); signing pending |
| 8 — Themes & fonts (finishing touch) | ✅ (Dark default, Monochrome, Light; font switcher in Settings → Font; both persisted) |

## Features (through Phase 5)

- **Multi-account unified inbox** — Gmail (OAuth2 sign-in, multiple Google accounts), Zoho Mail (personal/free incl. India `.in`, and paid-org regions; account password or app-specific password when 2FA is on), Yahoo Mail and iCloud Mail (app-password presets). Add/Test/Delete accounts from the sidebar, with per-provider setup guidance in the Add Account form.
- **Local cache + incremental sync** — messages are stored in SQLite and synced by UID delta (`last_uid` + `uid_validity` per mailbox), so the inbox renders instantly from cache and Refresh only fetches what's new. Per-account sync errors never block other accounts.
- **Reading pane with automatic format detection** — genuinely authored HTML renders in a sanitized, sandboxed iframe (inline `cid:` images embedded, so newsletters display completely); markdown-looking plain text renders as markdown; anything else is clean plain text. Opened messages show a snippet in the list.
- **Attachments** — incoming files are listed with sizes; **Save** writes the decoded file to your OS Downloads folder.
- **Compose, reply & forward** — sending via SMTP from the account of your choice to any number of To, Cc and Bcc recipients, with file attachments up to 12 MB total: XOAUTH2 for Gmail, PLAIN/LOGIN for password providers, always over TLS. **Forward** opens a pre-filled draft with the quoted original message, editable recipients/subject/body, and the original attachments carried over (oversized ones are skipped with a clear notice). HTML mail is forwarded as real HTML: original formatting, styles and inline (`cid:`) images are preserved in an editable draft and sent as a standard `multipart/alternative` message (HTML + plain-text companion, `multipart/related` for inline images, `multipart/mixed` for attachments), matching Gmail, Outlook and Apple Mail. Plain-text mail stays plain text.
- **Read/unread** — opening a message marks it read on the server; the reading pane can toggle the flag either way (synced + cached).
- **Folders, search, move** — Inbox/Starred/Sent/Drafts/Trash/Archive tabs backed by real per-account IMAP folders (UID-delta synced like the inbox); FTS5 full-text search across the whole local cache (scoped to the current folder/account); star/unstar from the list or reading pane; Archive, Delete (permanent from Trash), and Restore-to-Inbox via IMAP MOVE with a COPY+EXPUNGE fallback.
- **Live updates & unread counts** — a per-account IMAP IDLE watcher (25-minute reconnect cycles with fresh auth; 60-second NOOP polling fallback for servers without IDLE) silently syncs new mail as it arrives; per-account unread counts show in the sidebar and the title total.
- **Desktop UI details** — dark primary theme, four app fonts (IBM Plex Mono default, Inter, Ubuntu, System; switch in Settings → Font, follows your OS text-size setting), whole-app zoom (Ctrl + `+` / `-` / `0`, Ctrl + mouse wheel, or Settings → Appearance), an unread taskbar badge that shows the count through 99 and just a red dot above that, email links open in your default browser, a GitHub releases link under Settings → Updates for manual/package-manager installs, draggable sidebar that collapses to an icons-only rail, top-center toasts for confirmations, slim themed scrollbars.

**Security:** passwords and OAuth refresh tokens live **only in the OS keychain** (never in SQLite, config files, or logs); connections are TLS-only; HTML mail is sanitized and sandboxed before display. The git-ignored `dev-config.toml` / `dev-oauth.json` files exist only for the Phase 1 OAuth spike client credentials — account secrets themselves are in the keychain.

## Getting started

**Prerequisites:** Node.js LTS, Rust (stable, via [rustup](https://www.rust-lang.org/tools/install)), and the Tauri platform prerequisites for your OS — see the [Tauri prerequisites guide](https://v2.tauri.app/start/prerequisites/) (Windows: C++ Build Tools + WebView2; Linux: distro webkit/build packages).

```sh
npm install
npm run tauri dev
```

### Windows installer (v1.0.22)

`npm run tauri build` produces a per-user NSIS installer at
`src-tauri/target/release/bundle/nsis/One Mail_1.0.22_x64-setup.exe`.
It is **unsigned**, so SmartScreen may warn about an unknown publisher
("More info → Run anyway") until code signing is set up. Installed data
(SQLite cache) lives in `%APPDATA%\com.local.onemail\`; account secrets stay
in the Windows Credential Manager. Uninstall via Settings → Apps.

### Text too small?

One Mail scales with the OS text-size setting, and you can zoom the whole app
from **v1.0.6** onward: press **Ctrl + `+`** to enlarge, **Ctrl + `-`** to
shrink, **Ctrl + `0`** to reset, or hold **Ctrl** and scroll the mouse wheel.
The same controls are in **Settings → Appearance → Zoom**. The level is saved
per user and restored on the next launch; the range is 50% to 200%.

### Linux: immediate exit on Wayland with NVIDIA

If the app prints

```text
Gdk-Message: ... Error 71 (Protocol error) dispatching to Wayland display.
```

and exits before showing a window, this is a WebKitGTK explicit-sync bug with
the NVIDIA driver ([WebKit #280210](https://bugs.webkit.org/show_bug.cgi?id=280210)),
not a One Mail crash. From **v1.0.5** onward One Mail detects native Wayland +
the NVIDIA kernel module at startup and sets `WEBKIT_DISABLE_DMABUF_RENDERER=1`
automatically.

For older builds, or if another GPU/compositor is affected, launch with:

```sh
WEBKIT_DISABLE_DMABUF_RENDERER=1 one-mail
```

For the AppImage:

```sh
WEBKIT_DISABLE_DMABUF_RENDERER=1 ./One.Mail_1.0.22_amd64.AppImage
```

To make it permanent for menu launches, add
`WEBKIT_DISABLE_DMABUF_RENDERER=1` to `~/.config/environment.d/one-mail.conf`
and sign out and back in, or prefix the desktop file's `Exec=` line with `env`.
The `libayatana-appindicator is deprecated` warning is harmless: it is a tray
library notice, not the cause of the exit.

Other useful commands:

```sh
npm run tauri build   # production installers
npx tsc --noEmit      # frontend typecheck
cd src-tauri && cargo test   # Rust unit tests (SQLite cache, FTS5, snippets, inline images)
```

Release builds also produce the **auto-updater artifacts** (`.sig` + updater
metadata), so the signing key must be in the environment when bundling:

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content "$env:USERPROFILE\.tauri\one-mail-updater.key" -Raw
$env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = Get-Content "$env:USERPROFILE\.tauri\one-mail-updater-password.txt" -Raw
npm run tauri build
```

Windows and Linux releases are built by [`.github/workflows/release.yml`](.github/workflows/release.yml)
on a version tag (`git tag v1.0.22 && git push origin v1.0.22`). The updater in
Settings checks the latest GitHub release; Linux `.deb`/`.rpm` installs are
updated through the package manager. macOS is not built.

### Gmail (OAuth2) setup

Gmail accounts use Google sign-in — there are no Gmail app passwords. One-time setup (~10 min, details in [`dev-config.example.toml`](dev-config.example.toml)):

1. Create/select a Google Cloud project and enable the **Gmail API**.
2. Configure the **OAuth consent screen** (External; add scope `https://mail.google.com/`; add your Google account(s) as test users).
3. Create an **OAuth client ID** of type **Desktop app** and copy its ID/secret into a local `dev-config.toml` (copy the example file; it and the generated `dev-oauth.json` are git-ignored), along with your email.
4. In One Mail: **+ Add account → Gmail → Sign in with Google**, approve in the browser, then **Add account**. The refresh token is stored in your OS keychain.

> **Testing-mode expiry:** while the OAuth consent screen's publishing status is **Testing**, Google expires refresh tokens after 7 days. One Mail detects the revoked token and shows a **Reconnect** button in the sync error banner; reconnecting renews access for another 7 days without losing the account or cached mail. Publish the OAuth app to remove the 7-day limit.

### Zoho Mail

Enable IMAP first in Zoho webmail (**Settings → Mail Accounts → IMAP Access**), then add the account in One Mail with the variant matching your account type/region. With Zoho 2FA on, use an app-specific password (Zoho Accounts → Security → App passwords); the full guided first-time flow is described in `plan.md` §4.

## Architecture

```
Account configs ─► Sync engine (IMAP) ─► Local SQLite ─► UI (unified inbox)
   (keychain secrets)      └► SMTP (lettre, sending)
```

| Layer | Choice |
|---|---|
| App shell | Tauri v2 (system webview, no Electron) |
| UI | React + TypeScript + Vite, IBM Plex Mono |
| Backend | Rust (`src-tauri/src/lib.rs`) — account manager, IMAP sync engine, SMTP sender, SQLite store |
| Local DB | SQLite via `rusqlite` (bundled; includes FTS5) |
| Secrets | OS keychain via `keyring` v4 (`v1` feature) |
| IMAP | `async-imap` 0.12 (UID search/fetch, IDLE live updates), `tokio-native-tls` |
| Parsing | `mail-parser` 1.0 (`MessageParser` v1 API) |
| SMTP | `lettre` 0.11 (PLAIN/LOGIN, XOAUTH2) |

The UI never talks to a mail server directly: it reads the SQLite cache, and sends commands to the Rust backend.

## Project structure

```
src/               React + TypeScript UI (inbox, reading pane, compose, accounts)
src-tauri/src/     Rust backend (commands: accounts, sync, detail, send, OAuth, keychain)
research/          Primary-source verification notes behind plan.md §4/§10
plan.md            Project plan: phases, presets, data model, design system, themes roadmap
dev-config.example.toml   Gmail OAuth client template (copy to git-ignored dev-config.toml)
```

## Roadmap

- **Phase 6** — Outlook.com via Microsoft Entra OAuth2 (XOAUTH2 for IMAP + SMTP).
- **Phase 7** — Installers, code signing/notarization, auto-update.
- **Phase 8 (finishing touch)** — ✅ Shipped: Dark (primary), Monochrome and Light themes (Settings → Appearance) plus IBM Plex Mono, Inter, Ubuntu and System fonts (Settings → Font), all persisted across restarts (colors/type only; layout unchanged).

## Recommended IDE setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)
