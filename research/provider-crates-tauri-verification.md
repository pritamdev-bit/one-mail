# Provider presets, Tauri guidance, and Rust crate verification

Research for: `plan.md` (multi-account email client — Tauri + Rust + React, IMAP/SMTP)
Accessed: **2026-12-06**
Method: primary sources only — official provider help/support/developer docs, official Tauri v2 docs, docs.rs crate documentation, and the crates.io API / crate repositories. No blogs, tutorials, or secondary summaries are cited as authority. Anything not found on a primary source is marked **UNVERIFIED** rather than guessed.
Location note: this repo has no existing notes convention (only the plan at the root), so this new `research/` folder is used, per the task instructions.

How to use this file: the summary table in §1 is the corrected preset data to copy into plan §4. §5 lists every place the plan disagrees with a primary source. §6 is the explicit unresolved list.

---

## 1. Verified provider presets (summary)

| Provider | IMAP host : port (security) | SMTP host : port (security) | Auth method | Username convention | User prerequisite before adding the account |
|---|---|---|---|---|---|
| Gmail | `imap.gmail.com:993` (implicit SSL/TLS) | `smtp.gmail.com:465` (implicit SSL/TLS) **or** `smtp.gmail.com:587` (STARTTLS) | App password (requires 2-Step Verification) **or** OAuth 2.0 (XOAUTH2); Google now pushes "Sign in with Google" and discourages app passwords | Full email address | Turn on 2-Step Verification, then create an app password — if using the app-password path. No IMAP enable step: for personal accounts IMAP is always on since Jan 2025 |
| Zoho Mail | Personal/free: `imap.zoho.com:993` (SSL). Paid org (domain-hosted): `imappro.zoho.TLD:993` (SSL), TLD varies by data center (see §2.2) | Personal/free: `smtp.zoho.com` — `465` SSL or `587` TLS. Paid org: `smtppro.zoho.TLD` — same ports | Account password; **application-specific password only if two-factor authentication is enabled** | Full Zoho Mail address (`you@yourdomain.com` or the `@zohomail.com` / `@zoho.com` address) | Enable IMAP Access in Zoho Mail webmail settings (Settings → Mail Accounts → IMAP Access) before configuring any client. If 2FA is on, generate an app-specific password in Zoho Accounts |
| Yahoo Mail | `imap.mail.yahoo.com:993` (SSL) | `smtp.mail.yahoo.com:465` **or** `587` (Yahoo states "Requires SSL: Yes" for both; see UNVERIFIED U3) | App password (generated, third-party) | Full email address | Yahoo Account Security page → "Create app password" under External connections. Note: app passwords are not available for all accounts |
| iCloud Mail | `imap.mail.me.com:993` (SSL required; try TLS on SSL error) | `smtp.mail.me.com:587` (SSL required; try TLS/STARTTLS on error) | App-specific password (requires two-factor authentication on the Apple Account) | IMAP: usually just the name part (`johnappleseed`, not `@icloud.com`); if that fails, try the full address. SMTP: **full** iCloud Mail address | Enable two-factor authentication, then create an app-specific password at account.apple.com → Sign-In and Security → App-Specific Passwords |
| Outlook.com (Outlook/Hotmail/Live) | `outlook.office365.com:993` (SSL/TLS) | `smtp-mail.outlook.com:587` (STARTTLS) | **OAuth 2.0 / Modern Auth only** (SASL XOAUTH2). Basic auth and app passwords no longer work | Full email address | Register the app with Microsoft Entra (Phase 6) **and** the user must enable POP/IMAP access in Outlook.com settings — it is disabled by default |

Sources per row are detailed in §2. Mozilla/Gmail session limits and other implementation-relevant facts are in §2.1.

---

## 2. Provider details (verified against official docs)

### 2.1 Gmail

- Server addresses and ports: IMAP `imap.gmail.com:993` implicit SSL/TLS; SMTP `smtp.gmail.com:465` implicit SSL/TLS; SMTP `smtp.gmail.com:587` STARTTLS. Incoming `imap.gmail.com:993` and `pop.gmail.com:995` require implicit SSL/TLS. [Google for Developers — IMAP, POP, and SMTP](https://developers.google.com/workspace/gmail/imap/imap-smtp)
- All three servers support OAuth 2.0 via SASL XOAUTH2. [Google for Developers — IMAP, POP, and SMTP](https://developers.google.com/workspace/gmail/imap/imap-smtp)
- Session limits: POP sessions last ~7 days; IMAP sessions ~24 hours; OAuth-authenticated IMAP sessions last approximately the access-token validity (usually 1 hour). Relevant to Phase 5 reconnect/backoff. [Google for Developers — IMAP, POP, and SMTP](https://developers.google.com/workspace/gmail/imap/imap-smtp)
- App passwords: a 16-digit passcode; "can only be used with accounts that have 2-Step Verification turned on"; to create one you need 2-Step Verification. Exceptions where the option may not appear: 2-Step Verification set up only for security keys, work/school/org accounts, or Advanced Protection. App passwords are revoked when the Google Account password changes. Google states app passwords "aren't recommended and are unnecessary in most cases" and prefers "Sign in with Google". [Google Account Help — Sign in with app passwords](https://support.google.com/accounts/answer/185833?hl=en)
- Current client guidance: "Gmail no longer supports third-party apps or devices which require you to share your Google username and password… look for the option to 'Sign in with Google'." For personal Google Accounts, starting January 2025 the Enable/Disable IMAP choice won't be available — "IMAP access is always turned on in Gmail". App password is still mentioned as a fallback troubleshooting step when 2-Step Verification is used. [Gmail Help — Add Gmail to another email client](https://support.google.com/mail/answer/7126229?hl=en)
- Client settings table: SMTP `smtp.gmail.com`, Requires SSL Yes, Requires TLS Yes (if available), Requires Authentication Yes, Port for TLS/STARTTLS 587; username field = "Your email address". [Gmail Help — Read Gmail messages using POP](https://support.google.com/mail/answer/7104828?hl=en)

### 2.2 Zoho Mail

- You must enable IMAP before configuring a client: log in to Zoho Mail → Settings → Mail Accounts → click the primary address → under IMAP, check **IMAP Access** → Save. [Zoho Mail Help — Access via IMAP](https://www.zoho.com/mail/help/imap-access.html)
- Incoming: personal users (`username@zohomail.com`) and free organizations use `imap.zoho.com:993`, SSL Yes. Paid organizations with a domain-based address use `imappro.zoho.com:993`, SSL Yes (US data center shown; TLD varies, below). [Zoho Mail Help — Access via IMAP](https://www.zoho.com/mail/help/imap-access.html)
- Outgoing: personal/free `smtp.zoho.com`, port 465 with SSL or 587 with TLS, authentication required. Paid org `smtppro.zoho.com`, same ports. [Zoho Mail Help — Access via IMAP](https://www.zoho.com/mail/help/imap-access.html) and [Zoho Mail Help — SMTP Server Configuration](https://www.zoho.com/mail/help/zoho-smtp.html)
- Username/email: enter your Zoho username or complete Zoho Mail address; for domain-hosted mail the address is `you@yourdomain.com`. Password is the account password, or an application-specific password if two-factor authentication is enabled. [Zoho Mail Help — Access via IMAP](https://www.zoho.com/mail/help/imap-access.html)
- Application-specific passwords are conditional: "You might require an Application-specific Password to set up the account for other devices if you have enabled Two-Factor Authentication." Generation: Zoho Accounts → Security → App passwords → Generate New Password; name the app; the password is shown once; enter it without spaces. Zoho's TFA page describes the same flow for POP/IMAP/ActiveSync access. [Zoho Mail Help — Two-factor Authentication](https://www.zoho.com/mail/help/adminconsole/two-factor-authentication.html)
- Regional hosts: Zoho's autodiscovery doc gives sample IMAP hostnames per data center — US `imappro.zoho.com`, IN `imappro.zoho.in`, EU `imappro.zoho.eu`, CN `imap.zoho.com.cn`, JP `imap.zoho.jp`, AU `imap.zoho.com.au`. [Zoho Mail Help — Autodiscovery Settings](https://www.zoho.com/mail/help/adminconsole/autodiscovery-settings.html) Zoho also states the precise per-account server details are shown in the account's own "Server Configurations Details" section in webmail settings, and that using incorrect details stops the client working. [Zoho Mail Help — Access via IMAP](https://www.zoho.com/mail/help/imap-access.html)
- Caveats on the same IMAP page: for **newly signed-up free-plan users, IMAP Access will not be available** (while the tables still list free-organization servers) — see D8/U1. SAML-login users must generate an application-specific password for IMAP clients. Federated sign-in users cannot sign in to IMAP with their external account and may need to generate a Zoho password. [Zoho Mail Help — Access via IMAP](https://www.zoho.com/mail/help/imap-access.html)

### 2.3 Yahoo Mail

- Incoming IMAP: `imap.mail.yahoo.com` port 993, Requires SSL Yes. Outgoing SMTP: `smtp.mail.yahoo.com` port 465 or 587, Requires SSL Yes, Requires authentication Yes. Login: email address = your full email address; password = Generate App Password. [Yahoo Help — IMAP server settings for Yahoo Mail](https://help.yahoo.com/kb/SLN4075.html)
- App password generation: sign in to the Yahoo Account Security page → under "External connections," click **Create app password** → name the app → Generate password → use the one-time password in the third-party app. Yahoo warns to use a browser you've signed into Yahoo with for several days in a row and avoid Incognito mode, and that app passwords "aren't available for all accounts." App passwords remain active even if you change your main account password; delete one to invalidate it. [Yahoo Help — Generate and manage 3rd-party app passwords](https://help.yahoo.com/kb/SLN15241.html)

### 2.4 iCloud Mail

- IMAP: server `imap.mail.me.com`, SSL Required Yes (try TLS if SSL errors), port 993. Username: "usually the name of your iCloud Mail email address (for example, johnappleseed, not johnappleseed@icloud.com). If your email client app can't connect… try using the full address." Password: generate an app-specific password. [Apple Support — iCloud Mail server settings for other email client apps](https://support.apple.com/en-us/102525)
- SMTP: server `smtp.mail.me.com`, SSL Required Yes (try TLS or STARTTLS on error), port 587, SMTP Authentication Required Yes. Username: **full** iCloud Mail address (`johnappleseed@icloud.com`, not just the name). Password: the same app-specific password. iCloud Mail does not support POP. [Apple Support — iCloud Mail server settings](https://support.apple.com/en-us/102525)
- App-specific passwords require two-factor authentication on the Apple Account. Generate at account.apple.com → Sign-In and Security → App-Specific Passwords → Generate. Up to 25 active app-specific passwords; changing/resetting the primary Apple Account password revokes all of them automatically. [Apple Support — Sign in to apps with app-specific passwords](https://support.apple.com/en-us/102654)

### 2.5 Outlook.com (Outlook/Hotmail/Live)

- Manual server settings: IMAP server `outlook.office365.com` port 993, SSL/TLS, Authentication OAuth2/Modern Auth. SMTP server `smtp-mail.outlook.com` port 587, STARTTLS, Authentication OAuth2/Modern Auth. Username = your email address. Page notes: "POP & IMAP access is disabled by default" and "Outlook.com requires the use of Modern Auth / OAuth2." [Microsoft Support — POP, IMAP, and SMTP settings for Outlook.com](https://support.microsoft.com/en-us/outlook/pop-imap-and-smtp-settings-for-outlook-com)
- Enabling access (a manual step the plan currently omits): Settings → Mail → Forwarding and IMAP → toggle "Let devices and apps use IMAP" ON → Save. [Microsoft Support — POP, IMAP, and SMTP settings for Outlook.com](https://support.microsoft.com/en-us/outlook/pop-imap-and-smtp-settings-for-outlook-com)
- Basic authentication is disabled: "Basic authentication is now disabled in all tenants… no one (you or Microsoft support) can re-enable Basic authentication"; "The deprecation of basic authentication also prevents the use of app passwords with apps that don't support two-step verification." OAuth 2.0 support for POP, IMAP, and SMTP AUTH was released in 2020. [Microsoft Learn — Deprecation of Basic authentication in Exchange Online](https://learn.microsoft.com/en-us/exchange/clients-and-mobile-in-exchange-online/deprecation-of-basic-authentication-exchange-online)
- OAuth implementation contract: (1) register the application with Microsoft Entra, (2) get an access token, (3) authenticate with SASL XOAUTH2 — `base64("user=" + userName + "^Aauth=Bearer " + accessToken + "^A^A")`, sent as `AUTHENTICATE XOAUTH2 <base64>` for IMAP and `AUTH XOAUTH2 <base64>` for SMTP. Scopes: IMAP `https://outlook.office.com/IMAP.AccessAsUser.All`, SMTP AUTH `https://outlook.office.com/SMTP.Send`; request `offline_access` for refresh tokens. The page states this is available for both Microsoft 365 and Outlook.com users. [Microsoft Learn — Authenticate an IMAP, POP or SMTP connection using OAuth](https://learn.microsoft.com/en-us/exchange/client-developer/legacy-protocols/how-to-authenticate-an-imap-pop-smtp-application-by-using-oauth)

---

## 3. Tauri guidance (plan §§3, 7, 8.5, Phase 7)

All pointers below are to the official **v2** documentation at v2.tauri.app. Version caveat: crates.io lists Tauri's latest stable as **2.13.0** (2026-11-28) with a `3.0.0-alpha.6` also published ([crates.io API — tauri](https://crates.io/api/v1/crates/tauri)). Pin the v2 line (e.g. `tauri = "2"`); do not install the alpha from `max_version`.

### 3.1 Frontend tooling: Vite vs Next.js static export (plan §3)

- **create-tauri-app** scaffolds official templates including React with a TypeScript flavor (also Vanilla, Vue, Svelte, Solid, Angular, Preact). There is **no Next.js template** — Next.js is an "add to existing project" path. The create page's manual example is a Vite app (`npm create vite@latest`) followed by `npx tauri init`. [Tauri — Create a Project](https://v2.tauri.app/start/create-project/)
- **Vite guide** (accurate as of Vite 8): use `../dist` as `frontendDist`, dev server on `http://localhost:5173` with `strictPort: true`, ignore `src-tauri` in the watcher, expose `TAURI_ENV_*` via `envPrefix`, build target `chrome105` on Windows / `safari13` elsewhere. [Tauri — Vite](https://v2.tauri.app/start/frontend/vite/)
- **Next.js guide** (accurate as of Next.js 14.2.3): "Use static exports by setting `output: 'export'`. Tauri doesn't support server-based solutions." Use `out` as `frontendDist`; also `images: { unoptimized: true }` and an `assetPrefix` pointing at the dev host outside production. [Tauri — Next.js](https://v2.tauri.app/start/frontend/nextjs/)
- Verdict: the plan's "Vite is the simpler path" is correct and is the route `create-tauri-app` supports for React + TypeScript. Next.js static export works but is a manual setup with no server features (no SSR/API routes) and its guide is pinned to an older Next version — re-check at scaffold time (see D14).

### 3.2 Platform prerequisites (plan §3, Phase 0)

From [Tauri — Prerequisites](https://v2.tauri.app/start/prerequisites/):

- **Windows:** Microsoft C++ Build Tools with the "Desktop development with C++" workload; Microsoft Edge WebView2 (already installed on Windows 10 version 1803 and later); VBSCRIPT optional feature only if building MSI installers (`"targets": "msi"` or `"all"`), which Tauri notes is enabled by default today but is being deprecated.
- **macOS:** Xcode (macOS Catalina 10.15 and later systems); launch Xcode once after installing.
- **Linux:** distro-specific system packages; the Debian example is `libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`.
- **Rust:** installed via rustup on all platforms.
- **Node.js:** LTS version, only if using a JavaScript frontend framework.

### 3.3 Permission / capability model (plan §8.5) — corrected mechanism

- Capabilities define which permissions are granted or denied for which windows/webviews; files live in `src-tauri/capabilities/` as JSON or TOML, or inline via `app.security.capabilities` in `tauri.conf.json`. A window in multiple capabilities merges their permissions. [Tauri — Capabilities](https://v2.tauri.app/security/capabilities/)
- Permissions are TOML definitions (in `src-tauri/permissions/` for app-defined ones) with identifiers like `<plugin>:default` and `<plugin>:<command-name>`; a permission is only effective when a capability references it. [Tauri — Permissions](https://v2.tauri.app/security/permissions/)
- **Important nuance for §8.5:** "By default, all commands that you registered in your app (using `tauri::Builder::invoke_handler`) are allowed to be used by all the windows and webviews of the app. To change that, consider using `AppManifest::commands`" in `build.rs` (`tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(&["your_command"]))`). Capabilities gate plugin/core commands; your own commands need this manifest restriction to be least-privilege. [Tauri — Capabilities](https://v2.tauri.app/security/capabilities/)
- Related pointers: command scopes ([Tauri — Command Scopes](https://v2.tauri.app/security/scope/)) and CSP. CSP protection "is only enabled if set on the Tauri configuration file" and should be as restricted as possible — note this governs the app's own pages; rendering untrusted email HTML remains an app-level design choice (sandbox/iframe, script blocking) that Tauri's CSP page does not by itself solve. [Tauri — Content Security Policy](https://v2.tauri.app/security/csp/)

### 3.4 Bundling, signing, auto-update (plan Phase 7)

- `npm run tauri build` builds and by default bundles for the configured formats; `--no-bundle` and `tauri bundle --bundles app,dmg` variants are documented. Version comes from `tauri.conf.json > version`, falling back to Cargo.toml. [Tauri — Distribute](https://v2.tauri.app/distribute/)
- Per-platform distribution and signing pages (linked from the Distribute index): Windows Installer / Microsoft Store, macOS App Bundle / DMG / App Store, Linux Debian / RPM / AppImage / Flatpak / Snapcraft / AUR, plus signing pages for macOS (code signing and notarization), Windows, and Linux. The index states signing is required on most platforms and that macOS distribution outside the App Store requires both signing and notarization. [Tauri — Distribute](https://v2.tauri.app/distribute/)
- Auto-update is a plugin (`npm run tauri add updater`): update signing "cannot be disabled" — a public key goes in `tauri.conf.json` (`bundle.createUpdaterArtifacts`, `plugins.updater.pubkey`/`endpoints`), private key signs artifacts at build time via `TAURI_SIGNING_PRIVATE_KEY`; frontend access needs the `updater:default` permission in capabilities. The updater page also states a Rust version of at least 1.94 for that plugin. [Tauri — Updater plugin](https://v2.tauri.app/plugin/updater/)

---

## 4. Rust crates (plan §3 — "nothing is verified yet" now verified)

Versions/dates from the [crates.io API](https://crates.io/api/v1/crates/) (latest stable); API surface from docs.rs. All six named crates exist and are actively released except `imap`'s stable line (see its note).

| Crate | Latest stable (release date) | Repository | Key API surface verified on docs.rs | Status for this plan |
|---|---|---|---|---|
| `async-imap` | 0.12.0 (2026-09-30), rust 1.88, edition 2024 | github.com/async-email/async-imap | `Client::new(stream)`, `Client::login`, `Client::authenticate` + `Authenticator` trait, `Session::{select, fetch, uid_fetch, uid_search, uid_store, store, list, status, idle, logout}` | **Viable and current.** Preferred IMAP choice. Runtime feature required (`runtime-tokio` or `runtime-async-std`) |
| `imap` | 2.4.1 stable (**2021-01-13**); only newer releases are 3.0.0 alphas, latest 3.0.0-alpha.15 (2025-02-08) | github.com/jonhoo/rust-imap | Synchronous `imap::connect` / `connect_starttls`, `Client::{login, authenticate}`, `Session` | **Effectively unmaintained stable line.** Do not treat as equivalent to `async-imap`; the 3.x line is pre-release |
| `mail-parser` | 1.0.4 (2026-12-03); crates.io API lists rust_version 1.98 — re-check at install time | github.com/stalwartlabs/mail-parser | `MessageParser::new().parse(raw)` → `Message`; `subject()`, `body_text(0)`, `MessageRef::{text_body, html_body, attachments}`, `MessagePart::{decoded, text, children}` | Viable and current. **v1 API is `MessageParser`-based** — older remembered examples will not compile |
| `lettre` | 0.11.25 (2026-12-02), requires Rust 1.85+ | github.com/lettre/lettre | `Message::builder()`, `SmtpTransport::relay(..).credentials(Credentials::new(..)).authentication(vec![Mechanism::Plain]).build()`, `Transport::send`; async via `AsyncSmtpTransport` + `tokio1`/`async-std1` executor | Viable and current. SMTP AUTH mechanisms include **Plain, Login, and Xoauth2** — relevant to Phase 6 Outlook/Gmail OAuth sending |
| `keyring` | 4.2.0 (2026-08-29), rust 1.88 | github.com/open-source-cooperative/keyring-rs | Features `v1` / `cli`. v1: `keyring::v1::Entry::{new, set_password, get_password, set_secret, get_secret, delete_credential, store_status}`; backends: macOS Keychain Services, Windows Credential Manager, \*nix Secret Service | Viable, but **v4 changed the shape** (see below). Plan must name the feature + path |
| `rusqlite` | 0.43.0 (2026-11-15), rust 1.89 | github.com/rusqlite/rusqlite | Synchronous `Connection::{open, execute, prepare}`, `query_map`, `params!`/`named_params!` macros, `Transaction`/`Savepoint` | Viable and current. Synchronous API — plan how it shares a Tauri async runtime (blocking calls / spawn_blocking) |
| `sqlx` | 0.9.1 (2026-11-18), rust 1.94 per crates.io API | github.com/launchbadge/sqlx | Async `SqlitePool`/`SqliteConnection`, `sqlx::query` / `query_as` functions, compile-time-checked `query!` macro family, `migrate!` | Viable and current. Async-native, but the macro workflow and runtime feature selection (`runtime-tokio`) are extra moving parts vs rusqlite |

Crate docs: [async-imap](https://docs.rs/async-imap/latest/async_imap/), [imap](https://docs.rs/imap/latest/imap/), [mail-parser](https://docs.rs/mail-parser/latest/mail_parser/), [lettre](https://docs.rs/lettre/latest/lettre/), [keyring](https://docs.rs/keyring/latest/keyring/), [rusqlite](https://docs.rs/rusqlite/latest/rusqlite/), [sqlx](https://docs.rs/sqlx/latest/sqlx/).

### 4.1 Notes per crate

- **async-imap 0.12.0** — The crate page shows connecting by passing an already-TLS (port 993) or plain (143 + STARTTLS upgrade via `run_command_and_check_ok("STARTTLS", None)`) stream to `Client::new()`, then `login` (username/password) or `authenticate` (SASL via the pluggable `Authenticator` trait), yielding a `Session`. The `Session` page confirms the methods the plan needs, including `uid_fetch`/`uid_search`/`uid_store` for Phase 3 incremental sync and `idle()` plus an `unsolicited_responses` channel for Phase 5 IDLE. Features: default `runtime-async-std`; `runtime-tokio` available — pick the one matching the app runtime. [async-imap crate docs](https://docs.rs/async-imap/latest/async_imap/) · [Session docs](https://docs.rs/async-imap/0.12.0/async_imap/struct.Session.html) · [crates.io API](https://crates.io/api/v1/crates/async-imap)
- **imap 2.4.1** — Synchronous API (`connect` returns an unauthenticated `Client`; example uses blocking `native_tls`). Stable 2.4.1 dates to 2021-01-13; everything since is 3.0.0-alpha pre-releases. Treat the stable crate as frozen. [imap crate docs](https://docs.rs/imap/latest/imap/) · [crates.io API](https://crates.io/api/v1/crates/imap)
- **mail-parser 1.0.4** — v1 is a rewrite-style API: `MessageParser::new().parse(raw)` (also `parse_owned`, `parse_headers`, `parse_with`); `Message` exposes `parts()`/`messages()`, RFC 8621 body lists (`text_body`, `html_body`, `attachments`), checked decoding variants, and never fails hard on malformed input (problems reported via flags). Optional `full_encoding` (multi-byte charsets via `encoding_rs`) and `serde` features. [mail-parser crate docs](https://docs.rs/mail-parser/latest/mail_parser/)
- **lettre 0.11.25** — Typed `Message` builder; `SmtpTransport` (sync) and `AsyncSmtpTransport` (tokio1/async-std1) with connection pooling; TLS via `native-tls` (default), `boring-tls`, or `rustls` (+ a crypto provider and a certificate-verification backend must be chosen for rustls). The SMTP module states AUTH is implemented "with PLAIN, LOGIN and XOAUTH2 mechanisms", and `Mechanism` is an enum with variants `Plain`, `Login`, `Xoauth2`. How `Credentials` maps onto an XOAUTH2 token was not read in this research — see U6. [lettre crate docs](https://docs.rs/lettre/latest/lettre/) · [SMTP module](https://docs.rs/lettre/latest/lettre/transport/smtp/index.html) · [Mechanism enum](https://docs.rs/lettre/latest/lettre/transport/smtp/authentication/enum.Mechanism.html)
- **keyring 4.2.0** — Operates in `v1` or `cli` feature modes. The `v1` module is the classic behavior: `Entry::new(service, username)` then `set_password`/`get_password`/`set_secret`/`get_secret`/`delete_credential`, with `Entry::store_status()` to check credential-store initialization at runtime; platform stores are macOS Keychain Services, Windows Credential Manager, and \*nix Secret Service. The crate page explicitly steers apps wanting store selection/control away from this crate's `cli` mode toward **`keyring-core`** (latest stable 1.1.0 per crates.io API) plus specific stores. The crate root re-exports both `cli::*` and `v1::*` — use explicit `keyring::v1::Entry` paths to avoid ambiguity. [keyring crate docs](https://docs.rs/keyring/latest/keyring/) · [v1 module](https://docs.rs/keyring/latest/keyring/v1/) · [Entry](https://docs.rs/keyring/4.2.0/keyring/v1/struct.Entry.html)
- **rusqlite 0.43.0** — Ergonomic synchronous wrapper: `Connection::open`/`open_in_memory`, `execute` with `params!`, `prepare` + `query_map`. Bundled SQLite via `libsqlite3-sys`. [rusqlite crate docs](https://docs.rs/rusqlite/latest/rusqlite/)
- **sqlx 0.9.1** — Async toolkit; SQLite driver is runtime-agnostic except `SqlitePool` (timeouts/internal tasks need a runtime feature, tokio or async-std). Provides runtime `query`/`query_as` functions and the compile-time-checked `query!` macro family. [sqlx crate docs](https://docs.rs/sqlx/latest/sqlx/)

---

## 5. Discrepancies between the plan and primary sources

- **D1 — Outlook IMAP host (plan §4).** Plan guesses `imap-mail.outlook.com` (marked verify). Microsoft's current settings page lists **`outlook.office365.com:993` SSL/TLS OAuth2** for IMAP. SMTP is `smtp-mail.outlook.com:587` STARTTLS OAuth2. [Microsoft Support](https://support.microsoft.com/en-us/outlook/pop-imap-and-smtp-settings-for-outlook-com)
- **D2 — Outlook does have a manual step (plan §4 "no manual step", Phase 6).** Microsoft: "POP & IMAP access is disabled by default" — the user must turn on "Let devices and apps use IMAP" in Outlook.com Settings → Mail → Forwarding and IMAP. The Add Account flow for Outlook must show this step. [Microsoft Support](https://support.microsoft.com/en-us/outlook/pop-imap-and-smtp-settings-for-outlook-com)
- **D3 — Outlook "OAuth2 only" conclusion is right; Microsoft's own support page is internally stale.** The same settings page that requires OAuth2 also has a leftover sentence suggesting an app password may be needed. Microsoft Learn is unambiguous: basic authentication (which includes app passwords) is disabled and cannot be re-enabled. Trust the Learn page; do not implement an app-password fallback for Outlook. [Microsoft Learn — Deprecation of Basic authentication](https://learn.microsoft.com/en-us/exchange/clients-and-mobile-in-exchange-online/deprecation-of-basic-authentication-exchange-online)
- **D4 — iCloud username (plan §4).** Plan: "use the full email address as username" (both protocols). Apple: IMAP username is *usually just the name part* (`johnappleseed`), full address only as a fallback; SMTP username *is* the full address. The preset model may need separate IMAP/SMTP usernames or a try-short-then-full login sequence. [Apple Support](https://support.apple.com/en-us/102525)
- **D5 — iCloud SMTP security mode (plan §4 "587 (STARTTLS)").** Apple states "SSL Required: Yes" for `smtp.mail.me.com:587` and advises trying TLS/STARTTLS only if SSL errors. Encode port 587 with STARTTLS-capable handling and a fallback, rather than assuming implicit equivalence either way. [Apple Support](https://support.apple.com/en-us/102525)
- **D6 — Gmail auth posture (plan §§1, 4, Phase 1).** The plan treats app passwords as the normal Gmail path. Google's current help says Gmail "no longer supports third-party apps or devices which require you to share your Google username and password," pushes "Sign in with Google" (OAuth2), calls app passwords not recommended/unnecessary, and notes app passwords may be unavailable entirely (security-key-only 2SV, org accounts, Advanced Protection). Also, personal Gmail IMAP is always on since Jan 2025 — there is no "enable IMAP" step to document, and app passwords are revoked on Google password change. Phase 1's hardcoded-app-password spike will fail for accounts in the exception groups; keep the plan's OAuth2 option (§12 Q2) visibly open. [Gmail Help](https://support.google.com/mail/answer/7126229?hl=en) · [Google Account Help](https://support.google.com/accounts/answer/185833?hl=en)
- **D7 — Zoho app-specific password is conditional (plan §4 "then create an app-specific password").** Zoho's IMAP and TFA pages both condition it on two-factor authentication being enabled ("You *might* require…"). If 2FA is off, the account password is used. The Add Account steps should branch on 2FA status. SAML users are the exception (app-specific password required). [Zoho](https://www.zoho.com/mail/help/imap-access.html) · [Zoho TFA](https://www.zoho.com/mail/help/adminconsole/two-factor-authentication.html)
- **D8 — Zoho host model is two axes, not one (plan §4/§9 "host depends on region").** Axis 1: account type — personal/free (`imap.`/`smtp.`) vs paid domain-hosted (`imappro.`/`smtppro.`). Axis 2: data-center TLD (`.com`, `.in`, `.eu`, `.com.cn`, `.jp`, `.com.au` in Zoho's sample table). Zoho also says the authoritative values are shown per-account in webmail settings. Contradiction to resolve by testing: the IMAP page lists free-organization servers yet notes IMAP is unavailable for newly signed-up free users. [Zoho IMAP](https://www.zoho.com/mail/help/imap-access.html) · [Zoho Autodiscovery](https://www.zoho.com/mail/help/adminconsole/autodiscovery-settings.html)
- **D9 — Yahoo 587 security labeling (plan §4 "465 or 587 (SSL)").** Yahoo's page says "Requires SSL: Yes" for both ports without distinguishing implicit TLS (465) from STARTTLS (587). Port 587 must not be treated as implicit TLS; verify behavior in the Phase 2/§11 per-provider check and record the working mode (U3). [Yahoo Help](https://help.yahoo.com/kb/SLN4075.html)
- **D10 — keyring v4 API change (plan §3/§6).** The plan assumes a classic root-level `keyring` API. Verified 4.2.0 requires choosing the `v1` (or `cli`) feature and using `keyring::v1::Entry`; the crate docs steer control-seeking apps to `keyring-core` + stores. Pin feature + path in the plan, and note the root re-exports both `cli::*` and `v1::*`. [keyring docs](https://docs.rs/keyring/latest/keyring/v1/)
- **D11 — `async-imap` and `imap` are no longer equivalent choices (plan §3).** `imap` stable 2.4.1 is from Jan 2021 (3.x is alpha-only); `async-imap` 0.12.0 shipped Sep 2026 and is async with `uid_*` and `idle()` methods confirmed. Prefer `async-imap`; treat `imap` as a fallback only. [crates.io API — imap](https://crates.io/api/v1/crates/imap) · [crates.io API — async-imap](https://crates.io/api/v1/crates/async-imap)
- **D12 — mail-parser v1 API (plan §3 rule applies).** Current examples start from `MessageParser::new().parse(..)` with an index-based `Message` store — not the older functions many write-ups show. The plan's "confirm on docs.rs, don't code from memory" rule (plan §3/§10) is exactly right here. [mail-parser docs](https://docs.rs/mail-parser/latest/mail_parser/)
- **D13 — Tauri least-privilege has a gap for app commands (plan §8.5).** Capabilities/permissions gate plugin and core commands, but **app-registered commands are allowed for all windows/webviews by default**; restricting them requires `AppManifest::commands` in `build.rs`. §8.5's intent needs this mechanism named. [Tauri — Capabilities](https://v2.tauri.app/security/capabilities/)
- **D14 — Frontend guide versions are pinned (plan §3).** Tauri's Vite guide is "accurate as of Vite 8" and its Next.js guide "as of Next.js 14.2.3"; `create-tauri-app` has no Next.js template (manual path only). Re-check both guides against the versions actually scaffolded in Phase 0. [Tauri — Vite](https://v2.tauri.app/start/frontend/vite/) · [Tauri — Next.js](https://v2.tauri.app/start/frontend/nextjs/) · [Tauri — Create a Project](https://v2.tauri.app/start/create-project/)
- **D15 — Tauri version line (plan §3/§10 "version you install").** crates.io now also carries Tauri `3.0.0-alpha.6`; all v2 doc pointers in this file target the stable 2.x line (latest stable 2.13.0, 2026-11-28). Pin `tauri = "2"` and re-run this check if the scaffold resolves otherwise. [crates.io API — tauri](https://crates.io/api/v1/crates/tauri)
- **D16 — Rust toolchain floors differ per crate (plan §3/Phase 0).** Verified `rust_version` values (crates.io API): lettre 1.85+, async-imap 1.88 (edition 2024), keyring 1.88, rusqlite 1.89, sqlx 1.94, mail-parser 1.0.4 lists 1.98 (re-check at install — U5); Tauri's updater plugin page states Rust ≥1.94. Phase 0 should install current stable rustup and record each crate's floor. [crates.io API](https://crates.io/api/v1/crates/)
- **D17 — Gmail long-lived connection limits (plan §9/Phase 5).** Beyond generic "connections drop", Google documents IMAP sessions ~24h and OAuth sessions bounded by token validity (~1h), after which the client must reconnect/re-authenticate. The Phase 5 reconnect design should assume routine expiry, not just failure. [Google for Developers](https://developers.google.com/workspace/gmail/imap/imap-smtp)
- **D18 — Zoho username line inconsistency (plan §4).** Zoho's IMAP table prints the personal username as `username@zoho.com` while its own text says "complete Zoho Mail address" (personal addresses are `@zohomail.com` per the same page). Use the full account email address as username (U2). [Zoho](https://www.zoho.com/mail/help/imap-access.html)

---

## 6. Other explicit "verify / confirm" items (plan §§3, 7, 10, 11)

### Plan §3
- "Confirm the current recommendation in the Tauri docs" (Vite vs Next.js) — **resolved**: §3.1 above. Vite + React + TS via create-tauri-app is the supported simple path; Next.js requires static export (`output: 'export'`), manual setup.
- "Crates to evaluate… nothing is verified yet" — **resolved**: §4 above (versions, maintenance, API surface). One crate (`imap`) is effectively superseded by `async-imap` for new work.
- "Confirm the method exists on docs.rs… Do not code from memory" — **applied throughout §4**; notably `mail-parser` v1 and `keyring` v4 both break memory-based code.

### Plan §7 (build phases)
- Phase 0 "follow the current Tauri docs for each OS" — **resolved**: per-OS prerequisites in §3.2 (Windows C++ tools + WebView2 + VBSCRIPT-for-MSI caveat; macOS Xcode; Linux package list; rustup; Node LTS only for JS frontends).
- Phase 3 incremental sync (`uid_validity`/`last_uid`) — **API existence verified**: `async-imap` `Session::{select, uid_fetch, uid_search, status}` (STATUS returns UIDVALIDITY/UIDNEXT per docs). Server behavior per provider remains a §11 test item.
- Phase 5 IMAP IDLE — **API existence verified**: `async-imap` `Session::idle()` (Handle in `extensions::idle`) plus `unsolicited_responses`; `noop()` available for the polling fallback. [Session docs](https://docs.rs/async-imap/0.12.0/async_imap/struct.Session.html)
- Phase 6 OAuth2/Outlook — **verified**: Entra app registration steps, scopes (`IMAP.AccessAsUser.All`, `SMTP.Send`, `offline_access` for refresh tokens), and the XOAUTH2 wire format. [Microsoft Learn](https://learn.microsoft.com/en-us/exchange/client-developer/legacy-protocols/how-to-authenticate-an-imap-pop-smtp-application-by-using-oauth) Client-side: `async-imap` `Client::authenticate` + `Authenticator` trait exists (trait method signatures not read — U4); lettre SMTP `Mechanism::Xoauth2` exists (credential mapping not read — U6).
- Phase 7 "follow the current Tauri bundling docs" — **resolved as pointers**: §3.4 (build/bundle commands, per-OS formats, signing/notarization pages, updater plugin with mandatory signing).

### Plan §10 (verification checklist)
- Crate versions/method names on docs.rs — done in §4 (re-check against the versions Phase 0 actually installs).
- Tauri APIs/config for the installed version — v2 pointers in §3, with the 2.x pin caveat (D15).
- Provider host/port/security mode on official pages — done in §1–§2.
- Provider app-password/OAuth rules — done in §2 (notably: Gmail discourages app passwords; Outlook forbids them; Zoho's are 2FA-conditional; Yahoo's survive main-password changes while Google's and Apple's are revoked — relevant to §11 failure-case UX).
- Keychain behavior on Windows/macOS/Linux — **partially resolved**: keyring v1 docs name the stores (macOS Keychain Services, Windows Credential Manager, \*nix Secret Service) and expose `Entry::store_status()` for runtime init checks. Linux desktop-environment variance (plan §9) still requires the Phase 2 on-distro test. [keyring v1 docs](https://docs.rs/keyring/latest/keyring/v1/)

### Plan §11 (testing)
- No external facts to verify, but two items are now concrete: (a) the per-provider "connect, list INBOX, send one test mail" check should use the §1 presets and specifically probe Yahoo 587 mode (D9), iCloud IMAP short-username login (D4), and Zoho's displayed server details in the test account (D8); (b) failure cases differ per provider — revoked app password behaves differently at Google (revoked on password change), Apple (all revoked on primary password change), and Yahoo (survive main password change, must be deleted manually). [Google](https://support.google.com/accounts/answer/185833?hl=en) · [Apple](https://support.apple.com/en-us/102654) · [Yahoo](https://help.yahoo.com/kb/SLN15241.html)

---

## 7. Unresolved / UNVERIFIED items

- **U1 — Zoho free-plan IMAP availability.** Zoho's IMAP page lists free-organization servers but also states IMAP Access is unavailable for newly signed-up free users. Which applies to a given account can only be settled in that account's webmail "Server Configurations Details" — **UNVERIFIED** beyond the contradiction itself.
- **U2 — Zoho personal username exact form.** The IMAP page's table (`username@zoho.com`) conflicts with its own "complete Zoho Mail address" text. Use the full account address; confirm in the §11 live check. **UNVERIFIED** as to which literal string the server accepts for `@zohomail.com` accounts.
- **U3 — Yahoo SMTP 587 security mode.** Yahoo's official page says only "Requires SSL: Yes" for both 465 and 587. Whether Yahoo expects STARTTLS on 587 in practice is **UNVERIFIED** from primary text — test in §11; do not assume implicit TLS.
- **U4 — async-imap XOAUTH2 mechanics.** `Client::authenticate` + `Authenticator` trait existence is verified; the trait's exact method signatures and any example XOAUTH2 authenticator were not read. Confirm on the docs.rs trait page before Phase 6 coding.
- **U5 — mail-parser 1.0.4 stated `rust_version` (1.98).** As returned by the crates.io API at access time; unusually high — re-check against the installed toolchain in Phase 0 rather than treating it as settled.
- **U6 — lettre XOAUTH2 credential mapping.** `Mechanism::Xoauth2` and `Mechanism::response(credentials, challenge)` exist; how a bearer token is passed through `Credentials` (the body of `response`) was not read. Confirm in the docs.rs source view before Phase 6.
- **U7 — sqlx offline/compile-time macro requirements.** docs.rs confirms compile-time-checked `query!` macros; whether they require a live database or a prepared cache file in this project's build setup was not verified. Decide rusqlite-vs-sqlx in Phase 2/3 prototyping.
- **U8 — SQLite FTS for Phase 5 search.** Neither rusqlite nor sqlx feature flags for FTS5 were inspected. **UNVERIFIED** which bundled-features setup the plan needs.
- **U9 — Zoho non-.com SMTP hostnames.** Regional IMAP samples are verified; the analogous `smtppro.`/`smtp.` hosts per TLD are inferred by pattern only. **UNVERIFIED** — copy from the account's Zoho server-details section.
- **U10 — Items in the plan not flagged "verify" were not re-verified**: e.g. the Proton Mail Bridge claim (§1, out of scope by decision) and Gmail labels-as-folders behavior (§9). Treat as still-unverified statements, not findings.
- **U11 — Email-body HTML sandboxing design (plan §8, Phase 4).** Tauri's CSP docs govern the app's own pages and only apply when configured. The specific mechanism for rendering untrusted message HTML (sandboxed iframe vs sanitizer + CSP) is a project decision with no Tauri-docs prescription found. **UNVERIFIED** as a docs-backed recommendation.

---

## 8. Sources (primary only)

Provider documentation:
- Google for Developers — IMAP, POP, and SMTP: https://developers.google.com/workspace/gmail/imap/imap-smtp
- Gmail Help — Add Gmail to another email client: https://support.google.com/mail/answer/7126229?hl=en
- Gmail Help — Read Gmail messages on other email clients using POP: https://support.google.com/mail/answer/7104828?hl=en
- Google Account Help — Sign in with app passwords: https://support.google.com/accounts/answer/185833?hl=en
- Zoho Mail Help — Access via IMAP: https://www.zoho.com/mail/help/imap-access.html
- Zoho Mail Help — SMTP Server Configuration: https://www.zoho.com/mail/help/zoho-smtp.html
- Zoho Mail Help — Two-factor Authentication: https://www.zoho.com/mail/help/adminconsole/two-factor-authentication.html
- Zoho Mail Help — Autodiscovery Settings: https://www.zoho.com/mail/help/adminconsole/autodiscovery-settings.html
- Yahoo Help — IMAP server settings for Yahoo Mail: https://help.yahoo.com/kb/SLN4075.html
- Yahoo Help — Generate and manage 3rd-party app passwords: https://help.yahoo.com/kb/SLN15241.html
- Apple Support — iCloud Mail server settings for other email client apps: https://support.apple.com/en-us/102525
- Apple Support — Sign in to apps with app-specific passwords: https://support.apple.com/en-us/102654
- Microsoft Support — POP, IMAP, and SMTP settings for Outlook.com: https://support.microsoft.com/en-us/outlook/pop-imap-and-smtp-settings-for-outlook-com
- Microsoft Learn — Deprecation of Basic authentication in Exchange Online: https://learn.microsoft.com/en-us/exchange/clients-and-mobile-in-exchange-online/deprecation-of-basic-authentication-exchange-online
- Microsoft Learn — Authenticate an IMAP, POP or SMTP connection using OAuth: https://learn.microsoft.com/en-us/exchange/client-developer/legacy-protocols/how-to-authenticate-an-imap-pop-smtp-application-by-using-oauth

Tauri v2 documentation:
- Prerequisites: https://v2.tauri.app/start/prerequisites/
- Create a Project: https://v2.tauri.app/start/create-project/
- Vite frontend guide: https://v2.tauri.app/start/frontend/vite/
- Next.js frontend guide: https://v2.tauri.app/start/frontend/nextjs/
- Capabilities: https://v2.tauri.app/security/capabilities/
- Permissions: https://v2.tauri.app/security/permissions/
- Content Security Policy: https://v2.tauri.app/security/csp/
- Distribute (bundling/signing index): https://v2.tauri.app/distribute/
- Updater plugin: https://v2.tauri.app/plugin/updater/

Crates (docs.rs + crates.io API):
- async-imap 0.12.0: https://docs.rs/async-imap/latest/async_imap/ · https://docs.rs/async-imap/0.12.0/async_imap/struct.Session.html · https://crates.io/api/v1/crates/async-imap
- imap 2.4.1: https://docs.rs/imap/latest/imap/ · https://crates.io/api/v1/crates/imap
- mail-parser 1.0.4: https://docs.rs/mail-parser/latest/mail_parser/ · https://crates.io/api/v1/crates/mail-parser
- lettre 0.11.25: https://docs.rs/lettre/latest/lettre/ · https://docs.rs/lettre/latest/lettre/transport/smtp/index.html · https://docs.rs/lettre/latest/lettre/transport/smtp/authentication/enum.Mechanism.html
- keyring 4.2.0: https://docs.rs/keyring/latest/keyring/ · https://docs.rs/keyring/latest/keyring/v1/ · https://docs.rs/keyring/4.2.0/keyring/v1/struct.Entry.html
- rusqlite 0.43.0: https://docs.rs/rusqlite/latest/rusqlite/ · https://crates.io/api/v1/crates/rusqlite
- sqlx 0.9.1: https://docs.rs/sqlx/latest/sqlx/ · https://crates.io/api/v1/crates/sqlx
- tauri (version line check): https://crates.io/api/v1/crates/tauri
