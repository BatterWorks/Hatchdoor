import { useState, type RefObject } from "react";

import type { VaultId } from "../../types";
import { Chips } from "../people";
import { ErrorLine, joinNames, onDay } from "../signing-in";
import {
  KEY_LEVELS,
  type AgentKey,
  type KeyLevel,
  type KeyOwner,
} from "./agentKeys";
import { endOf, inDays, type KeyForm, type WrongKey } from "./keyForm";
import { useVaultsOf } from "./useKeyVaults";

const ENDS = [
  ["30", "30 days"],
  ["90", "90 days"],
  ["365", "A year"],
] as const;

/** The field for the name of a key, which says what the name is for. */
export function KeyName({
  label,
  name,
  wrong,
  field,
  onChange,
}: {
  label: string;
  name: string;
  wrong: string | null;
  field: RefObject<HTMLInputElement | null>;
  onChange: (name: string) => void;
}) {
  return (
    <label className="settings-field">
      <span className="settings-row-label">{label}</span>
      <span className="settings-row-help">
        Which agent is it for, and on which device? Each edit it makes carries
        this name to the Vault's Git server, where the Vault has one.
      </span>
      <input
        ref={field}
        className="settings-input"
        aria-label={label}
        aria-invalid={wrong !== null}
        value={name}
        placeholder="Claude Code on the laptop"
        maxLength={100}
        autoCapitalize="none"
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => onChange(event.target.value)}
      />
      <ErrorLine message={wrong} />
    </label>
  );
}

/** What each level lets an agent do. Only an admin gets the last one, for an
 * agent of their own. */
function whatEachDoes(
  owner: KeyOwner,
  isAdmin: boolean,
): [level: KeyLevel, what: string][] {
  const [can, own] = owner.you
    ? ["you can", "you own"]
    : [`${owner.name} can`, `${owner.name} owns`];
  return [
    ["read", "Search and read notes."],
    ["read_write", `Also change notes and attachments, where ${can}.`],
    [
      "manage",
      `Also share, rename and remove the Vaults ${own}, change their Git settings, and add new ones.`,
    ],
    ...(owner.you && isAdmin
      ? ([
          [
            "admin",
            "Also add and remove people, keep the groups, and look after everyone's Vaults. Needs an end date.",
          ],
        ] as [KeyLevel, string][])
      : []),
  ];
}

/** The name, the level, the Vaults and the end date of a key. */
export function KeyFields({
  form,
  onChange,
  owner,
  isAdmin,
  wrong,
  changing,
  nameField,
}: {
  form: KeyForm;
  onChange: (form: KeyForm) => void;
  owner: KeyOwner;
  /** Whether the reader is one. */
  isAdmin: boolean;
  wrong: WrongKey | null;
  /** The key as it is, when it exists. */
  changing?: AgentKey;
  nameField: RefObject<HTMLInputElement | null>;
}) {
  const set = (part: Partial<KeyForm>) => onChange({ ...form, ...part });
  const at = (field: WrongKey["at"]) =>
    wrong?.at === field ? wrong.message : null;
  const end = changing?.ends_at;
  const isAdminKey = form.level === "admin";
  // Told once: the days of a form that stays open past midnight do not move.
  const [until] = useState(() =>
    ENDS.map(([days]) => onDay(inDays(Number(days)))),
  );
  return (
    <>
      <KeyName
        label="Name"
        name={form.name}
        wrong={at("name")}
        field={nameField}
        onChange={(name) => set({ name })}
      />
      <fieldset className="settings-field choice-boxes">
        <legend className="settings-row-label">What it may do</legend>
        {whatEachDoes(owner, isAdmin).map(([level, what]) => (
          <label key={level} className="choice-box">
            <input
              type="radio"
              name="key-level"
              checked={form.level === level}
              onChange={() => set({ level })}
            />
            <b>{KEY_LEVELS[level]}</b> <span>{what}</span>
          </label>
        ))}
      </fieldset>
      <div className="settings-field">
        <span className="settings-row-label">Which Vaults</span>
        {isAdminKey ? (
          <span className="settings-row-help">
            An admin key always reaches every Vault you can reach.
          </span>
        ) : (
          <>
            <div
              className="settings-segmented settings-segmented-stackable"
              role="group"
              aria-label="Which Vaults"
            >
              {(
                [
                  [
                    "every",
                    `Every Vault ${owner.you ? "I" : owner.name} can reach`,
                  ],
                  ["picked", "Only the ones I pick"],
                ] as const
              ).map(([scope, label]) => (
                <button
                  key={scope}
                  type="button"
                  aria-pressed={form.scope === scope}
                  onClick={() => set({ scope })}
                >
                  {label}
                </button>
              ))}
            </div>
            {form.scope === "every" ? (
              <span className="settings-row-help">
                Vaults shared with {owner.you ? "you" : "them"} later are
                included.
              </span>
            ) : (
              <PickVaults
                owner={owner}
                level={form.level}
                picked={form.picked}
                onPick={(picked) => set({ picked })}
              />
            )}
          </>
        )}
        <ErrorLine message={at("vaults")} />
      </div>
      <label className="settings-field">
        <span className="settings-row-label">Until when</span>
        <select
          className="settings-input key-until"
          aria-label="End date"
          value={endOf(form)}
          onChange={(event) => set({ end: event.target.value })}
        >
          {changing ? (
            <option value="keep">
              {end ? `Keep ${onDay(end)}` : "Keep: no end date"}
            </option>
          ) : null}
          {isAdminKey ||
          changing?.level === "admin" ||
          (changing && !end) ? null : (
            <option value="">No end date</option>
          )}
          {ENDS.map(([days, label], index) => (
            <option key={days} value={days}>
              {label}, until {until[index]}
            </option>
          ))}
        </select>
        {isAdminKey && !changing ? (
          <span className="settings-row-help">
            An admin key lasts a year at most.
          </span>
        ) : null}
        <ErrorLine message={at("end")} />
      </label>
    </>
  );
}

function PickVaults({
  owner,
  level,
  picked,
  onPick,
}: {
  owner: KeyOwner;
  level: KeyLevel;
  picked: VaultId[];
  onPick: (picked: VaultId[]) => void;
}) {
  const { vaults, isListRead } = useVaultsOf(owner);
  const who = owner.you ? "you" : owner.name;
  if (vaults.length === 0) {
    return (
      <span className="settings-row-help">
        {isListRead
          ? `There is no Vault ${who} can reach yet.`
          : "Could not read the list of Vaults."}
      </span>
    );
  }
  const onlyRead = vaults.filter(
    (vault) => picked.includes(vault.id) && vault.level === "read",
  );
  return (
    <>
      <Chips
        label="Vaults"
        options={vaults}
        picked={picked}
        onToggle={(id) =>
          onPick(
            picked.includes(id)
              ? picked.filter((each) => each !== id)
              : [...picked, id],
          )
        }
      />
      {level !== "read" && onlyRead.length > 0 ? (
        <span className="settings-row-help">
          {joinNames(onlyRead.map(({ name }) => name))}: {who} can only read
          there, so the key can too.
        </span>
      ) : null}
    </>
  );
}
