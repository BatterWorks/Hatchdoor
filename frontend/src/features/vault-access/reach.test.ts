import { describe, expect, it } from "vitest";

import type { Grant, GrantLevel, VaultAccess } from "../../types";
import { whatItDid } from "./pressed";
import {
  levelOf,
  movesBetween,
  throughGroup,
  withoutGrant,
  withoutMember,
} from "./reach";

const person = (name: string) => ({
  person_id: name,
  sign_in_name: name,
  you: name === "nora",
  joined: true,
});
const to = (name: string, level: GrantLevel): Grant => ({
  ...person(name),
  level,
});
const group = (name: string, level: GrantLevel, people: string[]): Grant => ({
  group_id: name,
  name,
  level,
  people: people.map(person),
});
const access = (...shared_with: Grant[]): VaultAccess => ({
  level: "owner",
  manages: true,
  owner: person("ines"),
  shared_with,
});
const names = (people: { sign_in_name: string }[]) =>
  people.map((each) => each.sign_in_name);

describe("the level somebody has", () => {
  it("is the highest of their routes", () => {
    const shared = access(
      to("wim", "read"),
      group("Choir", "read", ["wim", "tomas"]),
      group("Household", "read_write", ["wim", "ines"]),
    );
    expect(levelOf(shared, "wim")).toBe("read_write");
    expect(throughGroup(shared, "wim")?.name).toBe("Household");
    expect(levelOf(shared, "tomas")).toBe("read");
    expect(levelOf(shared, "ines")).toBe("owner");
    expect(levelOf(shared, "lotte")).toBeUndefined();
  });
});

describe("what ending a group's share takes away", () => {
  it("names who loses it and who drops, and nobody who keeps their level", () => {
    const before = access(
      to("wim", "read"),
      to("bram", "read_write"),
      group("Choir", "read_write", ["lotte"]),
      group("Household", "read_write", [
        "tomas",
        "wim",
        "bram",
        "lotte",
        "ines",
      ]),
    );
    const { lose, drop, gain } = movesBetween(
      before,
      withoutGrant(before, { group_id: "Household" }),
    );
    expect(names(lose)).toEqual(["tomas"]);
    expect(names(drop)).toEqual(["wim"]);
    expect(gain).toEqual([]);
  });

  it("counts for the one person who is taken out of it", () => {
    const before = access(group("Household", "read", ["tomas", "wim"]));
    const { lose } = movesBetween(
      before,
      withoutMember(before, "Household", "wim"),
    );
    expect(names(lose)).toEqual(["wim"]);
  });
});

describe("the words of the card", () => {
  const HOUSEHOLD = {
    group_id: "Household",
    name: "Household",
    people: ["nora", "tomas", "wim"].map(person),
  };
  const shared = access(
    to("wim", "read"),
    group("Household", "read_write", ["nora", "tomas", "wim"]),
  );
  const did = (
    holder: Parameters<typeof whatItDid>[0]["holder"],
    level: GrantLevel | null,
    on = shared,
  ) => whatItDid({ vaultName: "House", access: on, holder, level });

  it("name everyone a group's square moved", () => {
    expect(did(HOUSEHOLD, null)).toBe(
      "No longer shared with Household. You and tomas can no longer open House. wim can only read it now.",
    );
    expect(did(HOUSEHOLD, "read")).toBe(
      "Household can only read House now. That counts for wim, you and tomas.",
    );
    expect(did(HOUSEHOLD, "read_write", access())).toBe(
      "Household can read and change House now. That counts for you, tomas and wim.",
    );
    expect(did({ ...HOUSEHOLD, people: [] }, null, access())).toBe(
      "No longer shared with Household. Nobody was in it.",
    );
  });

  it("say it when nobody loses anything", () => {
    const both = access(
      group("Household", "read", ["wim"]),
      group("Choir", "read", ["wim"]),
    );
    expect(did({ ...HOUSEHOLD, people: [person("wim")] }, null, both)).toBe(
      "No longer shared with Household. Nobody loses House, they all get in another way.",
    );
  });

  it("say what a person's square did, and what a group still gives", () => {
    const { joined, ...lotte } = person("lotte");
    expect(did({ ...lotte, joined }, "read")).toBe("lotte can read House now.");
    expect(did(person("wim"), "read_write")).toBe(
      "wim can read and change House now.",
    );
    expect(did(person("wim"), null)).toBe(
      "wim still gets into House through Household.",
    );
    expect(did(person("tomas"), "read")).toBe(
      "tomas still has read and write in House, through Household.",
    );
    expect(did(person("wim"), null, access(to("wim", "read")))).toBe(
      "wim can no longer open House.",
    );
    expect(did(person("nora"), "read", access())).toBe(
      "You can read House now. ines sees you in the list of who has access.",
    );
    const lower = access(
      to("wim", "read_write"),
      group("Household", "read", ["wim"]),
    );
    expect(did(person("wim"), null, lower)).toBe(
      "wim can only read House now, through Household.",
    );
  });
});
