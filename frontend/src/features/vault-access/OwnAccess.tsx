import { useState } from "react";

import type { GrantLevel, VaultAccess, VaultSummary } from "../../types";
import { usePeople } from "../people";
import { NOT_REACHED, ProvedDialog } from "../signing-in";
import { grantOf, isGroup, throughGroup } from "./reach";
import { canDo, LEVELS, share, stopSharing } from "./vaultAccess";

type Shared = { vault: VaultSummary; access: VaultAccess };

/** What an admin reads on the page of a Vault that is not shared with them,
 * with the step that shares it. */
export function CannotRead({
  vault,
  access: { owner },
  onDone,
}: Shared & {
  /** They have access now. Takes what the page says about it. */
  onDone: (said: string) => void;
}) {
  const [asking, setAsking] = useState(false);
  return (
    <div className="settings-notice vault-access-notice">
      <span>
        {owner
          ? "This Vault isn't shared with you, so you can't read its notes."
          : "Its owner was removed, so the admins look after it. You can't read its notes yet."}{" "}
        You can still manage it here.
      </span>
      <button
        type="button"
        className="settings-mini"
        onClick={() => setAsking(true)}
      >
        Give yourself access
      </button>
      {asking ? (
        <GiveYourselfAccess
          vault={vault}
          ownerName={owner?.sign_in_name ?? null}
          onDone={onDone}
          onCancel={() => setAsking(false)}
        />
      ) : null}
    </div>
  );
}

function GiveYourselfAccess({
  vault,
  ownerName,
  onDone,
  onCancel,
}: {
  vault: VaultSummary;
  ownerName: string | null;
  onDone: (said: string) => void;
  onCancel: () => void;
}) {
  const { people } = usePeople();
  const [level, setLevel] = useState<GrantLevel>("read");
  const seen = ownerName
    ? `${ownerName} sees you in the list of who has access.`
    : "You show in the list of who has access.";
  return (
    <ProvedDialog
      className="vault-access-dialog"
      title={`Give yourself access to ${vault.name}`}
      action="Give yourself access"
      isDanger={false}
      page={null}
      isProofAsked={false}
      run={async () => {
        const you = people?.find((person) => person.you);
        if (!you) {
          return NOT_REACHED;
        }
        const refusal = await share(
          vault.vault_id,
          { person_id: you.id },
          level,
        );
        if (!refusal) {
          // The notice this was asked from is gone with the refusal to read.
          onDone(`You can ${canDo(level)} ${vault.name} now. ${seen}`);
        }
        return refusal;
      }}
      done={null}
      onDone={onCancel}
      onCancel={onCancel}
    >
      <div className="settings-field">
        <span className="settings-row-label">What you can do</span>
        <div
          className="settings-segmented"
          role="group"
          aria-label="What you can do"
        >
          {(Object.keys(LEVELS) as GrantLevel[]).map((each) => (
            <button
              key={each}
              type="button"
              aria-pressed={each === level}
              onClick={() => setLevel(each)}
            >
              {LEVELS[each]}
            </button>
          ))}
        </div>
      </div>
      <p>It joins your search, your explorer and your agents. {seen}</p>
    </ProvedDialog>
  );
}

/** The reader's own grant on a Vault, and the group that lets them in. */
function yourRoutes(access: VaultAccess) {
  const you = access.shared_with
    .flatMap((grant) => (isGroup(grant) ? grant.people : [grant]))
    .find((person) => person.you);
  const own = you && grantOf(access, { person_id: you.person_id });
  return {
    own: own && !isGroup(own) ? own : undefined,
    group: you && throughGroup(access, you.person_id),
  };
}

/** What somebody who does not decide about a Vault can do there, and why. */
export function YourAccess({ access }: { access: VaultAccess }) {
  const { own, group } = yourRoutes(access);
  const owner = access.owner?.sign_in_name;
  return (
    <p className="settings-vault-condition">
      You can {canDo(access.level)} these notes.
      {own
        ? ` ${owner ? `${owner} shared it with you` : "It is shared with you"}${group ? `, and you also get in through ${group.name}` : ""}.`
        : group
          ? ` You get in through ${group.name}.`
          : ""}
      {owner ? "" : " Its owner was removed, so the admins look after it."}
    </p>
  );
}

/** Said to somebody only a group lets in, in place of the way out. */
export function CannotLeave({ access }: { access: VaultAccess }) {
  const { own, group } = yourRoutes(access);
  return group && !own ? (
    <p className="settings-vault-disconnect-note">
      You reach this Vault through {group.name}, so you can't leave it by
      yourself. Ask an admin to take you out of the group.
    </p>
  ) : null;
}

/** The way out of a Vault somebody shared with the reader. */
export function LeaveVault({
  vault,
  access,
  onLeave,
  onLeft,
  onStayed,
  onStillIn,
}: Shared & {
  /** It is about to go, and that is what was asked for. */
  onLeave: () => void;
  onLeft: () => void;
  onStayed: () => void;
  /** They left, and a group still lets them in. Takes what the page says. */
  onStillIn: (said: string) => void;
}) {
  const [asking, setAsking] = useState(false);
  const { own: you, group } = yourRoutes(access);
  if (!you) {
    return null;
  }
  return (
    <>
      <button
        type="button"
        className="settings-btn settings-btn-danger vault-access-leave"
        onClick={() => setAsking(true)}
      >
        Leave this Vault
      </button>
      {asking ? (
        <ProvedDialog
          className="vault-access-dialog"
          title={`Leave ${vault.name}?`}
          action="Leave"
          page={null}
          isProofAsked={false}
          run={async () => {
            if (!group) {
              onLeave();
            }
            const refusal = await stopSharing(vault.vault_id, you);
            if (refusal) {
              onStayed();
            } else if (group) {
              // The button this was asked from is gone with the grant.
              onStillIn(`You still reach ${vault.name} through ${group.name}.`);
            }
            return refusal;
          }}
          done={null}
          onDone={group ? () => setAsking(false) : onLeft}
          onCancel={() => setAsking(false)}
        >
          {group ? (
            <div className="settings-notice settings-notice-warn">
              You still reach this Vault through {group.name}, at{" "}
              {LEVELS[group.level].toLowerCase()}. To leave it fully, ask an
              admin to take you out of the group.
            </div>
          ) : (
            <p>
              You and your agents lose it at once.{" "}
              {access.owner ? access.owner.sign_in_name : "An admin"} can share
              it with you again.
            </p>
          )}
        </ProvedDialog>
      ) : null}
    </>
  );
}
