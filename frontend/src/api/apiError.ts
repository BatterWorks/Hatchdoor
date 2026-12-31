import { apiFetch, type ApiFetchInit } from "./api";

/** No answer at all, said without the browser's own wording ("Failed to
 * fetch", "Load failed"), which names neither the cause nor the way out. */
export const SERVER_UNREACHABLE = "Could not reach the Hatchdoor server.";

/** The same on a screen that has nothing else to show (#845). */
export const SERVER_AWAY = `${SERVER_UNREACHABLE} It may be restarting. Your notes are untouched.`;

/** What a proxy in front of Hatchdoor answers when Hatchdoor does not. The
 * server sends 503 too, but always with its own structured body, whose `code`
 * a proxy's JSON does not carry. */
const GATEWAY_STATUSES = new Set([502, 503, 504]);

type ErrorBody = {
  code?: unknown;
  message?: unknown;
  /** Where a refusal about a person has its words. */
  error?: unknown;
  retryable?: unknown;
};

/** The structured `VaultApiError` body of a failed response, or `null` when
 * the body is absent, not JSON, or carries no message. */
async function errorBody(
  res: Response,
): Promise<(ErrorBody & { message: string }) | null> {
  try {
    const json = (await res.json()) as ErrorBody;
    const message = json.message ?? json.error;
    if (typeof message === "string" && message.trim().length > 0) {
      return { ...json, message };
    }
  } catch {
    // Body was not JSON.
  }
  return null;
}

/**
 * The server's structured `VaultApiError` `message` from a failed response
 * (`{code, message, vault_id?, retryable}`), or a status-based message when
 * there is none.
 */
export async function readErrorMessage(
  res: Response,
  fallback: string,
): Promise<string> {
  return (await errorBody(res))?.message ?? `${fallback}: ${res.status}`;
}

/** Why a read failed. `message` is ready to show: worded here for the codes
 * this app has words for, the server's own otherwise (#845). */
export class ReadFailure extends Error {
  /** The server's error code, `null` when it sent none. */
  readonly code: string | null;
  /** `null` when nothing answered. */
  readonly status: number | null;
  /** Whether trying again can work, as the server says. True when it does
   * not say. */
  readonly retryable: boolean;
  /** Hatchdoor itself did not answer, so every other read is failing too. */
  readonly serverAway: boolean;

  constructor(
    message: string,
    {
      code = null,
      status = null,
      retryable = true,
      serverAway = false,
    }: Partial<
      Pick<ReadFailure, "code" | "status" | "retryable" | "serverAway">
    > = {},
  ) {
    super(message);
    this.name = "ReadFailure";
    this.code = code;
    this.status = status;
    this.retryable = retryable;
    this.serverAway = serverAway;
  }
}

/** What a `catch` around {@link readJson} holds, as a failure to show. */
export function asReadFailure(error: unknown, fallback: string): ReadFailure {
  return error instanceof ReadFailure ? error : new ReadFailure(fallback);
}

/** `note_unreadable` also covers a note that is not a regular file, where the
 * UTF-8 advice would be wrong. Only the message tells the two apart. */
function wordedMessage(code: string | null, message: string): string {
  return code === "note_unreadable" && message.endsWith(" is not valid UTF-8")
    ? "Hatchdoor can't read this file as text. Open it in another program and save it as UTF-8."
    : message;
}

async function refusal(res: Response, fallback: string): Promise<ReadFailure> {
  const body = await errorBody(res);
  const code = typeof body?.code === "string" ? body.code : null;
  if (code === null && GATEWAY_STATUSES.has(res.status)) {
    return new ReadFailure(SERVER_AWAY, {
      status: res.status,
      serverAway: true,
    });
  }
  if (!body) {
    return new ReadFailure(`${fallback}: ${res.status}`, {
      status: res.status,
    });
  }
  return new ReadFailure(wordedMessage(code, body.message), {
    code,
    status: res.status,
    retryable: body.retryable !== false,
  });
}

/**
 * Read `path` as JSON, or throw a {@link ReadFailure}. A caller that passes a
 * `signal` checks it before showing the failure: an aborted read throws too.
 */
export async function readJson<T>(
  path: string,
  fallback: string,
  init?: ApiFetchInit,
): Promise<T> {
  let res: Response;
  try {
    res = await apiFetch(path, init);
  } catch {
    throw new ReadFailure(SERVER_AWAY, { serverAway: true });
  }
  if (!res.ok) {
    throw await refusal(res, fallback);
  }
  try {
    return (await res.json()) as T;
  } catch {
    // Cut off part-way, or something other than Hatchdoor answered.
    throw new ReadFailure(SERVER_AWAY, {
      status: res.status,
      serverAway: true,
    });
  }
}
