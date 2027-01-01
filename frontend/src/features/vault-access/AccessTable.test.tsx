import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { useState } from "react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { WriteNotice } from "../../components/WriteNotice";
import type { WriteNoticeState } from "../../hooks/useWriteMode";
import { fakeSharing, type SharedVault } from "../../test/sharingServer";
import { refreshVaultCollection } from "../../vaults";
import { SettingsPage } from "../settings/SettingsPage";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

const HOUSE: SharedVault = {
  name: "House",
  owner: "nora",
  grants: { tomas: "read", wim: "read" },
  groups: { Household: "read_write" },
};
const GARDEN: SharedVault = { name: "Garden", owner: "tomas", grants: {} };
const JOURNAL: SharedVault = { name: "Journal", owner: "nora", grants: {} };
const GROUPS = { Household: ["tomas", "lotte"], Allotment: [] };

/** The app's own corner card, with the page that uses it. */
function App() {
  const { search } = useLocation();
  const [notice, setNotice] = useState<WriteNoticeState | null>(null);
  return (
    <>
      <WriteNotice
        warnings={[]}
        notice={notice}
        onDismiss={() => setNotice(null)}
      />
      <SettingsPage
        card={{
          show: (message, action) =>
            setNotice(message === null ? null : { message, action }),
          close: () => setNotice(null),
        }}
      />
      <p data-testid="address">{search}</p>
    </>
  );
}

async function showTable(
  viewer: string,
  vaults = [HOUSE, GARDEN, JOURNAL],
  groups: Record<string, string[]> = GROUPS,
) {
  const server = fakeSharing({ viewer, vaults, groups });
  render(
    <MemoryRouter initialEntries={["/settings?page=access"]}>
      <App />
    </MemoryRouter>,
  );
  await screen.findByRole("table");
  return server;
}
const rows = () =>
  [...document.querySelectorAll("tr")].map((row) =>
    [...row.children].map((cell) => cell.textContent).join(" | "),
  );
const square = (name: string | RegExp) => screen.getByRole("button", { name });
const items = () =>
  screen
    .getAllByRole("menuitemradio")
    .map(
      (item) =>
        `${item.getAttribute("aria-checked") === "true" ? "> " : ""}${item.textContent}`,
    );
const pick = (name: string) =>
  fireEvent.click(screen.getByRole("menuitemradio", { name }));
const card = () =>
  [...document.querySelectorAll(".write-notice-messages")]
    .map((each) => each.textContent)
    .join();
const address = () => screen.getByTestId("address").textContent;

describe("the table", () => {
  it("shows an admin everyone and every Vault, the ones they can't read apart", async () => {
    await showTable("nora");
    expect(rows()).toEqual([
      " | Vaults you can read | Vaults you can't read",
      " | House | Journal | Garden",
      "Groups",
      "Household2 people | Read and write | · | ·",
      "Allotmentempty | · | · | ·",
      "People",
      expect.stringMatching(/^nora \(you\)admin \| Owner.* \| Owner.* \| ·$/),
      expect.stringMatching(
        /^tomas \| Read and writevia Household \| · \| Owner/,
      ),
      "wim | Read | · | ·",
      "lotteinvited | Read and writevia Household | · | ·",
    ]);
    // What belongs to an owner is not the table's to change.
    expect(screen.queryByRole("button", { name: /owner$/ })).toBeNull();
    expect(screen.queryByRole("complementary")).toBeNull();
  });

  it("shows someone who is no admin what they can open, and lets them change their own", async () => {
    await showTable("tomas");
    expect(rows().slice(0, 2)).toEqual([
      " | Your Vaults | Shared with you",
      " | Garden | House",
    ]);
    expect(document.body.textContent).not.toContain("Journal");
    const squares = screen
      .getAllByRole("button", { expanded: false })
      .map((button) => button.getAttribute("aria-label"));
    expect(squares).toHaveLength(5);
    expect(squares.every((label) => label?.includes("Garden"))).toBe(true);
    // Another's Vault opens its page, and theirs the window that shares it.
    fireEvent.click(square("House"));
    expect(address()).toBe("?vault=vault-House&from=access");
    fireEvent.click(
      await screen.findByRole("button", { name: "‹ Who can open what" }),
    );
    fireEvent.click(await screen.findByRole("button", { name: "Garden" }));
    expect(screen.getByRole("dialog", { name: "Share Garden" })).toBeVisible();
  });

  it("is told apart from a page with nothing to show", async () => {
    fakeSharing({ viewer: "wim", vaults: [JOURNAL] });
    render(
      <MemoryRouter initialEntries={["/settings?page=access"]}>
        <App />
      </MemoryRouter>,
    );
    expect(
      await screen.findByText("No Vault is shared with you yet."),
    ).toBeVisible();
  });

  it("does not pass for empty while the Vaults can't be read", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: [HOUSE] });
    server.vaultsAway = true;
    render(
      <MemoryRouter initialEntries={["/settings?page=access"]}>
        <App />
      </MemoryRouter>,
    );
    const alert = await screen.findByText(/Could not read the list of Vaults/);
    expect(document.body.textContent).not.toContain("There is no Vault");
    server.vaultsAway = false;
    const again = within(alert).getByRole("button", { name: "Try again" });
    again.focus();
    fireEvent.click(again);
    expect(await screen.findByRole("table")).toBeVisible();
    await waitFor(() =>
      expect(
        screen.getByRole("heading", { name: "Who can open what" }),
      ).toHaveFocus(),
    );
  });

  it("leads to a page and back", async () => {
    await showTable("nora");
    fireEvent.click(square("Household"));
    expect(address()).toBe("?page=people&group=group-Household&from=access");
    fireEvent.click(await screen.findByRole("button", { name: "House" }));
    expect(address()).toBe("?vault=vault-House&from=access");
    fireEvent.click(
      await screen.findByRole("button", { name: "‹ Who can open what" }),
    );
    expect(await screen.findByRole("table")).toBeVisible();
    fireEvent.click(square("‹ People and groups"));
    expect(address()).toBe("?page=people");
    fireEvent.click(await screen.findByRole("button", { name: "wim" }));
    fireEvent.click(square("‹ People and groups"));
    expect(address()).toBe("?page=people");
  });
});

describe("a square", () => {
  it("changes a grant at once, says who lost what, and Undo puts it back", async () => {
    const server = await showTable("nora");
    fireEvent.click(square("Household, House: read and write"));
    expect(items()).toEqual(["No access", "Read", "> Read and write"]);
    pick("No access");
    await waitFor(() =>
      expect(card()).toBe(
        "No longer shared with Household. lotte can no longer open House. tomas can only read it now.",
      ),
    );
    expect(screen.queryByRole("menu")).toBeNull();
    expect(square("lotte, House: no access")).toBeVisible();
    expect(square("tomas, House: read")).toBeVisible();

    fireEvent.click(square("Undo"));
    expect(
      await screen.findByRole("button", {
        name: "tomas, House: read and write, through Household",
      }),
    ).toBeVisible();
    await waitFor(() => expect(card()).toBe(""));
    expect(server.vaults[0]).toEqual(HOUSE);
    expect(server.sent).toEqual([
      ["DELETE", "House", "Household", null],
      ["PUT", "House", "Household", "read_write"],
    ]);
  });

  it("says that a group lets them in, too", async () => {
    await showTable("nora");
    fireEvent.click(square("tomas, House: read and write, through Household"));
    expect(items()).toEqual([
      "Only through Household",
      "> Read",
      "Read and write",
    ]);
    expect(
      screen.getByText(
        "Also gets read and write through Household. The higher one counts.",
      ),
    ).toBeVisible();
    pick("Only through Household");
    await waitFor(() =>
      expect(card()).toBe("tomas still gets into House through Household."),
    );
  });

  it("gives access where there was none, and sends nothing for the same level", async () => {
    const server = await showTable("nora");
    fireEvent.click(square("wim, House: read"));
    pick("Read");
    expect(server.sent).toEqual([]);
    expect(card()).toBe("");

    fireEvent.click(square("wim, Garden: no access"));
    pick("Read and write");
    await waitFor(() =>
      expect(card()).toBe("wim can read and change Garden now."),
    );
    fireEvent.click(square("Undo"));
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["PUT", "Garden", "wim", "read_write"],
        ["DELETE", "Garden", "wim", null],
      ]),
    );
  });

  it("closes with Escape and a press elsewhere, and works with the arrows", async () => {
    await showTable("nora");
    const wim = square("wim, House: read");
    fireEvent.click(wim);
    expect(screen.getByRole("menuitemradio", { name: "Read" })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(
      screen.getByRole("menuitemradio", { name: "No access" }),
    ).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(screen.queryByRole("menu")).toBeNull();
    expect(wim).toHaveFocus();
    fireEvent.click(wim);
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    fireEvent.click(wim);
    fireEvent.click(wim);
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("says why nothing changed, and Undo leaves a later change alone", async () => {
    const server = await showTable("nora");
    server.refusal = { code: "vault_not_found", message: "It is gone." };
    fireEvent.click(square("wim, House: read"));
    pick("Read and write");
    await waitFor(() => expect(card()).toBe("It is gone."));
    expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();

    server.refusal = null;
    fireEvent.click(square("wim, House: read"));
    pick("Read and write");
    await waitFor(() =>
      expect(card()).toBe("wim can read and change House now."),
    );
    const undo = square("Undo");
    // Somebody else ended it meanwhile, and the table heard of it.
    server.vaults = [{ ...HOUSE, grants: { tomas: "read" } }, GARDEN];
    await act(() => refreshVaultCollection());
    fireEvent.click(undo);
    await waitFor(() =>
      expect(card()).toMatch(/^This was changed again since/),
    );
    expect(server.sent.at(-1)).toEqual(["PUT", "House", "wim", "read_write"]);
  });

  it("counts somebody who came into the group meanwhile", async () => {
    const server = await showTable("nora");
    server.groups = { ...GROUPS, Household: ["tomas", "lotte", "nora", "wim"] };
    await act(() => refreshVaultCollection());
    await waitFor(() =>
      expect(rows()[3]).toMatch(/^Household4 people \| Read and write/),
    );
    fireEvent.click(square("Household, House: read and write"));
    pick("Read");
    await waitFor(() =>
      expect(card()).toBe(
        "Household can only read House now. That counts for tomas, wim and lotte.",
      ),
    );
  });

  /** Hold back the end of each change until the answer is called. */
  const hold = (server: ReturnType<typeof fakeSharing>) => {
    let letGo = () => {};
    server.held = new Promise((resolve) => (letGo = resolve));
    return () => letGo();
  };

  it("counts also while the one before it is being saved, and when the reader goes on", async () => {
    const server = await showTable("nora");
    const letGo = hold(server);
    fireEvent.click(square("wim, House: read"));
    pick("No access");
    fireEvent.click(square(/^wim, House/));
    pick("Read");
    fireEvent.click(square("Household"));
    letGo();
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["DELETE", "House", "wim", null],
        ["PUT", "House", "wim", "read"],
      ]),
    );
    expect(card()).toBe("");
  });

  it("keeps its card when an older one is undone meanwhile", async () => {
    const server = await showTable("nora");
    fireEvent.click(square("wim, House: read"));
    pick("No access");
    await waitFor(() => expect(card()).toBe("wim can no longer open House."));
    const letGo = hold(server);
    fireEvent.click(square("wim, Garden: no access"));
    pick("Read");
    fireEvent.click(square("Undo"));
    letGo();
    await screen.findByRole("button", { name: "wim, House: read" });
    expect(server.sent).toEqual([
      ["DELETE", "House", "wim", null],
      ["PUT", "Garden", "wim", "read"],
      ["PUT", "House", "wim", "read"],
    ]);
    await act(() => new Promise((resolve) => setTimeout(resolve, 20)));
    expect(card()).toBe("wim can read Garden now.");
  });

  it("is given again when the table could not be read after it was ended", async () => {
    const server = await showTable("nora");
    server.vaultsAway = true;
    fireEvent.click(square("wim, House: read"));
    pick("No access");
    await waitFor(() => expect(card()).toBe("wim can no longer open House."));
    // The table still shows what they had, and can't be worked out from.
    fireEvent.click(square("wim, House: read"));
    pick("Read");
    await waitFor(() =>
      expect(card()).toMatch(/^Could not read who can open House now/),
    );
    expect(server.sent).toHaveLength(1);
    server.vaultsAway = false;
    fireEvent.click(square("wim, House: read"));
    pick("Read");
    await waitFor(() => expect(card()).toBe("wim can read House now."));
    expect(server.vaults[0]).toEqual(HOUSE);
  });

  it("is taken back also when the table could not be read again", async () => {
    const server = await showTable("nora");
    server.vaultsAway = true;
    fireEvent.click(square("wim, House: read"));
    pick("No access");
    await waitFor(() => expect(card()).toBe("wim can no longer open House."));
    server.vaultsAway = false;
    fireEvent.click(square("Undo"));
    await waitFor(() => expect(card()).toBe(""));
    expect(server.vaults[0]).toEqual(HOUSE);
  });

  it("takes the card along when the reader goes on", async () => {
    await showTable("nora");
    fireEvent.click(square("wim, House: read"));
    pick("Read and write");
    await waitFor(() => expect(card()).not.toBe(""));
    fireEvent.click(square("Household"));
    await screen.findByRole("heading", { name: "Household" });
    expect(card()).toBe("");
  });
});

describe("the way in", () => {
  it("is on the page of people, once there is something to compare", async () => {
    fakeSharing({ viewer: "wim", vaults: [HOUSE], groups: GROUPS });
    render(
      <MemoryRouter initialEntries={["/settings?page=people"]}>
        <App />
      </MemoryRouter>,
    );
    fireEvent.click(
      await screen.findByRole("button", { name: "Who can open what" }),
    );
    expect(address()).toBe("?page=access");
    const table = await screen.findByRole("table");
    expect(within(table).queryByRole("button", { name: /, House/ })).toBeNull();
  });
});
