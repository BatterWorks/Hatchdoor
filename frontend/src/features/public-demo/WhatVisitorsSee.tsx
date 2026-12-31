import type { ReactNode } from "react";

import { HiddenInDemo } from "../../components/HiddenInDemo";
import { joinNames } from "../signing-in";
import type { Candidate, CountedVault, DemoReport } from "./publicDemo";

type Item = { name: string; help: ReactNode };

const counted = (count: number, one: string) =>
  `${count.toLocaleString("en-GB")} ${one}${count === 1 ? "" : "s"}`;
const namesOf = (vaults: CountedVault[]) =>
  joinNames(vaults.map(({ name }) => name));
const inVaults = (count: number) =>
  count === 1 ? "1 Vault" : `${count} Vaults`;

/** `null` when one of them cannot be counted now. */
function sumOf(
  vaults: CountedVault[],
  count: (vault: CountedVault) => number | null,
): number | null {
  let sum = 0;
  for (const vault of vaults) {
    const each = count(vault);
    if (each === null) {
      return null;
    }
    sum += each;
  }
  return sum;
}
const demotedIn = (vaults: CountedVault[]) =>
  sumOf(vaults, (vault) => vault.demoted_notes);

/** "Work and Home. 214 notes, …", or without the number. */
const vaultsAndNotes = (
  vaults: CountedVault[],
  notes: number | null,
  more = "",
) =>
  `${namesOf(vaults)}${notes === null ? "" : `. ${counted(notes, "note")}`}${more}.`;

/** What visitors get with nobody picked: the notes alone. */
function withNobody({ vaults }: DemoReport): { shown: Item[]; hidden: Item[] } {
  const open = vaults.filter(({ enabled }) => enabled);
  const demoted = demotedIn(open);
  const notes = sumOf(open, (vault) =>
    vault.notes === null || vault.demoted_notes === null
      ? null
      : vault.notes - vault.demoted_notes,
  );
  return {
    shown: [
      open.length === 0
        ? { name: "No notes", help: "No Vault is turned on." }
        : {
            name:
              open.length === 1
                ? "The notes in the one Vault here"
                : `The notes in all ${open.length} Vaults`,
            help: vaultsAndNotes(
              open,
              notes,
              ", also from Vaults that aren't shared with anyone",
            ),
          },
    ],
    hidden: [
      {
        name: "Settings, people, sharing and agent keys",
        help: "Visitors get the notes and nothing else.",
      },
      ...(demoted
        ? [
            {
              name: `${counted(demoted, "note")} in demoted folders`,
              help: "Folders with a .hatchdoor-layer file stay out of search, and on this kind of demo visitors can't open them either.",
            },
          ]
        : []),
      {
        name: "Folders and network addresses",
        help: "Nothing on screen leads to them.",
      },
    ],
  };
}

const suchAs = (example: string | null) =>
  example ? `, such as ${example}` : "";

function keysOf({ people }: DemoReport, person: Candidate): Item {
  const { sign_in_name: name, admin } = person;
  const owners = admin ? people : [person];
  const count = owners.reduce((sum, each) => sum + each.agent_keys, 0);
  const example =
    person.an_agent_key ??
    owners.find((each) => each.an_agent_key)?.an_agent_key ??
    null;
  return {
    name: admin ? "Everyone's agent keys" : `${name}'s agent keys`,
    help:
      count === 0
        ? "None yet."
        : `${counted(count, "name")}${suchAs(example)}, with what each may do. Never the key itself.`,
  };
}

/** What visitors get who look around as `person`. */
function withPerson(
  report: DemoReport,
  person: Candidate,
): { shown: Item[]; hidden: Item[] } {
  const { vaults, people, groups, service } = report;
  const { sign_in_name: name, admin } = person;
  const canRead = ({ vault_id: id }: CountedVault) => person.reads.includes(id);
  const open = vaults.filter((vault) => vault.enabled && canRead(vault));
  const closed = vaults.filter((vault) => !canRead(vault));
  const demoted = demotedIn(open);
  return {
    shown: [
      open.length === 0
        ? {
            name: "The notes in 0 Vaults",
            help: `${name} can't open any Vault.`,
          }
        : {
            name: `The notes in ${inVaults(open.length)}`,
            help: vaultsAndNotes(
              open,
              sumOf(open, (vault) => vault.notes),
            ),
          },
      ...(demoted
        ? [
            {
              name: `${counted(demoted, "note")} of those in demoted folders`,
              help: "Folders with a .hatchdoor-layer file stay out of search, but visitors can open them. Don't use one to keep something from visitors.",
            },
          ]
        : []),
      {
        name: "Everyone's sign-in name and groups",
        help: `${joinNames(people.map((each) => each.sign_in_name))}.${groups.length > 0 ? ` Groups: ${joinNames(groups)}.` : ""}`,
      },
      {
        name: "Who can open what",
        help: !admin
          ? `For the Vaults ${name} can open.`
          : closed.length > 0
            ? `Also the ${closed.length === 1 ? "name of a Vault" : `names of ${closed.length} Vaults`} that ${name} can't read: ${namesOf(closed)}. Not ${closed.length === 1 ? "its" : "their"} notes.`
            : "For every Vault.",
      },
      keysOf(report, person),
      {
        name: `${name}'s devices`,
        help:
          person.devices === 0
            ? "None."
            : `${counted(person.devices, "device")}${suchAs(person.a_device)}, with dates.`,
      },
      ...(admin
        ? [
            {
              name: "This server's settings",
              help: "Every page, also Security: wrong tries, the names that were tried, and who changed what.",
            },
          ]
        : []),
      {
        name: "The name and email on changes",
        help: "As each Vault's page shows them.",
      },
    ],
    hidden: [
      ...(admin
        ? []
        : [
            {
              name: "This server's settings",
              help: `${name} isn't an admin, so visitors don't get these pages.`,
            },
          ]),
      {
        name: "Folders on the server",
        help: "Where each Vault and each person's folder is kept.",
      },
      {
        name: "Network addresses",
        help: `Of Git, your proxy, ${service ?? "a sign-in service"} and every device.`,
      },
      {
        name: "Links that let someone in",
        help: "Invite links, reset links and setup links.",
      },
    ],
  };
}

/** What visitors would see, and what stays hidden, in two lists (design
 * system, "Public demo"). */
export function WhatVisitorsSee({
  report,
  person,
}: {
  report: DemoReport;
  /** `null` for nobody. */
  person: Candidate | null;
}) {
  const { shown, hidden } = person
    ? withPerson(report, person)
    : withNobody(report);
  return (
    <div className="demo-lists">
      <section>
        <h3 className="settings-group-label">What visitors see</h3>
        <List items={shown} />
      </section>
      <section>
        <h3 className="settings-group-label">What stays hidden</h3>
        <List items={hidden} areHidden />
        {person ? (
          <p className="settings-row-help">
            Where one of these would be, visitors read <HiddenInDemo />
          </p>
        ) : null}
      </section>
    </div>
  );
}

const List = ({
  items,
  areHidden = false,
}: {
  items: Item[];
  areHidden?: boolean;
}) => (
  <ul data-hidden={areHidden || undefined}>
    {items.map(({ name, help }) => (
      <li key={name}>
        <b>{name}</b>
        <small>{help}</small>
      </li>
    ))}
  </ul>
);
