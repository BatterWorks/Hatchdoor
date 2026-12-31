import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";

import { fakeSharing, type SharedVault } from "../../test/sharingServer";
import { SettingsPage } from "../settings/SettingsPage";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

const JOURNAL: SharedVault = { name: "Journal", owner: "nora", grants: {} };
const HOUSE: SharedVault = {
  name: "House",
  owner: "nora",
  grants: { tomas: "read", lotte: "read_write" },
};
const GARDEN: SharedVault = {
  name: "Garden",
  owner: "tomas",
  grants: { wim: "read" },
};
const RECIPES: SharedVault = {
  name: "Recipes",
  owner: null,
  grants: { wim: "read" },
};
const ALL = [JOURNAL, HOUSE, GARDEN, RECIPES];

function Address() {
  const { search } = useLocation();
  return <p data-testid="address">{search}</p>;
}
const show = (address = "") =>
  render(
    <MemoryRouter initialEntries={[`/settings${address}`]}>
      <SettingsPage />
      <Address />
    </MemoryRouter>,
  );
const showVault = async (name: string) => {
  show(`?vault=vault-${name}`);
  await screen.findByRole("heading", { name });
};
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const inDialog = () => within(screen.getByRole("dialog"));
const answer = (name: string) =>
  fireEvent.click(inDialog().getByRole("button", { name }));
const choose = (label: string, value: string) =>
  fireEvent.change(inDialog().getByLabelText(label), { target: { value } });
/** The list of Settings, group by group. */
const index = () => screen.getByRole("complementary").textContent;
const lines = (within: HTMLElement) =>
  [...within.querySelectorAll(".settings-line")].map((line) => {
    const level = line.querySelector("select")?.value;
    return level
      ? `${line.querySelector(".settings-row-label")?.textContent}: ${level}`
      : line.textContent;
  });

describe("the list of Vaults in Settings", () => {
  it("keeps an admin's own and shared Vaults apart from the ones they can't read", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: [
        ...ALL,
        { name: "Choir", owner: "wim", grants: { nora: "read" } },
      ],
    });
    show();
    expect(await screen.findByText("Shared with you")).toBeVisible();
    await screen.findByText("Journal");
    await waitFor(() =>
      expect(index()).toMatch(
        /^Your VaultsJournal7House7Add a VaultShared with youChoir7Show 2 more you can't readYou/,
      ),
    );
    expect(screen.queryByText("Garden")).toBeNull();

    press("Show 2 more you can't read");
    expect(index()).toContain(
      "Hide Vaults you can't readGardenno accessRecipesno accessYou",
    );
    press(/^Garden/);
    expect(screen.getByTestId("address")).toHaveTextContent(
      "?vault=vault-Garden",
    );
    press("Hide Vaults you can't read");
    expect(screen.queryByRole("button", { name: /^Garden/ })).toBeNull();
  });

  it("tells an admin that they can read every Vault", async () => {
    fakeSharing({ viewer: "nora", vaults: [JOURNAL] });
    show();
    expect(
      await screen.findByText("You can read every Vault here"),
    ).toBeVisible();
    expect(screen.queryByText("Shared with you")).toBeNull();
  });

  it("shows someone who is no admin their Vaults, themselves and the people", async () => {
    const server = fakeSharing({ viewer: "tomas", vaults: ALL });
    show();
    await screen.findByText("Garden");
    await waitFor(() =>
      expect(index()).toBe(
        "Your VaultsGarden7Add a VaultShared with youHouse7YouYour sign-in and agent keysThis serverPeople and groups4",
      ),
    );
    // It opens on their first Vault: no setting of the server is theirs to see.
    expect(screen.getByRole("heading", { name: "Garden" })).toBeVisible();
    expect(document.body.textContent).not.toContain("Journal");
    expect(document.body.textContent).not.toContain(".env");
    expect(server.asked.filter((asked) => asked.includes("settings"))).toEqual([
      "GET /api/settings",
    ]);
  });

  it("says when nothing is shared with somebody yet", async () => {
    fakeSharing({ viewer: "wim", vaults: [JOURNAL] });
    show();
    expect(
      await screen.findByText("No Vault is shared with you yet."),
    ).toBeVisible();
    expect(screen.getByText("Add a Vault")).toBeVisible();
    expect(
      screen.getByRole("heading", { name: "Your sign-in and agent keys" }),
    ).toBeVisible();
  });
});

describe("the page of a Vault", () => {
  it("shows its owner whom it is shared with", async () => {
    fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("House");
    expect(
      await screen.findByText(/^Yours · 7 notes · no indexed changes yet$/),
    ).toBeVisible();
    expect(screen.getByText(/^Shared with tomas and lotte\./)).toBeVisible();
    press("Change");
    expect(
      inDialog().getByRole("heading", { name: "Share House" }),
    ).toBeVisible();
  });

  it("offers to share one that is not shared", async () => {
    fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("Journal");
    expect(screen.getByText(/^Not shared with anyone\./)).toBeVisible();
    expect(screen.getByRole("button", { name: "Share it" })).toBeVisible();
  });

  it("lets an admin manage one they can't read, and says so", async () => {
    fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("Garden");
    expect(screen.getByText("tomas owns it")).toBeVisible();
    expect(
      screen.getByText(
        "This Vault isn't shared with you, so you can't read its notes. You can still manage it here.",
      ),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Pause Vault" })).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Rebuild search index" }),
    ).toBeNull();
    // The list opens by itself to show where they are.
    expect(screen.getByRole("button", { name: /^Garden/ })).toBeVisible();
  });

  it("says that the admins look after one without an owner", async () => {
    fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("Recipes");
    expect(screen.getByText("No owner")).toBeVisible();
    expect(
      screen.getByText(
        "Its owner was removed, so the admins look after it. You can't read its notes yet. You can still manage it here.",
      ),
    ).toBeVisible();
    press("Share");
    expect(lines(screen.getByRole("dialog"))[0]).toBe(
      "No ownerThe person who owned this Vault was removed. The admins look after it.",
    );
  });

  it("shows a reader who has access, and nothing to set", async () => {
    fakeSharing({ viewer: "tomas", vaults: ALL });
    await showVault("House");
    expect(
      screen.getByText("You can read these notes. nora shared it with you."),
    ).toBeVisible();
    expect(screen.getByText("Who has access")).toBeVisible();
    const page = document.querySelector<HTMLElement>(".settings-main")!;
    expect(lines(page)).toEqual([
      "noraOwner",
      "tomas (you)Read",
      "lotteHas not signed in yetRead and write",
    ]);
    expect(
      within(page)
        .getAllByRole("button")
        .map((button) => button.textContent),
    ).toEqual(["Leave this Vault"]);
    expect(within(page).queryByRole("textbox")).toBeNull();
  });

  it("lets someone who can change notes rebuild the index and sync", async () => {
    const server = fakeSharing({
      viewer: "tomas",
      vaults: [
        {
          ...HOUSE,
          grants: { tomas: "read_write" },
          summary: { git: "unavailable" },
        },
      ],
    });
    await showVault("House");
    expect(
      screen.getByText(
        "You can read and change these notes. nora shared it with you.",
      ),
    ).toBeVisible();
    expect(
      screen.getByText(/^The last sync of this Vault did not succeed\./),
    ).toBeVisible();
    press("Try again");
    await waitFor(() =>
      expect(server.asked).toContain("POST /api/v1/vaults/vault-House/retry"),
    );
    expect(
      screen.getByRole("button", { name: "Rebuild search index" }),
    ).toBeVisible();
  });
});

describe("sharing a Vault", () => {
  it("adds a person at a level, changes it and shows both", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("Journal");
    press("Share");
    expect(
      inDialog().getByText(
        "Nobody else can open this Vault. Admins can't read it either, unless they give themselves access, and then you see them here.",
      ),
    ).toBeVisible();
    await inDialog().findByLabelText("Person or group");
    choose("Person or group", "person:id-wim");
    choose("Level", "read_write");
    answer("Share");
    await inDialog().findByLabelText("Level for wim");
    choose("Level for wim", "read");
    await waitFor(() => expect(server.sent).toHaveLength(2));
    expect(server.sent).toEqual([
      ["PUT", "Journal", "wim", "read_write"],
      ["PUT", "Journal", "wim", "read"],
    ]);
    await waitFor(() =>
      expect(lines(screen.getByRole("dialog"))).toEqual([
        "nora (you)Owner",
        "wim: read",
      ]),
    );
    // Whoever is in the list is not offered again.
    expect(
      [
        ...inDialog().getByLabelText<HTMLSelectElement>("Person or group")
          .options,
      ].map((option) => option.text),
    ).toEqual(["tomas", "lotte"]);
    answer("Done");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByText(/^Shared with wim\./)).toBeVisible();
  });

  it("asks before it takes somebody out", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("House");
    press("Share");
    fireEvent.click(
      inDialog().getByRole("button", { name: "Stop sharing with tomas" }),
    );
    expect(
      inDialog().getByRole("heading", { name: "Stop sharing with tomas?" }),
    ).toBeVisible();
    expect(
      inDialog().getByText(
        "tomas loses this Vault at once, and so do their agents.",
      ),
    ).toBeVisible();
    expect(server.sent).toEqual([]);
    answer("Stop sharing");
    expect(
      await screen.findByRole("heading", { name: "Share House" }),
    ).toBeVisible();
    expect(server.sent).toEqual([["DELETE", "House", "tomas", null]]);
    expect(lines(screen.getByRole("dialog"))).toEqual([
      "nora (you)Owner",
      "lotte: read_write",
    ]);
  });

  it("says why it was refused", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("Journal");
    press("Share");
    await inDialog().findByLabelText("Person or group");
    server.refusal = { code: "person_not_found", error: "Nobody has that ID." };
    answer("Share");
    expect(await inDialog().findByRole("alert")).toHaveTextContent(
      "Nobody has that ID.",
    );
    server.refusal = { code: "vault_not_found", message: "No such Vault." };
    answer("Share");
    await waitFor(() =>
      expect(inDialog().getByRole("alert")).toHaveTextContent("No such Vault."),
    );
  });

  it("sends an admin who is alone to the people", async () => {
    fakeSharing({ viewer: "nora", vaults: [JOURNAL], people: ["nora"] });
    await showVault("Journal");
    press("Share");
    expect(
      await inDialog().findByText(
        /^You are the only person on this server, so there is nobody to share with yet\./,
      ),
    ).toBeVisible();
    answer("Add a person");
    expect(screen.getByTestId("address")).toHaveTextContent("?page=people");
  });
});

describe("an admin and a Vault of somebody else", () => {
  it("gives them access in a step of its own", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("Garden");
    press("Give yourself access");
    expect(
      inDialog().getByRole("heading", {
        name: "Give yourself access to Garden",
      }),
    ).toBeVisible();
    expect(
      inDialog().getByText(
        "It joins your search, your explorer and your agents. tomas sees you in the list of who has access.",
      ),
    ).toBeVisible();
    fireEvent.click(inDialog().getByRole("button", { name: "Read and write" }));
    answer("Give yourself access");
    expect(await screen.findByRole("status")).toHaveTextContent(
      "You can read and change Garden now. tomas sees you in the list of who has access.",
    );
    expect(server.sent).toEqual([["PUT", "Garden", "nora", "read_write"]]);
    expect(screen.getByText(/^Shared with wim and nora\./)).toBeVisible();
    expect(index()).toContain("Shared with youGarden7");
  });
});

describe("removing a person", () => {
  it("names the Vaults that lose their owner", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: [...ALL, { name: "Shed", owner: "tomas", grants: {} }],
    });
    show("?page=people&person=id-tomas");
    await screen.findByRole("heading", { name: "tomas" });
    await screen.findByText("Show 3 more you can't read");
    press("Remove tomas");
    expect(
      inDialog().getByText(
        "These Vaults lose their owner, and the admins look after them from then on:",
      ),
    ).toBeVisible();
    expect(
      inDialog()
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual(["Garden: shared with wim", "Shed: not shared with anyone"]);
  });
});

describe("an address of a Vault the reader cannot open", () => {
  it("says so instead of loading for good", async () => {
    fakeSharing({ viewer: "tomas", vaults: [GARDEN] });
    show("?vault=nowhere");
    expect(
      await screen.findByText(
        "This Vault is not shared with you, or it was disconnected.",
      ),
    ).toBeVisible();
    expect(screen.queryByText("Loading Vault…")).toBeNull();
  });

  it("looks for a Vault that was only just added before saying so", async () => {
    const server = fakeSharing({ viewer: "tomas", vaults: [GARDEN] });
    // The list the page opens on is from before the Vault was added.
    const answer = vi.mocked(fetch).getMockImplementation()!;
    let reads = 0;
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).endsWith("/api/v1/vaults") && (reads += 1) > 1) {
        server.vaults = ALL;
        await held;
      }
      return answer(input, init);
    });
    show("?vault=vault-House");
    await waitFor(() => expect(reads).toBe(2));
    expect(screen.getByText("Loading Vault…")).toBeVisible();
    release();
    expect(await screen.findByRole("heading", { name: "House" })).toBeVisible();
  });
});

describe("leaving a Vault", () => {
  it("asks first, then shows the next one", async () => {
    const server = fakeSharing({ viewer: "tomas", vaults: ALL });
    await showVault("House");
    press("Leave this Vault");
    expect(
      inDialog().getByRole("heading", { name: "Leave House?" }),
    ).toBeVisible();
    expect(
      inDialog().getByText(
        "You and your agents lose it at once. nora can share it with you again.",
      ),
    ).toBeVisible();
    answer("Leave");
    expect(
      await screen.findByRole("heading", { name: "Garden" }),
    ).toBeVisible();
    expect(server.sent).toEqual([["DELETE", "House", "tomas", null]]);
    expect(screen.getByRole("status")).toHaveTextContent("You left House.");
    expect(screen.queryByText("Shared with you")).toBeNull();
  });

  it("says so on the page Settings opened by itself, too", async () => {
    fakeSharing({ viewer: "wim", vaults: [GARDEN, RECIPES] });
    show();
    await screen.findByRole("heading", { name: "Garden" });
    press("Leave this Vault");
    answer("Leave");
    expect(
      await screen.findByRole("heading", { name: "Recipes" }),
    ).toBeVisible();
    expect(screen.getByRole("status")).toHaveTextContent("You left Garden.");
  });

  it("says so on their own page when it was the last one", async () => {
    fakeSharing({ viewer: "wim", vaults: [GARDEN] });
    show();
    await screen.findByRole("heading", { name: "Garden" });
    press("Leave this Vault");
    answer("Leave");
    expect(await screen.findByText("You left Garden.")).toBeVisible();
    expect(screen.queryByRole("heading", { name: "Garden" })).toBeNull();
  });

  it("says so when somebody else took them out", async () => {
    const server = fakeSharing({ viewer: "tomas", vaults: ALL });
    await showVault("House");
    server.vaults = [GARDEN];
    fireEvent(window, new Event("online"));
    expect(
      await screen.findByText(
        "House is no longer shared with you, or it was disconnected. Its notes are untouched.",
      ),
    ).toBeVisible();
  });
});

describe("a group on a Vault", () => {
  const GROUPS = { Household: ["nora", "tomas", "lotte"], Allotment: [] };
  const PAPERS: SharedVault = {
    name: "Papers",
    owner: "nora",
    grants: { tomas: "read", wim: "read" },
    groups: { Household: "read_write" },
  };

  it("is offered before the people, and given like to a person", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [PAPERS],
      groups: GROUPS,
    });
    await showVault("Papers");
    expect(
      screen.getByText(/^Shared with tomas, wim and Household\./),
    ).toBeVisible();
    press("Share");
    const box = await inDialog().findByLabelText("Person or group");
    expect(
      [...box.querySelectorAll("optgroup")].map(
        (part) => `${part.label}: ${part.textContent}`,
      ),
    ).toEqual(["Groups: Allotment", "People: lotte"]);
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "Can read and write anyway, through Household",
    );
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "group Householdnora (you), tomas and lotte",
    );
    answer("Share");
    expect(
      await inDialog().findByText("Nobody is in this group yet"),
    ).toBeVisible();
    choose("Level for Allotment", "read_write");
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["PUT", "Papers", "Allotment", "read"],
        ["PUT", "Papers", "Allotment", "read_write"],
      ]),
    );
  });

  it("lists who loses the Vault before its share ends", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [PAPERS],
      groups: GROUPS,
    });
    await showVault("Papers");
    press("Share");
    answer("Stop sharing with Household");
    expect(inDialog().getByRole("listitem")).toHaveTextContent(
      "Papers: lotte loses it; tomas drops to Read",
    );
    answer("Stop sharing");
    await waitFor(() => expect(server.vaults[0].groups).toEqual({}));
    expect(
      await inDialog().findByRole("heading", { name: "Share Papers" }),
    ).toBeVisible();
  });

  it("still lets in somebody whose own share ends, and says so", async () => {
    fakeSharing({ viewer: "nora", vaults: [PAPERS], groups: GROUPS });
    await showVault("Papers");
    press("Share");
    answer("Stop sharing with tomas");
    expect(
      inDialog().getByText(
        "tomas still gets in through Household, at read and write. To keep them out, stop sharing with Household too.",
      ),
    ).toBeVisible();
  });

  it("can be shared with by somebody who is alone on the server", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: [JOURNAL],
      people: ["nora"],
      groups: { Family: [] },
    });
    await showVault("Journal");
    press("Share");
    expect(
      await inDialog().findByRole("option", { name: "Family" }),
    ).toBeVisible();
  });

  it("is named to somebody it still lets in once they left", async () => {
    const server = fakeSharing({
      viewer: "tomas",
      vaults: [PAPERS],
      groups: GROUPS,
    });
    await showVault("Papers");
    expect(
      screen.getByText(
        "You can read and change these notes. nora shared it with you, and you also get in through Household.",
      ),
    ).toBeVisible();
    press("Leave this Vault");
    expect(
      inDialog().getByText(
        "You still reach this Vault through Household, at read and write. To leave it fully, ask an admin to take you out of the group.",
      ),
    ).toBeVisible();
    answer("Leave");
    expect(
      await screen.findByText("You still reach Papers through Household."),
    ).toBeVisible();
    expect(server.sent).toEqual([["DELETE", "Papers", "tomas", null]]);
    // Only the group is left, and nobody leaves that by themselves.
    expect(
      screen.getByText(
        "You can read and change these notes. You get in through Household.",
      ),
    ).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Leave this Vault" }),
    ).toBeNull();
    expect(
      screen.getByText(/^You reach this Vault through Household, so you/),
    ).toBeVisible();
  });
});

describe("a Vault without an owner", () => {
  it("tells a reader of their own share first, with the group beside it", async () => {
    fakeSharing({
      viewer: "wim",
      vaults: [
        {
          ...RECIPES,
          grants: { wim: "read_write" },
          groups: { Choir: "read" },
        },
      ],
      groups: { Choir: ["wim"] },
    });
    await showVault("Recipes");
    expect(
      await screen.findByText(
        "You can read and change these notes. It is shared with you, and you also get in through Choir. Its owner was removed, so the admins look after it.",
      ),
    ).toBeVisible();
  });
});
