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

import { RIGHT_CODE } from "../../test/peopleServer";
import { fakeSharing, type SharedVault } from "../../test/sharingServer";
import { SettingsPage } from "../settings/SettingsPage";
import type { RemovedVault } from "./removedVaults";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

const HOUSE: SharedVault = {
  name: "House",
  owner: "nora",
  grants: { tomas: "read" },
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
const ALL = [HOUSE, GARDEN, RECIPES];

const NOT_READY = {
  ready: false,
  to_add: { volume: "- ./people:/data/people" },
};

const removed = (
  name: string,
  owner: string | null,
  over: Partial<RemovedVault> = {},
): RemovedVault => ({
  vault_id: `vault-${name}`,
  name,
  removed_at: new Date(Date.now() - 3 * 86_400_000).toISOString(),
  owner: owner ? { person_id: `id-${owner}`, sign_in_name: owner } : null,
  folder: `/data/people/${owner ?? "greet"}/${name}`,
  folder_present: true,
  ...over,
});

function Address() {
  return <p data-testid="address">{useLocation().search}</p>;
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
const press = async (name: string | RegExp) =>
  fireEvent.click(await screen.findByRole("button", { name }));
const dialog = () => screen.findByRole("dialog");
const answer = async (name: string) =>
  fireEvent.click(within(await dialog()).getByRole("button", { name }));

describe("adding a Vault of one's own", () => {
  it("opens the new Vault and says who can open it", async () => {
    const server = fakeSharing({ viewer: "tomas", vaults: ALL });
    show();
    await press("Add a Vault");
    expect(await dialog()).not.toHaveTextContent("A folder on this server");
    fireEvent.change(within(await dialog()).getByLabelText("Vault name"), {
      target: { value: "Bees" },
    });
    await answer("Create Vault");
    expect(await screen.findByRole("heading", { name: "Bees" })).toBeVisible();
    expect(
      await screen.findByText("Bees was added. Only you can open it."),
    ).toBeVisible();
    expect(screen.getByTestId("address")).toHaveTextContent(
      "?vault=vault-Bees",
    );
    expect(server.sent).toEqual([
      [
        "POST",
        "",
        {
          expected_registry_revision: 1,
          name: "Bees",
          source: { type: "new_folder" },
        },
      ],
    ]);
  });

  it("names the admins while there is no place for one", async () => {
    fakeSharing({
      viewer: "tomas",
      vaults: ALL,
      homeFolders: { ready: false },
    });
    show();
    await press("Add a Vault");
    expect(await dialog()).toHaveTextContent("ask nora.");
  });
});

describe("the page of a Vault of one's own", () => {
  it("tells no folder of the server to an owner who is not told it", async () => {
    fakeSharing({
      viewer: "tomas",
      vaults: [{ ...GARDEN, summary: { source: { type: "local" } } }],
    });
    await showVault("Garden");
    expect(
      screen.getByText("Where this Vault came from").parentElement,
    ).toHaveTextContent("A folder on this server");
    expect(
      screen.queryByRole("button", { name: "Give to someone else" }),
    ).toBeNull();
  });

  it("says that a Vault was downloaded from Git", async () => {
    fakeSharing({
      viewer: "tomas",
      vaults: [
        {
          ...GARDEN,
          summary: {
            downloaded: true,
            git: "ready",
            source: {
              type: "existing_git",
              repository_url: "https://git.example/garden.git",
              mode: "pull_only",
              poll_interval_secs: 86400,
            },
          },
        },
      ],
    });
    await showVault("Garden");
    expect(
      screen.getByText("Where this Vault came from").parentElement,
    ).toHaveTextContent("Downloaded from Git");
  });
});

describe("giving a Vault to someone else", () => {
  it("warns that its folder moves, and says who owns it now", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("House");
    await press("Give to someone else");
    const asked = await dialog();
    expect(asked).toHaveTextContent("Give House to someone else");
    expect(asked).toHaveTextContent(
      "The new owner decides who else gets in. Everyone it is shared with keeps it. You lose it unless they share it with you.",
    );
    expect(asked).toHaveTextContent(
      "Its folder moves to the new owner's home folder on the server. Obsidian or a sync app that uses the folder today will no longer find it.",
    );
    const choice = within(asked).getByLabelText("New owner");
    // Not the owner, and not somebody who has not joined.
    expect(
      [...choice.querySelectorAll("option")].map((each) => each.textContent),
    ).toEqual(["tomas", "wim"]);
    fireEvent.change(choice, { target: { value: "id-wim" } });
    await answer("Give it away");
    expect(await screen.findByText("wim owns House now.")).toBeVisible();
    expect(server.sent).toEqual([
      [
        "PUT",
        "House/owner",
        { expected_registry_revision: 1, person_id: "id-wim" },
      ],
    ]);
    expect(await screen.findByText(/^wim owns it/)).toBeVisible();
  });

  it("says where some of the old folder is still", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    server.leftBehind = "/data/people/greet/.hatchdoor-moved-1f";
    await showVault("House");
    await press("Give to someone else");
    await dialog();
    await answer("Give it away");
    expect(
      await screen.findByText(
        /Some of the old folder could not be removed: \/data\/people\/greet\/\.hatchdoor-moved-1f$/,
      ),
    ).toBeVisible();
  });

  it("leaves out what an admin loses when it is not theirs, and keeps a refusal in view", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    await showVault("Recipes");
    await press("Give to someone else");
    const asked = await dialog();
    expect(asked).not.toHaveTextContent("You lose it");
    expect(
      [...asked.querySelectorAll("option")].map((each) => each.textContent),
    ).toEqual(["nora (you)", "tomas", "wim"]);
    server.refusal = {
      code: "vault_folder_holds_another",
      message: "Another Vault is inside this folder.",
    };
    await answer("Give it away");
    expect(
      await within(asked).findByText("Another Vault is inside this folder."),
    ).toBeVisible();
  });

  it("gives the line for the setup file while there is no place for home folders", async () => {
    fakeSharing({ viewer: "nora", vaults: ALL, homeFolders: NOT_READY });
    await showVault("House");
    await press("Give to someone else");
    const asked = await dialog();
    expect(asked).toHaveTextContent(
      "This server has no place for home folders yet, and a Vault you give away moves into the new owner's home folder.",
    );
    expect(asked).toHaveTextContent(
      "Add this line under volumes in the server's setup file, then restart Hatchdoor:",
    );
    expect(within(asked).getByText("- ./people:/data/people")).toBeVisible();
    expect(
      within(asked).queryByRole("button", { name: "Give it away" }),
    ).toBeNull();
    await answer("Close");
    expect(screen.queryByRole("dialog")).toBeNull();
  });
});

describe("the Vaults that were removed", () => {
  const shown = () =>
    [...document.querySelectorAll(".settings-line")].map(
      (line) => line.textContent,
    );

  it("are listed for an admin, with whose they were and where they are", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: ALL,
      removed: [
        removed("Bees", "tomas"),
        removed("Boats", null, { folder_present: false }),
      ],
    });
    show();
    await press(/^Removed Vaults/);
    expect(screen.getByTestId("address")).toHaveTextContent("?page=removed");
    expect(
      screen.getByRole("heading", { name: "Removed Vaults" }),
    ).toBeVisible();
    expect(shown()).toEqual([
      "Beestomas owned it · removed 3 days ago/data/people/tomas/BeesBring backDelete files",
      "BoatsNo owner · removed 3 days agoIts folder is not there any more: /data/people/greet/BoatsBring backTake off the list",
    ]);
  });

  it("are not there for anybody else, nor when there are none", async () => {
    const server = fakeSharing({ viewer: "nora", vaults: ALL });
    show();
    await screen.findByText("House");
    await waitFor(() =>
      expect(server.asked).toContain("GET /api/v1/removed-vaults"),
    );
    expect(screen.queryByText("Removed Vaults")).toBeNull();
    cleanup();
    vi.restoreAllMocks();

    const theirs = fakeSharing({
      viewer: "tomas",
      vaults: ALL,
      removed: [removed("Bees", "tomas")],
    });
    show("?page=removed");
    await screen.findByText("Garden");
    await waitFor(() => expect(theirs.asked).toContain("GET /api/v1/people"));
    expect(screen.queryByText("Removed Vaults")).toBeNull();
    expect(theirs.asked).not.toContain("GET /api/v1/removed-vaults");
  });

  it("come back to whoever owned them", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: ALL,
      removed: [removed("Bees", "tomas")],
    });
    show("?page=removed");
    await press("Bring back");
    expect(await dialog()).toHaveTextContent(
      "Bring Bees back?It goes back to tomas, with its notes and settings as they are. Whoever it was shared with stays out until tomas shares it again.",
    );
    await answer("Bring it back");
    expect(await screen.findByText("Bees is back.")).toBeVisible();
    expect(server.sent).toEqual([
      ["POST", "Bees/bring-back", { expected_registry_revision: 1 }],
    ]);
    expect(shown()).toEqual([]);
    expect(screen.getByText("No Vault is waiting here.")).toBeVisible();
  });

  it("lose their files only after the code from the phone", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: ALL,
      removed: [removed("Bees", "tomas")],
    });
    show("?page=removed");
    await press("Delete files");
    const asked = await dialog();
    expect(asked).toHaveTextContent(
      "Delete the files of Bees?This deletes the folder /data/people/tomas/Bees and everything in it from the server. Nobody can bring the Vault back after that.",
    );
    await answer("Delete the files");
    expect(server.sent).toEqual([]);
    fireEvent.change(within(asked).getByLabelText("The code from your phone"), {
      target: { value: RIGHT_CODE },
    });
    await answer("Delete the files");
    expect(
      await screen.findByText("The files of Bees were deleted."),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["POST", "Bees/delete-files", { proof: RIGHT_CODE }],
    ]);
  });

  it("say that the server can still be busy when it does not answer", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: ALL,
      removed: [removed("Bees", "tomas")],
    });
    server.isSilent = true;
    show("?page=removed");
    await press("Delete files");
    const asked = await dialog();
    fireEvent.change(within(asked).getByLabelText("The code from your phone"), {
      target: { value: RIGHT_CODE },
    });
    await answer("Delete the files");
    expect(
      await within(asked).findByText(
        "The server didn't answer. It may still be busy with the folder: look here again in a few minutes before you try again.",
      ),
    ).toBeVisible();
  });

  it("leave the list when their folder is gone", async () => {
    const server = fakeSharing({
      viewer: "nora",
      vaults: ALL,
      removed: [removed("Boats", null, { folder_present: false })],
    });
    show("?page=removed");
    await press("Take off the list");
    expect(await dialog()).toHaveTextContent("Take Boats off the list?");
    await answer("Take it off");
    expect(await screen.findByText("Boats is off the list.")).toBeVisible();
    expect(server.sent).toEqual([["DELETE", "Boats", {}]]);
    expect(shown()).toEqual([]);
  });

  it("have the only lit row while they are open", async () => {
    fakeSharing({
      viewer: "nora",
      vaults: ALL,
      removed: [removed("Bees", "tomas")],
    });
    show("?page=removed");
    await screen.findByRole("heading", { name: "Removed Vaults" });
    const lit = [
      ...document.querySelectorAll(
        ".settings-index-item[data-active='true'] .settings-index-title",
      ),
    ].map((title) => title.textContent);
    expect(lit).toEqual(["Removed Vaults"]);
  });
});
