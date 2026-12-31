import type { VaultId } from "../../types";
import {
  areSameVaults,
  type AgentKey,
  type KeyLevel,
  type KeyVaults,
} from "./agentKeys";

/** What the form of a key holds while it is filled in. */
export type KeyForm = {
  name: string;
  level: KeyLevel;
  scope: "every" | "picked";
  picked: VaultId[];
  /** `keep`, nothing for no end date, or a number of days from now. */
  end: string;
};

export const NEW_KEY: KeyForm = {
  name: "",
  level: "read",
  scope: "every",
  picked: [],
  end: "",
};

export const formOf = ({ name, level, vaults }: AgentKey): KeyForm => ({
  name,
  level,
  scope: vaults === "every" ? "every" : "picked",
  picked: vaults === "every" ? [] : vaults.picked,
  end: "keep",
});

/** An admin key has every Vault, whatever was picked before. */
export const vaultsIn = ({ level, scope, picked }: KeyForm): KeyVaults =>
  level === "admin" || scope === "every" ? "every" : { picked };

/** What the end date shows. An admin key has to end: after 90 days, unless its
 * maker picks another day. What they picked before stays for another level. */
export const endOf = ({ level, end }: KeyForm) =>
  level === "admin" && end === "" ? "90" : end;

export const inDays = (days: number) =>
  new Date(Date.now() + days * 24 * 60 * 60 * 1000).toISOString();

/** The end date to send, `undefined` for the one it has. */
export const endIn = (form: KeyForm): string | null | undefined => {
  const end = endOf(form);
  return end === "keep" ? undefined : end ? inDays(Number(end)) : null;
};

export const NO_NAME =
  "Give the key a name, so you know later which agent uses it.";

/** What is wrong with a form, at one of its fields or as a whole. */
export type WrongKey = {
  at: "name" | "vaults" | "end" | null;
  message: string;
};

/** `before`: the key as it is, when it exists. One whose picked Vaults are all
 * out of its person's reach arrives without any, and may stay so. */
export function wrongIn(
  form: KeyForm,
  before: AgentKey | null = null,
): WrongKey | null {
  if (form.name.trim() === "") {
    return {
      at: "name",
      message: NO_NAME,
    };
  }
  if (form.level === "admin") {
    return form.end === "keep" && !before?.ends_at
      ? { at: "end", message: "An admin key needs an end date." }
      : null;
  }
  return form.scope === "picked" &&
    form.picked.length === 0 &&
    !(before && areSameVaults(vaultsIn(form), before.vaults))
    ? { at: "vaults", message: "Pick at least one Vault." }
    : null;
}
