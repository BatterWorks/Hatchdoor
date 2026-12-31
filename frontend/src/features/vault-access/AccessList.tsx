import type { ReactNode } from "react";

import type { AccessPerson, Grant, VaultAccess } from "../../types";
import { SettingsLine } from "../settings";
import { ListOf } from "../signing-in";
import { LEVELS } from "./vaultAccess";

const named = ({ sign_in_name: name, you }: AccessPerson) =>
  you ? `${name} (you)` : name;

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
        <SettingsLine title={named(owner)} control={<Level>Owner</Level>} />
      ) : (
        <SettingsLine title="No owner" control={null}>
          The person who owned this Vault was removed. The admins look after it.
        </SettingsLine>
      )}
      {grants.map((grant) => (
        <SettingsLine
          key={grant.person_id}
          title={named(grant)}
          control={control?.(grant) ?? <Level>{LEVELS[grant.level]}</Level>}
        >
          {grant.joined ? null : "Has not signed in yet"}
        </SettingsLine>
      ))}
    </div>
  );
}

const Level = ({ children }: { children: ReactNode }) => (
  <span className="vault-access-level">{children}</span>
);

/** "Shared with tomas and wim", or that it is not. */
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
      <ListOf names={grants.map((grant) => grant.sign_in_name)} />
    </>
  );
}
