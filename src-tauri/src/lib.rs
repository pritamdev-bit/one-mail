// One Mail — Phase 1 spike: fetch latest Gmail INBOX headers over IMAP.
//
// Auth (switched to OAuth2 before Phase 1 shipped — plan.md D6): Google
// discourages app passwords and may not offer them on all accounts, so
// Gmail uses OAuth 2.0 + SASL XOAUTH2 like Outlook will in Phase 6.
//
// Spike credential storage (Phase 2 replaces this with the OS keychain):
//   - OAuth client id/secret + email: env vars GOOGLE_CLIENT_ID /
//     GOOGLE_CLIENT_SECRET / GMAIL_ADDRESS, or git-ignored `dev-config.toml`
//     at the repo root (see dev-config.example.toml).
//   - Access/refresh tokens from the browser sign-in flow are cached in
//     git-ignored `dev-oauth.json` next to dev-config.toml (env override:
//     GOOGLE_REFRESH_TOKEN).
// Never commit dev-config.toml / dev-oauth.json.

use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const GMAIL_IMAP_HOST: &str = "imap.gmail.com";
const GMAIL_IMAP_PORT: u16 = 993;
const GMAIL_SCOPE: &str = "openid email https://mail.google.com/";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";

// Microsoft Entra (Outlook.com / Microsoft 365) OAuth2 — plan.md Phase 6.
// "common" tenant accepts both organizational and personal Microsoft
// accounts. Scopes are the full resource forms per Microsoft's IMAP/SMTP
// OAuth docs; openid/profile give an ID token to read the signed-in
// account's email address from.
const OUTLOOK_AUTH_URL: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/authorize";
const OUTLOOK_TOKEN_URL: &str = "https://login.microsoftonline.com/common/oauth2/v2.0/token";
const OUTLOOK_SCOPE: &str = "https://outlook.office.com/IMAP.AccessAsUser.All \
    https://outlook.office.com/SMTP.Send offline_access openid profile";
const OUTLOOK_REFRESH_SCOPE: &str =
    "https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send";

type TlsStream = tokio_native_tls::TlsStream<TcpStream>;

// ---------------------------------------------------------------------------
// Config + token storage (Phase 1 spike only)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct GmailConfig {
    email: String,
    client_id: String,
    client_secret: String,
    config_dir: PathBuf,
}

fn config_value(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == key {
                return Some(v.trim().trim_matches('"').trim_matches('\'').to_string());
            }
        }
    }
    None
}

fn load_gmail_config() -> Result<GmailConfig, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("current dir: {e}"))?;

    let env_email = std::env::var("GMAIL_ADDRESS").unwrap_or_default();
    let env_id = std::env::var("GOOGLE_CLIENT_ID").unwrap_or_default();
    let env_secret = std::env::var("GOOGLE_CLIENT_SECRET").unwrap_or_default();
    if !env_id.trim().is_empty() && !env_secret.trim().is_empty() && !env_email.trim().is_empty() {
        return Ok(GmailConfig {
            email: env_email.trim().to_string(),
            client_id: env_id.trim().to_string(),
            client_secret: env_secret.trim().to_string(),
            config_dir: cwd,
        });
    }

    let candidates = [
        cwd.join("dev-config.toml"),
        cwd.join("..").join("dev-config.toml"),
        cwd.join("src-tauri").join("..").join("dev-config.toml"),
    ];
    for path in &candidates {
        if path.exists() {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("reading {}: {e}", path.display()))?;
            let email = config_value(&text, "email").unwrap_or_default();
            let client_id = config_value(&text, "google_client_id").unwrap_or_default();
            let client_secret = config_value(&text, "google_client_secret").unwrap_or_default();
            if email.trim().is_empty()
                || client_id.trim().is_empty()
                || client_secret.trim().is_empty()
            {
                return Err(
                    "dev-config.toml is missing email / google_client_id / google_client_secret \
                     — fill them in (see dev-config.example.toml), then click “Sign in with Google”."
                        .to_string(),
                );
            }
            let config_dir = path
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| cwd.clone());
            return Ok(GmailConfig {
                email: email.trim().to_string(),
                client_id: client_id.trim().to_string(),
                client_secret: client_secret.trim().to_string(),
                config_dir,
            });
        }
    }

    // Installed-build fallback: credentials embedded at compile time by
    // build.rs (from the developer's git-ignored dev-config.toml).
    if let (Some(id), Some(secret)) = (
        option_env!("ONEMAIL_GOOGLE_CLIENT_ID"),
        option_env!("ONEMAIL_GOOGLE_CLIENT_SECRET"),
    ) {
        if !id.trim().is_empty() && !secret.trim().is_empty() {
            return Ok(GmailConfig {
                email: std::env::var("GMAIL_ADDRESS").unwrap_or_default(),
                client_id: id.to_string(),
                client_secret: secret.to_string(),
                config_dir: cwd,
            });
        }
    }

    Err("OAuth credentials are not configured for this build (no dev-config.toml \
         found and none embedded at compile time). For development, create \
         dev-config.toml at the repo root (see dev-config.example.toml) or set \
         GMAIL_ADDRESS / GOOGLE_CLIENT_ID / GOOGLE_CLIENT_SECRET env vars."
        .to_string())
}

#[derive(Debug, Clone)]
struct OutlookConfig {
    client_id: String,
    client_secret: String,
    config_dir: PathBuf,
}

/// Microsoft Entra app credentials (Phase 6): env vars
/// OUTLOOK_CLIENT_ID / OUTLOOK_CLIENT_SECRET, or outlook_client_id /
/// outlook_client_secret in the same git-ignored dev-config.toml as Gmail.
/// The app is registered as a confidential client (client secret sent at
/// the token endpoint, like the Google dev setup).
fn load_outlook_config() -> Result<OutlookConfig, String> {
    let cwd = std::env::current_dir().map_err(|e| format!("current dir: {e}"))?;

    let env_id = std::env::var("OUTLOOK_CLIENT_ID").unwrap_or_default();
    let env_secret = std::env::var("OUTLOOK_CLIENT_SECRET").unwrap_or_default();
    if !env_id.trim().is_empty() && !env_secret.trim().is_empty() {
        return Ok(OutlookConfig {
            client_id: env_id.trim().to_string(),
            client_secret: env_secret.trim().to_string(),
            config_dir: cwd,
        });
    }

    let candidates = [
        cwd.join("dev-config.toml"),
        cwd.join("..").join("dev-config.toml"),
        cwd.join("src-tauri").join("..").join("dev-config.toml"),
    ];
    for path in &candidates {
        if path.exists() {
            let text = std::fs::read_to_string(path)
                .map_err(|e| format!("reading {}: {e}", path.display()))?;
            let client_id = config_value(&text, "outlook_client_id").unwrap_or_default();
            let client_secret =
                config_value(&text, "outlook_client_secret").unwrap_or_default();
            if client_id.trim().is_empty() || client_secret.trim().is_empty() {
                return Err(
                    "dev-config.toml is missing outlook_client_id / outlook_client_secret \
                     — fill them in (see dev-config.example.toml), then click “Sign in with Microsoft”."
                        .to_string(),
                );
            }
            let config_dir = path
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| cwd.clone());
            return Ok(OutlookConfig {
                client_id: client_id.trim().to_string(),
                client_secret: client_secret.trim().to_string(),
                config_dir,
            });
        }
    }

    if let (Some(id), Some(secret)) = (
        option_env!("ONEMAIL_OUTLOOK_CLIENT_ID"),
        option_env!("ONEMAIL_OUTLOOK_CLIENT_SECRET"),
    ) {
        if !id.trim().is_empty() && !secret.trim().is_empty() {
            return Ok(OutlookConfig {
                client_id: id.to_string(),
                client_secret: secret.to_string(),
                config_dir: cwd,
            });
        }
    }

    Err("Outlook OAuth credentials are not configured for this build (no \
         dev-config.toml found and none embedded at compile time). For \
         development, create dev-config.toml at the repo root (see \
         dev-config.example.toml) or set OUTLOOK_CLIENT_ID / \
         OUTLOOK_CLIENT_SECRET env vars."
        .to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredToken {
    refresh_token: String,
    #[serde(default)]
    email: Option<String>,
    access_token: Option<String>,
    /// Unix seconds when the access token expires (with safety margin applied at save).
    expires_at: u64,
}

fn token_path(cfg: &GmailConfig) -> PathBuf {
    cfg.config_dir.join("dev-oauth.json")
}

fn load_stored_token(cfg: &GmailConfig) -> Option<StoredToken> {
    if let Ok(refresh) = std::env::var("GOOGLE_REFRESH_TOKEN") {
        if !refresh.trim().is_empty() {
            return Some(StoredToken {
                refresh_token: refresh.trim().to_string(),
                email: None,
                access_token: None,
                expires_at: 0,
            });
        }
    }
    let text = std::fs::read_to_string(token_path(cfg)).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_stored_token(cfg: &GmailConfig, token: &StoredToken) -> Result<(), String> {
    let text = serde_json::to_string_pretty(token).map_err(|e| e.to_string())?;
    std::fs::write(token_path(cfg), text)
        .map_err(|e| format!("saving {}: {e}", token_path(cfg).display()))
}

// Outlook sign-in result (refresh token + email), kept in dev-outlook-oauth.json
// next to dev-config.toml until Add Account copies the refresh token into
// the OS keychain — same pattern as the Gmail Phase 1 spike file.
fn outlook_token_path(cfg: &OutlookConfig) -> PathBuf {
    cfg.config_dir.join("dev-outlook-oauth.json")
}

fn load_outlook_stored_token(cfg: &OutlookConfig) -> Option<StoredToken> {
    let text = std::fs::read_to_string(outlook_token_path(cfg)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Asks Google's userinfo endpoint who a refresh token belongs to — the
/// authoritative email for Add Account validation (None on any failure).
async fn google_token_email(cfg: &GmailConfig, refresh_token: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct UserInfo {
        email: Option<String>,
    }
    let token = post_token(&[
        ("client_id", &cfg.client_id),
        ("client_secret", &cfg.client_secret),
        ("refresh_token", refresh_token),
        ("grant_type", "refresh_token"),
    ])
    .await
    .ok()?;
    let resp = reqwest::Client::new()
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(&token.access_token)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<UserInfo>().await.ok().and_then(|u| u.email)
}

fn save_outlook_stored_token(cfg: &OutlookConfig, token: &StoredToken) -> Result<(), String> {
    let text = serde_json::to_string_pretty(token).map_err(|e| e.to_string())?;
    std::fs::write(outlook_token_path(cfg), text)
        .map_err(|e| format!("saving {}: {e}", outlook_token_path(cfg).display()))
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// OAuth2 token endpoint
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<u64>,
    id_token: Option<String>,
    #[allow(dead_code)]
    token_type: Option<String>,
    #[allow(dead_code)]
    scope: Option<String>,
}

async fn post_token(params: &[(&str, &str)]) -> Result<TokenResponse, String> {
    post_token_to(TOKEN_URL, params).await
}

async fn post_token_to(url: &str, params: &[(&str, &str)]) -> Result<TokenResponse, String> {
    let resp = reqwest::Client::new()
        .post(url)
        .form(params)
        .send()
        .await
        .map_err(|e| format!("token request failed: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("token endpoint returned {status}: {body}"));
    }
    resp.json::<TokenResponse>()
        .await
        .map_err(|e| format!("parsing token response: {e}"))
}

async fn get_access_token(cfg: &GmailConfig, force_refresh: bool) -> Result<String, String> {
    let stored = load_stored_token(cfg).ok_or_else(|| {
        "Not signed in to Google yet — click “Sign in with Google”.".to_string()
    })?;

    if !force_refresh {
        if let Some(access) = &stored.access_token {
            if stored.expires_at > now_epoch() + 60 {
                return Ok(access.clone());
            }
        }
    }

    let token = post_token(&[
        ("client_id", &cfg.client_id),
        ("client_secret", &cfg.client_secret),
        ("refresh_token", &stored.refresh_token),
        ("grant_type", "refresh_token"),
    ])
    .await?;

    let updated = StoredToken {
        // Google only returns a refresh token on (re)consent; keep the old one otherwise.
        refresh_token: token.refresh_token.unwrap_or(stored.refresh_token),
        email: stored.email.clone(),
        access_token: Some(token.access_token.clone()),
        expires_at: now_epoch() + token.expires_in.unwrap_or(3600).saturating_sub(60),
    };
    save_stored_token(cfg, &updated)?;
    Ok(token.access_token)
}

// ---------------------------------------------------------------------------
// OAuth2 sign-in flow (loopback redirect)
// ---------------------------------------------------------------------------

struct PendingSignIn {
    redirect_uri: String,
    receiver: tokio::sync::oneshot::Receiver<Result<String, String>>,
}

struct AppState {
    pending: Mutex<Option<PendingSignIn>>,
    /// Fired by `cancel_google_sign_in` to abandon a waiting browser sign-in
    /// (the redirect listener task selects on this vs. `accept()`).
    cancel: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    /// Close-button behavior: hide to tray (background) vs quit. Persisted
    /// in the DB meta table; loaded at setup.
    close_to_tray: Mutex<bool>,
}

/// A message id from a notification click that arrived before the webview
/// could handle it (cold start via the `onemail:` protocol, or a click while
/// the frontend was still loading). The frontend drains this on mount.
struct PendingOpen {
    message_id: Mutex<Option<i64>>,
}

#[tauri::command]
fn take_pending_open_message(state: tauri::State<'_, PendingOpen>) -> Option<i64> {
    state.message_id.lock().ok().and_then(|mut slot| slot.take())
}

/// Tray icon handle (for tooltip updates from the backend badge path).
struct TrayState {
    icon: Mutex<Option<tauri::tray::TrayIcon>>,
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(v) = u8::from_str_radix(hex, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Shared loopback redirect listener for browser OAuth sign-ins (Google and
/// Microsoft): binds an ephemeral port (both providers accept any loopback
/// port), spawns the acceptor, and hands back the redirect URI plus the
/// code/cancel channels.
async fn start_oauth_listener(
    label: &str,
    redirect_host: &str,
) -> Result<
    (
        String,
        tokio::sync::oneshot::Receiver<Result<String, String>>,
        tokio::sync::oneshot::Sender<()>,
    ),
    String,
> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("binding loopback redirect listener: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();
    let redirect_uri = format!("http://{redirect_host}:{port}/");

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let label = label.to_string();
    tokio::spawn(async move {
        let accept_fut = async {
            let (mut socket, _) = listener
                .accept()
                .await
                .map_err(|e| format!("accepting OAuth redirect: {e}"))?;
            let mut buf = [0u8; 8192];
            let n = socket
                .read(&mut buf)
                .await
                .map_err(|e| format!("reading OAuth redirect: {e}"))?;
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let target = request
                .split_whitespace()
                .nth(1)
                .unwrap_or("/")
                .to_string();

            let mut code: Option<String> = None;
            let mut error: Option<String> = None;
            if let Some(query) = target.split_once('?').map(|(_, q)| q) {
                for pair in query.split('&') {
                    if let Some((k, v)) = pair.split_once('=') {
                        match k {
                            "code" => code = Some(percent_decode(v)),
                            "error" => error = Some(percent_decode(v)),
                            _ => {}
                        }
                    }
                }
            }

            let (ok, message): (bool, String) = match (&code, &error) {
                (Some(_), None) => (
                    true,
                    "Sign-in complete — you can close this tab and return to One Mail.".to_string(),
                ),
                (None, Some(err)) => (false, format!("{label} sign-in failed: {err}")),
                _ => (false, "No authorization code received.".to_string()),
            };
            let status = if ok { "200 OK" } else { "400 Bad Request" };
            let body = format!(
                "<!doctype html><html><body style=\"font-family:sans-serif;padding:2rem\"><h1>One Mail</h1><p>{message}</p></body></html>"
            );
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.flush().await;

            match (code, error) {
                (Some(c), _) => Ok(c),
                (None, Some(err)) => Err(format!("{label} sign-in failed: {err}")),
                (None, None) => Err("No authorization code in redirect.".to_string()),
            }
        };
        // Abandoning the browser flow (Cancel button) resolves here immediately
        // instead of leaving the UI waiting for a redirect that never comes.
        let result = tokio::select! {
            r = accept_fut => r,
            _ = cancel_rx => Err("Sign-in cancelled.".to_string()),
        };
        let _ = tx.send(result);
    });

    Ok((redirect_uri, rx, cancel_tx))
}

/// Begins the Google flow and returns the authorization URL for the
/// frontend to open in the system browser.
#[tauri::command]
async fn begin_google_sign_in(state: tauri::State<'_, AppState>) -> Result<String, String> {
    let cfg = load_gmail_config()?;
    let (redirect_uri, rx, cancel_tx) = start_oauth_listener("Google", "127.0.0.1").await?;

    // prompt=consent+select_account: force the account picker so the user
    // explicitly chooses which Google account this sign-in is for (without
    // it, Google silently uses the browser's active account).
    let auth_url = format!(
        "{AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent%20select_account&include_granted_scopes=true",
        url_encode(&cfg.client_id),
        url_encode(&redirect_uri),
        url_encode(GMAIL_SCOPE),
    );

    *state.pending.lock().map_err(|e| e.to_string())? = Some(PendingSignIn {
        redirect_uri,
        receiver: rx,
    });
    *state.cancel.lock().map_err(|e| e.to_string())? = Some(cancel_tx);
    Ok(auth_url)
}

/// Waits for the browser redirect, exchanges the code, stores tokens
/// (dev-oauth.json, Phase 1 spike), and returns the signed-in email.
#[tauri::command]
async fn complete_google_sign_in(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    db: tauri::State<'_, DbState>,
    account_id: Option<i64>,
) -> Result<String, String> {
    use tauri::Manager as _;
    let cfg = load_gmail_config()?;
    let pending = state
        .pending
        .lock()
        .map_err(|e| e.to_string())?
        .take()
        .ok_or_else(|| "No sign-in in progress — click “Sign in with Google” first.".to_string())?;
    // NB: the cancel sender intentionally stays in state while we wait —
    // dropping it would resolve the listener's cancel branch immediately.

    let code = tokio::time::timeout(Duration::from_secs(300), pending.receiver)
        .await
        .map_err(|_| "Timed out waiting for Google sign-in (5 min).".to_string())?
        .map_err(|_| "Sign-in was cancelled.".to_string())??;

    let token = post_token(&[
        ("client_id", &cfg.client_id),
        ("client_secret", &cfg.client_secret),
        ("code", &code),
        ("redirect_uri", &pending.redirect_uri),
        ("grant_type", "authorization_code"),
    ])
    .await?;

    let refresh_token = token.refresh_token.ok_or_else(|| {
        "Google did not return a refresh token. Remove the app's access at \
         myaccount.google.com/permissions and try signing in again so consent \
         is re-requested with offline access."
            .to_string()
    })?;

    // Identify the account actually signed in (may differ from dev-config
    // email). NEVER fall back to cfg.email here: that can pair one
    // account's email with another account's refresh token, which only
    // surfaces later as IMAP AUTHENTICATIONFAILED. Unknown stays unknown;
    // Add Account re-verifies authoritatively before creating the row.
    #[derive(Deserialize)]
    struct UserInfo {
        email: Option<String>,
    }
    let fetched_email: Option<String> = match reqwest::Client::new()
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(&token.access_token)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp
            .json::<UserInfo>()
            .await
            .ok()
            .and_then(|u| u.email),
        _ => None,
    };

    // Reconnecting an existing account: replace that account's keychain
    // secret in place. This is what the "Reconnect" button uses after a
    // revoked/expired refresh token (Google test mode expires them every
    // 7 days), so the account keeps its id, cache, and settings.
    if let Some(id) = account_id {
        let account = {
            let conn = db.conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                &format!("{ACCOUNT_SELECT} WHERE id = ?1"),
                rusqlite::params![id],
                account_from_row,
            )
            .map_err(|e| format!("account not found: {e}"))?
        };
        if account.auth_type != "oauth2" || account.provider != "gmail" {
            return Err("This account does not use Google sign-in.".to_string());
        }
        let signed_in = fetched_email.clone().ok_or_else(|| {
            "Google did not report which account signed in. Try reconnecting again."
                .to_string()
        })?;
        if !signed_in.eq_ignore_ascii_case(&account.email) {
            return Err(format!(
                "You signed in as {signed_in}, but the account being reconnected is {}. \
                 Sign in again and choose {} in Google's account picker.",
                account.email, account.email
            ));
        }
        store_secret(id, &refresh_token)?;
        eprintln!(
            "[oauth] reconnected Google account {} ({})",
            id, account.email
        );
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        return Ok(signed_in);
    }

    save_stored_token(
        &cfg,
        &StoredToken {
            refresh_token,
            email: fetched_email.clone(),
            access_token: Some(token.access_token),
            expires_at: now_epoch() + token.expires_in.unwrap_or(3600).saturating_sub(60),
        },
    )?;
    // Browser sign-in finished elsewhere — bring the app to the front.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    Ok(fetched_email.unwrap_or_default())
}

/// Begins the Microsoft flow (Phase 6): same loopback listener, redirect
/// host `localhost` (the form Microsoft expects registered; any port is
/// accepted for loopback redirect URIs per RFC 8252).
#[tauri::command]
async fn begin_outlook_sign_in(state: tauri::State<'_, AppState>) -> Result<String, String> {
    let cfg = load_outlook_config()?;
    let (redirect_uri, rx, cancel_tx) = start_oauth_listener("Microsoft", "localhost").await?;

    let auth_url = format!(
        "{OUTLOOK_AUTH_URL}?client_id={}&redirect_uri={}&response_type=code&scope={}&prompt=consent%20select_account",
        url_encode(&cfg.client_id),
        url_encode(&redirect_uri),
        url_encode(OUTLOOK_SCOPE),
    );

    *state.pending.lock().map_err(|e| e.to_string())? = Some(PendingSignIn {
        redirect_uri,
        receiver: rx,
    });
    *state.cancel.lock().map_err(|e| e.to_string())? = Some(cancel_tx);
    Ok(auth_url)
}

/// Waits for the Microsoft redirect, exchanges the code, stores the tokens
/// (dev-outlook-oauth.json until Add Account moves the refresh token to the
/// keychain), and returns the signed-in email from the ID token.
#[tauri::command]
async fn complete_outlook_sign_in(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    db: tauri::State<'_, DbState>,
    account_id: Option<i64>,
) -> Result<String, String> {
    use tauri::Manager as _;
    let cfg = load_outlook_config()?;
    let pending = state
        .pending
        .lock()
        .map_err(|e| e.to_string())?
        .take()
        .ok_or_else(|| {
            "No sign-in in progress — click “Sign in with Microsoft” first.".to_string()
        })?;

    let code = tokio::time::timeout(Duration::from_secs(300), pending.receiver)
        .await
        .map_err(|_| "Timed out waiting for Microsoft sign-in (5 min).".to_string())?
        .map_err(|_| "Sign-in was cancelled.".to_string())??;

    let token = post_token_to(
        OUTLOOK_TOKEN_URL,
        &[
            ("client_id", &cfg.client_id),
            ("client_secret", &cfg.client_secret),
            ("code", &code),
            ("redirect_uri", &pending.redirect_uri),
            ("grant_type", "authorization_code"),
        ],
    )
    .await?;

    let refresh_token = token.refresh_token.ok_or_else(|| {
        "Microsoft did not return a refresh token. Remove One Mail's access at \
         account.microsoft.com/services and try signing in again so consent is \
         re-requested with offline access."
            .to_string()
    })?;

    let email = token
        .id_token
        .as_deref()
        .and_then(jwt_claim_email)
        .unwrap_or_default();

    // Reconnecting an existing Outlook account: update its keychain secret
    // in place (same flow as Google's Reconnect), keeping the account row
    // and cached mail intact.
    if let Some(id) = account_id {
        let account = {
            let conn = db.conn.lock().map_err(|e| e.to_string())?;
            conn.query_row(
                &format!("{ACCOUNT_SELECT} WHERE id = ?1"),
                rusqlite::params![id],
                account_from_row,
            )
            .map_err(|e| format!("account not found: {e}"))?
        };
        if account.auth_type != "oauth2" || account.provider != "outlook" {
            return Err("This account does not use Microsoft sign-in.".to_string());
        }
        if email.is_empty() {
            return Err(
                "Microsoft did not report which account signed in. Try reconnecting again."
                    .to_string(),
            );
        }
        if !email.eq_ignore_ascii_case(&account.email) {
            return Err(format!(
                "You signed in as {email}, but the account being reconnected is {}. \
                 Sign in again and choose {} in Microsoft's account picker.",
                account.email, account.email
            ));
        }
        store_secret(id, &refresh_token)?;
        eprintln!(
            "[oauth] reconnected Microsoft account {} ({})",
            id, account.email
        );
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
        return Ok(email);
    }

    save_outlook_stored_token(
        &cfg,
        &StoredToken {
            refresh_token,
            email: if email.is_empty() { None } else { Some(email.clone()) },
            access_token: Some(token.access_token),
            expires_at: now_epoch() + token.expires_in.unwrap_or(3600).saturating_sub(60),
        },
    )?;
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    Ok(email)
}

async fn cancel_pending_sign_in(state: &AppState) -> Result<(), String> {
    let sender = state.cancel.lock().map_err(|e| e.to_string())?.take();
    if let Some(tx) = sender {
        let _ = tx.send(());
    }
    Ok(())
}

/// Abandons a browser sign-in the user didn't finish: firing the cancel
/// channel makes the redirect listener resolve with "Sign-in cancelled.",
/// which unblocks the pending `complete_*_sign_in` call (and the UI)
/// immediately.
#[tauri::command]
async fn cancel_google_sign_in(state: tauri::State<'_, AppState>) -> Result<(), String> {
    cancel_pending_sign_in(&state).await
}

#[tauri::command]
async fn cancel_outlook_sign_in(state: tauri::State<'_, AppState>) -> Result<(), String> {
    cancel_pending_sign_in(&state).await
}

/// OS text-scale factor (1.0 = 100%): Windows "Make text bigger" setting
/// (HKCU\Control Panel\Accessibility\TextScaleFactor, percent; absent = 100%),
/// GNOME text-scaling-factor on Linux, 1.0 elsewhere. The frontend multiplies
/// its base font size by this so One Mail follows the system preferred size
/// while keeping the IBM Plex Mono family.
#[tauri::command]
fn get_system_text_scale() -> f64 {
    let mut scale = 1.0f64;

    if cfg!(windows) {
        if let Ok(out) = std::process::Command::new("reg")
            .args(["query", r"HKCU\Control Panel\Accessibility", "/v", "TextScaleFactor"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(hex) = text.split("0x").nth(1) {
                let hex = hex.trim().split_whitespace().next().unwrap_or("");
                if let Ok(pct) = u32::from_str_radix(hex, 16) {
                    if pct > 0 {
                        scale = pct as f64 / 100.0;
                    }
                }
            }
        }
    }

    if cfg!(target_os = "linux") {
        if let Ok(out) = std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "text-scaling-factor"])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Ok(v) = text.trim().parse::<f64>() {
                if v > 0.0 {
                    scale = v;
                }
            }
        }
    }

    scale.clamp(0.75, 2.5)
}

#[tauri::command]
async fn google_auth_status() -> Result<bool, String> {
    match load_gmail_config() {
        Ok(cfg) => Ok(load_stored_token(&cfg).is_some()),
        Err(_) => Ok(false),
    }
}

// ---------------------------------------------------------------------------
// IMAP via XOAUTH2
// ---------------------------------------------------------------------------

struct OAuth2Authenticator {
    user: String,
    access_token: String,
}

impl async_imap::Authenticator for &OAuth2Authenticator {
    type Response = String;
    fn process(&mut self, _: &[u8]) -> Self::Response {
        format!(
            "user={}\u{1}auth=Bearer {}\u{1}\u{1}",
            self.user, self.access_token
        )
    }
}

async fn connect_imap_session(
    email: &str,
    access_token: &str,
) -> Result<async_imap::Session<TlsStream>, String> {
    let tcp = TcpStream::connect((GMAIL_IMAP_HOST, GMAIL_IMAP_PORT))
        .await
        .map_err(|e| format!("TCP connect to {GMAIL_IMAP_HOST}:{GMAIL_IMAP_PORT}: {e}"))?;

    let tls_connector = tokio_native_tls::native_tls::TlsConnector::new()
        .map_err(|e| format!("TLS connector: {e}"))?;
    let tls_stream = tokio_native_tls::TlsConnector::from(tls_connector)
        .connect(GMAIL_IMAP_HOST, tcp)
        .await
        .map_err(|e| format!("TLS handshake with {GMAIL_IMAP_HOST}: {e}"))?;

    let mut client = async_imap::Client::new(tls_stream);
    // Consume the server greeting before authenticating.
    let _greeting = client
        .read_response()
        .await
        .map_err(|e| format!("reading IMAP greeting: {e}"))?;

    let auth = OAuth2Authenticator {
        user: email.to_string(),
        access_token: access_token.to_string(),
    };
    client
        .authenticate("XOAUTH2", &auth)
        .await
        .map_err(|(e, _client)| format!("IMAP XOAUTH2 login failed: {e}"))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MessageHeader {
    uid: Option<u32>,
    subject: String,
    from_name: Option<String>,
    from_addr: Option<String>,
    // RFC 3339 string from the IMAP INTERNALDATE (fallback display value).
    date: Option<String>,
}

#[tauri::command]
async fn fetch_gmail_headers(limit: Option<u32>) -> Result<Vec<MessageHeader>, String> {
    let limit = limit.unwrap_or(50).clamp(1, 200);
    let cfg = load_gmail_config()?;

    // Access token from cache; on auth failure, force one refresh + retry
    // (covers server-side revoked/expired tokens that look fresh locally).
    let access = get_access_token(&cfg, false).await?;
    let mut session = match connect_imap_session(&cfg.email, &access).await {
        Ok(s) => s,
        Err(first) => {
            let refreshed = get_access_token(&cfg, true).await?;
            connect_imap_session(&cfg.email, &refreshed).await.map_err(|e| {
                format!("IMAP XOAUTH2 login failed after token refresh: {e}; first attempt: {first}")
            })?
        }
    };

    let mailbox = session
        .select("INBOX")
        .await
        .map_err(|e| format!("SELECT INBOX failed: {e}"))?;

    if mailbox.exists == 0 {
        let _ = session.logout().await;
        return Ok(Vec::new());
    }

    // Latest `limit` messages by sequence number, ascending.
    let end = mailbox.exists;
    let start = end.saturating_sub(limit - 1).max(1);
    let sequence_set = format!("{start}:{end}");

    let stream = session
        .fetch(
            &sequence_set,
            "(UID INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID)])",
        )
        .await
        .map_err(|e| format!("FETCH failed: {e}"))?;
    let messages: Vec<_> = stream
        .try_collect()
        .await
        .map_err(|e| format!("FETCH stream: {e}"))?;

    let mut headers = Vec::with_capacity(messages.len());
    for fetch in &messages {
        let (subject, from_name, from_addr) = match fetch.header() {
            Some(bytes) => match mail_parser::MessageParser::new().parse(bytes) {
                Some(parsed) => {
                    let sender = parsed.from().and_then(|from| from.first());
                    (
                        parsed
                            .subject()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| "(no subject)".to_string()),
                        sender.and_then(|m| m.name()).map(|s| s.to_string()),
                        sender.and_then(|m| m.address()).map(|s| s.to_string()),
                    )
                }
                None => ("(unparsable headers)".to_string(), None, None),
            },
            None => ("(no headers)".to_string(), None, None),
        };

        headers.push(MessageHeader {
            uid: fetch.uid,
            subject,
            from_name,
            from_addr,
            date: fetch.internal_date().map(|d| d.to_rfc3339()),
        });
    }

    let _ = session.logout().await;

    // Newest first for the UI.
    headers.reverse();
    Ok(headers)
}

// ---------------------------------------------------------------------------
// Phase 2: accounts DB (SQLite), provider presets, OS keychain, unified fetch
//
// DB choice (provisional, plan U7/U8): rusqlite/bundled over sqlx — simpler
// build (no compile-time query macros / DATABASE_URL), synchronous calls are
// fine for the small accounts table. Bundled FTS5 availability is covered by
// the `bundled_sqlite_has_fts5` test below. Revisit in Phase 3 if needed.
// Secrets live ONLY in the OS keychain (keyring v1), keyed by account id.
// ---------------------------------------------------------------------------

const KEYCHAIN_SERVICE: &str = "com.local.onemail";
const ACCOUNTS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS accounts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    provider TEXT NOT NULL,
    email TEXT NOT NULL,
    display_name TEXT NOT NULL DEFAULT '',
    imap_host TEXT NOT NULL,
    imap_port INTEGER NOT NULL,
    imap_security TEXT NOT NULL,
    smtp_host TEXT NOT NULL,
    smtp_port INTEGER NOT NULL,
    smtp_security TEXT NOT NULL,
    imap_username TEXT NOT NULL,
    smtp_username TEXT NOT NULL,
    preset_variant TEXT NOT NULL DEFAULT '',
    auth_type TEXT NOT NULL,
    color TEXT NOT NULL DEFAULT '#888888',
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS mailboxes (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    folder TEXT NOT NULL DEFAULT 'inbox',
    uid_validity INTEGER,
    last_uid INTEGER NOT NULL DEFAULT 0,
    exists_count INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (account_id, name)
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL,
    mailbox_id INTEGER NOT NULL,
    uid INTEGER NOT NULL,
    message_id_header TEXT,
    subject TEXT NOT NULL DEFAULT '',
    from_name TEXT,
    from_addr TEXT,
    to_addrs TEXT,
    date TEXT,
    timestamp INTEGER,
    snippet TEXT,
    is_read INTEGER NOT NULL DEFAULT 0,
    is_flagged INTEGER NOT NULL DEFAULT 0,
    flagged_only INTEGER NOT NULL DEFAULT 0,
    has_attachments INTEGER NOT NULL DEFAULT 0,
    body_text TEXT,
    body_html TEXT,
    UNIQUE (mailbox_id, uid)
);
CREATE INDEX IF NOT EXISTS messages_timestamp_idx ON messages (timestamp DESC);
CREATE INDEX IF NOT EXISTS messages_account_timestamp_idx ON messages (account_id, timestamp DESC);
CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
    subject, from_name, from_addr, body_text,
    content='messages', content_rowid='id'
);
CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body_text)
    VALUES (new.id, new.subject, new.from_name, new.from_addr, new.body_text);
END;
CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body_text)
    VALUES ('delete', old.id, old.subject, old.from_name, old.from_addr, old.body_text);
END;
CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF subject, from_name, from_addr, body_text ON messages BEGIN
    INSERT INTO messages_fts(messages_fts, rowid, subject, from_name, from_addr, body_text)
    VALUES ('delete', old.id, old.subject, old.from_name, old.from_addr, old.body_text);
    INSERT INTO messages_fts(rowid, subject, from_name, from_addr, body_text)
    VALUES (new.id, new.subject, new.from_name, new.from_addr, new.body_text);
END;
";

struct DbState {
    conn: Mutex<rusqlite::Connection>,
}

/// Accounts that already have an IDLE watcher task (Phase 5 live updates).
struct WatchState {
    started: Mutex<std::collections::HashSet<i64>>,
}

/// Serializes notification cursor check+advance across concurrent sync paths.
struct NotifyState {
    lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    id: i64,
    provider: String,
    email: String,
    display_name: String,
    imap_host: String,
    imap_port: i64,
    imap_security: String,
    smtp_host: String,
    smtp_port: i64,
    smtp_security: String,
    imap_username: String,
    smtp_username: String,
    preset_variant: String,
    auth_type: String,
    color: String,
}

const ACCOUNT_SELECT: &str = "SELECT id, provider, email, display_name, imap_host, imap_port, \
    imap_security, smtp_host, smtp_port, smtp_security, imap_username, smtp_username, \
    preset_variant, auth_type, color FROM accounts";

fn account_from_row(row: &rusqlite::Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        provider: row.get(1)?,
        email: row.get(2)?,
        display_name: row.get(3)?,
        imap_host: row.get(4)?,
        imap_port: row.get(5)?,
        imap_security: row.get(6)?,
        smtp_host: row.get(7)?,
        smtp_port: row.get(8)?,
        smtp_security: row.get(9)?,
        imap_username: row.get(10)?,
        smtp_username: row.get(11)?,
        preset_variant: row.get(12)?,
        auth_type: row.get(13)?,
        color: row.get(14)?,
    })
}

fn list_accounts_from(conn: &rusqlite::Connection) -> Result<Vec<Account>, String> {
    let mut stmt = conn
        .prepare(&format!("{ACCOUNT_SELECT} ORDER BY id"))
        .map_err(|e| format!("query accounts: {e}"))?;
    let rows = stmt
        .query_map([], account_from_row)
        .map_err(|e| format!("query accounts: {e}"))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

fn store_secret(account_id: i64, secret: &str) -> Result<(), String> {
    let entry = keyring::v1::Entry::new(KEYCHAIN_SERVICE, &account_id.to_string())
        .map_err(|e| format!("keychain entry: {e}"))?;
    entry
        .set_password(secret)
        .map_err(|e| format!("keychain store: {e}"))
}

fn get_secret(account_id: i64) -> Result<String, String> {
    let entry = keyring::v1::Entry::new(KEYCHAIN_SERVICE, &account_id.to_string())
        .map_err(|e| format!("keychain entry: {e}"))?;
    entry
        .get_password()
        .map_err(|e| format!("keychain read (is the account secret stored?): {e}"))
}

fn delete_secret(account_id: i64) {
    if let Ok(entry) = keyring::v1::Entry::new(KEYCHAIN_SERVICE, &account_id.to_string()) {
        let _ = entry.delete_credential();
    }
}

// --- Provider presets (data, verified 2026-12-06 — plan.md §4) -------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PresetVariant {
    value: String,
    label: String,
    imap_host: String,
    smtp_host: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProviderPreset {
    id: String,
    label: String,
    imap_host: String,
    imap_port: u16,
    imap_security: String,
    smtp_host: String,
    smtp_port: u16,
    smtp_security: String,
    auth_type: String, // "password" | "oauth2"
    username_kind: String, // "email" | "icloud"
    default_color: String,
    variants: Vec<PresetVariant>,
}

fn variant(value: &str, label: &str, imap_host: &str, smtp_host: &str) -> PresetVariant {
    PresetVariant {
        value: value.to_string(),
        label: label.to_string(),
        imap_host: imap_host.to_string(),
        smtp_host: smtp_host.to_string(),
    }
}

fn provider_presets() -> Vec<ProviderPreset> {
    vec![
        ProviderPreset {
            id: "gmail".into(),
            label: "Gmail".into(),
            imap_host: "imap.gmail.com".into(),
            imap_port: 993,
            imap_security: "implicit-tls".into(),
            smtp_host: "smtp.gmail.com".into(),
            smtp_port: 587,
            smtp_security: "starttls".into(),
            auth_type: "oauth2".into(),
            username_kind: "email".into(),
            default_color: "#EA4335".into(),
            variants: vec![variant("gmail", "Gmail", "imap.gmail.com", "smtp.gmail.com")],
        },
        ProviderPreset {
            id: "zoho".into(),
            label: "Zoho Mail".into(),
            imap_host: "imap.zoho.com".into(),
            imap_port: 993,
            imap_security: "implicit-tls".into(),
            smtp_host: "smtp.zoho.com".into(),
            smtp_port: 465,
            smtp_security: "implicit-tls".into(),
            auth_type: "password".into(),
            username_kind: "email".into(),
            default_color: "#2262D2".into(),
            variants: vec![
                variant("personal", "Personal / free (.com)", "imap.zoho.com", "smtp.zoho.com"),
                // India personal accounts (@zohomail.in): host by DC pattern (cf. .jp/.com.cn
                // samples in Zoho autodiscovery docs) — confirm against the account's own
                // Zoho server-configuration details if Test connection fails (U9).
                variant("personal_in", "Personal / free — India (.in)", "imap.zoho.in", "smtp.zoho.in"),
                variant("org_us", "Paid org — US (.com)", "imappro.zoho.com", "smtppro.zoho.com"),
                variant("org_in", "Paid org — India (.in)", "imappro.zoho.in", "smtppro.zoho.in"),
                variant("org_eu", "Paid org — Europe (.eu)", "imappro.zoho.eu", "smtppro.zoho.eu"),
                variant("org_cn", "Paid org — China (.com.cn)", "imap.zoho.com.cn", "smtp.zoho.com.cn"),
                variant("org_jp", "Paid org — Japan (.jp)", "imap.zoho.jp", "smtp.zoho.jp"),
                variant("org_au", "Paid org — Australia (.com.au)", "imap.zoho.com.au", "smtp.zoho.com.au"),
            ],
        },
        ProviderPreset {
            id: "yahoo".into(),
            label: "Yahoo Mail".into(),
            imap_host: "imap.mail.yahoo.com".into(),
            imap_port: 993,
            imap_security: "implicit-tls".into(),
            smtp_host: "smtp.mail.yahoo.com".into(),
            smtp_port: 465,
            smtp_security: "implicit-tls".into(),
            auth_type: "password".into(),
            username_kind: "email".into(),
            default_color: "#6001D2".into(),
            variants: vec![variant(
                "yahoo",
                "Yahoo Mail",
                "imap.mail.yahoo.com",
                "smtp.mail.yahoo.com",
            )],
        },
        ProviderPreset {
            id: "icloud".into(),
            label: "iCloud Mail".into(),
            imap_host: "imap.mail.me.com".into(),
            imap_port: 993,
            imap_security: "implicit-tls".into(),
            smtp_host: "smtp.mail.me.com".into(),
            smtp_port: 587,
            smtp_security: "starttls".into(),
            auth_type: "password".into(),
            username_kind: "icloud".into(),
            default_color: "#555555".into(),
            variants: vec![variant("icloud", "iCloud Mail", "imap.mail.me.com", "smtp.mail.me.com")],
        },
        ProviderPreset {
            id: "outlook".into(),
            label: "Outlook".into(),
            // D1: IMAP is outlook.office365.com (not imap-mail.outlook.com);
            // SMTP is smtp-mail.outlook.com:587 STARTTLS (plan.md §4).
            imap_host: "outlook.office365.com".into(),
            imap_port: 993,
            imap_security: "implicit-tls".into(),
            smtp_host: "smtp-mail.outlook.com".into(),
            smtp_port: 587,
            smtp_security: "starttls".into(),
            auth_type: "oauth2".into(),
            username_kind: "email".into(),
            default_color: "#0078D4".into(),
            variants: vec![variant(
                "outlook",
                "Outlook.com / Microsoft 365",
                "outlook.office365.com",
                "smtp-mail.outlook.com",
            )],
        },
    ]
}

fn resolve_preset(
    provider: &str,
    variant_value: &str,
) -> Result<(ProviderPreset, PresetVariant), String> {
    let preset = provider_presets()
        .into_iter()
        .find(|p| p.id == provider)
        .ok_or_else(|| format!("unknown provider: {provider}"))?;
    let variant = if variant_value.is_empty() {
        preset.variants[0].clone()
    } else {
        preset
            .variants
            .iter()
            .find(|v| v.value == variant_value)
            .cloned()
            .ok_or_else(|| format!("unknown variant '{variant_value}' for {provider}"))?
    };
    Ok((preset, variant))
}

fn derive_usernames(preset: &ProviderPreset, email: &str) -> (String, String) {
    let imap_username = if preset.username_kind == "icloud" {
        // Apple: IMAP username is usually just the name part; SMTP wants the full address (D4).
        email.split('@').next().unwrap_or(email).to_string()
    } else {
        email.to_string()
    };
    (imap_username, email.to_string())
}

/// One-time seed: if there are no accounts yet but a Phase 1 Gmail sign-in
/// exists (dev-oauth.json), create the Gmail account + keychain secret from
/// it. Guarded by a meta flag so deleting the account later doesn't resurrect it.
fn ensure_seed_gmail_account(conn: &rusqlite::Connection) -> Result<(), String> {
    let seeded: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'gmail_seeded'",
            [],
            |r| r.get(0),
        )
        .ok();
    if seeded.is_some() {
        return Ok(());
    }
    let Ok(cfg) = load_gmail_config() else {
        return Ok(());
    };
    let Some(stored) = load_stored_token(&cfg) else {
        return Ok(());
    };
    let email = stored.email.clone().unwrap_or_else(|| cfg.email.clone());
    let (preset, variant) = resolve_preset("gmail", "gmail")?;
    let (imap_username, smtp_username) = derive_usernames(&preset, &email);

    // Already added manually (fresh DB + sign-in before any seed ran):
    // adopt that row instead of inserting a duplicate. Refresh its stored
    // secret from the seed token, then mark seeded so this runs once.
    {
        use rusqlite::OptionalExtension;
        let existing: Option<i64> = conn
            .query_row(
                "SELECT id FROM accounts WHERE provider = 'gmail' AND email = ?1",
                rusqlite::params![email],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some(existing_id) = existing {
            let _ = store_secret(existing_id, &stored.refresh_token);
            conn.execute(
                "INSERT OR REPLACE INTO meta (key, value) VALUES ('gmail_seeded', '1')",
                [],
            )
            .map_err(|e| e.to_string())?;
            return Ok(());
        }
    }

    conn.execute(
        "INSERT INTO accounts (provider, email, display_name, imap_host, imap_port, \
         imap_security, smtp_host, smtp_port, smtp_security, imap_username, smtp_username, \
         preset_variant, auth_type, color) VALUES (?1,?2,'',?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
        rusqlite::params![
            preset.id,
            email,
            variant.imap_host,
            preset.imap_port as i64,
            preset.imap_security,
            variant.smtp_host,
            preset.smtp_port as i64,
            preset.smtp_security,
            imap_username,
            smtp_username,
            variant.value,
            preset.auth_type,
            preset.default_color,
        ],
    )
    .map_err(|e| format!("seeding Gmail account: {e}"))?;
    let id = conn.last_insert_rowid();

    if let Err(e) = store_secret(id, &stored.refresh_token) {
        let _ = conn.execute("DELETE FROM accounts WHERE id = ?1", rusqlite::params![id]);
        return Err(format!("seeding Gmail account secret into keychain: {e}"));
    }
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('gmail_seeded', '1')",
        [],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// --- Account commands --------------------------------------------------------

#[tauri::command]
fn list_provider_presets() -> Vec<ProviderPreset> {
    provider_presets()
}

#[tauri::command]
fn list_accounts(db: tauri::State<'_, DbState>) -> Result<Vec<Account>, String> {
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    ensure_seed_gmail_account(&conn)?;
    list_accounts_from(&conn)
}

#[tauri::command]
async fn add_account(
    db: tauri::State<'_, DbState>,
    provider: String,
    email: String,
    display_name: Option<String>,
    password: Option<String>,
    preset_variant: Option<String>,
) -> Result<Account, String> {
    let email = email.trim().to_string();
    if email.is_empty() || !email.contains('@') {
        return Err("Enter a valid email address.".to_string());
    }
    let (preset, variant) = resolve_preset(&provider, preset_variant.as_deref().unwrap_or(""))?;

    // Determine the secret to keychain-store (never written to SQLite).
    // Usernames are derived below from the canonical email (OAuth sign-in
    // may resolve to a different address than the form input).
    let (secret, canonical_email) = if preset.auth_type == "oauth2" {
        if preset.id == "outlook" {
            let cfg = load_outlook_config()?;
            let stored = load_outlook_stored_token(&cfg).ok_or_else(|| {
                "Not signed in to Microsoft yet — use “Sign in with Microsoft” first.".to_string()
            })?;
            let canonical = stored.email.clone().unwrap_or_else(|| email.clone());
            (stored.refresh_token, canonical)
        } else {
            let cfg = load_gmail_config()?;
            let stored = load_stored_token(&cfg)
                .ok_or_else(|| "Not signed in to Google yet — use “Sign in with Google” first.".to_string())?;
            // Verify the token's actual owner before creating the row: a
            // mismatched pair (form email != token account) only surfaces
            // later as IMAP AUTHENTICATIONFAILED with no way to tell why.
            let verified = google_token_email(&cfg, &stored.refresh_token).await;
            if let Some(v) = &verified {
                if !v.eq_ignore_ascii_case(&email) {
                    return Err(format!(
                        "You signed in as {v}, but the email in the form is {email}. \
                         Sign in again and pick {email} in Google's account picker \
                         (or change the form email to {v})."
                    ));
                }
            }
            let canonical = verified
                .or_else(|| stored.email.clone())
                .unwrap_or_else(|| email.clone());
            (stored.refresh_token, canonical)
        }
    } else {
        let pw = password.unwrap_or_default();
        if pw.is_empty() {
            return Err("Enter the account password / app password.".to_string());
        }
        (pw, email.clone())
    };
    // Re-derive usernames from the canonical email (OAuth sign-in may differ).
    let (imap_username, smtp_username) = derive_usernames(&preset, &canonical_email);

    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let duplicate: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM accounts WHERE provider = ?1 AND email = ?2",
            rusqlite::params![preset.id, canonical_email],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;
    if duplicate > 0 {
        return Err("This account already exists.".to_string());
    }

    conn.execute(
        "INSERT INTO accounts (provider, email, display_name, imap_host, imap_port, \
         imap_security, smtp_host, smtp_port, smtp_security, imap_username, smtp_username, \
         preset_variant, auth_type, color) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        rusqlite::params![
            preset.id,
            canonical_email,
            display_name.unwrap_or_default(),
            variant.imap_host,
            preset.imap_port as i64,
            preset.imap_security,
            variant.smtp_host,
            preset.smtp_port as i64,
            preset.smtp_security,
            imap_username,
            smtp_username,
            variant.value,
            preset.auth_type,
            preset.default_color,
        ],
    )
    .map_err(|e| format!("insert account: {e}"))?;
    let id = conn.last_insert_rowid();

    if let Err(e) = store_secret(id, &secret) {
        let _ = conn.execute("DELETE FROM accounts WHERE id = ?1", rusqlite::params![id]);
        return Err(format!("storing secret in OS keychain: {e}"));
    }

    conn.query_row(
        &format!("{ACCOUNT_SELECT} WHERE id = ?1"),
        rusqlite::params![id],
        account_from_row,
    )
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_account(db: tauri::State<'_, DbState>, account_id: i64) -> Result<(), String> {
    {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        // Cascade-clear the Phase 3 cache for this account.
        conn.execute(
            "DELETE FROM messages WHERE account_id = ?1",
            rusqlite::params![account_id],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM mailboxes WHERE account_id = ?1",
            rusqlite::params![account_id],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM accounts WHERE id = ?1",
            rusqlite::params![account_id],
        )
        .map_err(|e| e.to_string())?;
    }
    delete_secret(account_id);
    Ok(())
}

// --- IMAP login (generic over preset) -----------------------------------------

async fn wrap_tls(
    tcp: TcpStream,
    host: &str,
) -> Result<tokio_native_tls::TlsStream<TcpStream>, String> {
    let connector = tokio_native_tls::native_tls::TlsConnector::new()
        .map_err(|e| format!("TLS connector: {e}"))?;
    tokio_native_tls::TlsConnector::from(connector)
        .connect(host, tcp)
        .await
        .map_err(|e| format!("TLS handshake with {host}: {e}"))
}

/// Log in using a password or an OAuth2 access token (XOAUTH2).
/// Only implicit-TLS IMAP is implemented in Phase 2 (all supported presets
/// use port 993 implicit TLS; STARTTLS IMAP can be added with a preset).
async fn imap_login(
    account: &Account,
    username: &str,
    credential: &str,
) -> Result<async_imap::Session<TlsStream>, String> {
    if account.imap_security != "implicit-tls" {
        return Err(format!(
            "IMAP security mode '{}' is not implemented yet (only implicit-tls).",
            account.imap_security
        ));
    }
    let port = u16::try_from(account.imap_port).unwrap_or(993);
    let tcp = TcpStream::connect((account.imap_host.as_str(), port))
        .await
        .map_err(|e| format!("TCP connect to {}:{}: {e}", account.imap_host, port))?;
    let tls_stream = wrap_tls(tcp, &account.imap_host).await?;

    let mut client = async_imap::Client::new(tls_stream);
    let _greeting = client
        .read_response()
        .await
        .map_err(|e| format!("reading IMAP greeting: {e}"))?;

    if account.auth_type == "oauth2" {
        let auth = OAuth2Authenticator {
            user: username.to_string(),
            access_token: credential.to_string(),
        };
        client
            .authenticate("XOAUTH2", &auth)
            .await
            .map_err(|(e, _c)| format!("IMAP XOAUTH2 login failed: {e}"))
    } else {
        client
            .login(username, credential)
            .await
            .map_err(|(e, _c)| format!("IMAP login failed: {e}"))
    }
}

/// Exchanges a refresh token for a fresh access token at the provider's
/// token endpoint. Returns (access_token, rotated_refresh_token): Microsoft
/// rotates refresh tokens, so callers persist a returned replacement back
/// to the keychain instead of discarding it.
async fn refresh_access_token(
    provider: &str,
    refresh_token: &str,
) -> Result<(String, Option<String>), String> {
    if provider == "outlook" {
        let cfg = load_outlook_config()?;
        let token = post_token_to(
            OUTLOOK_TOKEN_URL,
            &[
                ("client_id", &cfg.client_id),
                ("client_secret", &cfg.client_secret),
                ("refresh_token", refresh_token),
                ("grant_type", "refresh_token"),
                ("scope", OUTLOOK_REFRESH_SCOPE),
            ],
        )
        .await
        .map_err(|e| format!("refreshing Microsoft access token: {e}"))?;
        Ok((token.access_token, token.refresh_token))
    } else {
        let cfg = load_gmail_config()?;
        let token = post_token(&[
            ("client_id", &cfg.client_id),
            ("client_secret", &cfg.client_secret),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ])
        .await
        .map_err(|e| format!("refreshing Google access token: {e}"))?;
        Ok((token.access_token, token.refresh_token))
    }
}

/// Persists a rotated refresh token (Microsoft) back into the keychain.
fn persist_rotated_refresh(account_id: i64, rotated: Option<String>) {
    if let Some(new_refresh) = rotated {
        let _ = store_secret(account_id, &new_refresh);
    }
}

/// Reads the account email out of a Microsoft ID token (display/prefill
/// only — the authoritative check is the IMAP login at Test/Add time).
fn jwt_claim_email(id_token: &str) -> Option<String> {
    use base64::Engine as _;
    let payload = id_token.split('.').nth(1)?;
    let bytes =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    ["email", "preferred_username", "upn"]
        .iter()
        .find_map(|k| v.get(*k).and_then(|x| x.as_str()).map(|s| s.to_string()))
}

async fn account_imap_session(account: &Account, secret: &str) -> Result<async_imap::Session<TlsStream>, String> {
    if account.auth_type == "oauth2" {
        let (access_token, rotated) =
            refresh_access_token(&account.provider, secret).await?;
        persist_rotated_refresh(account.id, rotated);
        imap_login(account, &account.imap_username, &access_token).await
    } else {
        imap_login(account, &account.imap_username, secret).await
    }
}

#[tauri::command]
async fn test_connection_draft(
    provider: String,
    preset_variant: Option<String>,
    email: String,
    password: Option<String>,
) -> Result<String, String> {
    let email = email.trim().to_string();
    let (preset, variant) = resolve_preset(&provider, preset_variant.as_deref().unwrap_or(""))?;
    let (imap_username, smtp_username) = derive_usernames(&preset, &email);
    let draft = Account {
        id: 0,
        provider: preset.id.clone(),
        email: email.clone(),
        display_name: String::new(),
        imap_host: variant.imap_host.clone(),
        imap_port: preset.imap_port as i64,
        imap_security: preset.imap_security.clone(),
        smtp_host: variant.smtp_host.clone(),
        smtp_port: preset.smtp_port as i64,
        smtp_security: preset.smtp_security.clone(),
        imap_username,
        smtp_username,
        preset_variant: variant.value.clone(),
        auth_type: preset.auth_type.clone(),
        color: preset.default_color.clone(),
    };

    if draft.auth_type == "oauth2" {
        let refresh_token = if draft.provider == "outlook" {
            let cfg = load_outlook_config()?;
            load_outlook_stored_token(&cfg)
                .ok_or_else(|| {
                    "Not signed in to Microsoft yet — use “Sign in with Microsoft” first."
                        .to_string()
                })?
                .refresh_token
        } else {
            let cfg = load_gmail_config()?;
            load_stored_token(&cfg)
                .ok_or_else(|| {
                    "Not signed in to Google yet — use “Sign in with Google” first.".to_string()
                })?
                .refresh_token
        };
        let mut session = account_imap_session(&draft, &refresh_token).await?;
        let _ = session.logout().await;
    } else {
        let pw = password.unwrap_or_default();
        if pw.is_empty() {
            return Err("Enter the account password / app password.".to_string());
        }
        let mut session = imap_login(&draft, &draft.imap_username.clone(), &pw).await?;
        let _ = session.logout().await;
    }
    Ok(format!(
        "Connected to {} ({}) as {}",
        draft.imap_host, draft.imap_port, draft.imap_username
    ))
}

#[tauri::command]
async fn test_connection_account(
    db: tauri::State<'_, DbState>,
    account_id: i64,
) -> Result<String, String> {
    let account = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!("{ACCOUNT_SELECT} WHERE id = ?1"),
            rusqlite::params![account_id],
            account_from_row,
        )
        .map_err(|e| format!("account not found: {e}"))?
    };
    let secret = get_secret(account_id)?;
    let mut session = account_imap_session(&account, &secret).await?;
    let _ = session.logout().await;
    Ok(format!(
        "Connected to {} ({}) as {}",
        account.imap_host, account.imap_port, account.imap_username
    ))
}

// --- Unified inbox fetch -------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UnifiedMessage {
    id: i64,
    account_id: i64,
    provider: String,
    email: String,
    color: String,
    uid: Option<u32>,
    subject: String,
    from_name: Option<String>,
    from_addr: Option<String>,
    date: Option<String>,
    timestamp: Option<i64>,
    unread: bool,
    snippet: Option<String>,
    folder: String,
    mailbox: String,
    flagged: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountFetchError {
    account_id: i64,
    email: String,
    message: String,
    /// True when the provider rejected the stored OAuth refresh token, so the
    /// UI can offer "Reconnect" instead of showing an unfixable raw error.
    needs_reauth: bool,
}

impl AccountFetchError {
    fn new(account: &Account, message: String) -> Self {
        let needs_reauth =
            account.auth_type == "oauth2" && is_revoked_token_error(&message);
        Self {
            account_id: account.id,
            email: account.email.clone(),
            message,
            needs_reauth,
        }
    }
}

/// Recognizes provider responses that mean the refresh token was revoked or
/// expired (including Google's 7-day test-mode expiry) rather than a
/// transient network/server failure. Reconnecting is the only fix.
fn is_revoked_token_error(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("invalid_grant")
        || message.contains("invalid grant")
        || message.contains("token has been expired or revoked")
        || message.contains("refresh token has expired")
        || message.contains("aadsts700082")
        || message.contains("aadsts70000")
        || message.contains("aadsts50173")
        || message.contains("aadsts700003")
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct FetchAllResult {
    messages: Vec<UnifiedMessage>,
    errors: Vec<AccountFetchError>,
}

async fn fetch_headers_for_session(
    session: &mut async_imap::Session<TlsStream>,
    account: &Account,
    limit: u32,
) -> Result<Vec<UnifiedMessage>, String> {
    let mailbox = session
        .select("INBOX")
        .await
        .map_err(|e| format!("SELECT INBOX failed: {e}"))?;
    if mailbox.exists == 0 {
        return Ok(Vec::new());
    }
    let end = mailbox.exists;
    let start = end.saturating_sub(limit - 1).max(1);
    let sequence_set = format!("{start}:{end}");

    let stream = session
        .fetch(
            &sequence_set,
            "(FLAGS UID INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID)])",
        )
        .await
        .map_err(|e| format!("FETCH failed: {e}"))?;
    let messages: Vec<_> = stream
        .try_collect()
        .await
        .map_err(|e| format!("FETCH stream: {e}"))?;

    let mut out = Vec::with_capacity(messages.len());
    for fetch in &messages {
        let (subject, from_name, from_addr) = match fetch.header() {
            Some(bytes) => match mail_parser::MessageParser::new().parse(bytes) {
                Some(parsed) => {
                    let sender = parsed.from().and_then(|from| from.first());
                    (
                        parsed
                            .subject()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| "(no subject)".to_string()),
                        sender.and_then(|m| m.name()).map(|s| s.to_string()),
                        sender.and_then(|m| m.address()).map(|s| s.to_string()),
                    )
                }
                None => ("(unparsable headers)".to_string(), None, None),
            },
            None => ("(no headers)".to_string(), None, None),
        };
        let internal = fetch.internal_date();
        // Flag debug rendering includes e.g. `Seen` for read messages (Phase 2 spike).
        let flags_debug = format!("{:?}", fetch.flags().collect::<Vec<_>>());
        out.push(UnifiedMessage {
            id: 0,
            account_id: account.id,
            provider: account.provider.clone(),
            email: account.email.clone(),
            color: account.color.clone(),
            uid: fetch.uid,
            subject,
            from_name,
            from_addr,
            date: internal.map(|d| d.to_rfc3339()),
            timestamp: fetch.internal_date().map(|d| d.timestamp()),
            unread: !flags_debug.contains("Seen"),
            snippet: None,
            folder: "inbox".to_string(),
            mailbox: "INBOX".to_string(),
            flagged: flags_debug.contains("Flagged"),
        });
    }
    Ok(out)
}

#[tauri::command]
async fn fetch_all_headers(
    db: tauri::State<'_, DbState>,
    limit: Option<u32>,
) -> Result<FetchAllResult, String> {
    let limit = limit.unwrap_or(50).clamp(1, 200);
    let accounts = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        ensure_seed_gmail_account(&conn)?;
        list_accounts_from(&conn)?
    };

    let mut messages: Vec<UnifiedMessage> = Vec::new();
    let mut errors: Vec<AccountFetchError> = Vec::new();

    for account in &accounts {
        let secret = match get_secret(account.id) {
            Ok(s) => s,
            Err(e) => {
                errors.push(AccountFetchError::new(account, e));
                continue;
            }
        };
        let mut session = match account_imap_session(account, &secret).await {
            Ok(s) => s,
            Err(e) => {
                errors.push(AccountFetchError::new(account, e));
                continue;
            }
        };
        match fetch_headers_for_session(&mut session, account, limit).await {
            Ok(mut msgs) => {
                messages.append(&mut msgs);
                let _ = session.logout().await;
            }
            Err(e) => {
                errors.push(AccountFetchError::new(account, e));
                let _ = session.logout().await;
            }
        }
    }

    messages.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    messages.truncate(200);
    Ok(FetchAllResult { messages, errors })
}

// --- Phase 3: local cache + incremental (UID-delta) sync ---------------------

#[derive(Debug, Clone)]
struct FetchedHeader {
    uid: u32,
    subject: String,
    from_name: Option<String>,
    from_addr: Option<String>,
    message_id: Option<String>,
    date: Option<String>,
    timestamp: Option<i64>,
    unread: bool,
    flagged: bool,
    /// Fetched only because it is flagged on the server (older than the
    /// cached window): belongs in Starred/Search, not the folder window.
    flagged_only: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountSyncStatus {
    account_id: i64,
    email: String,
    fetched: usize,
    last_uid: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SyncAllResult {
    synced: Vec<AccountSyncStatus>,
    errors: Vec<AccountFetchError>,
}

fn table_has_column(conn: &rusqlite::Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| format!("pragma table_info({table}): {e}"))?;
    let cols = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .map_err(|e| e.to_string())?;
    for c in cols {
        if c.map_err(|e| e.to_string())? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn get_mailbox_state(
    conn: &rusqlite::Connection,
    account_id: i64,
    mailbox_name: &str,
) -> Result<Option<(i64, Option<i64>, i64)>, String> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT id, uid_validity, last_uid FROM mailboxes WHERE account_id = ?1 AND name = ?2",
        rusqlite::params![account_id, mailbox_name],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
    .map_err(|e| format!("query mailbox state: {e}"))
}

/// All synced mailboxes for an account, keyed by server mailbox name:
/// name → (uid_validity, last_uid).
fn get_all_mailbox_states(
    conn: &rusqlite::Connection,
    account_id: i64,
) -> Result<std::collections::HashMap<String, (Option<i64>, i64)>, String> {
    let mut stmt = conn
        .prepare("SELECT name, uid_validity, last_uid FROM mailboxes WHERE account_id = ?1")
        .map_err(|e| format!("query mailbox states: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params![account_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(|e| format!("query mailbox states: {e}"))?;
    let mut out = std::collections::HashMap::new();
    for r in rows {
        let (name, validity, last) = r.map_err(|e| e.to_string())?;
        out.insert(name, (validity, last));
    }
    Ok(out)
}

/// All cached UIDs per server mailbox name for one account — used to spot
/// flagged messages that exist on the server but predate the cached window.
fn get_all_cached_uids(
    conn: &rusqlite::Connection,
    account_id: i64,
) -> Result<std::collections::HashMap<String, std::collections::HashSet<u32>>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT mb.name, m.uid FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id \
             WHERE m.account_id = ?1",
        )
        .map_err(|e| format!("query cached uids: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params![account_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| format!("query cached uids: {e}"))?;
    let mut out: std::collections::HashMap<String, std::collections::HashSet<u32>> =
        std::collections::HashMap::new();
    for r in rows {
        let (name, uid) = r.map_err(|e| e.to_string())?;
        if let Ok(uid) = u32::try_from(uid) {
            out.entry(name).or_default().insert(uid);
        }
    }
    Ok(out)
}

/// Cached *window* UIDs per mailbox (flagged_only = 0 rows) — on
/// reconciling syncs these headers are refetched so externally-changed
/// flags/read state on visible mail refreshes too.
fn get_window_uids(
    conn: &rusqlite::Connection,
    account_id: i64,
) -> Result<std::collections::HashMap<String, std::collections::HashSet<u32>>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT mb.name, m.uid FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id \
             WHERE m.account_id = ?1 AND m.flagged_only = 0",
        )
        .map_err(|e| format!("query window uids: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params![account_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| format!("query window uids: {e}"))?;
    let mut out: std::collections::HashMap<String, std::collections::HashSet<u32>> =
        std::collections::HashMap::new();
    for r in rows {
        let (name, uid) = r.map_err(|e| e.to_string())?;
        if let Ok(uid) = u32::try_from(uid) {
            out.entry(name).or_default().insert(uid);
        }
    }
    Ok(out)
}

/// Writes one account's fetched headers into the cache. Handles the
/// UIDVALIDITY reset (mailbox rebuilt on the server → drop cached messages
/// for it and start the UID sequence over) and upserts on (mailbox_id, uid).
/// Returns (headers applied, new last_uid).
fn apply_sync_to_cache(
    conn: &rusqlite::Connection,
    account: &Account,
    mailbox_name: &str,
    folder: &str,
    uid_validity: Option<u32>,
    exists: u32,
    headers: &[FetchedHeader],
    flagged_uids: Option<&std::collections::HashSet<u32>>,
    server_uids: Option<&std::collections::HashSet<u32>>,
) -> Result<(usize, i64), String> {
    let new_validity: Option<i64> = uid_validity.map(|v| v as i64);

    // Deleted-account race guard: a sync captured before the user deleted
    // this account must not resurrect its mailbox/messages afterwards.
    let account_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM accounts WHERE id = ?1",
            rusqlite::params![account.id],
            |r| r.get(0),
        )
        .map_err(|e| format!("check account exists: {e}"))?;
    if account_exists == 0 {
        return Ok((0, 0));
    }

    let (mailbox_id, mut last_uid) = match get_mailbox_state(conn, account.id, mailbox_name)? {
        None => {
            conn.execute(
                "INSERT INTO mailboxes (account_id, name, folder, uid_validity, last_uid, exists_count) \
                 VALUES (?1, ?2, ?3, ?4, 0, ?5)",
                rusqlite::params![account.id, mailbox_name, folder, new_validity, exists as i64],
            )
            .map_err(|e| format!("insert mailbox: {e}"))?;
            (conn.last_insert_rowid(), 0)
        }
        Some((id, current_validity, current_last)) => {
            if current_validity != new_validity {
                conn.execute(
                    "DELETE FROM messages WHERE mailbox_id = ?1",
                    rusqlite::params![id],
                )
                .map_err(|e| format!("clearing cache after UIDVALIDITY change: {e}"))?;
                conn.execute(
                    "UPDATE mailboxes SET uid_validity = ?1, last_uid = 0 WHERE id = ?2",
                    rusqlite::params![new_validity, id],
                )
                .map_err(|e| format!("resetting mailbox after UIDVALIDITY change: {e}"))?;
                (id, 0)
            } else {
                (id, current_last)
            }
        }
    };

    for h in headers {
        conn.execute(
            "INSERT INTO messages (account_id, mailbox_id, uid, message_id_header, subject, \
             from_name, from_addr, date, timestamp, is_read, is_flagged, has_attachments, flagged_only) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12) \
             ON CONFLICT (mailbox_id, uid) DO UPDATE SET \
             message_id_header = excluded.message_id_header, \
             subject = excluded.subject, from_name = excluded.from_name, \
             from_addr = excluded.from_addr, date = excluded.date, \
             timestamp = excluded.timestamp, is_read = excluded.is_read, \
             is_flagged = excluded.is_flagged, flagged_only = excluded.flagged_only",
            rusqlite::params![
                account.id,
                mailbox_id,
                h.uid as i64,
                h.message_id.as_deref(),
                &h.subject,
                h.from_name.as_deref(),
                h.from_addr.as_deref(),
                h.date.as_deref(),
                h.timestamp,
                if h.unread { 0 } else { 1 },
                if h.flagged { 1 } else { 0 },
                if h.flagged_only { 1 } else { 0 },
            ],
        )
        .map_err(|e| format!("upsert message uid {}: {e}", h.uid))?;
        if (h.uid as i64) > last_uid {
            last_uid = h.uid as i64;
        }
    }

    // Flag reconciliation: a message unstarred on the server (webmail, phone)
    // keeps its stale cached flag until its header happens to be refetched.
    // When we have the server's current FLAGGED set, clear cached flags for
    // UIDs no longer in it.
    if let Some(server_flagged) = flagged_uids {
        let mut stmt = conn
            .prepare("SELECT uid FROM messages WHERE mailbox_id = ?1 AND is_flagged = 1")
            .map_err(|e| format!("query cached flagged uids: {e}"))?;
        let rows = stmt
            .query_map(rusqlite::params![mailbox_id], |r| r.get::<_, i64>(0))
            .map_err(|e| format!("query cached flagged uids: {e}"))?;
        let mut stale: Vec<i64> = Vec::new();
        for r in rows {
            let uid = r.map_err(|e| e.to_string())?;
            if u32::try_from(uid).map_or(true, |u| !server_flagged.contains(&u)) {
                stale.push(uid);
            }
        }
        drop(stmt);
        for uid in stale {
            conn.execute(
                "UPDATE messages SET is_flagged = 0 WHERE mailbox_id = ?1 AND uid = ?2",
                rusqlite::params![mailbox_id, uid],
            )
            .map_err(|e| format!("clearing stale flag for uid {uid}: {e}"))?;
        }
        // And the converse (the reported bug): a cached message starred
        // ELSEWHERE (Gmail web, phone) is already cached, so neither the
        // delta nor the flagged-extras fetch ever refetches its header —
        // without this its cached flag stays 0 forever. Set flags for
        // cached rows the server reports as FLAGGED.
        for uid in server_flagged {
            conn.execute(
                "UPDATE messages SET is_flagged = 1 WHERE mailbox_id = ?1 AND uid = ?2 AND is_flagged = 0",
                rusqlite::params![mailbox_id, *uid as i64],
            )
            .map_err(|e| format!("setting flag for uid {uid}: {e}"))?;
        }
    }

    // Deletion reconciliation (full syncs only): messages expunged or moved
    // out of this mailbox on the server (webmail, phone, another client)
    // otherwise linger in the cache forever — delta sync only ever adds.
    // When we have the server's full UID list for the mailbox, drop cached
    // rows whose UID no longer exists there.
    if let Some(server_uids) = server_uids {
        let mut stmt = conn
            .prepare("SELECT uid FROM messages WHERE mailbox_id = ?1")
            .map_err(|e| format!("query cached uids for reconciliation: {e}"))?;
        let rows = stmt
            .query_map(rusqlite::params![mailbox_id], |r| r.get::<_, i64>(0))
            .map_err(|e| format!("query cached uids for reconciliation: {e}"))?;
        let mut vanished: Vec<i64> = Vec::new();
        for r in rows {
            let uid = r.map_err(|e| e.to_string())?;
            if u32::try_from(uid).map_or(true, |u| !server_uids.contains(&u)) {
                vanished.push(uid);
            }
        }
        drop(stmt);
        for uid in vanished {
            conn.execute(
                "DELETE FROM messages WHERE mailbox_id = ?1 AND uid = ?2",
                rusqlite::params![mailbox_id, uid],
            )
            .map_err(|e| format!("deleting vanished cached message uid {uid}: {e}"))?;
        }
    }

    conn.execute(
        "UPDATE mailboxes SET last_uid = ?1, exists_count = ?2, updated_at = datetime('now') WHERE id = ?3",
        rusqlite::params![last_uid, exists as i64, mailbox_id],
    )
    .map_err(|e| format!("update mailbox state: {e}"))?;

    Ok((headers.len(), last_uid))
}

fn unified_from_row(row: &rusqlite::Row) -> rusqlite::Result<UnifiedMessage> {
    let is_read: i64 = row.get(10)?;
    Ok(UnifiedMessage {
        id: row.get(11)?,
        account_id: row.get(0)?,
        provider: row.get(1)?,
        email: row.get(2)?,
        color: row.get(3)?,
        uid: row.get::<_, i64>(4)?.try_into().ok(),
        subject: row.get(5)?,
        from_name: row.get(6)?,
        from_addr: row.get(7)?,
        date: row.get(8)?,
        timestamp: row.get(9)?,
        unread: is_read == 0,
        snippet: row.get(12)?,
        folder: row.get(13)?,
        mailbox: row.get(14)?,
        flagged: row.get::<_, i64>(15)? != 0,
    })
}

/// Gmail's Archive folder is All Mail, which contains copies of everything
/// (INBOX, Sent, Drafts). An All-Mail row is a duplicate (not archived)
/// when the same message exists in any real folder — hide those from
/// Archive views (genuinely archived mail has no twin outside All Mail).
const ARCHIVE_DEDUPE: &str = "NOT EXISTS (SELECT 1 FROM messages m2 \
    JOIN mailboxes mb2 ON mb2.id = m2.mailbox_id \
    WHERE mb2.account_id = m.account_id AND mb2.folder != 'archive' \
    AND ((m.message_id_header IS NOT NULL \
    AND m2.message_id_header = m.message_id_header) \
    OR (m2.subject IS m.subject AND m2.timestamp IS m.timestamp \
    AND m2.from_addr IS m.from_addr)))";

const CACHED_SELECT: &str = "SELECT m.account_id, a.provider, a.email, a.color, m.uid, \
    m.subject, m.from_name, m.from_addr, m.date, m.timestamp, m.is_read, m.id, m.snippet, \
    mb.folder, mb.name, m.is_flagged \
    FROM messages m JOIN accounts a ON a.id = m.account_id \
    JOIN mailboxes mb ON mb.id = m.mailbox_id";

/// Cache-first message source: newest cached messages (optionally scoped to
/// one account and/or one logical folder; folder "starred" means flagged
/// messages in any folder except Trash), no network. This is what the UI
/// renders on startup (instant, offline-safe) and when switching tabs.
#[tauri::command]
fn get_cached_messages(
    db: tauri::State<'_, DbState>,
    account_id: Option<i64>,
    folder: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<UnifiedMessage>, String> {
    let limit = limit.unwrap_or(200).clamp(1, 1000);
    let conn = db.conn.lock().map_err(|e| e.to_string())?;

    let mut clauses: Vec<String> = Vec::new();
    let mut values: Vec<&dyn rusqlite::types::ToSql> = Vec::new();
    if account_id.is_some() {
        clauses.push("m.account_id = ?".to_string());
        values.push(account_id.as_ref().unwrap());
    }
    match folder.as_deref() {
        // Starred includes window-external flagged extras; every other
        // folder view shows only its recent window (flagged_only = 0), so an
        // old starred message does not stray into e.g. the Inbox list.
        // Archive rows that duplicate an INBOX copy (Gmail All Mail) and
        // their starred twins are hidden via ARCHIVE_DEDUPE.
        Some("starred") => clauses.push(format!(
            "m.is_flagged = 1 AND mb.folder != 'trash' \
             AND (mb.folder != 'archive' OR {ARCHIVE_DEDUPE})"
        )),
        Some("archive") => {
            clauses.push("mb.folder = 'archive'".to_string());
            clauses.push("m.flagged_only = 0".to_string());
            clauses.push(ARCHIVE_DEDUPE.to_string());
        }
        Some(_) => {
            clauses.push("mb.folder = ?".to_string());
            values.push(folder.as_ref().unwrap());
            clauses.push("m.flagged_only = 0".to_string());
        }
        None => clauses.push("m.flagged_only = 0".to_string()),
    }
    values.push(&limit);

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {} ", clauses.join(" AND "))
    };
    let sql = format!(
        "{CACHED_SELECT} {where_sql}ORDER BY (m.timestamp IS NULL) ASC, m.timestamp DESC, m.id DESC LIMIT ?"
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("query cached messages: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), unified_from_row)
        .map_err(|e| format!("query cached messages: {e}"))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    eprintln!(
        "[cache] account_id={:?} folder={:?} rows={}",
        account_id,
        folder,
        out.len()
    );
    Ok(out)
}

/// Unread INBOX counts per account (for sidebar badges + the title total).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountUnreadCount {
    account_id: i64,
    unread: i64,
}

#[tauri::command]
fn get_unread_counts(
    db: tauri::State<'_, DbState>,
) -> Result<Vec<AccountUnreadCount>, String> {
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT a.id, COUNT(m.id) FROM accounts a \
             LEFT JOIN mailboxes mb ON mb.account_id = a.id AND mb.folder = 'inbox' \
             LEFT JOIN messages m ON m.mailbox_id = mb.id AND m.is_read = 0 AND m.flagged_only = 0 \
             GROUP BY a.id ORDER BY a.id",
        )
        .map_err(|e| format!("query unread counts: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok(AccountUnreadCount {
                account_id: row.get(0)?,
                unread: row.get(1)?,
            })
        })
        .map_err(|e| format!("query unread counts: {e}"))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

/// Full-text search over the local cache (FTS5 external-content index fed by
/// triggers). Each query term is quoted and prefix-matched, ANDed together.
/// Optionally scoped to one account and/or logical folder ("starred" =
/// flagged messages in any folder except Trash). Results are ranked by FTS
/// relevance.
#[tauri::command]
fn search_messages(
    db: tauri::State<'_, DbState>,
    query: String,
    account_id: Option<i64>,
    folder: Option<String>,
    limit: Option<i64>,
) -> Result<Vec<UnifiedMessage>, String> {
    let limit = limit.unwrap_or(200).clamp(1, 1000);
    let match_expr = query
        .split_whitespace()
        .map(|term| format!("\"{}\"*", term.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ");
    if match_expr.is_empty() {
        return Ok(Vec::new());
    }

    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    let mut clauses: Vec<String> = vec!["messages_fts MATCH ?".to_string()];
    let mut values: Vec<&dyn rusqlite::types::ToSql> = Vec::new();
    values.push(&match_expr);
    if account_id.is_some() {
        clauses.push("m.account_id = ?".to_string());
        values.push(account_id.as_ref().unwrap());
    }
    match folder.as_deref() {
        Some("starred") => clauses.push(format!(
            "m.is_flagged = 1 AND mb.folder != 'trash' \
             AND (mb.folder != 'archive' OR {ARCHIVE_DEDUPE})"
        )),
        Some("archive") => {
            clauses.push("mb.folder = 'archive'".to_string());
            clauses.push(ARCHIVE_DEDUPE.to_string());
        }
        Some(_) => {
            clauses.push("mb.folder = ?".to_string());
            values.push(folder.as_ref().unwrap());
        }
        None => {}
    }
    values.push(&limit);

    let sql = format!(
        "SELECT m.account_id, a.provider, a.email, a.color, m.uid, \
         m.subject, m.from_name, m.from_addr, m.date, m.timestamp, m.is_read, m.id, m.snippet, \
         mb.folder, mb.name, m.is_flagged \
         FROM messages_fts \
         JOIN messages m ON m.rowid = messages_fts.rowid \
         JOIN accounts a ON a.id = m.account_id \
         JOIN mailboxes mb ON mb.id = m.mailbox_id \
         WHERE {} ORDER BY bm25(messages_fts) LIMIT ?",
        clauses.join(" AND ")
    );
    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("search messages: {e}"))?;
    let rows = stmt
        .query_map(rusqlite::params_from_iter(values), unified_from_row)
        .map_err(|e| format!("search messages: {e}"))?;
    let mut out = Vec::new();
    for r in rows {
        out.push(r.map_err(|e| e.to_string())?);
    }
    Ok(out)
}

struct FolderSyncData {
    folder: String,
    mailbox_name: String,
    uid_validity: Option<u32>,
    exists: u32,
    headers: Vec<FetchedHeader>,
    /// Server-side FLAGGED UID set for this folder (None when the search
    /// failed) — used to reconcile stale cached flags.
    flagged_uids: Option<std::collections::HashSet<u32>>,
    /// Full server UID list for this folder (only on reconciling full
    /// syncs) — used to drop cached rows deleted/moved server-side.
    server_uids: Option<std::collections::HashSet<u32>>,
}

/// Logical folders → server mailbox name candidates per provider (first
/// candidate that SELECTs successfully wins; unknown folders are skipped).
fn folder_candidates(provider: &str) -> Vec<(&'static str, Vec<&'static str>)> {
    match provider {
        "gmail" => vec![
            ("inbox", vec!["INBOX"]),
            ("sent", vec!["[Gmail]/Sent Mail", "Sent Mail", "Sent"]),
            ("drafts", vec!["[Gmail]/Drafts", "Drafts"]),
            ("trash", vec!["[Gmail]/Trash", "Trash"]),
            ("archive", vec!["[Gmail]/All Mail", "All Mail", "Archive"]),
        ],
        "outlook" => vec![
            ("inbox", vec!["INBOX"]),
            ("sent", vec!["Sent Items", "Sent"]),
            ("drafts", vec!["Drafts"]),
            ("trash", vec!["Deleted Items", "Trash"]),
            ("archive", vec!["Archive"]),
        ],
        _ => vec![
            ("inbox", vec!["INBOX"]),
            ("sent", vec!["Sent"]),
            ("drafts", vec!["Drafts"]),
            ("trash", vec!["Trash"]),
            ("archive", vec!["Archive"]),
        ],
    }
}

/// One folder's network sync on an open session: SELECT it, UID-search the
/// delta (UIDs > last_uid; on first sync, `ALL` sliced to the latest
/// `limit`) and UIDFETCH just those headers. Also UID-searches FLAGGED and
/// fetches any flagged headers not yet cached — starred mail older than
/// the cached window would otherwise never appear in Starred. Returns None
/// when no candidate mailbox could be selected. The caller owns the
/// session (login/logout) so IDLE can reuse this on an existing session.
#[allow(clippy::too_many_arguments)]
async fn sync_one_folder_with_session(
    session: &mut async_imap::Session<TlsStream>,
    _account: &Account,
    logical: &'static str,
    candidates: &[&str],
    last_uids: &std::collections::HashMap<String, (Option<i64>, i64)>,
    cached_uids: &std::collections::HashMap<String, std::collections::HashSet<u32>>,
    window_uids: &std::collections::HashMap<String, std::collections::HashSet<u32>>,
    limit: u32,
    reconcile: bool,
) -> Result<Option<FolderSyncData>, String> {
    {
        let mut selected: Option<(String, async_imap::types::Mailbox)> = None;
        for cand in candidates {
            match session.select(*cand).await {
                Ok(mbox) => {
                    selected = Some((cand.to_string(), mbox));
                    break;
                }
                Err(_) => continue,
            }
        }
        let Some((mailbox_name, mailbox)) = selected else {
            return Ok(None);
        };
        let uid_validity = mailbox.uid_validity;
        let exists = mailbox.exists;
        let last_uid = last_uids
            .get(&mailbox_name)
            .map(|(_, last)| *last)
            .unwrap_or(0);

        // Flagged (starred) mail anywhere in the folder's history, not just
        // the recent window: fetch headers for flagged UIDs we have not
        // cached yet. A failed search just skips the extras this round.
        let flagged_set: Option<std::collections::HashSet<u32>> =
            match session.uid_search("FLAGGED").await {
                Ok(found) => Some(found.into_iter().collect()),
                Err(_) => None,
            };
        let cached_here = cached_uids.get(&mailbox_name);
        let flagged_extras: Vec<u32> = flagged_set
            .as_ref()
            .map(|set| {
                set.iter()
                    .copied()
                    .filter(|u| cached_here.map_or(true, |c| !c.contains(u)))
                    .collect()
            })
            .unwrap_or_default();

        // Full-sync deletion reconciliation: the server's complete UID list
        // for this mailbox, so apply can drop cache rows deleted/moved
        // server-side. Only on reconciling syncs (manual Refresh/startup);
        // the IDLE fast path skips this heavier search.
        let server_uids: Option<std::collections::HashSet<u32>> = if !reconcile {
            None
        } else if exists == 0 {
            Some(std::collections::HashSet::new())
        } else {
            match session.uid_search("ALL").await {
                Ok(found) => Some(found.into_iter().collect()),
                Err(_) => None,
            }
        };

        if exists == 0 {
            return Ok(Some(FolderSyncData {
                folder: logical.to_string(),
                mailbox_name: mailbox_name.clone(),
                uid_validity,
                exists,
                headers: Vec::new(),
                flagged_uids: flagged_set.clone(),
                server_uids: server_uids.clone(),
            }));
        }

    // Fast path: SELECT's UIDNEXT already proves there is nothing new.
    // (Needed because "UID <last+1>:*" is an inverted range when last_uid is
    // the mailbox max — some servers (Gmail) normalize it and return the
    // max message again, which would refetch duplicates on every sync.)
    if last_uid > 0 {
        if let Some(uid_next) = mailbox.uid_next {
            // Reconciling syncs must NOT take this fast path: read/starred
            // changes on cached mail don't move UIDNEXT, and only the
            // window refetch below can see them.
            if (last_uid as u32) >= uid_next.saturating_sub(1)
                && flagged_extras.is_empty()
                && !reconcile
            {
                return Ok(Some(FolderSyncData {
                    folder: logical.to_string(),
                    mailbox_name: mailbox_name.clone(),
                    uid_validity,
                    exists,
                    headers: Vec::new(),
                    flagged_uids: flagged_set.clone(),
                    server_uids: server_uids.clone(),
                }));
            }
        }
    }

    let criteria = if last_uid > 0 {
        format!("UID {}:*", last_uid + 1)
    } else {
        "ALL".to_string()
    };
    let mut uids: Vec<u32> = session
        .uid_search(&criteria)
        .await
        .map_err(|e| format!("UID SEARCH failed: {e}"))?
        .into_iter()
        // Defence in depth: never trust the server's range handling — only
        // UIDs strictly newer than last_uid count as a delta.
        .filter(|u| last_uid == 0 || i64::from(*u) > last_uid)
        .collect();
    uids.sort_unstable();
    // (Reconciling syncs fall through even with no delta: the window
    // refetch below is what refreshes read/starred state on cached mail.)
    if uids.is_empty() && flagged_extras.is_empty() && !reconcile {
        return Ok(Some(FolderSyncData {
            folder: logical.to_string(),
            mailbox_name: mailbox_name.clone(),
            uid_validity,
            exists,
            headers: Vec::new(),
            flagged_uids: flagged_set.clone(),
            server_uids: server_uids.clone(),
        }));
    }

    let effective_limit = if logical == "inbox" { limit } else { limit.min(20) };
    let mut selected: Vec<u32> = if last_uid > 0 {
        uids
    } else {
        let skip = uids.len().saturating_sub(effective_limit as usize);
        uids.into_iter().skip(skip).collect()
    };
    // Merge in the not-yet-cached flagged UIDs (may be far older than the
    // recent window), then fetch by explicit comma list — a range fetch
    // would pull every message between the oldest extra and the newest.
    // On reconciling syncs also refetch the cached window's headers so
    // externally-changed read/starred state on visible mail refreshes.
    if reconcile {
        if let Some(window) = window_uids.get(&mailbox_name) {
            selected.extend(window.iter().copied());
        }
    }
    let delta_set: std::collections::HashSet<u32> = selected.iter().copied().collect();
    let extras_set: std::collections::HashSet<u32> =
        flagged_extras.iter().copied().collect();
    selected.extend(flagged_extras);
    selected.sort_unstable();
    selected.dedup();
    let uid_set = selected
        .iter()
        .map(|u| u.to_string())
        .collect::<Vec<_>>()
        .join(",");

    let stream = session
        .uid_fetch(
            &uid_set,
            "(FLAGS UID INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID)])",
        )
        .await
        .map_err(|e| format!("UID FETCH failed: {e}"))?;
    let fetched = stream
        .try_collect::<Vec<_>>()
        .await
        .map_err(|e| format!("UID FETCH stream: {e}"))?;

    let mut headers = Vec::with_capacity(fetched.len());
    for fetch in &fetched {
        let Some(uid) = fetch.uid else { continue };
        let (subject, from_name, from_addr, message_id) = match fetch.header() {
            Some(bytes) => match mail_parser::MessageParser::new().parse(bytes) {
                Some(parsed) => {
                    let sender = parsed.from().and_then(|from| from.first());
                    (
                        parsed
                            .subject()
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| "(no subject)".to_string()),
                        sender.and_then(|m| m.name()).map(|s| s.to_string()),
                        sender.and_then(|m| m.address()).map(|s| s.to_string()),
                        parsed.message_id().map(|s| s.to_string()),
                    )
                }
                None => ("(unparsable headers)".to_string(), None, None, None),
            },
            None => ("(no headers)".to_string(), None, None, None),
        };
        let flags_debug = format!("{:?}", fetch.flags().collect::<Vec<_>>());
        let internal = fetch.internal_date();
        headers.push(FetchedHeader {
            uid,
            subject,
            from_name,
            from_addr,
            message_id,
            date: internal.map(|d| d.to_rfc3339()),
            timestamp: internal.map(|d| d.timestamp()),
            unread: !flags_debug.contains("Seen"),
            flagged: flags_debug.contains("Flagged"),
            flagged_only: extras_set.contains(&uid) && !delta_set.contains(&uid),
        });
    }

        return Ok(Some(FolderSyncData {
            folder: logical.to_string(),
            mailbox_name,
            uid_validity,
            exists,
            headers,
            flagged_uids: flagged_set,
            server_uids,
        }));
    }
}

/// Network half of one account's sync across folders (see
/// `sync_one_folder_with_session`); collects every folder's data first.
#[allow(clippy::too_many_arguments)]
async fn sync_folders_with_session(
    session: &mut async_imap::Session<TlsStream>,
    account: &Account,
    last_uids: &std::collections::HashMap<String, (Option<i64>, i64)>,
    cached_uids: &std::collections::HashMap<String, std::collections::HashSet<u32>>,
    window_uids: &std::collections::HashMap<String, std::collections::HashSet<u32>>,
    only_folder: Option<&str>,
    limit: u32,
    reconcile: bool,
) -> Result<Vec<FolderSyncData>, String> {
    let mut out: Vec<FolderSyncData> = Vec::new();
    for (logical, candidates) in folder_candidates(&account.provider) {
        if let Some(only) = only_folder {
            if logical != only {
                continue;
            }
        }
        if let Some(data) = sync_one_folder_with_session(
            session,
            account,
            logical,
            &candidates,
            last_uids,
            cached_uids,
            window_uids,
            limit,
            reconcile,
        )
        .await?
        {
            out.push(data);
        }
    }
    Ok(out)
}

/// Syncs every account's INBOX delta into the local cache. Per-account
/// failures are collected in `errors` and never block other accounts.
#[tauri::command]
async fn sync_all_accounts(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    limit: Option<u32>,
    reconcile: Option<bool>,
) -> Result<SyncAllResult, String> {
    let limit = limit.unwrap_or(50).clamp(1, 200);
    // Reconciling (full UID-list comparison) runs on manual Refresh and
    // startup sync — not on background silent polls, to keep those light.
    let reconcile = reconcile.unwrap_or(false);
    let accounts = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        ensure_seed_gmail_account(&conn)?;
        list_accounts_from(&conn)?
    };

    let mut synced = Vec::new();
    let mut errors = Vec::new();

    for account in &accounts {
        let secret = match get_secret(account.id) {
            Ok(s) => s,
            Err(e) => {
                errors.push(AccountFetchError::new(account, e));
                continue;
            }
        };

        let (last_uids, cached_uids, window_uids) = {
            let conn = db.conn.lock().map_err(|e| e.to_string())?;
            match (
                get_all_mailbox_states(&conn, account.id),
                get_all_cached_uids(&conn, account.id),
                get_window_uids(&conn, account.id),
            ) {
                (Ok(states), Ok(uids), Ok(window)) => (states, uids, window),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                    errors.push(AccountFetchError::new(account, e));
                    continue;
                }
            }
        };

        // Per-account timeout: a stalled connection must not hang the whole
        // sync (and the UI's Refresh) forever. After sleep or a network
        // change the first connection can be dead; retry once with a fresh
        // one before surfacing the error.
        let mut attempt = 0;
        let timeout_result = loop {
            let sync_future = async {
                let mut session = account_imap_session(account, &secret).await?;
                let folders = sync_folders_with_session(
                    &mut session,
                    account,
                    &last_uids,
                    &cached_uids,
                    &window_uids,
                    None,
                    limit,
                    reconcile,
                )
                .await;
                let _ = session.logout().await;
                folders
            };
            match tokio::time::timeout(Duration::from_secs(45), sync_future).await {
                Ok(result) => break result,
                Err(_) if attempt == 0 => {
                    attempt += 1;
                    eprintln!(
                        "[sync] account {} timed out; retrying with a fresh connection",
                        account.id
                    );
                }
                Err(_) => {
                    break Err(
                        "Sync timed out after 45 seconds (connection stalled).".to_string(),
                    )
                }
            }
        };
        match timeout_result {
            Ok(folder_datas) => {
                let fetched_total: usize = count_new_headers(&folder_datas, &cached_uids);
                let mut inbox_last = last_uids
                    .get("INBOX")
                    .map(|(_, l)| *l)
                    .unwrap_or(0);
                let mut apply_error: Option<String> = None;
                {
                    let conn = db.conn.lock().map_err(|e| e.to_string())?;
                    for data in &folder_datas {
                        match apply_sync_to_cache(
                            &conn,
                            account,
                            &data.mailbox_name,
                            &data.folder,
                            data.uid_validity,
                            data.exists,
                            &data.headers,
                            data.flagged_uids.as_ref(),
                            data.server_uids.as_ref(),
                        ) {
                            Ok((_, new_last)) => {
                                if data.folder == "inbox" {
                                    inbox_last = new_last;
                                }
                            }
                            Err(e) => {
                                apply_error = Some(e);
                                break;
                            }
                        }
                    }
                } // drop the DB lock before the notification query re-locks
                match apply_error {
                    Some(e) => errors.push(AccountFetchError::new(account, e)),
                    None => {
                        synced.push(AccountSyncStatus {
                            account_id: account.id,
                            email: account.email.clone(),
                            fetched: fetched_total,
                            last_uid: inbox_last,
                        });
                        maybe_notify_new_mail(&app, account, None).await;
                    }
                }
            }
            Err(e) => errors.push(AccountFetchError::new(account, e)),
        }
    }

    refresh_badge_from_cache(&app);
    Ok(SyncAllResult { synced, errors })
}

// --- Phase 4: read (body on demand), attachments, mark read, SMTP send ------

/// Progressive manual refresh: syncs account-by-account (the preferred
/// account first) and folder-by-folder, applying each folder to the cache
/// and emitting `sync-progress` as it goes — so the view the user is
/// looking at updates within seconds while the rest follows behind,
/// instead of one long all-or-nothing wait.
#[tauri::command]
async fn refresh_all_progressively(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    preferred_account_id: Option<i64>,
    reconcile: Option<bool>,
) -> Result<SyncAllResult, String> {
    use tauri::Emitter as _;
    let reconcile = reconcile.unwrap_or(true);
    let mut accounts = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        ensure_seed_gmail_account(&conn)?;
        list_accounts_from(&conn)?
    };
    if let Some(pid) = preferred_account_id {
        accounts.sort_by_key(|a| if a.id == pid { 0 } else { 1 });
    }

    let mut synced = Vec::new();
    let mut errors = Vec::new();

    for account in &accounts {
        let secret = match get_secret(account.id) {
            Ok(s) => s,
            Err(e) => {
                errors.push(AccountFetchError::new(account, e));
                continue;
            }
        };
        let (last_uids, cached_uids, window_uids) = {
            let conn = db.conn.lock().map_err(|e| e.to_string())?;
            match (
                get_all_mailbox_states(&conn, account.id),
                get_all_cached_uids(&conn, account.id),
                get_window_uids(&conn, account.id),
            ) {
                (Ok(s), Ok(u), Ok(w)) => (s, u, w),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => {
                    errors.push(AccountFetchError::new(account, e));
                    continue;
                }
            }
        };

        let db_ref = &db;
        let app_ref = &app;
        let mut attempt = 0;
        let timeout_result = loop {
            let work = async {
                let mut session = account_imap_session(account, &secret).await?;
                let mut fetched_total = 0usize;
                let mut inbox_last = last_uids.get("INBOX").map(|(_, l)| *l).unwrap_or(0);
                for (logical, candidates) in folder_candidates(&account.provider) {
                    let data = sync_one_folder_with_session(
                        &mut session,
                        account,
                        logical,
                        &candidates,
                        &last_uids,
                        &cached_uids,
                        &window_uids,
                        50,
                        reconcile,
                    )
                    .await?;
                    if let Some(data) = data {
                        let fetched = count_new_headers(
                            std::slice::from_ref(&data),
                            &cached_uids,
                        );
                        let new_last = {
                            let conn = db_ref.conn.lock().map_err(|e| e.to_string())?;
                            apply_sync_to_cache(
                                &conn,
                                account,
                                &data.mailbox_name,
                                &data.folder,
                                data.uid_validity,
                                data.exists,
                                &data.headers,
                                data.flagged_uids.as_ref(),
                                data.server_uids.as_ref(),
                            )?
                            .1
                        };
                        if data.folder == "inbox" {
                            inbox_last = new_last;
                        }
                        fetched_total += fetched;
                        eprintln!(
                            "[refresh] account {} folder {} fetched {fetched}",
                            account.id, data.folder
                        );
                        let _ = app_ref.emit(
                            "sync-progress",
                            serde_json::json!({
                                "accountId": account.id,
                                "email": account.email,
                                "folder": data.folder,
                                "fetched": fetched,
                            }),
                        );
                    }
                }
                let _ = session.logout().await;
                Ok::<(usize, i64), String>((fetched_total, inbox_last))
            };
            match tokio::time::timeout(Duration::from_secs(45), work).await {
                Ok(result) => break result,
                Err(_) if attempt == 0 => {
                    attempt += 1;
                    eprintln!(
                        "[refresh] account {} timed out; retrying with a fresh connection",
                        account.id
                    );
                }
                Err(_) => {
                    break Err(
                        "Sync timed out after 45 seconds (connection stalled).".to_string(),
                    )
                }
            }
        };

        match timeout_result {
            Ok((fetched, last)) => {
                synced.push(AccountSyncStatus {
                    account_id: account.id,
                    email: account.email.clone(),
                    fetched,
                    last_uid: last,
                });
                // Startup and manual refresh notify too — the cursor makes
                // the toast independent of which sync path cached the mail.
                maybe_notify_new_mail(&app, account, None).await;
            }
            Err(e) => errors.push(AccountFetchError::new(account, e)),
        }
    }

    refresh_badge_from_cache(&app);
    Ok(SyncAllResult { synced, errors })
}

/// Fast path for IDLE pushes: sync only one account's INBOX delta (instead
/// of every account × every folder), so new mail lands in seconds. Returns
/// the number of headers fetched.
#[tauri::command]
async fn sync_account_inbox(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    account_id: i64,
    limit: Option<u32>,
) -> Result<usize, String> {
    let account = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            &format!("{ACCOUNT_SELECT} WHERE id = ?1"),
            rusqlite::params![account_id],
            account_from_row,
        )
        .map_err(|e| format!("account not found: {e}"))?
    };
    let secret = get_secret(account.id)?;
    let (last_uids, cached_uids) = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        (
            get_all_mailbox_states(&conn, account.id)?,
            get_all_cached_uids(&conn, account.id)?,
        )
    };
    let window_uids: std::collections::HashMap<String, std::collections::HashSet<u32>> =
        std::collections::HashMap::new();
    let limit = limit.unwrap_or(50);
    let mut attempt = 0;
    let folder_datas = loop {
        let sync_future = async {
            let mut session = account_imap_session(&account, &secret).await?;
            let folders = sync_folders_with_session(
                &mut session,
                &account,
                &last_uids,
                &cached_uids,
                &window_uids,
                Some("inbox"),
                limit,
                false,
            )
            .await;
            let _ = session.logout().await;
            folders
        };
        match tokio::time::timeout(Duration::from_secs(45), sync_future).await {
            Ok(Ok(datas)) => break datas,
            Ok(Err(e)) => return Err(e),
            Err(_) if attempt == 0 => {
                attempt += 1;
                eprintln!(
                    "[sync] inbox for account {} timed out; retrying with a fresh connection",
                    account.id
                );
            }
            Err(_) => return Err("Inbox sync timed out after 45 seconds.".to_string()),
        }
    };
    let fetched_total: usize = count_new_headers(&folder_datas, &cached_uids);
    {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        for data in &folder_datas {
            apply_sync_to_cache(
                &conn,
                &account,
                &data.mailbox_name,
                &data.folder,
                data.uid_validity,
                data.exists,
                &data.headers,
                data.flagged_uids.as_ref(),
                data.server_uids.as_ref(),
            )?;
        }
    } // drop the DB lock before refreshing the badge (it re-locks)
    maybe_notify_new_mail(&app, &account, None).await;
    refresh_badge_from_cache(&app);
    Ok(fetched_total)
}

#[derive(Debug, Clone)]
struct CachedMessage {
    id: i64,
    account_id: i64,
    mailbox_name: String,
    folder: String,
    uid: i64,
    subject: String,
    from_name: Option<String>,
    from_addr: Option<String>,
    to_addrs: Option<String>,
    date: Option<String>,
    timestamp: Option<i64>,
    message_id_header: Option<String>,
    body_text: Option<String>,
    body_html: Option<String>,
    snippet: Option<String>,
    is_read: bool,
    has_attachments: bool,
    flagged: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AttachmentInfo {
    index: usize,
    filename: String,
    size: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MessageDetail {
    id: i64,
    account_id: i64,
    provider: String,
    email: String,
    color: String,
    uid: Option<u32>,
    subject: String,
    from_name: Option<String>,
    from_addr: Option<String>,
    to_addrs: Option<String>,
    date: Option<String>,
    timestamp: Option<i64>,
    is_read: bool,
    flagged: bool,
    folder: String,
    message_id_header: Option<String>,
    body_text: Option<String>,
    body_html: Option<String>,
    snippet: Option<String>,
    attachments: Vec<AttachmentInfo>,
}

struct ParsedAttachment {
    filename: String,
    mime: String,
    bytes: Vec<u8>,
}

struct ParsedFull {
    body_text: Option<String>,
    body_html: Option<String>,
    snippet: Option<String>,
    attachments: Vec<ParsedAttachment>,
}

fn make_snippet(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= 160 {
        joined
    } else {
        let mut s: String = joined.chars().take(160).collect();
        s.push('…');
        s
    }
}

fn parse_full_message(raw: &[u8]) -> Result<ParsedFull, String> {
    use base64::Engine as _;

    let parsed = mail_parser::MessageParser::new()
        .parse(raw)
        .ok_or_else(|| "could not parse message".to_string())?;
    let body_text = parsed.body_text(0).map(|c| c.into_owned());
    let mut body_html = parsed.body_html(0).map(|c| c.into_owned());
    let snippet = body_text.as_deref().map(make_snippet);

    // Inline images (cid: references in HTML) are part of the message body,
    // not downloadable files: resolve them to data URIs so the HTML renders
    // completely, and exclude them from the attachments list.
    if let Some(html) = body_html.as_mut() {
        for part in parsed.attachments() {
            if !part.is_inline() {
                continue;
            }
            let Some(cid) = part.content_id() else {
                continue;
            };
            let mime = if part.is_content_type("image", "png") {
                "image/png"
            } else if part.is_content_type("image", "jpeg") {
                "image/jpeg"
            } else if part.is_content_type("image", "gif") {
                "image/gif"
            } else if part.is_content_type("image", "webp") {
                "image/webp"
            } else if part.is_content_type("image", "svg+xml") {
                "image/svg+xml"
            } else if part.is_content_type("image", "bmp") {
                "image/bmp"
            } else {
                "application/octet-stream"
            };
            let data_uri = format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(part.decoded().as_ref())
            );
            *html = html.replace(&format!("cid:{cid}"), &data_uri);
        }
    }

    let attachments = parsed
        .attachments()
        .filter(|p| !p.is_inline())
        .map(|p| ParsedAttachment {
            filename: p
                .attachment_name()
                .unwrap_or("attachment")
                .to_string(),
            mime: p
                .content_type()
                .map(|ct| match ct.subtype() {
                    Some(subtype) => format!("{}/{}", ct.ctype(), subtype),
                    None => ct.ctype().to_string(),
                })
                .unwrap_or_else(|| "application/octet-stream".to_string()),
            bytes: p.decoded().into_owned(),
        })
        .collect();
    Ok(ParsedFull {
        body_text,
        body_html,
        snippet,
        attachments,
    })
}

fn load_account_by_id(db: &DbState, account_id: i64) -> Result<Account, String> {
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    conn.query_row(
        &format!("{ACCOUNT_SELECT} WHERE id = ?1"),
        rusqlite::params![account_id],
        account_from_row,
    )
    .map_err(|e| format!("account not found: {e}"))
}

fn load_message_and_account(
    db: &DbState,
    message_id: i64,
) -> Result<(Account, CachedMessage), String> {
    use rusqlite::OptionalExtension;
    let (msg, account_id) = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        let row = conn
            .query_row(
                "SELECT m.id, m.account_id, mb.name, m.uid, m.subject, m.from_name, \
                 m.from_addr, m.to_addrs, m.date, m.timestamp, m.message_id_header, \
                 m.body_text, m.body_html, m.snippet, m.is_read, m.has_attachments, mb.folder, m.is_flagged \
                 FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id WHERE m.id = ?1",
                rusqlite::params![message_id],
                |r| {
                    Ok(CachedMessage {
                        id: r.get(0)?,
                        account_id: r.get(1)?,
                        mailbox_name: r.get(2)?,
                        uid: r.get(3)?,
                        subject: r.get(4)?,
                        from_name: r.get(5)?,
                        from_addr: r.get(6)?,
                        to_addrs: r.get(7)?,
                        date: r.get(8)?,
                        timestamp: r.get(9)?,
                        message_id_header: r.get(10)?,
                        body_text: r.get(11)?,
                        body_html: r.get(12)?,
                        snippet: r.get(13)?,
                        is_read: r.get::<_, i64>(14)? != 0,
                        has_attachments: r.get::<_, i64>(15)? != 0,
                        folder: r.get(16)?,
                        flagged: r.get::<_, i64>(17)? != 0,
                    })
                },
            )
            .optional()
            .map_err(|e| format!("query message: {e}"))?
            .ok_or_else(|| "message not found in cache (sync first)".to_string())?;
        let account_id = row.account_id;
        (row, account_id)
    };
    let account = load_account_by_id(db, account_id)?;
    Ok((account, msg))
}

/// Fetches the full RFC822 body for one UID; optionally marks it \Seen on the
/// server (best-effort). Returns (raw bytes, marked_read).
async fn fetch_raw_message(
    account: &Account,
    secret: &str,
    mailbox_name: &str,
    uid: i64,
    mark_read: bool,
) -> Result<(Vec<u8>, bool), String> {
    let mut session = account_imap_session(account, secret).await?;
    session
        .select(mailbox_name)
        .await
        .map_err(|e| format!("SELECT {mailbox_name} failed: {e}"))?;

    let stream = session
        .uid_fetch(uid.to_string(), "(FLAGS BODY.PEEK[])")
        .await
        .map_err(|e| format!("UID FETCH body failed: {e}"))?;
    let fetched: Vec<_> = stream
        .try_collect()
        .await
        .map_err(|e| format!("UID FETCH body stream: {e}"))?;
    let first = fetched
        .first()
        .ok_or_else(|| "message no longer exists on the server".to_string())?;
    let raw = first
        .body()
        .ok_or_else(|| "server returned no message body".to_string())?
        .to_vec();

    let mut marked = false;
    if mark_read {
        if let Ok(s) = session.uid_store(uid.to_string(), "+FLAGS.SILENT (\\Seen)").await {
            let _ = s.try_collect::<Vec<_>>().await;
            marked = true;
        }
    }

    let _ = session.logout().await;
    Ok((raw, marked))
}

/// Sets \Seen on the server for one cached message (best-effort helper for
/// the cached-body open path — hover-prefetch caches bodies WITHOUT
/// marking read, so an actual open must catch up here).
async fn mark_seen_on_server(
    account: &Account,
    secret: &str,
    msg: &CachedMessage,
) -> Result<(), String> {
    let mut session = account_imap_session(account, secret).await?;
    session
        .select(&msg.mailbox_name)
        .await
        .map_err(|e| format!("SELECT {} failed: {e}", msg.mailbox_name))?;
    let stream = session
        .uid_store(msg.uid.to_string(), "+FLAGS.SILENT (\\Seen)")
        .await
        .map_err(|e| format!("UID STORE failed: {e}"))?;
    let _ = stream
        .try_collect::<Vec<_>>()
        .await
        .map_err(|e| format!("UID STORE stream: {e}"))?;
    let _ = session.logout().await;
    Ok(())
}

fn build_detail(
    account: &Account,
    msg: &CachedMessage,
    body_text: Option<String>,
    body_html: Option<String>,
    snippet: Option<String>,
    is_read: bool,
    attachments: Vec<AttachmentInfo>,
) -> MessageDetail {
    MessageDetail {
        id: msg.id,
        account_id: account.id,
        provider: account.provider.clone(),
        email: account.email.clone(),
        color: account.color.clone(),
        uid: u32::try_from(msg.uid).ok(),
        subject: msg.subject.clone(),
        from_name: msg.from_name.clone(),
        from_addr: msg.from_addr.clone(),
        to_addrs: msg.to_addrs.clone(),
        date: msg.date.clone(),
        timestamp: msg.timestamp,
        is_read,
        flagged: msg.flagged,
        folder: msg.folder.clone(),
        message_id_header: msg.message_id_header.clone(),
        body_text,
        body_html,
        snippet,
        attachments,
    }
}

/// Opens a message: returns the cached body when available (and no
/// attachments to list), otherwise fetches BODY.PEEK[] from the server and
/// caches text/html/snippet. With `mark_read` the message is also marked
/// read on the server (normal open); hover-prefetch passes false so merely
/// hovering a row never changes read state.
async fn fetch_detail_inner(
    app: &tauri::AppHandle,
    message_id: i64,
    mark_read: bool,
) -> Result<MessageDetail, String> {
    use tauri::Manager as _;
    let db = app.state::<DbState>();
    let (account, msg) = load_message_and_account(&db, message_id)?;

    if (msg.body_text.is_some() || msg.body_html.is_some()) && !msg.has_attachments {
        // Cached body — but hover-prefetch caches bodies WITHOUT reading, so
        // an actual open must still mark it read. Do that in the BACKGROUND
        // (optimistic now_read): awaiting the server round-trip here would
        // defeat the instant open the cache exists for.
        let mut now_read = msg.is_read;
        if mark_read && !msg.is_read {
            now_read = true;
            if let Ok(secret) = get_secret(account.id) {
                let app2 = app.clone();
                let account2 = account.clone();
                let msg2 = msg.clone();
                tokio::spawn(async move {
                    if mark_seen_on_server(&account2, &secret, &msg2).await.is_ok() {
                        if let Ok(conn) = app2.state::<DbState>().conn.lock() {
                            let _ = conn.execute(
                                "UPDATE messages SET is_read = 1 WHERE id = ?1",
                                rusqlite::params![msg2.id],
                            );
                        }
                        use tauri::Emitter as _;
                        let _ = app2.emit("read-changed", account2.id);
                    }
                });
            }
        }
        return Ok(build_detail(
            &account,
            &msg,
            msg.body_text.clone(),
            msg.body_html.clone(),
            msg.snippet.clone(),
            now_read,
            Vec::new(),
        ));
    }

    let secret = get_secret(account.id)?;
    let (raw, marked) =
        fetch_raw_message(&account, &secret, &msg.mailbox_name, msg.uid, mark_read).await?;
    let parsed = parse_full_message(&raw)?;
    let has_attachments = !parsed.attachments.is_empty();

    {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE messages SET body_text = ?1, body_html = ?2, snippet = ?3, \
             has_attachments = ?4, is_read = CASE WHEN ?5 THEN 1 ELSE is_read END WHERE id = ?6",
            rusqlite::params![
                parsed.body_text,
                parsed.body_html,
                parsed.snippet,
                has_attachments as i64,
                marked as i64,
                msg.id,
            ],
        )
        .map_err(|e| format!("caching message body: {e}"))?;
    }

    let attachments = parsed
        .attachments
        .iter()
        .enumerate()
        .map(|(index, a)| AttachmentInfo {
            index,
            filename: a.filename.clone(),
            size: a.bytes.len(),
        })
        .collect();
    Ok(build_detail(
        &account,
        &msg,
        parsed.body_text,
        parsed.body_html,
        parsed.snippet,
        msg.is_read || marked,
        attachments,
    ))
}

#[tauri::command]
async fn fetch_message_detail(
    app: tauri::AppHandle,
    message_id: i64,
) -> Result<MessageDetail, String> {
    fetch_detail_inner(&app, message_id, true).await
}

/// Hover-prefetch: fetch + cache the body WITHOUT marking read, so the
/// subsequent click opens instantly from cache.
#[tauri::command]
async fn prefetch_message_detail(
    app: tauri::AppHandle,
    message_id: i64,
) -> Result<MessageDetail, String> {
    fetch_detail_inner(&app, message_id, false).await
}

/// Sets the \Seen flag on the server and in the local cache.
#[tauri::command]
async fn set_message_read(
    db: tauri::State<'_, DbState>,
    message_id: i64,
    is_read: bool,
) -> Result<(), String> {
    let (account, msg) = load_message_and_account(&db, message_id)?;
    let secret = get_secret(account.id)?;
    let mut session = account_imap_session(&account, &secret).await?;
    session
        .select(&msg.mailbox_name)
        .await
        .map_err(|e| format!("SELECT {} failed: {e}", msg.mailbox_name))?;
    let query = if is_read {
        "+FLAGS.SILENT (\\Seen)"
    } else {
        "-FLAGS.SILENT (\\Seen)"
    };
    let stream = session
        .uid_store(msg.uid.to_string(), query)
        .await
        .map_err(|e| format!("UID STORE failed: {e}"))?;
    let _ = stream
        .try_collect::<Vec<_>>()
        .await
        .map_err(|e| format!("UID STORE stream: {e}"))?;
    let _ = session.logout().await;

    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE messages SET is_read = ?1 WHERE id = ?2",
        rusqlite::params![is_read as i64, msg.id],
    )
    .map_err(|e| format!("updating cached read flag: {e}"))?;
    Ok(())
}

/// Sets the \Flagged flag (star) on the server and in the local cache.
#[tauri::command]
async fn set_message_flagged(
    db: tauri::State<'_, DbState>,
    message_id: i64,
    is_flagged: bool,
) -> Result<(), String> {
    let (account, msg) = load_message_and_account(&db, message_id)?;
    let secret = get_secret(account.id)?;
    let mut session = account_imap_session(&account, &secret).await?;
    session
        .select(&msg.mailbox_name)
        .await
        .map_err(|e| format!("SELECT {} failed: {e}", msg.mailbox_name))?;
    let query = if is_flagged {
        "+FLAGS.SILENT (\\Flagged)"
    } else {
        "-FLAGS.SILENT (\\Flagged)"
    };
    let stream = session
        .uid_store(msg.uid.to_string(), query)
        .await
        .map_err(|e| format!("UID STORE failed: {e}"))?;
    let _ = stream
        .try_collect::<Vec<_>>()
        .await
        .map_err(|e| format!("UID STORE stream: {e}"))?;
    let _ = session.logout().await;

    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE messages SET is_flagged = ?1 WHERE id = ?2",
        rusqlite::params![is_flagged as i64, msg.id],
    )
    .map_err(|e| format!("updating cached starred flag: {e}"))?;
    Ok(())
}

// --- Phase 5: live updates via IMAP IDLE (polling fallback) ------------------
//
// One watcher task per account holds an INBOX IDLE session. Any server push
// (new mail, expunge, flag change) emits "mail-changed" and the UI silently
// re-syncs the delta. The IDLE cycle is capped (~25 min, inside the crate's
// 29-min guidance and well inside Gmail's ~1h OAuth-session life — D17):
// afterwards the session logs out and reconnects with a fresh token, so
// routine session/token expiry is the normal path, not an error. Servers
// without the IDLE capability fall back to a 60-second NOOP poll that emits
// the same event.

/// Counts headers that are genuinely new (UID not in the pre-sync cache) —
/// reconciling syncs also refetch the window, and those must not inflate
/// "N new messages" status/notifications.
fn count_new_headers(
    datas: &[FolderSyncData],
    cached_uids: &std::collections::HashMap<String, std::collections::HashSet<u32>>,
) -> usize {
    datas
        .iter()
        .map(|d| {
            d.headers
                .iter()
                .filter(|h| {
                    !cached_uids
                        .get(&d.mailbox_name)
                        .map_or(false, |s| s.contains(&h.uid))
                })
                .count()
        })
        .sum()
}

/// INBOX delta sync on an already-authenticated session (the IDLE watcher
/// reuses its session instead of doing a fresh login + token refresh,
/// which is where most of the push-to-visible latency otherwise goes).
async fn sync_inbox_with_session(
    app: &tauri::AppHandle,
    account: &Account,
    session: &mut async_imap::Session<TlsStream>,
    reconcile: bool,
) -> Result<usize, String> {
    use tauri::Manager as _;
    let db = app.state::<DbState>();
    let (last_uids, cached_uids, window_uids) = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        (
            get_all_mailbox_states(&conn, account.id)?,
            get_all_cached_uids(&conn, account.id)?,
            if reconcile {
                get_window_uids(&conn, account.id)?
            } else {
                std::collections::HashMap::new()
            },
        )
    };
    let datas = sync_folders_with_session(
        session,
        account,
        &last_uids,
        &cached_uids,
        &window_uids,
        Some("inbox"),
        50,
        reconcile,
    )
    .await?;
    // Headers this sync fetched (for the log). Notifications are decided by
    // the per-account cursor in `maybe_notify_new_mail`, not by this count.
    let fetched: usize = datas
        .iter()
        .map(|d| {
            d.headers
                .iter()
                .filter(|h| {
                    !cached_uids
                        .get(&d.mailbox_name)
                        .map_or(false, |s| s.contains(&h.uid))
                })
                .count()
        })
        .sum();
    eprintln!(
        "[idle] account {} sync snapshot cached_inbox={} fetched_new={}",
        account.id,
        cached_uids.get("INBOX").map_or(0, |s| s.len()),
        fetched
    );
    {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        for data in &datas {
            apply_sync_to_cache(
                &conn,
                account,
                &data.mailbox_name,
                &data.folder,
                data.uid_validity,
                data.exists,
                &data.headers,
                data.flagged_uids.as_ref(),
                data.server_uids.as_ref(),
            )?;
        }
    } // drop the DB lock before the notification query re-locks
    maybe_notify_new_mail(app, account, Some(session)).await;
    Ok(fetched)
}

/// Heuristic OTP/code extractor for mail bodies: finds digit sequences
/// (4–8 digits, optionally space/dash-grouped) near keywords like
/// code/OTP/verification, rejecting dates, amounts and long numbers.
/// Returns the normalized code (separators stripped).
fn extract_otp_code(text: &str) -> Option<String> {
    const KEYWORDS: &[&str] = &[
        "code", "otp", "verification", "verify", "pin", "passcode", "password",
        "one-time", "one time", "expir", "login", "confirm", "authentication",
        "security", "digit", "token",
    ];
    let bytes = text.as_bytes();
    let mut best: Option<(i32, String)> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // Maximal run: digits, optionally single-space/dash separated groups.
        let start = i;
        let mut end = i;
        while end < bytes.len() {
            let b = bytes[end];
            if b.is_ascii_digit() {
                end += 1;
            } else if (b == b' ' || b == b'-')
                && end + 1 < bytes.len()
                && bytes[end + 1].is_ascii_digit()
                && end > start
            {
                end += 1;
            } else {
                break;
            }
        }
        let raw = &text[start..end];
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        i = end;
        if digits.len() < 4 || digits.len() > 8 {
            continue;
        }
        // Reject dates (slash-adjacent) and decimals (digit '.' digit).
        let before = text[..start].chars().last();
        let after = text[end..].chars().next();
        if before == Some('/') || after == Some('/') {
            continue;
        }
        if after == Some('.')
            && text[end + 1..].chars().next().map_or(false, |c| c.is_ascii_digit())
        {
            continue;
        }
        if matches!(before, Some('$' | '€' | '₹' | '£')) {
            continue;
        }
        let ctx_before = &text[start.saturating_sub(48)..start];
        let ctx_after = &text[end..(end + 48).min(text.len())];
        let lower_before = ctx_before.to_lowercase();
        let lower_after = ctx_after.to_lowercase();
        let kw = |ctx: &str| KEYWORDS.iter().any(|k| ctx.contains(k));
        let mut score = 0;
        if kw(&lower_before) {
            score += 3;
        }
        if kw(&lower_after) {
            score += 2;
        }
        if digits.len() == 6 {
            score += 1;
        } else if digits.len() == 4 {
            // Bare 4-digit years (1900–2099) are far more likely dates than
            // codes unless a keyword sits right before them.
            if let Ok(year) = digits.parse::<i32>() {
                if (1900..=2099).contains(&year) && !kw(&lower_before) {
                    continue;
                }
            }
        }
        if score >= 2 && best.as_ref().map_or(true, |(bs, _)| score > *bs) {
            best = Some((score, digits));
        }
    }
    best.map(|(_, code)| code)
}

/// What to show in a desktop toast for mail that arrived since the last one.
struct NewMailNotice {
    newest_id: i64,
    newest_uid: i64,
    sender: String,
    subject: String,
    count: usize,
}

/// Advances the per-account INBOX notification cursor and reports the mail
/// it covered. The cursor lives in `meta` as `<uid_validity>:<last_uid>` so a
/// restart neither re-notifies old mail nor misses mail that arrived while the
/// app was closed. The first call for an account — or a UIDVALIDITY reset —
/// only establishes a baseline, so existing unread mail never floods the user.
fn take_new_mail_notice(
    conn: &rusqlite::Connection,
    account_id: i64,
) -> Result<Option<NewMailNotice>, String> {
    use rusqlite::OptionalExtension as _;

    let row = conn
        .query_row(
            "SELECT mb.id, mb.uid_validity, \
             COALESCE((SELECT MAX(uid) FROM messages WHERE mailbox_id = mb.id), 0) \
             FROM mailboxes mb WHERE mb.account_id = ?1 AND mb.folder = 'inbox' \
             ORDER BY mb.id LIMIT 1",
            rusqlite::params![account_id],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()
        .map_err(|e| format!("query inbox notification source: {e}"))?;
    let Some((mailbox_id, uid_validity, max_uid)) = row else {
        return Ok(None);
    };
    let validity = uid_validity.unwrap_or(0);
    let key = format!("notify_cursor:{account_id}");
    let stored = conn
        .query_row(
            "SELECT value FROM meta WHERE key = ?1",
            rusqlite::params![&key],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(|e| format!("query notification cursor: {e}"))?;
    let parsed = stored.as_deref().and_then(|value| {
        let (validity, uid) = value.split_once(':')?;
        Some((validity.parse::<i64>().ok()?, uid.parse::<i64>().ok()?))
    });
    let save = |last_uid: i64| -> Result<(), String> {
        conn.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![&key, format!("{validity}:{last_uid}")],
        )
        .map_err(|e| format!("save notification cursor: {e}"))?;
        Ok(())
    };
    let Some((stored_validity, last_uid)) = parsed else {
        save(max_uid)?;
        return Ok(None);
    };
    // UIDVALIDITY reset (mailbox rebuilt) or a shrunken cache: rebaseline
    // rather than trying to compare unrelated UID sequences.
    if stored_validity != validity || last_uid > max_uid {
        save(max_uid)?;
        return Ok(None);
    }
    if max_uid <= last_uid {
        return Ok(None);
    }

    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE mailbox_id = ?1 AND uid > ?2 \
             AND is_read = 0",
            rusqlite::params![mailbox_id, last_uid],
            |r| r.get(0),
        )
        .map_err(|e| format!("count new inbox mail: {e}"))?;
    let newest = conn
        .query_row(
            "SELECT id, uid, \
             COALESCE(NULLIF(from_name, ''), NULLIF(from_addr, ''), 'Unknown sender'), \
             COALESCE(NULLIF(subject, ''), '(no subject)') \
             FROM messages WHERE mailbox_id = ?1 AND uid > ?2 AND is_read = 0 \
             ORDER BY uid DESC LIMIT 1",
            rusqlite::params![mailbox_id, last_uid],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()
        .map_err(|e| format!("query newest new mail: {e}"))?;
    save(max_uid)?;
    let Some((newest_id, newest_uid, sender, subject)) = newest else {
        return Ok(None);
    };
    Ok(Some(NewMailNotice {
        newest_id,
        newest_uid,
        sender,
        subject,
        count: count.max(0) as usize,
    }))
}

/// Desktop toast for newly synced INBOX mail. Cursor-based, so it is
/// irrelevant which sync path (IDLE watcher, manual refresh, startup sync or
/// the frontend's 2-minute safety poll) wrote the messages to the cache
/// first. The cursor still advances while the window is focused so a toast
/// never pops up later for mail the user already saw in the list.
async fn maybe_notify_new_mail(
    app: &tauri::AppHandle,
    account: &Account,
    session: Option<&mut async_imap::Session<TlsStream>>,
) {
    use tauri::Manager as _;
    #[cfg(not(windows))]
    use tauri_plugin_notification::NotificationExt as _;

    let notice = {
        // Serialize check+advance so two concurrent syncs cannot both show a
        // toast for the same new mail.
        let notify_state = app.state::<NotifyState>();
        let _guard = notify_state.lock.lock().await;
        let db = app.state::<DbState>();
        let conn = match db.conn.lock() {
            Ok(conn) => conn,
            Err(_) => return,
        };
        match take_new_mail_notice(&conn, account.id) {
            Ok(notice) => notice,
            Err(e) => {
                eprintln!("[notify] account {} cursor error: {e}", account.id);
                return;
            }
        }
    };
    let Some(notice) = notice else {
        return;
    };

    let focused = app
        .get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    eprintln!(
        "[notify] account {} new={} focused={}",
        account.id, notice.count, focused
    );
    if focused {
        return;
    }

    // OTP detection: subject first, then the fetched body (best-effort on the
    // watcher session; paths without a session only use the subject).
    let mut otp_code = extract_otp_code(&notice.subject);
    if otp_code.is_none() {
        if let Some(session) = session {
            let _ = session.select("INBOX").await;
            if let Ok(stream) = session
                .uid_fetch(notice.newest_uid.to_string(), "(BODY.PEEK[])")
                .await
            {
                if let Ok(fetches) = stream.try_collect::<Vec<_>>().await {
                    if let Some(bytes) = fetches.first().and_then(|f| f.body()) {
                        if let Ok(parsed) = parse_full_message(bytes) {
                            if let Some(body) = &parsed.body_text {
                                otp_code = extract_otp_code(body);
                            }
                        }
                    }
                }
            }
        }
    }

    let (title, body) = if notice.count == 1 {
        (
            format!("New mail from {}", notice.sender),
            notice.subject.clone(),
        )
    } else {
        (
            format!("{} new messages", notice.count),
            format!("Latest from {}: {}", notice.sender, notice.subject),
        )
    };

    #[cfg(windows)]
    {
        if let Err(e) = show_windows_toast(&title, &body, notice.newest_id, otp_code.as_deref()) {
            eprintln!("[notify] account {} toast failed: {e}", account.id);
        }
    }
    #[cfg(not(windows))]
    {
        let notification = app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .extra("messageId", notice.newest_id)
            .sound(notification_sound());
        let notification = match otp_code {
            Some(code) => notification.action_type_id("otp").extra("code", code),
            None => notification,
        };
        if let Err(e) = notification.show() {
            eprintln!("[notify] account {} toast failed: {e}", account.id);
        }
    }
}

/// Sound name for the plugin path (Windows uses its own toast builder).
#[cfg(not(windows))]
fn notification_sound() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Glass"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "message-new-email"
    }
}

#[cfg(windows)]
static TOAST_ICON_PATH: std::sync::OnceLock<String> = std::sync::OnceLock::new();

#[cfg(windows)]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(windows)]
fn toast_file_uri(path: &str) -> String {
    let path = path.replace('\\', "/");
    let mut out = String::from("file:///");
    for byte in path.trim_start_matches('/').bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/'
            | b':' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(windows)]
fn windows_toast_xml(
    title: &str,
    body: &str,
    message_id: i64,
    otp_code: Option<&str>,
) -> String {
    let icon = TOAST_ICON_PATH
        .get()
        .map(|path| {
            format!(
                r#"<image placement="appLogoOverride" hint-crop="circle" src="{}"/>"#,
                xml_escape(&toast_file_uri(path))
            )
        })
        .unwrap_or_default();
    let actions = otp_code
        .map(|code| {
            format!(
                r#"<actions><action content="Copy code" arguments="onemail://copy-code?code={}" activationType="protocol"/></actions>"#,
                xml_escape(code)
            )
        })
        .unwrap_or_default();
    format!(
        r#"<toast launch="onemail://open?messageId={message_id}" activationType="protocol"><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text>{icon}</binding></visual><audio src="ms-winsoundevent:Notification.Mail"/>{actions}</toast>"#,
        xml_escape(title),
        xml_escape(body)
    )
}

/// Shows a Windows toast with a `launch` URI. Unlike the plugin's toast
/// (which only reports clicks while the banner is on screen), protocol
/// activation also works for a toast clicked later in the Action Center:
/// Windows starts the registered `onemail:` handler, the single-instance
/// plugin forwards its argv to this process, and `handle_activation` opens
/// the message.
#[cfg(windows)]
fn show_windows_toast(
    title: &str,
    body: &str,
    message_id: i64,
    otp_code: Option<&str>,
) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    let xml = windows_toast_xml(title, body, message_id, otp_code);
    let doc = XmlDocument::new().map_err(|e| e.to_string())?;
    doc.LoadXml(&HSTRING::from(xml)).map_err(|e| e.to_string())?;
    let toast = ToastNotification::CreateToastNotification(&doc).map_err(|e| e.to_string())?;
    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from("com.local.onemail"))
            .map_err(|e| e.to_string())?;
    notifier.Show(&toast).map_err(|e| e.to_string())
}

/// A notification activation carried by an `onemail:` URI.
#[derive(Debug, PartialEq)]
enum Activation {
    OpenMessage(i64),
    CopyCode(String),
}

fn parse_activation(uri: &str) -> Option<Activation> {
    let rest = uri.strip_prefix("onemail://")?;
    let (route, query) = rest.split_once('?').unwrap_or((rest, ""));
    let route = route.trim_end_matches('/');
    let param = |name: &str| -> Option<String> {
        query.split('&').find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (key == name).then(|| value.to_string())
        })
    };
    match route {
        "open" => Some(Activation::OpenMessage(param("messageId")?.parse().ok()?)),
        "copy-code" => Some(Activation::CopyCode(param("code")?)),
        _ => None,
    }
}

/// Handles `onemail://open?messageId=…` / `onemail://copy-code?code=…`
/// activations from a toast click (Windows protocol activation).
fn handle_activation(app: &tauri::AppHandle, uri: &str) {
    match parse_activation(uri) {
        Some(Activation::OpenMessage(id)) => open_message(app, id),
        Some(Activation::CopyCode(code)) => copy_otp_code(app, code),
        None => {}
    }
}

/// Opens a message from a notification click: park the id for a cold-start
/// webview, bring the window forward, and tell the frontend.
fn open_message(app: &tauri::AppHandle, id: i64) {
    use tauri::Emitter as _;
    use tauri::Manager as _;

    if let Some(state) = app.try_state::<PendingOpen>() {
        if let Ok(mut slot) = state.message_id.lock() {
            *slot = Some(id);
        }
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    let _ = app.emit("open-message", id);
}

/// Copies an OTP code from the notification's "Copy code" button. This is a
/// background action: it must never bring the mail window forward.
fn copy_otp_code(app: &tauri::AppHandle, code: String) {
    use tauri::Emitter as _;

    match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(code.clone())) {
        Ok(()) => {
            eprintln!("[notify] copied OTP code to clipboard");
            let _ = app.emit("otp-copied", code);
        }
        Err(e) => eprintln!("[notify] clipboard copy failed: {e}"),
    }
}

async fn watch_once_idle(app: &tauri::AppHandle, account: &Account) -> Result<(), String> {
    use async_imap::extensions::idle::IdleResponse;
    use tauri::Emitter as _;

    let secret = get_secret(account.id)?;
    let mut session = account_imap_session(account, &secret).await?;
    session
        .select("INBOX")
        .await
        .map_err(|e| format!("SELECT INBOX failed: {e}"))?;

    let caps = session
        .capabilities()
        .await
        .map_err(|e| format!("CAPABILITY failed: {e}"))?;
    if !caps.has_str("IDLE") {
        eprintln!("[idle] account {} has no IDLE capability — polling fallback", account.id);
        // Polling fallback: sync the delta on this session every minute
        // (backend-side, so it works while the webview is asleep), update
        // the badge, then tell the UI.
        let mut tick = 0u32;
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            tick += 1;
            // Reconcile (deletions/read-state) every 2nd poll (~2 min);
            // light delta syncs in between.
            match sync_inbox_with_session(app, account, &mut session, tick % 2 == 0).await {
                Ok(_) => {}
                Err(e) => eprintln!("[idle] account {} poll sync failed: {e}", account.id),
            }
            refresh_badge_from_cache(app);
            let _ = app.emit("mail-changed", account.id);
        }
    }

    // IDLE loop on one session: wait capped at 2 minutes. Gmail's IDLE
    // push reliably fires for new arrivals but often NOT for flag changes
    // or expunges made by other clients — so every wake (push OR timeout)
    // runs a reconciling INBOX sync on this session, guaranteeing every
    // change class converges within ~2 minutes. The whole session is
    // recycled after ~25 minutes (routine OAuth re-auth, D17).
    let session_started = std::time::Instant::now();
    let mut first_cycle = true;
    loop {
        let mut handle = session.idle();
        handle
            .init()
            .await
            .map_err(|e| format!("IDLE init failed: {e}"))?;
        if first_cycle {
            eprintln!("[idle] account {} IDLE active on INBOX", account.id);
            first_cycle = false;
        }
        let outcome = {
            let (fut, _interrupt) =
                handle.wait_with_timeout(Duration::from_secs(120));
            fut.await
        };
        session = handle
            .done()
            .await
            .map_err(|e| format!("IDLE DONE failed: {e}"))?;
        match outcome {
            Ok(IdleResponse::NewData(_)) | Ok(IdleResponse::Timeout) => {
                match sync_inbox_with_session(app, account, &mut session, true).await {
                    Ok(n) => {
                        eprintln!(
                            "[idle] account {} synced {n} new on existing session",
                            account.id
                        );
                    }
                    Err(e) => {
                        eprintln!("[idle] account {} session sync failed: {e}", account.id)
                    }
                }
                // Badge from the backend: correct even if the webview is asleep.
                refresh_badge_from_cache(app);
                let _ = app.emit("mail-changed", account.id);
            }
            Ok(_) => {}
            Err(e) => return Err(format!("IDLE wait failed: {e}")),
        }
        if session_started.elapsed() >= Duration::from_secs(25 * 60) {
            break;
        }
        // Loop: re-enter IDLE on the same session (still SELECTed on INBOX;
        // sync_inbox_with_session re-selects as part of its folder sync).
    }
    let _ = session.logout().await;
    Ok(())
}

async fn watch_account(app: tauri::AppHandle, account: Account) {
    use tauri::Manager as _;
    loop {
        // Stop watching accounts the user removed while the app was open.
        let still_exists = {
            let db = app.state::<DbState>();
            match db.conn.lock() {
                Ok(conn) => conn
                    .query_row(
                        "SELECT COUNT(*) FROM accounts WHERE id = ?1",
                        rusqlite::params![account.id],
                        |r| r.get::<_, i64>(0),
                    )
                    .map(|n| n > 0)
                    .unwrap_or(false),
                Err(_) => false,
            }
        };
        if !still_exists {
            break;
        }
        if let Err(e) = watch_once_idle(&app, &account).await {
            eprintln!("[idle] account {} watch error: {e}", account.id);
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

/// Starts an IDLE watcher for every account that does not have one yet.
/// Idempotent — safe to call after startup and after adding an account.
#[tauri::command]
fn start_live_watchers(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    watch: tauri::State<'_, WatchState>,
) -> Result<(), String> {
    let accounts = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        list_accounts_from(&conn)?
    };
    let mut started = watch.started.lock().map_err(|e| e.to_string())?;
    for account in accounts {
        if started.insert(account.id) {
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                watch_account(app_clone, account).await;
            });
        }
    }
    Ok(())
}

// --- Taskbar unread badge (WhatsApp-style) -----------------------------------
//
// Windows has no numeric badge API, so the count is rendered into an overlay
// icon (red disc with the count) shown at the taskbar button's corner. Past
// 99 only the disc is drawn. macOS has a real dock badge API. The frontend
// pushes the total INBOX unread count whenever it changes; 0 clears the badge.

fn badge_rgba(count: u32) -> Vec<u8> {
    // Per Microsoft's SetOverlayIcon docs the Shell displays overlays at a
    // fixed 16x16 logical size (scaled by DPI), placed at the taskbar
    // button's corner. A disc filling the whole canvas therefore displays
    // as large as the system allows, sitting inside the button's corner —
    // the layout Telegram/opencode use. (Verified empirically: tao feeds
    // rows to CreateIcon top-down, so no pre-flip is applied.)
    const SIZE: u32 = 48;
    const CX: i32 = 24;
    const CY: i32 = 24;
    const R: i32 = 24;

    fn digit_pattern(ch: char) -> [&'static str; 5] {
        match ch {
            '0' => ["111", "101", "101", "101", "111"],
            '1' => ["010", "110", "010", "010", "111"],
            '2' => ["111", "001", "111", "100", "111"],
            '3' => ["111", "001", "011", "001", "111"],
            '4' => ["101", "111", "001", "001", "001"],
            '5' => ["111", "100", "111", "001", "111"],
            '6' => ["111", "100", "111", "101", "111"],
            '7' => ["111", "001", "010", "010", "010"],
            '8' => ["111", "101", "111", "101", "111"],
            '9' => ["111", "101", "111", "001", "111"],
            _ => ["000", "010", "111", "010", "000"], // '+'
        }
    }

    // Past 99 the badge is just the red disc: a taskbar overlay is too
    // small for a third glyph, and "99+" reads like a clipped number.
    let text: String = if count > 99 {
        String::new()
    } else {
        count.to_string()
    };
    // Digits sized to fit inside the disc (diameter 48).
    let (sx, sy): (i32, i32) = match text.len() {
        1 => (5, 6),
        2 => (4, 6),
        _ => (3, 5),
    };
    let text_w = text.len() as i32 * 3 * sx + (text.len() as i32 - 1) * sx;
    let text_h = 5 * sy;
    let start_x = CX - text_w / 2;
    let start_y = CY - text_h / 2;

    let mut px = vec![0u8; (SIZE * SIZE * 4) as usize];
    let set = |x: i32, y: i32, rgba: [u8; 4], px: &mut [u8]| {
        if x >= 0 && y >= 0 && x < SIZE as i32 && y < SIZE as i32 {
            let i = ((y as u32 * SIZE + x as u32) * 4) as usize;
            px[i..i + 4].copy_from_slice(&rgba);
        }
    };
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            let d2 = (x - CX) * (x - CX) + (y - CY) * (y - CY);
            if d2 <= R * R {
                set(x, y, [233, 79, 55, 255], &mut px);
            }
        }
    }
    // Number in the system font (Segoe UI via GDI on Windows) with real
    // padding inside the disc; bitmap-font fallback elsewhere/on failure.
    let mut drawn_font = false;
    #[cfg(windows)]
    if !text.is_empty() {
        if let Some(coverage) = render_badge_text_gdi(&text) {
            for (i, cov) in coverage.iter().enumerate() {
                let a = px[i * 4 + 3];
                if a > 0 && *cov > 0 {
                    // Blend toward black (the digit color).
                    let t = *cov as u16;
                    for c in 0..3 {
                        let bg = px[i * 4 + c] as u16;
                        px[i * 4 + c] = (bg * (255 - t) / 255) as u8;
                    }
                }
            }
            drawn_font = true;
        }
    }
    if !drawn_font {
        for (ci, ch) in text.chars().enumerate() {
            let pat = digit_pattern(ch);
            let ox = start_x + ci as i32 * 4 * sx;
            for (row, line) in pat.iter().enumerate() {
                for (col, bit) in line.chars().enumerate() {
                    if bit == '1' {
                        for dy in 0..sy {
                            for dx in 0..sx {
                                set(
                                    ox + col as i32 * sx + dx,
                                    start_y + row as i32 * sy + dy,
                                    [0, 0, 0, 255],
                                    &mut px,
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    px
}

/// Renders the badge number in Segoe UI with GDI into a 48x48 coverage map
/// (black-on-white inverted to coverage, top-down). Font size is auto-fit so the text plus a
/// padding margin stays well inside the disc. None on any GDI failure —
/// the caller falls back to the bitmap font.
#[cfg(windows)]
fn render_badge_text_gdi(text: &str) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{COLORREF, RECT};
    use windows::Win32::Graphics::Gdi::*;

    const SIZE: i32 = 48;
    // Text box inset from the disc edge: guarantees padding all around.
    const BOX: i32 = 48;

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        let bmp = CreateCompatibleBitmap(screen_dc, SIZE, SIZE);
        let old_bmp = SelectObject(mem_dc, bmp.into());
        // White background + black text: coverage is extracted inverted.
        let brush = CreateSolidBrush(COLORREF(0x00FFFFFF));
        let old_brush = SelectObject(mem_dc, brush.into());
        let full = RECT {
            left: 0,
            top: 0,
            right: SIZE,
            bottom: SIZE,
        };
        FillRect(mem_dc, &full, brush);
        SetBkMode(mem_dc, TRANSPARENT);
        SetTextColor(mem_dc, COLORREF(0x00000000));

        let mut wide: Vec<u16> = text.encode_utf16().collect();
        let mut chosen: Option<HFONT> = None;
        for height in [48, 44, 40, 36, 32] {
            let mut lf = LOGFONTW::default();
            lf.lfHeight = -height;
            lf.lfWeight = 600;
            lf.lfCharSet = DEFAULT_CHARSET;
            lf.lfOutPrecision = OUT_DEFAULT_PRECIS;
            lf.lfClipPrecision = CLIP_DEFAULT_PRECIS;
            lf.lfQuality = CLEARTYPE_QUALITY;
            for (i, u) in "Segoe UI".encode_utf16().enumerate() {
                if i < lf.lfFaceName.len() {
                    lf.lfFaceName[i] = u;
                }
            }
            let font = CreateFontIndirectW(&lf);
            if font.is_invalid() {
                continue;
            }
            let old_font = SelectObject(mem_dc, font.into());
            let mut measure = RECT {
                left: 0,
                top: 0,
                right: 200,
                bottom: 200,
            };
            DrawTextW(mem_dc, &mut wide, &mut measure, DT_CALCRECT | DT_SINGLELINE);
            let fits =
                measure.right - measure.left <= BOX && measure.bottom - measure.top <= BOX;
            SelectObject(mem_dc, old_font);
            if fits {
                chosen = Some(font);
                break;
            }
            let _ = DeleteObject(font.into());
        }

        let coverage = chosen.map(|font| {
            let old_font = SelectObject(mem_dc, font.into());
            let inset = (SIZE - BOX) / 2;
            let mut rect = RECT {
                left: inset,
                top: inset,
                right: SIZE - inset,
                bottom: SIZE - inset,
            };
            DrawTextW(
                mem_dc,
                &mut wide,
                &mut rect,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            SelectObject(mem_dc, old_font);
            let _ = DeleteObject(font.into());

            let mut bits = vec![0u8; (SIZE * SIZE * 4) as usize];
            let mut bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: core::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: SIZE,
                    biHeight: -SIZE,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0,
                    biSizeImage: 0,
                    biXPelsPerMeter: 0,
                    biYPelsPerMeter: 0,
                    biClrUsed: 0,
                    biClrImportant: 0,
                },
                bmiColors: [RGBQUAD::default()],
            };
            GetDIBits(
                mem_dc,
                bmp,
                0,
                SIZE as u32,
                Some(bits.as_mut_ptr() as *mut core::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            // Black text on white: coverage is the inverted channel value.
            (0..(SIZE * SIZE) as usize)
                .map(|i| 255 - bits[i * 4])
                .collect::<Vec<u8>>()
        });

        SelectObject(mem_dc, old_brush);
        let _ = DeleteObject(brush.into());
        SelectObject(mem_dc, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);
        coverage
    }
}

/// Applies the badge directly in the backend so it stays correct even
/// while the webview is minimized/unfocused (JS timers and event handlers
/// sleep then — the badge must not depend on them).
fn apply_taskbar_badge(app: &tauri::AppHandle, count: u32) -> Result<(), String> {
    use tauri::Manager as _;
    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    #[cfg(target_os = "windows")]
    {
        if count == 0 {
            window
                .set_overlay_icon(None)
                .map_err(|e| e.to_string())?;
        } else {
            window
                .set_overlay_icon(Some(tauri::image::Image::new_owned(
                    badge_rgba(count),
                    48,
                    48,
                )))
                .map_err(|e| e.to_string())?;
        }
    }
    #[cfg(target_os = "macos")]
    {
        // No exact-number test possible without a Mac — and at Dock badge
        // size a number is mush anyway — so just show a red dot.
        window
            .set_badge_label(if count == 0 {
                None
            } else {
                Some("\u{25CF}".to_string())
            })
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (&window, count);
    }
    Ok(())
}

#[tauri::command]
fn set_taskbar_badge(app: tauri::AppHandle, count: u32) -> Result<(), String> {
    apply_taskbar_badge(&app, count)
}

#[tauri::command]
fn get_app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Whether the in-app updater can install updates for this build.
/// Windows and macOS bundles update themselves; on Linux only the
/// AppImage can be replaced in place (deb/rpm/pacman installs belong to the
/// package manager, which is also why they are not offered a Check button).
#[tauri::command]
fn get_update_mode() -> &'static str {
    if cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none() {
        "package-manager"
    } else {
        "self"
    }
}

#[tauri::command]
fn get_close_to_tray(app: tauri::AppHandle) -> bool {
    use tauri::Manager as _;
    app.try_state::<AppState>()
        .and_then(|s| s.close_to_tray.lock().ok().map(|v| *v))
        .unwrap_or(true)
}

#[tauri::command]
fn set_close_to_tray(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    enabled: bool,
) -> Result<(), String> {
    use tauri::Manager as _;
    if let Some(state) = app.try_state::<AppState>() {
        if let Ok(mut slot) = state.close_to_tray.lock() {
            *slot = enabled;
        }
    }
    let conn = db.conn.lock().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('close_to_tray', ?1)",
        rusqlite::params![if enabled { "1" } else { "0" }],
    )
    .map_err(|e| format!("saving close_to_tray setting: {e}"))?;
    Ok(())
}

/// Total INBOX unread across all accounts, straight from the cache — the
/// backend counterpart of the frontend's badge push.
fn total_unread_count(app: &tauri::AppHandle) -> Option<u32> {
    use tauri::Manager as _;
    let db = app.state::<DbState>();
    let conn = db.conn.lock().ok()?;
    let n: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id \
             JOIN accounts a ON a.id = m.account_id \
             WHERE mb.folder = 'inbox' AND m.is_read = 0 AND m.flagged_only = 0",
            [],
            |r| r.get(0),
        )
        .ok()?;
    u32::try_from(n.max(0)).ok()
}

fn refresh_badge_from_cache(app: &tauri::AppHandle) {
    use tauri::Manager as _;
    if let Some(total) = total_unread_count(app) {
        let _ = apply_taskbar_badge(app, total);
        // Keep the tray tooltip in sync (also how tray-focused users see it).
        if let Some(st) = app.try_state::<TrayState>() {
            if let Ok(slot) = st.icon.lock() {
                if let Some(tray) = slot.as_ref() {
                    let tip = if total == 0 {
                        "One Mail".to_string()
                    } else {
                        format!("One Mail — {total} unread")
                    };
                    let _ = tray.set_tooltip(Some(tip.as_str()));
                }
            }
        }
    }
}

/// Moves a message to another logical folder ("trash", "archive", "inbox", …)
/// or permanently expunges it (target "expunge", used from Trash). Tries
/// UID MOVE and falls back to COPY + \Deleted + EXPUNGE. The destination UID
/// (newly assigned by the server) is reconciled via Message-ID search, else
/// by diffing destination UIDs against the cache, else via a cached twin
/// (Gmail All Mail already holds a copy — that twin row is replaced, and a
/// retry after a partial failure reconciles against it instead of erroring).
/// If it can't be found the cache row is dropped and the next sync's delta
/// will pick the message up.
#[tauri::command]
async fn move_message(
    db: tauri::State<'_, DbState>,
    message_id: i64,
    target_folder: String,
) -> Result<String, String> {
    let (account, msg) = load_message_and_account(&db, message_id)?;
    let secret = get_secret(account.id)?;

    if target_folder == "expunge" {
        let mut session = account_imap_session(&account, &secret).await?;
        session
            .select(&msg.mailbox_name)
            .await
            .map_err(|e| format!("SELECT {} failed: {e}", msg.mailbox_name))?;
        let stream = session
            .uid_expunge(msg.uid.to_string())
            .await
            .map_err(|e| format!("UID EXPUNGE failed: {e}"))?;
        let _ = stream
            .try_collect::<Vec<_>>()
            .await
            .map_err(|e| format!("UID EXPUNGE stream: {e}"))?;
        let _ = session.logout().await;
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM messages WHERE id = ?1",
            rusqlite::params![msg.id],
        )
        .map_err(|e| format!("removing cached message: {e}"))?;
        return Ok("Message permanently deleted".to_string());
    }

    if target_folder == msg.folder {
        return Err("Message is already in that folder.".to_string());
    }
    let candidates = folder_candidates(&account.provider)
        .into_iter()
        .find(|(logical, _)| *logical == target_folder.as_str())
        .map(|(_, c)| c)
        .ok_or_else(|| format!("unknown folder '{target_folder}'"))?;

    // Destination UIDs already in cache (to spot the moved copy afterwards).
    let preexisting: Vec<u32> = {
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        let mut stmt = conn
            .prepare(
                "SELECT m.uid FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id \
                 WHERE m.account_id = ?1 AND mb.folder = ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(
                rusqlite::params![account.id, target_folder],
                |r| r.get::<_, i64>(0),
            )
            .map_err(|e| e.to_string())?;
        let mut v = Vec::new();
        for r in rows {
            if let Ok(uid) = r {
                if let Ok(uid) = u32::try_from(uid) {
                    v.push(uid);
                }
            }
        }
        v
    };

    // A cached twin in the destination (e.g. Gmail All Mail already holds a
    // copy of every inbox message): its UID is where the moved copy will
    // land, and the location update must replace it, not collide with it.
    let pre_twin_uid: Option<u32> = {
        use rusqlite::OptionalExtension;
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        conn.query_row(
            "SELECT m.uid FROM messages m JOIN mailboxes mb ON mb.id = m.mailbox_id \
             WHERE m.account_id = ?1 AND mb.folder = ?2 AND m.subject IS ?3 \
             AND m.timestamp IS ?4 AND m.from_addr IS ?5 LIMIT 1",
            rusqlite::params![
                account.id,
                target_folder,
                msg.subject,
                msg.timestamp,
                msg.from_addr.as_deref()
            ],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .map_err(|e| e.to_string())?
        .and_then(|u| u32::try_from(u).ok())
    };

    let mut session = account_imap_session(&account, &secret).await?;
    let mut dest: Option<(String, async_imap::types::Mailbox)> = None;
    for cand in &candidates {
        match session.select(*cand).await {
            Ok(mbox) => {
                dest = Some((cand.to_string(), mbox));
                break;
            }
            Err(_) => continue,
        }
    }
    let (dest_name, dest_mbox) = dest
        .ok_or_else(|| format!("destination folder not found (tried: {})", candidates.join(", ")))?;
    let dest_validity = dest_mbox.uid_validity;

    session
        .select(&msg.mailbox_name)
        .await
        .map_err(|e| format!("SELECT {} failed: {e}", msg.mailbox_name))?;

    let moved = session
        .uid_mv(msg.uid.to_string(), dest_name.as_str())
        .await
        .is_ok();
    // If both MOVE and the COPY fallback fail, the move may still have
    // happened (e.g. a previous attempt moved it server-side but failed
    // updating the cache). Don't abort: reconciliation below looks for the
    // message in the destination and only surfaces this error if it truly
    // isn't there.
    let mut copy_error: Option<String> = None;
    if !moved {
        let fallback = async {
            session
                .uid_copy(msg.uid.to_string(), dest_name.as_str())
                .await
                .map_err(|e| format!("copy to {dest_name} failed: {e}"))?;
            let store_stream = session
                .uid_store(msg.uid.to_string(), "+FLAGS (\\Deleted)")
                .await
                .map_err(|e| format!("mark deleted failed: {e}"))?;
            let _ = store_stream
                .try_collect::<Vec<_>>()
                .await
                .map_err(|e| format!("mark deleted stream: {e}"))?;
            let expunge_stream = session
                .expunge()
                .await
                .map_err(|e| format!("expunge failed: {e}"))?;
            let _ = expunge_stream
                .try_collect::<Vec<_>>()
                .await
                .map_err(|e| format!("expunge stream: {e}"))?;
            Ok::<(), String>(())
        };
        if let Err(e) = fallback.await {
            copy_error = Some(e);
        }
    }

    // Reconcile the destination UID assigned by the server.
    let _ = session.select(dest_name.as_str()).await;
    let mut candidate: Option<u32> = None;
    if let Some(mid) = &msg.message_id_header {
        let criteria = format!("HEADER Message-ID <{mid}>");
        if let Ok(found) = session.uid_search(&criteria).await {
            let found: Vec<u32> = found.into_iter().collect();
            candidate = found
                .iter()
                .copied()
                .filter(|u| !preexisting.contains(u))
                .max()
                .or_else(|| found.iter().copied().max());
        }
    }
    if candidate.is_none() {
        if let Ok(all) = session.uid_search("ALL").await {
            candidate = all
                .into_iter()
                .filter(|u| !preexisting.contains(u))
                .max();
        }
    }
    if candidate.is_none() {
        candidate = pre_twin_uid;
    }
    let _ = session.logout().await;

    {
        use rusqlite::OptionalExtension;
        let conn = db.conn.lock().map_err(|e| e.to_string())?;
        let dest_mailbox_id: i64 = match conn
            .query_row(
                "SELECT id FROM mailboxes WHERE account_id = ?1 AND name = ?2",
                rusqlite::params![account.id, dest_name],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
        {
            Some(id) => id,
            None => {
                let validity_i64: Option<i64> = dest_validity.map(|v| v as i64);
                conn.execute(
                    "INSERT INTO mailboxes (account_id, name, folder, uid_validity, last_uid, exists_count) \
                     VALUES (?1, ?2, ?3, ?4, 0, 0)",
                    rusqlite::params![account.id, dest_name, target_folder, validity_i64],
                )
                .map_err(|e| format!("insert destination mailbox: {e}"))?;
                conn.last_insert_rowid()
            }
        };

        match candidate {
            Some(new_uid) => {
                // Replace any cached twin at the destination UID (All Mail
                // holding its own copy) instead of colliding with it.
                conn.execute(
                    "DELETE FROM messages WHERE mailbox_id = ?1 AND uid = ?2 AND id != ?3",
                    rusqlite::params![dest_mailbox_id, new_uid as i64, msg.id],
                )
                .map_err(|e| format!("removing destination twin: {e}"))?;
                conn.execute(
                    "UPDATE messages SET mailbox_id = ?1, uid = ?2 WHERE id = ?3",
                    rusqlite::params![dest_mailbox_id, new_uid as i64, msg.id],
                )
                .map_err(|e| format!("updating cached message location: {e}"))?;
                conn.execute(
                    "UPDATE mailboxes SET last_uid = MAX(last_uid, ?1), updated_at = datetime('now') WHERE id = ?2",
                    rusqlite::params![new_uid as i64, dest_mailbox_id],
                )
                .map_err(|e| format!("updating destination mailbox: {e}"))?;
            }
            None => {
                // Server move failed and the message isn't in the
                // destination either: surface the real error and keep the
                // cached row so the user can retry.
                if let Some(e) = &copy_error {
                    return Err(e.clone());
                }
                conn.execute(
                    "DELETE FROM messages WHERE id = ?1",
                    rusqlite::params![msg.id],
                )
                .map_err(|e| format!("removing cached message: {e}"))?;
            }
        }
    }

    let label = match target_folder.as_str() {
        "trash" => "Trash",
        "archive" => "Archive",
        "inbox" => "Inbox",
        "sent" => "Sent",
        "drafts" => "Drafts",
        other => other,
    };
    Ok(format!("Moved to {label}"))
}

fn sanitize_filename(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.');
    if cleaned.is_empty() {
        "attachment".to_string()
    } else {
        cleaned.to_string()
    }
}

/// Saves one attachment (by index from the detail view) into the user's
/// Downloads folder, de-duplicating the filename if needed. Returns the path.
#[tauri::command]
async fn save_attachment(
    app: tauri::AppHandle,
    db: tauri::State<'_, DbState>,
    message_id: i64,
    attachment_index: usize,
) -> Result<String, String> {
    use tauri::Manager as _;
    let (account, msg) = load_message_and_account(&db, message_id)?;
    let secret = get_secret(account.id)?;
    let (raw, _) =
        fetch_raw_message(&account, &secret, &msg.mailbox_name, msg.uid, false).await?;
    let parsed = parse_full_message(&raw)?;
    let att = parsed
        .attachments
        .get(attachment_index)
        .ok_or_else(|| "attachment not found".to_string())?;

    let dir = app
        .path()
        .download_dir()
        .map_err(|e| format!("Downloads folder: {e}"))?;
    let filename = sanitize_filename(&att.filename);
    let mut dest = dir.join(&filename);
    if dest.exists() {
        let stem = dest
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "attachment".to_string());
        let ext = dest
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        let mut n = 1;
        loop {
            let candidate = dir.join(format!("{stem} ({n}){ext}"));
            if !candidate.exists() {
                dest = candidate;
                break;
            }
            n += 1;
        }
    }
    std::fs::write(&dest, &att.bytes)
        .map_err(|e| format!("saving attachment to {}: {e}", dest.display()))?;
    Ok(dest.display().to_string())
}

/// One original attachment carried into a forwarded draft. Bytes travel
/// base64-encoded through the webview boundary, like newly picked files.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ForwardAttachment {
    index: usize,
    filename: String,
    mime: String,
    size: usize,
    data_base64: String,
}

/// An original attachment left out of a forward because it does not fit under
/// the outgoing attachment cap. Reported so the UI can tell the user.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SkippedForwardAttachment {
    filename: String,
    size: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ForwardedAttachments {
    attachments: Vec<ForwardAttachment>,
    skipped: Vec<SkippedForwardAttachment>,
}

/// Splits original attachments into those that fit under the outgoing size
/// cap (base64-encoded for transport) and those that must be skipped.
fn prepare_forward_attachments(attachments: &[ParsedAttachment]) -> ForwardedAttachments {
    prepare_forward_attachments_with_cap(attachments, MAX_ATTACHMENT_BYTES)
}

fn prepare_forward_attachments_with_cap(
    attachments: &[ParsedAttachment],
    max_bytes: usize,
) -> ForwardedAttachments {
    use base64::Engine as _;
    let mut total = 0usize;
    let mut included = Vec::new();
    let mut skipped = Vec::new();
    for (index, attachment) in attachments.iter().enumerate() {
        if total.saturating_add(attachment.bytes.len()) > max_bytes {
            skipped.push(SkippedForwardAttachment {
                filename: attachment.filename.clone(),
                size: attachment.bytes.len(),
            });
            continue;
        }
        total += attachment.bytes.len();
        included.push(ForwardAttachment {
            index,
            filename: attachment.filename.clone(),
            mime: attachment.mime.clone(),
            size: attachment.bytes.len(),
            data_base64: base64::engine::general_purpose::STANDARD.encode(&attachment.bytes),
        });
    }
    ForwardedAttachments {
        attachments: included,
        skipped,
    }
}

/// Loads a message's original attachments for the Forward compose modal.
/// Mirrors the inline-image handling of message detail: only real file
/// attachments are included, and oversized ones are skipped and reported.
#[tauri::command]
async fn fetch_forward_attachments(
    db: tauri::State<'_, DbState>,
    message_id: i64,
) -> Result<ForwardedAttachments, String> {
    let (account, msg) = load_message_and_account(&db, message_id)?;
    let secret = get_secret(account.id)?;
    let (raw, _) =
        fetch_raw_message(&account, &secret, &msg.mailbox_name, msg.uid, false).await?;
    let parsed = parse_full_message(&raw)?;
    Ok(prepare_forward_attachments(&parsed.attachments))
}

/// One attachment picked in the compose modal. Bytes travel base64-encoded
/// through the webview boundary; the backend decodes them and enforces the cap.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendAttachment {
    filename: String,
    mime: String,
    data_base64: String,
}

/// Total size cap for outgoing attachments, chosen to stay comfortably below
/// common SMTP mailbox limits after MIME/base64 expansion.
const MAX_ATTACHMENT_BYTES: usize = 12 * 1024 * 1024;

fn parse_recipient_addresses(
    raw: &[String],
    field: &str,
) -> Result<Vec<lettre::address::Address>, String> {
    let mut addresses = Vec::new();
    for entry in raw {
        for part in entry.split([',', ';']) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            addresses.push(
                part.parse::<lettre::address::Address>()
                    .map_err(|e| format!("invalid {field} address '{part}': {e}"))?,
            );
        }
    }
    Ok(addresses)
}

/// Rejects messages with an empty subject or body. Whitespace-only counts as
/// empty, so a stray space cannot smuggle an empty message through SMTP.
fn validate_compose_content(subject: &str, body: &str) -> Result<(), String> {
    if subject.trim().is_empty() {
        return Err("Add a subject before sending.".to_string());
    }
    if body.trim().is_empty() {
        return Err("Write a message before sending.".to_string());
    }
    Ok(())
}

/// One inline image (e.g. carried from a forwarded HTML email) to embed in
/// the `multipart/related` body next to the HTML part.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendInlineImage {
    content_id: String,
    filename: String,
    mime: String,
    data_base64: String,
}

struct OutgoingInlineImage {
    content_id: String,
    filename: String,
    content_type: lettre::message::header::ContentType,
    bytes: Vec<u8>,
}

fn sanitize_outgoing_filename(raw: &str) -> String {
    std::path::Path::new(raw)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "attachment".to_string())
        .replace('\r', "")
        .replace('\n', "")
}

/// Builds the RFC 5322 message. Plain-text mail stays a simple text body
/// (optionally `multipart/mixed` with attachments). When `body_html` is
/// present the message is a standard rich email like any mail client sends:
/// `multipart/alternative` with plain-text + HTML, the HTML branch wrapped in
/// `multipart/related` when inline `cid:` images are present, and the whole
/// body wrapped in `multipart/mixed` when regular attachments are attached.
/// Split out from `send_email` so the MIME layout is unit-testable.
fn build_outgoing_message(
    from: lettre::address::Address,
    to_addrs: Vec<lettre::address::Address>,
    cc_addrs: Vec<lettre::address::Address>,
    bcc_addrs: Vec<lettre::address::Address>,
    subject: String,
    body: String,
    body_html: Option<String>,
    inline_images: Vec<OutgoingInlineImage>,
    decoded: Vec<(String, lettre::message::header::ContentType, Vec<u8>)>,
) -> Result<lettre::Message, String> {
    use lettre::message::{Attachment, MultiPart, SinglePart};

    let mut builder = lettre::Message::builder().from(from.into()).subject(subject);
    for addr in to_addrs {
        builder = builder.to(addr.into());
    }
    for addr in cc_addrs {
        builder = builder.cc(addr.into());
    }
    for addr in bcc_addrs {
        builder = builder.bcc(addr.into());
    }

    let html = body_html.filter(|html| !html.trim().is_empty());
    let Some(html) = html else {
        if decoded.is_empty() {
            return builder
                .body(body)
                .map_err(|e| format!("building message: {e}"));
        }
        let mut multipart = MultiPart::mixed().singlepart(SinglePart::plain(body));
        for (filename, content_type, bytes) in decoded {
            multipart =
                multipart.singlepart(Attachment::new(filename).body(bytes, content_type));
        }
        return builder
            .multipart(multipart)
            .map_err(|e| format!("building message: {e}"));
    };

    let alternative = if inline_images.is_empty() {
        MultiPart::alternative()
            .singlepart(SinglePart::plain(body))
            .singlepart(SinglePart::html(html))
    } else {
        let mut related = MultiPart::related().singlepart(SinglePart::html(html));
        for image in inline_images {
            related = related.singlepart(
                Attachment::new_inline_with_name(image.content_id, image.filename)
                    .body(image.bytes, image.content_type),
            );
        }
        MultiPart::alternative()
            .singlepart(SinglePart::plain(body))
            .multipart(related)
    };

    if decoded.is_empty() {
        builder
            .multipart(alternative)
            .map_err(|e| format!("building message: {e}"))
    } else {
        let mut mixed = MultiPart::mixed().multipart(alternative);
        for (filename, content_type, bytes) in decoded {
            mixed = mixed.singlepart(Attachment::new(filename).body(bytes, content_type));
        }
        builder
            .multipart(mixed)
            .map_err(|e| format!("building message: {e}"))
    }
}

/// Sends an email from one account via SMTP, with any number of To/Cc/Bcc
/// recipients, optional rich HTML body (with inline images) and attachments:
/// PLAIN/LOGIN + password for password accounts, XOAUTH2 + access token
/// (refreshed from the keychain-stored refresh token) for Gmail OAuth.
#[tauri::command]
async fn send_email(
    db: tauri::State<'_, DbState>,
    account_id: i64,
    to: Vec<String>,
    cc: Vec<String>,
    bcc: Vec<String>,
    subject: String,
    body: String,
    body_html: Option<String>,
    inline_images: Vec<SendInlineImage>,
    attachments: Vec<SendAttachment>,
) -> Result<String, String> {
    use lettre::message::header::ContentType;
    use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

    validate_compose_content(&subject, &body)?;

    let account = load_account_by_id(&db, account_id)?;
    let secret = get_secret(account.id)?;

    let to_addrs = parse_recipient_addresses(&to, "To")?;
    if to_addrs.is_empty() {
        return Err("Add at least one recipient in To.".to_string());
    }
    let cc_addrs = parse_recipient_addresses(&cc, "Cc")?;
    let bcc_addrs = parse_recipient_addresses(&bcc, "Bcc")?;

    let mut decoded_inline: Vec<OutgoingInlineImage> = Vec::with_capacity(inline_images.len());
    for image in inline_images {
        use base64::Engine as _;
        let content_id: String = image
            .content_id
            .chars()
            .filter(|c| !c.is_whitespace() && !c.is_control() && *c != '<' && *c != '>')
            .collect();
        if content_id.is_empty() {
            return Err("Inline image is missing a Content-ID.".to_string());
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(image.data_base64.trim())
            .map_err(|e| format!("decoding inline image '{}': {e}", image.filename))?;
        let filename = sanitize_outgoing_filename(&image.filename);
        let content_type = ContentType::parse(&image.mime).unwrap_or_else(|_| {
            ContentType::parse("application/octet-stream").expect("valid MIME type")
        });
        decoded_inline.push(OutgoingInlineImage {
            content_id,
            filename,
            content_type,
            bytes,
        });
    }
    let inline_bytes: usize = decoded_inline.iter().map(|image| image.bytes.len()).sum();

    let mut decoded: Vec<(String, ContentType, Vec<u8>)> =
        Vec::with_capacity(attachments.len());
    let mut attachment_bytes = 0usize;
    for attachment in attachments {
        use base64::Engine as _;
        if attachment.data_base64.len() > MAX_ATTACHMENT_BYTES * 2 {
            return Err("Attachments exceed the 12 MB total limit.".to_string());
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(attachment.data_base64.trim())
            .map_err(|e| format!("decoding attachment '{}': {e}", attachment.filename))?;
        attachment_bytes = attachment_bytes.saturating_add(bytes.len());
        if attachment_bytes > MAX_ATTACHMENT_BYTES {
            return Err("Attachments exceed the 12 MB total limit.".to_string());
        }
        let filename = sanitize_outgoing_filename(&attachment.filename);
        let content_type = ContentType::parse(&attachment.mime).unwrap_or_else(|_| {
            ContentType::parse("application/octet-stream").expect("valid MIME type")
        });
        decoded.push((filename, content_type, bytes));
    }

    let (credentials, mechanisms) = if account.auth_type == "oauth2" {
        let (access_token, rotated) =
            refresh_access_token(&account.provider, &secret).await?;
        persist_rotated_refresh(account.id, rotated);
        (
            lettre::transport::smtp::authentication::Credentials::new(
                account.smtp_username.clone(),
                access_token,
            ),
            vec![lettre::transport::smtp::authentication::Mechanism::Xoauth2],
        )
    } else {
        (
            lettre::transport::smtp::authentication::Credentials::new(
                account.smtp_username.clone(),
                secret,
            ),
            vec![
                lettre::transport::smtp::authentication::Mechanism::Plain,
                lettre::transport::smtp::authentication::Mechanism::Login,
            ],
        )
    };

    let port = u16::try_from(account.smtp_port)
        .map_err(|_| format!("invalid SMTP port {}", account.smtp_port))?;
    let builder = match account.smtp_security.as_str() {
        "implicit-tls" => AsyncSmtpTransport::<Tokio1Executor>::relay(&account.smtp_host)
            .map_err(|e| format!("SMTP relay setup: {e}"))?
            .port(port),
        "starttls" => {
            AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&account.smtp_host)
                .map_err(|e| format!("SMTP STARTTLS setup: {e}"))?
                .port(port)
        }
        other => return Err(format!("unsupported SMTP security mode '{other}'")),
    };
    let transport = builder.credentials(credentials).authentication(mechanisms).build();

    let from: lettre::address::Address = account
        .email
        .parse()
        .map_err(|e| format!("invalid account address {}: {e}", account.email))?;
    let recipient_count = to_addrs.len() + cc_addrs.len() + bcc_addrs.len();
    let email = build_outgoing_message(
        from,
        to_addrs,
        cc_addrs,
        bcc_addrs,
        subject,
        body,
        body_html,
        decoded_inline,
        decoded,
    )?;

    // Attachments/inline images can push the SMTP transaction well past the
    // plain-text timeout, especially on slower upstream connections.
    let send_timeout = if attachment_bytes + inline_bytes > 0 { 240 } else { 45 };
    tokio::time::timeout(Duration::from_secs(send_timeout), transport.send(email))
        .await
        .map_err(|_| format!("SMTP send timed out after {send_timeout} seconds."))?
        .map_err(|e| format!("SMTP send failed: {e}"))?;
    transport.shutdown().await;

    Ok(format!(
        "Message sent to {recipient_count} recipient{}.",
        if recipient_count == 1 { "" } else { "s" }
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn recipients_parse_multiple_separators_and_fields() {
        use super::parse_recipient_addresses;

        let raw = vec![
            "a@example.com, b@example.com".to_string(),
            " c@example.com; ".to_string(),
        ];
        let parsed = parse_recipient_addresses(&raw, "To").expect("parse recipients");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].to_string(), "a@example.com");
        assert_eq!(parsed[1].to_string(), "b@example.com");
        assert_eq!(parsed[2].to_string(), "c@example.com");
    }

    #[test]
    fn revoked_oauth_tokens_are_flagged_for_reconnect() {
        use super::{is_revoked_token_error, Account, AccountFetchError};

        assert!(is_revoked_token_error(
            r#"refreshing Google access token: token endpoint returned 400 Bad Request: \
               { "error": "invalid_grant", "error_description": "Token has been expired or revoked." }"#
        ));
        assert!(is_revoked_token_error(
            "refreshing Microsoft access token: AADSTS700082: The refresh token has expired"
        ));
        assert!(!is_revoked_token_error("IMAP login failed: connection timed out"));

        let oauth = Account {
            id: 1,
            provider: "gmail".to_string(),
            email: "me@example.com".to_string(),
            display_name: String::new(),
            imap_host: "imap.gmail.com".to_string(),
            imap_port: 993,
            imap_security: "tls".to_string(),
            smtp_host: "smtp.gmail.com".to_string(),
            smtp_port: 465,
            smtp_security: "tls".to_string(),
            imap_username: "me@example.com".to_string(),
            smtp_username: "me@example.com".to_string(),
            preset_variant: "gmail".to_string(),
            auth_type: "oauth2".to_string(),
            color: "#EA4335".to_string(),
        };
        let error = AccountFetchError::new(
            &oauth,
            "refreshing Google access token: invalid_grant".to_string(),
        );
        assert!(error.needs_reauth);

        let password = Account {
            auth_type: "password".to_string(),
            ..oauth
        };
        let error = AccountFetchError::new(&password, "invalid_grant".to_string());
        assert!(!error.needs_reauth);
    }

    #[test]
    fn invalid_recipient_is_rejected() {
        use super::parse_recipient_addresses;

        let err = parse_recipient_addresses(&["not-an-address".to_string()], "To")
            .expect_err("invalid address must fail");
        assert!(err.contains("invalid To address"), "unexpected error: {err}");
    }

    #[test]
    fn empty_subject_or_body_is_rejected() {
        use super::validate_compose_content;

        assert!(validate_compose_content("Subject", "Body").is_ok());
        let err = validate_compose_content("   ", "Body").expect_err("empty subject must fail");
        assert!(err.contains("subject"), "unexpected error: {err}");
        let err = validate_compose_content("Subject", " \n\t ").expect_err("empty body must fail");
        assert!(err.contains("message"), "unexpected error: {err}");
    }

    #[test]
    fn outgoing_message_contains_all_recipients_and_attachment() {
        use super::{build_outgoing_message, parse_recipient_addresses};

        let from = "me@example.com".parse().expect("from address");
        let to = parse_recipient_addresses(
            &["a@example.com, b@example.com".to_string()],
            "To",
        )
        .expect("to addresses");
        let cc =
            parse_recipient_addresses(&["c@example.com".to_string()], "Cc").expect("cc address");
        let email = build_outgoing_message(
            from,
            to,
            cc,
            Vec::new(),
            "Attachment test".to_string(),
            "Please see attached.".to_string(),
            None,
            Vec::new(),
            vec![(
                "note.txt".to_string(),
                lettre::message::header::ContentType::parse("text/plain")
                    .expect("content type"),
                b"hello attachment".to_vec(),
            )],
        )
        .expect("build message");

        let raw = email.formatted();
        let parsed = mail_parser::MessageParser::new()
            .parse(&raw)
            .expect("parse generated message");
        assert_eq!(parsed.subject(), Some("Attachment test"));
        let to_addrs: Vec<_> = parsed
            .to()
            .expect("To header")
            .mailboxes()
            .filter_map(|mailbox| mailbox.address())
            .collect();
        assert_eq!(to_addrs, ["a@example.com", "b@example.com"]);
        let cc_addrs: Vec<_> = parsed
            .cc()
            .expect("Cc header")
            .mailboxes()
            .filter_map(|mailbox| mailbox.address())
            .collect();
        assert_eq!(cc_addrs, ["c@example.com"]);
        assert_eq!(parsed.body_text(0).as_deref(), Some("Please see attached."));

        let attachments: Vec<_> = parsed.attachments().collect();
        assert_eq!(attachments.len(), 1);
        assert_eq!(attachments[0].attachment_name(), Some("note.txt"));
        assert_eq!(attachments[0].decoded().as_ref(), b"hello attachment");
    }

    #[test]
    fn outgoing_html_forward_keeps_html_related_images_and_attachments() {
        use super::{
            OutgoingInlineImage, build_outgoing_message, parse_full_message,
            parse_recipient_addresses,
        };

        let html = "<!doctype html><html><head><style>.hero{color:#123456}</style></head>\
            <body><p>FYI</p><div>---------- Forwarded message ---------<br>From: a@example.com</div>\
            <p class=\"hero\">Original <img src=\"cid:img1@example\" alt=\"logo\"></p></body></html>";
        let report = b"%PDF-1.4 report".to_vec();
        let email = build_outgoing_message(
            "me@example.com".parse().expect("from address"),
            parse_recipient_addresses(&["friend@example.com".to_string()], "To")
                .expect("to addresses"),
            Vec::new(),
            Vec::new(),
            "Fwd: Newsletter".to_string(),
            "FYI\n\n---------- Forwarded message ---------\nFrom: a@example.com".to_string(),
            Some(html.to_string()),
            vec![OutgoingInlineImage {
                content_id: "img1@example".to_string(),
                filename: "logo.png".to_string(),
                content_type: lettre::message::header::ContentType::parse("image/png")
                    .expect("inline content type"),
                bytes: b"\x89PNG\r\n\x1a\nlogo".to_vec(),
            }],
            vec![(
                "report.pdf".to_string(),
                lettre::message::header::ContentType::parse("application/pdf")
                    .expect("attachment content type"),
                report,
            )],
        )
        .expect("build html message");

        let raw = email.formatted();
        let wire = String::from_utf8_lossy(&raw);
        assert!(wire.contains("multipart/mixed"), "root is mixed: {wire}");
        assert!(wire.contains("multipart/alternative"), "has alternative");
        assert!(wire.contains("multipart/related"), "has related");
        assert!(wire.contains("Content-ID: <img1@example>"));
        assert!(wire.contains("cid:img1@example"));

        // Round-trip: the same parser the reading pane uses must see the
        // untouched HTML layout, the inline image and the file attachment.
        let parsed = parse_full_message(&raw).expect("parse generated message");
        let stored_html = parsed.body_html.clone().expect("html body");
        assert!(stored_html.contains("class=\"hero\""));
        assert!(stored_html.contains(".hero{color:#123456}"));
        assert!(stored_html.contains("data:image/png;base64,"));
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].filename, "report.pdf");
        assert_eq!(parsed.attachments[0].bytes, b"%PDF-1.4 report");
        let text = parsed
            .body_text
            .as_deref()
            .expect("plain-text alternative")
            .replace("\r\n", "\n");
        assert_eq!(
            text,
            "FYI\n\n---------- Forwarded message ---------\nFrom: a@example.com"
        );
    }

    #[test]
    fn bundled_sqlite_has_fts5() {
        let conn = rusqlite::Connection::open_in_memory().expect("open in-memory sqlite");
        conn.execute_batch(
            "CREATE VIRTUAL TABLE messages_fts USING fts5(subject, body);
             INSERT INTO messages_fts (subject, body) VALUES ('hello world', 'a body');",
        )
        .expect("create + insert into fts5 table (bundled SQLite must include FTS5)");
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH 'hello'",
                [],
                |r| r.get(0),
            )
            .expect("fts5 MATCH query");
        assert_eq!(n, 1);
    }

    #[test]
    fn cache_upsert_dedupes_and_uidvalidity_resets() {
        use super::{apply_sync_to_cache, Account, FetchedHeader, ACCOUNTS_SCHEMA};

        let conn = rusqlite::Connection::open_in_memory().expect("open in-memory sqlite");
        conn.execute_batch(ACCOUNTS_SCHEMA).expect("create schema");
        conn.execute(
            "INSERT INTO accounts (id, provider, email, display_name, imap_host, imap_port, \
             imap_security, smtp_host, smtp_port, smtp_security, imap_username, smtp_username, \
             preset_variant, auth_type, color) VALUES (7, 'gmail', 'a@example.com', '', \
             'imap.gmail.com', 993, 'implicit-tls', 'smtp.gmail.com', 587, 'starttls', \
             'a@example.com', 'a@example.com', 'gmail', 'oauth2', '#EA4335')",
            [],
        )
        .expect("insert test account row");

        let account = Account {
            id: 7,
            provider: "gmail".into(),
            email: "a@example.com".into(),
            display_name: String::new(),
            imap_host: "imap.gmail.com".into(),
            imap_port: 993,
            imap_security: "implicit-tls".into(),
            smtp_host: "smtp.gmail.com".into(),
            smtp_port: 587,
            smtp_security: "starttls".into(),
            imap_username: "a@example.com".into(),
            smtp_username: "a@example.com".into(),
            preset_variant: "gmail".into(),
            auth_type: "oauth2".into(),
            color: "#EA4335".into(),
        };
        let header = |uid: u32| FetchedHeader {
            uid,
            subject: format!("Subject {uid}"),
            from_name: Some("Sender".into()),
            from_addr: Some("sender@example.com".into()),
            message_id: Some(format!("m{uid}@example.com")),
            date: None,
            timestamp: Some(uid as i64),
            unread: true,
            flagged: false,
            flagged_only: false,
        };
        let count = |conn: &rusqlite::Connection| -> i64 {
            conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))
                .unwrap()
        };

        // First sync: 2 new messages, last_uid advances to 11.
        let (fetched, last) =
            apply_sync_to_cache(&conn, &account, "INBOX", "inbox", Some(111), 2, &[header(10), header(11)], None, None)
                .expect("apply first sync");
        assert_eq!((fetched, last), (2, 11));
        assert_eq!(count(&conn), 2);

        // Re-applying the same UIDs dedupes (upsert), last_uid unchanged.
        let (fetched, last) =
            apply_sync_to_cache(&conn, &account, "INBOX", "inbox", Some(111), 2, &[header(10), header(11)], None, None)
                .expect("apply duplicate sync");
        assert_eq!((fetched, last), (2, 11));
        assert_eq!(count(&conn), 2);

        // Incremental: one newer UID.
        let (fetched, last) =
            apply_sync_to_cache(&conn, &account, "INBOX", "inbox", Some(111), 3, &[header(12)], None, None)
                .expect("apply incremental sync");
        assert_eq!((fetched, last), (1, 12));
        assert_eq!(count(&conn), 3);

        // External star: uid 11 starred in webmail while already cached —
        // the server FLAGGED set alone (no header refetch) must set its flag.
        let flagged_now: std::collections::HashSet<u32> = [11].into_iter().collect();
        apply_sync_to_cache(
            &conn, &account, "INBOX", "inbox", Some(111), 3, &[],
            Some(&flagged_now), None,
        )
        .expect("apply external star");
        let flag11: i64 = conn
            .query_row(
                "SELECT is_flagged FROM messages WHERE mailbox_id = 1 AND uid = 11",
                [],
                |r| r.get(0),
            )
            .expect("query uid 11 flag");
        assert_eq!(flag11, 1);

        // Deletion reconciliation: uid 11 expunged server-side (webmail)
        // disappears from the cache on the next reconciling sync.
        let server_uids: std::collections::HashSet<u32> = [10, 12].into_iter().collect();
        apply_sync_to_cache(
            &conn, &account, "INBOX", "inbox", Some(111), 2, &[], None,
            Some(&server_uids),
        )
        .expect("apply reconciliation");
        assert_eq!(count(&conn), 2);

        // UIDVALIDITY change resets the mailbox cache.
        let (fetched, last) =
            apply_sync_to_cache(&conn, &account, "INBOX", "inbox", Some(222), 1, &[header(20)], None, None)
                .expect("apply after uidvalidity reset");
        assert_eq!((fetched, last), (1, 20));
        assert_eq!(count(&conn), 1);
    }

    #[test]
    fn notification_cursor_baselines_then_reports_only_new_mail() {
        use super::{
            apply_sync_to_cache, take_new_mail_notice, Account, FetchedHeader, ACCOUNTS_SCHEMA,
        };

        let conn = rusqlite::Connection::open_in_memory().expect("open in-memory sqlite");
        conn.execute_batch(ACCOUNTS_SCHEMA).expect("create schema");
        conn.execute(
            "INSERT INTO accounts (id, provider, email, display_name, imap_host, imap_port, \
             imap_security, smtp_host, smtp_port, smtp_security, imap_username, smtp_username, \
             preset_variant, auth_type, color) VALUES (7, 'gmail', 'a@example.com', '', \
             'imap.gmail.com', 993, 'implicit-tls', 'smtp.gmail.com', 587, 'starttls', \
             'a@example.com', 'a@example.com', 'gmail', 'oauth2', '#EA4335')",
            [],
        )
        .expect("insert test account row");

        let account = Account {
            id: 7,
            provider: "gmail".into(),
            email: "a@example.com".into(),
            display_name: String::new(),
            imap_host: "imap.gmail.com".into(),
            imap_port: 993,
            imap_security: "implicit-tls".into(),
            smtp_host: "smtp.gmail.com".into(),
            smtp_port: 587,
            smtp_security: "starttls".into(),
            imap_username: "a@example.com".into(),
            smtp_username: "a@example.com".into(),
            preset_variant: "gmail".into(),
            auth_type: "oauth2".into(),
            color: "#EA4335".into(),
        };
        let header = |uid: u32, subject: &str| FetchedHeader {
            uid,
            subject: subject.into(),
            from_name: Some("Sender".into()),
            from_addr: Some("sender@example.com".into()),
            message_id: Some(format!("m{uid}@example.com")),
            date: None,
            timestamp: Some(uid as i64),
            unread: true,
            flagged: false,
            flagged_only: false,
        };

        apply_sync_to_cache(
            &conn,
            &account,
            "INBOX",
            "inbox",
            Some(111),
            2,
            &[header(10, "Old"), header(11, "Older")],
            None,
            None,
        )
        .expect("apply baseline sync");
        // First call only records the baseline: existing unread mail must
        // not flood the user on the first launch after an update.
        assert!(take_new_mail_notice(&conn, 7)
            .expect("baseline notice")
            .is_none());
        assert!(take_new_mail_notice(&conn, 7)
            .expect("repeat notice")
            .is_none());

        apply_sync_to_cache(
            &conn,
            &account,
            "INBOX",
            "inbox",
            Some(111),
            4,
            &[header(12, "Fresh one"), header(13, "Fresh two")],
            None,
            None,
        )
        .expect("apply new mail");
        let notice = take_new_mail_notice(&conn, 7)
            .expect("notice for new mail")
            .expect("new mail must produce a notice");
        assert_eq!(notice.count, 2);
        assert_eq!(notice.newest_uid, 13);
        assert_eq!(notice.sender, "Sender");
        assert_eq!(notice.subject, "Fresh two");
        // Advancing the cursor prevents duplicate toasts from concurrent
        // sync paths (IDLE watcher, silent poll, mail-changed targeted sync).
        assert!(take_new_mail_notice(&conn, 7)
            .expect("second notice")
            .is_none());

        // A UIDVALIDITY reset rebaselines instead of comparing unrelated
        // UID sequences, then the next arrival notifies again.
        apply_sync_to_cache(
            &conn,
            &account,
            "INBOX",
            "inbox",
            Some(222),
            1,
            &[header(20, "Rebuilt")],
            None,
            None,
        )
        .expect("apply uidvalidity reset");
        assert!(take_new_mail_notice(&conn, 7)
            .expect("rebaseline notice")
            .is_none());
        apply_sync_to_cache(
            &conn,
            &account,
            "INBOX",
            "inbox",
            Some(222),
            2,
            &[header(21, "After rebuild")],
            None,
            None,
        )
        .expect("apply after reset");
        let notice = take_new_mail_notice(&conn, 7)
            .expect("notice after reset")
            .expect("mail after UIDVALIDITY reset must notify");
        assert_eq!(notice.count, 1);
        assert_eq!(notice.newest_uid, 21);
    }

    #[test]
    fn activation_uris_parse() {
        use super::{parse_activation, Activation};

        assert_eq!(
            parse_activation("onemail://open?messageId=123"),
            Some(Activation::OpenMessage(123))
        );
        assert_eq!(
            parse_activation("onemail://open/?messageId=42"),
            Some(Activation::OpenMessage(42))
        );
        assert_eq!(
            parse_activation("onemail://copy-code?code=654321"),
            Some(Activation::CopyCode("654321".into()))
        );
        assert_eq!(parse_activation("onemail://open"), None);
        assert_eq!(parse_activation("https://example.com"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_toast_xml_has_launch_sound_and_action() {
        use super::{toast_file_uri, windows_toast_xml};

        assert_eq!(
            toast_file_uri(r"C:\Users\A B\icon.png"),
            "file:///C:/Users/A%20B/icon.png"
        );
        let xml = windows_toast_xml("New mail from A & B", "Subject <x>", 77, Some("123456"));
        assert!(xml.contains(r#"launch="onemail://open?messageId=77""#));
        assert!(xml.contains(r#"activationType="protocol""#));
        assert!(xml.contains(r#"src="ms-winsoundevent:Notification.Mail""#));
        assert!(xml.contains(r#"arguments="onemail://copy-code?code=123456""#));
        assert!(xml.contains("A &amp; B"));
        assert!(xml.contains("Subject &lt;x&gt;"));
    }

    #[test]
    fn badge_overlay_renders_disc_number_and_transparent_corner() {
        let px = super::badge_rgba(3);
        assert_eq!(px.len(), 48 * 48 * 4);
        let at = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 48 + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(47, 0), [0, 0, 0, 0], "corner stays transparent");
        assert_eq!(at(24, 8), [233, 79, 55, 255], "disc is accent red");
        let has_dark = |px: &[u8]| {
            (0..48).any(|y| {
                (0..48).any(|x| {
                    let i = (y * 48 + x) * 4;
                    px[i..i + 4] == [0, 0, 0, 255]
                })
            })
        };
        assert!(has_dark(&px), "black digit pixels exist");

        // 99 still shows its number; 100+ is only the red disc.
        assert!(has_dark(&super::badge_rgba(99)));
        let px100 = super::badge_rgba(100);
        assert_eq!(px100.len(), px.len());
        assert!(!has_dark(&px100), "100+ must not draw a number");

        // Padding: the number's dark pixels (two-digit worst case) stay
        // well inside the disc, clear of its edge.
        let px2 = super::badge_rgba(81);
        for y in 0..48usize {
            for x in 0..48usize {
                let i = (y * 48 + x) * 4;
                let (r, g, b, a) = (px2[i], px2[i + 1], px2[i + 2], px2[i + 3]);
                if a > 0 && r < 60 && g < 60 && b < 60 {
                    assert!(
                        (1..47).contains(&x) && (1..47).contains(&y),
                        "digit pixel at ({x}, {y}) too close to disc edge"
                    );
                }
            }
        }
    }

    #[test]
    fn otp_extraction_finds_codes_and_rejects_dates_amounts() {
        use super::extract_otp_code;
        assert_eq!(
            extract_otp_code("Your verification code is 483920. It expires in 10 minutes."),
            Some("483920".to_string())
        );
        assert_eq!(
            extract_otp_code("OTP: 4821\nDo not share."),
            Some("4821".to_string())
        );
        assert_eq!(
            extract_otp_code("Enter code 48 39 20 to continue"),
            Some("483920".to_string())
        );
        // Dates and amounts with code-ish context should not win.
        assert_eq!(
            extract_otp_code("On 12/07/2026 your verification code is 7392. Total $1,240.00"),
            Some("7392".to_string())
        );
        // No keyword, no code.
        assert_eq!(extract_otp_code("Meeting at 12345 Main Street, room 2024"), None);
        assert_eq!(extract_otp_code("Invoice 8841 due 2026-01-15"), None);
        assert_eq!(extract_otp_code("Your login PIN is 905317. Valid for 5 minutes."), Some("905317".to_string()));
    }

    #[test]
    fn snippet_collapses_whitespace_and_truncates() {
        use super::make_snippet;
        assert_eq!(make_snippet("  hello \n\t world  "), "hello world");
        let long = "word ".repeat(100);
        let s = make_snippet(&long);
        assert!(s.ends_with('…'));
        assert!(s.chars().count() <= 161);
    }

    #[test]
    fn inline_images_resolve_to_data_uris_and_are_not_listed_as_attachments() {
        use super::parse_full_message;

        let raw = concat!(
            "From: a@example.com\r\n",
            "To: b@example.com\r\n",
            "Subject: T\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"B\"\r\n",
            "\r\n",
            "--B\r\n",
            "Content-Type: multipart/related; boundary=\"R\"\r\n",
            "\r\n",
            "--R\r\n",
            "Content-Type: text/html\r\n",
            "\r\n",
            "<p>Hi <img src=\"cid:img1\"></p>\r\n",
            "--R\r\n",
            "Content-Type: image/png\r\n",
            "Content-ID: <img1>\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "iVBORw0KGgo=\r\n",
            "--R--\r\n",
            "--B\r\n",
            "Content-Type: text/plain; name=\"notes.txt\"\r\n",
            "Content-Disposition: attachment; filename=\"notes.txt\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "aGVsbG8=\r\n",
            "--B--\r\n",
        );

        let parsed = parse_full_message(raw.as_bytes()).expect("parse full message");
        let html = parsed.body_html.expect("html body");
        assert!(
            html.contains("data:image/png;base64,iVBORw0KGgo="),
            "cid image should be inlined as a data URI, got: {html}"
        );
        assert!(!html.contains("cid:img1"));
        assert_eq!(parsed.attachments.len(), 1, "only the real file attachment is listed");
        assert_eq!(parsed.attachments[0].filename, "notes.txt");
        assert_eq!(parsed.attachments[0].mime, "text/plain");
        assert_eq!(parsed.attachments[0].bytes, b"hello");
    }

    #[test]
    fn forward_attachments_encode_fitting_files_and_skip_oversized_ones() {
        use super::{prepare_forward_attachments_with_cap, ParsedAttachment};

        let attachments = vec![
            ParsedAttachment {
                filename: "notes.txt".into(),
                mime: "text/plain".into(),
                bytes: b"hello".to_vec(),
            },
            ParsedAttachment {
                filename: "huge.bin".into(),
                mime: "application/octet-stream".into(),
                bytes: vec![1u8; 9],
            },
            ParsedAttachment {
                filename: "tiny.bin".into(),
                mime: "application/octet-stream".into(),
                bytes: vec![2u8; 2],
            },
        ];
        // Cap of 7 bytes: notes (5) + tiny (2) fit, huge (9) is skipped.
        let prepared = prepare_forward_attachments_with_cap(&attachments, 7);
        assert_eq!(prepared.attachments.len(), 2);
        assert_eq!(prepared.attachments[0].index, 0);
        assert_eq!(prepared.attachments[0].filename, "notes.txt");
        assert_eq!(prepared.attachments[0].mime, "text/plain");
        assert_eq!(prepared.attachments[0].size, 5);
        assert_eq!(prepared.attachments[1].index, 2);
        assert_eq!(prepared.attachments[1].filename, "tiny.bin");
        assert_eq!(prepared.skipped.len(), 1);
        assert_eq!(prepared.skipped[0].filename, "huge.bin");
        assert_eq!(prepared.skipped[0].size, 9);
        use base64::Engine as _;
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(&prepared.attachments[0].data_base64)
                .expect("decode forwarded attachment"),
            b"hello"
        );
    }

    #[test]
    fn fts_index_tracks_inserts_updates_and_deletes() {
        let conn = rusqlite::Connection::open_in_memory().expect("open in-memory db");
        conn.execute_batch(super::ACCOUNTS_SCHEMA)
            .expect("create schema");
        conn.execute(
            "INSERT INTO accounts (id, provider, email, display_name, imap_host, imap_port, \
             imap_security, smtp_host, smtp_port, smtp_security, imap_username, smtp_username, \
             preset_variant, auth_type, color) VALUES (1, 'gmail', 'a@example.com', '', \
             'imap.gmail.com', 993, 'implicit-tls', 'smtp.gmail.com', 465, 'implicit-tls', \
             'a@example.com', 'a@example.com', '', 'oauth2', '#fff')",
            [],
        )
        .expect("insert account");
        conn.execute(
            "INSERT INTO mailboxes (id, account_id, name, folder) VALUES (1, 1, 'INBOX', 'inbox')",
            [],
        )
        .expect("insert mailbox");
        let insert = |subject: &str, body: Option<&str>| {
            conn.execute(
                "INSERT INTO messages (account_id, mailbox_id, uid, subject, from_name, from_addr, body_text) \
                 VALUES (1, 1, ?1, ?2, 'Sender', 's@example.com', ?3)",
                rusqlite::params![subject.len() as i64, subject, body],
            )
            .expect("insert message");
            conn.last_insert_rowid()
        };
        let id1 = insert("Quarterly zebra report", Some("numbers and charts"));
        let _id2 = insert("Hello there", Some("a friendly note"));

        let hits = |term: &str| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM messages_fts WHERE messages_fts MATCH ?1",
                rusqlite::params![format!("\"{term}\"*")],
                |r| r.get(0),
            )
            .expect("fts match")
        };
        assert_eq!(hits("zebra"), 1);
        assert_eq!(hits("friendly"), 1);
        assert_eq!(hits("absent"), 0);

        // Body update re-indexes, delete removes the entry (via triggers).
        conn.execute(
            "UPDATE messages SET body_text = 'zebras everywhere' WHERE id = ?1",
            rusqlite::params![id1],
        )
        .expect("update body");
        assert_eq!(hits("charts"), 0);
        assert_eq!(hits("zebras"), 1);
        conn.execute("DELETE FROM messages WHERE id = ?1", rusqlite::params![id1])
            .expect("delete message");
        assert_eq!(hits("zebras"), 0);
    }
}

// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
/// Windows 11 EcoQoS throttles minimized/background desktop apps (CPU +
/// timer delays), which starves the IDLE watchers and badge updates while
/// the window is minimized — mail then only appears on foreground. Opt the
/// process out: control execution-speedup + ignore-timers masking, both
/// disabled (StateMask = 0). Masks per winnt.h (not named in windows 0.62).
#[cfg(windows)]
fn disable_power_throttling() {
    use windows::Win32::System::Threading::*;
    unsafe {
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: 0x0000_0001 | 0x0000_0002,
            StateMask: 0,
        };
        let _ = SetProcessInformation(
            GetCurrentProcess(),
            ProcessPowerThrottling,
            &state as *const _ as *const core::ffi::c_void,
            core::mem::size_of_val(&state) as u32,
        );
    }
}

/// Registers the `onemail:` protocol so toast clicks (including from the
/// Action Center) launch the app with the activation URI. Windows only
/// reports in-process toast clicks while the toast is on screen, so the
/// protocol route is what makes Action Center clicks open the message.
#[cfg(windows)]
fn register_toast_protocol(exe: &std::path::Path) {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::*;
    unsafe {
        let set_sz = |hk: HKEY, name: &str, value: &str| {
            let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
            let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
            let name_wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            let _ = RegSetValueExW(
                hk,
                PCWSTR(name_wide.as_ptr()),
                None,
                REG_SZ,
                Some(&bytes),
            );
        };
        let mut hk = HKEY::default();
        let subkey: Vec<u16> = r"SOFTWARE\Classes\onemail"
            .encode_utf16()
            .chain([0])
            .collect();
        if RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), &mut hk).is_ok() {
            set_sz(hk, "", "URL:One Mail");
            set_sz(hk, "URL Protocol", "");
            let _ = RegCloseKey(hk);
        }
        let mut cmd = HKEY::default();
        let subkey: Vec<u16> = r"SOFTWARE\Classes\onemail\shell\open\command"
            .encode_utf16()
            .chain([0])
            .collect();
        if RegCreateKeyW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), &mut cmd).is_ok() {
            set_sz(cmd, "", &format!("\"{}\" \"%1\"", exe.display()));
            let _ = RegCloseKey(cmd);
        }
    }
}

/// Windows toast identity: unpackaged apps only get their name/icon in
/// notifications when a Start Menu shortcut carrying our AppUserModelID
/// exists (otherwise notify-rust falls back to a PowerShell-attributed
/// toast). Sets the process AUMID and ensures that shortcut (creating it,
/// or stamping the AUMID onto an existing One Mail link).
#[cfg(windows)]
fn ensure_notification_identity() {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    // PKEY_AppUserModel_ID (fmtid 9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3, pid 5)
    let app_id_key = windows::Win32::Foundation::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, SetCurrentProcessExplicitAppUserModelID, ShellLink};
    use windows::core::Interface as _;

    const APP_ID: &str = "com.local.onemail";

    // Registry AUMID registration (the toast crate's unpackaged-app
    // pattern): HKCU\SOFTWARE\Classes\AppUserModelId\<id> with
    // DisplayName/IconUri gives installed builds the right toast name+icon.
    unsafe {
        use windows::Win32::System::Registry::*;
        let subkey: Vec<u16> = r"SOFTWARE\Classes\AppUserModelId\com.local.onemail"
            .encode_utf16()
            .chain([0])
            .collect();
        let mut hk = HKEY::default();
        if RegCreateKeyW(
            HKEY_CURRENT_USER,
            windows::core::PCWSTR(subkey.as_ptr()),
            &mut hk,
        )
        .is_ok()
        {
            let set_sz = |name: &str, value: &str| {
                let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
                let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
                let name_wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
                let _ = RegSetValueExW(
                    hk,
                    windows::core::PCWSTR(name_wide.as_ptr()),
                    None,
                    REG_SZ,
                    Some(&bytes),
                );
            };
            set_sz("DisplayName", "One Mail");
            // Toast icons are read from IconUri, which must be an image
            // file (pointing it at the exe shows no icon, unlike the
            // shortcut). Use the dedicated high-contrast 16 px variant:
            // the normal app icon's dark tile vanishes against a dark
            // toast, leaving only a tiny bow-tie visible.
            if let Some(appdata) = std::env::var_os("APPDATA") {
                let dir = std::path::Path::new(&appdata).join("com.local.onemail");
                if std::fs::create_dir_all(&dir).is_ok() {
                    let bytes = include_bytes!("../assets/toast-icon.png");
                    // Windows caches the toast icon per AUMID + file path, so
                    // rewriting the same filename after an artwork change
                    // keeps showing the old image until Explorer restarts.
                    // A content hash in the filename makes every new icon a
                    // new cache entry, picked up by the first notification.
                    let mut hash = 0xcbf2_9ce4_8422_2325u64;
                    for &byte in bytes.iter() {
                        hash ^= u64::from(byte);
                        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
                    }
                    let icon_path = dir.join(format!("toast-icon-{hash:016x}.png"));
                    let stale = std::fs::read(&icon_path)
                        .map(|existing| existing != bytes)
                        .unwrap_or(true);
                    if stale {
                        let _ = std::fs::write(&icon_path, bytes);
                    }
                    if icon_path.exists() {
                        let _ = TOAST_ICON_PATH.set(icon_path.to_string_lossy().into_owned());
                    }
                    // Drop the unversioned file written by 1.0.4 and older.
                    let legacy = dir.join("toast-icon.png");
                    if legacy != icon_path {
                        let _ = std::fs::remove_file(&legacy);
                    }
                    set_sz("IconUri", &icon_path.to_string_lossy());
                }
            }
            set_sz("IconBackgroundColor", "0");
            let _ = RegCloseKey(hk);
        }
    }

    unsafe {
        let wide_app_id: Vec<u16> = APP_ID.encode_utf16().chain([0]).collect();
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide_app_id.as_ptr()));

        let Some(appdata) = std::env::var_os("APPDATA") else {
            return;
        };
        let programs = std::path::Path::new(&appdata)
            .join(r"Microsoft\Windows\Start Menu\Programs");
        if std::fs::create_dir_all(&programs).is_err() {
            return;
        }
        let shortcut_path = programs.join("One Mail.lnk");
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        register_toast_protocol(&exe);

        let _ = windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        );
        let work = (|| -> windows::core::Result<()> {
            let link: IShellLinkW = windows::Win32::System::Com::CoCreateInstance(
                &ShellLink,
                None,
                windows::Win32::System::Com::CLSCTX_INPROC_SERVER,
            )?;
            let path_wide: Vec<u16> =
                shortcut_path.to_string_lossy().encode_utf16().chain([0]).collect();
            let persist: windows::Win32::System::Com::IPersistFile = link.cast()?;
            if shortcut_path.exists() {
                persist.Load(
                    PCWSTR(path_wide.as_ptr()),
                    windows::Win32::System::Com::STGM_READWRITE,
                )?;
            } else {
                let exe_str = exe.to_string_lossy().into_owned();
                link.SetPath(&windows::core::BSTR::from(exe_str.clone()))?;
                link.SetIconLocation(&windows::core::BSTR::from(exe_str), 0)?;
                link.SetDescription(&windows::core::BSTR::from("One Mail"))?;
            }
            let store: IPropertyStore = link.cast()?;
            let mut pv = PROPVARIANT::default();
            let mut inner = windows::Win32::System::Com::StructuredStorage::PROPVARIANT_0_0::default();
            inner.vt = VT_LPWSTR;
            // PROPVARIANT drop calls PropVariantClear, which frees the
            // VT_LPWSTR pointer with CoTaskMemFree — so the string MUST be
            // CoTaskMem-allocated (pointing it at a Rust Vec corrupts the heap).
            let mem = windows::Win32::System::Com::CoTaskMemAlloc(
                wide_app_id.len() * core::mem::size_of::<u16>(),
            ) as *mut u16;
            if mem.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            std::ptr::copy_nonoverlapping(wide_app_id.as_ptr(), mem, wide_app_id.len());
            std::ptr::write(
                &mut inner.Anonymous.pwszVal,
                windows::core::PWSTR(mem),
            );
            std::ptr::write(
                &mut pv.Anonymous,
                windows::Win32::System::Com::StructuredStorage::PROPVARIANT_0 {
                    Anonymous: core::mem::ManuallyDrop::new(inner),
                },
            );
            store.SetValue(&app_id_key, &pv)?;
            persist.Save(PCWSTR(path_wide.as_ptr()), true)?;
            Ok(())
        })();
        let _ = work;
        windows::Win32::System::Com::CoUninitialize();
    }
}

/// WebKitGTK's DMA-BUF renderer aborts on native Wayland with the NVIDIA
/// driver ("Gdk-Message: Error 71 (Protocol error) dispatching to Wayland
/// display", WebKit bug 280210): it requests explicit-sync buffers without
/// an acquire point, so strict compositors close the connection before the
/// first frame. Falling back to shared-memory buffers fixes startup. Only
/// applied for NVIDIA on Wayland; an explicit `WEBKIT_DISABLE_DMABUF_RENDERER`
/// value (including `0`) always wins so users can opt back in.
#[cfg(target_os = "linux")]
fn apply_linux_webview_workaround() {
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some() {
        return;
    }
    // X11/XWayland does not use the Wayland explicit-sync path.
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    if std::env::var("GDK_BACKEND").is_ok_and(|backend| backend == "x11") {
        return;
    }
    // Loaded by the proprietary and open NVIDIA kernel modules; nouveau
    // uses a different module and does not hit this bug.
    if !std::path::Path::new("/sys/module/nvidia").exists() {
        return;
    }
    // SAFETY: called at the top of `run`, before Tauri or GTK starts any
    // thread that could read the environment concurrently.
    unsafe {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    eprintln!(
        "one-mail: NVIDIA Wayland detected; set WEBKIT_DISABLE_DMABUF_RENDERER=1"
    );
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    apply_linux_webview_workaround();
    #[cfg(windows)]
    disable_power_throttling();
    #[cfg(windows)]
    ensure_notification_identity();
    tauri::Builder::default()
        // Single-instance first: a second launch focuses the running
        // (possibly tray-hidden) window instead of spawning a duplicate
        // process with competing IDLE watchers and DB locks.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            use tauri::Manager as _;
            // A toast activation arrives as a second process launched through
            // the `onemail:` protocol. "Copy code" is a background action and
            // must not bring the window forward; only opening a message (or a
            // normal second launch) focuses the app.
            match argv.iter().find_map(|arg| parse_activation(arg)) {
                Some(Activation::CopyCode(code)) => copy_otp_code(app, code),
                Some(Activation::OpenMessage(id)) => open_message(app, id),
                None => {
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--autostart"]),
        ))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            use tauri::Manager as _;
            let dir = app.path().app_data_dir().expect("app data dir");
            std::fs::create_dir_all(&dir).expect("create app data dir");
            let conn = rusqlite::Connection::open(dir.join("one-mail.db"))
                .expect("open one-mail.db");
            let fts_existed: bool = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'messages_fts'",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .map(|n| n > 0)
                .unwrap_or(false);
            conn.execute_batch(ACCOUNTS_SCHEMA).expect("create accounts schema");
            // Phase 5 migrations for databases created before the new columns.
            if !table_has_column(&conn, "mailboxes", "folder").unwrap_or(true) {
                conn.execute(
                    "ALTER TABLE mailboxes ADD COLUMN folder TEXT NOT NULL DEFAULT 'inbox'",
                    [],
                )
                .expect("add mailboxes.folder");
            }
            if !table_has_column(&conn, "messages", "is_flagged").unwrap_or(true) {
                conn.execute(
                    "ALTER TABLE messages ADD COLUMN is_flagged INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .expect("add messages.is_flagged");
            }
            if !table_has_column(&conn, "messages", "flagged_only").unwrap_or(true) {
                conn.execute(
                    "ALTER TABLE messages ADD COLUMN flagged_only INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .expect("add messages.flagged_only");
                // One-time backfill: flagged rows fetched before this column
                // existed that sit outside the newest-50 window of their
                // mailbox are window-external extras — hide them from folder
                // lists (they still show in Starred/Search).
                let _ = conn.execute(
                    "UPDATE messages SET flagged_only = 1 \
                     WHERE is_flagged = 1 AND ( \
                     SELECT COUNT(*) FROM messages m2 \
                     WHERE m2.mailbox_id = messages.mailbox_id \
                     AND (m2.timestamp > messages.timestamp \
                     OR (m2.timestamp = messages.timestamp AND m2.id > messages.id)) \
                     ) >= 50",
                    [],
                );
            }
            if !fts_existed {
                let _ = conn.execute(
                    "INSERT INTO messages_fts(messages_fts) VALUES('rebuild')",
                    [],
                );
            }
            // Duplicate-account cleanup: keep the lowest id per
            // (provider, email), remove later duplicates (+ their secrets).
            {
                let dup_ids: Vec<i64> = conn
                    .prepare(
                        "SELECT a2.id FROM accounts a1 JOIN accounts a2 \
                         ON a1.provider = a2.provider AND a1.email = a2.email AND a2.id > a1.id",
                    )
                    .and_then(|mut stmt| {
                        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
                        let mut ids = Vec::new();
                        for r in rows {
                            ids.push(r?);
                        }
                        Ok(ids)
                    })
                    .unwrap_or_default();
                for dup_id in &dup_ids {
                    delete_secret(*dup_id);
                    let _ = conn.execute(
                        "DELETE FROM messages WHERE account_id = ?1",
                        rusqlite::params![dup_id],
                    );
                    let _ = conn.execute(
                        "DELETE FROM mailboxes WHERE account_id = ?1",
                        rusqlite::params![dup_id],
                    );
                    let _ = conn.execute(
                        "DELETE FROM accounts WHERE id = ?1",
                        rusqlite::params![dup_id],
                    );
                }
                if !dup_ids.is_empty() {
                    eprintln!("[startup] removed {} duplicate account(s)", dup_ids.len());
                }
            }
            // Orphan cleanup: rows whose account was deleted mid-sync by a
            // racing apply (pre-guard) — remove once at startup.
            let _ = conn.execute(
                "DELETE FROM messages WHERE account_id NOT IN (SELECT id FROM accounts)",
                [],
            );
            let _ = conn.execute(
                "DELETE FROM mailboxes WHERE account_id NOT IN (SELECT id FROM accounts)",
                [],
            );
            app.manage(DbState {
                conn: Mutex::new(conn),
            });
            app.manage(WatchState {
                started: Mutex::new(std::collections::HashSet::new()),
            });
            app.manage(NotifyState {
                lock: tokio::sync::Mutex::new(()),
            });
            app.manage(PendingOpen {
                message_id: Mutex::new(None),
            });
            // Cold start from a toast click: Windows launched us through the
            // `onemail:` protocol, so the URI is in our own argv. Opening a
            // message is parked for the webview (not listening yet) to drain
            // on mount. "Copy code" is a background action: copy it and exit
            // without showing the mail window.
            if let Some(uri) = std::env::args().find(|arg| arg.starts_with("onemail:")) {
                if let Some(Activation::CopyCode(code)) = parse_activation(&uri) {
                    copy_otp_code(app.handle(), code);
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.hide();
                    }
                    app.handle().exit(0);
                    return Ok(());
                }
                handle_activation(app.handle(), &uri);
            }
            // Force the window (title bar / Alt+Tab / taskbar) to use the
            // bundled real app icon instead of any dev/exe-resource default.
            if let Some(icon) = app.default_window_icon().cloned() {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_icon(icon);
                }
            }
            // Notification actions: body tap -> focus + open that exact
            // message (id in toast extra); "Copy code" button -> clipboard.
            {
                use tauri_plugin_notification::NotificationExt as _;
                if let Err(e) =
                    app.notification()
                        .register_action_types(vec![
                            tauri_plugin_notification::ActionType::builder("otp")
                                .actions(vec![
                                    tauri_plugin_notification::Action::builder(
                                        "copy-code",
                                        "Copy code",
                                    )
                                    .build(),
                                ])
                                .build(),
                        ])
                {
                    // Not fatal: toasts still show, just without the button.
                    eprintln!("[notify] action type registration failed: {e}");
                }
                let handle = app.handle().clone();
                let _ = app.notification().on_action(move |performed| {
                    use tauri::Emitter as _;
                    let extra = performed.notification().map(|n| n.extra().clone());
                    if performed.action_id() == "copy-code" {
                        if let Some(code) = extra
                            .as_ref()
                            .and_then(|e| e.get("code"))
                            .and_then(|v| v.as_str())
                        {
                            let code = code.to_string();
                            match arboard::Clipboard::new()
                                .and_then(|mut cb| cb.set_text(code.clone()))
                            {
                                Ok(()) => {
                                    eprintln!("[notify] copied OTP code to clipboard");
                                    let _ = handle.emit("otp-copied", code);
                                }
                                Err(e) => {
                                    eprintln!("[notify] clipboard copy failed: {e}")
                                }
                            }
                        }
                        return;
                    }
                    let Some(mid) = extra
                        .as_ref()
                        .and_then(|e| e.get("messageId"))
                        .and_then(|v| v.as_i64())
                    else {
                        return;
                    };
                    if let Some(window) = handle.get_webview_window("main") {
                        let _ = window.unminimize();
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                    let _ = handle.emit("open-message", mid);
                });
            }
            // Close-to-tray setting (persisted in meta; default on).
            {
                let close_to_tray = app
                    .try_state::<DbState>()
                    .and_then(|db| {
                        db.conn.lock().ok().and_then(|conn| {
                            conn.query_row(
                                "SELECT value FROM meta WHERE key = 'close_to_tray'",
                                [],
                                |r| r.get::<_, String>(0),
                            )
                            .ok()
                        })
                    })
                    .map(|v| v != "0")
                    .unwrap_or(true);
                if let Some(state) = app.try_state::<AppState>() {
                    if let Ok(mut slot) = state.close_to_tray.lock() {
                        *slot = close_to_tray;
                    }
                }
            }
            // System tray: Open (focus) / Exit (real quit). The close button
            // hides to this tray when close_to_tray is on (WhatsApp-style).
            {
                use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
                use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
                let open_item = MenuItem::with_id(app, "open", "Open One Mail", true, None::<&str>);
                let quit_item = MenuItem::with_id(app, "quit", "Exit", true, None::<&str>);
                if let (Ok(open_item), Ok(sep), Ok(quit_item)) = (
                    open_item,
                    PredefinedMenuItem::separator(app),
                    quit_item,
                ) {
                    if let Ok(menu) = Menu::with_items(app, &[&open_item, &sep, &quit_item]) {
                        let mut builder = TrayIconBuilder::new().tooltip("One Mail");
                        if let Some(icon) = app.default_window_icon().cloned() {
                            builder = builder.icon(icon);
                        }
                        let builder = builder
                            .menu(&menu)
                            .on_menu_event(|app, event| {
                                use tauri::Manager as _;
                                match event.id().as_ref() {
                                    "open" => {
                                        if let Some(w) = app.get_webview_window("main") {
                                            let _ = w.unminimize();
                                            let _ = w.show();
                                            let _ = w.set_focus();
                                        }
                                    }
                                    "quit" => app.exit(0),
                                    _ => {}
                                }
                            })
                            .on_tray_icon_event(|tray, event| {
                                if let TrayIconEvent::Click {
                                    button: MouseButton::Left,
                                    ..
                                } = event
                                {
                                    use tauri::Manager as _;
                                    let app = tray.app_handle();
                                    if let Some(w) = app.get_webview_window("main") {
                                        let _ = w.unminimize();
                                        let _ = w.show();
                                        let _ = w.set_focus();
                                    }
                                }
                            });
                        match builder.build(app) {
                            Ok(tray) => {
                                if let Some(st) = app.try_state::<TrayState>() {
                                    if let Ok(mut slot) = st.icon.lock() {
                                        *slot = Some(tray);
                                    }
                                }
                            }
                            Err(e) => eprintln!("[tray] failed to create tray icon: {e}"),
                        }
                    }
                }
            }
            // Launched by autostart (login): stay in the tray, no window.
            if std::env::args().any(|a| a == "--autostart") {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
            }
            Ok(())
        })
        .manage(AppState {
            pending: Mutex::new(None),
            cancel: Mutex::new(None),
            close_to_tray: Mutex::new(true),
        })
        .manage(TrayState {
            icon: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            fetch_gmail_headers,
            begin_google_sign_in,
            complete_google_sign_in,
            cancel_google_sign_in,
            begin_outlook_sign_in,
            complete_outlook_sign_in,
            cancel_outlook_sign_in,
            get_system_text_scale,
            google_auth_status,
            list_provider_presets,
            list_accounts,
            add_account,
            delete_account,
            test_connection_draft,
            test_connection_account,
            fetch_all_headers,
            get_cached_messages,
            get_unread_counts,
            search_messages,
            sync_all_accounts,
            refresh_all_progressively,
            sync_account_inbox,
            fetch_message_detail,
            prefetch_message_detail,
            set_message_read,
            set_message_flagged,
            move_message,
            start_live_watchers,
            take_pending_open_message,
            set_taskbar_badge,
            get_app_version,
            get_close_to_tray,
            get_update_mode,
            set_close_to_tray,
            save_attachment,
            fetch_forward_attachments,
            send_email
        ])
        // On regaining focus, tell the UI to re-read the cache: while the
        // window is minimized/unfocused the webview sleeps (timers and
        // event handlers stall), but the backend keeps syncing — this
        // makes the list catch up the instant the window comes back.
        .on_window_event(|window, event| {
            use tauri::Emitter as _;
            use tauri::Manager as _;
            match event {
                tauri::WindowEvent::Focused(true) => {
                    let _ = window.emit("app-focused", ());
                }
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    // Close button -> hide to tray (background) when the
                    // setting is on; the tray Exit menu is the real quit.
                    let app = window.app_handle();
                    let close_to_tray = app
                        .try_state::<AppState>()
                        .and_then(|s| s.close_to_tray.lock().ok().map(|v| *v))
                        .unwrap_or(false);
                    if close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                        // One-time hint so nobody wonders where the app went.
                        if let Some(db) = app.try_state::<DbState>() {
                            let already = db.conn.lock().map(|conn| {
                                conn.query_row(
                                    "SELECT value FROM meta WHERE key = 'tray_hint_shown'",
                                    [],
                                    |r| r.get::<_, String>(0),
                                )
                                .is_ok()
                            }).unwrap_or(true);
                            if !already {
                                if let Ok(conn) = db.conn.lock() {
                                    let _ = conn.execute(
                                        "INSERT OR REPLACE INTO meta (key, value) VALUES ('tray_hint_shown', '1')",
                                        [],
                                    );
                                }
                                use tauri_plugin_notification::NotificationExt as _;
                                let _ = app
                                    .notification()
                                    .builder()
                                    .title("One Mail is still running")
                                    .body("Click the tray icon to open it, or right-click it and choose Exit to quit.")
                                    .show();
                            }
                        }
                    }
                }
                _ => {}
            }
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
