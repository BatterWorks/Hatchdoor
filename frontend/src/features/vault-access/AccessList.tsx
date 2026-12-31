import type { ReactNode } from "react";

import type { Grant, VaultAccess } from "../../types";
import { shownName } from "../people";
import { SettingsLine } from "../settings";
import { ListOf } from "../signing-in";
import { isGroup, keyOf, nameOf, outranks, throughGroup } from "./reach";
import { LEVELS } from "./vaultAccess";

/** Who can open a Vault, its owner first. */
export function AccessList({
  access,
  control,
}: {
  access: VaultAccess;
  /** What stands at the end of a grant's line in place of its level. */
  control?: (grant: Grant) => ReactNode;
}) {
  const { owner, shared_with: grants } = access;
  return (
    <div className="vault-access-list">
      {owner ? (
        <SettingsLine
          title={shownName(owner)}
          control={<LevelLabel>Owner</LevelLabel>}
        />
      ) : (
        <SettingsLine title="No owner" control={null}>
          The person who owned this Vault was removed. The admins look after it.
        </SettingsLine>
      )}
      {grants.map((grant) => (
        <SettingsLine
          key={keyOf(grant)}
          title={
            isGroup(grant) ? (
              <>
                <span className="settings-tag">group</span> {grant.name}
              </>
            ) : (
              shownName(grant)
            )
          }
          control={
            control?.(grant) ?? <LevelLabel>{LEVELS[grant.level]}</LevelLabel>
          }
        >
          <Behind grant={grant} access={access} />
        </SettingsLine>
      ))}
    </div>
  );
}

/** Who a group's grant lets in, and what else lets a person in. */
function Behind({ grant, access }: { grant: Grant; access: VaultAccess }) {
  if (isGroup(grant)) {
    return grant.people.length > 0 ? (
      <ListOf names={grant.people.map(shownName)} />
    ) : (
      "Nobody is in this group yet"
    );
  }
  const group = throughGroup(access, grant.person_id);
  if (!group) {
    return grant.joined ? null : "Has not signed in yet";
  }
  return outranks(group.level, grant.level)
    ? `Can ${LEVELS[group.level].toLowerCase()} anyway, through ${group.name}`
    : `Also gets in through ${group.name}`;
}

export const LevelLabel = ({ children }: { children: ReactNode }) => (
  <span className="vault-access-level">{children}</span>
);

/** "Shared with Household and wim", or that it is not. */
export function SharedWith({
  grants,
  midSentence = false,
}: {
  grants: Grant[];
  midSentence?: boolean;
}) {
  if (grants.length === 0) {
    return midSentence ? "not shared with anyone" : "Not shared with anyone";
  }
  return (
    <>
      {midSentence ? "shared" : "Shared"} with{" "}
      <ListOf names={grants.map(nameOf)} />
    </>
  );
}
