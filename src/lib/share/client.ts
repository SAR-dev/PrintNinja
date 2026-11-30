/**
 * Share service client — thin HTTP wrapper for the hosted service.
 * Auth and identity go through the typed v2 client (src/lib/api/);
 * template, community and saved calls still use the v1 endpoints until
 * the app switch reaches them in a later Phase 3 slice.
 * The app holds no database credentials; it only talks to the service
 * over HTTPS with a Bearer token stored in local settings.
 */
import { callApi, type ApiDeps } from "@/lib/api/client";
import { agent } from "@/lib/agent/commands";
import type { paths } from "@/lib/api/schema";
import {
  ApiError,
  ServerUnreachableError,
  SessionExpiredError,
} from "@/lib/api/errors";

export { ApiError, ServerUnreachableError, SessionExpiredError };

export type AuthResponse =
  paths["/v2/auth/login"]["post"]["responses"][200]["content"]["application/json"];

/** Register answers with the session plus the one-time recovery code. */
export type RegisterResponse =
  paths["/v2/auth/register"]["post"]["responses"][201]["content"]["application/json"];

function apiDeps(): ApiDeps {
  return {
    getBaseUrl: getServiceUrl,
    getToken: getSessionToken,
    onUnauthorized: () => endSession("expired"),
  };
}

const SETTINGS_KEYS = {
  serviceUrl: "share_service_url",
  token: "share_session_token",
  userId: "share_user_id",
  cacheOwner: "cache_owner_user_id",
} as const;

async function getSetting(key: string): Promise<string | null> {
  try {
    return await agent("get_setting", { key });
  } catch {
    try {
      return localStorage.getItem(`printninja-setting:${key}`);
    } catch {
      return null;
    }
  }
}

async function setSetting(key: string, value: string | null): Promise<void> {
  try {
    if (value === null) {
      // No delete_setting command; set to empty and treat as missing on read
      await agent("set_setting", { key, value: "" });
    } else {
      await agent("set_setting", { key, value });
    }
  } catch {
    try {
      if (value === null) {
        localStorage.removeItem(`printninja-setting:${key}`);
      } else {
        localStorage.setItem(`printninja-setting:${key}`, value);
      }
    } catch {}
  }
}

export async function getServiceUrl(): Promise<string | null> {
  const v = await getSetting(SETTINGS_KEYS.serviceUrl);
  // Strip every trailing slash, not just one: rows written before the
  // write path normalized can carry several, and a surviving slash would
  // double up in the `${base}${path}` request URLs.
  return v && v.trim() ? v.trim().replace(/\/+$/, "") : null;
}

export async function setServiceUrl(url: string | null): Promise<void> {
  // The stored value is canonical — trimmed and slash-free — so no caller
  // can persist a trailing slash. Validation stays in the UI
  // (`normalizeServiceUrl` in session.ts; importing it here would cycle):
  // an invalid address is stored as typed and fails as "unreachable".
  const clean = url?.trim().replace(/\/+$/, "");
  await setSetting(SETTINGS_KEYS.serviceUrl, clean || null);
}

export async function getSessionToken(): Promise<string | null> {
  const v = await getSetting(SETTINGS_KEYS.token);
  return v && v.trim() ? v.trim() : null;
}

export async function setSessionToken(token: string | null): Promise<void> {
  await setSetting(SETTINGS_KEYS.token, token);
}

/** The stable account id from the last sign-in (`user.id`), saved
 * alongside the token so pairing can prove same-account (ARCHITECTURE §9). It is an
 * identifier, not a secret — the pairing token stays the credential. */
export async function getShareUserId(): Promise<string | null> {
  const v = await getSetting(SETTINGS_KEYS.userId);
  return v && v.trim() ? v.trim() : null;
}

export async function setShareUserId(id: string | null): Promise<void> {
  await setSetting(SETTINGS_KEYS.userId, id);
}

/**
 * Make sure the local cache belongs to the account that just signed in.
 *
 * The cache (templates, datasets, profiles, fonts, sync cursor) is stored
 * per device, not per account, and it survives sign-out. Without this a
 * second account would see the first account's templates, and would pull
 * from the first account's sync cursor. The owner id is kept in a device
 * setting that sign-out does not clear, so signing back in as the *same*
 * account keeps unsaved drafts, while a different (or unknown) account
 * starts from an empty cache and pulls its own data.
 */
async function claimCacheFor(userId: string): Promise<void> {
  const owner = await getSetting(SETTINGS_KEYS.cacheOwner);
  if (owner && owner.trim() === userId) return;
  try {
    await agent("cache_clear_account", {});
  } catch {
    // Web mode has no local cache to clear.
  }
  await setSetting(SETTINGS_KEYS.cacheOwner, userId);
  // Lists that already read the old rows must reload.
  window.dispatchEvent(new CustomEvent("sync:pulled", { detail: {} }));
}

export async function isSignedIn(): Promise<boolean> {
  return (await getSessionToken()) != null;
}

async function authHeaders(): Promise<Record<string, string>> {
  const token = await getSessionToken();
  const h: Record<string, string> = { "Content-Type": "application/json" };
  if (token) h["Authorization"] = `Bearer ${token}`;
  return h;
}

// --- Session lifecycle -------------------------------------------------------
// The sign-in gate listens for this so any 401, or a sign-out, returns the
// person to the sign-in screen without each caller knowing about the gate.

const SESSION_ENDED_EVENT = "printninja:session-ended";
const SESSION_STARTED_EVENT = "printninja:session-started";

export type SessionEndReason = "expired" | "signed_out";

export function onSessionEnded(
  cb: (reason: SessionEndReason) => void,
): () => void {
  const handler = (e: Event) =>
    cb((e as CustomEvent<SessionEndReason>).detail ?? "expired");
  window.addEventListener(SESSION_ENDED_EVENT, handler);
  return () => window.removeEventListener(SESSION_ENDED_EVENT, handler);
}

/** A new session began (login or register, anywhere). Session-derived
 * views reload on this: the app shell stays mounted across a
 * logout→login cycle, so mount-time reads would otherwise stay stale. */
export function onSessionStarted(cb: () => void): () => void {
  window.addEventListener(SESSION_STARTED_EVENT, cb);
  return () => window.removeEventListener(SESSION_STARTED_EVENT, cb);
}

const GUEST_MODE_KEY = "printninja-guest-mode";

/** Session-less entry: the person skipped sign-in to pair over LAN
 * (guest invite or owner code typed on the PC side need no account on
 * this device). Device-local UI state, so plain localStorage — it must
 * work in web mode too, and it is read synchronously at startup. */
export function isGuestMode(): boolean {
  try {
    return localStorage.getItem(GUEST_MODE_KEY) === "true";
  } catch {
    return false;
  }
}

export function setGuestMode(on: boolean): void {
  try {
    if (on) localStorage.setItem(GUEST_MODE_KEY, "true");
    else localStorage.removeItem(GUEST_MODE_KEY);
  } catch {
    /* private mode; guest lasts until reload */
  }
}

const GUEST_HANDLE_KEY = "printninja-guest-handle";
const SESSION_HANDLE_KEY = "printninja-session-handle";

/** Who is using this device, for greetings only (never a credential).
 * Guests pick the handle before entering; signed-in users keep the
 * handle they signed in with. Device-local UI state, plain localStorage
 * like guest mode, so screens outside the shell can read it
 * synchronously. A real sign-in overwrites a guest handle. */
function readHandle(key: string): string | null {
  try {
    const v = localStorage.getItem(key)?.trim();
    return v ? v : null;
  } catch {
    return null;
  }
}

function writeHandle(key: string, handle: string | null): void {
  try {
    if (handle && handle.trim()) localStorage.setItem(key, handle.trim());
    else localStorage.removeItem(key);
  } catch {
    /* private mode; the greeting falls back to nameless */
  }
}

export function getGuestHandle(): string | null {
  return readHandle(GUEST_HANDLE_KEY);
}

export function setGuestHandle(handle: string | null): void {
  writeHandle(GUEST_HANDLE_KEY, handle);
}

export function getSessionHandle(): string | null {
  return readHandle(SESSION_HANDLE_KEY);
}

export function setSessionHandle(handle: string | null): void {
  writeHandle(SESSION_HANDLE_KEY, handle);
}

/** The name the pairing gate greets: the session handle first, then the
 * guest handle, then nothing (the gate stays nameless, never blocked). */
export function getWelcomeName(): string | null {
  return getSessionHandle() ?? (isGuestMode() ? getGuestHandle() : null);
}

/** Forget the stored token and account id, and send the app back to
 * sign-in. A device with no stored id simply signs in again (ARCHITECTURE §9). */
export async function endSession(
  reason: SessionEndReason = "expired",
): Promise<void> {
  await setSessionToken(null);
  await setShareUserId(null);
  setSessionHandle(null);
  window.dispatchEvent(
    new CustomEvent<SessionEndReason>(SESSION_ENDED_EVENT, { detail: reason }),
  );
}

/**
 * Signed-in request to the service. Throws ServerUnreachableError when the
 * network call fails, and on a 401 ends the session and throws
 * SessionExpiredError. Other statuses are returned for the caller to handle.
 */
export async function authedFetch(
  path: string,
  init: RequestInit = {},
): Promise<Response> {
  const base = await getServiceUrl();
  if (!base) throw new Error("Share service not configured");
  const headers = {
    ...(await authHeaders()),
    ...((init.headers as Record<string, string> | undefined) ?? {}),
  };
  let res: Response;
  try {
    res = await fetch(`${base}${path}`, { ...init, headers });
  } catch {
    throw new ServerUnreachableError(base);
  }
  if (res.status === 401) {
    await endSession("expired");
    throw new SessionExpiredError();
  }
  return res;
}

async function authRequest<T extends AuthResponse>(
  path: "/v2/auth/register" | "/v2/auth/login",
  handle: string,
  password: string,
): Promise<T> {
  const data = await callApi<T>(apiDeps(), {
    method: "POST",
    path,
    body: { handle, password },
  });
  // Before the new token is stored, so no pull can run against the
  // previous account's cache.
  await claimCacheFor(data.user.id);
  await setSessionToken(data.token);
  // The account this session belongs to, for the same-account pairing
  // check (ARCHITECTURE §9). Stored with the URL it belongs to (already in settings).
  await setShareUserId(data.user.id);
  // A real sign-in always ends a guest visit: the next session end
  // returns to the sign-in screen, not to session-less mode.
  setGuestMode(false);
  setGuestHandle(null);
  setSessionHandle(data.user.handle);
  window.dispatchEvent(new CustomEvent(SESSION_STARTED_EVENT));
  return data;
}

export async function register(
  handle: string,
  password: string,
): Promise<RegisterResponse> {
  return authRequest<RegisterResponse>("/v2/auth/register", handle, password);
}

export async function login(
  handle: string,
  password: string,
): Promise<AuthResponse> {
  return authRequest("/v2/auth/login", handle, password);
}

/** Who the stored session belongs to. 401s end the session via callApi. */
export async function fetchMe(): Promise<{
  id: string;
  handle: string;
  created_at: string;
}> {
  return callApi<{ id: string; handle: string; created_at: string }>(
    apiDeps(),
    {
      method: "GET",
      path: "/v2/auth/me",
    },
  );
}

export async function logout(): Promise<void> {
  try {
    await callApi<unknown>(apiDeps(), {
      method: "POST",
      path: "/v2/auth/logout",
    });
  } catch {
    // Best effort: an expired or missing token still signs out below.
    // A 401 already cleared the token through onUnauthorized.
  } finally {
    await endSession("signed_out");
  }
}

/**
 * Change the account password. The server revokes every other session;
 * the caller keeps working. Throws on a wrong current password or a
 * too-short replacement (server enforces 8+ chars too).
 */
export async function changePassword(
  currentPassword: string,
  newPassword: string,
): Promise<{ revoked: number }> {
  return callApi<{ revoked: number }>(apiDeps(), {
    method: "PUT",
    path: "/v2/auth/password",
    body: { current_password: currentPassword, new_password: newPassword },
  });
}

/**
 * Forgot-password reset with the account's recovery code (no sign-in
 * needed). The code works once: the answer carries its replacement,
 * which the person must save. Every session of the account is ended on
 * the server, so the caller signs in again afterwards.
 */
export async function resetPassword(
  handle: string,
  recoveryCode: string,
  newPassword: string,
): Promise<{ recovery_code: string; revoked: number }> {
  return callApi<{ recovery_code: string; revoked: number }>(apiDeps(), {
    method: "POST",
    path: "/v2/auth/reset-password",
    body: {
      handle,
      recovery_code: recoveryCode,
      new_password: newPassword,
    },
  });
}

/**
 * Make (or replace) the signed-in account's recovery code. Needs the
 * current password; a wrong one is a 403 (not a 401), so it never reads
 * as an expired session. The code is shown only in this answer.
 */
export async function issueRecoveryCode(
  currentPassword: string,
): Promise<{ recovery_code: string }> {
  return callApi<{ recovery_code: string }>(apiDeps(), {
    method: "POST",
    path: "/v2/auth/recovery-code",
    body: { current_password: currentPassword },
  });
}

/**
 * Change the account handle. The server checks the new handle is valid
 * and free (throwing handle_taken otherwise); the account id stays the
 * same. Returns the updated profile.
 */
export async function changeHandle(
  newHandle: string,
): Promise<{ id: string; handle: string; created_at: string }> {
  return callApi<{ id: string; handle: string; created_at: string }>(
    apiDeps(),
    {
      method: "PUT",
      path: "/v2/auth/handle",
      body: { handle: newHandle },
    },
  );
}

/** One row of the signed-in devices list. */
export type RemoteSession =
  paths["/v2/auth/sessions"]["get"]["responses"][200]["content"]["application/json"]["items"][number];

/** The account's live sessions, most recently used first; the calling
 * session carries `current: true`. */
export async function listSessions(): Promise<{ items: RemoteSession[] }> {
  return callApi<{ items: RemoteSession[] }>(apiDeps(), {
    method: "GET",
    path: "/v2/auth/sessions",
  });
}

/** End one session by id (a lost device). 404 when the id is unknown
 * or belongs to another account. Revoking the current session is a
 * logout: the next call 401s and the app signs out. */
export async function revokeSession(id: string): Promise<{ revoked: number }> {
  return callApi<{ revoked: number }>(apiDeps(), {
    method: "DELETE",
    path: `/v2/auth/sessions/${encodeURIComponent(id)}`,
  });
}

/** A template as the v2 service stores it. `published_at` is null when
 * private (v1 used an empty string); every existing falsy check keeps
 * working unchanged. */
export type RemoteTemplate =
  paths["/v2/templates/{id}"]["get"]["responses"][200]["content"]["application/json"];

/** A template as the v2 service lists it. */
export type RemoteTemplateSummary =
  paths["/v2/templates/mine"]["get"]["responses"][200]["content"]["application/json"]["items"][number];

export interface PutTemplateInput {
  id: string;
  name: string;
  summary?: string;
  page_w_mm: number;
  page_h_mm: number;
  language?: "html";
  /** `scene` templates carry their payload in `scene_json`. */
  track?: "html" | "scene";
  scene_json?: string;
  body: string;
  css?: string;
  readme?: string;
  if_revision?: number;
}

/** Create or update a template by client UUID. Updates need if_revision. */
export async function putRemoteTemplate(
  input: PutTemplateInput,
): Promise<RemoteTemplate> {
  return callApi<RemoteTemplate>(apiDeps(), {
    method: "PUT",
    path: `/v2/templates/${input.id}`,
    body: input,
  });
}

/** Make a template public, keeping the first publish time. */
export async function publishRemoteTemplate(
  id: string,
): Promise<RemoteTemplate> {
  return callApi<RemoteTemplate>(apiDeps(), {
    method: "POST",
    path: `/v2/templates/${id}/publish`,
  });
}

/** Make a template private. The server copy is kept. Answers the updated template, like publish. */
export async function unpublishRemoteTemplate(
  id: string,
): Promise<RemoteTemplate> {
  return callApi<RemoteTemplate>(apiDeps(), {
    method: "POST",
    path: `/v2/templates/${id}/unpublish`,
  });
}

export async function unpublishTemplate(id: string): Promise<void> {
  // v1 DELETE removed the server copy; the v2 equivalent that keeps the
  // detach-and-clear-local-state behavior is DELETE, not POST /unpublish
  // (which would keep a private copy on the server). Missing is fine —
  // the end state is the same.
  try {
    await callApi<unknown>(apiDeps(), {
      method: "DELETE",
      path: `/v2/templates/${id}`,
    });
  } catch (err) {
    if (err instanceof ApiError && err.status === 404) {
      return;
    }
    throw err;
  }
}

/** The server does not have this template, or will not show it to this user. */
export class RemoteTemplateNotFoundError extends Error {
  constructor(public readonly id: string) {
    super("That template is not on the server any more");
    this.name = "RemoteTemplateNotFoundError";
  }
}

/** The full stored copy of one template, CSS included. */
export async function fetchRemoteTemplate(id: string): Promise<RemoteTemplate> {
  try {
    return await callApi<RemoteTemplate>(apiDeps(), {
      method: "GET",
      path: `/v2/templates/${id}`,
    });
  } catch (err) {
    if (err instanceof ApiError && err.status === 404) {
      throw new RemoteTemplateNotFoundError(id);
    }
    throw err;
  }
}

// --- Version history --------------------------------------------------------

/** One row of a template's version history, newest first. */
export type RemoteTemplateVersionSummary =
  paths["/v2/templates/{id}/versions"]["get"]["responses"][200]["content"]["application/json"]["items"][number];

/** One page of version history. */
export type RemoteTemplateVersionPage =
  paths["/v2/templates/{id}/versions"]["get"]["responses"][200]["content"]["application/json"];

/** One version with its body and CSS. */
export type RemoteTemplateVersion =
  paths["/v2/templates/{id}/versions/{n}"]["get"]["responses"][200]["content"]["application/json"];

/** List a template's versions, newest first, one page. */
export async function fetchRemoteTemplateVersions(
  id: string,
  page = 1,
  pageSize = 20,
): Promise<RemoteTemplateVersionPage> {
  return callApi<RemoteTemplateVersionPage>(apiDeps(), {
    method: "GET",
    path: `/v2/templates/${id}/versions?page=${page}&page_size=${pageSize}`,
  });
}

/** One version with its body and CSS. */
export async function fetchRemoteTemplateVersion(
  id: string,
  versionNo: number,
): Promise<RemoteTemplateVersion> {
  return callApi<RemoteTemplateVersion>(apiDeps(), {
    method: "GET",
    path: `/v2/templates/${id}/versions/${versionNo}`,
  });
}

/** Copy a version's body and CSS into the template as a new revision.
 * `ifRevision` is the revision this PC last synced — the same guard a
 * save sends, so a restore never clobbers a newer copy silently. */
export async function restoreRemoteTemplateVersion(
  id: string,
  versionNo: number,
  ifRevision?: number,
): Promise<RemoteTemplate> {
  return callApi<RemoteTemplate>(apiDeps(), {
    method: "POST",
    path: `/v2/templates/${id}/versions/${versionNo}/restore`,
    body: ifRevision === undefined ? undefined : { if_revision: ifRevision },
  });
}

/** A community template as the v2 service lists it. */
export type CommunitySummary =
  paths["/v2/community/templates"]["get"]["responses"][200]["content"]["application/json"]["items"][number];

/** Search and sort the community gallery (one page; the gallery does not paginate yet). */
export async function fetchCommunityTemplates(options: {
  q?: string;
  sort?: "updated" | "used" | "name";
}): Promise<CommunitySummary[]> {
  const params = new URLSearchParams();
  params.set("page", "1");
  params.set("page_size", "100");
  if (options.q?.trim()) params.set("q", options.q.trim());
  if (options.sort) params.set("sort", options.sort);
  const page = await callApi<{ items: CommunitySummary[] }>(apiDeps(), {
    method: "GET",
    path: `/v2/community/templates?${params.toString()}`,
  });
  return page.items;
}

/** Keeps a community template in the user's Saved list. Idempotent. */
export async function saveRemoteTemplate(id: string): Promise<void> {
  await callApi<unknown>(apiDeps(), { method: "PUT", path: `/v2/saved/${id}` });
}

/** Takes a community template out of the user's Saved list. Always 204. */
export async function unsaveRemoteTemplate(id: string): Promise<void> {
  await callApi<unknown>(apiDeps(), {
    method: "DELETE",
    path: `/v2/saved/${id}`,
  });
}

// --- Sample datasets (endpoints 23-24) --------------------------------------
// Account-level named JSON blobs for the Designer's sample-data panel.
// There is no list endpoint: the sync stream is the read path.

/** A sample dataset as the v2 service stores it. */
export type RemoteDataset =
  paths["/v2/datasets/{id}"]["put"]["responses"][200]["content"]["application/json"];

export interface PutRemoteDatasetInput {
  id: string;
  name: string;
  data_json?: string;
  if_revision?: number;
}

/** Create or update a dataset by client UUID. Updates need if_revision. */
export async function putRemoteDataset(
  input: PutRemoteDatasetInput,
): Promise<RemoteDataset> {
  // The write schema takes camelCase; everything app-side stays snake_case.
  const { data_json, ...rest } = input;
  return callApi<RemoteDataset>(apiDeps(), {
    method: "PUT",
    path: `/v2/datasets/${input.id}`,
    body: data_json === undefined ? rest : { ...rest, dataJson: data_json },
  });
}

/** Delete a dataset. The engine treats 404 as already gone. */
export async function deleteRemoteDataset(id: string): Promise<void> {
  await callApi<unknown>(apiDeps(), {
    method: "DELETE",
    path: `/v2/datasets/${id}`,
  });
}

// --- Printer profiles (endpoints 25-26) --------------------------------------
// One row per template and lowercased printer name. No list endpoint:
// the sync stream is the read path.

/** A printer profile as the v2 service stores it. */
export type RemoteProfile =
  paths["/v2/profiles/{id}"]["put"]["responses"][200]["content"]["application/json"];

export interface PutRemoteProfileInput {
  id: string;
  template_id: string;
  printer_name: string;
  settings_json?: string;
  if_revision?: number;
}

/** Create or update a profile by client UUID. Updates need if_revision. */
export async function putRemoteProfile(
  input: PutRemoteProfileInput,
): Promise<RemoteProfile> {
  return callApi<RemoteProfile>(apiDeps(), {
    method: "PUT",
    path: `/v2/profiles/${input.id}`,
    body: input,
  });
}

/** Delete a profile. The engine treats 404 as already gone. */
export async function deleteRemoteProfile(id: string): Promise<void> {
  await callApi<unknown>(apiDeps(), {
    method: "DELETE",
    path: `/v2/profiles/${id}`,
  });
}

// --- Account preferences (endpoints 27-28) ------------------------------------
// Only allow-listed keys (ui_density, brand_name, brand_logo) live here;
// everything else stays in the device settings table and never syncs.

/** An account preference as the v2 service stores it. */
export type RemoteSetting =
  paths["/v2/settings/{key}"]["put"]["responses"][200]["content"]["application/json"];

/** Set an account preference. Last writer wins; there are no revisions to send. */
export async function putRemoteSetting(
  key: string,
  value: string,
): Promise<RemoteSetting> {
  return callApi<RemoteSetting>(apiDeps(), {
    method: "PUT",
    path: `/v2/settings/${key}`,
    body: { value },
  });
}

/** Reset an account preference. Always 204, even when nothing was set. */
export async function deleteRemoteSetting(key: string): Promise<void> {
  await callApi<unknown>(apiDeps(), {
    method: "DELETE",
    path: `/v2/settings/${key}`,
  });
}

// --- Fonts (endpoints 29-32) ----------------------------------------------------
// Metadata and bytes are two calls; the bytes ride outside JSON.

/** A font as the v2 service stores it (metadata only, never the bytes). */
export type RemoteFont =
  paths["/v2/fonts/{id}"]["put"]["responses"][200]["content"]["application/json"];

export interface PutRemoteFontInput {
  id: string;
  name: string;
  if_revision?: number;
}

/** Create or update font metadata by client UUID. Updates need if_revision. */
export async function putRemoteFont(
  input: PutRemoteFontInput,
): Promise<RemoteFont> {
  return callApi<RemoteFont>(apiDeps(), {
    method: "PUT",
    path: `/v2/fonts/${input.id}`,
    body: input,
  });
}

/** A font that was never given bytes has no format, size or hash yet. */
export function isFontReady(font: Pick<RemoteFont, "sha256">): boolean {
  return font.sha256 !== "";
}

/** Upload font bytes. The server checks magic bytes, size and format. */
export async function uploadRemoteFontFile(
  id: string,
  bytes: Uint8Array,
): Promise<RemoteFont> {
  const res = await authedFetch(`/v2/fonts/${id}/file`, {
    method: "PUT",
    headers: { "Content-Type": "application/octet-stream" },
    body: bytes as unknown as BodyInit,
  });
  if (!res.ok) {
    const envelope = (await res.json().catch(() => null)) as {
      error?: { code?: string; message?: string; request_id?: string };
    } | null;
    throw new ApiError({
      code: envelope?.error?.code ?? "internal_error",
      message:
        envelope?.error?.message ?? `Font upload failed with ${res.status}`,
      requestId: envelope?.error?.request_id ?? "",
      status: res.status,
    });
  }
  return (await res.json()) as RemoteFont;
}

export interface DownloadedFontFile {
  bytes: Uint8Array;
  /** Hex SHA-256 from the ETag, the integrity check for the download. */
  sha256: string;
}

/** Download font bytes. The ETag carries the SHA-256; when the server
 * supplies one it is checked, otherwise the computed digest is returned
 * unverified (some proxies strip ETags). */
export async function downloadRemoteFontFile(
  id: string,
): Promise<DownloadedFontFile> {
  const res = await authedFetch(`/v2/fonts/${id}/file`, { method: "GET" });
  if (res.status === 404) {
    throw new ApiError({
      code: "not_found",
      message: "Font is not on the server",
      requestId: "",
      status: 404,
    });
  }
  if (!res.ok) {
    throw new ApiError({
      code: "internal_error",
      message: `Font download failed with ${res.status}`,
      requestId: "",
      status: res.status,
    });
  }
  const etag = res.headers.get("ETag") ?? "";
  const sha256 =
    etag.startsWith('"') && etag.endsWith('"') ? etag.slice(1, -1) : etag;
  const bytes = new Uint8Array(await res.arrayBuffer());
  const digest = await crypto.subtle.digest(
    "SHA-256",
    bytes as unknown as BufferSource,
  );
  const actual = [...new Uint8Array(digest)]
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");
  if (sha256 && actual !== sha256) {
    throw new Error("Font download failed the SHA-256 check");
  }
  return { bytes, sha256: actual };
}

/** Delete a font and its file. The engine treats 404 as already gone. */
export async function deleteRemoteFont(id: string): Promise<void> {
  await callApi<unknown>(apiDeps(), {
    method: "DELETE",
    path: `/v2/fonts/${id}`,
  });
}

// For the Designer state chip / strip. A template is public only when it has a
// publish time: `remote_id` alone means it is saved on the server as a private copy.
export function hasUnpublishedChanges(template: {
  remote_id: string | null;
  published_at: string | null;
  updated_at: string;
}): boolean {
  if (!template.remote_id || !template.published_at) return false;
  // published_at and updated_at are ISO strings; lexical compare works for RFC3339, but parse to be safe
  return new Date(template.updated_at) > new Date(template.published_at);
}
