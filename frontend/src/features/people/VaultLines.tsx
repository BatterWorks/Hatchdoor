import type { ReactNode } from "react";

import type { VaultAccess, VaultSummary } from "../../types";
import { SettingsLine } from "../settings";
import {
  grantOf,
  groupBehind,
  LEVEL_WORDS,
  LevelLabel,
  levelOf,
  LEVELS,
  useKnownVaults,
} from "../vault-access";
import type { ListedGroup, ListedPerson } from "./people";
import { shownName } from "./words";

type Line = { vault: VaultSummary; sub: string | null; level: string };

function Lines({
  title,
  lineOf,
  none,
  onOpen,
}: {
  title: string;
  /** What to say of a Vault, or nothing when it does not belong here. */
  lineOf: (vault: VaultSummary, access: VaultAccess) => Line | null;
  none: ReactNode;
  onOpen: (vaultId: string) => void;
}) {
  // Only what the reader can open or manages, which is all they may know of.
  const { vaults, isListRead } = useKnownVaults();
  const lines = vaults.flatMap(
    (vault) => (vault.access && lineOf(vault, vault.access)) ?? [],
  );
  return (
    <>
      <p className="settings-group-label">{title}</p>
      {lines.length === 0 ? (
        <p className="settings-muted settings-line-empty">
          {isListRead ? none : "Could not read the list of Vaults."}
        </p>
      ) : null}
      {lines.map(({ vault, sub, level }) => (
        <SettingsLine
          key={vault.vault_id}
          title={
            <button
              type="button"
              className="settings-link"
              onClick={() => onOpen(vault.vault_id)}
            >
              {vault.name}
            </button>
          }
          control={<LevelLabel>{level}</LevelLabel>}
        >
          {sub}
        </SettingsLine>
      ))}
    </>
  );
}

const ownedBy = ({ owner }: VaultAccess) =>
  owner ? `${shownName(owner)} owns it` : "No owner";

/** The Vaults somebody reaches, each with the route that gives the most. */
export function VaultsOfPerson({
  person,
  title,
  onOpen,
}: {
  person: ListedPerson;
  title: string;
  onOpen: (vaultId: string) => void;
}) {
  return (
    <Lines
      title={title}
      none="None yet."
      onOpen={onOpen}
      lineOf={(vault, access) => {
        const level = levelOf(access, person.id);
        if (!level) {
          return null;
        }
        const group = groupBehind(access, person.id);
        const sub =
          level === "owner"
            ? null
            : group
              ? `Through ${group.name}`
              : `Shared with ${person.you ? "you" : "them"} directly`;
        return { vault, sub, level: LEVEL_WORDS[level] };
      }}
    />
  );
}

/** The Vaults that are shared with a group. */
export function VaultsOfGroup({
  group,
  isAdmin,
  onOpen,
}: {
  group: ListedGroup;
  isAdmin: boolean;
  onOpen: (vaultId: string) => void;
}) {
  return (
    <Lines
      title="Vaults it opens"
      none={
        isAdmin
          ? `None yet. Share a Vault with ${group.name} from the Vault itself.`
          : "None that you can open."
      }
      onOpen={onOpen}
      lineOf={(vault, access) => {
        const grant = grantOf(access, { group_id: group.id });
        return (
          (grant && {
            vault,
            sub: ownedBy(access),
            level: LEVELS[grant.level],
          }) ??
          null
        );
      }}
    />
  );
}
