import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ReadFailure, readErrorMessage, readJson } from "./apiError";

const AWAY =
  "Could not reach the Hatchdoor server. It may be restarting. Your notes are untouched.";

function answer(body: BodyInit | null, status: number) {
  return vi
    .spyOn(globalThis, "fetch")
    .mockResolvedValue(new Response(body, { status }));
}

async function failureOf(read: Promise<unknown>): Promise<ReadFailure> {
  const error = await read.then(
    () => null,
    (reason: unknown) => reason,
  );
  expect(error).toBeInstanceOf(ReadFailure);
  return error as ReadFailure;
}

describe("readErrorMessage", () => {
  it("returns the server's structured error message when present", async () => {
    const res = new Response(
      JSON.stringify({
        code: "note_not_found",
        message: "Note not found: home",
        retryable: false,
      }),
      {
        status: 404,
      },
    );
    expect(await readErrorMessage(res, "Failed loading note")).toBe(
      "Note not found: home",
    );
  });

  it("falls back to the status when the body has no error string", async () => {
    const res = new Response("not json at all", { status: 500 });
    expect(await readErrorMessage(res, "Failed loading note")).toBe(
      "Failed loading note: 500",
    );
  });

  it("falls back when the message field is empty or not a string", async () => {
    const res = new Response(JSON.stringify({ message: "" }), {
      status: 503,
    });
    expect(await readErrorMessage(res, "Failed loading tree")).toBe(
      "Failed loading tree: 503",
    );
  });
});

describe("readJson (#845)", () => {
  afterEach(() => vi.restoreAllMocks());

  it("returns the body of an answered read", async () => {
    answer(JSON.stringify({ hello: "there" }), 200);
    expect(await readJson("/api/x", "Failed loading x")).toEqual({
      hello: "there",
    });
  });

  it("keeps the server's message, code, status and retryable", async () => {
    answer(
      JSON.stringify({
        code: "note_too_large",
        message: "note 'a' is larger than 8 MiB, the most Hatchdoor reads",
        retryable: false,
      }),
      413,
    );
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message: "note 'a' is larger than 8 MiB, the most Hatchdoor reads",
      code: "note_too_large",
      status: 413,
      retryable: false,
      serverAway: false,
    });
  });

  it("says the server is away when nothing answered", async () => {
    vi.spyOn(globalThis, "fetch").mockRejectedValue(
      new TypeError("Failed to fetch"),
    );
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message: AWAY,
      serverAway: true,
      retryable: true,
    });
  });

  it.each([502, 503, 504])(
    "says the server is away when a proxy answered %i for it",
    async (status) => {
      answer("<html>Bad gateway</html>", status);
      expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
        message: AWAY,
        serverAway: true,
      });
    },
  );

  it("takes a proxy's own JSON for an absent server: it has no code", async () => {
    answer(JSON.stringify({ message: "no healthy upstream" }), 502);
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message: AWAY,
      serverAway: true,
    });
  });

  it("takes a 200 whose body is not Hatchdoor's for an absent server", async () => {
    answer("<html>Starting up</html>", 200);
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message: AWAY,
      serverAway: true,
    });
  });

  it("does not take Hatchdoor's own 503 for an absent server", async () => {
    answer(
      JSON.stringify({
        code: "vault_unavailable",
        message: "This Vault has no active runtime.",
        retryable: true,
      }),
      503,
    );
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message: "This Vault has no active runtime.",
      serverAway: false,
      retryable: true,
    });
  });

  it("does not take a plain 500 for an absent server", async () => {
    answer("oops", 500);
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message: "Failed: 500",
      serverAway: false,
      retryable: true,
    });
  });

  it("words a note that is not valid UTF-8, and offers no retry", async () => {
    answer(
      JSON.stringify({
        code: "note_unreadable",
        message: "note 'latin' is not valid UTF-8",
        retryable: false,
      }),
      503,
    );
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message:
        "Hatchdoor can't read this file as text. Open it in another program and save it as UTF-8.",
      retryable: false,
    });
  });

  it("keeps the server's message for a note that is not a regular file", async () => {
    answer(
      JSON.stringify({
        code: "note_unreadable",
        message: "note 'pipe' is not a regular file",
        retryable: false,
      }),
      503,
    );
    expect(await failureOf(readJson("/api/x", "Failed"))).toMatchObject({
      message: "note 'pipe' is not a regular file",
      retryable: false,
    });
  });

  // One code covers both cases above, so the app tells them apart by the
  // ending of the server's sentence. This holds the server to that ending.
  it("matches the two sentences the server writes under note_unreadable", () => {
    const server = readFileSync(
      `${import.meta.dirname}/../../../src/vault_read.rs`,
      "utf8",
    );
    expect(server).toContain(`format!("note '{slug}' is not valid UTF-8")`);
    expect(server).toContain(`format!("note '{slug}' is not a regular file")`);
  });
});
