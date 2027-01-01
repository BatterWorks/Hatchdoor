// Typing in a note that was deleted while it was open (#974).

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { useState } from "react";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import {
  NOTE_PROPERTIES_COLLAPSED_KEY,
  SIGNED_IN_ID_KEY,
} from "../app/constants";
import { noteSignedInAgain } from "../api/api";
import { LeaveGuardProvider } from "../app/LeaveGuard";
import { resetAppPerson, signedInPerson } from "../lib/appPerson";
import {
  heldEdit,
  resetAppReloadHolds,
  whenAppReloadReleased,
} from "../lib/reloadGuard";
import {
  listHeldDrafts,
  loadNoteDraft,
  noteDraftKey,
  onDraftHeld,
  saveNoteDraft,
} from "../lib/writeDrafts";
import type { VaultSummary } from "../types";
import { resetNoteSaves } from "../hooks/useNoteAutosave";
import { runEffects, withoutTimer } from "../test/timing";
import { NotePage } from "./NotePage";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

const GONE = /Edits aren't saving\. This note is no longer in the Vault\./;
const AWAY =
  "Edits aren't saving. Hatchdoor could not reach the vault. Your text is kept in this browser.";
const NEW_ADDRESS = /This note has a new address/;
const PATH = "Folder/Plan";

/** One note at `Folder/Plan`, at the address `slug`, or nowhere. */
function serve() {
  const server = {
    slug: "plan" as string | null,
    away: false,
    /** The Vault is disconnected, or shared with the reader no longer. */
    vaultGone: false,
    /** The reader may read the Vault and no longer change it. */
    readOnly: false,
    refused: 0,
    /** How often the page asked whether it may write. */
    askedToWrite: 0,
    /** The server says that the reader may write, and refuses every save. */
    contradictsItself: false,
    /** Awaited before the page is told whether it may write. */
    beforeWord: undefined as Promise<void> | undefined,
    /** What the page is told, when not what is true by then. */
    oldWord: undefined as boolean | undefined,
    /** Asking whether the page may write gets no answer. */
    noWord: false,
    /** Saves alone are answered as if the note were gone. */
    goneForSaves: false,
    /** This many reads of the note fail, from now on. */
    failingReads: 0,
    lookupFails: false,
    /** Hears where the page asks the note went, and gets no answer. */
    unansweredLookup: undefined as (() => void) | undefined,
    /** Every request is refused for want of a sign-in. */
    signedOut: false,
    /** Awaited before a write is answered. */
    beforeWrite: undefined as Promise<void> | undefined,
    /** Another note answers at the address, as a namesake does. */
    taken: false,
    content: "As it was.\n",
    hash: "h0",
    writes: 0,
    /** Writes land, but their answer is lost on the way. */
    loseAnswer: false,
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    if (server.away) {
      throw new TypeError("Failed to fetch");
    }
    // As `expected_actor` in src/auth.rs does.
    const person = new Headers(init?.headers).get("X-Hatchdoor-Person");
    if (server.signedOut || (person !== null && person !== signedInPerson())) {
      return new Response("{}", {
        status: 401,
        headers: { "X-Hatchdoor-Auth": "required" },
      });
    }
    if (url.endsWith("/write-capabilities")) {
      server.askedToWrite += 1;
      await server.beforeWord;
      if (server.noWord) {
        throw new TypeError("Failed to fetch");
      }
      if (server.oldWord !== undefined) {
        return json({ enabled: server.oldWord });
      }
      if (!server.vaultGone) {
        return json({ enabled: !server.readOnly || server.contradictsItself });
      }
    }
    if (server.vaultGone) {
      if (init?.method === "PUT") {
        server.refused += 1;
        await server.beforeWrite;
      }
      return json(
        { code: "vault_not_found", message: "No such Vault", retryable: false },
        404,
      );
    }
    if (server.readOnly && init?.method === "PUT") {
      server.refused += 1;
      await server.beforeWrite;
      return json(
        { code: "vault_access_too_low", message: "No", retryable: false },
        403,
      );
    }
    if (url.includes("/resolve-batch")) {
      const { note_link_targets = [] } = JSON.parse(String(init?.body));
      if (server.unansweredLookup && note_link_targets.length > 0) {
        server.unansweredLookup();
        return new Promise<Response>(() => {});
      }
      if (server.lookupFails && note_link_targets.length > 0) {
        return json({ code: "vault_read_unavailable", message: "Busy" }, 503);
      }
      return json({
        results: [],
        note_link_results: note_link_targets.map((target: string) => ({
          target,
          slug: target === `/${PATH}.md` ? server.slug : null,
          archived: false,
        })),
      });
    }
    if (url.endsWith("/links")) {
      return json({ vault_id: "v", outgoing: [], backlinks: [] });
    }
    const asked = /\/vaults\/v\/notes\/([^/?]+)$/.exec(url)?.[1];
    if (init?.method === "PUT") {
      server.writes += 1;
      await server.beforeWrite;
    }
    if (asked === "other") {
      return json({
        vault_id: "v",
        note: {
          title: "Other",
          slug: "other",
          relative_path: "Other",
          content: "Another note.\n",
          content_hash: "o",
          layer: null,
        },
      });
    }
    if (server.taken && init?.method === "PUT") {
      return json(
        { code: "note_moved", message: "moved", retryable: false },
        409,
      );
    }
    if (
      !asked ||
      asked !== server.slug ||
      (server.goneForSaves && init?.method === "PUT")
    ) {
      return json(
        {
          code: "note_not_found",
          message: `Note not found: ${asked}`,
          retryable: false,
        },
        404,
      );
    }
    if (init?.method !== "PUT" && server.failingReads > 0) {
      server.failingReads -= 1;
      return json({ code: "vault_read_unavailable", message: "Busy" }, 503);
    }
    if (
      init?.method === "PUT" &&
      JSON.parse(String(init.body)).expected_content_hash !== server.hash
    ) {
      return json(
        { code: "write_conflict", message: "changed", retryable: false },
        409,
      );
    }
    if (init?.method === "PUT") {
      server.content = JSON.parse(String(init.body)).content;
      server.hash += "+";
      if (server.loseAnswer) {
        throw new TypeError("Failed to fetch");
      }
      return json({
        vault_id: "v",
        ok: true,
        slug: asked,
        relative_path: PATH,
        content_hash: server.hash,
      });
    }
    return json({
      vault_id: "v",
      note: {
        title: "Plan",
        slug: asked,
        relative_path: PATH,
        content: server.content,
        content_hash: server.hash,
        layer: null,
      },
    });
  });
  return server;
}

const VAULT = {
  vault_id: "v",
  name: "House",
  enabled: true,
  capabilities: { mutate: true },
} as unknown as VaultSummary;

function open() {
  let setRevision: (revision: number) => void = () => {};
  let setWriteEnabled: (enabled: boolean) => void = () => {};
  let setVaults: (vaults: VaultSummary[]) => void = () => {};
  function Page() {
    const [revision, set] = useState(1);
    setRevision = set;
    const [writeEnabled, setWrite] = useState(true);
    setWriteEnabled = setWrite;
    const [vaults, setList] = useState<VaultSummary[]>([]);
    setVaults = setList;
    return (
      <NotePage
        onActiveNoteChange={vi.fn()}
        onTagSelect={vi.fn()}
        propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
        vaultRevision={revision}
        writeEnabled={writeEnabled}
        editRequestId={0}
        vaults={vaults}
      />
    );
  }
  const router = createMemoryRouter(
    [
      { path: "/v/:vaultId/n/:slug", element: <Page /> },
      { path: "/", element: <p>home</p> },
    ],
    { initialEntries: ["/v/v/n/plan"] },
  );
  render(
    <LeaveGuardProvider>
      <RouterProvider router={router} />
    </LeaveGuardProvider>,
  );
  return {
    router,
    bump: (revision: number) => act(() => setRevision(revision)),
    allowWriting: (enabled: boolean) => act(() => setWriteEnabled(enabled)),
    list: (vaults: VaultSummary[]) => act(() => setVaults(vaults)),
  };
}

const editor = () => screen.findByRole("textbox", { name: "Note body" });

async function type(text: string) {
  const content = await editor();
  const view = EditorView.findFromDOM(content)!;
  act(() => content.focus());
  act(() =>
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: text },
    }),
  );
  act(() => content.blur());
}

const settle = () => act(() => new Promise((r) => setTimeout(r, 30)));

afterEach(() => {
  cleanup();
  resetNoteSaves();
  resetAppReloadHolds();
  vi.useRealTimers();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("typing in a note once the sign-in has ended (#1035)", () => {
  it("holds the text for its writer and saves it when they are back", async () => {
    window.localStorage.setItem("hatchdoor.signedInAs", "lotte");
    const server = serve();
    open();
    await editor();
    server.signedOut = true;
    const sendsAgain = withoutTimer(5_000);
    await type("Typed after.\n");
    await waitFor(() =>
      expect(loadNoteDraft("v", PATH)?.content).toBe("Typed after.\n"),
    );
    expect(sendsAgain).toHaveBeenCalled();
    expect(heldEdit()).toEqual({
      note: "Plan",
      person: "lotte",
      savesItself: true,
    });
    expect(server.content).toBe("As it was.\n");

    server.signedOut = false;
    act(() => noteSignedInAgain());
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    await waitFor(() => expect(heldEdit()).toBeNull());
    expect(loadNoteDraft("v", PATH)).toBeNull();
  });
});

describe("a note whose Vault goes while it is open (#1039)", () => {
  const VAULT_GONE =
    "Its Vault is no longer shared with you, or it was disconnected.";
  const NOT_SAVING =
    /Edits aren't saving\. This Vault is no longer shared with you, or it was disconnected\./;

  it("takes the note off the screen", async () => {
    const server = serve();
    const { bump } = open();
    expect(await editor()).toHaveTextContent("As it was.");
    server.vaultGone = true;
    bump(2);
    expect(await screen.findByText(VAULT_GONE)).toBeVisible();
    expect(screen.queryByText("As it was.")).toBeNull();
    expect(screen.queryByText(/under its new name/)).toBeNull();
  });

  it("leaves text on the screen that no save has taken", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    server.vaultGone = true;
    await type("Typed after.\n");
    bump(2);
    await settle();
    expect(await editor()).toHaveTextContent("Typed after.");
    await waitFor(() =>
      expect(loadNoteDraft("v", PATH)?.content).toBe("Typed after.\n"),
    );
    expect(await screen.findByText(NOT_SAVING)).toHaveTextContent(
      "Once you leave this page, find it in Settings, under Unsaved drafts.",
    );
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  });

  it("lists that text in Settings on leaving for Home", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    server.vaultGone = true;
    await type("Typed after.\n");
    await screen.findByText(NOT_SAVING);
    await act(() => router.navigate("/"));
    await waitFor(() =>
      expect(listHeldDrafts()).toMatchObject([{ content: "Typed after.\n" }]),
    );
  });

  it("lists it too when the refusal comes after leaving", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    server.vaultGone = true;
    let answer = () => {};
    server.beforeWrite = new Promise((resolve) => (answer = resolve));
    await type("Typed after.\n");
    await act(() => router.navigate("/"));
    act(() => answer());
    await waitFor(() =>
      expect(listHeldDrafts()).toMatchObject([{ content: "Typed after.\n" }]),
    );
  });

  it("saves it once the Vault is back", async () => {
    const server = serve();
    const { bump, allowWriting } = open();
    await editor();
    server.vaultGone = true;
    await type("Typed after.\n");
    await screen.findByText(NOT_SAVING);
    allowWriting(false);
    server.vaultGone = false;
    // The note is asked for before the app hears that it may write again.
    bump(2);
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    await waitFor(() => expect(screen.queryByText(NOT_SAVING)).toBeNull());
  });

  /** Types and leaves the caret in the note, as somebody still typing. */
  async function typeOn(text: string) {
    const view = EditorView.findFromDOM(await editor())!;
    act(() => view.contentDOM.focus());
    act(() =>
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
      }),
    );
  }

  it("keeps what is being typed when writing ends first", async () => {
    const server = serve();
    const { router, allowWriting } = open();
    await editor();
    await typeOn("Still typing.\n");
    server.vaultGone = true;
    allowWriting(false);
    expect(await editor()).toHaveTextContent("Still typing.");
    await screen.findByText(NOT_SAVING);
    await act(() => router.navigate("/"));
    await waitFor(() =>
      expect(listHeldDrafts()).toMatchObject([{ content: "Still typing.\n" }]),
    );
  });

  it("keeps it too when the reader may only read from now on", async () => {
    const server = serve();
    const { router, allowWriting } = open();
    await editor();
    await typeOn("Still typing.\n");
    server.readOnly = true;
    allowWriting(false);
    expect(
      await screen.findByText(
        /Edits aren't saving\. You can only read this Vault now\./,
      ),
    ).toHaveTextContent("find it in Settings, under Unsaved drafts.");
    expect(screen.queryByText(/could not reach the vault/)).toBeNull();
    expect(await editor()).toHaveTextContent("Still typing.");
    await act(() => router.navigate("/"));
    await waitFor(() =>
      expect(listHeldDrafts()).toMatchObject([{ content: "Still typing.\n" }]),
    );
    expect(server.content).toBe("As it was.\n");
  });

  it("stops offering the editor once there is nothing left to save", async () => {
    serve();
    const { allowWriting } = open();
    await editor();
    allowWriting(false);
    await waitFor(() =>
      expect(screen.queryByRole("textbox", { name: "Note body" })).toBeNull(),
    );
    expect(screen.getByText("As it was.")).toBeVisible();
  });

  it("takes the note off the screen with the caret in it, too", async () => {
    const server = serve();
    const { bump, list } = open();
    list([VAULT]);
    const body = await editor();
    act(() => body.focus());
    server.vaultGone = true;
    bump(2);
    list([]);
    expect(await screen.findByText(VAULT_GONE)).toBeVisible();
    expect(screen.queryByText("As it was.")).toBeNull();
  });

  it("keeps what is typed in the open field of a property", async () => {
    const server = serve();
    server.content = "---\nstatus: draft\n---\nAs it was.\n";
    const { bump } = open();
    await editor();
    fireEvent.click(screen.getByRole("button", { name: /Properties/ }));
    fireEvent.click(await screen.findByText("draft"));
    fireEvent.change(await screen.findByDisplayValue("draft"), {
      target: { value: "half a thought" },
    });
    server.vaultGone = true;
    bump(2);
    await screen.findByText(NOT_SAVING);
    await waitFor(() =>
      expect(loadNoteDraft("v", PATH)?.content).toContain("half a thought"),
    );
  });

  it("lists an older edit in Settings that waited for the note", async () => {
    const server = serve();
    saveNoteDraft("v", PATH, {
      vaultId: "v",
      relativePath: PATH,
      content: "An older edit.\n",
      baseContentHash: "before",
      savedAt: Date.now(),
    });
    const { bump } = open();
    await screen.findByText(/An unsaved edit to this note is being held/);
    server.vaultGone = true;
    bump(2);
    await screen.findByText(VAULT_GONE);
    expect(listHeldDrafts()).toMatchObject([{ content: "An older edit.\n" }]);
  });

  const READ_ONLY = {
    ...VAULT,
    capabilities: { mutate: false },
    access: { level: "read" },
  } as unknown as VaultSummary;

  async function typeInSource(text: string) {
    await editor();
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    const source = await screen.findByLabelText("Markdown content");
    fireEvent.change(source, { target: { value: text } });
    return source;
  }

  it("keeps what is typed in Source when the reader may only read", async () => {
    const server = serve();
    const { router, allowWriting, list, bump } = open();
    list([VAULT]);
    const source = await typeInSource("Typed in Source.\n");
    server.readOnly = true;
    allowWriting(false);
    list([READ_ONLY]);
    bump(2);
    await settle();
    expect(source).toHaveValue("Typed in Source.\n");
    expect(heldEdit()).not.toBeNull();
    expect(
      screen.getByText(/^You can only read this Vault now\./),
    ).toHaveTextContent("find it in Settings, under Unsaved drafts.");
    await act(() => router.navigate("/"));
    await waitFor(() =>
      expect(listHeldDrafts()).toMatchObject([
        { content: "Typed in Source.\n" },
      ]),
    );
  });

  it("sends refused text again only once the reader may write", async () => {
    const server = serve();
    const { allowWriting, list, bump } = open();
    list([VAULT]);
    await editor();
    server.readOnly = true;
    await type("Typed after.\n");
    await screen.findByText(/You can only read this Vault now\./);
    allowWriting(false);
    list([READ_ONLY]);
    const sent = server.refused;
    bump(2);
    bump(3);
    await settle();
    expect(server.refused).toBe(sent);
    expect(
      screen.getByText(/You can only read this Vault now\./),
    ).toBeVisible();
    server.readOnly = false;
    allowWriting(true);
    list([VAULT]);
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    await waitFor(() =>
      expect(screen.queryByText(/You can only read/)).toBeNull(),
    );
  });

  it("lists an older edit in Settings that the reader may not save", async () => {
    serve();
    saveNoteDraft("v", PATH, {
      vaultId: "v",
      relativePath: PATH,
      content: "An older edit.\n",
      baseContentHash: "before",
      savedAt: Date.now(),
    });
    const { allowWriting, list } = open();
    list([VAULT]);
    await screen.findByText(/An unsaved edit to this note is being held/);
    allowWriting(false);
    list([READ_ONLY]);
    await waitFor(() =>
      expect(listHeldDrafts()).toMatchObject([{ content: "An older edit.\n" }]),
    );
    expect(screen.queryByText(/is being held/)).toBeNull();
  });

  it("brings the note back with its Vault after the caret was in it", async () => {
    const server = serve();
    const { bump, list } = open();
    list([VAULT]);
    const body = await editor();
    act(() => body.focus());
    server.vaultGone = true;
    bump(2);
    list([]);
    await screen.findByText(VAULT_GONE);
    server.vaultGone = false;
    list([VAULT]);
    bump(3);
    expect(await screen.findByText("As it was.")).toBeVisible();
  });

  /** Text that saved itself while the caret stayed in the note. */
  async function saveWhileTyping(server: ReturnType<typeof serve>) {
    await editor();
    await typeOn("Saved by itself.\n");
    await waitFor(() => expect(server.content).toBe("Saved by itself.\n"));
    await settle();
  }

  it("takes text that saved itself for saved when only reading is left", async () => {
    const server = serve();
    const { router, allowWriting, list } = open();
    list([VAULT]);
    await saveWhileTyping(server);
    server.readOnly = true;
    allowWriting(false);
    list([READ_ONLY]);
    const body = await editor();
    act(() => body.blur());
    await settle();
    expect(server.refused).toBe(0);
    expect(screen.getByText("Saved by itself.")).toBeVisible();
    expect(screen.queryByText(/You can only read/)).toBeNull();
    await act(() => router.navigate("/"));
    await settle();
    expect(listHeldDrafts()).toEqual([]);
  });

  it("brings a note back that lost its Vault right after saving itself", async () => {
    const server = serve();
    const { bump, list } = open();
    list([VAULT]);
    await saveWhileTyping(server);
    // A browser says that an element lost focus as it removes it; jsdom does not.
    const remove = Element.prototype.removeChild;
    vi.spyOn(Element.prototype, "removeChild").mockImplementation(function <
      T extends Node,
    >(this: Element, child: T): T {
      const focused = document.activeElement;
      if (focused instanceof HTMLElement && child.contains(focused)) {
        focused.blur();
      }
      return remove.call(this, child) as T;
    });
    server.vaultGone = true;
    bump(2);
    list([]);
    await screen.findByText(VAULT_GONE);
    server.vaultGone = false;
    list([VAULT]);
    bump(3);
    expect(await screen.findByText("Saved by itself.")).toBeVisible();
  });

  const ONLY_READ = /You can only read this Vault now\./;

  /** Holds back the answer to the next save. */
  function holdSave(server: ReturnType<typeof serve>) {
    let answer = () => {};
    server.beforeWrite = new Promise((resolve) => (answer = resolve));
    return async () => {
      server.beforeWrite = undefined;
      await act(async () => answer());
      await settle();
    };
  }

  describe("and saving stops or starts again (#1071)", () => {
    async function openStatus(server: ReturnType<typeof serve>) {
      server.content = "---\nstatus: draft\n---\nAs it was.\n";
      const page = open();
      page.list([VAULT]);
      await editor();
      fireEvent.click(screen.getByRole("button", { name: /Properties/ }));
      fireEvent.click(await screen.findByText("draft"));
      const field = await screen.findByDisplayValue("draft");
      server.readOnly = true;
      page.allowWriting(false);
      page.list([READ_ONLY]);
      await settle();
      expect(await editor()).toBeVisible();
      return field;
    }
    const noEditor = () =>
      expect(screen.queryByRole("textbox", { name: "Note body" })).toBeNull();

    it("shows the reading view once an unchanged field closes", async () => {
      const server = serve();
      const field = await openStatus(server);
      fireEvent.blur(field);
      noEditor();
      expect(screen.getByText("As it was.")).toBeVisible();
      await settle();
      expect(server.refused).toBe(0);
      expect(screen.queryByText(ONLY_READ)).toBeNull();
    });

    it("keeps what was typed in the field when it closes", async () => {
      const server = serve();
      const field = await openStatus(server);
      fireEvent.change(field, { target: { value: "half a thought" } });
      fireEvent.keyDown(field, { key: "Enter" });
      expect(await screen.findByText(ONLY_READ)).toBeVisible();
      await waitFor(() =>
        expect(loadNoteDraft("v", PATH)?.content).toContain("half a thought"),
      );
      expect(await editor()).toBeVisible();
    });

    it("shows the reading view once an unchanged Source closes", async () => {
      const server = serve();
      const { allowWriting, list } = open();
      list([VAULT]);
      await editor();
      fireEvent.click(screen.getByRole("button", { name: "Source" }));
      await screen.findByLabelText("Markdown content");
      server.readOnly = true;
      allowWriting(false);
      list([READ_ONLY]);
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
      await settle();
      noEditor();
    });

    it("saves text whose refusal comes after writing is back", async () => {
      const server = serve();
      const { allowWriting, bump } = open();
      await editor();
      server.readOnly = true;
      const answer = holdSave(server);
      await type("Typed after.\n");
      allowWriting(false);
      server.readOnly = false;
      allowWriting(true);
      bump(2);
      await settle();
      await answer();
      await waitFor(() => expect(server.content).toBe("Typed after.\n"));
      await waitFor(() => expect(screen.queryByText(ONLY_READ)).toBeNull());
      expect(server.refused).toBe(1);
      expect(server.writes).toBe(1);
      expect(loadNoteDraft("v", PATH)).toBeNull();
    });

    it.each(["readOnly", "vaultGone"] as const)(
      "asks once, and sends nothing, while the reason stands (%s)",
      async (reason) => {
        const server = serve();
        open();
        await editor();
        server[reason] = true;
        const sendsAgain = withoutTimer(5_000);
        await type("Typed after.\n");
        await screen.findByText(/^Edits aren't saving\./);
        await settle();
        runEffects();
        // Once the page knows why, the clock does not repeat the save either:
        // a timer set before that is cleared by then.
        sendsAgain.mockClear();
        act(() => void window.dispatchEvent(new Event("online")));
        await settle();
        expect(sendsAgain).not.toHaveBeenCalled();
        expect(server.askedToWrite).toBe(1);
        expect(server.refused).toBe(1);
      },
    );

    it.each(["readOnly", "vaultGone"] as const)(
      "sends it again when nobody can say whether the reason stands (%s)",
      async (reason) => {
        const server = serve();
        open();
        await editor();
        server[reason] = true;
        server.noWord = true;
        const answer = holdSave(server);
        await type("Typed after.\n");
        server[reason] = false;
        await answer();
        await waitFor(() => expect(server.content).toBe("Typed after.\n"));
      },
    );

    it.each(["readOnly", "vaultGone"] as const)(
      "sends nothing once the page is left (%s)",
      async (reason) => {
        for (const to of ["/", "/v/v/n/other"]) {
          const server = serve();
          const { router } = open();
          await editor();
          server[reason] = true;
          let tell = () => {};
          server.beforeWord = new Promise((resolve) => (tell = resolve));
          await type("Typed after.\n");
          await waitFor(() => expect(server.askedToWrite).toBe(1));
          await screen.findByText(/^Edits aren't saving\./);
          server[reason] = false;
          await act(() => router.navigate(to));
          await act(async () => tell());
          await settle();
          expect(server.writes).toBe(0);
          expect(listHeldDrafts()).toMatchObject([
            { content: "Typed after.\n" },
          ]);
          cleanup();
          window.localStorage.clear();
        }
      },
    );

    it.each([
      ["vaultGone", "readOnly", ONLY_READ, NOT_SAVING],
      ["readOnly", "vaultGone", NOT_SAVING, ONLY_READ],
    ] as const)(
      "says what stands by now when %s has become %s",
      async (before, now, said, unsaid) => {
        const server = serve();
        open();
        await editor();
        server[before] = true;
        const answer = holdSave(server);
        await type("Typed after.\n");
        server[before] = false;
        server[now] = true;
        await answer();
        expect(await screen.findByText(said)).toBeVisible();
        expect(screen.queryByText(unsaid)).toBeNull();
        expect(server.refused).toBe(1);
      },
    );

    it("sends it after Source closes, when nobody could say meanwhile", async () => {
      const server = serve();
      open();
      await editor();
      server.readOnly = true;
      server.noWord = true;
      let tell = () => {};
      server.beforeWord = new Promise((resolve) => (tell = resolve));
      await type("Typed after.\n");
      await screen.findByText(ONLY_READ);
      fireEvent.click(screen.getByRole("button", { name: "Source" }));
      await screen.findByLabelText("Markdown content");
      server.readOnly = false;
      await act(async () => tell());
      await settle();
      expect(server.writes).toBe(0);
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    });

    it("keeps what a later Save in Source was told", async () => {
      const server = serve();
      open();
      await typeInSource("Typed in Source.\n");
      server.readOnly = true;
      let tell = () => {};
      server.beforeWord = new Promise((resolve) => (tell = resolve));
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await screen.findByText(/^Nothing was saved/);
      server.readOnly = false;
      server.away = true;
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await screen.findByText(/Could not reach the Hatchdoor server/);
      server.away = false;
      await act(async () => tell());
      await settle();
      expect(
        screen.getByText(/Could not reach the Hatchdoor server/),
      ).toBeVisible();
    });

    it("heeds no answer older than the news it has since had", async () => {
      const server = serve();
      const { bump } = open();
      await typeInSource("Typed in Source.\n");
      server.vaultGone = true;
      server.oldWord = false;
      let tell = () => {};
      server.beforeWord = new Promise((resolve) => (tell = resolve));
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await screen.findByText(/^Nothing was saved/);
      await waitFor(() => expect(server.askedToWrite).toBe(1));
      server.vaultGone = false;
      bump(2);
      await waitFor(() =>
        expect(screen.queryByText(/^Nothing was saved/)).toBeNull(),
      );
      await act(async () => tell());
      await settle();
      expect(screen.queryByText(/You can only read this Vault now/)).toBeNull();
    });

    it.each(["vaultGone", "readOnly"] as const)(
      "asks again when news came meanwhile that settled nothing (%s)",
      async (reason) => {
        const server = serve();
        const { allowWriting, bump } = open();
        await editor();
        server[reason] = true;
        const answer = holdSave(server);
        await type("Typed after.\n");
        allowWriting(false);
        server[reason] = false;
        let tell = () => {};
        server.beforeWord = new Promise((resolve) => (tell = resolve));
        await answer();
        await waitFor(() => expect(server.askedToWrite).toBe(1));
        if (reason === "vaultGone") {
          allowWriting(true);
        } else {
          // The app's own question failed, so it still says no.
          bump(2);
        }
        await act(async () => tell());
        await waitFor(() => expect(server.content).toBe("Typed after.\n"));
        expect(server.askedToWrite).toBe(2);
      },
    );

    it("still says that the note is gone, when its Vault alone came back", async () => {
      const server = serve();
      const { bump, router } = open();
      await typeInSource("Typed in Source.\n");
      server.vaultGone = true;
      let tell = () => {};
      server.beforeWord = new Promise((resolve) => (tell = resolve));
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await screen.findByText(/^Nothing was saved/);
      await waitFor(() => expect(server.askedToWrite).toBe(1));
      server.vaultGone = false;
      server.slug = null;
      bump(2);
      await screen.findByText(/This note is no longer in the Vault\./);
      await act(async () => tell());
      await settle();
      expect(
        screen.getByText(/This note is no longer in the Vault\./),
      ).toBeVisible();
      await act(() => router.navigate("/"));
      expect(listHeldDrafts()).toMatchObject([
        { content: "Typed in Source.\n" },
      ]);
    });

    it.each(["slug", "vaultGone"] as const)(
      "takes the word of a Reload back once there is a version to load (%s)",
      async (reason) => {
        const server = serve();
        const { bump } = open();
        await typeInSource("Typed in Source.\n");
        server.hash = "h9";
        bump(2);
        const reload = await screen.findByRole("button", { name: /Reload/ });
        if (reason === "slug") {
          server.slug = null;
        } else {
          server.vaultGone = true;
        }
        fireEvent.click(reload);
        await screen.findByText(/there is no latest version to load/i);
        server.slug = "plan";
        server.vaultGone = false;
        bump(3);
        await waitFor(() =>
          expect(
            screen.queryByText(/there is no latest version to load/i),
          ).toBeNull(),
        );
      },
    );

    it("takes the word about the note back while nobody can say who may write", async () => {
      const server = serve();
      open();
      await typeInSource("Typed in Source.\n");
      server.readOnly = true;
      server.noWord = true;
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await screen.findByText(/^Nothing was saved/);
      server.readOnly = false;
      server.goneForSaves = true;
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await waitFor(() => expect(server.writes).toBe(1));
      await settle();
      await waitFor(() =>
        expect(screen.queryByText(/no note at this address/)).toBeNull(),
      );
      expect(screen.queryByText(/^Nothing was saved/)).toBeNull();
    });

    it("says that the note changed, when it is back with other text", async () => {
      const server = serve();
      server.lookupFails = true;
      open();
      await typeInSource("Typed in Source.\n");
      server.taken = true;
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await screen.findAllByText(/address now opens a different note/);
      server.taken = false;
      server.content = "Theirs.\n";
      server.hash = "theirs";
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await settle();
      await settle();
      expect(
        await screen.findByText(/^This note changed on disk since you started/),
      ).toBeVisible();
    });

    it("finds the note back in Source after a look that failed", async () => {
      const server = serve();
      open();
      await typeInSource("Typed in Source.\n");
      server.goneForSaves = true;
      server.failingReads = 1;
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await waitFor(() => expect(server.failingReads).toBe(0));
      await waitFor(() =>
        expect(screen.queryAllByText(/no note at this address/)).toEqual([]),
      );
    });

    it("sends it once more, not for ever, when that is refused too", async () => {
      const server = serve();
      open();
      await editor();
      server.readOnly = true;
      server.contradictsItself = true;
      await type("Typed after.\n");
      await settle();
      await settle();
      expect(server.refused).toBe(2);
      expect(screen.getByText(ONLY_READ)).toBeVisible();
      await waitFor(() =>
        expect(loadNoteDraft("v", PATH)?.content).toBe("Typed after.\n"),
      );
      expect(server.refused).toBe(2);
    });

    it("takes the word back in Source, and leaves saving to Save", async () => {
      const server = serve();
      open();
      await typeInSource("Typed in Source.\n");
      server.readOnly = true;
      const answer = holdSave(server);
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await settle();
      server.readOnly = false;
      await answer();
      await waitFor(() => expect(screen.queryByText(ONLY_READ)).toBeNull());
      expect(screen.queryByText(/Nothing was saved/)).toBeNull();
      expect(server.writes).toBe(0);
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await waitFor(() => expect(server.content).toBe("Typed in Source.\n"));
    });

    it("saves text refused for a Vault that is back by then", async () => {
      const server = serve();
      open();
      await editor();
      server.vaultGone = true;
      const answer = holdSave(server);
      await type("Typed after.\n");
      server.vaultGone = false;
      await answer();
      await waitFor(() => expect(server.content).toBe("Typed after.\n"));
      await waitFor(() => expect(screen.queryByText(NOT_SAVING)).toBeNull());
      expect(server.writes).toBe(1);
    });

    it("takes that word back in Source, too", async () => {
      const server = serve();
      open();
      await typeInSource("Typed in Source.\n");
      server.vaultGone = true;
      const answer = holdSave(server);
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
      await settle();
      server.vaultGone = false;
      await answer();
      await waitFor(() =>
        expect(screen.queryByText(/is no longer shared with you/)).toBeNull(),
      );
      expect(screen.queryByText(/Nothing was saved/)).toBeNull();
      expect(server.content).toBe("As it was.\n");
    });

    it.each([
      ["goneForSaves", /no note at this address/],
      ["taken", /address now opens a different note/],
    ] as const)(
      "takes the word of a save back in Source once the note is there (%s)",
      async (reason, said) => {
        const server = serve();
        open();
        await typeInSource("Typed in Source.\n");
        server[reason] = true;
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(server.writes).toBe(1));
        await settle();
        await waitFor(() => expect(screen.queryAllByText(said)).toEqual([]));
        server[reason] = false;
        fireEvent.click(screen.getByRole("button", { name: "Save" }));
        await waitFor(() => expect(server.content).toBe("Typed in Source.\n"));
      },
    );
  });

  it("says so in Source, and of a Save there", async () => {
    const server = serve();
    open();
    await editor();
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    const source = await screen.findByLabelText("Markdown content");
    fireEvent.change(source, { target: { value: "Typed in Source.\n" } });
    server.vaultGone = true;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText(
        /^This Vault is no longer shared with you, or it was disconnected\./,
      ),
    ).toBeVisible();
    expect(
      screen.getByText("Nothing was saved. Your text is still here."),
    ).toBeVisible();
    expect(source).toHaveValue("Typed in Source.\n");
  });
});

describe("a browser that becomes somebody else's (#1062)", () => {
  /** A page that loads with this person signed in. */
  const loadFor = (id: string) => {
    window.localStorage.setItem(SIGNED_IN_ID_KEY, id);
    resetAppPerson();
  };
  afterEach(() => {
    window.localStorage.clear();
    resetAppPerson();
  });

  it("keeps the text for its writer and saves none of it", async () => {
    loadFor("id-lotte");
    const server = serve();
    open();
    await editor();
    // Another tab, and nothing told this one yet.
    window.localStorage.setItem(SIGNED_IN_ID_KEY, "id-bram");
    await type("Lotte's.\n");
    await settle();
    cleanup();
    await settle();
    expect(server.writes).toBe(0);
    expect(server.content).toBe("As it was.\n");

    loadFor("id-bram");
    open();
    expect(await editor()).toHaveTextContent("As it was.");
    expect(loadNoteDraft("v", PATH)).toBeNull();
    await type("Bram's.\n");
    await waitFor(() => expect(server.content).toBe("Bram's.\n"));
    cleanup();

    loadFor("id-lotte");
    expect(loadNoteDraft("v", PATH)?.content).toBe("Lotte's.\n");
    open();
    expect(
      await screen.findByText(/An unsaved edit to this note is being held/),
    ).toBeVisible();
    expect(server.content).toBe("Bram's.\n");
  });

  it("lists the text of a deleted note at once, as the page loads again next", async () => {
    loadFor("id-lotte");
    const server = serve();
    open();
    await editor();
    server.slug = null;
    const asked = vi.fn();
    server.unansweredLookup = asked;
    await type("Lotte's.\n");
    await waitFor(() => expect(asked).toHaveBeenCalled());
    window.localStorage.setItem(SIGNED_IN_ID_KEY, "id-bram");
    cleanup();
    expect(listHeldDrafts()).toMatchObject([{ content: "Lotte's.\n" }]);
  });
});

describe("a waiting reload (#330, #1035)", () => {
  it("does not run when Source is opened over unsaved text", async () => {
    window.localStorage.setItem("hatchdoor.signedInAs", "lotte");
    const server = serve();
    open();
    await editor();
    server.away = true;
    await type("Typed after.\n");
    await screen.findByText(AWAY);
    const reload = vi.fn();
    whenAppReloadReleased(reload);
    // Somebody else has signed in meanwhile, from another tab.
    window.localStorage.setItem("hatchdoor.signedInAs", "bram");
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    await waitFor(() =>
      expect(heldEdit()).toEqual({
        note: "Plan",
        person: "lotte",
        savesItself: false,
      }),
    );
    expect(reload).not.toHaveBeenCalled();
  });
});

describe("typing in a note that was deleted (#974)", () => {
  it("says the note is gone, offers no Try again, and keeps the text", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");

    expect(await screen.findByText(GONE)).toBeInTheDocument();
    expect(screen.queryByText(/could not reach/)).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Try again" }),
    ).not.toBeInTheDocument();
    act(() => void window.dispatchEvent(new Event("online")));
    // The Vault reporting a change is not a change to compare with.
    bump(2);
    await settle();
    expect(server.writes).toBe(1);
    expect(
      screen.queryByText(/changed on disk while your edit/),
    ).not.toBeInTheDocument();
    await waitFor(() =>
      expect(loadNoteDraft("v", PATH)?.content).toBe("Typed after.\n"),
    );
  });

  it("keeps the sentence and the button when the server is away", async () => {
    const server = serve();
    open();
    await editor();
    server.away = true;
    const sendsAgain = withoutTimer(5_000);
    await type("Typed after.\n");

    expect(await screen.findByText(AWAY)).toBeInTheDocument();
    runEffects();
    expect(sendsAgain).toHaveBeenCalled();
    server.away = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    expect(screen.queryByText(AWAY)).not.toBeInTheDocument();
  });

  it("offers Try again when it cannot ask where the note went", async () => {
    const server = serve();
    open();
    await editor();
    server.slug = null;
    server.lookupFails = true;
    const sendsAgain = withoutTimer(5_000);
    await type("Typed after.\n");

    expect(await screen.findByText(AWAY)).toBeInTheDocument();
    runEffects();
    expect(sendsAgain).toHaveBeenCalled();
    server.lookupFails = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(GONE)).toBeInTheDocument();
  });

  it("leads to the note when it only has another address", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    server.slug = "plan-2";
    await type("Typed after.\n");

    expect(await screen.findByText(NEW_ADDRESS)).toBeInTheDocument();
    expect(screen.queryByText(GONE)).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Open it" }));
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    expect(router.state.location.pathname).toBe("/v/v/n/plan-2");
    expect(listHeldDrafts()).toEqual([]);
  });

  it("saves by itself once the note is back", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");
    await screen.findByText(GONE);

    server.slug = "plan";
    bump(2);
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    // The sentence is still drawn as the save goes out, and goes just after.
    await waitFor(() =>
      expect(screen.queryByText(GONE)).not.toBeInTheDocument(),
    );
  });

  it.each([
    ["another note", "/v/v/n/other"],
    ["Home", "/"],
  ])("lists the text in Settings on leaving for %s", async (_, to) => {
    const server = serve();
    const { router } = open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");
    await screen.findByText(GONE);
    await act(() => router.navigate(to));

    expect(listHeldDrafts()).toMatchObject([
      { relativePath: PATH, content: "Typed after.\n" },
    ]);
    expect(loadNoteDraft("v", PATH)).toBeNull();
  });

  it("lists it too when the refusal comes after leaving", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    server.slug = null;
    let answer = () => {};
    server.beforeWrite = new Promise((resolve) => (answer = resolve));
    await type("Typed after.\n");
    await act(() => router.navigate("/"));
    expect(listHeldDrafts()).toEqual([]);
    await act(async () => answer());

    await waitFor(() =>
      expect(listHeldDrafts()).toMatchObject([{ content: "Typed after.\n" }]),
    );
  });

  it.each(["lookupFails", "taken"] as const)(
    "lists it too when leaving with the note's address: %s",
    async (state) => {
      const server = serve();
      const { router } = open();
      await editor();
      server.slug = null;
      server[state] = true;
      await type("Typed after.\n");
      await screen.findByText(
        state === "taken" ? /opens a different file than/ : AWAY,
      );
      await act(() => router.navigate("/"));
      expect(listHeldDrafts()).toMatchObject([{ content: "Typed after.\n" }]);
    },
  );

  it("tells the page opened next, which has read the list by then", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");
    await screen.findByText(GONE);
    const heard = vi.fn();
    const stop = onDraftHeld(heard);
    await act(() => router.navigate("/"));
    stop();
    expect(heard).toHaveBeenCalledTimes(1);
  });

  it("keeps the draft where it is when the browser will not store another", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");
    await screen.findByText(GONE);
    await waitFor(() => expect(loadNoteDraft("v", PATH)).not.toBeNull());
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("full", "QuotaExceededError");
    });
    await act(() => router.navigate("/"));
    expect(loadNoteDraft("v", PATH)?.content).toBe("Typed after.\n");
  });

  it("keeps the text through Source and its Cancel", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");
    await screen.findByText(GONE);
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    fireEvent.click(await screen.findByRole("button", { name: "Cancel" }));
    expect(await screen.findByText(GONE)).toBeInTheDocument();
    await act(() => router.navigate("/"));
    expect(listHeldDrafts()).toMatchObject([{ content: "Typed after.\n" }]);
  });

  it("lists it when the tab is closed on the notice", async () => {
    const server = serve();
    open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");
    await screen.findByText(GONE);
    act(() => void window.dispatchEvent(new Event("pagehide")));
    expect(listHeldDrafts()).toMatchObject([{ content: "Typed after.\n" }]);
  });
});

describe("a note deleted while Source is open (#974)", () => {
  async function openSource() {
    await editor();
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    fireEvent.change(await screen.findByLabelText("Markdown content"), {
      target: { value: "Typed in Source.\n" },
    });
  }

  it("says so, and offers no reload that can only fail", async () => {
    const server = serve();
    const { bump } = open();
    await openSource();
    server.slug = null;
    bump(2);

    expect(
      await screen.findByText(
        /This note is no longer in the Vault\..*find it in Settings/,
      ),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Reload/ }),
    ).not.toBeInTheDocument();
  });

  it("keeps the text without a question no save can answer", async () => {
    const server = serve();
    const { bump, router } = open();
    await openSource();
    server.slug = null;
    bump(2);
    await screen.findByText(/This note is no longer in the Vault\./);
    await act(() => router.navigate("/"));
    expect(screen.getByText("home")).toBeInTheDocument();
    expect(listHeldDrafts()).toMatchObject([
      { relativePath: PATH, content: "Typed in Source.\n" },
    ]);
  });

  it("promises no copy of text that another tab saved before", async () => {
    const server = serve();
    const { bump, router } = open();
    await openSource();
    await waitFor(() => expect(loadNoteDraft("v", PATH)).not.toBeNull());
    const key = noteDraftKey("v", PATH);
    window.localStorage.removeItem(key);
    act(
      () =>
        void window.dispatchEvent(
          new StorageEvent("storage", {
            key,
            oldValue: JSON.stringify({
              content: "Typed in Source.\n",
              saved: true,
            }),
            newValue: null,
          }),
        ),
    );
    server.slug = null;
    bump(2);
    await screen.findByText(/This note is no longer in the Vault\./);
    expect(screen.queryByText(/find it in Settings/)).toBeNull();
    await act(() => router.navigate("/"));
    expect(listHeldDrafts()).toEqual([]);
  });

  it("takes the text along to the note's new address", async () => {
    const server = serve();
    const { bump, router } = open();
    await openSource();
    server.slug = "plan-2";
    bump(2);
    await screen.findByText(NEW_ADDRESS);
    fireEvent.click(screen.getByRole("button", { name: "Open it" }));
    await waitFor(() => expect(server.content).toBe("Typed in Source.\n"));
    expect(router.state.location.pathname).toBe("/v/v/n/plan-2");
  });

  it("does not put the disk's text over unsaved text on Cancel", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    server.slug = null;
    await type("Typed after.\n");
    await screen.findByText(GONE);
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    await screen.findByLabelText("Markdown content");
    server.slug = "plan";
    bump(2);
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(await editor()).toHaveTextContent("Typed after.");
    fireEvent.click(await screen.findByRole("button", { name: "Try again" }));
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
  });

  it("looks again when it could not find out where the note went", async () => {
    const server = serve();
    const { bump } = open();
    await openSource();
    server.slug = null;
    server.lookupFails = true;
    bump(2);
    await screen.findByText(/could not find out where it went/);
    server.lookupFails = false;
    fireEvent.click(screen.getByRole("button", { name: /Reload/ }));
    expect(
      await screen.findByText(/This note is no longer in the Vault\./),
    ).toBeInTheDocument();
  });

  it("stops saying so once a save went through", async () => {
    const server = serve();
    const { bump } = open();
    const body = await editor();
    server.slug = null;
    bump(2);
    await screen.findByText("Showing cached note");
    act(() => body.focus());
    server.slug = "plan";
    await type("Typed after.\n");
    await waitFor(() => expect(server.content).toBe("Typed after.\n"));
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    await screen.findByLabelText("Markdown content");
    expect(screen.queryByText(/no longer in the Vault/)).toBeNull();
  });

  it("stops saying so when the note is back while the caret is in the body", async () => {
    const server = serve();
    const { bump } = open();
    const body = await editor();
    server.slug = null;
    bump(2);
    await screen.findByText("Showing cached note");
    act(() => body.focus());
    server.slug = "plan";
    server.content = "Came back different.\n";
    server.hash = "h9";
    bump(3);
    await settle();
    expect(screen.queryByText(/changed on disk/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    await screen.findByLabelText("Markdown content");
    expect(screen.queryByText(/no longer in the Vault/)).toBeNull();
  });

  it("asks before leaving Source when the browser keeps no draft", async () => {
    const server = serve();
    const { bump, router } = open();
    await editor();
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("full");
    });
    await openSource();
    // The draft is written after a pause, which is when the page learns it.
    await act(() => new Promise((r) => setTimeout(r, 700)));
    server.slug = null;
    bump(2);
    await screen.findByText(/This note is no longer in the Vault\./);
    await act(() => router.navigate("/"));
    expect(
      await screen.findByRole("dialog", { name: "Unsaved changes" }),
    ).toBeInTheDocument();
  });

  it("takes Cancel's question along to no other note", async () => {
    const server = serve();
    const { bump, router } = open();
    await openSource();
    server.slug = null;
    bump(2);
    await screen.findByText(/This note is no longer in the Vault\./);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await screen.findByRole("dialog", { name: "Unsaved changes" });
    await act(() => router.navigate("/v/v/n/other"));
    await screen.findByText("Another note.");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(listHeldDrafts()).toHaveLength(1);
  });

  it("waits for a save that is out before leaving", async () => {
    const server = serve();
    const { bump, router } = open();
    await openSource();
    server.slug = null;
    bump(2);
    await screen.findByText(/This note is no longer in the Vault\./);
    server.slug = "plan";
    let answer = () => {};
    server.beforeWrite = new Promise((resolve) => (answer = resolve));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await act(() => router.navigate("/"));
    expect(listHeldDrafts()).toEqual([]);
    await act(async () => answer());
    await screen.findByText("home");
    expect(server.content).toBe("Typed in Source.\n");
    expect(listHeldDrafts()).toEqual([]);
  });

  it("says so over an open comparison", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    server.content = "On disk.\n";
    server.hash = "h9";
    await type("Mine.\n");
    fireEvent.click(await screen.findByRole("button", { name: "Review" }));
    await screen.findByRole("button", { name: "Discard draft and use disk" });
    server.slug = null;
    bump(2);
    expect(
      await screen.findByText(/This note is no longer in the Vault\./),
    ).toBeInTheDocument();
  });

  it("keeps the text when a review is cancelled", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    server.content = "On disk.\n";
    server.hash = "h9";
    await type("Mine.\n");
    fireEvent.click(await screen.findByRole("button", { name: "Review" }));
    await screen.findByRole("button", { name: "Discard draft and use disk" });
    bump(2);
    await settle();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await settle();
    expect(await editor()).toHaveTextContent("Mine.");
    expect(loadNoteDraft("v", PATH)?.content).toBe("Mine.\n");
  });

  it("sends nothing more once the disk version was chosen", async () => {
    const server = serve();
    open();
    await editor();
    server.content = "On disk.\n";
    server.hash = "h9";
    await type("Mine.\n");
    fireEvent.click(await screen.findByRole("button", { name: "Review" }));
    fireEvent.click(
      await screen.findByRole("button", { name: "Discard draft and use disk" }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(await editor()).toHaveTextContent("On disk.");
    expect(loadNoteDraft("v", PATH)).toBeNull();
    expect(screen.queryByText(/Edits aren't saving/)).toBeNull();
    expect(server.writes).toBe(1);
  });

  it("lists nothing when nothing was typed", async () => {
    const server = serve();
    const { bump, router } = open();
    await editor();
    fireEvent.click(screen.getByRole("button", { name: "Source" }));
    await screen.findByLabelText("Markdown content");
    server.slug = null;
    bump(2);
    const notice = await screen.findByText(
      /This note is no longer in the Vault\./,
    );
    // Settings lists nothing then, so the notice must not send anyone there.
    expect(notice).not.toHaveTextContent(/Settings/);
    await act(() => router.navigate("/"));
    expect(listHeldDrafts()).toEqual([]);
  });

  it("does not blame the connection for a Save or a Reload it refuses", async () => {
    const server = serve();
    const { bump } = open();
    await openSource();
    server.hash = "h9";
    bump(2);
    const reload = await screen.findByRole("button", { name: /Reload/ });
    server.slug = null;
    fireEvent.click(reload);
    expect(
      await screen.findByText(/there is no latest version to load/),
    ).toBeInTheDocument();
    expect(screen.queryByText(/Check your connection/)).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: /^Save/ }));
    expect(
      await screen.findByText(/so nothing was saved\. Your text is still here/),
    ).toBeInTheDocument();
  });

  it.each([
    ["nothing typed", "As it was.\n", false],
    ["only the last line break taken out", "As it was.", false],
    ["text typed", "Typed in Source.\n", true],
  ])(
    "promises a copy of the text only when it keeps one: %s",
    async (...args) => {
      const [, text, kept] = args;
      const server = serve();
      const { bump, router } = open();
      await editor();
      fireEvent.click(screen.getByRole("button", { name: "Source" }));
      fireEvent.change(await screen.findByLabelText("Markdown content"), {
        target: { value: text },
      });
      server.slug = null;
      server.lookupFails = true;
      bump(2);
      const unknown = await screen.findByText(
        /could not find out where it went/,
      );
      expect(/Your text is kept/.test(unknown.textContent!)).toBe(kept);
      server.lookupFails = false;
      fireEvent.click(screen.getByRole("button", { name: /Reload/ }));
      const gone = await screen.findByText(/no longer in the Vault\./);
      expect(/Settings/.test(gone.textContent!)).toBe(kept);
      await act(() => router.navigate("/"));
      expect(listHeldDrafts()).toHaveLength(kept ? 1 : 0);
    },
  );

  it("lists text put back after a Save nobody answered (#1006)", async () => {
    const server = serve();
    const { bump, router } = open();
    await openSource();
    server.loseAnswer = true;
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByText(/Could not reach the Hatchdoor server/);
    fireEvent.change(screen.getByLabelText("Markdown content"), {
      target: { value: "As it was.\n" },
    });
    server.slug = null;
    bump(2);
    expect(
      await screen.findByText(
        /This note is no longer in the Vault\..*find it in Settings/,
      ),
    ).toBeInTheDocument();
    // Cancel does not drop unasked what the notice just promised.
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    fireEvent.click(await screen.findByRole("button", { name: "Stay" }));
    await act(() => router.navigate("/"));
    expect(await screen.findByText("home")).toBeInTheDocument();
    expect(listHeldDrafts()).toMatchObject([
      { relativePath: PATH, content: "As it was.\n" },
    ]);
  });

  it.each(["Source", "Editing"])(
    "promises no copy when the browser keeps none: %s (#1006)",
    async (view) => {
      const server = serve();
      const { bump } = open();
      await editor();
      vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
        throw new Error("full");
      });
      server.slug = null;
      if (view === "Source") {
        await openSource();
      } else {
        await type("Typed after.\n");
      }
      await screen.findByText(/isn.t storing drafts/);
      bump(2);
      expect(
        await screen.findByText(/This note is no longer in the Vault\./),
      ).not.toHaveTextContent(/kept in this browser/);
    },
  );
});
