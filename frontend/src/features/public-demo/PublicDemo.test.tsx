import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { MemoryRouter, useLocation } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { noteVisiting } from "../../lib/visiting";
import { hearCornerCard, isRefused, refuseEveryChange } from "../../test/demo";
import { stopTheClock } from "../../test/ownPageServer";
import { RIGHT_CODE } from "../../test/peopleServer";
import { fakeSecurity } from "../../test/securityServer";
import { SecurityPage } from "../security";
import type { Candidate, DemoReport } from "./publicDemo";

beforeEach(() => {
  stopTheClock();
});

afterEach(() => {
  cleanup();
  noteVisiting(false);
  vi.useRealTimers();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

const PERSON: Candidate = {
  id: "id-nora",
  sign_in_name: "nora",
  admin: true,
  joined: true,
  reads: ["journal"],
  agent_keys: 1,
  an_agent_key: "Claude Code",
  devices: 2,
  a_device: "Firefox on Linux",
};
const TOMAS: Candidate = {
  ...PERSON,
  id: "id-tomas",
  sign_in_name: "tomas",
  admin: false,
  reads: [],
  agent_keys: 0,
  an_agent_key: null,
  devices: 0,
  a_device: null,
  joined: false,
};
const REPORT: DemoReport = {
  demo: false,
  agents_can_connect: false,
  two_way_vaults: [],
  vaults: [
    {
      vault_id: "journal",
      name: "Journal",
      enabled: true,
      notes: 1200,
      demoted_notes: 40,
    },
    {
      vault_id: "house",
      name: "House papers",
      enabled: true,
      notes: 212,
      demoted_notes: 0,
    },
  ],
  person_id: null,
  named_on_server: null,
  nobody_has_that_name: false,
  people: [PERSON, TOMAS],
  groups: ["household"],
  service: "Pocket ID",
};

function Address() {
  const { search } = useLocation();
  return <p data-testid="address">{search}</p>;
}
const show = (open = "demo") =>
  render(
    <MemoryRouter initialEntries={[`/settings?page=security&open=${open}`]}>
      <SecurityPage />
      <Address />
    </MemoryRouter>,
  );
const listUnder = async (title: string) => {
  const heading = await screen.findByRole("heading", { name: title });
  return within(heading.parentElement as HTMLElement)
    .getAllByRole("listitem")
    .map((item) => item.textContent);
};
/** The form says no above the one button that is left. */
const lineOf = (text: string) =>
  screen.getByText(text).closest(".settings-line");

describe("the Public demo page", () => {
  it("says what visitors would get with nobody picked", async () => {
    fakeSecurity({ demo: REPORT });
    show();
    expect(await listUnder("What visitors see")).toEqual([
      "The notes in all 2 VaultsJournal and House papers. 1,372 notes, also from Vaults that aren't shared with anyone.",
    ]);
    const hidden = await listUnder("What stays hidden");
    expect(hidden[0]).toContain("Settings, people, sharing and agent keys");
    expect(hidden[1]).toContain("40 notes in demoted folders");
    expect(lineOf("This server is a demo")).toHaveTextContent(
      "HATCHDOOR_DEMO_MODE=true",
    );
    expect(lineOf("Visitors look around")).toHaveTextContent(
      "As nobody. They get the notes of every Vault, and no Settings.",
    );
    expect(screen.queryByText(/would not start/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Pick someone" }));
    expect(screen.getByTestId("address")).toHaveTextContent(
      "open=pick-demo-person",
    );
  });

  it("says what an admin shows, and the Vaults that only their names are of", async () => {
    fakeSecurity({ demo: { ...REPORT, person_id: "id-nora" } });
    show();
    const seen = await listUnder("What visitors see");
    expect(seen).toEqual([
      "The notes in 1 VaultJournal. 1,200 notes.",
      expect.stringContaining("40 notes of those in demoted folders"),
      "Everyone's sign-in name and groupsnora and tomas. Groups: household.",
      "Who can open whatAlso the name of a Vault that nora can't read: House papers. Not its notes.",
      expect.stringContaining("Everyone's agent keys1 name, such as"),
      "nora's devices2 devices, such as Firefox on Linux, with dates.",
      expect.stringContaining("This server's settings"),
      expect.stringContaining("The name and email on changes"),
    ]);
    expect(await listUnder("What stays hidden")).toContain(
      "Network addressesOf Git, your proxy, Pocket ID and every device.",
    );
    expect(lineOf("Visitors look around")).toHaveTextContent(
      "As nora, an admin. They see what nora sees.",
    );
  });

  it("warns of each thing that keeps a demo from starting, and leads to it", async () => {
    fakeSecurity({
      demo: {
        ...REPORT,
        agents_can_connect: true,
        two_way_vaults: [{ vault_id: "house", name: "House papers" }],
      },
    });
    const { unmount } = show();
    const notice = (
      await screen.findByText(
        "With the switch on, this server would not start:",
      )
    ).parentElement as HTMLElement;
    expect(within(notice).getAllByRole("listitem")).toHaveLength(2);
    fireEvent.click(
      within(notice).getByRole("button", { name: "Agent access" }),
    );
    expect(screen.getByTestId("address")).toHaveTextContent("?page=agents");
    unmount();
    show();
    fireEvent.click(await screen.findByRole("button", { name: "its page" }));
    expect(screen.getByTestId("address")).toHaveTextContent("?vault=house");
  });

  it("does not count agents as a problem once somebody is picked", async () => {
    fakeSecurity({
      demo: { ...REPORT, agents_can_connect: true, person_id: "id-tomas" },
    });
    show();
    await screen.findByText("Visitors look around");
    expect(screen.queryByText(/would not start/)).toBeNull();
  });

  it("leaves a person named on the server to the server", async () => {
    fakeSecurity({
      demo: { ...REPORT, named_on_server: "wim", nobody_has_that_name: true },
    });
    show();
    expect(await screen.findByText("set in .env")).toBeVisible();
    expect(screen.getByText(/nobody here has that name/)).toHaveTextContent(
      "wim",
    );
    expect(screen.queryByRole("button", { name: "Pick someone" })).toBeNull();
  });
});

describe("picking the demo person", () => {
  it("shows what changes before it saves, and saves with a proof", async () => {
    const server = fakeSecurity({ demo: REPORT });
    show("pick-demo-person");
    const person = await screen.findByLabelText("Person");
    expect(
      within(person)
        .getAllByRole("option")
        .map((option) => option.textContent),
    ).toEqual([
      "Nobody: only the notes, of every Vault",
      "nora (you), admin",
      "tomas, invited",
    ]);
    fireEvent.change(person, { target: { value: "id-tomas" } });
    expect(await listUnder("What visitors see")).toContain(
      "The notes in 0 Vaultstomas can't open any Vault.",
    );
    expect(await listUnder("What stays hidden")).toContain(
      "This server's settingstomas isn't an admin, so visitors don't get these pages.",
    );
    expect(server.sent).toEqual([]);
    fireEvent.change(screen.getByLabelText("The code from your phone"), {
      target: { value: RIGHT_CODE },
    });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(
      await screen.findByText(
        "Saved. The next time this server is a demo, visitors look around as tomas.",
      ),
    ).toBeVisible();
    expect(server.sent).toEqual([
      ["/api/v1/security/demo", { person_id: "id-tomas", proof: RIGHT_CODE }],
    ]);
    expect(await screen.findByText("Visitors look around")).toBeVisible();
  });
});

describe("after the switch went off (#1053)", () => {
  const LAST_TIME = {
    from: new Date(2026, 11, 20, 9, 12).toISOString(),
    to: new Date(2026, 11, 29, 22, 40).toISOString(),
    person: "nora",
    vaults: null,
  };
  const checks = async () =>
    (await screen.findAllByRole("listitem")).map((item) => item.textContent);

  it("keeps a line on top of Security until Public demo is opened", async () => {
    const server = fakeSecurity({
      demo: { ...REPORT, last_time: LAST_TIME },
      public_demo: { on: false, person: "nora", look_at: LAST_TIME },
      // Something else to look at.
      without_a_code: [],
      an_admin_has_a_password: true,
      token_from_2x: { ends_at: "2027-01-20T10:00:00Z", yours: false },
    });
    const { unmount } = show("");
    const before = await checks();
    expect(before[0]).toContain(
      "This server was a public demo until yesterday",
    );
    expect(before[0]).toContain(
      "From 20 December, 09:12 to 29 December, 22:40, anyone could look around as nora.",
    );
    expect(before.join()).not.toContain("Not a public demo");
    expect(screen.getByText("2 things to look at.")).toBeVisible();
    // Looking at the list is not looking at the page.
    expect(server.sent).toEqual([]);

    fireEvent.click(screen.getByRole("button", { name: /was a public demo/ }));
    expect(await screen.findByText("The last time")).toBeVisible();
    await waitFor(() =>
      expect(server.sent).toEqual([["/api/v1/security/demo/seen", {}]]),
    );
    expect(lineOf("The last time")).toHaveTextContent(
      "From 20 December, 09:12 to 29 December, 22:40. Visitors looked around as nora.",
    );
    unmount();

    show("");
    await waitFor(async () =>
      expect((await checks()).at(-1)).toContain("Not a public demo"),
    );
    expect(screen.queryByText(/was a public demo/)).toBeNull();
  });

  it("counts as looked at from a page that was open through the restart", async () => {
    // Its list of checks is from before the switch went off.
    const server = fakeSecurity({
      demo: { ...REPORT, last_time: LAST_TIME },
      public_demo: { on: true, person: "nora" },
    });
    show();
    await screen.findByText("The last time");
    await waitFor(() =>
      expect(server.sent).toEqual([["/api/v1/security/demo/seen", {}]]),
    );
  });

  it("says what was open when nobody was picked", async () => {
    const open = { ...LAST_TIME, person: null, vaults: 7 };
    fakeSecurity({
      demo: { ...REPORT, last_time: open },
      public_demo: { on: false, person: null, look_at: open },
    });
    const { unmount } = show("");
    expect((await checks())[0]).toContain(
      "anyone could read the notes in all 7 Vaults.",
    );
    unmount();
    show();
    await screen.findByText("The last time");
    expect(lineOf("The last time")).toHaveTextContent(
      "Nobody was picked, so visitors could read the notes in all 7 Vaults.",
    );
  });
});

describe("a visitor to a demo", () => {
  it("is told nothing of a proxy nobody named but that it is there", async () => {
    noteVisiting(true);
    fakeSecurity({
      arrival: {
        address: "203.0.113.9",
        at_home: false,
        https: false,
        proxy_is_named: false,
        hidden_in_a_demo: ["proxy"],
      },
    });
    show("reach");
    expect(await screen.findByText("203.0.113.9")).toBeVisible();
    expect(lineOf("Where you come from")).not.toHaveTextContent(
      /not encrypted|without encryption/i,
    );
  });

  it("gets the server's refusal, and no complaint about a field that is hidden or off", async () => {
    noteVisiting(true);
    const server = fakeSecurity({
      service: {
        name: "Pocket ID",
        client_id: "hatchdoor",
        strong_words: ["phr"],
        direct: false,
        set_on_server: false,
        people: 4,
        only_way_in: [],
        hidden_in_a_demo: ["address"],
      },
    });
    const sent = refuseEveryChange();
    show("change-service");
    const name = await screen.findByLabelText("Name");
    expect(screen.getByText("hidden in a demo")).toBeVisible();
    fireEvent.change(name, { target: { value: "My service" } });
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    await isRefused();
    expect(sent).toEqual(["PUT /api/v1/security/sign-in-service"]);
    expect(server.sent).toEqual([]);
    expect(name).toHaveValue("My service");
    expect(screen.queryByText("Type the address of the service.")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(await screen.findByText("Pocket ID")).toBeVisible();
    expect(lineOf("Pocket ID")).toHaveTextContent("hidden in a demo");
  });

  it("is refused above the buttons of the other forms of Security", async () => {
    noteVisiting(true);
    fakeSecurity({
      demo: { ...REPORT, demo: true, person_id: "id-nora" },
      hidden: ["HATCHDOOR_TRUSTED_PROXY"],
    });
    refuseEveryChange();
    const corner = hearCornerCard();
    for (const open of ["pick-demo-person", "length", "proxy"]) {
      const { unmount } = show(open);
      fireEvent.click(await screen.findByRole("button", { name: "Save" }));
      await isRefused();
      unmount();
    }
    expect(corner).not.toHaveBeenCalled();
  });

  it("reads whom they look around as, and is asked for no code", async () => {
    noteVisiting(true);
    const server = fakeSecurity({
      demo: { ...REPORT, demo: true, person_id: "id-nora" },
      public_demo: { on: true, person: "nora" },
      events: [
        {
          at: "2026-12-29T10:00:00Z",
          what: "admin_made",
          by: "nora",
          person: "ines",
          is_new: true,
        },
      ],
    });
    const { unmount } = show("");
    expect(
      await screen.findByText("This server is a public demo"),
    ).toBeVisible();
    expect(
      screen.getByText(
        "Anyone can look around as nora. Nobody can change anything.",
      ),
    ).toBeVisible();
    // Nothing is marked as seen in their name.
    expect(server.sent).toEqual([]);
    unmount();

    show("pick-demo-person");
    expect(await screen.findByLabelText("Person")).toBeEnabled();
    expect(
      screen.getByRole("option", { name: "nora (you), admin" }),
    ).toBeInTheDocument();
    expect(screen.queryByLabelText("The code from your phone")).toBeNull();
  });

  it("reads that an address is hidden, wherever one would be", async () => {
    noteVisiting(true);
    fakeSecurity({
      hidden: ["HATCHDOOR_TRUSTED_PROXY"],
      arrival: {
        address: "203.0.113.9",
        at_home: false,
        https: true,
        proxy_is_named: true,
        hidden_in_a_demo: ["proxy"],
      },
      service: {
        name: "Pocket ID",
        client_id: "hatchdoor",
        strong_words: ["phr"],
        direct: false,
        set_on_server: false,
        people: 4,
        only_way_in: [],
        hidden_in_a_demo: ["address"],
      },
    });
    const pages: [string, string][] = [
      ["reach", "Trusted proxy"],
      ["service", "Pocket ID"],
    ];
    for (const [open, title] of pages) {
      const { unmount } = show(open);
      await waitFor(() =>
        expect(lineOf(title)).toHaveTextContent("hidden in a demo"),
      );
      unmount();
    }
    const { unmount } = show("reach");
    await screen.findByText("203.0.113.9");
    unmount();

    const proxy = show("proxy");
    expect(await screen.findByText("hidden in a demo")).toBeVisible();
    expect(screen.queryByRole("textbox")).toBeNull();
    expect(screen.queryByText(/Your own request came/)).toBeNull();
    proxy.unmount();

    show("change-service");
    expect(await screen.findByText("hidden in a demo")).toBeVisible();
    expect(screen.getByLabelText("Client secret")).toBeDisabled();
    expect(screen.getByLabelText("Client secret")).toHaveAttribute(
      "placeholder",
      "switched off in a demo",
    );
  });
});
