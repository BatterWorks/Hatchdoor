import {
  act,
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

const HOUSE: SharedVault = {
  name: "House",
  owner: "nora",
  grants: { wim: "read" },
  groups: { Household: "read_write" },
};
const GARDEN: SharedVault = {
  name: "Garden",
  owner: "tomas",
  grants: {},
  groups: { Household: "read_write" },
};
const GROUPS = {
  Household: ["nora", "tomas", "lotte"],
  Allotment: [],
};

function Address() {
  const { search } = useLocation();
  return <p data-testid="address">{search}</p>;
}
const show = (address: string) =>
  render(
    <MemoryRouter initialEntries={[`/settings${address}`]}>
      <SettingsPage />
      <Address />
    </MemoryRouter>,
  );
const showGroup = async (name: string) => {
  show(`?page=people&group=group-${name}`);
  await screen.findByRole("heading", { name });
  // The Vaults come after the people.
  await waitFor(() => expect(screen.queryByText("Loading…")).toBeNull());
};
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const inDialog = () => within(screen.getByRole("dialog"));
const answer = (name: string) =>
  fireEvent.click(inDialog().getByRole("button", { name }));
const type = (value: string) =>
  fireEvent.change(inDialog().getByRole("textbox"), { target: { value } });
const lines = () =>
  [...document.querySelectorAll(".is-part .settings-line")].map(
    (line) => line.textContent,
  );
const address = () => screen.getByTestId("address").textContent;

describe("the list of groups", () => {
  it("shows who is in each, what it opens, and each person's groups", async () => {
    fakeSharing({ viewer: "nora", vaults: [HOUSE, GARDEN], groups: GROUPS });
    show("?page=people");
    await waitFor(() =>
      expect(lines()).toContain(
        "Householdnora (you), tomas and lotte · Opens House and Garden",
      ),
    );
    expect(lines()).toContain("AllotmentNobody yet");
    expect(lines()).toContain("tomasIn Household");
    press("Allotment");
    expect(address()).toBe("?page=people&group=group-Allotment");
    expect(
      screen.getByText(
        "Nobody is in this group yet. It can already be given Vaults.",
      ),
    ).toBeVisible();
    expect(
      screen.getByText(
        "None yet. Share a Vault with Allotment from the Vault itself.",
      ),
    ).toBeVisible();
  });

  it("says what a group is for while there is none, and has no table for one person", async () => {
    fakeSharing({ viewer: "nora", vaults: [HOUSE], people: ["nora"] });
    show("?page=people");
    expect(await screen.findByText(/^No groups yet\. With/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Add a group" })).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Who can open what" }),
    ).toBeNull();
  });

  it("shows someone who is no admin the same without a button to change it", async () => {
    fakeSharing({ viewer: "wim", vaults: [HOUSE, GARDEN], groups: GROUPS });
    show("?page=people");
    await waitFor(() =>
      expect(lines()).toContain("Householdnora, tomas and lotte · Opens House"),
    );
    expect(document.body.textContent).not.toContain("Garden");
    expect(
      screen.queryByRole("button", { name: /^Add a (person|group)/ }),
    ).toBeNull();
    press("Household");
    await screen.findByRole("heading", { name: "Household" });
    for (const name of [/^Take/, "Rename", "Remove group", "Add to group"]) {
      expect(screen.queryByRole("button", { name })).toBeNull();
    }
    expect(document.body.textContent).not.toContain("Garden");
  });
});

describe("a group", () => {
  it("is added with people in it, unless the name is taken", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [HOUSE],
      groups: GROUPS,
    });
    show("?page=people");
    fireEvent.click(await screen.findByRole("button", { name: "Add a group" }));
    answer("Add group");
    expect(inDialog().getByRole("alert")).toHaveTextContent("Type a name.");
    expect(server.sent).toEqual([]);

    server.refusal = {
      code: "group_name_taken",
      error: "There is already a group called Choir.",
    };
    type("Choir");
    answer("wim");
    answer("tomas");
    answer("tomas");
    expect(inDialog().getByRole("button", { name: "wim" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    answer("Add group");
    expect(
      await inDialog().findByText("There is already a group called Choir."),
    ).toBeVisible();

    server.refusal = null;
    answer("Add group");
    // Its own page opens and says so.
    await screen.findByRole("heading", { name: "Choir" });
    expect(address()).toBe("?page=people&group=group-Choir");
    expect(
      screen.getByText(
        "Choir was added. Share a Vault with it to give everyone in it access.",
      ),
    ).toBeVisible();
    expect(server.sent.at(-1)).toEqual([
      "POST",
      "groups",
      { name: "Choir", person_ids: ["id-wim"] },
    ]);
    expect(lines()).toEqual(["wimTake out"]);
  });

  it("says what somebody taken out loses, and takes it back with Undo", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [HOUSE, GARDEN],
      groups: GROUPS,
    });
    await showGroup("Household");
    await screen.findByRole("button", { name: "Garden" });
    press("Take lotte out");
    expect(
      await screen.findByText(
        "lotte is out of Household and can no longer open House and Garden.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Take lotte out" })).toBeNull();

    press("Undo");
    expect(
      await screen.findByRole("button", { name: "Take lotte out" }),
    ).toBeVisible();
    expect(server.groups.Household).toContain("lotte");
    await waitFor(() =>
      expect(screen.queryByText(/lotte is out of/)).toBeNull(),
    );
  });

  it("takes somebody in from its own page and from theirs", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [HOUSE],
      groups: GROUPS,
    });
    await showGroup("Household");
    expect(screen.getByLabelText("Person to add")).toHaveValue("id-wim");
    press("Add to group");
    expect(await screen.findByText("wim is in Household now.")).toBeVisible();

    press("‹ People and groups");
    press("tomas");
    const chip = screen.getByRole("button", { name: "Allotment" });
    expect(chip).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("button", { name: "Household" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    fireEvent.click(chip);
    expect(await screen.findByText("tomas is in Allotment now.")).toBeVisible();
    expect(server.groups).toEqual({
      Household: ["nora", "tomas", "lotte", "wim"],
      Allotment: ["tomas"],
    });
  });

  it("keeps its people and its Vaults under a new name, capitals and all", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [HOUSE],
      groups: GROUPS,
    });
    await showGroup("Household");
    press("Rename");
    type("Our House");
    answer("Rename");
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["PUT", "groups/group-Household/name", { name: "Our House" }],
      ]),
    );
  });

  it("lists who loses what before it goes", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [
        { ...HOUSE, grants: { tomas: "read", wim: "read" } },
        GARDEN,
        { name: "Journal", owner: "nora", grants: {} },
      ],
      groups: GROUPS,
    });
    await showGroup("Household");
    await screen.findByRole("button", { name: "Garden" });
    press("Remove group");
    expect(
      inDialog()
        .getAllByRole("listitem")
        .map((item) => item.textContent),
    ).toEqual([
      "House: lotte loses it; tomas drops to Read",
      "Garden: nora and lotte lose it",
    ]);
    answer("Remove group");
    expect(await screen.findByText("Household was removed.")).toBeVisible();
    expect(server.groups).toEqual({ Allotment: [] });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Add a person" })).toBeVisible();
  });

  it("is not removed while nobody can say who would lose what", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [HOUSE],
      groups: GROUPS,
    });
    server.vaultsAway = true;
    await showGroup("Household");
    await screen.findByText("Could not read the list of Vaults.");
    press("Remove group");
    expect(
      inDialog().getByText(/this can't say who would lose one/),
    ).toBeVisible();
    answer("Remove group");
    expect(await inDialog().findByText(/^Nothing was removed,/)).toBeVisible();
    expect(server.sent).toEqual([]);

    server.vaultsAway = false;
    answer("Try again");
    expect(await inDialog().findByRole("listitem")).toHaveTextContent(
      "House: tomas and lotte lose it",
    );
  });

  it("loses two people taken out one right after the other", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [HOUSE],
      groups: GROUPS,
    });
    await showGroup("Household");
    await screen.findByRole("button", { name: "House" });
    press("Take lotte out");
    press("Take tomas out");
    expect(
      await screen.findByText(
        "tomas is out of Household and can no longer open House.",
      ),
    ).toBeVisible();
    expect(server.groups.Household).toEqual(["nora"]);
  });

  it("puts one back before it takes the next out", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: [HOUSE],
      groups: GROUPS,
    });
    await showGroup("Household");
    await screen.findByRole("button", { name: "House" });
    press("Take lotte out");
    await screen.findByText(/^lotte is out of Household/);
    let letGo = () => {};
    server.held = new Promise((resolve) => (letGo = resolve));
    press("Undo");
    press("Take tomas out");
    await waitFor(() => expect(server.sent).toHaveLength(2));
    await act(() => new Promise((resolve) => setTimeout(resolve, 30)));
    expect(server.sent).toHaveLength(2);
    letGo();
    expect(await screen.findByText(/^tomas is out of Household/)).toBeVisible();
    expect(server.sent.map(([method, url]) => `${method} ${url}`)).toEqual([
      "DELETE groups/group-Household/people/id-lotte",
      "PUT groups/group-Household/people/id-lotte",
      "DELETE groups/group-Household/people/id-tomas",
    ]);
    expect(screen.getByRole("button", { name: "Undo" })).toBeVisible();
  });

  it("leaves no way back to the table once it is removed", async () => {
    fakeSharing({ viewer: "nora", vaults: [HOUSE], groups: GROUPS });
    show("?page=people&group=group-Allotment&from=access");
    await screen.findByRole("button", { name: "‹ Who can open what" });
    press("Remove group");
    answer("Remove group");
    await screen.findByText("Allotment was removed.");
    press("wim");
    expect(
      await screen.findByRole("button", { name: "‹ People and groups" }),
    ).toBeVisible();
  });

  it("is added without somebody who was removed meanwhile", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: [HOUSE] });
    show("?page=people");
    fireEvent.click(await screen.findByRole("button", { name: "Add a group" }));
    type("Choir");
    answer("wim");
    answer("tomas");
    server.people = ["nora", "tomas"];
    server.refusal = { code: "person_not_found", error: "They are gone." };
    answer("Add group");
    await inDialog().findByText("They are gone.");
    server.refusal = null;
    answer("Add group");
    await waitFor(() =>
      expect(server.sent.at(-1)).toEqual([
        "POST",
        "groups",
        { name: "Choir", person_ids: ["id-tomas"] },
      ]),
    );
  });

  it("does not claim to open nothing to somebody who can't open it", async () => {
    fakeSharing({
      viewer: "wim",
      vaults: [{ ...GARDEN, groups: { Household: "read" } }],
      groups: GROUPS,
    });
    await showGroup("Household");
    expect(await screen.findByText("None that you can open.")).toBeVisible();
  });

  it("says that nobody loses anything by one that opens nothing", async () => {
    fakeSharing({ viewer: "nora", vaults: [HOUSE], groups: GROUPS });
    await showGroup("Allotment");
    press("Remove group");
    expect(inDialog().getByText("Nobody loses a Vault by this.")).toBeVisible();
  });
});

describe("a person's page", () => {
  it("lists the Vaults they reach, each with the way in that counts", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: [
        { ...HOUSE, grants: { tomas: "read" } },
        GARDEN,
        { name: "Scores", owner: "wim", grants: { tomas: "read" } },
        { name: "Letters", owner: "wim", grants: {} },
      ],
      groups: GROUPS,
    });
    show("?page=people&person=id-tomas");
    expect(await screen.findByText("Vaults they reach")).toBeVisible();
    await waitFor(() =>
      expect(lines().slice(-3)).toEqual([
        "HouseThrough HouseholdRead and write",
        "GardenOwner",
        "ScoresShared with them directlyRead",
      ]),
    );
  });

  it("shows someone who is no admin only what both of them reach", async () => {
    fakeSharing({ viewer: "wim", vaults: [HOUSE, GARDEN], groups: GROUPS });
    show("?page=people&person=id-tomas");
    expect(await screen.findByText("Vaults you both reach")).toBeVisible();
    await waitFor(() =>
      expect(lines()).toEqual([
        "GroupsHousehold",
        "HouseThrough HouseholdRead and write",
      ]),
    );
  });
});
