import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { marked } from "marked";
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

type ToastKind = "success" | "info" | "error";

interface Toast {
  id: number;
  kind: ToastKind;
  message: string;
  leaving?: boolean;
}

type TabId = "inbox" | "starred" | "sent" | "drafts";
const TABS: { id: TabId; label: string }[] = [
  { id: "inbox", label: "Inbox" },
  { id: "starred", label: "Starred" },
  { id: "sent", label: "Sent" },
  { id: "drafts", label: "Drafts" },
];

const SETUP_STEPS: Record<string, string> = {
  gmail:
    "Gmail uses OAuth2: click “Sign in with Google” below first, then add the account — its refresh token goes to the OS keychain. No IMAP-enable step needed (always on for personal accounts).",
  zoho:
    "Zoho: first enable IMAP in Zoho Mail webmail (Settings → Mail Accounts → IMAP Access). Then pick your account type/region above. Password: your account password — or, only if two-factor authentication is enabled, an app-specific password from Zoho Accounts.",
  yahoo:
    "Yahoo: Account Security page → “Create app password” under External connections (not available for all accounts), then use that generated password here.",
  icloud:
    "iCloud: turn on two-factor authentication, then create an app-specific password at account.apple.com → Sign-In and Security → App-Specific Passwords. The IMAP username is derived automatically (name part before “@”).",
};

const PROVIDER_ORDER = ["gmail", "zoho", "outlook", "icloud", "yahoo"];
const PROVIDER_LABELS: Record<string, string> = {
  gmail: "Gmail",
  zoho: "Zoho Mail",
  outlook: "Outlook",
  icloud: "iCloud Mail",
  yahoo: "Yahoo Mail",
};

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

function App() {
  const [accounts, setAccounts] = useState<Account[]>([]);
  const [presets, setPresets] = useState<ProviderPreset[]>([]);
  const [messages, setMessages] = useState<UnifiedMessage[]>([]);
  const [fetchErrors, setFetchErrors] = useState<AccountFetchError[]>([]);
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
  const [loading, setLoading] = useState(false);
  const [signingIn, setSigningIn] = useState(false);
  const [googleSignedIn, setGoogleSignedIn] = useState(false);

  const [accountFilter, setAccountFilter] = useState<number | null>(null); // null = all
  const accountFilterRef = useRef<number | null>(null);
  const initializedRef = useRef(false);
  const selectAccount = useCallback((id: number | null) => {
    accountFilterRef.current = id;
    setAccountFilter(id);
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
  const [savingIndex, setSavingIndex] = useState<number | null>(null);
  const [savedPaths, setSavedPaths] = useState<Record<number, string>>({});
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [showCompose, setShowCompose] = useState(false);
  const [composeAccountId, setComposeAccountId] = useState(0);
  const [composeTo, setComposeTo] = useState("");
  const [composeSubject, setComposeSubject] = useState("");
  const [composeBody, setComposeBody] = useState("");
  const [composeSending, setComposeSending] = useState(false);
  const [composeError, setComposeError] = useState<string | null>(null);

  const selectedPreset = useMemo(
    () => presets.find((p) => p.id === formProvider) ?? presets[0],
    [presets, formProvider],
  );
  const isOauth = selectedPreset?.authType === "oauth2";

  const syncInFlightRef = useRef(false);

  // Cache-first: accounts/presets + whatever is already in SQLite (instant,
  // works offline). The background sync below refreshes it.
  const loadAccountsAndCache = useCallback(async () => {
    const [accs, pres, cached] = await Promise.all([
      invoke<Account[]>("list_accounts"),
      invoke<ProviderPreset[]>("list_provider_presets"),
      invoke<UnifiedMessage[]>("get_cached_messages", { limit: 200 }),
    ]);
    setAccounts(accs);
    setPresets(pres);
    setMessages(cached);
    if (!initializedRef.current && accs.length > 0) {
      initializedRef.current = true;
      selectAccount(accs[0].id);
    } else if (
      accountFilterRef.current !== null &&
      !accs.some((a) => a.id === accountFilterRef.current)
    ) {
      selectAccount(accs[0]?.id ?? null);
    }
  }, [selectAccount]);

  // Network sync (UID-delta into SQLite), then re-read the cache.
  const syncAndReload = useCallback(async () => {
    if (syncInFlightRef.current) return;
    syncInFlightRef.current = true;
    setLoading(true);
    setError(null);
    setSyncStatus("Syncing accounts…");
    try {
      const result = await invoke<SyncAllResult>("sync_all_accounts", {
        limit: 50,
      });
      setFetchErrors(result.errors);
      await loadAccountsAndCache();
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
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
      syncInFlightRef.current = false;
    }
  }, [loadAccountsAndCache]);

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

  // Follow the OS preferred text size (Windows TextScaleFactor / GNOME
  // text-scaling-factor) while keeping IBM Plex Mono: CSS rem sizes scale
  // off the root font-size calc in App.css. Default (100%) = no change.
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

  const signIn = useCallback(async () => {
    setSigningIn(true);
    setError(null);
    setStatus("Opening Google sign-in in your browser…");
    try {
      const authUrl = await invoke<string>("begin_google_sign_in");
      await openUrl(authUrl);
      setStatus("Waiting for Google sign-in to complete in the browser…");
      const email = await invoke<string>("complete_google_sign_in");
      setStatus(`Signed in as ${email}. Loading messages…`);
      setFormEmail(email);
      setGoogleSignedIn(true);
      await loadAll();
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
  }, [loadAll]);

  const cancelSignIn = useCallback(async () => {
    try {
      await invoke("cancel_google_sign_in");
    } catch {
      // The pending complete_google_sign_in call reports the outcome.
    }
  }, []);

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
      await invoke("add_account", {
        provider: formProvider,
        email: formEmail,
        displayName: formName || undefined,
        password: formPassword || undefined,
        presetVariant: formVariant || undefined,
      });
      setFormPassword("");
      setGoogleSignedIn(false);
      setShowAdd(false);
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

  const openMessage = useCallback(async (m: UnifiedMessage) => {
    setSelectedMessageId(m.id);
    setDetail(null);
    setSavedPaths({});
    setAttachmentError(null);
    setDetailLoading(true);
    setStatus(null);
    try {
      const d = await invoke<MessageDetail>("fetch_message_detail", {
        messageId: m.id,
      });
      setDetail(d);
      if (!d.isRead) {
        setMessages((prev) =>
          prev.map((x) => (x.id === m.id ? { ...x, unread: false } : x)),
        );
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setDetailLoading(false);
    }
  }, []);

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
    } catch (e) {
      setError(String(e));
    }
  }, [detail]);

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
    (prefill?: { accountId: number; to: string; subject: string }) => {
      if (accounts.length === 0) {
        setStatus("Add an account first (bottom-left), then compose.");
        return;
      }
      setComposeAccountId(
        prefill?.accountId ?? accountFilter ?? accounts[0].id,
      );
      setComposeTo(prefill?.to ?? "");
      setComposeSubject(prefill?.subject ?? "");
      setComposeBody("");
      setComposeError(null);
      setShowCompose(true);
    },
    [accounts, accountFilter],
  );

  const sendCompose = useCallback(async () => {
    setComposeSending(true);
    setComposeError(null);
    try {
      const msg = await invoke<string>("send_email", {
        accountId: composeAccountId,
        to: composeTo,
        subject: composeSubject,
        body: composeBody,
      });
      setShowCompose(false);
      pushToast("success", msg);
    } catch (e) {
      setComposeError(String(e));
    } finally {
      setComposeSending(false);
    }
  }, [composeAccountId, composeTo, composeSubject, composeBody, pushToast]);

  // Switching account (sidebar row or top dropdown) navigates to that
  // account's inbox list — closing any open message, even one loaded from
  // a different account.
  const navigateToAccount = useCallback(
    (id: number | null) => {
      selectAccount(id);
      setSelectedMessageId(null);
      setDetail(null);
      setError(null);
    },
    [selectAccount],
  );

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

  const unreadCount = useMemo(
    () =>
      messages.filter(
        (m) => m.unread && (accountFilter === null || m.accountId === accountFilter),
      ).length,
    [messages, accountFilter],
  );

  const filteredMessages = useMemo(() => {
    if (activeTab !== "inbox") return [];
    let list = messages;
    if (accountFilter !== null) list = list.filter((m) => m.accountId === accountFilter);
    if (unreadOnly) list = list.filter((m) => m.unread);
    const q = searchQuery.trim().toLowerCase();
    if (q) {
      list = list.filter((m) =>
        [m.subject, m.fromName ?? "", m.fromAddr ?? "", m.email]
          .join(" ")
          .toLowerCase()
          .includes(q),
      );
    }
    return list;
  }, [messages, activeTab, accountFilter, unreadOnly, searchQuery]);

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
            return (
              <section className="provider-group" key={id}>
                <button
                  type="button"
                  className="provider-header"
                  aria-expanded={!isCollapsed}
                  aria-label={`${isCollapsed ? "Expand" : "Collapse"} ${label}`}
                  title={
                    isIconOnly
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
                  <span className="chevron-btn" aria-hidden="true">
                    <ChevronDown />
                  </span>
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
                  onChange={(e) => setFormProvider(e.currentTarget.value)}
                >
                  {presets.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.label}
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

              {isOauth && !googleSignedIn ? (
                signingIn ? (
                  <div className="form-actions google-row">
                    <button
                      type="button"
                      className="google-signin-btn"
                      disabled
                    >
                      Waiting for Google…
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
                    Sign in with Google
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
          <span className="plus">+</span>{" "}
          <span className="add-label">Add account</span>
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
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.currentTarget.value)}
                placeholder="Search mail"
                aria-label="Search mail"
              />
            </div>
          </div>
        </header>

        <div className="content">
          {selectedMessageId === null && (
          <nav className="tabs" aria-label="Mail folders">
            {TABS.map((t) => (
              <button
                key={t.id}
                className={activeTab === t.id ? "tab active" : "tab"}
                aria-pressed={activeTab === t.id}
                onClick={() => setActiveTab(t.id)}
              >
                {t.label}
              </button>
            ))}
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
              <ul>
                {fetchErrors.map((e) => (
                  <li key={e.accountId}>
                    {e.email}: {e.message}
                  </li>
                ))}
              </ul>
            </div>
          )}

          {loading && !status && !syncStatus && (
            <p className="status-line">Connecting to your accounts…</p>
          )}

          {!loading && activeTab !== "inbox" && (
            <p className="empty-state">
              Nothing here yet — only the Inbox syncs in this phase. Folders
              like {activeTabLabel} arrive in Phase 5.
            </p>
          )}

          {!loading && activeTab === "inbox" && accounts.length === 0 && (
            <p className="empty-state">
              Add an account (bottom-left) to see your unified inbox here.
            </p>
          )}

          {!loading &&
            activeTab === "inbox" &&
            accounts.length > 0 &&
            filteredMessages.length === 0 &&
            !error && (
              <p className="empty-state">
                {searchQuery || unreadOnly
                  ? "No messages match the current search/filter."
                  : "No messages to show yet."}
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
                      onClick={() => void toggleRead()}
                    >
                      {detail.isRead ? "Mark unread" : "Mark read"}
                    </button>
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
                      sandbox=""
                      srcDoc={wrapEmailDoc(renderMarkdown(detail.bodyText))}
                    />
                  ) : detail.bodyHtml ? (
                    <iframe
                      key={`${detail.id}-html`}
                      className="email-frame"
                      title="Email content"
                      sandbox=""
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
            activeTab === "inbox" &&
            grouped.map((g) => (
              <section key={g.label} className="day-group">
                <h2>{g.label}</h2>
                <ul className="message-list">
                  {g.items.map((m, i) => (
                    <li
                      key={`${m.accountId}-${m.uid ?? i}`}
                      className={m.unread ? "message-row unread" : "message-row"}
                      title={`${m.provider} · ${m.email}`}
                      tabIndex={0}
                      onClick={() => void openMessage(m)}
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
                      <span className="message-date">{rowDate(m.date)}</span>
                    </li>
                  ))}
                </ul>
              </section>
            )))}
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
              <h2>New Message</h2>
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

            <label>
              To
              <input
                type="email"
                value={composeTo}
                onChange={(e) => setComposeTo(e.currentTarget.value)}
                placeholder="name@example.com"
                required
              />
            </label>

            <label>
              Subject
              <input
                value={composeSubject}
                onChange={(e) => setComposeSubject(e.currentTarget.value)}
                placeholder="Subject"
              />
            </label>

            <label>
              Message
              <textarea
                rows={10}
                value={composeBody}
                onChange={(e) => setComposeBody(e.currentTarget.value)}
                placeholder="Write your message…"
              />
            </label>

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
                disabled={composeSending || !composeTo.trim()}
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
    </main>
  );
}

export default App;
