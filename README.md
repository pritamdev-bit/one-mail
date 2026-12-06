# One Mail

A multi-account email client for Windows, macOS and Linux — one unified inbox for Gmail, Zoho, Yahoo, iCloud and Outlook. Built with Tauri v2 + React + TypeScript (frontend) and Rust (IMAP/SMTP backend, local SQLite, OS keychain).

See [`plan.md`](plan.md) for the project plan and [`research/provider-crates-tauri-verification.md`](research/provider-crates-tauri-verification.md) for the verified provider/API research behind it.

## Development

```sh
npm install
npm run tauri dev
```

Phase 1 Gmail OAuth2 setup: copy `dev-config.example.toml` to `dev-config.toml`, fill in your Google OAuth client (Desktop app), then click "Sign in with Google" in the app. `dev-config.toml` and the generated `dev-oauth.json` are git-ignored.

## Recommended IDE Setup

- [VS Code](https://code.visualstudio.com/) + [Tauri](https://marketplace.visualstudio.com/items?itemName=tauri-apps.tauri-vscode) + [rust-analyzer](https://marketplace.visualstudio.com/items?itemName=rust-lang.rust-analyzer)
