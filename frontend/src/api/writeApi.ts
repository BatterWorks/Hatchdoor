import { isSameText } from "../lib/writeDrafts";
import { apiFetch } from "./api";
import { readJson } from "./apiError";
import type {
  AttachmentOutcome,
  VaultId,
  VaultQualifiedNote,
  WriteCapabilities,
  WriteOutcome,
} from "../types";

/** Uploads can carry files up to the server's upload limit; on a slow uplink that
 * legitimately takes minutes, so they must not inherit the short read timeout. */
export const UPLOAD_FETCH_TIMEOUT_MS = 300_000;
/** Mutations rebuild the vault index server-side under the write lock, which on
 * a large vault can exceed the read timeout. Aborting early is worse than
 * waiting: the server still applies the write, so a retry hits a conflict. */
export const MUTATION_FETCH_TIMEOUT_MS = 60_000;

/**
 * Build a human-readable summary of the side effects reported by a write so
 * they can be surfaced to the user. Returns null when a write completed
 * cleanly with nothing worth announcing.
 */
export function describeWriteOutcome(outcome: WriteOutcome): string | null {
  const parts: string[] = [];

  const qualityWarnings = outcome.quality_warnings ?? [];
  if (qualityWarnings.length > 0) {
    // Said as what happened to the note: "Write quality:" read as a verdict
    // on the writer, with the changes run together unpunctuated (#844).
    parts.push(`Tidied on save: ${qualityWarnings.join("; ")}.`);
  }
  if (outcome.rewritten_notes > 0) {
    const plural = outcome.rewritten_notes === 1 ? "" : "s";
    // A delete leaves links alone (#848): the notes it updates are the ones
    // that show a file now in the trash.
    parts.push(
      outcome.trashed_path
        ? `Updated ${outcome.rewritten_notes} note${plural} using its files.`
        : `Updated ${outcome.rewritten_notes} linking note${plural}.`,
    );
  }
  if (outcome.moved_assets > 0) {
    parts.push(
      `Moved ${outcome.moved_assets} asset${
        outcome.moved_assets === 1 ? "" : "s"
      }.`,
    );
  }
  if (outcome.trashed_path) {
    parts.push(`Moved to trash: ${outcome.trashed_path}.`);
  }

  return parts.length > 0 ? parts.join(" ") : null;
}

/** What an Undo put back, and any note the server says it left alone. */
export function describeUndoneDelete(outcome: WriteOutcome): string {
  const files =
    outcome.moved_assets > 0
      ? ` with ${outcome.moved_assets} file${outcome.moved_assets === 1 ? "" : "s"}`
      : "";
  return [
    `Put back ${outcome.relative_path ?? "the note"}${files}.`,
    ...(outcome.quality_warnings ?? []),
  ].join(" ");
}

async function parseError(
  res: Response,
): Promise<{ message: string; code?: string }> {
  try {
    const json = (await res.json()) as { message?: unknown; code?: unknown };
    const message =
      typeof json.message === "string" && json.message.trim().length > 0
        ? json.message
        : `${res.status} ${statusFallbackText(res)}`.trim();
    return {
      message,
      code: typeof json.code === "string" ? json.code : undefined,
    };
  } catch {
    return { message: `${res.status} ${statusFallbackText(res)}`.trim() };
  }
}

/** The stable code the server sends for every mutation and Vault-control
 * refusal in demo mode (`src/handlers/vaults.rs`'s `demo_read_only_response`). */
export const DEMO_READ_ONLY_CODE = "demo_read_only";

/** True for any write-API error carrying the demo-read-only code — the one
 * refusal the shell renders in its own words rather than the server's
 * (#152). */
export function isDemoReadOnlyError(error: unknown): boolean {
  return (
    error instanceof Error &&
    (error as Error & { code?: string }).code === DEMO_READ_ONLY_CODE
  );
}

/** The code the server sends when a note write's slug now names a different
 * file than the one the caller opened (#627). Not a conflict to review: the
 * note on disk under that slug is another note altogether. */
export const NOTE_MOVED_CODE = "note_moved";

export function isNoteMovedError(error: unknown): boolean {
  return (
    error instanceof Error &&
    (error as Error & { code?: string }).code === NOTE_MOVED_CODE
  );
}

export const NOTE_NOT_FOUND_CODE = "note_not_found";

/** The slug names no note: it was deleted, or it answers at another address
 * now (#974). True of a refused read as well, whose error carries the same
 * code. */
export function isNoteNotFoundError(error: unknown): boolean {
  return (
    error instanceof Error &&
    (error as Error & { code?: string | null }).code === NOTE_NOT_FOUND_CODE
  );
}

/** The Vault is disconnected, or not shared with the reader (any more): the
 * server does not say which. */
export const VAULT_NOT_FOUND_CODE = "vault_not_found";
export function isVaultNotFoundError(error: unknown): boolean {
  return (
    error instanceof Error &&
    (error as Error & { code?: string | null }).code === VAULT_NOT_FOUND_CODE
  );
}

/** The Vault is shared with the reader to read, and no longer to change. */
const isReadOnlyNowError = (error: unknown): boolean =>
  error instanceof Error &&
  (error as Error & { code?: string | null }).code === "vault_access_too_low";

/** What makes every later save to a note pointless. */
export type SavingEnded = "note" | "vault" | "access";

/** Why no later save can land in the note, or null when one can. */
export function savingEndedBy(error: unknown): SavingEnded | null {
  if (isNoteNotFoundError(error)) return "note";
  if (isVaultNotFoundError(error)) return "vault";
  return isReadOnlyNowError(error) ? "access" : null;
}

/** The note changed since the version the write was made against. */
export function isConflictError(error: unknown): boolean {
  return error instanceof Error && error.name === "ConflictError";
}

/** The server answered that it would not make this write, so nothing was
 * written. A failure on its side, or no answer at all, leaves that open. */
export function isRefusedWrite(error: unknown): boolean {
  const status =
    error instanceof Error && (error as Error & { status?: number }).status;
  return typeof status === "number" && status >= 400 && status < 500;
}

function statusFallbackText(res: Response): string {
  if (res.statusText.trim()) {
    return res.statusText.trim();
  }
  switch (res.status) {
    case 400:
      return "Bad Request";
    case 401:
      return "Unauthorized";
    case 403:
      return "Forbidden";
    case 404:
      return "Not Found";
    case 409:
      return "Conflict";
    case 413:
      return "Payload Too Large";
    case 500:
      return "Internal Server Error";
    case 502:
      return "Bad Gateway";
    case 503:
      return "Service Unavailable";
    case 504:
      return "Gateway Timeout";
    default:
      return "HTTP Error";
  }
}

function makeWriteError(message: string, status: number, code?: string): Error {
  const error = new Error(message) as Error & {
    code?: string;
    status?: number;
  };
  // A moved note is a 409 too, but nothing about it is a conflict to review:
  // autosave and the source editor would offer the other note's text as "the
  // version on disk" (#627).
  error.name =
    code === NOTE_MOVED_CODE
      ? "NoteMovedError"
      : status === 409
        ? "ConflictError"
        : "WriteApiError";
  error.code = code;
  error.status = status;
  return error;
}

async function requestJson<T>(url: string, init: RequestInit): Promise<T> {
  const res = await apiFetch(url, {
    ...init,
    timeoutMs: MUTATION_FETCH_TIMEOUT_MS,
    headers: {
      "content-type": "application/json",
      ...((init.headers as Record<string, string>) ?? {}),
    },
  });
  if (!res.ok) {
    const { message, code } = await parseError(res);
    throw makeWriteError(message, res.status, code);
  }
  return (await res.json()) as T;
}

function vaultNotesUrl(vaultId: VaultId): string {
  return `/api/v1/vaults/${encodeURIComponent(vaultId)}/notes`;
}

export function vaultNoteUrl(vaultId: VaultId, slug: string): string {
  return `${vaultNotesUrl(vaultId)}/${encodeURIComponent(slug)}`;
}

export async function getWriteCapabilities(
  vaultId: VaultId,
): Promise<WriteCapabilities> {
  const res = await apiFetch(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/write-capabilities`,
  );
  if (!res.ok) {
    const { message, code } = await parseError(res);
    throw makeWriteError(message, res.status, code);
  }
  return (await res.json()) as WriteCapabilities;
}

export function createNote(
  vaultId: VaultId,
  relativePath: string,
  content: string,
): Promise<WriteOutcome> {
  return requestJson(vaultNotesUrl(vaultId), {
    method: "POST",
    body: JSON.stringify({ relative_path: relativePath, content }),
  });
}

export async function uploadAttachment(
  vaultId: VaultId,
  file: File,
  targetRelativePath: string,
): Promise<AttachmentOutcome> {
  const form = new FormData();
  form.set("target_relative_path", targetRelativePath);
  form.set("file", file);
  const res = await apiFetch(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/attachments`,
    {
      method: "POST",
      body: form,
      timeoutMs: UPLOAD_FETCH_TIMEOUT_MS,
    },
  );
  if (!res.ok) {
    const { message, code } = await parseError(res);
    throw makeWriteError(message, res.status, code);
  }
  return (await res.json()) as AttachmentOutcome;
}

const MAX_ATTACHMENT_BYTES_KEY = "HATCHDOOR_MAX_ATTACHMENT_BYTES";
/** The limit is read before a paste or drop goes anywhere, so a slow answer
 * must give way to sending the file rather than hold it for the read timeout. */
export const ATTACHMENT_LIMIT_FETCH_TIMEOUT_MS = 5_000;

/**
 * The largest attachment the server accepts, in bytes, as `GET /api/settings`
 * reports it. Read fresh for each file, since Settings changes the limit
 * without a restart. `null` when the browser cannot learn it: a failed or slow
 * request, a reader who is no admin, or demo mode, where the settings do not
 * exist. The server then says itself what is too large.
 */
export async function fetchAttachmentMaxBytes(): Promise<number | null> {
  try {
    const response = await apiFetch("/api/settings", {
      timeoutMs: ATTACHMENT_LIMIT_FETCH_TIMEOUT_MS,
    });
    if (!response.ok) {
      // Only an admin gets the settings. A refusal nobody reads to the end
      // would keep its connection.
      void response.body?.cancel();
      return null;
    }
    const payload = (await response.json()) as {
      settings?: { key: string; value: string | null }[];
    };
    const raw =
      payload.settings
        ?.find((item) => item.key === MAX_ATTACHMENT_BYTES_KEY)
        ?.value?.trim() ?? "";
    const bytes = /^\d+$/.test(raw) ? Number(raw) : 0;
    return bytes > 0 ? bytes : null;
  } catch {
    return null;
  }
}

/**
 * `keepalive` is what lets a save started while the page is being torn down
 * finish anyway (#330): an ordinary fetch issued from `pagehide` is cancelled
 * with the document, taking the last seconds of typing with it. The browser
 * caps a keepalive body at 64KB and rejects the request outright above that,
 * so callers check the size first and keep the local draft as the fallback.
 */
export type UpdateNoteOptions = {
  keepalive?: boolean;
  /** The Vault-relative path the caller opened under `slug` (#627). A slug
   * moves when a same-named note appears earlier in path order, and the hash
   * cannot tell two notes with the same text apart, so the server refuses the
   * write with `note_moved` when the slug now names another file. */
  expectedRelativePath?: string;
};

export function updateNote(
  vaultId: VaultId,
  slug: string,
  content: string,
  expectedContentHash: string,
  options: UpdateNoteOptions = {},
): Promise<WriteOutcome> {
  return requestJson(vaultNoteUrl(vaultId, slug), {
    method: "PUT",
    keepalive: options.keepalive,
    body: JSON.stringify({
      content,
      expected_content_hash: expectedContentHash,
      ...(options.expectedRelativePath === undefined
        ? {}
        : { expected_relative_path: options.expectedRelativePath }),
    }),
  });
}

/** `updateNote`, where a refusal because the note changed counts as saved when
 * the note now holds this very text: another tab saved it, or an earlier send
 * landed with its answer lost (#1010). The outcome names that version, which
 * the next save goes against. */
export async function saveNoteText(
  vaultId: VaultId,
  slug: string,
  content: string,
  expectedContentHash: string,
  options: UpdateNoteOptions & { expectedRelativePath: string | undefined },
): Promise<WriteOutcome> {
  try {
    return await updateNote(
      vaultId,
      slug,
      content,
      expectedContentHash,
      options,
    );
  } catch (error) {
    if (!isConflictError(error)) {
      throw error;
    }
    const disk = await readJson<VaultQualifiedNote>(
      vaultNoteUrl(vaultId, slug),
      "Failed loading note",
    ).then(
      (read) => read.note,
      () => null,
    );
    if (
      !disk ||
      disk.relative_path !== options.expectedRelativePath ||
      !isSameText(content, disk.content)
    ) {
      throw error;
    }
    return {
      vault_id: vaultId,
      ok: true,
      slug: disk.slug,
      relative_path: disk.relative_path,
      content_hash: disk.content_hash,
      quality_warnings: [],
      rewritten_notes: 0,
      moved_assets: 0,
      trashed_path: null,
      layer: disk.layer,
    };
  }
}

export function renameNote(
  vaultId: VaultId,
  slug: string,
  newTitle: string,
  expectedContentHash: string,
): Promise<WriteOutcome> {
  return requestJson(`${vaultNoteUrl(vaultId, slug)}/rename`, {
    method: "PATCH",
    body: JSON.stringify({
      new_title: newTitle,
      expected_content_hash: expectedContentHash,
    }),
  });
}

export function moveNote(
  vaultId: VaultId,
  slug: string,
  targetFolder: string,
  expectedContentHash: string,
): Promise<WriteOutcome> {
  return requestJson(`${vaultNoteUrl(vaultId, slug)}/move`, {
    method: "PATCH",
    body: JSON.stringify({
      target_folder: targetFolder,
      expected_content_hash: expectedContentHash,
    }),
  });
}

export function archiveNote(
  vaultId: VaultId,
  slug: string,
  expectedContentHash: string,
): Promise<WriteOutcome> {
  return requestJson(`${vaultNoteUrl(vaultId, slug)}/archive`, {
    method: "PATCH",
    body: JSON.stringify({ expected_content_hash: expectedContentHash }),
  });
}

export function deleteNote(
  vaultId: VaultId,
  slug: string,
  expectedContentHash: string,
): Promise<WriteOutcome> {
  return requestJson(vaultNoteUrl(vaultId, slug), {
    method: "DELETE",
    body: JSON.stringify({ expected_content_hash: expectedContentHash }),
  });
}

/** The code the server sends once it can no longer take a delete back (#848). */
export const UNDO_UNAVAILABLE_CODE = "undo_unavailable";

/** The server no longer holds what this Undo needs: pressing it again cannot
 * help (#848). */
export function isUndoUnavailableError(error: unknown): boolean {
  return (
    error instanceof Error &&
    (error as Error & { code?: string }).code === UNDO_UNAVAILABLE_CODE
  );
}

/** Take back a delete, named by the `trashed_path` it returned. */
export function undoDelete(
  vaultId: VaultId,
  trashedPath: string,
): Promise<WriteOutcome> {
  return requestJson(
    `/api/v1/vaults/${encodeURIComponent(vaultId)}/undo-delete`,
    {
      method: "POST",
      body: JSON.stringify({ trashed_path: trashedPath }),
    },
  );
}
