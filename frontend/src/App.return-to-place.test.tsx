// Back and Forward to a note in the live editor (#855). The note page is a
// stand-in: what is tested is when the shell asks it for a place, and when it
// gives one back. The landing itself needs a browser's layout.

import { act, cleanup, render, waitFor } from "@testing-library/react";
import { useImperativeHandle, type Ref } from "react";
import { createMemoryRouter, RouterProvider } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { VaultApp as App } from "./App";
import type { NotePlace, NotePlaceHandle } from "./components/NotePage";
import { discoveryResponse, healthyVault } from "./test/fixtures/vaults";
import { resetVaultCollection } from "./vaults/vaultCollectionStore";

const PLACE: NotePlace = { line: 40, text: "here", offset: -3, tail: false };
const page = {
  answer: "there" as ReturnType<NotePlaceHandle["returnTo"]>,
  place: PLACE as NotePlace | null,
  returnTo: vi.fn<(place: NotePlace) => void>(),
};

vi.mock("./components/NotePage", () => ({
  NotePage: ({ placeRef }: { placeRef?: Ref<NotePlaceHandle> }) => {
    useImperativeHandle(placeRef, () => ({
      read: () => page.place,
      returnTo: (place) => {
        page.returnTo(place);
        return page.answer;
      },
    }));
    return <p>note</p>;
  },
}));

const VAULT = healthyVault("Vault");
const address = (slug: string) => `/v/${VAULT.vault_id}/n/${slug}`;
const frames = (count: number) =>
  act(async () => {
    for (let n = 0; n < count; n += 1) {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    }
  });

async function openApp(from: string[]) {
  const router = createMemoryRouter(
    [
      {
        path: "*",
        element: (
          <App
            startupStatus={{ state: "ready" }}
            onRetryModelSetup={() => {}}
          />
        ),
      },
    ],
    { initialEntries: from },
  );
  const { container } = render(<RouterProvider router={router} />);
  const pane = await waitFor(() => {
    const found = container.querySelector<HTMLElement>(".note-pane");
    expect(found?.textContent).toContain("note");
    return found!;
  });
  return { router, pane };
}

async function scrolledThenLeft(from = address("long")) {
  const { router, pane } = await openApp([from]);
  // jsdom has no layout: a pane too short for the old pixel position.
  pane.scrollTop = 900;
  pane.dispatchEvent(new Event("scroll"));
  await frames(2);
  await act(() => router.navigate(address("other")));
  pane.scrollTop = 0;
  page.returnTo.mockClear();
  return { router, pane };
}

beforeEach(() => {
  page.answer = "there";
  page.place = PLACE;
  page.returnTo.mockClear();
  resetVaultCollection();
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) =>
    String(input).endsWith("/api/v1/vaults")
      ? new Response(JSON.stringify(discoveryResponse([VAULT])))
      : new Response("{}", { status: 404 }),
  );
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Back to a note in the live editor (#855)", () => {
  it("returns to the place, not to the pixel", async () => {
    const { router, pane } = await scrolledThenLeft();
    await act(() => router.navigate(-1));
    await frames(2);
    expect(page.returnTo).toHaveBeenCalledWith(PLACE);
    expect(pane.scrollTop).toBe(0);
  });

  // A search result picked again opens the same note where it stands (#972).
  it("returns to a second entry of the note that never scrolled", async () => {
    const { router, pane } = await scrolledThenLeft();
    await act(() => router.navigate(-1));
    await frames(2);
    pane.dispatchEvent(new Event("wheel"));
    await act(() => router.navigate(`${address("long")}?q=again`));
    await act(() => router.navigate(address("third")));
    page.returnTo.mockClear();
    await act(() => router.navigate(-1));
    await frames(2);
    expect(page.returnTo).toHaveBeenCalledWith(PLACE);
  });

  it("returns to the top of the note from a result further down it", async () => {
    const { router, pane } = await openApp([address("long")]);
    await act(() => router.navigate(`${address("long")}?q=far`));
    pane.scrollTop = 900;
    pane.dispatchEvent(new Event("scroll"));
    await frames(2);
    await act(() => router.navigate(-1));
    await frames(2);
    expect(pane.scrollTop).toBe(0);
    expect(page.returnTo).not.toHaveBeenCalled();
  });

  // As after a reload, which forgets the places: the page lands there itself.
  it("gives an entry it has no place for none from the entry just left", async () => {
    const { router, pane } = await openApp([
      `${address("long")}?q=near`,
      `${address("long")}?q=far`,
    ]);
    pane.scrollTop = 900;
    pane.dispatchEvent(new Event("scroll"));
    await frames(2);
    await act(() => router.navigate(-1));
    await frames(2);
    expect(page.returnTo).not.toHaveBeenCalled();
    expect(pane.scrollTop).toBe(900);
  });

  it("waits for a note that takes longer than two seconds to load", async () => {
    const { router } = await scrolledThenLeft();
    page.answer = "loading";
    const now = vi.spyOn(performance, "now");
    const start = performance.now();
    await act(() => router.navigate(-1));
    await frames(2);
    now.mockReturnValue(start + 1900);
    await frames(2);
    now.mockReturnValue(start + 3800);
    await frames(2);
    page.returnTo.mockClear();
    page.answer = "there";
    await frames(2);
    expect(page.returnTo).toHaveBeenCalledWith(PLACE);
  });

  it.each(["wheel", "touchstart", "pointerdown", "keydown"])(
    "stops at the reader's own %s",
    async (type) => {
      const { router, pane } = await scrolledThenLeft();
      await act(() => router.navigate(-1));
      await frames(2);
      pane.dispatchEvent(
        type === "keydown"
          ? new KeyboardEvent(type, { key: "Shift", bubbles: true })
          : new Event(type, { bubbles: true }),
      );
      page.returnTo.mockClear();
      await frames(3);
      expect(page.returnTo).not.toHaveBeenCalled();
    },
  );

  it("keeps the place when the reader moves on before the note is there", async () => {
    const { router, pane } = await scrolledThenLeft();
    page.answer = "loading";
    page.place = null;
    await act(() => router.navigate(-1));
    // The page is short while the note loads, which scrolls the pane.
    pane.dispatchEvent(new Event("scroll"));
    await frames(2);
    await act(() => router.navigate(1));
    page.answer = "there";
    page.returnTo.mockClear();
    await act(() => router.navigate(-1));
    await frames(2);
    expect(page.returnTo).toHaveBeenCalledWith(PLACE);
  });

  it("leaves an address with a heading to its own jump", async () => {
    const { router } = await scrolledThenLeft(`${address("long")}#part-two`);
    await act(() => router.navigate(-1));
    await frames(2);
    expect(page.returnTo).not.toHaveBeenCalled();
  });

  it("goes by the pixel when no editor shows the note", async () => {
    const { router, pane } = await scrolledThenLeft();
    page.answer = "no-editor";
    Object.defineProperty(pane, "scrollHeight", { value: 5000 });
    await act(() => router.navigate(-1));
    await frames(2);
    expect(pane.scrollTop).toBe(900);
  });
});
