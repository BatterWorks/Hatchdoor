import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { aKey, SECRET, stopTheClock } from "../../test/ownPageServer";
import { fakePeople, NORA, RIGHT_CODE, TOMAS } from "../../test/peopleServer";
import { loadPeople, PeopleAndGroups } from "../people";
import { loadOwnPage } from "../signing-in";
import { AgentSwitch } from "./AgentSwitch";
import { EveryonesKeys } from "./EveryonesKeys";

beforeEach(() => {
  stopTheClock();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const OWN = aKey({ person_id: "id-nora" });
const THEIRS = aKey({
  id: "key-2",
  person_id: "id-tomas",
  name: "Garden robot",
  level: "read",
  made_by: "nora",
});
const serve = () =>
  fakePeople([
    { ...NORA, agent_keys: [OWN] },
    { ...TOMAS, agent_keys: [THEIRS] },
  ]);
const showIn = (node: React.ReactNode, address = "/settings") =>
  render(<MemoryRouter initialEntries={[address]}>{node}</MemoryRouter>);
const press = (name: string | RegExp) =>
  fireEvent.click(screen.getByRole("button", { name }));
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
const CODE = "The code from your phone";

describe("everyone's keys, for an admin", () => {
  it("sorts them by person and cancels any, without the code", async () => {
    const server = serve();
    await loadPeople();
    showIn(<EveryonesKeys />);
    expect(await screen.findByRole("link", { name: "tomas" })).toHaveAttribute(
      "href",
      "/settings?page=people&person=id-tomas",
    );
    const line = screen.getByText("Garden robot").closest(".settings-line")!;
    expect(line).toHaveTextContent("Read · Every Vault tomas can reach");
    expect(line).toHaveTextContent("made on 4 November by nora · no end date");
    // Only its person changes a key.
    expect(
      screen.queryByRole("button", { name: "Change Garden robot" }),
    ).toBeNull();
    expect(
      screen.getByRole("button", { name: `Change ${OWN.name}` }),
    ).toBeVisible();

    press("Cancel Garden robot");
    const dialog = within(screen.getByRole("dialog"));
    expect(dialog.getByText(/but tomas can make a new one/)).toBeVisible();
    fireEvent.click(dialog.getByRole("button", { name: "Cancel the key" }));
    await waitFor(() => expect(screen.queryByText("Garden robot")).toBeNull());
    expect(server.sent).toEqual([["DELETE", "id-tomas/agent-keys/key-2", {}]]);
  });

  it("marks an admin key", async () => {
    const admin = aKey({
      id: "key-3",
      person_id: "id-nora",
      name: "House keeper",
      level: "admin",
      ends_at: "2027-03-30T10:00:00Z",
    });
    fakePeople([{ ...NORA, agent_keys: [OWN, admin] }]);
    await loadPeople();
    showIn(<EveryonesKeys />);
    expect(await screen.findAllByText("admin key")).toHaveLength(1);
    expect(
      screen.getByText(/House keeper/).closest(".settings-line"),
    ).toHaveTextContent("Admin · Every Vault you can reach");
  });

  it("makes one on somebody's page, and shows it this once", async () => {
    const server = serve();
    showIn(<PeopleAndGroups />, "/settings?page=people&person=id-tomas");
    fireEvent.click(
      await screen.findByRole("button", { name: "Make a key for tomas" }),
    );
    await screen.findByRole("heading", { name: "Make an agent key for tomas" });
    expect(screen.getByText(/works as tomas, never as you/)).toBeVisible();
    // An admin key is only for an admin's own agent.
    expect(screen.queryByRole("radio", { name: /^Admin/ })).toBeNull();
    expect(
      screen.getByRole("radio", { name: /the Vaults tomas owns/ }),
    ).toBeVisible();
    type("Name", "Codex");
    type(CODE, RIGHT_CODE);
    press("Make the key");
    await screen.findByRole("heading", { name: "The key for Codex" });
    expect(screen.getByText(/Pass it to tomas yourself/)).toBeVisible();
    expect(document.querySelector(".key-block")).toHaveTextContent(SECRET);
    expect(server.sent[0].slice(0, 2)).toEqual(["POST", "id-tomas/agent-keys"]);
    press("Done");
    expect(
      (await screen.findByText("Codex")).closest(".settings-line"),
    ).toHaveTextContent("by nora");
    expect(document.body.textContent).not.toContain(SECRET);
  });
});

describe("the question before a switch over every key", () => {
  const ask = async (props: {
    which: "connect" | "change_notes";
    on: boolean;
  }) => {
    await loadPeople();
    await loadOwnPage();
    const run = vi.fn(async () => null);
    const onClose = vi.fn();
    showIn(<AgentSwitch {...props} run={run} onClose={onClose} />);
    return { run, onClose };
  };

  it("counts what loses its level, and passes the code on", async () => {
    serve();
    const { run, onClose } = await ask({ which: "change_notes", on: false });
    expect(await screen.findByText(/1 key can do more today\./)).toBeVisible();
    type(CODE, RIGHT_CODE);
    press("Let them only read");
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    expect(run).toHaveBeenCalledWith(RIGHT_CODE);
  });

  it.each([
    [true, "Let agents connect again?"],
    [false, "Let agents connect?"],
  ])("knows a server with keys, %s, from one without", async (has, title) => {
    if (has) {
      serve();
    } else {
      fakePeople([NORA]);
    }
    await ask({ which: "connect", on: true });
    expect(await screen.findByRole("dialog", { name: title })).toBeVisible();
  });
});
