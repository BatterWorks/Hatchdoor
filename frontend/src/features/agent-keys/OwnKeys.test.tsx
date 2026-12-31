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
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { healthyVault } from "../../test/fixtures/vaults";
import {
  aKey,
  fakeOwnPage,
  RIGHT_CODE,
  SECRET,
  stopTheClock,
} from "../../test/ownPageServer";
import { refreshVaultCollection } from "../../vaults";
import { YourSignIn } from "../signing-in";

beforeEach(() => {
  stopTheClock();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const GARDEN = "00000000-0000-4000-8000-00000000000a";
const HOUSE = "00000000-0000-4000-8000-00000000000b";
const aVault = (name: string, vault_id: string, level: string) =>
  healthyVault(name, { vault_id, access: { level } as never });

/** The server, with Garden to write in and House to read. */
async function serverWith(over: Parameters<typeof fakeOwnPage>[0] = {}) {
  const server = fakeOwnPage(over);
  server.vaults = [
    aVault("Garden", GARDEN, "owner"),
    aVault("House", HOUSE, "read"),
  ];
  await act(async () => {
    await refreshVaultCollection();
  });
  return server;
}

function Address() {
  const { search } = useLocation();
  return <p data-testid="address">{search}</p>;
}
const show = (open: string) =>
  render(
    <MemoryRouter initialEntries={[`/settings?page=you&open=${open}`]}>
      <YourSignIn />
      <Address />
    </MemoryRouter>,
  );
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const CODE = "The code from your phone";
const address = () => screen.getByTestId("address").textContent;
const onAPhone = () =>
  vi.spyOn(window, "matchMedia").mockImplementation(
    (query) =>
      ({
        matches: true,
        media: query,
        addEventListener: () => {},
        removeEventListener: () => {},
      }) as unknown as MediaQueryList,
  );

describe("making a key", () => {
  it("says what is missing, asks for the code, and shows the key this once", async () => {
    const server = await serverWith();
    server.address = "https://notes.example.com/mcp";
    show("new-key");
    await screen.findByRole("heading", { name: "Make an agent key" });

    // It starts at the least: read, in every Vault, with no end.
    expect(screen.getByRole("radio", { name: /^Read Search/ })).toBeChecked();
    press("Make the key");
    expect(screen.getByText(/Give the key a name/)).toBeVisible();
    expect(screen.getByLabelText("Name")).toHaveFocus();
    type("Name", " Codex on the desktop ");
    press("Make the key");
    expect(server.sent).toEqual([]);
    type(CODE, RIGHT_CODE);
    press("Make the key");

    await screen.findByRole("heading", {
      name: "The key for Codex on the desktop",
    });
    expect(server.sent).toEqual([
      [
        "agent-keys",
        {
          name: "Codex on the desktop",
          level: "read",
          vaults: "every",
          ends_at: null,
          proof: RIGHT_CODE,
        },
      ],
    ]);
    expect(screen.getByText("You see this key only now.")).toBeVisible();
    const block = () => document.querySelector(".key-block")!.textContent;
    expect(block()).toContain("https://notes.example.com/mcp");
    expect(block()).toContain(`Bearer ${SECRET}`);
    press("Codex");
    expect(block()).toContain("[mcp_servers.hatchdoor]");

    press("Done");
    expect(address()).toBe("?page=you&open=keys");
    expect(
      await screen.findByRole("button", { name: "Codex on the desktop" }),
    ).toBeVisible();
    expect(document.body.textContent).not.toContain(SECRET);
  });

  it("limits it to picked Vaults, to writing and to a year", async () => {
    const server = await serverWith({ proved_until: "2026-12-30T10:10:00Z" });
    show("new-key");
    await screen.findByRole("heading", { name: "Make an agent key" });
    type("Name", "Garden robot");
    fireEvent.click(screen.getByRole("radio", { name: /^Read and write/ }));
    press("Only the ones I pick");
    press("Make the key");
    expect(screen.getByText("Pick at least one Vault.")).toBeVisible();
    press("House");
    // What the key may do stops where its person does.
    expect(
      screen.getByText("House: you can only read there, so the key can too."),
    ).toBeVisible();
    press("Garden");
    press("House");
    type("End date", "365");
    press("Make the key");

    await screen.findByRole("heading", { name: "The key for Garden robot" });
    expect(server.sent[0][1]).toEqual({
      name: "Garden robot",
      level: "read_write",
      vaults: { picked: [GARDEN] },
      ends_at: "2027-12-30T10:00:00.000Z",
    });
    // With no public address the page's own stands in.
    expect(document.querySelector(".key-block")!.textContent).toContain(
      `${window.location.origin}/mcp`,
    );
  });

  it("raises one to manage, for the Vaults its person owns", async () => {
    const server = await serverWith({
      admin: false,
      proved_until: "2026-12-30T10:10:00Z",
    });
    show("new-key");
    await screen.findByRole("heading", { name: "Make an agent key" });
    expect(
      screen.getAllByRole("radio").map((each) => each.closest("label")),
    ).toHaveLength(3);
    type("Name", "Gardener");
    fireEvent.click(
      screen.getByRole("radio", {
        name: "Manage Also share, rename and remove the Vaults you own, change their Git settings, and add new ones.",
      }),
    );
    press("Make the key");
    await screen.findByRole("heading", { name: "The key for Gardener" });
    expect(server.sent[0][1]).toEqual({
      name: "Gardener",
      level: "manage",
      vaults: "every",
      ends_at: null,
    });
  });

  it("makes an admin's an admin key, with every Vault and an end within a year", async () => {
    const server = await serverWith({ proved_until: "2026-12-30T10:10:00Z" });
    show("new-key");
    await screen.findByRole("heading", { name: "Make an agent key" });
    type("Name", "House keeper");
    // What was picked for a lower level does not go along.
    press("Only the ones I pick");
    press("Garden");
    fireEvent.click(
      screen.getByRole("radio", { name: /^Admin .*Needs an end date\.$/ }),
    );
    expect(
      screen.getByText(
        "An admin key always reaches every Vault you can reach.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("group", { name: "Which Vaults" })).toBeNull();
    expect(
      screen.getByText("An admin key lasts a year at most."),
    ).toBeVisible();
    const end = screen.getByLabelText("End date");
    expect(end).toHaveValue("90");
    expect(
      [...end.querySelectorAll("option")].map((each) => each.value),
    ).toEqual(["30", "90", "365"]);
    press("Make the key");
    await screen.findByRole("heading", { name: "The key for House keeper" });
    expect(server.sent[0][1]).toEqual({
      name: "House keeper",
      level: "admin",
      vaults: "every",
      ends_at: "2027-03-30T10:00:00.000Z",
    });
  });

  it("goes back to no end date when it is not to be an admin key after all", async () => {
    const server = await serverWith({ admin: true });
    show("new-key");
    await screen.findByRole("heading", { name: "Make an agent key" });
    type("Name", "Gardener");
    type(CODE, RIGHT_CODE);
    fireEvent.click(screen.getByRole("radio", { name: /^Admin/ }));
    expect(screen.getByLabelText("End date")).toHaveValue("90");
    fireEvent.click(screen.getByRole("radio", { name: /^Manage/ }));
    expect(screen.getByLabelText("End date")).toHaveValue("");
    press("Make the key");
    await screen.findByRole("heading", { name: "The key for Gardener" });
    expect(server.sent[0][1]).toEqual({
      name: "Gardener",
      level: "manage",
      vaults: "every",
      ends_at: null,
      proof: RIGHT_CODE,
    });
  });

  it("keeps what was filled in when the code is wrong", async () => {
    await serverWith();
    show("new-key");
    await screen.findByRole("heading", { name: "Make an agent key" });
    type("Name", "Codex");
    type(CODE, "000000");
    press("Make the key");
    expect(await screen.findByText("That code isn't right.")).toBeVisible();
    expect(screen.getByLabelText("Name")).toHaveValue("Codex");
  });

  it.each([
    [{ connect: false, change_notes: true }, /Agents can't connect/],
    [{ connect: true, change_notes: false }, /Agents may only read/],
  ])("says beforehand what the server allows, %j", async (agents, words) => {
    await serverWith({ agents });
    show("new-key");
    expect(await screen.findByText(words)).toBeVisible();
  });
});

describe("the list", () => {
  const PICKED = aKey({
    id: "key-2",
    name: "Garden robot",
    level: "read",
    vaults: { picked: [GARDEN] },
    ends_at: "2027-01-03T10:00:00Z",
    last_used_at: null,
  });
  const ENDED = aKey({
    id: "key-3",
    name: "Old laptop",
    ends_at: "2026-12-01T10:00:00Z",
    ended: true,
  });

  it("invites somebody with no keys to make one", async () => {
    await serverWith();
    show("keys");
    expect(await screen.findByText(/^No keys yet/)).toBeVisible();
  });

  it("tells of each key what it may do, where, when last used and until when", async () => {
    const server = await serverWith({ agent_keys: [aKey(), PICKED, ENDED] });
    show("keys");
    await screen.findByRole("table");
    const rows = screen
      .getAllByRole("row")
      .slice(1)
      .map((row) =>
        [...row.querySelectorAll("th, td")].map((cell) => cell.textContent),
      );
    expect(rows).toEqual([
      [
        "Claude Code on the laptopmade on 4 November",
        "Read and write",
        "All you can reach",
        "20 minutes ago",
        "No end date",
      ],
      [
        "Garden robotmade on 4 November",
        "Read",
        "Garden",
        "Not yet",
        "ends in 4 days",
      ],
      [
        "Old laptopmade on 4 November",
        "Read and write",
        "All you can reach",
        "20 minutes ago",
        "Ended 1 December Clear",
      ],
    ]);

    // Clearing an ended key asks nothing.
    press("Clear Old laptop");
    await waitFor(() => expect(screen.queryByText("Old laptop")).toBeNull());
    expect(server.sent).toEqual([["DELETE agent-keys/key-3", {}]]);
  });

  it("is a line for each key on a phone", async () => {
    onAPhone();
    await serverWith({ agent_keys: [aKey(), PICKED, ENDED] });
    show("keys");
    expect(
      await screen.findByRole("button", { name: /Garden robot/ }),
    ).toHaveTextContent("Read · not used yet");
    expect(screen.queryByRole("table")).toBeNull();
    // One that ended opens too, on the only thing left to do with it.
    press(/Old laptop.*Ended on/);
    expect(
      await screen.findByText(
        /It ended on 1 December\. The agent that used it/,
      ),
    ).toBeVisible();
    press("Clear Old laptop");
    await waitFor(() => expect(screen.queryByText("Old laptop")).toBeNull());
  });

  it("marks what the server's switch holds at reading", async () => {
    await serverWith({
      agent_keys: [aKey(), PICKED],
      agents: { connect: true, change_notes: false },
      admin: false,
    });
    show("keys");
    expect(
      await screen.findByText(/Agents may only read on this server/),
    ).toHaveTextContent("An admin decides this.");
    // The one that only reads anyway is not held back.
    expect(screen.getAllByText("only reads for now")).toHaveLength(1);
  });

  it("says that none works while agents can't connect", async () => {
    await serverWith({
      agent_keys: [aKey()],
      agents: { connect: false, change_notes: false },
    });
    show("keys");
    expect(
      await screen.findByText(/none of these keys works/),
    ).toHaveTextContent("You can switch it back on under Agent access.");
    expect(screen.queryByText("only reads for now")).toBeNull();
  });
});

describe("changing a key", () => {
  const open = async (over: Parameters<typeof aKey>[0] = {}) => {
    const server = await serverWith({ agent_keys: [aKey(over)] });
    show("key&key=key-1");
    await screen.findByRole("heading", { name: /^Change / });
    return server;
  };

  it("renames one whose Vaults are all out of reach", async () => {
    const server = await open({ vaults: { picked: [] } });
    type("Name", "Laptop");
    press("Save");
    await screen.findByText("Laptop is changed. It works like this at once.");
    expect(server.sent).toEqual([
      ["PATCH agent-keys/key-1", { name: "Laptop" }],
    ]);
  });

  it("lowers it, renames it and moves its end without the code", async () => {
    const server = await open({ ends_at: "2027-01-03T10:00:00Z" });
    type("Name", "Laptop");
    fireEvent.click(screen.getByRole("radio", { name: /^Read Search/ }));
    press("Only the ones I pick");
    press("Garden");
    type("End date", "30");
    expect(screen.queryByLabelText(CODE)).toBeNull();
    press("Save");
    expect(
      await screen.findByText("Laptop is changed. It works like this at once."),
    ).toBeVisible();
    expect(server.sent).toEqual([
      [
        "PATCH agent-keys/key-1",
        {
          name: "Laptop",
          level: "read",
          vaults: { picked: [GARDEN] },
          ends_at: "2027-01-29T10:00:00.000Z",
        },
      ],
    ]);
    expect(address()).toBe("?page=you&open=keys");
  });

  it("warns someone with the outside service only that the form empties", async () => {
    await serverWith({
      agent_keys: [aKey({ level: "read" })],
      password: null,
      authenticator: null,
      sign_in_service: "Pocket ID",
      tie: { service: "Pocket ID", account: "lotte", waiting: false },
    });
    show("key&key=key-1");
    await screen.findByRole("heading", { name: /^Change / });
    fireEvent.click(screen.getByRole("radio", { name: /^Read and write/ }));
    expect(screen.queryByRole("dialog")).toBeNull();
    press("Save");
    expect(screen.getByRole("dialog")).toHaveTextContent(
      "What you filled in on this form is not kept.",
    );
  });

  it("asks for the code to raise it or widen it, and only then", async () => {
    const server = await open({
      level: "read",
      vaults: { picked: [GARDEN] },
    });
    expect(screen.queryByLabelText(CODE)).toBeNull();
    press("House");
    expect(screen.getByLabelText(CODE)).toBeVisible();
    press("House");
    expect(screen.queryByLabelText(CODE)).toBeNull();
    fireEvent.click(screen.getByRole("radio", { name: /^Read and write/ }));
    type(CODE, RIGHT_CODE);
    press("Save");
    await waitFor(() =>
      expect(server.sent).toEqual([
        ["PATCH agent-keys/key-1", { level: "read_write", proof: RIGHT_CODE }],
      ]),
    );
  });

  it("wants an end date before it becomes an admin key", async () => {
    const server = await open();
    fireEvent.click(screen.getByRole("radio", { name: /^Admin/ }));
    expect(screen.getByLabelText("End date")).toHaveValue("keep");
    press("Save");
    expect(screen.getByText("An admin key needs an end date.")).toBeVisible();
    expect(server.sent).toEqual([]);
    type("End date", "30");
    type(CODE, RIGHT_CODE);
    press("Save");
    await waitFor(() =>
      expect(server.sent).toEqual([
        [
          "PATCH agent-keys/key-1",
          {
            level: "admin",
            ends_at: "2027-01-29T10:00:00.000Z",
            proof: RIGHT_CODE,
          },
        ],
      ]),
    );
  });

  it("sends nothing when nothing changed", async () => {
    const server = await open();
    press("Save");
    await waitFor(() => expect(address()).toBe("?page=you&open=keys"));
    expect(server.sent).toEqual([]);
  });

  it("cancels it after a question, without the code", async () => {
    const server = await open();
    press("Cancel this key");
    const dialog = within(
      screen.getByRole("dialog", { name: "Cancel Claude Code on the laptop?" }),
    );
    expect(dialog.queryByLabelText(CODE)).toBeNull();
    fireEvent.click(dialog.getByRole("button", { name: "Cancel the key" }));
    expect(
      await screen.findByText("Claude Code on the laptop is cancelled."),
    ).toBeVisible();
    expect(server.sent).toEqual([["DELETE agent-keys/key-1", {}]]);
    expect(await screen.findByText(/^No keys yet/)).toBeVisible();
  });
});
