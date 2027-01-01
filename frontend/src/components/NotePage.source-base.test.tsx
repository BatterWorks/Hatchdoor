// What Source does with text the page itself saved, or is saving (#990).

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

import { NOTE_PROPERTIES_COLLAPSED_KEY } from "../app/constants";
import { LeaveGuardProvider } from "../app/LeaveGuard";
import {
  guardDraft,
  listHeldDrafts,
  loadNoteDraft,
  saveNoteDraft,
  type NoteDraft,
} from "../lib/writeDrafts";
import { resetNoteSaves } from "../hooks/useNoteAutosave";
import { withoutTimer } from "../test/timing";
import { NotePage } from "./NotePage";

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

const CONFLICT = /This note changed on disk since you started editing/;
const CHANGED_IN_PLACE = /changed on disk while your edit was waiting/;
const CHANGED = /This note changed on disk while you were editing/;

/** One note, `Plan.md`. A write is checked against the hash on disk. */
function serve() {
  const server = {
    content: "As it was.\n",
    hash: "h0",
    away: false,
    /** The note was deleted. */
    gone: false,
    /** The path of the note that answers at the address. */
    path: "Plan",
    /** The text whose write lands with its answer lost on the way. */
    loseAnswer: null as string | null,
    /** The status every write is refused with. */
    refuse: null as number | null,
    /** The text whose write alone is refused. */
    refuseText: null as string | null,
    writes: [] as string[],
    uploads: 0,
    /** Awaited before an upload is answered. */
    beforeUpload: undefined as Promise<void> | undefined,
    /** Awaited before a read of the note is answered. */
    beforeRead: undefined as Promise<void> | undefined,
    /** A read answers with the note as it was when it was asked for. */
    staleRead: false,
    /** Awaited before a write is applied. */
    beforeWrite: undefined as Promise<void> | undefined,
    /** Awaited after a write is applied, before it is answered. */
    beforeAnswer: undefined as Promise<void> | undefined,
  };
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
    const url = String(input);
    if (url.includes("/resolve-batch")) {
      const { note_link_targets = [] } = JSON.parse(String(init?.body));
      return json({
        results: [],
        // Asked of a note that left its address: it is nowhere else.
        note_link_results: note_link_targets.map((target: string) => ({
          target,
          slug: null,
          archived: false,
        })),
      });
    }
    if (url.endsWith("/links")) {
      return json({ vault_id: "v", outgoing: [], backlinks: [] });
    }
    if (url.endsWith("/attachments")) {
      server.uploads += 1;
      await server.beforeUpload;
      return json({
        vault_id: "v",
        ok: true,
        attachment: { relative_path: "photo.png" },
      });
    }
    if (url.endsWith("/vaults/v/notes/other")) {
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
    if (!url.endsWith("/vaults/v/notes/plan")) {
      return json({ error: "not found" }, 404);
    }
    if (server.gone && !(init?.method === "PUT" && server.away)) {
      return json({ code: "note_not_found", message: "gone" }, 404);
    }
    if (init?.method === "PUT") {
      const sent = JSON.parse(String(init.body));
      server.writes.push(sent.content);
      if (server.away) {
        throw new TypeError("Failed to fetch");
      }
      const { beforeAnswer } = server;
      await server.beforeWrite;
      if (server.refuse) {
        return json({ message: "refused" }, server.refuse);
      }
      if (sent.content === server.refuseText) {
        return json({ message: "refused" }, 413);
      }
      if (sent.expected_relative_path !== server.path) {
        return json(
          { code: "note_moved", message: "moved", retryable: false },
          409,
        );
      }
      if (sent.expected_content_hash !== server.hash) {
        return json(
          { code: "write_conflict", message: "changed", retryable: false },
          409,
        );
      }
      // The server ends every note with a line break.
      server.content = sent.content.replace(/\n?$/, "\n");
      server.hash += "+";
      const content_hash = server.hash;
      await beforeAnswer;
      if (sent.content === server.loseAnswer) {
        throw new TypeError("Failed to fetch");
      }
      return json({
        vault_id: "v",
        ok: true,
        slug: "plan",
        relative_path: server.path,
        content_hash,
      });
    }
    const { staleRead, content, hash } = server;
    await server.beforeRead;
    return json({
      vault_id: "v",
      note: {
        title: "Plan",
        slug: "plan",
        relative_path: server.path,
        content: staleRead ? content : server.content,
        content_hash: staleRead ? hash : server.hash,
        layer: null,
      },
    });
  });
  return server;
}

/** Holds back the next write, before it is applied or before its answer, the
 * next read, or the next upload. */
function hold(
  server: ReturnType<typeof serve>,
  at:
    | "beforeWrite"
    | "beforeAnswer"
    | "beforeRead"
    | "beforeUpload" = "beforeWrite",
) {
  let release = () => {};
  server[at] = new Promise((resolve) => (release = resolve));
  return async () => {
    server[at] = undefined;
    await act(async () => release());
    await settle();
  };
}

function open(entry = "/v/v/n/plan", strict = false) {
  let setRevision: (revision: number) => void = () => {};
  const onWriteNotice = vi.fn();
  function Page() {
    const [revision, set] = useState(1);
    setRevision = set;
    return (
      <NotePage
        onActiveNoteChange={vi.fn()}
        onTagSelect={vi.fn()}
        propertiesCollapsedStorageKey={NOTE_PROPERTIES_COLLAPSED_KEY}
        vaultRevision={revision}
        writeEnabled={true}
        onWriteNotice={onWriteNotice}
        editRequestId={0}
        vaults={[]}
      />
    );
  }
  const router = createMemoryRouter(
    [
      { path: "/v/:vaultId/n/:slug", element: <Page /> },
      { path: "/", element: <p>home</p> },
    ],
    { initialEntries: [entry] },
  );
  render(
    <LeaveGuardProvider>
      <RouterProvider router={router} />
    </LeaveGuardProvider>,
    // The dev build's double run of every effect, the first read's included.
    { reactStrictMode: strict },
  );
  return {
    router,
    onWriteNotice,
    bump: (revision: number) => act(() => setRevision(revision)),
  };
}

const wait = (ms: number) => act(() => new Promise((r) => setTimeout(r, ms)));
const settle = () => wait(30);
/** The page knows its save landed, which is a moment after the server has it. */
const heardOfSave = () => screen.findByText(/^Saved /);
/** Past the pause after which the page writes a draft. */
const draftPause = () => wait(800);

const editor = () => screen.findByRole("textbox", { name: "Note body" });

async function type(text: string, leave = true) {
  const content = await editor();
  const view = EditorView.findFromDOM(content)!;
  act(() => content.focus());
  act(() =>
    view.dispatch({
      changes: { from: 0, to: view.state.doc.length, insert: text },
    }),
  );
  if (leave) {
    act(() => content.blur());
  }
}

const source = () =>
  document.querySelector<HTMLTextAreaElement>(".note-editor-textarea")!;
const write = (value: string) =>
  fireEvent.change(source(), { target: { value } });
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));

afterEach(() => {
  cleanup();
  resetNoteSaves();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe("Source and the page's own saves (#990)", () => {
  it("saves over a save that landed after it opened", async () => {
    const server = serve();
    open();
    const release = hold(server);
    await type("Mine.\n");
    press("Source");
    await release();
    expect(server.content).toBe("Mine.\n");

    write("More.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toMatchObject({
      content: "More.\n",
      baseContentHash: "h0+",
    });
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
    expect(screen.queryByText(CONFLICT)).not.toBeInTheDocument();
  });

  it("moves a draft kept before that save landed onto its hash", async () => {
    const server = serve();
    open();
    const release = hold(server);
    await type("Mine.\n");
    press("Source");
    write("More.\n");
    await draftPause();
    write("More, and on.\n");
    await release();
    expect(loadNoteDraft("v", "Plan")).toMatchObject({
      content: "More.\n",
      baseContentHash: "h0+",
    });
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toMatchObject({
      content: "More, and on.\n",
      baseContentHash: "h0+",
    });
    expect(listHeldDrafts()).toEqual([]);
  });

  it("follows every save of a page that had one more waiting", async () => {
    const server = serve();
    open();
    const release = hold(server);
    await type("Mine.\n");
    await type("Mine, twice.\n");
    press("Source");
    await release();
    expect(server.content).toBe("Mine, twice.\n");

    write("More.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
  });

  it.each(["before", "after"])(
    "still refuses to write over someone else's text, written %s it opened",
    async (when) => {
      const server = serve();
      open();
      const release = hold(server);
      await type("Mine.\n");
      press("Source");
      if (when === "after") {
        await release();
      }
      server.content = "Theirs.\n";
      server.hash = "theirs";
      if (when === "before") {
        await release();
      }

      write("More.\n");
      press("Save");
      expect(await screen.findByText(CONFLICT)).toBeInTheDocument();
      expect(
        await screen.findByRole("button", {
          name: "Discard draft and use disk",
        }),
      ).toBeInTheDocument();
      expect(server.content).toBe("Theirs.\n");
    },
  );

  it("waits, on Save, for the page's save that is still out", async () => {
    const server = serve();
    open();
    const release = hold(server);
    await type("Mine.\n");
    press("Source");
    write("More.\n");
    press("Save");
    await settle();
    await release();

    await waitFor(() => expect(server.content).toBe("More.\n"));
    expect(server.writes).toEqual(["Mine.\n", "More.\n"]);
    await editor();
    expect(screen.queryByText(CONFLICT)).not.toBeInTheDocument();
    expect(screen.queryByText(/Edits aren't saving/)).not.toBeInTheDocument();
  });

  it("does not take the page's own save for a change on disk", async () => {
    const server = serve();
    const { bump } = open();
    const release = hold(server, "beforeAnswer");
    await type("Mine.\n");
    press("Source");
    await settle();
    // The Vault reports the write before the write is answered.
    bump(2);
    await settle();
    expect(screen.queryByText(CHANGED)).not.toBeInTheDocument();
    await release();
    expect(screen.queryByText(CHANGED)).not.toBeInTheDocument();

    server.content = "Theirs.\n";
    server.hash = "theirs";
    bump(3);
    expect(await screen.findByText(CHANGED)).toBeInTheDocument();
  });

  it("opens on the text just typed, not on an older draft of it", async () => {
    const server = serve();
    open();
    await type("Min", false);
    await draftPause();
    const release = hold(server);
    await type("Mine.\n");
    press("Source");
    expect(source().value).toBe("Mine.\n");
    await release();
  });

  it("forgets an older draft of text typed in place once it is saved", async () => {
    const server = serve();
    const { router } = open();
    await type("Min", false);
    await draftPause();
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();

    await act(() => router.navigate("/"));
    await act(() => router.navigate("/v/v/n/plan"));
    await editor();
    await settle();
    expect(server.content).toBe("Mine.\n");
  });

  it("forgets an older draft of Source's text once it is saved", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("Mor");
    await draftPause();
    write("More.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
    await editor();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("leaves another tab's draft alone when it saves", async () => {
    const server = serve();
    open();
    await type("Min", false);
    await draftPause();
    const theirs = {
      vaultId: "v",
      relativePath: "Plan",
      content: "In the other tab.\n",
      baseContentHash: "h0",
      savedAt: 1,
    };
    saveNoteDraft("v", "Plan", theirs);
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toEqual(theirs);
  });

  it.each(["Source", "Editing"])(
    "forgets a draft of text that was taken out again in %s",
    async (view) => {
      const server = serve();
      const { router } = open();
      await type("Mine.\n");
      await waitFor(() => expect(server.content).toBe("Mine.\n"));
      await heardOfSave();
      if (view === "Source") {
        press("Source");
        write("More.\n");
        await draftPause();
        write("Mine.\n");
      } else {
        await type("Mine. x\n", false);
        await draftPause();
        await type("Mine.\n", false);
      }
      await act(() => router.navigate("/"));
      await screen.findByText("home");
      expect(loadNoteDraft("v", "Plan")).toBeNull();
      await act(() => router.navigate("/v/v/n/plan"));
      await editor();
      await settle();
      expect(server.content).toBe("Mine.\n");
    },
  );

  it("forgets the draft that keeping one's text in a review wrote", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    server.hash = "theirs";
    write("Mor");
    press("Save");
    fireEvent.click(await screen.findByRole("button", { name: /^Keep/ }));
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mor");
    write("More.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
    await editor();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("forgets a restored draft once Source has saved over it", async () => {
    const server = serve();
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content: "Restored.\n",
      baseContentHash: "h0",
      savedAt: 1,
    });
    // As Settings opens one.
    open("/v/v/n/plan?restoreEdit=1");
    await waitFor(() => expect(source()?.value).toBe("Restored.\n"));
    write("More.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
    await editor();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("does not take Source's own Save for a change on disk", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    press("Source");
    write("More.\n");
    const release = hold(server, "beforeAnswer");
    press("Save");
    await settle();
    bump(2);
    await settle();
    expect(server.content).toBe("More.\n");
    expect(screen.queryByText(CHANGED)).not.toBeInTheDocument();
    await release();
    await editor();
  });

  it("keeps a draft of text typed back to an earlier save", async () => {
    const server = serve();
    open();
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    press("Source");
    write("More.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
    server.away = true;
    await type("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
  });

  it("keeps text put back during a save until the background write lands", async () => {
    const server = serve();
    const { router } = open();
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    const release = hold(server);
    await type("Newer.\n");
    await type("Mine.\n");
    await act(() => router.navigate("/v/v/n/other"));
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
    await release();
    expect(server.writes).toEqual(["Mine.\n", "Newer.\n", "Mine.\n"]);
    expect(server.content).toBe("Mine.\n");
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("keeps a draft of saved text typed again after loading the disk's", async () => {
    const server = serve();
    const { bump } = open();
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    press("Source");
    server.content = "Theirs.\n";
    server.hash = "theirs";
    bump(2);
    await screen.findByText(CHANGED);
    press("Reload latest");
    await screen.findByText(/Loaded the latest version/);
    write("More.\n");
    await draftPause();
    write("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toMatchObject({
      content: "Mine.\n",
      baseContentHash: "theirs",
    });
  });

  it("keeps no draft of a save the server ended with a line break", async () => {
    const server = serve();
    const { bump } = open();
    await type("Mine.");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    // The page reads the note again before the draft's pause is over.
    bump(2);
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("keeps a draft when Source's save landed unanswered after the page's", async () => {
    const server = serve();
    open();
    const release = hold(server);
    await type("Mine.\n");
    press("Source");
    write("More.\n");
    press("Save");
    await settle();
    server.loseAnswer = "More.\n";
    await release();
    await waitFor(() => expect(source().disabled).toBe(false));
    expect(server.content).toBe("More.\n");
    write("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
  });

  it("keeps a draft of saved text sent again and refused", async () => {
    const server = serve();
    open();
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    server.content = "Theirs.\n";
    server.hash = "theirs";
    await type("Newer.\n", false);
    await draftPause();
    await type("Mine.\n", false);
    // The pause after which autosave sends it.
    await wait(2100);
    await screen.findByText(/Edits aren't saving/);
    act(() => void window.dispatchEvent(new Event("pagehide")));
    cleanup();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
  });

  it("keeps a draft of saved text once an earlier version is back on disk", async () => {
    const server = serve();
    const { bump } = open();
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    server.content = "As it was.\n";
    server.hash = "h0";
    bump(2);
    await waitFor(async () =>
      expect(await editor()).toHaveTextContent("As it was."),
    );
    server.away = true;
    await type("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
  });

  it("writes no draft of saved text after someone else's version loads", async () => {
    const server = serve();
    const { bump } = open();
    await type("Mine.\n");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    server.content = "Theirs.\n";
    server.hash = "theirs";
    bump(2);
    await draftPause();
    expect(await editor()).toHaveTextContent("Theirs.");
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("restores nothing over a note that differs by its last line break", async () => {
    const server = serve();
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content: "As it was.",
      baseContentHash: "h0",
      savedAt: 1,
    });
    open();
    await editor();
    await settle();
    expect(screen.queryByText(/Restored an edit/)).not.toBeInTheDocument();
    expect(server.writes).toEqual([]);
  });

  it("reviews a failed save against the last one that landed", async () => {
    const server = serve();
    open();
    const release = hold(server);
    await type("Mine.\n");
    await type("Mine, twice.\n");
    server.away = true;
    await release();
    expect(server.content).toBe("Mine.\n");
    server.away = false;
    press("Review");
    write("More.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
  });
});

const HELD = /An unsaved edit to this note is being held/;

describe("a draft only of text that differs from the note (#1000)", () => {
  /** Someone else changes the note, and the reader opens it again. */
  async function changedElsewhereAndBack(
    server: ReturnType<typeof serve>,
    router: ReturnType<typeof open>["router"],
  ) {
    server.content = "Theirs.\n";
    server.hash = "theirs";
    await act(() => router.navigate("/v/v/n/plan"));
    await editor();
    await settle();
    expect(screen.queryByText(HELD)).not.toBeInTheDocument();
    press("Source");
    expect(source().value).toBe("Theirs.\n");
  }

  it("keeps none of a note opened in Source and left untouched", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    press("Source");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await act(() => router.navigate("/"));
    await screen.findByText("home");
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await changedElsewhereAndBack(server, router);
  });

  it("keeps none when the page goes away before the pause", async () => {
    serve();
    open();
    await editor();
    press("Source");
    act(() => void window.dispatchEvent(new Event("pagehide")));
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("forgets the one it wrote once the text is changed back", async () => {
    const server = serve();
    const { router } = open();
    await editor();
    press("Source");
    write("More.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("More.\n");
    write("As it was.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await act(() => router.navigate("/"));
    await changedElsewhereAndBack(server, router);
  });

  it("forgets a restored one once the text is changed back", async () => {
    serve();
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content: "Older.\n",
      baseContentHash: "older",
      savedAt: 1,
    });
    open();
    await screen.findByText(HELD);
    press("Source");
    expect(source().value).toBe("Older.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Older.\n");
    write("As it was.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("keeps none of Source opened again after its own Save", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("More.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("More.\n"));
    await editor();
    await settle();
    press("Source");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("leaves another tab's draft of the note alone", async () => {
    serve();
    open();
    await editor();
    const theirs = {
      vaultId: "v",
      relativePath: "Plan",
      content: "As it was.\n",
      baseContentHash: "h0",
      savedAt: 1,
    };
    saveNoteDraft("v", "Plan", theirs);
    press("Source");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toEqual(theirs);
  });

  it("keeps one of text changed back after a Save nobody answered", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("More.\n");
    server.loseAnswer = "More.\n";
    press("Save");
    await screen.findByText(/Could not reach the Hatchdoor server/);
    expect(server.content).toBe("More.\n");
    write("As it was.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("As it was.\n");
  });

  it("still keeps one after that Source was closed and opened again", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("More.\n");
    server.loseAnswer = "More.\n";
    press("Save");
    await screen.findByText(/Could not reach the Hatchdoor server/);
    write("As it was.\n");
    press("Cancel");
    await editor();
    press("Source");
    write("Else.\n");
    await draftPause();
    write("As it was.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("As it was.\n");
  });

  it("forgets it when the text is changed back after a refused Save", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("More.\n");
    await draftPause();
    server.content = "Theirs.\n";
    server.hash = "theirs";
    press("Save");
    await screen.findByText(CONFLICT);
    write("As it was.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("keeps one of unchanged text whose own Save was refused", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    server.content = "Theirs.\n";
    server.hash = "theirs";
    press("Save");
    await screen.findByText(CONFLICT);
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("As it was.\n");
  });

  it("keeps none of the disk's version taken in a review", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("More.\n");
    server.content = "Theirs.\n";
    server.hash = "theirs";
    press("Save");
    fireEvent.click(
      await screen.findByRole("button", { name: "Discard draft and use disk" }),
    );
    expect(source().value).toBe("Theirs.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("keeps the unsaved text typed in place that it opened on", async () => {
    const server = serve();
    open();
    server.away = true;
    await type("Mine.\n");
    await screen.findByText(/Edits aren't saving/);
    press("Source");
    await draftPause();
    expect(source().value).toBe("Mine.\n");
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
  });

  it("brings text typed in Source back after a reload", async () => {
    serve();
    open();
    await editor();
    press("Source");
    write("More.\n");
    act(() => void window.dispatchEvent(new Event("pagehide")));
    cleanup();
    open();
    expect(await screen.findByText(/Restored an edit/)).toBeInTheDocument();
    expect(await editor()).toHaveTextContent("More.");
  });

  it("brings back that a blank line at the end was removed", async () => {
    const server = serve();
    server.content = "As it was.\n\n";
    open();
    await editor();
    press("Source");
    write("As it was.\n");
    act(() => void window.dispatchEvent(new Event("pagehide")));
    cleanup();
    open();
    expect(await screen.findByText(/Restored an edit/)).toBeInTheDocument();
    await waitFor(() => expect(server.content).toBe("As it was.\n"));
  });

  it("shows the latest version over text nobody changed", async () => {
    const server = serve();
    const { bump, router } = open();
    await editor();
    press("Source");
    server.content = "Theirs.\n";
    server.hash = "theirs";
    bump(2);
    await screen.findByText(CHANGED);
    press("Reload latest");
    await screen.findByText(/Loaded the latest version/);
    expect(source().value).toBe("Theirs.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await act(() => router.navigate("/"));
    expect(await screen.findByText("home")).toBeInTheDocument();
  });

  it("keeps changed text over the latest version, and its draft", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    press("Source");
    write("More.\n");
    server.content = "Theirs.\n";
    server.hash = "theirs";
    bump(2);
    await screen.findByText(CHANGED);
    press("Reload latest");
    await screen.findByText(/Loaded the latest version/);
    expect(source().value).toBe("More.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toMatchObject({
      content: "More.\n",
      baseContentHash: "theirs",
    });
  });

  it("keeps none of Source opened again while its Save is read back", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("More.\n");
    const release = hold(server, "beforeRead");
    press("Save");
    await editor();
    press("Source");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await release();
  });

  it("keeps none after a return that read what the earlier visit saved", async () => {
    const server = serve();
    const { router } = open();
    const releaseWrite = hold(server);
    await type("Mine.\n");
    await act(() => router.navigate("/"));
    const releaseRead = hold(server, "beforeRead");
    await act(() => router.navigate("/v/v/n/plan"));
    await releaseWrite();
    expect(server.content).toBe("Mine.\n");
    await releaseRead();
    await editor();
    press("Source");
    expect(source().value).toBe("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("keeps one of text put back while an earlier visit's save is out", async () => {
    const server = serve();
    const { router } = open();
    const release = hold(server);
    await type("Mine.\n");
    await act(() => router.navigate("/"));
    window.localStorage.clear();
    await act(() => router.navigate("/v/v/n/plan"));
    await editor();
    press("Source");
    write("More.\n");
    write("As it was.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("As it was.\n");
    await release();
  });

  it.each([
    [413, null],
    [500, "As it was.\n"],
  ])(
    "after a Save answered with %i, text changed back leaves %j",
    async (status, kept) => {
      const server = serve();
      open();
      await editor();
      press("Source");
      write("More.\n");
      await draftPause();
      server.refuse = status;
      press("Save");
      await screen.findByText("refused");
      write("As it was.\n");
      await draftPause();
      expect(loadNoteDraft("v", "Plan")?.content ?? null).toBe(kept);
    },
  );

  it("knows text changed back in a note with Windows line endings", async () => {
    const server = serve();
    server.content = "One.\r\nTwo.\r\n";
    const { router } = open();
    await editor();
    press("Source");
    write("One.\nTwo. More.\n");
    await draftPause();
    write("One.\nTwo.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await act(() => router.navigate("/"));
    expect(await screen.findByText("home")).toBeInTheDocument();
  });

  it("leaves what another tab typed alone on Cancel", async () => {
    serve();
    open();
    await editor();
    press("Source");
    const theirs = {
      vaultId: "v",
      relativePath: "Plan",
      content: "In the other tab.\n",
      baseContentHash: "h0",
      savedAt: 1,
    };
    saveNoteDraft("v", "Plan", theirs);
    press("Cancel");
    await editor();
    expect(loadNoteDraft("v", "Plan")).toEqual(theirs);
  });

  it("keeps text added while the latest version is being read", async () => {
    const server = serve();
    const { bump } = open();
    await editor();
    press("Source");
    server.content = "Theirs.\n";
    server.hash = "theirs";
    bump(2);
    await screen.findByText(CHANGED);
    const release = hold(server, "beforeRead");
    press("Reload latest");
    // An upload that ends now writes its embed into the text.
    write("As it was.\n![[photo.png]]\n");
    await release();
    await screen.findByText(/Loaded the latest version/);
    expect(source().value).toBe("As it was.\n![[photo.png]]\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe(source().value);
  });

  it("moves another tab's draft to Settings when Cancel needs its place", async () => {
    const server = serve();
    open();
    server.away = true;
    await type("Mine.\n");
    await screen.findByText(/Edits aren't saving/);
    press("Source");
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content: "In the other tab.\n",
      baseContentHash: "h0",
      savedAt: 1,
    });
    press("Cancel");
    await editor();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
    expect(listHeldDrafts()).toMatchObject([
      { content: "In the other tab.\n" },
    ]);
  });

  it("clears a draft that holds what the note holds when it opens", async () => {
    const server = serve();
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content: "As it was.\n",
      baseContentHash: "older",
      savedAt: 1,
    });
    const { router } = open();
    await editor();
    await settle();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await act(() => router.navigate("/"));
    await changedElsewhereAndBack(server, router);
  });

  it("keeps no draft of unchanged text whose Save was not allowed", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    server.refuse = 403;
    const release = hold(server);
    press("Save");
    // The answer takes longer than the pause after which a draft is written.
    await draftPause();
    await release();
    await screen.findByText("refused");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });
});

describe("text that arrives late or from elsewhere (#1006)", () => {
  const drop = () =>
    fireEvent.drop(source(), {
      dataTransfer: {
        files: [new File(["png"], "photo.png", { type: "image/png" })],
      },
    });
  const INSERTED = /Inserted attachment/;
  const NOT_INSERTED = expect.stringMatching(/photo\.png was uploaded, but/);

  it("puts no late upload into the note opened meanwhile", async () => {
    const server = serve();
    const { router, onWriteNotice } = open();
    await editor();
    press("Source");
    const release = hold(server, "beforeUpload");
    drop();
    await waitFor(() => expect(server.uploads).toBe(1));
    await act(() => router.navigate("/v/v/n/other"));
    await screen.findByText("Another note.");
    press("Source");
    await release();
    await draftPause();
    expect(source().value).toBe("Another note.\n");
    expect(loadNoteDraft("v", "Other")).toBeNull();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    expect(screen.queryByText(INSERTED)).toBeNull();
    expect(onWriteNotice).toHaveBeenCalledWith(NOT_INSERTED);
  });

  it("claims no embed for a Source its Save closed", async () => {
    const server = serve();
    const { onWriteNotice } = open();
    await editor();
    press("Source");
    const releaseUpload = hold(server, "beforeUpload");
    drop();
    await waitFor(() => expect(server.uploads).toBe(1));
    write("More.\n");
    const releaseSave = hold(server);
    press("Save");
    await settle();
    await releaseUpload();
    expect(screen.queryByText(INSERTED)).toBeNull();
    await releaseSave();
    await editor();
    expect(server.content).toBe("More.\n");
    expect(onWriteNotice).toHaveBeenCalledWith(NOT_INSERTED);
  });

  it("adds the embed once a Save that was out is refused", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    const releaseUpload = hold(server, "beforeUpload");
    drop();
    await waitFor(() => expect(server.uploads).toBe(1));
    write("More.\n");
    server.refuse = 413;
    const releaseSave = hold(server);
    press("Save");
    await settle();
    await releaseUpload();
    expect(source().value).toBe("More.\n");
    await releaseSave();
    await screen.findByText("refused");
    expect(source().value).toContain("photo.png");
    expect(source().value).toContain("More.\n");
  });

  const theirWriter = { tab: "another tab", visit: 1 };
  let clock = 1;
  const otherTabTypes = (content: string) =>
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content,
      baseContentHash: "h0",
      savedAt: (clock += 1),
      writer: theirWriter,
    });
  const heldTexts = () => listHeldDrafts().map((draft) => draft.content);

  it("keeps what two tabs type in Source, one copy of each", async () => {
    serve();
    open();
    await editor();
    press("Source");
    otherTabTypes("Theirs.\n");
    write("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
    expect(heldTexts()).toEqual(["Theirs.\n"]);
    expect(
      screen.getByText(/Unsaved drafts are being held/),
    ).toBeInTheDocument();

    otherTabTypes("Theirs, and on.\n");
    expect(heldTexts()).toEqual(["Mine.\n"]);
    write("Mine, and on.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine, and on.\n");
    expect(heldTexts()).toEqual(["Theirs, and on.\n"]);
  });

  it.each(["Source", "Editing"])(
    "lists nothing of its own once %s has saved it",
    async (view) => {
      const server = serve();
      open();
      await editor();
      if (view === "Source") {
        press("Source");
        write("Mine.\n");
      } else {
        await type("Mine.\n", false);
      }
      await draftPause();
      otherTabTypes("Theirs.\n");
      expect(heldTexts()).toEqual(["Mine.\n"]);
      if (view === "Source") {
        press("Save");
      }
      await waitFor(() => expect(server.content).toBe("Mine.\n"));
      await editor();
      await settle();
      expect(heldTexts()).toEqual([]);
      expect(loadNoteDraft("v", "Plan")?.content).toBe("Theirs.\n");
      expect(screen.queryByText(/Unsaved drafts are being held/)).toBeNull();
    },
  );

  it("lists nothing of its own once its text is changed back or dropped", async () => {
    serve();
    open();
    await editor();
    press("Source");
    write("Mine.\n");
    await draftPause();
    otherTabTypes("Theirs.\n");
    write("As it was.\n");
    await draftPause();
    expect(heldTexts()).toEqual([]);
    write("Mine.\n");
    await draftPause();
    otherTabTypes("Theirs, and on.\n");
    press("Cancel");
    fireEvent.click(
      await screen.findByRole("button", { name: "Leave without saving" }),
    );
    await editor();
    expect(heldTexts()).toEqual([]);
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Theirs, and on.\n");
  });

  it("lists nothing of a visit whose save is answered after it was left", async () => {
    const server = serve();
    const { router } = open();
    const release = hold(server);
    await type("Mine.\n");
    await act(() => router.navigate("/"));
    otherTabTypes("Theirs.\n");
    expect(heldTexts()).toEqual(["Mine.\n"]);
    await release();
    expect(server.content).toBe("Mine.\n");
    expect(heldTexts()).toEqual([]);
  });

  /** Typed in place and left; the save is written, its answer is slow. */
  async function returnBeforeTheAnswer(
    server: ReturnType<typeof serve>,
    text: string,
  ) {
    const { router } = open();
    const release = hold(server, "beforeAnswer");
    await type(text);
    await act(() => router.navigate("/"));
    expect(server.content).toBe(text.replace(/\n?$/, "\n"));
    await act(() => router.navigate("/v/v/n/plan"));
    await editor();
    press("Source");
    return { router, release };
  }

  it.each(["Mine.\n", "Mine."])(
    "keeps no draft of unchanged text whose save is answered in Source: %j",
    async (text) => {
      const server = serve();
      const { router, release } = await returnBeforeTheAnswer(server, text);
      await release();
      await draftPause();
      await act(() => router.navigate("/"));
      await screen.findByText("home");
      expect(loadNoteDraft("v", "Plan")).toBeNull();
      expect(heldTexts()).toEqual([]);
    },
  );

  it.each([
    ["in Source", "Mine.\n"],
    ["in Source", "Mine."],
    ["once it is left", "Mine.\n"],
    ["once it is left", "Mine."],
  ])(
    "drops the draft it wrote before that answer came %s: %j",
    async (when, text) => {
      const server = serve();
      const { router, release } = await returnBeforeTheAnswer(server, text);
      await draftPause();
      if (when === "in Source") {
        await release();
      }
      await act(() => router.navigate("/"));
      await screen.findByText("home");
      if (when !== "in Source") {
        await release();
      }
      expect(loadNoteDraft("v", "Plan")).toBeNull();
      expect(heldTexts()).toEqual([]);
    },
  );

  it("drops that draft from Settings too, where another tab moved it", async () => {
    const server = serve();
    const { release } = await returnBeforeTheAnswer(server, "Mine.\n");
    await draftPause();
    otherTabTypes("Theirs.\n");
    expect(heldTexts()).toEqual(["Mine.\n"]);
    await release();
    expect(heldTexts()).toEqual([]);
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Theirs.\n");
  });

  it("keeps text typed in that Source", async () => {
    const server = serve();
    const { release } = await returnBeforeTheAnswer(server, "Mine.\n");
    write("More.\n");
    await draftPause();
    await release();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("More.\n");
  });

  it("reads the note again when a save landed during the read", async () => {
    const server = serve();
    const { router } = open();
    const releaseWrite = hold(server);
    await type("Mine.\n");
    await act(() => router.navigate("/"));
    server.staleRead = true;
    const releaseRead = hold(server, "beforeRead");
    await act(() => router.navigate("/v/v/n/plan"));
    await settle();
    await releaseWrite();
    server.staleRead = false;
    await releaseRead();
    await editor();
    press("Source");
    expect(source().value).toBe("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("trusts no save after which a newer one went unanswered", async () => {
    const server = serve();
    const { router } = open();
    const release = hold(server);
    await type("Mine.\n");
    await type("Mine, twice.\n");
    server.loseAnswer = "Mine, twice.\n";
    await act(() => router.navigate("/"));
    window.localStorage.clear();
    await act(() => router.navigate("/v/v/n/plan"));
    await editor();
    press("Source");
    write("Else.\n");
    await release();
    expect(server.content).toBe("Mine, twice.\n");
    write("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
  });

  it("trusts a save after which a newer one was refused", async () => {
    const server = serve();
    const { router } = open();
    const release = hold(server);
    await type("Mine.\n");
    await type("Mine, twice.\n");
    server.refuseText = "Mine, twice.\n";
    await act(() => router.navigate("/"));
    window.localStorage.clear();
    await act(() => router.navigate("/v/v/n/plan"));
    await editor();
    press("Source");
    write("Else.\n");
    await release();
    expect(server.content).toBe("Mine.\n");
    write("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  const KEY = "hatchdoor:draft:note-path:v:Plan";
  /** What this tab hears when another one stores a draft of the note, or
   * removes one: first what the removal says, then that it is gone. */
  const hear = (key: string, next: NoteDraft | { saved: boolean } | null) =>
    act(() => {
      const tell = (oldValue: string | null, newValue: string | null) =>
        void window.dispatchEvent(
          new StorageEvent("storage", { key, oldValue, newValue }),
        );
      const was = window.localStorage.getItem(key)!;
      if (next === null || "saved" in next) {
        window.localStorage.removeItem(key);
        if (next === null) return tell(was, null);
        const { content } = JSON.parse(was) as NoteDraft;
        const removal = JSON.stringify({ content, ...next });
        tell(was, removal);
        tell(removal, null);
      } else {
        window.localStorage.setItem(key, JSON.stringify(next));
        tell(was, JSON.stringify(next));
      }
    });
  const otherTabStores = (next: Parameters<typeof hear>[1]) => hear(KEY, next);
  const theyDrop = { saved: false };
  const theyType = (content: string, tab = "a third tab"): NoteDraft => ({
    ...loadNoteDraft("v", "Plan")!,
    content,
    savedAt: 99,
    writer: { tab, visit: 1 },
  });

  it("puts its draft back when another tab threw it away", async () => {
    serve();
    open();
    await editor();
    press("Source");
    write("Mine.\n");
    await draftPause();
    otherTabStores(theyDrop);
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
    // Not once the text is no edit any more.
    const mine = window.localStorage.getItem(KEY)!;
    write("As it was.\n");
    await draftPause();
    window.localStorage.setItem(KEY, mine);
    otherTabStores(theyDrop);
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    expect(heldTexts()).toEqual([]);
  });

  it("lets its draft go when another tab saved it", async () => {
    serve();
    open();
    await editor();
    press("Source");
    write("Mine.\n");
    await draftPause();
    otherTabStores({ saved: true });
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    expect(heldTexts()).toEqual([]);
  });

  it("keeps its text in Settings when another tab typed on in its draft", async () => {
    serve();
    open();
    await editor();
    press("Source");
    write("Mine.\n");
    await draftPause();
    otherTabStores(theyType("Theirs.\n"));
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Theirs.\n");
    expect(heldTexts()).toEqual(["Mine.\n"]);
    // Until it types on itself.
    write("Mine, and on.\n");
    await draftPause();
    expect(heldTexts()).toEqual(["Theirs.\n"]);
  });

  it.each([
    ["another tab throws it away", () => theyDrop, true],
    ["another tab types on in it", () => theyType("Else.\n"), true],
    ["it is saved", () => ({ saved: true }), false],
    [
      "its own tab types on in it",
      () => theyType("Else.\n", "another tab"),
      true,
    ],
    ["it is pruned", () => null, true],
  ])(
    "keeps in Settings what it brought back when %s: %#",
    async (_, happens, kept) => {
      serve().away = true;
      otherTabTypes("Theirs.\n");
      open();
      await screen.findByText(/Restored an edit/);
      otherTabStores(happens());
      expect(heldTexts()).toEqual(kept ? ["Theirs.\n"] : []);
      expect(loadNoteDraft("v", "Plan")?.content).not.toBe("Theirs.\n");
    },
  );

  it("does not write a draft it brought back again once it was saved", async () => {
    serve();
    const { router } = open();
    await editor();
    otherTabTypes("Theirs.\n");
    press("Source");
    expect(source().value).toBe("Theirs.\n");
    otherTabStores({ saved: true });
    await draftPause();
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    await act(() => router.navigate("/"));
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    expect(heldTexts()).toEqual([]);
  });

  it("says so when the browser will not store it again", async () => {
    serve().away = true;
    otherTabTypes("Theirs.\n");
    open();
    await screen.findByText(/Restored an edit/);
    await screen.findByText(/Your text is kept in this browser/);
    const setItem = Storage.prototype.setItem;
    const typed = theyType("Else.\n");
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (
      this: Storage,
      key,
      value,
    ) {
      if (key.startsWith("hatchdoor:heldDraft:")) throw new Error("full");
      setItem.call(this, key, value);
    });
    otherTabStores(typed);
    expect(screen.queryByText(/Your text is kept in this browser/)).toBeNull();
  });

  it("tells the other tabs that a draft moved to Settings was saved", async () => {
    const server = serve();
    open();
    await editor();
    otherTabTypes("Theirs.\n");
    press("Source");
    const theirs = loadNoteDraft("v", "Plan")!;
    saveNoteDraft("v", "Plan", { ...theyType("A third.\n") });
    expect(heldTexts()).toEqual(["Theirs.\n"]);
    const said: string[] = [];
    const setItem = Storage.prototype.setItem;
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (
      this: Storage,
      key,
      value,
    ) {
      if (key.startsWith("hatchdoor:heldDraft:")) said.push(value);
      setItem.call(this, key, value);
    });
    press("Save");
    await waitFor(() => expect(server.content).toBe(theirs.content));
    await editor();
    expect(heldTexts()).toEqual([]);
    expect(said).toEqual([
      JSON.stringify({ content: "Theirs.\n", saved: true }),
    ]);
  });

  it("keeps what it brought back while it shows it, thrown away elsewhere", async () => {
    serve();
    open();
    await editor();
    otherTabTypes("Theirs.\n");
    press("Source");
    otherTabStores(theyDrop);
    await draftPause();
    // Where no page puts it back in the note unasked.
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    expect(heldTexts()).toEqual(["Theirs.\n"]);
    press("Cancel");
    fireEvent.click(
      await screen.findByRole("button", { name: "Leave without saving" }),
    );
    await editor();
    expect(heldTexts()).toEqual([]);
  });

  it("keeps its text when another tab drops the copy in Settings", async () => {
    serve();
    open();
    await editor();
    press("Source");
    write("Mine.\n");
    await draftPause();
    otherTabTypes("Theirs.\n");
    const [entry] = listHeldDrafts();
    const key = `hatchdoor:heldDraft:${entry.id}`;
    const copy = window.localStorage.getItem(key)!;
    // Discarded by the reader, in Settings.
    hear(key, null);
    expect(heldTexts()).toEqual([]);
    window.localStorage.setItem(key, copy);
    hear(key, theyDrop);
    expect(heldTexts()).toEqual(["Mine.\n"]);
  });

  it("leaves in Settings what the other tab keeps of a draft it took over", async () => {
    serve();
    open();
    await editor();
    otherTabTypes("Theirs.\n");
    const theirs = loadNoteDraft("v", "Plan")!;
    press("Source");
    expect(source().value).toBe("Theirs.\n");
    // The other tab still shows its text.
    const stop = guardDraft(
      theirWriter,
      () => theirs,
      () => {},
    );
    try {
      write("Mine.\n");
      await draftPause();
      window.dispatchEvent(
        new StorageEvent("storage", {
          key: KEY,
          oldValue: JSON.stringify(theirs),
          newValue: window.localStorage.getItem(KEY),
        }),
      );
      expect(heldTexts()).toEqual(["Theirs.\n"]);
      write("Mine, and on.\n");
      await draftPause();
      expect(heldTexts()).toEqual(["Theirs.\n"]);
      press("Cancel");
      fireEvent.click(
        await screen.findByRole("button", { name: "Leave without saving" }),
      );
      await editor();
      expect(loadNoteDraft("v", "Plan")).toBeNull();
      expect(heldTexts()).toEqual(["Theirs.\n"]);
    } finally {
      stop();
    }
  });

  it.each(["another visit", "a reload"])(
    "takes back its text that was moved after %s",
    async (after) => {
      const server = serve();
      const { router } = open();
      server.away = true;
      await type("Mine.\n");
      await screen.findByText(/Edits aren't saving/);
      await draftPause();
      if (after === "a reload") {
        const left = loadNoteDraft("v", "Plan")!;
        cleanup();
        saveNoteDraft("v", "Plan", {
          ...left,
          writer: { tab: "before the reload", visit: 1 },
        });
        open();
      } else {
        await act(() => router.navigate("/"));
        await act(() => router.navigate("/v/v/n/plan"));
      }
      await screen.findByText(/Edits aren't saving/);
      otherTabTypes("Theirs.\n");
      expect(heldTexts()).toEqual(["Mine.\n"]);
      server.away = false;
      press("Try again");
      await waitFor(() => expect(server.content).toBe("Mine.\n"));
      await settle();
      expect(heldTexts()).toEqual([]);
      expect(loadNoteDraft("v", "Plan")?.content).toBe("Theirs.\n");
    },
  );

  it("leaves another tab's draft its own while only looking at it", async () => {
    serve();
    open();
    await editor();
    otherTabTypes("Theirs.\n");
    press("Source");
    expect(source().value).toBe("Theirs.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.writer).toEqual(theirWriter);
  });

  it("does not let a late answer undo what Reload latest read", async () => {
    const server = serve();
    const { release } = await returnBeforeTheAnswer(server, "Mine.\n");
    server.content = "Theirs.\n";
    server.hash = "theirs";
    write("More.\n");
    // Opened again on that draft, Source offers the latest version.
    await draftPause();
    saveNoteDraft("v", "Plan", {
      ...loadNoteDraft("v", "Plan")!,
      baseContentHash: "older",
    });
    press("Cancel");
    fireEvent.click(
      await screen.findByRole("button", { name: "Leave without saving" }),
    );
    await editor();
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content: "More.\n",
      baseContentHash: "older",
      savedAt: 1,
    });
    press("Source");
    press("Reload latest");
    await screen.findByText(/Loaded the latest version/);
    await release();
    write("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
  });

  describe("text another tab has saved already (#1010)", () => {
    /** The other tab saves `content` over whatever is there. */
    const otherTabSaves = (
      server: ReturnType<typeof serve>,
      content = "Mine.\n",
    ) => {
      server.content = content;
      server.hash = "theirs";
      if (loadNoteDraft("v", "Plan")?.content === content) {
        otherTabStores({ saved: true });
      }
    };
    const COMPARISON = "Discard draft and use disk";
    const noConflict = () => {
      expect(screen.queryByText(CONFLICT)).toBeNull();
      expect(screen.queryByText(CHANGED)).toBeNull();
      expect(screen.queryByRole("button", { name: COMPARISON })).toBeNull();
      expect(screen.queryByText(/Edits aren't saving/)).toBeNull();
      expect(screen.queryByText(/changed on disk while your edit/)).toBeNull();
    };
    const noDraft = () => {
      expect(loadNoteDraft("v", "Plan")).toBeNull();
      expect(heldTexts()).toEqual([]);
    };

    async function typedInSource(text = "Mine.\n") {
      const server = serve();
      const page = open();
      await editor();
      press("Source");
      write(text);
      await draftPause();
      return { server, ...page };
    }

    it.each(["Mine.\n", "Mine."])(
      "takes Source's Save of it for saved: %j",
      async (text) => {
        const { server } = await typedInSource(text);
        otherTabSaves(server, text);
        server.content = "Mine.\n";
        // Slower than the pause after which a draft is written.
        const release = hold(server);
        press("Save");
        await draftPause();
        await release();
        await editor();
        noConflict();
        await draftPause();
        noDraft();

        await type("More.\n");
        await waitFor(() => expect(server.content).toBe("More.\n"));
        noConflict();
      },
    );

    it("takes a Save sent again after a lost answer for saved", async () => {
      const { server } = await typedInSource();
      server.loseAnswer = "Mine.\n";
      press("Save");
      await screen.findByText(/Could not reach the Hatchdoor server/);
      press("Save");
      await editor();
      noConflict();
      noDraft();
    });

    it("takes the page's own save of it for saved", async () => {
      const server = serve();
      open();
      await type("Mine.\n", false);
      await draftPause();
      otherTabSaves(server);
      await type("Mine.\n");
      await heardOfSave();
      noConflict();
      await draftPause();
      noDraft();
      await type("More.\n");
      await waitFor(() => expect(server.content).toBe("More.\n"));
    });

    it("ends a conflict in place once the disk holds the text", async () => {
      const server = serve();
      const { bump } = open();
      await editor();
      server.content = "Else.\n";
      server.hash = "else";
      await type("Mine.\n");
      await screen.findByText(/This note changed somewhere else/);
      bump(2);
      await screen.findByText(/changed on disk while your edit/);
      await draftPause();
      otherTabSaves(server);
      bump(3);
      await heardOfSave();
      noConflict();
      noDraft();
    });

    it("reviews no text against itself", async () => {
      const server = serve();
      open();
      await editor();
      server.content = "Else.\n";
      server.hash = "else";
      await type("Mine.\n");
      await screen.findByText(/This note changed somewhere else/);
      await draftPause();
      otherTabSaves(server);
      press("Review");
      await settle();
      noConflict();
      await draftPause();
      noDraft();
      write("More.\n");
      press("Save");
      await waitFor(() => expect(server.content).toBe("More.\n"));
    });

    it("reports no change on disk to the text Source shows", async () => {
      const { server, bump } = await typedInSource();
      otherTabSaves(server);
      bump(2);
      await settle();
      noConflict();
      await draftPause();
      noDraft();
      // Typed on, it is an edit of that version.
      write("More.\n");
      await draftPause();
      expect(loadNoteDraft("v", "Plan")).toMatchObject({
        content: "More.\n",
        baseContentHash: "theirs",
      });
      press("Save");
      await waitFor(() => expect(server.content).toBe("More.\n"));
    });

    it("keeps no draft of it after Reload latest", async () => {
      const { server, bump } = await typedInSource();
      server.content = "Else.\n";
      server.hash = "else";
      bump(2);
      await screen.findByText(CHANGED);
      // Saved where this browser does not hear of it.
      server.content = "Mine.\n";
      server.hash = "theirs";
      press("Reload latest");
      expect(
        await screen.findByText("Loaded the latest version."),
      ).toBeInTheDocument();
      await draftPause();
      noDraft();
    });

    it("still shows a conflict over a different text, and keeps the draft", async () => {
      const { server } = await typedInSource();
      otherTabSaves(server, "Theirs.\n");
      press("Save");
      await screen.findByText(CONFLICT);
      expect(
        await screen.findByRole("button", { name: COMPARISON }),
      ).toBeInTheDocument();
      expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
      expect(server.content).toBe("Theirs.\n");
    });

    it("keeps what was typed after a review was cancelled", async () => {
      const server = serve();
      open();
      await editor();
      server.content = "Else.\n";
      server.hash = "else";
      await type("Mine.\n");
      await screen.findByText(/This note changed somewhere else/);
      server.content = "Mine.\n";
      server.hash = "theirs";
      const release = hold(server, "beforeRead");
      press("Review");
      press("Cancel");
      await type("Mine, and on.\n", false);
      await draftPause();
      await release();
      expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine, and on.\n");
      expect(await editor()).toHaveTextContent("Mine, and on.");
    });

    it("keeps other text typed in place behind Source", async () => {
      const server = serve();
      const { bump } = open();
      server.away = true;
      await type("Mine, and on.\n");
      await screen.findByText(/Edits aren't saving/);
      press("Source");
      write("Mine.\n");
      server.away = false;
      otherTabSaves(server);
      bump(2);
      await screen.findByText(CHANGED);
      press("Cancel");
      fireEvent.click(
        await screen.findByRole("button", { name: "Leave without saving" }),
      );
      expect(await editor()).toHaveTextContent("Mine, and on.");
      expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine, and on.\n");
    });

    it("stops calling a note deleted that came back with the text", async () => {
      const { server, bump } = await typedInSource();
      server.gone = true;
      bump(2);
      await screen.findByText(/no longer in the Vault/);
      server.gone = false;
      otherTabSaves(server);
      bump(3);
      await settle();
      expect(screen.queryByText(/no longer in the Vault/)).toBeNull();
      noConflict();
    });

    it("promises the copy of a draft restored after a save elsewhere", async () => {
      const { server, bump } = await typedInSource();
      otherTabSaves(server);
      bump(2);
      await settle();
      press("Cancel");
      await editor();
      otherTabTypes("Theirs.\n");
      press("Source");
      expect(source().value).toBe("Theirs.\n");
      server.gone = true;
      bump(3);
      expect(
        await screen.findByText(/no longer in the Vault/),
      ).toHaveTextContent(/find it in Settings/);
    });

    it.each([
      ["saved", { saved: true }, false],
      ["thrown away", { saved: false }, false],
      ["typed on", "typed", true],
    ])("says an older edit is held while it is: %s", async (...args) => {
      const [, happens, held] = args;
      serve();
      saveNoteDraft("v", "Plan", {
        vaultId: "v",
        relativePath: "Plan",
        content: "Older.\n",
        baseContentHash: "older",
        savedAt: 1,
        writer: theirWriter,
      });
      open();
      await screen.findByText(HELD);
      otherTabStores(
        happens === "typed"
          ? theyType("Older, and on.\n")
          : (happens as { saved: boolean }),
      );
      expect(screen.queryByText(HELD) !== null).toBe(held);
    });

    it("does not call the next note moved when a review is read late", async () => {
      const server = serve();
      const { router } = open();
      await editor();
      server.content = "Else.\n";
      server.hash = "else";
      await type("Mine.\n");
      await screen.findByText(/This note changed somewhere else/);
      const release = hold(server, "beforeRead");
      press("Review");
      await act(() => router.navigate("/v/v/n/other"));
      await screen.findByText("Another note.");
      await release();
      expect(screen.queryByText(/This address now opens/)).toBeNull();
    });

    const KEPT = /kept in this browser|find it in Settings|keeps your unsaved/;
    const promised = () => screen.queryAllByText(KEPT).length > 0;

    /** Its send got no answer, and the note is then deleted. */
    async function unanswered(view: string) {
      const server = serve();
      const page = open();
      await editor();
      server.away = true;
      if (view === "Source") {
        press("Source");
        write("Mine.\n");
        press("Save");
        await screen.findByText(/Could not reach the Hatchdoor server/);
      } else {
        await type("Mine.\n");
        await screen.findByText(/Edits aren't saving/);
      }
      await draftPause();
      return { server, ...page };
    }

    describe.each(["Source", "Editing"])("unanswered in %s", (view) => {
      it.each([
        ["saved by another tab", { saved: true }, false],
        ["thrown away by another tab", { saved: false }, true],
        ["typed over by another tab", "typed", true],
        ["left alone", null, true],
      ])("promises a copy only when there is one: %s", async (...args) => {
        const [, happens, kept] = args;
        const { server, router, bump } = await unanswered(view);
        if (happens === "typed") {
          otherTabStores(theyType("Theirs.\n"));
        } else if (happens) {
          otherTabStores(happens as { saved: boolean });
        }
        if (view === "Editing") expect(promised()).toBe(kept);
        server.gone = true;
        bump(2);
        await screen.findByText(/no longer in the Vault/);
        expect(promised()).toBe(kept);
        await act(() => router.navigate("/"));
        const leave = screen.queryByRole("button", {
          name: "Leave without saving",
        });
        // Asked only where Source's text would be lost.
        expect(leave !== null).toBe(view === "Source" && !kept);
        if (leave) fireEvent.click(leave);
        await screen.findByText("home");
        expect(heldTexts().includes("Mine.\n")).toBe(kept);
      });

      it.each(["Settings", "the whole browser"])(
        "promises none once the reader cleared it in %s",
        async (where) => {
          const { server, bump } = await unanswered(view);
          if (where === "Settings") {
            otherTabTypes("Theirs.\n");
            const [entry] = listHeldDrafts();
            hear(`hatchdoor:heldDraft:${entry.id}`, null);
          } else {
            window.localStorage.clear();
            act(
              () =>
                void window.dispatchEvent(
                  new StorageEvent("storage", { key: null }),
                ),
            );
          }
          server.gone = true;
          bump(2);
          await screen.findByText(/no longer in the Vault/);
          expect(promised()).toBe(false);
        },
      );
    });

    it("promises a copy again once more is typed", async () => {
      await unanswered("Editing");
      otherTabStores({ saved: true });
      expect(promised()).toBe(false);
      await type("Mine, and on.\n");
      await draftPause();
      expect(promised()).toBe(true);
      expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine, and on.\n");
    });

    it.each([
      ["As it was.\n", false],
      ["Mine.\n", true],
    ])("promises, on a Save at a moved note, a kept %j", async (text, kept) => {
      const { server } = await typedInSource(text);
      server.path = "Else";
      press("Save");
      await screen.findByText(/so nothing was saved/);
      await screen.findByText(/This address now opens/);
      const promises = () =>
        screen.queryAllByText(/draft is kept|keeps your unsaved/).length;
      expect(promises()).toBe(kept ? 1 : 0);
      if (kept) otherTabStores({ saved: true });
      expect(promises()).toBe(0);
    });

    it("promises none of text saved elsewhere at a moved note", async () => {
      const server = serve();
      const { bump } = open();
      await editor();
      server.path = "Else";
      bump(2);
      await screen.findByText(/This address now opens/);
      await type("Mine.\n");
      await draftPause();
      expect(promised()).toBe(true);
      otherTabStores({ saved: true });
      expect(promised()).toBe(false);
    });
  });
});

// A read's answer leaves text in the page that the Vault does not have.
describe("a read answered after the page got its own text (#1008)", () => {
  const bodyText = async () =>
    EditorView.findFromDOM(await editor())!.state.doc.toString();
  const keepDraft = (content = "Held.\n") =>
    saveNoteDraft("v", "Plan", {
      vaultId: "v",
      relativePath: "Plan",
      content,
      baseContentHash: "h0",
      savedAt: 1,
    });

  /** Holds back every read of the note asked for from now on, each answered on
   * its own with the note as it is then. */
  function holdReads() {
    const answer = vi.mocked(fetch).getMockImplementation()!;
    const held: (() => void)[] = [];
    let holding = true;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (
        holding &&
        String(input).endsWith("/notes/plan") &&
        init?.method !== "PUT"
      ) {
        await new Promise<void>((resolve) => held.push(resolve));
      }
      return answer(input, init);
    });
    return {
      held,
      answer: async (index: number) => {
        await act(async () => held[index]());
        await settle();
      },
      stop: () => {
        holding = false;
      },
    };
  }

  it("keeps a restored draft when the first read was made twice", async () => {
    const server = serve();
    server.away = true;
    keepDraft();
    const reads = holdReads();
    open(undefined, true);
    await waitFor(() => expect(reads.held).toHaveLength(2));
    await reads.answer(0);
    await reads.answer(1);
    expect(await bodyText()).toBe("Held.\n");
    expect(screen.getByText(/Restored an edit/)).toBeInTheDocument();
    expect(screen.queryByText(CHANGED_IN_PLACE)).not.toBeInTheDocument();
  });

  it("keeps it, saved by then, over a refresh asked for before", async () => {
    const server = serve();
    server.staleRead = true;
    keepDraft();
    let answerFirst = () => {};
    let answerRefresh = () => {};
    server.beforeRead = new Promise((resolve) => (answerFirst = resolve));
    const page = open();
    await settle();
    server.beforeRead = new Promise((resolve) => (answerRefresh = resolve));
    page.bump(2);
    await settle();
    await act(async () => answerFirst());
    await waitFor(() => expect(server.content).toBe("Held.\n"));
    await heardOfSave();
    await act(async () => answerRefresh());
    await settle();
    expect(await bodyText()).toBe("Held.\n");
    expect(screen.queryByText(CHANGED_IN_PLACE)).not.toBeInTheDocument();
  });

  it("reports someone else's version read after the draft was restored", async () => {
    const server = serve();
    server.away = true;
    keepDraft();
    const reads = holdReads();
    open(undefined, true);
    await waitFor(() => expect(reads.held).toHaveLength(2));
    await reads.answer(0);
    server.content = "Theirs.\n";
    server.hash = "theirs";
    await reads.answer(1);
    expect(await bodyText()).toBe("Held.\n");
    expect(screen.getByText(CHANGED_IN_PLACE)).toBeInTheDocument();
  });

  it("shows the newest answer when no draft is held", async () => {
    const server = serve();
    const reads = holdReads();
    open(undefined, true);
    await waitFor(() => expect(reads.held).toHaveLength(2));
    await reads.answer(0);
    server.content = "Theirs.\n";
    server.hash = "theirs";
    await reads.answer(1);
    expect(await bodyText()).toBe("Theirs.\n");
  });

  it("keeps text typed while Source's Save is read back", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("Saved.\n");
    const reads = holdReads();
    press("Save");
    await waitFor(() => expect(reads.held).toHaveLength(1));
    await type("Saved, and on.\n", false);
    await reads.answer(0);
    expect(await bodyText()).toBe("Saved, and on.\n");
    await waitFor(() => expect(server.content).toBe("Saved, and on.\n"));
  });

  it("keeps unsaved text left before Source's Save is read back", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("Saved.\n");
    const reads = holdReads();
    press("Save");
    await waitFor(() => expect(reads.held).toHaveLength(1));
    server.away = true;
    await type("Saved, and on.\n");
    await settle();
    await reads.answer(0);
    expect(await bodyText()).toBe("Saved, and on.\n");
  });

  it("keeps Source's saved text over a refresh asked for before it", async () => {
    const server = serve();
    const page = open();
    await editor();
    server.staleRead = true;
    const release = hold(server, "beforeRead");
    page.bump(2);
    await settle();
    server.beforeRead = undefined;
    press("Source");
    write("Saved.\n");
    press("Save");
    await waitFor(() => expect(server.content).toBe("Saved.\n"));
    expect(await bodyText()).toBe("Saved.\n");
    await release();
    expect(await bodyText()).toBe("Saved.\n");
  });

  /** Types while the server is away, and has this app move the note. */
  async function moveWithUnsavedText(server: ReturnType<typeof serve>) {
    const page = open();
    await editor();
    server.away = true;
    await type("Mine.\n");
    await draftPause();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
    server.path = "New/Plan";
    server.away = false;
    await act(() =>
      page.router.navigate("/v/v/n/plan", {
        replace: true,
        state: { movedFrom: "Plan", movedTo: "New/Plan" },
      }),
    );
  }

  it("keeps unsaved text when this app's own Move is followed", async () => {
    const server = serve();
    const sendsAgain = withoutTimer(5_000);
    await moveWithUnsavedText(server);
    expect(sendsAgain).toHaveBeenCalled();
    press("Try again");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    expect(await bodyText()).toBe("Mine.\n");
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    expect(loadNoteDraft("v", "New/Plan")).toBeNull();
    expect(listHeldDrafts()).toEqual([]);
  });

  it("takes the draft along when the text still cannot be saved", async () => {
    const server = serve();
    await moveWithUnsavedText(server);
    const release = hold(server, "beforeRead");
    press("Try again");
    await settle();
    server.refuse = 503;
    await release();
    expect(await bodyText()).toBe("Mine.\n");
    expect(loadNoteDraft("v", "Plan")).toBeNull();
    expect(loadNoteDraft("v", "New/Plan")).toMatchObject({
      content: "Mine.\n",
      baseContentHash: "h0",
    });
    expect(listHeldDrafts()).toEqual([]);
  });

  /** Another file has the note's address until the page asks where its note
   * is, and is told that it is back at this very address. */
  async function lendAddress(server: ReturnType<typeof serve>) {
    const page = open();
    await editor();
    server.path = "Else/Plan";
    const answer = vi.mocked(fetch).getMockImplementation()!;
    let comesBack = () => {};
    const back = new Promise<void>((resolve) => (comesBack = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const targets: string[] = String(input).includes("/resolve-batch")
        ? (JSON.parse(String(init?.body)).note_link_targets ?? [])
        : [];
      if (targets.length === 0) {
        return answer(input, init);
      }
      await back;
      server.path = "Plan";
      return json({
        vault_id: "v",
        results: [],
        note_link_results: targets.map((target) => ({
          target,
          slug: "plan",
          archived: false,
        })),
      });
    });
    return {
      bump: page.bump,
      giveBack: async () => {
        await act(async () => comesBack());
        await settle();
      },
    };
  }

  it("keeps and sends unsaved text when the note is back at its address", async () => {
    const server = serve();
    const { giveBack } = await lendAddress(server);
    await type("Mine.\n");
    await settle();
    expect(server.content).toBe("As it was.\n");
    await giveBack();
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    expect(await bodyText()).toBe("Mine.\n");
  });

  it("sends text typed while the address was another file's", async () => {
    const server = serve();
    const { bump, giveBack } = await lendAddress(server);
    bump(2);
    await settle();
    await type("Mine.\n");
    await settle();
    expect(server.writes).toEqual([]);
    await giveBack();
    await waitFor(() => expect(server.writes).toEqual(["Mine.\n"]));
    expect(await bodyText()).toBe("Mine.\n");
  });

  // The pause, leaving the editor and Ctrl+S each hand the text to autosave,
  // which takes none while the address is another file's (#1071).
  it.each(["a pause", "leaving the editor", "Ctrl+S"])(
    "sends text that a save's late answer did not cover, after %s",
    async (how) => {
      const server = serve();
      const page = open();
      await editor();
      const answerRead = hold(server, "beforeRead");
      page.bump(2);
      await settle();
      const answerSave = hold(server, "beforeAnswer");
      await type("Mine.\n");
      await waitFor(() => expect(server.content).toBe("Mine.\n"));
      server.path = "Else/Plan";
      await answerRead();
      expect(screen.getByText(/opens a different file/)).toBeInTheDocument();
      await type("Mine, and on.\n", how === "leaving the editor");
      if (how === "a pause") {
        await wait(2_100);
      } else if (how === "Ctrl+S") {
        fireEvent.keyDown(window, { key: "s", ctrlKey: true });
      }
      await answerSave();
      expect(screen.queryByText(/^Saved /)).not.toBeInTheDocument();
      expect(server.writes).toEqual(["Mine.\n"]);
      server.path = "Plan";
      page.bump(3);
      await waitFor(() =>
        expect(server.writes).toEqual(["Mine.\n", "Mine, and on.\n"]),
      );
      await heardOfSave();
      await settle();
      expect(server.writes).toHaveLength(2);
      expect(server.content).toBe("Mine, and on.\n");
      expect(await bodyText()).toBe("Mine, and on.\n");
    },
  );

  // Hiding the tab takes the waiting text out of the save's queue (#1071).
  it.each([false, true])(
    "sends text that waited behind Source, when a save failed: %s",
    async (fails) => {
      const server = serve();
      open();
      const release = hold(server);
      await type("Mine.\n");
      await type("Mine, and on.\n");
      press("Source");
      const hidden = vi
        .spyOn(document, "visibilityState", "get")
        .mockReturnValue("hidden");
      fireEvent(document, new Event("visibilitychange"));
      hidden.mockRestore();
      server.refuse = fails ? 503 : null;
      await release();
      server.refuse = null;
      press("Cancel");
      if (fails) {
        press("Try again");
      }
      await waitFor(() => expect(server.content).toBe("Mine, and on.\n"));
      await heardOfSave();
      expect(server.writes).toEqual(["Mine.\n", "Mine, and on.\n"]);
    },
  );

  it("sends it once Source is closed, when Source was open by then", async () => {
    const server = serve();
    const { giveBack } = await lendAddress(server);
    await type("Mine.\n");
    await settle();
    press("Source");
    await giveBack();
    expect(server.content).toBe("As it was.\n");
    press("Cancel");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    expect(await bodyText()).toBe("Mine.\n");
  });

  it("drops the word of a change on disk once the page shows it", async () => {
    const server = serve();
    const page = open();
    await editor();
    const release = hold(server, "beforeRead");
    page.bump(2);
    await settle();
    act(() => screen.getByRole("textbox", { name: "Note body" }).focus());
    server.content = "Theirs.\n";
    server.hash = "theirs";
    await release();
    expect(screen.getByText(CHANGED_IN_PLACE)).toBeInTheDocument();
    act(() => screen.getByRole("textbox", { name: "Note body" }).blur());
    page.bump(3);
    await waitFor(async () => expect(await bodyText()).toBe("Theirs.\n"));
    expect(screen.queryByText(CHANGED_IN_PLACE)).not.toBeInTheDocument();
  });

  it("puts no text under the path of a file that took the address", async () => {
    const server = serve();
    keepDraft();
    const reads = holdReads();
    const page = open();
    await waitFor(() => expect(reads.held).toHaveLength(1));
    page.bump(2);
    await waitFor(() => expect(reads.held).toHaveLength(2));
    server.refuse = 503;
    await reads.answer(0);
    server.refuse = null;
    // The same text in another file: no hash would tell the two apart.
    server.path = "Else/Plan";
    await reads.answer(1);
    await draftPause();
    expect(server.content).toBe("As it was.\n");
    expect(loadNoteDraft("v", "Else/Plan")).toBeNull();
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Held.\n");
    expect(
      screen.getByText(/This address now opens a different/),
    ).toBeInTheDocument();
  });

  it("sends it when the note is back some time after the page asked", async () => {
    const server = serve();
    const page = open();
    await editor();
    server.path = "Else/Plan";
    await type("Mine.\n");
    await screen.findByText(/This address now opens a different/);
    page.bump(2);
    await settle();
    expect(server.content).toBe("As it was.\n");
    server.path = "Plan";
    page.bump(3);
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    await heardOfSave();
    expect(await bodyText()).toBe("Mine.\n");
    expect(
      screen.queryByText(/This address now opens a different/),
    ).not.toBeInTheDocument();
  });

  it("does not take the page's own save for a change on disk", async () => {
    const server = serve();
    open();
    await editor();
    press("Source");
    write("Saved.\n");
    const reads = holdReads();
    press("Save");
    await waitFor(() => expect(reads.held).toHaveLength(1));
    const release = hold(server, "beforeAnswer");
    await type("Saved, and on.\n");
    await waitFor(() => expect(server.content).toBe("Saved, and on.\n"));
    await reads.answer(0);
    await release();
    await heardOfSave();
    expect(await bodyText()).toBe("Saved, and on.\n");
    expect(screen.queryByText(CHANGED_IN_PLACE)).not.toBeInTheDocument();
  });

  it("keeps the word of a change when an older read answers after it", async () => {
    const server = serve();
    server.staleRead = true;
    const page = open();
    await editor();
    const body = () => screen.getByRole("textbox", { name: "Note body" });
    const older = hold(server, "beforeRead");
    page.bump(2);
    await settle();
    server.content = "Theirs.\n";
    server.hash = "theirs";
    server.beforeRead = undefined;
    page.bump(3);
    act(() => body().focus());
    await settle();
    expect(screen.getByText(CHANGED_IN_PLACE)).toBeInTheDocument();
    act(() => body().blur());
    await older();
    expect(screen.getByText(CHANGED_IN_PLACE)).toBeInTheDocument();
  });

  it("leaves the draft where it is when the browser stores no other", async () => {
    const server = serve();
    await moveWithUnsavedText(server);
    const release = hold(server, "beforeRead");
    const { setItem } = Storage.prototype;
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(function (
      this: Storage,
      key: string,
      value: string,
    ) {
      if (key.endsWith("New/Plan")) throw new Error("full");
      setItem.call(this, key, value);
    });
    press("Try again");
    await settle();
    server.refuse = 503;
    await release();
    expect(await bodyText()).toBe("Mine.\n");
    expect(loadNoteDraft("v", "Plan")?.content).toBe("Mine.\n");
    expect(screen.getByText(/storing drafts/)).toBeInTheDocument();
  });

  it("stays at the new path when a read from before the Move answers", async () => {
    const server = serve();
    const reads = holdReads();
    const page = open();
    await waitFor(() => expect(reads.held).toHaveLength(1));
    await reads.answer(0);
    await editor();
    page.bump(2);
    await waitFor(() => expect(reads.held).toHaveLength(2));
    server.path = "New/Plan";
    await act(() =>
      page.router.navigate("/v/v/n/plan", {
        replace: true,
        state: { movedFrom: "Plan", movedTo: "New/Plan" },
      }),
    );
    server.away = true;
    await type("Mine.\n");
    await settle();
    server.away = false;
    press("Try again");
    await waitFor(() => expect(reads.held).toHaveLength(3));
    server.refuse = 503;
    await reads.answer(2);
    // Served before the Move.
    server.path = "Plan";
    await reads.answer(1);
    server.path = "New/Plan";
    server.refuse = null;
    press("Try again");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    expect(await bodyText()).toBe("Mine.\n");
    expect(loadNoteDraft("v", "Plan")).toBeNull();
  });

  it("puts no older answer over a newer one", async () => {
    const server = serve();
    server.staleRead = true;
    const page = open();
    await editor();
    const older = hold(server, "beforeRead");
    page.bump(2);
    await settle();
    server.content = "Theirs.\n";
    server.hash = "theirs";
    server.beforeRead = undefined;
    page.bump(3);
    await waitFor(async () => expect(await bodyText()).toBe("Theirs.\n"));
    await older();
    expect(await bodyText()).toBe("Theirs.\n");
  });

  it("sends it after Source when the note came back meanwhile", async () => {
    const server = serve();
    const page = open();
    await editor();
    server.path = "Else/Plan";
    await type("Mine.\n");
    await screen.findByText(/This address now opens a different/);
    press("Source");
    server.content = "Another file.\n";
    server.hash = "else";
    page.bump(2);
    await settle();
    expect(screen.queryByText(CHANGED)).not.toBeInTheDocument();
    server.path = "Plan";
    server.content = "As it was.\n";
    server.hash = "h0";
    page.bump(3);
    await settle();
    press("Cancel");
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    expect(await bodyText()).toBe("Mine.\n");
  });

  it("still knows of the other file when an older read answers", async () => {
    const server = serve();
    const reads = holdReads();
    const page = open();
    await waitFor(() => expect(reads.held).toHaveLength(1));
    await reads.answer(0);
    await editor();
    page.bump(2);
    page.bump(3);
    await waitFor(() => expect(reads.held).toHaveLength(3));
    server.path = "Else/Plan";
    await reads.answer(2);
    // Served before the other file took the address.
    server.path = "Plan";
    await reads.answer(1);
    expect(
      screen.getByText(/This address now opens a different/),
    ).toBeInTheDocument();
  });

  it("does not let an older look at the disk judge a followed Move", async () => {
    const server = serve();
    const page = open();
    await editor();
    server.away = true;
    await type("Mine.\n");
    await settle();
    const reads = holdReads();
    // Not saving, so the revision only has the page look.
    page.bump(2);
    await waitFor(() => expect(reads.held).toHaveLength(1));
    server.away = false;
    server.path = "New/Plan";
    await act(() =>
      page.router.navigate("/v/v/n/plan", {
        replace: true,
        state: { movedFrom: "Plan", movedTo: "New/Plan" },
      }),
    );
    press("Try again");
    await waitFor(() => expect(reads.held).toHaveLength(2));
    await reads.answer(1);
    await waitFor(() => expect(server.content).toBe("Mine.\n"));
    server.path = "Plan";
    server.content = "As it was.\n";
    server.hash = "older";
    await reads.answer(0);
    expect(screen.queryByText(CHANGED_IN_PLACE)).not.toBeInTheDocument();
    expect(
      screen.queryByText(/This address now opens a different/),
    ).not.toBeInTheDocument();
  });
});
