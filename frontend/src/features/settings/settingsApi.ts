// The settings requests Settings sends, shared with the first-run checklist
// (#419) so both send exactly the same thing.

import { apiFetch } from "../../api/api";
import { NOT_REACHED, retryAfter, type Refusal } from "../signing-in";

/** Sent on `window` after a save the server accepted, so what reads a
 * setting outside Settings, such as the sidebar's lists (#684), reads it
 * again without a reload. */
export const SETTINGS_SAVED_EVENT = "hatchdoor:settings-saved";

/** `PATCH /api/settings` with the changed keys and any accepted consequence.
 * `proof`: the code from the admin's phone, which some settings ask for once in
 * 15 minutes. */
export async function patchSettings(
  updates: Record<string, string>,
  confirm: string[] = [],
  proof?: string,
): Promise<Response> {
  const response = await apiFetch("/api/settings", {
    method: "PATCH",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ updates, confirm, proof }),
  });
  if (response.ok) {
    window.dispatchEvent(new Event(SETTINGS_SAVED_EVENT));
  }
  return response;
}

/** Save settings that can ask an admin for proof. Gives the settings as they
 * are then, or why they are not. */
export async function saveProved<Saved>(
  updates: Record<string, string>,
  proof?: string,
): Promise<{ saved: Saved } | { refused: Refusal }> {
  try {
    const response = await patchSettings(updates, [], proof);
    if (response.ok) {
      return { saved: (await response.json()) as Saved };
    }
    const { code, error, fields } = (await response.json()) as {
      code?: string;
      error?: string;
      fields?: { message: string }[];
    };
    return {
      refused: {
        code: code ?? null,
        message:
          fields?.map((field) => field.message).join(" ") ||
          error ||
          NOT_REACHED.message,
        retryAfter: retryAfter(response),
      },
    };
  } catch {
    return { refused: NOT_REACHED };
  }
}

/** Turn whether agents connect, or whether they change notes, on or off for
 * every key. */
export const switchAgents = <Saved>(
  key: "HATCHDOOR_MCP_ENABLED" | "HATCHDOOR_MCP_WRITE_ENABLED",
  on: boolean,
  proof?: string,
) => saveProved<Saved>({ [key]: String(on) }, proof);
