import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  isPermissionGranted,
  requestPermission,
} from "@tauri-apps/plugin-notification";
import {
  disable as autostartDisable,
  enable as autostartEnable,
  isEnabled as autostartIsEnabled,
} from "@tauri-apps/plugin-autostart";
import { openUrl } from "@tauri-apps/plugin-opener";
import { check, type Update } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import { marked } from "marked";
import { THEMES, applyTheme, loadTheme, type ThemeId } from "./theme";
import {
  FONTS,
  applyFont,
  loadFont,
  type FontId,
} from "./fonts";
import "./App.css";

// --- Types mirroring src-tauri/src/lib.rs -----------------------------------

interface Account {
  id: number;
  provider: string;
  email: string;
  displayName: string;
  imapHost: string;
  imapPort: number;
  authType: string; // "password" | "oauth2"
  color: string;
}

type UpdateStatusKind =
  | "idle"
  | "checking"
  | "none"
  | "available"
  | "downloading"
  | "ready"
  | "error";

interface UpdateStatus {
  kind: UpdateStatusKind;
  message: string;
}

interface PresetVariant {
  value: string;
  label: string;
  imapHost: string;
  smtpHost: string;
}

interface ProviderPreset {
  id: string;
  label: string;
  imapHost: string;
  smtpHost: string;
  authType: string;
  defaultColor: string;
  variants: PresetVariant[];
}

interface UnifiedMessage {
  id: number;
  accountId: number;
  provider: string;
  email: string;
  color: string;
  uid: number | null;
  subject: string;
  fromName: string | null;
  fromAddr: string | null;
  date: string | null;
  timestamp: number | null;
  unread: boolean;
  snippet: string | null;
  folder: string; // logical folder: "inbox" | "sent" | "drafts" | "trash" | "archive"
  mailbox: string; // server mailbox name, e.g. "[Gmail]/Sent Mail"
  flagged: boolean;
}

interface AttachmentInfo {
  index: number;
  filename: string;
  size: number;
}

interface MessageDetail {
  id: number;
  accountId: number;
  provider: string;
  email: string;
  color: string;
  uid: number | null;
  subject: string;
  fromName: string | null;
  fromAddr: string | null;
  toAddrs: string | null;
  date: string | null;
  timestamp: number | null;
  isRead: boolean;
  flagged: boolean;
  folder: string;
  messageIdHeader: string | null;
  bodyText: string | null;
  bodyHtml: string | null;
  snippet: string | null;
  attachments: AttachmentInfo[];
}

interface AccountFetchError {
  accountId: number;
  email: string;
  message: string;
  /** Provider revoked/expired the OAuth token — offer Reconnect. */
  needsReauth: boolean;
}

interface AccountSyncStatus {
  accountId: number;
  email: string;
  fetched: number;
  lastUid: number;
}

interface SyncAllResult {
  synced: AccountSyncStatus[];
  errors: AccountFetchError[];
}

interface AccountUnreadCount {
  accountId: number;
  unread: number;
}

type ToastKind = "success" | "info" | "error";

interface Toast {
  id: number;
  kind: ToastKind;
  message: string;
  leaving?: boolean;
}

type TabId = "inbox" | "starred" | "sent" | "drafts" | "trash" | "archive";
const TABS: { id: TabId; label: string }[] = [
  { id: "inbox", label: "Inbox" },
  { id: "starred", label: "Starred" },
  { id: "sent", label: "Sent" },
  { id: "drafts", label: "Drafts" },
  { id: "trash", label: "Trash" },
  { id: "archive", label: "Archive" },
];

function SectionIcon({ id }: { id: TabId }) {
  const common = {
    className: "tab-icon",
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.8,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true,
  };
  switch (id) {
    case "inbox":
      return (
        <svg {...common}>
          <path d="M22 12h-6l-2 3h-4l-2-3H2" />
          <path d="M5.5 5h13L22 12v6a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-6z" />
        </svg>
      );
    case "starred":
      return (
        <svg {...common}>
          <path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z" />
        </svg>
      );
    case "sent":
      return (
        <svg {...common}>
          <path d="M22 2 11 13" />
          <path d="M22 2 15 22l-4-9-9-4z" />
        </svg>
      );
    case "drafts":
      return (
        <svg {...common}>
          <path d="M12 20h9" />
          <path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4z" />
        </svg>
      );
    case "trash":
      return (
        <svg {...common}>
          <path d="M3 6h18" />
          <path d="M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2" />
          <path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6" />
          <path d="M10 11v6M14 11v6" />
        </svg>
      );
    case "archive":
      return (
        <svg {...common}>
          <rect x="3" y="4" width="18" height="4" rx="1" />
          <path d="M5 8v11a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V8" />
          <path d="M10 12h4" />
        </svg>
      );
  }
}

const SETUP_STEPS: Record<string, string> = {
  gmail:
    "Gmail uses OAuth2: click “Sign in with Google” below first, then add the account — its refresh token goes to the OS keychain. No IMAP-enable step needed (always on for personal accounts).",
  zoho:
    "Zoho: first enable IMAP in Zoho Mail webmail (Settings → Mail Accounts → IMAP Access). Then pick your account type/region above. Password: your account password — or, only if two-factor authentication is enabled, an app-specific password from Zoho Accounts.",
  yahoo:
    "Yahoo: Account Security page → “Create app password” under External connections (not available for all accounts), then use that generated password here.",
  icloud:
    "iCloud: turn on two-factor authentication, then create an app-specific password at account.apple.com → Sign-In and Security → App-Specific Passwords. The IMAP username is derived automatically (name part before “@”).",
  outlook:
    "Outlook: first enable IMAP in Outlook.com settings (gear icon → Mail → Forwarding and IMAP → “Let devices and apps use IMAP” ON → Save). Then click “Sign in with Microsoft” below — there is no password to type; basic auth is disabled by Microsoft.",
};

const PROVIDER_ORDER = ["gmail", "zoho", "icloud", "yahoo", "outlook"];
// Providers not ready yet: shown disabled with a "Soon" mark (sidebar +
// Add Account dropdown) until their live setup is verified.
const COMING_SOON_PROVIDERS = new Set(["outlook", "yahoo"]);
const PROVIDER_LABELS: Record<string, string> = {
  gmail: "Gmail",
  zoho: "Zoho Mail",
  outlook: "Outlook",
  icloud: "iCloud Mail",
  yahoo: "Yahoo Mail",
};

/** OAuth command name for an account's provider. */
function oauthCommand(provider: string, step: "begin" | "complete" | "cancel") {
  const prefix = provider === "outlook" ? "outlook" : "google";
  return `${step}_${prefix}_sign_in`;
}

// --- Inline SVG icons (stroke style, accent-colored via CSS currentColor) ---

function LogoMark() {
  return (
    <svg className="logo-mark" viewBox="0 0 24 24" aria-hidden="true">
      <polygon points="1,4 11,12 1,20" />
      <polygon points="23,4 13,12 23,20" />
    </svg>
  );
}

function ProviderIcon({ id }: { id: string }) {
  const common = {
    className: `provider-icon provider-icon-${id}`,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.8,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true,
  };
  switch (id) {
    case "gmail":
      return (
        <svg {...common}>
          <path d="M3 5v14M21 5v14M3 6l9 6 9-6" />
        </svg>
      );
    case "zoho":
      return (
        <svg {...common}>
          <rect x="3" y="5" width="18" height="14" rx="2" />
          <path d="M3 7l9 6 9-6" />
        </svg>
      );
    case "outlook":
      return (
        <svg {...common}>
          <rect x="4" y="4" width="7" height="7" rx="1" />
          <rect x="13" y="4" width="7" height="7" rx="1" />
          <rect x="4" y="13" width="7" height="7" rx="1" />
          <rect x="13" y="13" width="7" height="7" rx="1" />
        </svg>
      );
    case "icloud":
      return (
        <svg {...common}>
          <path d="M17.5 19a4.5 4.5 0 0 0 0-9 6 6 0 0 0-11.5 1.5A4 4 0 0 0 7 19z" />
        </svg>
      );
    case "yahoo":
      return (
        <svg {...common}>
          <rect x="4" y="4" width="16" height="16" rx="3" />
          <path d="M8 8l4 5 4-5M12 13v3" />
        </svg>
      );
    default:
      return (
        <svg {...common}>
          <rect x="3" y="5" width="18" height="14" rx="2" />
          <path d="M3 7l9 6 9-6" />
        </svg>
      );
  }
}

function ChevronDown() {
  return (
    <svg
      className="chevron"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2.2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M6 9l6 6 6-6" />
    </svg>
  );
}

function PencilIcon() {
  return (
    <svg
      className="inline-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M17 3a2.8 2.8 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5z" />
    </svg>
  );
}

function SearchIcon() {
  return (
    <svg
      className="inline-icon search-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <circle cx="11" cy="11" r="7" />
      <path d="M21 21l-4.3-4.3" />
    </svg>
  );
}

function SlidersIcon() {
  return (
    <svg
      className="inline-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1" />
      <circle cx="15" cy="7" r="2" />
      <circle cx="9" cy="12" r="2" />
      <circle cx="17" cy="17" r="2" />
    </svg>
  );
}

function RefreshIcon() {
  return (
    <svg
      className="inline-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M21 12a9 9 0 1 1-2.6-6.3" />
      <path d="M21 3v6h-6" />
    </svg>
  );
}

function HomeIcon() {
  return (
    <svg
      className="inline-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M3 10.5 12 3l9 7.5" />
      <path d="M5 9.5V20a1 1 0 0 0 1 1h4v-6h4v6h4a1 1 0 0 0 1-1V9.5" />
    </svg>
  );
}

function StarIcon() {
  return (
    <svg
      className="inline-icon row-star-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z" />
    </svg>
  );
}

function PlusIcon() {
  return (
    <svg
      className="inline-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="2"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <path d="M12 5v14M5 12h14" />
    </svg>
  );
}

function SettingsGearIcon() {
  return (
    <svg
      className="inline-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.8"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <circle cx="12" cy="12" r="3.2" />
      <path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z" />
    </svg>
  );
}

function EyeIcon() {
  return (
    <svg
      className="eye-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7z" />
      <circle cx="12" cy="12" r="3" />
    </svg>
  );
}

function EyeOffIcon() {
  return (
    <svg
      className="eye-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7-10-7-10-7z" />
      <circle cx="12" cy="12" r="3" />
      <path d="M3 3l18 18" />
    </svg>
  );
}

function PaperclipIcon() {
  return (
    <svg
      className="inline-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.9"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d="M21 11.5 12.5 20a5.5 5.5 0 0 1-7.8-7.8l8.5-8.5a3.7 3.7 0 0 1 5.2 5.2l-8.5 8.5a1.9 1.9 0 0 1-2.6-2.6l7.8-7.8" />
    </svg>
  );
}

// --- Email HTML sanitizer (Phase 4, U11 decision) -----------------------------
// HTML mail is untrusted: strip scripts/embeds/forms/handlers and dangerous
// URLs, and (by default) remote images. The result renders in a sandboxed
// iframe (no scripts, no popups, opaque origin) — see the reading pane.

function sanitizeEmailHtml(html: string, showImages: boolean): string {
  const doc = new DOMParser().parseFromString(html, "text/html");
  doc
    .querySelectorAll("script, style, iframe, object, embed, form, base, link, meta, title")
    .forEach((el) => el.remove());
  doc.querySelectorAll("*").forEach((el) => {
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      const val = attr.value;
      if (name.startsWith("on")) {
        el.removeAttribute(attr.name);
      } else if (
        (name === "href" || name === "src" || name === "xlink:href") &&
        /^\s*(javascript|vbscript|data\s*:\s*text\/html)/i.test(val)
      ) {
        el.removeAttribute(attr.name);
      } else if (name === "style" && /(url\s*\(|expression\s*\()/i.test(val)) {
        el.removeAttribute(attr.name);
      } else if (
        !showImages &&
        (name === "src" || name === "srcset") &&
        /^\s*https?:/i.test(val)
      ) {
        el.removeAttribute(attr.name);
      }
    }
  });
  return doc.body.innerHTML;
}

/** Open an email link in the system browser. Only absolute http(s) and
 * mailto links are allowed; relative and custom schemes are ignored. */
function openEmailLink(href: string) {
  try {
    const url = new URL(href);
    if (
      url.protocol === "http:" ||
      url.protocol === "https:" ||
      url.protocol === "mailto:"
    ) {
      void openUrl(url.href);
    }
  } catch {
    // Relative or malformed link: nothing sensible to open.
  }
}

const emailLinkDocs = new WeakSet<Document>();

/** The reading pane iframe is sandboxed without scripts. With
 * `allow-same-origin` the parent can attach this click interceptor, so
 * links open in the system browser instead of being blocked. */
function attachEmailLinkHandler(frame: HTMLIFrameElement) {
  const doc = frame.contentDocument;
  if (!doc || emailLinkDocs.has(doc)) return;
  emailLinkDocs.add(doc);
  doc.addEventListener("click", (event) => {
    const target = event.target as Element | null;
    const anchor = target?.closest?.("a");
    if (!anchor) return;
    const href = anchor.getAttribute("href");
    if (!href) return;
    event.preventDefault();
    event.stopPropagation();
    openEmailLink(href);
  });
}

/** Wraps a sanitized fragment as a full iframe document carrying the slim
 * themed scrollbar (parent CSS doesn't cascade into srcDoc documents). */
function wrapEmailDoc(fragment: string): string {
  return `<!doctype html><html><head><meta charset="utf-8"><style>`
    + `html{scrollbar-width:thin;scrollbar-color:#bdbdbd transparent}`
    + `body{background:#f6f7eb}`
    + `::-webkit-scrollbar{width:8px;height:8px}`
    + `::-webkit-scrollbar-track{background:transparent}`
    + `::-webkit-scrollbar-thumb{background:#bdbdbd;border-radius:4px}`
    + `::-webkit-scrollbar-thumb:hover{background:#e94f37}`
    + `</style></head><body>${fragment}</body></html>`;
}

/** Conservative markdown sniffing for text/plain bodies (emails are rarely
 * pure markdown — require at least two independent signals). */
function looksLikeMarkdown(text: string): boolean {
  const signals = [
    /(^|\n)\s{0,3}#{1,6}\s+\S/,
    /\*\*[^*\n]+\*\*/,
    /`[^`\n]+`/,
    /(^|\n)\s*[-*+]\s+\S/,
    /\[[^\]]+\]\([^)]+\)/,
    /(^|\n)```/,
  ];
  return signals.filter((rx) => rx.test(text)).length >= 2;
}

function renderMarkdown(text: string): string {
  const html = marked.parse(text, { async: false });
  return sanitizeEmailHtml(String(html), true);
}

function normalizeForCompare(text: string): string {
  return text.replace(/ /g, " ").replace(/\s+/g, " ").trim();
}

/**
 * Decide whether the plain-text part should win over the HTML part.
 * Receiving servers often auto-wrap a markdown plain-text body into a
 * trivial HTML alternative (just <p> around the raw text, markdown symbols
 * intact) — in that case prefer rendering the markdown. A genuinely
 * authored HTML part (headings/lists/links/images/styles, or text that
 * differs from the plain part because formatting was applied) still wins.
 */
function shouldRenderMarkdown(detail: {
  bodyText: string | null;
  bodyHtml: string | null;
}): boolean {
  const text = detail.bodyText;
  if (!text || !looksLikeMarkdown(text)) return false;
  if (!detail.bodyHtml) return true;

  const doc = new DOMParser().parseFromString(detail.bodyHtml, "text/html");
  const htmlText = normalizeForCompare(doc.body.textContent ?? "");
  if (htmlText && htmlText === normalizeForCompare(text)) return true;

  const hasRichTags =
    /<(h[1-6]|ul|ol|li|table|img|blockquote|pre|code|strong|b|em|i|a)\b/i.test(
      detail.bodyHtml,
    );
  return !hasRichTags;
}

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

// --- Compose helpers ----------------------------------------------------------

type ComposeAttachment =
  | {
      key: string;
      source: "file";
      name: string;
      size: number;
      mime: string;
      file: File;
    }
  | {
      key: string;
      source: "forwarded";
      name: string;
      size: number;
      mime: string;
      dataBase64: string;
    };

interface ForwardedAttachments {
  attachments: {
    index: number;
    filename: string;
    mime: string;
    size: number;
    dataBase64: string;
  }[];
  skipped: { filename: string; size: number }[];
}

/** Total cap across all attachments; must match `MAX_ATTACHMENT_BYTES` in Rust. */
const MAX_ATTACHMENT_BYTES = 12 * 1024 * 1024;
const EMAIL_PATTERN = /^[^\s@,;]+@[^\s@,;]+\.[^\s@,;]+$/;

function parseRecipients(value: string): string[] {
  return value
    .split(/[,;]/)
    .map((part) => part.trim())
    .filter(Boolean);
}

function fileToBase64(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onerror = () =>
      reject(reader.error ?? new Error(`Could not read ${file.name}.`));
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const comma = result.indexOf(",");
      resolve(comma === -1 ? result : result.slice(comma + 1));
    };
    reader.readAsDataURL(file);
  });
}

interface SendInlineImage {
  contentId: string;
  filename: string;
  mime: string;
  dataBase64: string;
}

/** Prefix a forwarded subject once; existing Fwd:/Fw: prefixes are kept. */
function forwardSubject(subject: string): string {
  const trimmed = subject.trim();
  return /^(fwd|fw):/i.test(trimmed) ? trimmed : `Fwd: ${trimmed}`;
}

/** Extract readable plain text from an HTML document. Used as the
 * `text/plain` companion of the HTML part and as fallback text extraction. */
function htmlToPlainText(html: string): string {
  const doc = new DOMParser().parseFromString(html, "text/html");
  doc
    .querySelectorAll("script, style, noscript, template, head")
    .forEach((el) => el.remove());
  const blockTags = new Set([
    "P",
    "DIV",
    "SECTION",
    "ARTICLE",
    "HEADER",
    "FOOTER",
    "H1",
    "H2",
    "H3",
    "H4",
    "H5",
    "H6",
    "UL",
    "OL",
    "LI",
    "BLOCKQUOTE",
    "PRE",
    "TR",
    "TABLE",
    "HR",
  ]);
  const render = (node: Node): string => {
    if (node.nodeType === Node.TEXT_NODE) return node.textContent ?? "";
    if (node.nodeType !== Node.ELEMENT_NODE) return "";
    const el = node as Element;
    if (el.tagName === "BR") return "\n";
    const inner = Array.from(el.childNodes).map(render).join("");
    if (el.tagName === "LI") return `- ${inner}\n`;
    if (blockTags.has(el.tagName)) return `\n${inner}\n`;
    return inner;
  };
  return Array.from(doc.body.childNodes)
    .map(render)
    .join("")
    .replace(/\r\n?/g, "\n")
    .replace(/\u00a0/g, " ")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/[ \t]{2,}/g, " ")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

function cleanHeaderLine(value: string): string {
  return value.replace(/[\r\n]+/g, " ").trim();
}

function forwardHeaderLines(detail: MessageDetail): string[] {
  const from =
    detail.fromName && detail.fromAddr
      ? `${detail.fromName} <${detail.fromAddr}>`
      : (detail.fromAddr ?? detail.fromName ?? "(unknown sender)");
  let date = "(unknown date)";
  if (detail.date) {
    const parsed = new Date(detail.date);
    date = Number.isNaN(parsed.getTime())
      ? detail.date
      : parsed.toLocaleString();
  }
  return [
    "---------- Forwarded message ---------",
    `From: ${cleanHeaderLine(from)}`,
    `Date: ${cleanHeaderLine(date)}`,
    `Subject: ${cleanHeaderLine(detail.subject)}`,
    `To: ${cleanHeaderLine(detail.toAddrs ?? "(unknown recipient)")}`,
  ];
}

/** Plain-text rendering of a forward. `originalText` is the original
 * message's plain-text part (or its text content for rich mail). */
function buildForwardBody(
  detail: MessageDetail,
  originalText: string | null,
): string {
  const original = originalText?.trim() ?? "";
  return [
    "",
    "",
    ...forwardHeaderLines(detail),
    "",
    original || "(No message body)",
  ].join("\n");
}

// --- Rich HTML forward compose editor ----------------------------------------
// Forwarding an HTML email keeps the original markup, styling and inline
// images, just like Gmail/Outlook/Apple Mail: the compose body is an editable
// sandboxed document holding the forwarded header block and original HTML.
// On send, embedded `data:` images become `cid:` references backed by
// `multipart/related` parts, and the edited HTML is sent alongside its
// standard `text/plain` alternative.

const COMPOSE_EDITOR_ATTR = "data-one-mail-editor-style";
const FORWARD_INTRO_ID = "one-mail-compose-intro";

const FORWARD_HEADER_INLINE_STYLE =
  "font-family: Arial, Helvetica, sans-serif; font-size: 14px; line-height: 1.5; color: #1d1d1b; margin: 14px 0;";

const COMPOSE_EDITOR_CSS = `
#${FORWARD_INTRO_ID} { min-height: 1.5em; }
.one-mail-forward-header { margin: 14px 0; }
img { max-width: 100%; height: auto; }
`;

// Active content/forms are stripped when rendering untrusted mail in the
// compose editor. Original <style> blocks are kept (the iframe isolates them
// from the app UI) and are stripped again of dangerous CSS constructs.
const ACTIVE_CONTENT_ELEMENTS =
  "script, iframe, frame, frameset, object, embed, applet, form, input, button, select, textarea, base, link, noscript, template";
const FORWARD_STRIPPED_ELEMENTS = `${ACTIVE_CONTENT_ELEMENTS}, meta, title`;

function sanitizeForwardCss(css: string): string {
  return css
    .replace(/@import[^;]*(;|$)/gi, "")
    .replace(/expression\s*\([^)]*\)/gi, "")
    .replace(/-moz-binding\s*:[^;]*(;|$)/gi, "")
    .replace(/behavior\s*:[^;]*(;|$)/gi, "")
    .replace(/javascript\s*:/gi, "");
}

function sanitizeForwardMarkup(root: Element, removeDocumentMeta: boolean): void {
  root
    .querySelectorAll(
      removeDocumentMeta ? FORWARD_STRIPPED_ELEMENTS : ACTIVE_CONTENT_ELEMENTS,
    )
    .forEach((el) => el.remove());
  root.querySelectorAll("style").forEach((styleEl) => {
    const cleaned = sanitizeForwardCss(styleEl.textContent ?? "");
    if (cleaned !== styleEl.textContent) styleEl.textContent = cleaned;
  });
  const elements = [root, ...Array.from(root.querySelectorAll("*"))];
  for (const el of elements) {
    for (const attr of Array.from(el.attributes)) {
      const name = attr.name.toLowerCase();
      const val = attr.value;
      if (name.startsWith("on") || name === "srcdoc" || name === "contenteditable") {
        el.removeAttribute(attr.name);
      } else if (
        (name === "href" ||
          name === "src" ||
          name === "xlink:href" ||
          name === "action" ||
          name === "formaction" ||
          name === "poster") &&
        /^\s*(javascript|vbscript|data\s*:\s*text\/html)/i.test(val)
      ) {
        el.removeAttribute(attr.name);
      } else if (
        name === "style" &&
        /(expression\s*\(|-moz-binding|behavior\s*:|javascript\s*:)/i.test(val)
      ) {
        el.removeAttribute(attr.name);
      }
    }
  }
}

/** Builds the editable HTML document for forwarding a rich message:
 * blank intro area, quoted header block, then the original HTML (including
 * its styles and inline images, which message detail already resolved to
 * data URIs for rendering). */
function buildForwardComposeDocument(
  detail: MessageDetail,
  sourceHtml: string,
): string {
  const doc = new DOMParser().parseFromString(sourceHtml, "text/html");
  if (doc.documentElement) sanitizeForwardMarkup(doc.documentElement, true);

  const head = doc.head ?? doc.createElement("head");
  if (!doc.head) doc.documentElement.insertBefore(head, doc.body);

  const charset = doc.createElement("meta");
  charset.setAttribute("charset", "utf-8");
  head.insertBefore(charset, head.firstChild);

  // Editor-only CSS goes first so original message styles win; it is removed
  // again before sending so recipients never see our editor defaults.
  const editorStyle = doc.createElement("style");
  editorStyle.setAttribute(COMPOSE_EDITOR_ATTR, "");
  editorStyle.textContent = COMPOSE_EDITOR_CSS;
  head.insertBefore(editorStyle, charset.nextSibling);

  const body = doc.body ?? doc.createElement("body");
  if (!doc.body) doc.documentElement.appendChild(body);

  const intro = doc.createElement("div");
  intro.id = FORWARD_INTRO_ID;
  intro.appendChild(doc.createElement("br"));

  const headerBlock = doc.createElement("div");
  headerBlock.className = "one-mail-forward-header";
  headerBlock.setAttribute("style", FORWARD_HEADER_INLINE_STYLE);
  forwardHeaderLines(detail).forEach((line, index) => {
    if (index > 0) headerBlock.appendChild(doc.createElement("br"));
    headerBlock.appendChild(doc.createTextNode(line));
  });

  body.insertBefore(headerBlock, body.firstChild);
  body.insertBefore(intro, headerBlock);
  return `<!doctype html>\n${doc.documentElement.outerHTML}`;
}

/** Visible text of the compose editor document, used for the standard
 * text/plain MIME alternative and for empty-body validation. */
function extractComposeText(doc: Document): string {
  if (!doc.body) return "";
  const rendered = typeof doc.body.innerText === "string" ? doc.body.innerText : "";
  const fallback = htmlToPlainText(doc.body.innerHTML);
  return (rendered.trim() ? rendered : fallback)
    .replace(/\u00a0/g, " ")
    .replace(/\r\n?/g, "\n")
    .trim();
}

function extensionForImageMime(mime: string): string {
  switch (mime) {
    case "image/png":
      return "png";
    case "image/jpeg":
    case "image/jpg":
      return "jpg";
    case "image/gif":
      return "gif";
    case "image/webp":
      return "webp";
    case "image/svg+xml":
      return "svg";
    case "image/bmp":
      return "bmp";
    case "image/avif":
      return "avif";
    case "image/x-icon":
      return "ico";
    default:
      return "img";
  }
}

/** Serializes the edited compose document for sending: removes editor-only
 * styles, promotes embedded data-URI images to `cid:` references backed by
 * inline MIME parts, and returns the HTML plus those parts. */
function serializeComposeHtml(doc: Document): {
  html: string;
  inlineImages: SendInlineImage[];
} {
  const root = doc.documentElement.cloneNode(true) as HTMLElement;
  root
    .querySelectorAll(`style[${COMPOSE_EDITOR_ATTR}]`)
    .forEach((el) => el.remove());
  sanitizeForwardMarkup(root, false);

  const inlineImages: SendInlineImage[] = [];
  const cidByData = new Map<string, string>();
  let counter = 0;
  const stamp = Date.now().toString(36);

  const html = `<!doctype html>\n${root.outerHTML}`.replace(
    /data:(image\/[a-z0-9.+-]+);base64,([a-z0-9+/=]+)/gi,
    (_match, rawMime: string, data: string) => {
      const mime = rawMime.toLowerCase();
      const key = `${mime}:${data}`;
      let contentId = cidByData.get(key);
      if (!contentId) {
        counter += 1;
        contentId = `inline-${counter}-${stamp}@one-mail.local`;
        cidByData.set(key, contentId);
        inlineImages.push({
          contentId,
          filename: `inline-${counter}.${extensionForImageMime(mime)}`,
          mime,
          dataBase64: data,
        });
      }
      return `cid:${contentId}`;
    },
  );
  return { html, inlineImages };
}

// --- Date helpers -------------------------------------------------------------

function startOfDay(d: Date): number {
  const c = new Date(d);
  c.setHours(0, 0, 0, 0);
  return c.getTime();
}

function dayLabel(iso: string | null): string {
  if (!iso) return "Older";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "Older";
  const today = startOfDay(new Date());
  const day = startOfDay(d);
  if (day === today) return "Today";
  if (day === today - 86_400_000) return "Yesterday";
  const opts: Intl.DateTimeFormatOptions = { month: "short", day: "numeric" };
  if (d.getFullYear() !== new Date().getFullYear()) opts.year = "numeric";
  return d.toLocaleDateString([], opts);
}

function rowDate(iso: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  if (startOfDay(d) === startOfDay(new Date())) {
    return d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  }
  const opts: Intl.DateTimeFormatOptions = { month: "short", day: "numeric" };
  if (d.getFullYear() !== new Date().getFullYear()) opts.year = "numeric";
  return d.toLocaleDateString([], opts);
}

function senderLabel(m: UnifiedMessage): string {
  return m.fromName ?? m.fromAddr ?? "(unknown sender)";
}

// --- App ----------------------------------------------------------------------

// Whole-app zoom: browser-style Ctrl/Cmd shortcuts plus a Settings stepper.
// The OS text-scale hook below grows type only; this scales layout too, which
// is what users on small high-DPI laptops usually mean by "make it bigger".
const ZOOM_KEY = "one-mail-zoom";
const ZOOM_MIN = 50;
const ZOOM_MAX = 200;
const ZOOM_STEP = 10;

// Last account chosen in the top-left dropdown. "all" means the unified
// inbox; a numeric value is an account id. Missing = first launch.
const ACCOUNT_FILTER_KEY = "one-mail-account-filter";

function loadSavedAccountFilter(): number | null | undefined {
  try {
    const raw = localStorage.getItem(ACCOUNT_FILTER_KEY);
    if (raw === null) return undefined;
    if (raw === "all") return null;
    const id = Number(raw);
    return Number.isFinite(id) && id > 0 ? id : undefined;
  } catch {
    return undefined;
  }
}

function loadZoomPercent(): number {
  try {
    const raw = localStorage.getItem(ZOOM_KEY);
    if (raw !== null) {
      const stored = Number(raw);
      if (Number.isFinite(stored)) {
        return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(stored)));
      }
    }
  } catch {
    // localStorage can be unavailable; fall through to the default.
  }
  return 100;
}

function App() {
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [presets, setPresets] = useState<ProviderPreset[]>([]);
  const [messages, setMessages] = useState<UnifiedMessage[]>([]);
  // Per-account INBOX unread counts (Phase 5): sidebar badges + title total.
  const [unreadCounts, setUnreadCounts] = useState<AccountUnreadCount[]>([]);
  // Background behavior: launch at login (hidden to tray) + close hides to
  // tray instead of quitting. Both opt-in user settings.
  const [runOnStartup, setRunOnStartup] = useState(false);
  const [closeToTray, setCloseToTray] = useState(true);
  const [showSettings, setShowSettings] = useState(false);
  const [appVersion, setAppVersion] = useState("");
  // Phase 8: theme choice (Dark is the first-launch default), persisted
  // and restored on launch; only color tokens change.
  const [theme, setTheme] = useState<ThemeId>(loadTheme);
  useEffect(() => {
    applyTheme(theme);
  }, [theme]);
  // Typeface choice (Settings → Font), persisted like the theme.
  const [font, setFont] = useState<FontId>(loadFont);
  useEffect(() => {
    applyFont(font);
  }, [font]);
  // Whole-webview zoom (keyboard/wheel + Settings → Appearance). Kept in a
  // ref too so repeated shortcuts always step from the latest value.
  const [zoomPercent, setZoomPercent] = useState(loadZoomPercent);
  const zoomPercentRef = useRef(zoomPercent);
  const [zoomNotice, setZoomNotice] = useState<number | null>(null);
  const zoomNoticeTimerRef = useRef<number | null>(null);
  // Auto-updater state (Settings → Updates). The update handle from
  // check() is kept in a ref: it holds the download/install methods.
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus>({
    kind: "idle",
    message: "",
  });
  const [updateMode, setUpdateMode] = useState<"self" | "package-manager">(
    "self",
  );
  const pendingUpdateRef = useRef<Update | null>(null);
  const [fetchErrors, setFetchErrors] = useState<AccountFetchError[]>([]);
  // Read by the focus handler below without re-subscribing on every change.
  const fetchErrorsRef = useRef(fetchErrors);
  fetchErrorsRef.current = fetchErrors;
  // Account currently in the browser OAuth reconnect flow ("Sign in again").
  const [reauthAccountId, setReauthAccountId] = useState<number | null>(null);
  const reauthInFlightRef = useRef(false);
  const lastFocusSyncRef = useRef(0);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  // Sync-only status ("Syncing…", "Inbox is up to date.") — shown in the
  // list view only, never inside an open message.
  const [syncStatus, setSyncStatus] = useState<string | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);

  const pushToast = useCallback((kind: ToastKind, message: string) => {
    const id = Date.now() + Math.random();
    setToasts((prev) => [...prev.slice(-2), { id, kind, message }]);
    // Attached to the top: slides in from above, dwells 5s, then slides
    // back out beyond the top edge before removal.
    window.setTimeout(() => {
      setToasts((prev) =>
        prev.map((t) => (t.id === id ? { ...t, leaving: true } : t)),
      );
      window.setTimeout(() => {
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, 320);
    }, 5000);
  }, []);

  const dismissToast = useCallback((id: number) => {
    setToasts((prev) =>
      prev.map((t) => (t.id === id ? { ...t, leaving: true } : t)),
    );
    window.setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 320);
  }, []);

  const announceZoom = useCallback((percent: number) => {
    setZoomNotice(percent);
    if (zoomNoticeTimerRef.current !== null) {
      window.clearTimeout(zoomNoticeTimerRef.current);
    }
    zoomNoticeTimerRef.current = window.setTimeout(() => {
      zoomNoticeTimerRef.current = null;
      setZoomNotice(null);
    }, 1200);
  }, []);

  const applyZoom = useCallback(
    (percent: number, announce = true) => {
      const next = Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, Math.round(percent)));
      zoomPercentRef.current = next;
      setZoomPercent(next);
      try {
        localStorage.setItem(ZOOM_KEY, String(next));
      } catch {
        // Persistence is a nicety; ignore failures.
      }
      void getCurrentWebview()
        .setZoom(next / 100)
        .catch((e) => console.error("applying webview zoom:", e));
      if (announce) announceZoom(next);
    },
    [announceZoom],
  );

  const changeZoom = useCallback(
    (delta: number) => {
      applyZoom(zoomPercentRef.current + delta);
    },
    [applyZoom],
  );

  const resetZoom = useCallback(() => applyZoom(100), [applyZoom]);

  // Restore the saved level once the webview exists, and clear the badge
  // timer on unmount.
  useEffect(() => {
    void getCurrentWebview()
      .setZoom(zoomPercentRef.current / 100)
      .catch((e) => console.error("restoring webview zoom:", e));
    return () => {
      if (zoomNoticeTimerRef.current !== null) {
        window.clearTimeout(zoomNoticeTimerRef.current);
      }
    };
  }, []);

  // Ctrl/Cmd + plus/minus/zero. Check both key and code so the main-row and
  // numpad keys work on Windows, macOS, and Linux.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
      if (
        event.key === "+" ||
        event.key === "=" ||
        event.code === "NumpadAdd"
      ) {
        event.preventDefault();
        changeZoom(ZOOM_STEP);
      } else if (
        event.key === "-" ||
        event.key === "_" ||
        event.code === "NumpadSubtract"
      ) {
        event.preventDefault();
        changeZoom(-ZOOM_STEP);
      } else if (event.key === "0" || event.code === "Numpad0") {
        event.preventDefault();
        resetZoom();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [changeZoom, resetZoom]);

  // Ctrl/Cmd + wheel is the other browser convention. Throttle so a
  // trackpad's stream of wheel events steps once per gesture.
  useEffect(() => {
    let lastStep = 0;
    const onWheel = (event: WheelEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
      event.preventDefault();
      if (event.deltaY === 0) return;
      const now = performance.now();
      if (now - lastStep < 120) return;
      lastStep = now;
      changeZoom(event.deltaY < 0 ? ZOOM_STEP : -ZOOM_STEP);
    };
    window.addEventListener("wheel", onWheel, { passive: false });
    return () => window.removeEventListener("wheel", onWheel);
  }, [changeZoom]);

  const [loading, setLoading] = useState(false);
  const [signingIn, setSigningIn] = useState(false);
  const [oauthSignedIn, setOauthSignedIn] = useState(false);

  const [accountFilter, setAccountFilter] = useState<number | null>(null); // null = all
  const accountFilterRef = useRef<number | null>(null);
  const initializedRef = useRef(false);
  const selectAccount = useCallback((id: number | null) => {
    accountFilterRef.current = id;
    setAccountFilter(id);
    // Remember the user's choice so the app reopens on the same account
    // (or "All accounts") instead of resetting to the first account.
    try {
      localStorage.setItem(
        ACCOUNT_FILTER_KEY,
        id === null ? "all" : String(id),
      );
    } catch {
      // Persistence is a nicety; ignore failures.
    }
  }, []);
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});
  const [sidebarWidth, setSidebarWidth] = useState<number | null>(() => {
    try {
      const v = Number(localStorage.getItem("one-mail-sidebar-width"));
      return Number.isFinite(v) && v >= 68 && v <= 560 ? v : null;
    } catch {
      return null;
    }
  });
  const sidebarRef = useRef<HTMLElement | null>(null);
  const dragRef = useRef<{ startX: number; startWidth: number } | null>(null);

  const clampSidebarWidth = (w: number) =>
    Math.min(560, Math.max(68, Math.round(w)));

  const persistSidebarWidth = (w: number) => {
    setSidebarWidth(w);
    try {
      localStorage.setItem("one-mail-sidebar-width", String(w));
    } catch {
      // Persistence is a nicety; ignore failures.
    }
  };

  // Below this width the sidebar switches to icons-only (rail) mode.
  const isIconOnly = sidebarWidth !== null && sidebarWidth < 200;

  const onSidebarResizeDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    const startWidth = sidebarRef.current?.offsetWidth ?? 360;
    dragRef.current = { startX: e.clientX, startWidth };
    e.currentTarget.setPointerCapture(e.pointerId);
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
  };

  const onSidebarResizeMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag) return;
    setSidebarWidth(clampSidebarWidth(drag.startWidth + (e.clientX - drag.startX)));
  };

  const onSidebarResizeUp = (e: React.PointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    dragRef.current = null;
    document.body.style.cursor = "";
    document.body.style.userSelect = "";
    if (!drag) return;
    let w = clampSidebarWidth(drag.startWidth + (e.clientX - drag.startX));
    // Snap: past the threshold collapses to the icons-only rail width;
    // just above it springs back to the minimum labelled width.
    if (w < 180) w = 68;
    else if (w < 220) w = 220;
    persistSidebarWidth(w);
  };

  const onSidebarResizeKey = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const current = sidebarRef.current?.offsetWidth ?? 360;
    const w = clampSidebarWidth(current + (e.key === "ArrowRight" ? 16 : -16));
    persistSidebarWidth(w);
  };
  const [activeTab, setActiveTab] = useState<TabId>("inbox");
  const [searchQuery, setSearchQuery] = useState("");
  const [unreadOnly, setUnreadOnly] = useState(false);
  const [accountMenuOpen, setAccountMenuOpen] = useState(false);

  // Add-account form
  const [showAdd, setShowAdd] = useState(false);
  const addFormRef = useRef<HTMLFormElement | null>(null);
  const [formProvider, setFormProvider] = useState("gmail");
  const [formVariant, setFormVariant] = useState("");
  const [formEmail, setFormEmail] = useState("");
  const [formPassword, setFormPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [formName, setFormName] = useState("");
  const [formBusy, setFormBusy] = useState(false);

  // Phase 4: reading pane + compose
  const [selectedMessageId, setSelectedMessageId] = useState<number | null>(null);
  const [detail, setDetail] = useState<MessageDetail | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [actionBusy, setActionBusy] = useState(false); // move/star in reading pane
  const [savingIndex, setSavingIndex] = useState<number | null>(null);
  const [savedPaths, setSavedPaths] = useState<Record<number, string>>({});
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [showCompose, setShowCompose] = useState(false);
  const [composeMode, setComposeMode] = useState<"new" | "forward">("new");
  const [composeAccountId, setComposeAccountId] = useState(0);
  const [composeTo, setComposeTo] = useState("");
  const [composeCc, setComposeCc] = useState("");
  const [composeBcc, setComposeBcc] = useState("");
  const [showComposeCcBcc, setShowComposeCcBcc] = useState(false);
  const [composeSubject, setComposeSubject] = useState("");
  const [composeBody, setComposeBody] = useState("");
  // Non-null for rich forwards: the editable HTML document rendered in the
  // compose iframe. Plain-text compose keeps using the textarea + composeBody.
  const [composeEditorDoc, setComposeEditorDoc] = useState<string | null>(null);
  const [composeAttachments, setComposeAttachments] = useState<ComposeAttachment[]>([]);
  const [composeAttachmentError, setComposeAttachmentError] = useState<string | null>(null);
  const [composeSending, setComposeSending] = useState(false);
  const [composeError, setComposeError] = useState<string | null>(null);
  const [forwardPreparing, setForwardPreparing] = useState(false);
  const composeFileInputRef = useRef<HTMLInputElement>(null);
  const composeToRef = useRef<HTMLInputElement>(null);
  const composeEditorRef = useRef<HTMLIFrameElement>(null);

  const composeAttachmentBytes = useMemo(
    () => composeAttachments.reduce((sum, item) => sum + item.size, 0),
    [composeAttachments],
  );

  // Put the cursor in To as soon as compose (new, reply or forward) opens.
  useEffect(() => {
    if (showCompose) composeToRef.current?.focus();
  }, [showCompose]);

  const selectedPreset = useMemo(
    () => presets.find((p) => p.id === formProvider) ?? presets[0],
    [presets, formProvider],
  );
  const isOauth = selectedPreset?.authType === "oauth2";

  const syncInFlightRef = useRef(false);
  // True while a user-visible refresh (progressive) is running — gates the
  // sync-progress status text so background syncs stay silent.
  const manualSyncRef = useRef(false);
  const silentTickRef = useRef(0);
  // Hover-prefetch (like Next.js link prefetching): ids already prefetched
  // this session, plus the pending dwell timer.
  const prefetchedRef = useRef<Set<number>>(new Set());
  const prefetchTimerRef = useRef<number | null>(null);
  // A refresh requested while a sync is already in flight must not vanish:
  // remember it and run it as soon as the current sync finishes.
  const pendingSyncRef = useRef(false);
  const pendingSyncOptsRef = useRef<{ silent?: boolean } | undefined>(undefined);

  const loadUnreadCounts = useCallback(async () => {
    try {
      setUnreadCounts(await invoke<AccountUnreadCount[]>("get_unread_counts"));
    } catch {
      // Counts are a nicety; the title falls back to 0 until the next load.
    }
  }, []);

  // Folder/search-aware list source (Phase 5): the backend scopes by logical
  // folder (active tab) + account, and searches the FTS5 index when a query
  // is present. Reads tab/account/search from refs so a reload started by an
  // older closure (e.g. a background sync finishing late) can never repaint
  // the previous tab's list over the current one; a sequence guard drops
  // out-of-order responses when reloads overlap.
  const activeTabRef = useRef(activeTab);
  activeTabRef.current = activeTab;
  const searchQueryRef = useRef(searchQuery);
  searchQueryRef.current = searchQuery;
  const reloadSeqRef = useRef(0);
  const reloadMessages = useCallback(
    async (overrides?: {
      query?: string;
      folder?: TabId;
      accountId?: number | null;
    }) => {
      const seq = ++reloadSeqRef.current;
      const folder = overrides?.folder ?? activeTabRef.current;
      const q = (overrides?.query ?? searchQueryRef.current).trim();
      const scope = {
        accountId: (overrides?.accountId ?? accountFilterRef.current) ?? undefined,
        folder,
        // Starred can hold years of flagged mail — don't cap it at the
        // recent-window size used for folder lists.
        limit: folder === "starred" ? 1000 : 200,
      };
      const list = q
        ? await invoke<UnifiedMessage[]>("search_messages", { ...scope, query: q })
        : await invoke<UnifiedMessage[]>("get_cached_messages", scope);
      if (seq === reloadSeqRef.current) {
        setMessages(list);
      }
    },
    [],
  );

  const clearSearch = useCallback(() => {
    setSearchQuery("");
    // Reload synchronously with the cleared query instead of relying only
    // on the effect below: this guarantees the unfiltered folder list is
    // requested even if the input's native clear path never fires onChange.
    void reloadMessages({ query: "" }).catch(() => {
      // The effect following the state change retries the same reload.
    });
  }, [reloadMessages]);

  useEffect(() => {
    void reloadMessages().catch(() => {
      // Startup loadAll surfaces real errors; ignore transient ones here.
    });
  }, [activeTab, accountFilter, searchQuery, reloadMessages]);

  // Cache-first: accounts/presets/unread counts + the scoped message list,
  // all from SQLite (instant, works offline). The network sync below
  // refreshes everything. Also (idempotently) starts IDLE watchers.
  const loadAccountsAndCache = useCallback(async () => {
    const [accs, pres] = await Promise.all([
      invoke<Account[]>("list_accounts"),
      invoke<ProviderPreset[]>("list_provider_presets"),
    ]);
    setAccounts(accs);
    setPresets(pres);
    if (!initializedRef.current && accs.length > 0) {
      initializedRef.current = true;
      // Restore the account picked in the previous session. Fall back to
      // the first account when nothing was saved or the saved account is
      // gone (e.g. removed since the last launch).
      const saved = loadSavedAccountFilter();
      if (saved === null) {
        selectAccount(null);
      } else if (
        typeof saved === "number" &&
        accs.some((a) => a.id === saved)
      ) {
        selectAccount(saved);
      } else {
        selectAccount(accs[0].id);
      }
    } else if (
      accountFilterRef.current !== null &&
      !accs.some((a) => a.id === accountFilterRef.current)
    ) {
      selectAccount(accs[0]?.id ?? null);
    }
    await Promise.all([reloadMessages(), loadUnreadCounts()]);
    void invoke("start_live_watchers").catch(() => {
      // Live updates are best-effort; manual Refresh always works.
    });
  }, [selectAccount, reloadMessages, loadUnreadCounts]);

  // Network sync (UID-delta into SQLite), then re-read the cache. Silent
  // mode (IDLE-triggered) skips the spinner/status line so live arrivals
  // never flash UI chrome.
  const syncAndReload = useCallback(
    async (opts?: { silent?: boolean }) => {
      if (syncInFlightRef.current) {
        pendingSyncRef.current = true;
        pendingSyncOptsRef.current = opts;
        return;
      }
      const silent = opts?.silent ?? false;
      syncInFlightRef.current = true;
      manualSyncRef.current = !silent;
      if (!silent) {
        setLoading(true);
        setError(null);
        setStatus(null);
        setSyncStatus("Syncing accounts…");
      }
      try {
        // Manual Refresh/startup: progressive per-account/per-folder sync
        // (current view updates first, rest follows) with deletion
        // reconciliation. Silent polls stay light, except every 15th tick
        // (~30 min) which reconciles other folders' deletions/read-state.
        if (silent) silentTickRef.current += 1;
        const result = silent
          ? await invoke<SyncAllResult>("sync_all_accounts", {
              limit: 50,
              reconcile: silentTickRef.current % 15 === 0,
            })
          : await invoke<SyncAllResult>("refresh_all_progressively", {
              preferredAccountId: accountFilterRef.current,
              reconcile: true,
            });
        setFetchErrors(result.errors);
        await loadAccountsAndCache();
        if (!silent) {
          const total = result.synced.reduce((n, s) => n + s.fetched, 0);
          if (result.errors.length === 0) {
            setSyncStatus(
              total > 0
                ? `Synced ${total} new message${total === 1 ? "" : "s"}.`
                : "Inbox is up to date.",
            );
          } else {
            setSyncStatus(
              `Sync finished with errors — ${result.errors.length} account(s) need attention.`,
            );
          }
        }
      } catch (e) {
        if (!silent) setError(String(e));
      } finally {
        if (!silent) {
          setLoading(false);
          manualSyncRef.current = false;
        }
        syncInFlightRef.current = false;
        if (pendingSyncRef.current) {
          pendingSyncRef.current = false;
          const pendingOpts = pendingSyncOptsRef.current;
          pendingSyncOptsRef.current = undefined;
          void syncRef.current(pendingOpts);
        }
      }
    },
    [loadAccountsAndCache],
  );

  // Live updates: the backend IDLE watchers emit "mail-changed" when the
  // server reports new mail; re-sync silently (delta only, so cheap).
  const syncRef = useRef(syncAndReload);
  syncRef.current = syncAndReload;
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void listen("mail-changed", async (event) => {
      // The watcher syncs the delta on its IDLE session *before* emitting,
      // so the cache is already current — reload from it immediately.
      // A background targeted network sync follows as a correctness net
      // (and covers the polling-fallback watcher, which emits without
      // syncing). Full silent sync on any failure.
      const accountId =
        typeof event.payload === "number" ? event.payload : null;
      try {
        if (accountId !== null) {
          await Promise.all([reloadMessages(), loadUnreadCounts()]);
          void invoke("sync_account_inbox", { accountId })
            .then(() => Promise.all([reloadMessages(), loadUnreadCounts()]))
            .catch(() => {});
          return;
        }
        throw new Error("missing account id in mail-changed payload");
      } catch {
        void syncRef.current({ silent: true });
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  // Window regained focus (backend-emitted; JS timers/handlers sleep while
  // minimized, but the backend kept syncing — catch the list up now).
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void listen("app-focused", () => {
      void reloadMessages();
      void loadUnreadCounts();
      // A background sync may have timed out while the window was hidden
      // (common after sleep or a network change). Retry quietly on focus so
      // the user doesn't have to press Refresh; the cooldown prevents a
      // persistent failure from re-syncing on every focus event.
      if (
        fetchErrorsRef.current.length > 0 &&
        Date.now() - lastFocusSyncRef.current > 60_000
      ) {
        lastFocusSyncRef.current = Date.now();
        void syncRef.current({ silent: true });
      }
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [reloadMessages, loadUnreadCounts]);

  // Progressive refresh progress: each folder lands in the cache one by
  // one — reload the visible list/counts as they arrive and narrate the
  // manual refresh ("Syncing <account> — <folder>…").
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void listen<{
      accountId: number;
      email: string;
      folder: string;
      fetched: number;
    }>("sync-progress", (event) => {
      if (manualSyncRef.current) {
        setSyncStatus(
          `Syncing ${event.payload.email} — ${event.payload.folder}…`,
        );
      }
      void reloadMessages();
      void loadUnreadCounts();
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [reloadMessages, loadUnreadCounts]);

  // Background mark-read (prefetched mail opened) landed in the cache —
  // refresh unread counts/badge.
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void listen("read-changed", () => {
      void loadUnreadCounts();
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [loadUnreadCounts]);

  // "Copy code" button on a notification toast -> clipboard done (backend).
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    void listen<string>("otp-copied", (event) => {
      pushToast("success", `Code copied: ${event.payload}`);
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [pushToast]);

  // Polling safety net (the plan's IDLE fallback): if IDLE silently fails
  // on some server/session, mail still arrives within ~2 minutes instead
  // of only on manual Refresh. Silent sync = no spinner/status flash;
  // concurrent runs are deduped by the in-flight guard.
  useEffect(() => {
    const timer = window.setInterval(() => {
      void syncRef.current({ silent: true });
    }, 120_000);
    return () => window.clearInterval(timer);
  }, []);

  // Startup/actions: show cache instantly, then sync in the background.
  const loadAll = useCallback(async () => {
    try {
      await loadAccountsAndCache();
    } catch (e) {
      setError(String(e));
      return;
    }
    await syncAndReload();
  }, [loadAccountsAndCache, syncAndReload]);

  useEffect(() => {
    void loadAll();
  }, [loadAll]);

  // Desktop notifications (backend-shown on new mail): ensure permission
  // once at startup — required on macOS, a no-op granted on Windows/Linux.
  useEffect(() => {
    void (async () => {
      try {
        if (!(await isPermissionGranted())) {
          await requestPermission();
        }
      } catch {
        // Notifications are best-effort; mail still syncs without them.
      }
    })();
  }, []);

  // Background-mode settings: read current startup/close-to-tray state.
  useEffect(() => {
    void autostartIsEnabled()
      .then((v) => setRunOnStartup(v))
      .catch(() => {});
    void invoke<boolean>("get_close_to_tray")
      .then((v) => setCloseToTray(v))
      .catch(() => {});
    void invoke<string>("get_app_version")
      .then((v) => setAppVersion(v))
      .catch(() => {});
    // Linux deb/rpm/pacman installs are updated by the package manager;
    // only the AppImage (and Windows/macOS bundles) can self-update.
    void invoke<string>("get_update_mode")
      .then((m) => setUpdateMode(m === "package-manager" ? "package-manager" : "self"))
      .catch(() => {});
  }, []);

  const toggleRunOnStartup = useCallback(async () => {
    const next = !runOnStartup;
    setRunOnStartup(next);
    try {
      if (next) await autostartEnable();
      else await autostartDisable();
    } catch (e) {
      setRunOnStartup(!next);
      setError(String(e));
    }
  }, [runOnStartup]);

  const toggleCloseToTray = useCallback(async () => {
    const next = !closeToTray;
    setCloseToTray(next);
    try {
      await invoke("set_close_to_tray", { enabled: next });
    } catch (e) {
      setCloseToTray(!next);
      setError(String(e));
    }
  }, [closeToTray]);

  // Auto-update: check the signed manifest endpoint, then download and
  // install on request with a progress readout. The updater itself is
  // configured in tauri.conf.json (plugin "updater").
  const checkForUpdates = useCallback(async () => {
    setUpdateStatus({ kind: "checking", message: "Checking for updates…" });
    try {
      const update = await check();
      if (!update) {
        setUpdateStatus({ kind: "none", message: "You're up to date." });
        return;
      }
      pendingUpdateRef.current = update;
      setUpdateStatus({
        kind: "available",
        message: `Version ${update.version} is available (you have ${update.currentVersion}).`,
      });
    } catch (e) {
      setUpdateStatus({
        kind: "error",
        message: `Could not check for updates: ${String(e)}`,
      });
    }
  }, []);

  const installUpdate = useCallback(async () => {
    const update = pendingUpdateRef.current;
    if (!update) return;
    setUpdateStatus({ kind: "downloading", message: "Downloading update…" });
    let total = 0;
    let received = 0;
    try {
      await update.downloadAndInstall((event) => {
        if (event.event === "Started") {
          total = event.data.contentLength ?? 0;
        } else if (event.event === "Progress") {
          received += event.data.chunkLength;
          const pct =
            total > 0 ? Math.round((received / total) * 100) : null;
          setUpdateStatus({
            kind: "downloading",
            message:
              pct === null
                ? "Downloading update…"
                : `Downloading update… ${pct}%`,
          });
        } else if (event.event === "Finished") {
          setUpdateStatus({
            kind: "ready",
            message: "Update installed. Restart to finish.",
          });
        }
      });
      setUpdateStatus({
        kind: "ready",
        message: "Update installed. Restart to finish.",
      });
    } catch (e) {
      setUpdateStatus({
        kind: "error",
        message: `Update failed: ${String(e)}`,
      });
    }
  }, []);

  // Opening the Add form (or switching provider inside it) scrolls the
  // whole form into view — no hunting below the fold for the sign-in button.
  useEffect(() => {
    if (!showAdd) return;
    const t = window.setTimeout(() => {
      addFormRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
    }, 60);
    return () => window.clearTimeout(t);
  }, [showAdd, formProvider]);

  // Follow the OS preferred text size (Windows TextScaleFactor / GNOME
  // text-scaling-factor) in the chosen app font: CSS rem sizes scale off
  // the root font-size calc in App.css. Default (100%) = no change.
  useEffect(() => {
    void (async () => {
      try {
        const scale = await invoke<number>("get_system_text_scale");
        if (scale && Number.isFinite(scale)) {
          document.documentElement.style.setProperty(
            "--text-scale",
            String(scale),
          );
        }
      } catch {
        // Not available (e.g. plain browser dev) — CSS default of 1 applies.
      }
    })();
  }, []);

  useEffect(() => {
    if (selectedPreset && selectedPreset.variants.length > 0) {
      const values = selectedPreset.variants.map((v) => v.value);
      if (!values.includes(formVariant)) setFormVariant(values[0]);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedPreset]);

  // OAuth providers (Gmail / Outlook) share the loopback browser flow;
  // only the command names and labels differ.
  const oauthCmds = useCallback(
    (suffix: "sign_in" | "complete") => {
      const prefix =
        formProvider === "outlook" ? "outlook" : "google";
      return `${suffix === "sign_in" ? "begin" : "complete"}_${prefix}_sign_in`;
    },
    [formProvider],
  );

  const signIn = useCallback(async () => {
    if (reauthInFlightRef.current) {
      setError("Finish reconnecting the existing account first.");
      return;
    }
    const label = formProvider === "outlook" ? "Microsoft" : "Google";
    setSigningIn(true);
    setError(null);
    setStatus(`Opening ${label} sign-in in your browser…`);
    try {
      const authUrl = await invoke<string>(oauthCmds("sign_in"));
      await openUrl(authUrl);
      setStatus(`Waiting for ${label} sign-in to complete in the browser…`);
      const email = await invoke<string>(oauthCmds("complete"));
      if (email) setFormEmail(email);
      // OAuth done -> onboard immediately: create the account from the
      // verified identity and land on its inbox (no second Add click).
      // If creation fails (e.g. email mismatch), fall back to the manual
      // Add button with the mismatch message shown.
      try {
        const created = await invoke<Account>("add_account", {
          provider: formProvider,
          email: email || formEmail,
          displayName: formName || undefined,
          presetVariant: formVariant || undefined,
        });
        setOauthSignedIn(false);
        setShowAdd(false);
        selectAccount(created.id);
        setActiveTab("inbox");
        setStatus(`Signed in as ${created.email}. Loading messages…`);
        await loadAll();
      } catch (addErr) {
        setOauthSignedIn(true);
        setStatus(
          `Signed in${email ? ` as ${email}` : ""} — ${String(addErr)}`,
        );
      }
    } catch (e) {
      const msg = String(e);
      if (msg.toLowerCase().includes("cancel")) {
        setStatus("Sign-in cancelled — you can try again any time.");
        setError(null);
      } else {
        setError(msg);
        setStatus(null);
      }
    } finally {
      setSigningIn(false);
    }
  }, [loadAll, oauthCmds, formProvider, formEmail, formName, formVariant]);

  const cancelSignIn = useCallback(async () => {
    try {
      await invoke(
        formProvider === "outlook"
          ? "cancel_outlook_sign_in"
          : "cancel_google_sign_in",
      );
    } catch {
      // The pending complete_*_sign_in call reports the outcome.
    }
  }, [formProvider]);

  // Reconnect an existing OAuth account (Gmail test-mode refresh tokens
  // expire after 7 days; revoked tokens fail the same way). The backend
  // verifies the signed-in address and replaces that account's keychain
  // token in place, so no duplicate account or lost cache.
  const reconnectAccount = useCallback(
    async (accountId: number) => {
      const account = accounts.find((a) => a.id === accountId);
      if (!account || account.authType !== "oauth2") return;
      if (reauthInFlightRef.current || signingIn || formBusy) return;
      reauthInFlightRef.current = true;
      setReauthAccountId(accountId);
      setError(null);
      const label = PROVIDER_LABELS[account.provider] ?? "Email";
      setStatus(`Opening ${label} sign-in in your browser…`);
      try {
        const authUrl = await invoke<string>(
          oauthCommand(account.provider, "begin"),
        );
        await openUrl(authUrl);
        setStatus(
          `Waiting for ${label} sign-in to complete in the browser…`,
        );
        await invoke<string>(oauthCommand(account.provider, "complete"), {
          accountId,
        });
        setFetchErrors((prev) =>
          prev.filter((e) => e.accountId !== accountId),
        );
        setStatus(`Reconnected ${account.email} — syncing…`);
        await loadAll();
      } catch (e) {
        const msg = String(e);
        if (msg.toLowerCase().includes("cancel")) {
          setStatus(
            "Sign-in cancelled. The account still needs reconnecting.",
          );
          setError(null);
        } else {
          setError(msg);
          setStatus(null);
        }
      } finally {
        reauthInFlightRef.current = false;
        setReauthAccountId(null);
      }
    },
    [accounts, loadAll, signingIn, formBusy],
  );

  const cancelReconnect = useCallback(async () => {
    const account = accounts.find((a) => a.id === reauthAccountId);
    if (!account) return;
    try {
      await invoke(oauthCommand(account.provider, "cancel"));
    } catch {
      // The pending complete_*_sign_in call reports the outcome.
    }
  }, [accounts, reauthAccountId]);

  async function act(label: string, fn: () => Promise<void>) {
    setFormBusy(true);
    setError(null);
    setStatus(`${label}…`);
    try {
      await fn();
      setStatus(null);
    } catch (e) {
      setError(String(e));
      setStatus(null);
    } finally {
      setFormBusy(false);
    }
  }

  const testDraft = () =>
    act("Testing connection", async () => {
      const msg = await invoke<string>("test_connection_draft", {
        provider: formProvider,
        presetVariant: formVariant || undefined,
        email: formEmail,
        password: formPassword || undefined,
      });
      setStatus(msg);
    });

  const addAccount = () =>
    act("Adding account", async () => {
      const created = await invoke<Account>("add_account", {
        provider: formProvider,
        email: formEmail,
        displayName: formName || undefined,
        password: formPassword || undefined,
        presetVariant: formVariant || undefined,
      });
      setFormPassword("");
      setOauthSignedIn(false);
      setShowAdd(false);
      // Land on the new account (and sync it first) instead of watching
      // the previously selected account's folders go by.
      selectAccount(created.id);
      setActiveTab("inbox");
      await loadAll();
    });

  const testAccount = (a: Account) =>
    act(`Testing ${a.email}`, async () => {
      const msg = await invoke<string>("test_connection_account", {
        accountId: a.id,
      });
      setStatus(msg);
    });

  const deleteAccount = (a: Account) =>
    act(`Removing ${a.email}`, async () => {
      await invoke("delete_account", { accountId: a.id });
      await loadAll();
    });

  // --- Phase 4: reading + compose handlers ------------------------------------

  // Loads a message by cache id — shared by row clicks and notification
  // clicks (the toast carries the message id; the account may differ from
  // the currently selected one, so adopt its account when it arrives).
  const loadDetailById = useCallback(
    async (id: number) => {
      setSelectedMessageId(id);
      setDetail(null);
      setSavedPaths({});
      setAttachmentError(null);
      setDetailLoading(true);
      setStatus(null);
      try {
        const d = await invoke<MessageDetail>("fetch_message_detail", {
          messageId: id,
        });
        setDetail(d);
        if (d.accountId !== accountFilterRef.current) {
          selectAccount(d.accountId);
        }
        // Opening marks the message read on the server (backend), so reflect
        // that in the row + unread counts right away.
        setMessages((prev) =>
          prev.map((x) => (x.id === id ? { ...x, unread: false } : x)),
        );
        void loadUnreadCounts();
      } catch (e) {
        setError(String(e));
      } finally {
        setDetailLoading(false);
      }
    },
    [loadUnreadCounts, selectAccount],
  );

  const openMessage = useCallback(
    async (m: UnifiedMessage) => {
      await loadDetailById(m.id);
    },
    [loadDetailById],
  );

  // Hover prefetch: after a short dwell on a row, fetch+cache its body in
  // the background (backend peek — does NOT mark read), so clicking feels
  // instant. Dwell avoids firing on scroll-through hovers.
  const schedulePrefetch = useCallback((id: number) => {
    if (prefetchTimerRef.current !== null) {
      window.clearTimeout(prefetchTimerRef.current);
    }
    if (prefetchedRef.current.has(id)) return;
    prefetchTimerRef.current = window.setTimeout(() => {
      prefetchTimerRef.current = null;
      prefetchedRef.current.add(id);
      void invoke("prefetch_message_detail", { messageId: id }).catch(() => {});
    }, 250);
  }, []);

  const cancelPrefetch = useCallback(() => {
    if (prefetchTimerRef.current !== null) {
      window.clearTimeout(prefetchTimerRef.current);
      prefetchTimerRef.current = null;
    }
  }, []);

  // Notification click: the backend focused the window and emitted the
  // message id — open it directly, wherever it lives. A click that arrives
  // before this listener exists (cold start via the onemail: protocol) is
  // parked in the backend; drain it once the listener is live. Draining on
  // focus too covers a click that landed while the webview was asleep.
  useEffect(() => {
    let unlistenOpen: (() => void) | undefined;
    let unlistenFocus: (() => void) | undefined;
    let cancelled = false;
    const drain = () => {
      void invoke<number | null>("take_pending_open_message")
        .then((id) => {
          if (!cancelled && id !== null) void loadDetailById(id);
        })
        .catch(() => {});
    };
    void listen<number>("open-message", (event) => {
      void loadDetailById(event.payload);
      // Clear the parked id so a later remount doesn't reopen it.
      void invoke("take_pending_open_message").catch(() => {});
    }).then((fn) => {
      if (cancelled) {
        fn();
        return;
      }
      unlistenOpen = fn;
      drain();
    });
    void listen("app-focused", drain).then((fn) => {
      if (cancelled) fn();
      else unlistenFocus = fn;
    });
    return () => {
      cancelled = true;
      unlistenOpen?.();
      unlistenFocus?.();
    };
  }, [loadDetailById]);

  const closeDetail = useCallback(async () => {
    setSelectedMessageId(null);
    setDetail(null);
    setError(null);
    try {
      await loadAccountsAndCache();
    } catch (e) {
      setError(String(e));
    }
  }, [loadAccountsAndCache]);

  const toggleRead = useCallback(async () => {
    if (!detail) return;
    const next = !detail.isRead;
    try {
      await invoke("set_message_read", { messageId: detail.id, isRead: next });
      setDetail({ ...detail, isRead: next });
      setMessages((prev) =>
        prev.map((x) => (x.id === detail.id ? { ...x, unread: !next } : x)),
      );
      void loadUnreadCounts();
    } catch (e) {
      setError(String(e));
    }
  }, [detail, loadUnreadCounts]);

  // Phase 5: star/unstar from the reading pane or a list row.
  const toggleFlagged = useCallback(
    async (target: { id: number; flagged: boolean }) => {
      const next = !target.flagged;
      try {
        await invoke("set_message_flagged", {
          messageId: target.id,
          isFlagged: next,
        });
        setMessages((prev) =>
          prev.map((x) => (x.id === target.id ? { ...x, flagged: next } : x)),
        );
        setDetail((prev) =>
          prev && prev.id === target.id ? { ...prev, flagged: next } : prev,
        );
        if (activeTab === "starred" && !next) {
          setMessages((prev) => prev.filter((x) => x.id !== target.id));
        }
      } catch (e) {
        setError(String(e));
      }
    },
    [activeTab],
  );

  // Phase 5: archive / delete / restore from the reading pane. On success
  // the message leaves this view (toast confirms where it went).
  const moveSelected = useCallback(
    async (targetFolder: string) => {
      if (!detail || actionBusy) return;
      if (
        targetFolder === "expunge" &&
        !window.confirm("Permanently delete this message? This cannot be undone.")
      ) {
        return;
      }
      setActionBusy(true);
      setError(null);
      try {
        const msg = await invoke<string>("move_message", {
          messageId: detail.id,
          targetFolder,
        });
        pushToast("success", msg);
        setSelectedMessageId(null);
        setDetail(null);
        await loadAccountsAndCache();
      } catch (e) {
        setError(String(e));
      } finally {
        setActionBusy(false);
      }
    },
    [detail, actionBusy, loadAccountsAndCache, pushToast],
  );

  const saveAttachment = useCallback(
    async (att: AttachmentInfo) => {
      if (!detail) return;
      setSavingIndex(att.index);
      setAttachmentError(null);
      try {
        const path = await invoke<string>("save_attachment", {
          messageId: detail.id,
          attachmentIndex: att.index,
        });
        setSavedPaths((prev) => ({ ...prev, [att.index]: path }));
        pushToast("success", `Saved ${att.filename}`);
      } catch (e) {
        setAttachmentError(String(e));
      } finally {
        setSavingIndex(null);
      }
    },
    [detail, pushToast],
  );

  const openCompose = useCallback(
    (prefill?: {
      mode?: "new" | "forward";
      accountId?: number;
      to?: string;
      subject?: string;
      body?: string;
      html?: string;
      attachments?: ComposeAttachment[];
      attachmentNotice?: string | null;
    }) => {
      if (accounts.length === 0) {
        setStatus("Add an account first (bottom-left), then compose.");
        return;
      }
      setComposeMode(prefill?.mode ?? "new");
      setComposeAccountId(
        prefill?.accountId ?? accountFilter ?? accounts[0].id,
      );
      setComposeTo(prefill?.to ?? "");
      setComposeCc("");
      setComposeBcc("");
      setShowComposeCcBcc(false);
      setComposeSubject(prefill?.subject ?? "");
      setComposeBody(prefill?.body ?? "");
      setComposeEditorDoc(prefill?.html ?? null);
      setComposeAttachments(prefill?.attachments ?? []);
      setComposeAttachmentError(prefill?.attachmentNotice ?? null);
      setComposeError(null);
      setShowCompose(true);
    },
    [accounts, accountFilter],
  );

  const pickComposeAttachments = useCallback(
    (files: FileList | null) => {
      if (!files || files.length === 0) return;
      let total = composeAttachments.reduce((sum, item) => sum + item.size, 0);
      const seen = new Set(composeAttachments.map((item) => item.key));
      const accepted: ComposeAttachment[] = [];
      const rejected: string[] = [];
      let duplicates = 0;

      for (const file of Array.from(files)) {
        const key = `file:${file.name}:${file.size}:${file.lastModified}`;
        if (seen.has(key)) {
          duplicates += 1;
          continue;
        }
        if (total + file.size > MAX_ATTACHMENT_BYTES) {
          rejected.push(file.name);
          continue;
        }
        seen.add(key);
        total += file.size;
        accepted.push({
          key,
          source: "file",
          name: file.name,
          size: file.size,
          mime: file.type || "application/octet-stream",
          file,
        });
      }

      if (accepted.length > 0) {
        setComposeAttachments((prev) => [...prev, ...accepted]);
      }
      const notices: string[] = [];
      if (rejected.length > 0) {
        notices.push(
          `Skipped ${rejected.join(", ")} — attachments are limited to 12 MB in total.`,
        );
      }
      if (duplicates > 0) {
        notices.push(
          `${duplicates} duplicate file${duplicates === 1 ? "" : "s"} ignored.`,
        );
      }
      setComposeAttachmentError(notices.length > 0 ? notices.join(" ") : null);
    },
    [composeAttachments],
  );

  const removeComposeAttachment = useCallback((key: string) => {
    setComposeAttachments((prev) => prev.filter((item) => item.key !== key));
    setComposeAttachmentError(null);
  }, []);

  const handleComposeEditorLoad = useCallback((frame: HTMLIFrameElement) => {
    const doc = frame.contentDocument;
    if (!doc?.body) return;
    try {
      doc.designMode = "on";
    } catch (e) {
      console.error("enabling compose editor:", e);
    }
    // Links in a forwarded message are content, not navigation. Keep clicks
    // in the editor so the message never navigates away while editing.
    doc.addEventListener("click", (event) => {
      const target = event.target as Element | null;
      if (target?.closest?.("a")) event.preventDefault();
    });
    doc.addEventListener("input", () => {
      setComposeBody(extractComposeText(doc));
    });
    setComposeBody(extractComposeText(doc));
  }, []);

  const sendCompose = useCallback(async () => {
    const to = parseRecipients(composeTo);
    const cc = parseRecipients(composeCc);
    const bcc = parseRecipients(composeBcc);
    if (to.length === 0) {
      setComposeError("Add at least one recipient in To.");
      return;
    }
    const invalid = [...to, ...cc, ...bcc].filter(
      (address) => !EMAIL_PATTERN.test(address),
    );
    if (invalid.length > 0) {
      setComposeError(
        `Check ${invalid.length === 1 ? "this address" : "these addresses"}: ${invalid.join(", ")}`,
      );
      return;
    }
    if (!composeSubject.trim()) {
      setComposeError("Add a subject before sending.");
      return;
    }
    let bodyText = composeBody;
    let bodyHtml: string | null = null;
    let inlineImages: SendInlineImage[] = [];
    if (composeEditorDoc !== null) {
      const doc = composeEditorRef.current?.contentDocument;
      if (!doc?.body) {
        setComposeError("The message editor is still loading. Try again in a moment.");
        return;
      }
      bodyText = extractComposeText(doc);
      if (!bodyText.trim()) {
        setComposeError("Write a message before sending.");
        return;
      }
      const serialized = serializeComposeHtml(doc);
      bodyHtml = serialized.html;
      inlineImages = serialized.inlineImages;
    } else if (!composeBody.trim()) {
      setComposeError("Write a message before sending.");
      return;
    }
    if (composeAttachmentBytes > MAX_ATTACHMENT_BYTES) {
      setComposeError("Attachments are limited to 12 MB in total.");
      return;
    }

    setComposeSending(true);
    setComposeError(null);
    try {
      const attachments = await Promise.all(
        composeAttachments.map(async (item) => ({
          filename: item.name,
          mime: item.mime || "application/octet-stream",
          dataBase64:
            item.source === "file"
              ? await fileToBase64(item.file)
              : item.dataBase64,
        })),
      );
      const msg = await invoke<string>("send_email", {
        accountId: composeAccountId,
        to,
        cc,
        bcc,
        subject: composeSubject,
        body: bodyText,
        bodyHtml,
        inlineImages,
        attachments,
      });
      setShowCompose(false);
      pushToast("success", msg);
    } catch (e) {
      setComposeError(String(e));
    } finally {
      setComposeSending(false);
    }
  }, [
    composeAccountId,
    composeTo,
    composeCc,
    composeBcc,
    composeSubject,
    composeBody,
    composeEditorDoc,
    composeAttachments,
    composeAttachmentBytes,
    pushToast,
  ]);

  // Forward: open the compose modal prefilled with a quoted copy of the open
  // message and its original attachments. Attachment bytes are fetched first
  // (and capped at 12 MB by the backend) so a failed or slow download never
  // lets the user send a forward that silently lost its files.
  const forwardSelected = useCallback(async () => {
    if (!detail || forwardPreparing) return;
    const d = detail;
    setForwardPreparing(true);
    try {
      let payload: ForwardedAttachments = { attachments: [], skipped: [] };
      if (d.attachments.length > 0) {
        payload = await invoke<ForwardedAttachments>(
          "fetch_forward_attachments",
          { messageId: d.id },
        );
      }
      const originals: ComposeAttachment[] = payload.attachments.map((att) => ({
        key: `forward:${d.id}:${att.index}`,
        source: "forwarded",
        name: att.filename,
        size: att.size,
        mime: att.mime,
        dataBase64: att.dataBase64,
      }));
      const skippedNotice =
        payload.skipped.length > 0
          ? `Skipped ${payload.skipped
              .map((att) => `${att.filename} (${formatSize(att.size)})`)
              .join(", ")} from the original attachments — attachments are limited to 12 MB in total.`
          : null;
      openCompose({
        mode: "forward",
        accountId: d.accountId,
        subject: forwardSubject(d.subject),
        body: buildForwardBody(d, d.bodyText),
        html: d.bodyHtml ? buildForwardComposeDocument(d, d.bodyHtml) : undefined,
        attachments: originals,
        attachmentNotice: skippedNotice,
      });
    } catch (e) {
      pushToast("error", `Couldn't prepare forward: ${String(e)}`);
    } finally {
      setForwardPreparing(false);
    }
  }, [detail, forwardPreparing, openCompose, pushToast]);

  // Switching account (sidebar row or top dropdown) navigates to that
  // account's inbox list — closing any open message, even one loaded from
  // a different account.
  const navigateToAccount = useCallback(
    (id: number | null) => {
      selectAccount(id);
      setActiveTab("inbox");
      setShowSettings(false);
      setSelectedMessageId(null);
      setDetail(null);
      setError(null);
    },
    [selectAccount],
  );

  // Home button: back to the Inbox in one click from any folder, search or
  // open message, without changing the selected account.
  const goHome = useCallback(() => {
    setActiveTab("inbox");
    setShowSettings(false);
    setAccountMenuOpen(false);
    setSelectedMessageId(null);
    setDetail(null);
    setError(null);
    setSearchQuery("");
    setUnreadOnly(false);
  }, []);

  // --- Derived display data ---------------------------------------------------

  const displayProviders = useMemo(
    () =>
      PROVIDER_ORDER.map((id) => ({
        id,
        label: PROVIDER_LABELS[id] ?? id,
        preset: presets.find((p) => p.id === id),
      })),
    [presets],
  );

  const selectedAccount = accounts.find((a) => a.id === accountFilter) ?? null;

  // INBOX unread total for the selected account (or all accounts), from the
  // backend counts query — accurate even when the loaded list is paged.
  const unreadCount = useMemo(
    () =>
      accountFilter === null
        ? unreadCounts.reduce((n, c) => n + c.unread, 0)
        : (unreadCounts.find((c) => c.accountId === accountFilter)?.unread ?? 0),
    [unreadCounts, accountFilter],
  );

  const unreadFor = useCallback(
    (id: number) =>
      unreadCounts.find((c) => c.accountId === id)?.unread ?? 0,
    [unreadCounts],
  );

  // WhatsApp-style taskbar badge: total INBOX unread across ALL accounts,
  // regardless of which account is selected in the UI.
  const totalUnread = useMemo(
    () => unreadCounts.reduce((n, c) => n + c.unread, 0),
    [unreadCounts],
  );
  useEffect(() => {
    void invoke("set_taskbar_badge", { count: totalUnread }).catch(() => {
      // Badge APIs are platform-specific (Windows overlay / macOS dock);
      // unsupported platforms simply skip it.
    });
  }, [totalUnread]);

  // Folder/account/search scoping happens in the backend (reloadMessages);
  // only the unread-only Filter toggle is applied here.
  const filteredMessages = useMemo(
    () => (unreadOnly ? messages.filter((m) => m.unread) : messages),
    [messages, unreadOnly],
  );

  const grouped = useMemo(() => {
    const groups: { label: string; items: UnifiedMessage[] }[] = [];
    for (const m of filteredMessages) {
      const label = dayLabel(m.date);
      const last = groups[groups.length - 1];
      if (last && last.label === label) last.items.push(m);
      else groups.push({ label, items: [m] });
    }
    return groups;
  }, [filteredMessages]);

  const activeTabLabel = TABS.find((t) => t.id === activeTab)?.label ?? "Inbox";

  return (
    <main className="app-shell">
      {/* ---------- Sidebar ---------- */}
      <aside
        className={isIconOnly ? "sidebar icon-only" : "sidebar"}
        ref={sidebarRef}
        style={
          sidebarWidth !== null
            ? ({ "--sidebar-width": `${sidebarWidth}px` } as React.CSSProperties)
            : undefined
        }
      >
        <div className="brand">
          <LogoMark />
          <span className="brand-name">One Mail</span>
          <button
            type="button"
            className="brand-home"
            onClick={goHome}
            title="Home — Inbox"
            aria-label="Go to Inbox"
          >
            <HomeIcon />
          </button>
        </div>

        <button
          className="compose-btn"
          onClick={() => openCompose()}
          aria-label="Compose"
          title="Compose"
        >
          <PencilIcon />
          <span className="compose-label">Compose</span>
        </button>

        <div className="sidebar-scroll">
          <h2 className="section-label">Accounts</h2>

          {displayProviders.map(({ id, label }) => {
            const providerAccounts = accounts.filter((a) => a.provider === id);
            const isCollapsed = !!collapsed[id];
            const comingSoon = COMING_SOON_PROVIDERS.has(id);
            return (
              <section className="provider-group" key={id}>
                <button
                  type="button"
                  className="provider-header"
                  disabled={comingSoon}
                  aria-expanded={!isCollapsed}
                  aria-label={`${isCollapsed ? "Expand" : "Collapse"} ${label}`}
                  title={
                    comingSoon
                      ? `${label} — coming soon`
                      : isIconOnly
                        ? `${label} — click to expand sidebar`
                        : label
                  }
                  onClick={() => {
                    if (isIconOnly) {
                      persistSidebarWidth(300);
                      setCollapsed((c) => ({ ...c, [id]: false }));
                      return;
                    }
                    setCollapsed((c) => ({ ...c, [id]: !c[id] }));
                  }}
                >
                  <ProviderIcon id={id} />
                  <span className="provider-label">{label}</span>
                  {comingSoon ? (
                    <span className="provider-soon">Soon</span>
                  ) : (
                    <span className="chevron-btn" aria-hidden="true">
                      <ChevronDown />
                    </span>
                  )}
                </button>
                {!isCollapsed &&
                  providerAccounts.map((a) => {
                    const selected = accountFilter === a.id;
                    return (
                      <div
                        key={a.id}
                        className={`account-row${selected ? " selected" : ""}`}
                      >
                        <button
                          className="account-select"
                          onClick={() => navigateToAccount(a.id)}
                          title={a.email}
                        >
                          {a.displayName || a.email}
                          {unreadFor(a.id) > 0 && (
                            <span className="account-unread">
                              {unreadFor(a.id)} unread
                            </span>
                          )}
                        </button>
                        <div className="account-actions">
                          <button
                            className="account-action"
                            title="Test connection"
                            onClick={() => void testAccount(a)}
                            disabled={formBusy}
                          >
                            Test
                          </button>
                          <button
                            className="account-action"
                            title="Remove account"
                            onClick={() => void deleteAccount(a)}
                            disabled={formBusy}
                          >
                            ✕
                          </button>
                        </div>
                      </div>
                    );
                  })}
              </section>
            );
          })}

          {showAdd && (
            <form
              ref={addFormRef}
              className="add-form"
              onSubmit={(e) => {
                e.preventDefault();
                void addAccount();
              }}
            >
              <label>
                Provider
                <select
                  value={formProvider}
                  onChange={(e) => {
                    setFormProvider(e.currentTarget.value);
                    setOauthSignedIn(false);
                  }}
                >
                  {presets.map((p) => (
                    <option
                      key={p.id}
                      value={p.id}
                      disabled={COMING_SOON_PROVIDERS.has(p.id)}
                    >
                      {p.label}
                      {COMING_SOON_PROVIDERS.has(p.id) ? " — coming soon" : ""}
                    </option>
                  ))}
                </select>
              </label>

              {selectedPreset && selectedPreset.variants.length > 1 && (
                <label>
                  Account type / region
                  <select
                    value={formVariant}
                    onChange={(e) => setFormVariant(e.currentTarget.value)}
                  >
                    {selectedPreset.variants.map((v) => (
                      <option key={v.value} value={v.value}>
                        {v.label} — {v.imapHost}
                      </option>
                    ))}
                  </select>
                </label>
              )}

              <label>
                Email address
                <input
                  type="email"
                  value={formEmail}
                  onChange={(e) => setFormEmail(e.currentTarget.value)}
                  placeholder="you@example.com"
                  required
                />
              </label>

              {!isOauth && (
                <label>
                  Password / app password
                  <span className="password-wrap">
                    <input
                      className="password-input"
                      type={showPassword ? "text" : "password"}
                      value={formPassword}
                      onChange={(e) => setFormPassword(e.currentTarget.value)}
                      placeholder="Stored only in the OS keychain"
                      autoComplete="off"
                      required
                    />
                    <button
                      type="button"
                      className="password-eye"
                      onClick={() => setShowPassword((v) => !v)}
                      aria-label={showPassword ? "Hide password" : "Show password"}
                      aria-pressed={showPassword}
                      title={showPassword ? "Hide password" : "Show password"}
                    >
                      {showPassword ? <EyeOffIcon /> : <EyeIcon />}
                    </button>
                  </span>
                </label>
              )}

              <label>
                Display name (optional)
                <input
                  value={formName}
                  onChange={(e) => setFormName(e.currentTarget.value)}
                  placeholder="e.g. Work"
                />
              </label>

              <p className="setup-steps">{SETUP_STEPS[formProvider]}</p>

              {isOauth && !oauthSignedIn ? (
                signingIn ? (
                  <div className="form-actions google-row">
                    <button
                      type="button"
                      className="google-signin-btn"
                      disabled
                    >
                      Waiting for sign-in…
                    </button>
                    <button type="button" onClick={() => void cancelSignIn()}>
                      Cancel
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    className="google-signin-btn"
                    onClick={() => void signIn()}
                    disabled={formBusy}
                  >
                    {formProvider === "outlook"
                      ? "Sign in with Microsoft"
                      : "Sign in with Google"}
                  </button>
                )
              ) : (
                <div className="form-actions">
                  <button
                    type="button"
                    onClick={() => void testDraft()}
                    disabled={formBusy}
                  >
                    Test connection
                  </button>
                  <button type="submit" disabled={formBusy}>
                    Add account
                  </button>
                </div>
              )}
            </form>
          )}
        </div>

        <button
          className="add-account-btn"
          onClick={() => {
            if (isIconOnly) persistSidebarWidth(300);
            setShowAdd((v) => !v);
          }}
          disabled={formBusy}
          aria-label="Add account"
          title="Add account"
        >
          <PlusIcon />
          <span className="add-label">Add account</span>
        </button>

        <button
          type="button"
          className="settings-btn"
          title="Settings"
          aria-label="Settings"
          onClick={() => {
            setShowSettings(true);
            setSelectedMessageId(null);
            setDetail(null);
          }}
        >
          <SettingsGearIcon />
          <span className="settings-label">Settings</span>
        </button>
      </aside>

      <div
        className="sidebar-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label="Resize sidebar"
        tabIndex={0}
        onPointerDown={onSidebarResizeDown}
        onPointerMove={onSidebarResizeMove}
        onPointerUp={onSidebarResizeUp}
        onPointerCancel={onSidebarResizeUp}
        onKeyDown={onSidebarResizeKey}
      >
        <span className="resizer-grip" aria-hidden="true" />
      </div>

      {/* ---------- Main ---------- */}
      <section className="main">
        <header className="topbar">
          <div className="account-selector">
            <button
              className="account-selector-btn"
              aria-haspopup="listbox"
              aria-expanded={accountMenuOpen}
              onClick={() => setAccountMenuOpen((v) => !v)}
            >
              {selectedAccount ? selectedAccount.email : "All accounts"}
              <ChevronDown />
            </button>
            <div className="title-inline">
              <h1>{activeTabLabel}</h1>
              {activeTab === "inbox" && (
                <span className="unread-count">{unreadCount} unread</span>
              )}
            </div>
            {accountMenuOpen && (
              <>
                <button
                  className="menu-backdrop"
                  aria-label="Close account menu"
                  onClick={() => setAccountMenuOpen(false)}
                />
                <div className="account-menu" role="listbox">
                  <button
                    role="option"
                    aria-selected={accountFilter === null}
                    className={accountFilter === null ? "active" : ""}
                    onClick={() => {
                      navigateToAccount(null);
                      setAccountMenuOpen(false);
                    }}
                  >
                    All accounts
                  </button>
                  {accounts.map((a) => (
                    <button
                      key={a.id}
                      role="option"
                      aria-selected={accountFilter === a.id}
                      className={accountFilter === a.id ? "active" : ""}
                      onClick={() => {
                        navigateToAccount(a.id);
                        setAccountMenuOpen(false);
                      }}
                    >
                      <span
                        className="account-dot"
                        style={{ backgroundColor: a.color }}
                        aria-hidden
                      />
                      {a.email}
                      {unreadFor(a.id) > 0 && (
                        <span className="menu-unread">{unreadFor(a.id)} unread</span>
                      )}
                      <span className="menu-provider">{a.provider}</span>
                    </button>
                  ))}
                </div>
              </>
            )}
          </div>

          <div className="topbar-right">
            <div className="search-box">
              <SearchIcon />
              <input
                type="text"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.currentTarget.value)}
                onKeyDown={(e) => {
                  if (e.key === "Escape") clearSearch();
                }}
                placeholder="Search mail"
                aria-label="Search mail"
              />
              {searchQuery && (
                <button
                  type="button"
                  className="search-clear"
                  aria-label="Clear search"
                  title="Clear search"
                  onClick={clearSearch}
                >
                  ✕
                </button>
              )}
            </div>
          </div>
        </header>

        <div className="content">
          {showSettings ? (
            <section className="settings-page">
              <div className="settings-head">
                <button
                  type="button"
                  className="btn"
                  onClick={() => setShowSettings(false)}
                >
                  ← Back
                </button>
                <h2 className="settings-title">Settings</h2>
              </div>

              <div className="settings-grid">
                <section className="settings-card">
                  <h3>Background</h3>
                  <label className="setting-row">
                    <input
                      type="checkbox"
                      checked={runOnStartup}
                      onChange={() => void toggleRunOnStartup()}
                    />
                    <span>
                      Run on startup
                      <small>
                        Launch One Mail automatically when you sign in to your
                        PC (starts hidden in the system tray).
                      </small>
                    </span>
                  </label>
                  <label className="setting-row">
                    <input
                      type="checkbox"
                      checked={closeToTray}
                      onChange={() => void toggleCloseToTray()}
                    />
                    <span>
                      Run in background
                      <small>
                        Closing the window hides One Mail to the system tray
                        instead of quitting — mail, badge, and notifications
                        keep working. Use Exit in the tray menu to quit fully.
                      </small>
                    </span>
                  </label>
                </section>

                <section className="settings-card">
                  <h3>Appearance</h3>
                  <div
                    className="theme-options"
                    role="radiogroup"
                    aria-label="Theme"
                  >
                    {THEMES.map((t) => (
                      <label
                        className={`option-tile theme-tile${
                          theme === t.id ? " selected" : ""
                        }`}
                        key={t.id}
                        title={t.description}
                      >
                        <span
                          className={`theme-swatch theme-swatch-${t.id}`}
                          aria-hidden="true"
                        >
                          <span className="sw-sidebar" />
                          <span className="sw-accent" />
                        </span>
                        <span className="option-label">
                          <input
                            type="radio"
                            name="theme"
                            value={t.id}
                            checked={theme === t.id}
                            onChange={() => setTheme(t.id)}
                          />
                          {t.label}
                        </span>
                      </label>
                    ))}
                  </div>
                  <div className="setting-row static zoom-row">
                    <span>
                      Zoom
                      <small>
                        Ctrl + + / Ctrl + - or Ctrl + mouse wheel scales the
                        whole app. Ctrl + 0 resets to 100%.
                      </small>
                    </span>
                    <div className="zoom-control">
                      <button
                        type="button"
                        className="btn zoom-step"
                        onClick={() => changeZoom(-ZOOM_STEP)}
                        disabled={zoomPercent <= ZOOM_MIN}
                        aria-label="Zoom out"
                      >
                        −
                      </button>
                      <span className="zoom-value">{zoomPercent}%</span>
                      <button
                        type="button"
                        className="btn zoom-step"
                        onClick={() => changeZoom(ZOOM_STEP)}
                        disabled={zoomPercent >= ZOOM_MAX}
                        aria-label="Zoom in"
                      >
                        +
                      </button>
                    </div>
                  </div>
                </section>

                <section className="settings-card">
                  <h3>Font</h3>
                  <div
                    className="font-options"
                    role="radiogroup"
                    aria-label="Font"
                  >
                    {FONTS.map((f) => (
                      <label
                        className={`option-tile font-tile${
                          font === f.id ? " selected" : ""
                        }`}
                        key={f.id}
                        title={f.description}
                      >
                        <input
                          type="radio"
                          name="font"
                          value={f.id}
                          checked={font === f.id}
                          onChange={() => setFont(f.id)}
                        />
                        <span
                          className="font-sample"
                          style={{ fontFamily: f.stack }}
                          aria-hidden="true"
                        >
                          Aa
                        </span>
                        <span className="option-label">{f.label}</span>
                      </label>
                    ))}
                  </div>
                </section>

                <section className="settings-card">
                  <h3>Updates</h3>
                  <div className="setting-row static">
                    <span>Version</span>
                    <span className="setting-value">{appVersion || "—"}</span>
                  </div>
                  {updateMode === "package-manager" ? (
                    <>
                      <button
                        type="button"
                        className="release-link"
                        onClick={() =>
                          void openUrl(
                            "https://github.com/pritamdev-bit/one-mail/releases/latest",
                          )
                        }
                      >
                        View releases on GitHub ↗
                      </button>
                      <p className="update-status">
                        Updates for this install are handled by your package
                        manager (pacman, apt or dnf) — update One Mail there.
                      </p>
                    </>
                  ) : (
                    <>
                      <div className="update-row">
                        <button
                          type="button"
                          className="btn"
                          onClick={() => void checkForUpdates()}
                          disabled={
                            updateStatus.kind === "checking" ||
                            updateStatus.kind === "downloading"
                          }
                        >
                          Check for updates
                        </button>
                        <button
                          type="button"
                          className="release-link"
                          onClick={() =>
                            void openUrl(
                              "https://github.com/pritamdev-bit/one-mail/releases/latest",
                            )
                          }
                        >
                          View releases on GitHub ↗
                        </button>
                        {updateStatus.kind === "available" && (
                          <button
                            type="button"
                            className="btn accent-btn"
                            onClick={() => void installUpdate()}
                          >
                            Install update
                          </button>
                        )}
                        {updateStatus.kind === "ready" && (
                          <button
                            type="button"
                            className="btn accent-btn"
                            onClick={() => void relaunch()}
                          >
                            Restart now
                          </button>
                        )}
                      </div>
                      {updateStatus.kind !== "idle" && (
                        <p
                          className={`update-status update-status-${updateStatus.kind}`}
                          role="status"
                        >
                          {updateStatus.message}
                        </p>
                      )}
                    </>
                  )}
                </section>
              </div>

              <p className="settings-footnote">
                One Mail — Multi-account email client
              </p>
            </section>
          ) : (
            <>
          {selectedMessageId === null && (
          <nav className="tabs" aria-label="Mail folders">
            <div className="tab-list">
              {TABS.map((t) => (
                <button
                  key={t.id}
                  className={activeTab === t.id ? "tab active" : "tab"}
                  aria-pressed={activeTab === t.id}
                  onClick={() => setActiveTab(t.id)}
                >
                  <SectionIcon id={t.id} />
                  {t.label}
                </button>
              ))}
            </div>
            <div className="tab-actions">
              <button
                type="button"
                className="icon-btn refresh-btn"
                title="Refresh"
                aria-label="Refresh"
                onClick={() => void syncAndReload()}
                disabled={loading || signingIn}
              >
                <RefreshIcon />
              </button>
              <button
                className={`filter-btn${unreadOnly ? " active" : ""}`}
                aria-pressed={unreadOnly}
                title="Show unread only"
                onClick={() => setUnreadOnly((v) => !v)}
              >
                <SlidersIcon />
                Filter
              </button>
            </div>
          </nav>
          )}

          {syncStatus && !error && selectedMessageId === null && (
            <p className="status-line">{syncStatus}</p>
          )}

          {status && !error && <p className="status-line">{status}</p>}

          {error && (
            <div className="inbox-error" role="alert">
              <pre>{error}</pre>
            </div>
          )}

          {fetchErrors.length > 0 && (
            <div className="inbox-error" role="alert">
              <strong>Some accounts could not sync:</strong>
              <ul className="sync-error-list">
                {fetchErrors.map((e) => {
                  const account = accounts.find((a) => a.id === e.accountId);
                  const providerLabel = account
                    ? PROVIDER_LABELS[account.provider] ?? "Sign-in"
                    : "Sign-in";
                  const busy = reauthAccountId === e.accountId;
                  return (
                    <li
                      key={e.accountId}
                      className={e.needsReauth ? "sync-error reauth" : "sync-error"}
                    >
                      <span
                        className="sync-error-message"
                        title={e.needsReauth ? e.message : undefined}
                      >
                        <strong>{e.email}:</strong>{" "}
                        {e.needsReauth
                          ? `${providerLabel} sign-in expired. Reconnect to resume syncing.`
                          : e.message}
                      </span>
                      {e.needsReauth &&
                        account?.authType === "oauth2" &&
                        (busy ? (
                          <button
                            type="button"
                            className="btn small"
                            onClick={() => void cancelReconnect()}
                          >
                            Cancel sign-in
                          </button>
                        ) : (
                          <button
                            type="button"
                            className="btn small accent-btn"
                            onClick={() => void reconnectAccount(e.accountId)}
                            disabled={
                              reauthAccountId !== null || signingIn || formBusy
                            }
                          >
                            Reconnect
                          </button>
                        ))}
                    </li>
                  );
                })}
              </ul>
              {fetchErrors.some(
                (e) =>
                  e.needsReauth &&
                  accounts.some(
                    (a) => a.id === e.accountId && a.provider === "gmail",
                  ),
              ) && (
                <p className="sync-error-hint">
                  Gmail sign-ins expire every 7 days while the Google OAuth
                  app is in Testing mode. Reconnecting renews access for
                  another 7 days.
                </p>
              )}
            </div>
          )}

          {loading && !status && !syncStatus && (
            <p className="status-line">Connecting to your accounts…</p>
          )}

          {!loading && selectedMessageId === null && accounts.length === 0 && (
            <p className="empty-state">
              Add an account (bottom-left) to see your unified inbox here.
            </p>
          )}

          {!loading &&
            selectedMessageId === null &&
            accounts.length > 0 &&
            filteredMessages.length === 0 &&
            !error && (
              <p className="empty-state">
                {searchQuery.trim() || unreadOnly
                  ? "No messages match the current search/filter."
                  : activeTab === "starred"
                    ? "No starred messages yet — click the ☆ on any message to star it."
                    : activeTab === "inbox"
                      ? "No messages to show yet."
                      : `No messages in ${activeTabLabel} yet.`}
              </p>
            )}

          {selectedMessageId !== null ? (
            <section className="reading-pane">
              <div className="reading-actions">
                <button
                  type="button"
                  className="btn"
                  onClick={() => void closeDetail()}
                >
                  ← Back
                </button>
                {detail && (
                  <>
                    <button
                      type="button"
                      className="btn"
                      onClick={() =>
                        openCompose({
                          accountId: detail.accountId,
                          to: detail.fromAddr ?? "",
                          subject: detail.subject.toLowerCase().startsWith("re:")
                            ? detail.subject
                            : `Re: ${detail.subject}`,
                        })
                      }
                    >
                      Reply
                    </button>
                    <button
                      type="button"
                      className="btn"
                      disabled={forwardPreparing}
                      onClick={() => void forwardSelected()}
                    >
                      {forwardPreparing ? "Preparing…" : "Forward"}
                    </button>
                    <button
                      type="button"
                      className="btn"
                      onClick={() => void toggleRead()}
                    >
                      {detail.isRead ? "Mark unread" : "Mark read"}
                    </button>
                    <button
                      type="button"
                      className={`btn${detail.flagged ? " active" : ""}`}
                      aria-pressed={detail.flagged}
                      disabled={actionBusy}
                      onClick={() => void toggleFlagged(detail)}
                    >
                      {detail.flagged ? "Unstar" : "Star"}
                    </button>
                    {detail.folder === "inbox" && (
                      <button
                        type="button"
                        className="btn"
                        disabled={actionBusy}
                        onClick={() => void moveSelected("archive")}
                      >
                        Archive
                      </button>
                    )}
                    {(detail.folder === "trash" || detail.folder === "archive") && (
                      <button
                        type="button"
                        className="btn"
                        disabled={actionBusy}
                        onClick={() => void moveSelected("inbox")}
                      >
                        Restore to Inbox
                      </button>
                    )}
                    {detail.folder === "trash" ? (
                      <button
                        type="button"
                        className="btn accent-btn"
                        disabled={actionBusy}
                        onClick={() => void moveSelected("expunge")}
                      >
                        Delete permanently
                      </button>
                    ) : (
                      detail.folder !== "sent" &&
                      detail.folder !== "drafts" && (
                        <button
                          type="button"
                          className="btn"
                          disabled={actionBusy}
                          onClick={() => void moveSelected("trash")}
                        >
                          Delete
                        </button>
                      )
                    )}
                  </>
                )}
              </div>

              {detailLoading && (
                <p className="status-line">Loading message…</p>
              )}

              {detail && (
                <>
                  <h2 className="reading-subject">{detail.subject}</h2>
                  <p className="reading-meta">
                    <span
                      className="account-dot"
                      style={{ backgroundColor: detail.color }}
                      aria-hidden="true"
                    />
                    {detail.fromName && detail.fromAddr
                      ? `${detail.fromName} <${detail.fromAddr}>`
                      : (detail.fromAddr ?? "(unknown sender)")}
                    {detail.date && ` · ${new Date(detail.date).toLocaleString()}`}
                    {` · ${detail.provider} — ${detail.email}`}
                  </p>

                  {detail.attachments.length > 0 && (
                    <div className="attachments-wrap">
                      <div className="attachments">
                        {detail.attachments.map((att) => (
                          <span key={att.index} className="attachment-chip">
                            {att.filename} ({formatSize(att.size)})
                            <button
                              type="button"
                              className="btn small"
                              disabled={savingIndex === att.index}
                              title={
                                savedPaths[att.index]
                                  ? `Saved to ${savedPaths[att.index]}`
                                  : `Save ${att.filename} to Downloads`
                              }
                              onClick={() => void saveAttachment(att)}
                            >
                              {savingIndex === att.index
                                ? "Saving…"
                                : savedPaths[att.index]
                                  ? "Saved ✓"
                                  : "Save"}
                            </button>
                          </span>
                        ))}
                      </div>
                      {attachmentError && (
                        <p className="attachment-error" role="alert">
                          {attachmentError}
                        </p>
                      )}
                    </div>
                  )}

                  {shouldRenderMarkdown(detail) && detail.bodyText ? (
                    <iframe
                      key={`${detail.id}-md`}
                      className="email-frame"
                      title="Email content"
                      sandbox="allow-same-origin"
                      onLoad={(event) =>
                        attachEmailLinkHandler(event.currentTarget)
                      }
                      srcDoc={wrapEmailDoc(renderMarkdown(detail.bodyText))}
                    />
                  ) : detail.bodyHtml ? (
                    <iframe
                      key={`${detail.id}-html`}
                      className="email-frame"
                      title="Email content"
                      sandbox="allow-same-origin"
                      onLoad={(event) =>
                        attachEmailLinkHandler(event.currentTarget)
                      }
                      srcDoc={wrapEmailDoc(
                        sanitizeEmailHtml(detail.bodyHtml, true),
                      )}
                    />
                  ) : detail.bodyText ? (
                    <pre className="email-text">{detail.bodyText}</pre>
                  ) : (
                    <p className="empty-state">
                      No readable body for this message.
                    </p>
                  )}
                </>
              )}
            </section>
          ) : (
            grouped.map((g) => (
              // Key by first message id, NOT the day label: relevance-ordered
              // search results repeat the same label (Today/Dec 6/…) in
              // several groups, and duplicate keys corrupt React's
              // reconciliation — the stale search DOM then survives even
              // after the query (and the underlying list) is cleared.
              <section key={g.items[0] ? `g-${g.items[0].id}` : g.label} className="day-group">
                <h2>{g.label}</h2>
                <ul className="message-list">
                  {g.items.map((m) => (
                    <li
                      key={m.id}
                      className={m.unread ? "message-row unread" : "message-row"}
                      title={`${m.provider} · ${m.email}`}
                      tabIndex={0}
                      onMouseEnter={() => schedulePrefetch(m.id)}
                      onMouseLeave={cancelPrefetch}
                      onFocus={() => schedulePrefetch(m.id)}
                      onBlur={cancelPrefetch}
                      onClick={() => {
                        cancelPrefetch();
                        void openMessage(m);
                      }}
                      onKeyDown={(e) => {
                        if (e.key === "Enter" || e.key === " ") {
                          e.preventDefault();
                          void openMessage(m);
                        }
                      }}
                    >
                      <span className="unread-dot" aria-hidden="true" />
                      <span className="message-sender">{senderLabel(m)}</span>
                      <span className="message-subject">
                        {m.subject}
                        {m.snippet && (
                          <span className="message-snippet"> — {m.snippet}</span>
                        )}
                      </span>
                      <button
                        type="button"
                        className={m.flagged ? "row-star flagged" : "row-star"}
                        title={m.flagged ? "Unstar" : "Star"}
                        aria-label={m.flagged ? "Unstar message" : "Star message"}
                        aria-pressed={m.flagged}
                        onClick={(e) => {
                          e.stopPropagation();
                          void toggleFlagged(m);
                        }}
                      >
                        <StarIcon />
                      </button>
                      <span className="message-date">{rowDate(m.date)}</span>
                    </li>
                  ))}
                </ul>
              </section>
            )))}
            </>
          )}
        </div>
      </section>

      {showCompose && (
        <div className="modal-overlay" role="dialog" aria-modal="true" aria-label="Compose message">
          <form
            className="compose-form"
            onSubmit={(e) => {
              e.preventDefault();
              void sendCompose();
            }}
          >
            <div className="compose-head">
              <h2>{composeMode === "forward" ? "Forward Message" : "New Message"}</h2>
              <button
                type="button"
                className="btn small"
                onClick={() => setShowCompose(false)}
                disabled={composeSending}
                aria-label="Close compose"
              >
                ✕
              </button>
            </div>

            <label>
              From
              <select
                value={composeAccountId}
                onChange={(e) => setComposeAccountId(Number(e.currentTarget.value))}
              >
                {accounts.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.email} ({a.provider})
                  </option>
                ))}
              </select>
            </label>

            <div className="compose-recipient-row">
              <label>
                To
                <input
                  ref={composeToRef}
                  type="text"
                  value={composeTo}
                  onChange={(e) => setComposeTo(e.currentTarget.value)}
                  placeholder="name@example.com, another@example.com"
                  autoComplete="off"
                  spellCheck={false}
                  required
                />
              </label>
              <button
                type="button"
                className="btn small compose-cc-toggle"
                onClick={() => setShowComposeCcBcc((visible) => !visible)}
                aria-expanded={showComposeCcBcc}
              >
                {showComposeCcBcc ? "Hide Cc/Bcc" : "Cc / Bcc"}
              </button>
            </div>

            {showComposeCcBcc && (
              <>
                <label>
                  Cc
                  <input
                    type="text"
                    value={composeCc}
                    onChange={(e) => setComposeCc(e.currentTarget.value)}
                    placeholder="Separate addresses with commas"
                    autoComplete="off"
                    spellCheck={false}
                  />
                </label>

                <label>
                  Bcc
                  <input
                    type="text"
                    value={composeBcc}
                    onChange={(e) => setComposeBcc(e.currentTarget.value)}
                    placeholder="Separate addresses with commas"
                    autoComplete="off"
                    spellCheck={false}
                  />
                </label>
              </>
            )}

            <label>
              Subject
              <input
                value={composeSubject}
                onChange={(e) => setComposeSubject(e.currentTarget.value)}
                placeholder="Subject"
              />
            </label>

            {composeEditorDoc !== null ? (
              <div className="compose-message-field">
                <span>Message</span>
                <iframe
                  ref={composeEditorRef}
                  className="compose-editor-frame"
                  title="Message"
                  sandbox="allow-same-origin"
                  srcDoc={composeEditorDoc}
                  onLoad={(e) => handleComposeEditorLoad(e.currentTarget)}
                />
              </div>
            ) : (
              <label>
                Message
                <textarea
                  rows={10}
                  value={composeBody}
                  onChange={(e) => setComposeBody(e.currentTarget.value)}
                  placeholder="Write your message…"
                />
              </label>
            )}

            <div className="compose-attachments">
              <div className="compose-attachment-bar">
                <button
                  type="button"
                  className="btn small compose-attach-btn"
                  onClick={() => composeFileInputRef.current?.click()}
                  disabled={composeSending}
                >
                  <PaperclipIcon />
                  Attach files
                </button>
                <span className="compose-attachment-budget">
                  {composeAttachments.length > 0
                    ? `${formatSize(composeAttachmentBytes)} of 12 MB attached`
                    : "Up to 12 MB total"}
                </span>
                <input
                  ref={composeFileInputRef}
                  type="file"
                  multiple
                  hidden
                  aria-label="Attach files"
                  onChange={(e) => {
                    pickComposeAttachments(e.currentTarget.files);
                    e.currentTarget.value = "";
                  }}
                />
              </div>

              {composeAttachments.length > 0 && (
                <ul className="compose-attachment-list">
                  {composeAttachments.map((item) => (
                    <li key={item.key} className="compose-attachment-item">
                      <PaperclipIcon />
                      <span className="compose-attachment-name" title={item.name}>
                        {item.name}
                      </span>
                      <span className="compose-attachment-size">
                        {formatSize(item.size)}
                      </span>
                      <button
                        type="button"
                        className="compose-attachment-remove"
                        onClick={() => removeComposeAttachment(item.key)}
                        disabled={composeSending}
                        aria-label={`Remove ${item.name}`}
                      >
                        ✕
                      </button>
                    </li>
                  ))}
                </ul>
              )}

              {composeAttachmentError && (
                <div className="compose-attachment-error" role="alert">
                  {composeAttachmentError}
                </div>
              )}
            </div>

            {composeError && (
              <div className="inbox-error" role="alert">
                <pre>{composeError}</pre>
              </div>
            )}

            <div className="form-actions compose-actions">
              <button
                type="button"
                className="btn"
                onClick={() => setShowCompose(false)}
                disabled={composeSending}
              >
                Cancel
              </button>
              <button
                type="submit"
                className="btn accent-btn"
                disabled={
                  composeSending ||
                  !composeTo.trim() ||
                  !composeSubject.trim() ||
                  !composeBody.trim()
                }
              >
                {composeSending ? "Sending…" : "Send"}
              </button>
            </div>
          </form>
        </div>
      )}

      <div className="toast-container" aria-live="polite">
        {toasts.map((t) => (
          <div
            key={t.id}
            className={`toast toast-${t.kind}${t.leaving ? " leaving" : ""}`}
            role={t.kind === "error" ? "alert" : "status"}
          >
            <span>{t.message}</span>
            <button
              type="button"
              className="toast-close"
              onClick={() => dismissToast(t.id)}
              aria-label="Dismiss notification"
            >
              ✕
            </button>
          </div>
        ))}
      </div>

      {zoomNotice !== null && (
        <div className="zoom-hud" role="status">
          Zoom {zoomNotice}%
        </div>
      )}
    </main>
  );
}

export default App;
