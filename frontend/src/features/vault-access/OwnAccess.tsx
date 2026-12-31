import { useState } from "react";

import type { GrantLevel, VaultAccess, VaultSummary } from "../../types";
import { usePeople } from "../people";
import { NOT_REACHED, ProvedDialog } from "../signing-in";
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
        const refusal = await share(vault.vault_id, you.id, level);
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
      <p>It joins your search and your explorer. {seen}</p>
    </ProvedDialog>
  );
}

/** The way out of a Vault somebody shared with the reader. */
export function LeaveVault({
  vault,
  access,
  onLeave,
  onLeft,
  onStayed,
}: Shared & {
  /** It is about to go, and that is what was asked for. */
  onLeave: () => void;
  onLeft: () => void;
  onStayed: () => void;
}) {
  const [asking, setAsking] = useState(false);
  const you = access.shared_with.find((grant) => grant.you);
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
            onLeave();
            const refusal = await stopSharing(vault.vault_id, you.person_id);
            if (refusal) {
              onStayed();
            }
            return refusal;
          }}
          done={null}
          onDone={onLeft}
          onCancel={() => setAsking(false)}
        >
          <p>
            You lose it at once.{" "}
            {access.owner ? access.owner.sign_in_name : "An admin"} can share it
            with you again.
          </p>
        </ProvedDialog>
      ) : null}
    </>
  );
}
