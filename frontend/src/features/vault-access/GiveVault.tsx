import { useState, type ReactNode } from "react";

import type { VaultAccess, VaultSummary } from "../../types";
import { shownName, usePeople } from "../people";
import { NoHomeFolders, SettingsModal } from "../settings";
import { ProvedDialog, useOwnPage } from "../signing-in";
import { giveVault } from "./removedVaults";

/** Give a Vault to somebody else, which moves its folder into their home
 * folder. For an admin. */
export function GiveVault({
  vault,
  access,
  onGiven,
  onClose,
}: {
  vault: VaultSummary;
  access: VaultAccess;
  /** Takes what the page says about it. */
  onGiven: (said: string) => void;
  onClose: () => void;
}) {
  const { page, answered } = useOwnPage();
  const { people, answered: peopleAnswered } = usePeople();
  const [picked, setPicked] = useState<string | null>(null);
  if (!answered || !peopleAnswered) {
    return null;
  }
  const title = `Give ${vault.name} to someone else`;
  const instead = (why: ReactNode) => (
    <SettingsModal
      label={title}
      className="vault-access-dialog"
      onClose={onClose}
    >
      <h3>{title}</h3>
      {why}
      <div className="settings-modal-actions">
        <button type="button" className="settings-btn" onClick={onClose}>
          Close
        </button>
      </div>
    </SettingsModal>
  );
  if (page && !page.home_folders.ready) {
    return instead(
      <>
        <p>
          This server has no place for home folders yet, and a Vault you give
          away moves into the new owner's home folder.
        </p>
        <NoHomeFolders homeFolders={page.home_folders} />
      </>,
    );
  }
  const others = (people ?? []).filter(
    ({ id, invite }) => id !== access.owner?.person_id && !invite,
  );
  const to = others.find(({ id }) => id === picked) ?? others[0];
  if (!to) {
    return instead(
      <p>
        {people
          ? "Nobody else has signed in to this server yet, so there is nobody to give it to."
          : "Could not read who is on this server. Try again in a moment."}
      </p>,
    );
  }
  return (
    <ProvedDialog
      className="vault-access-dialog"
      title={title}
      action="Give it away"
      isDanger={false}
      page={null}
      isProofAsked={false}
      run={async () => {
        const answer = await giveVault(vault.vault_id, to.id);
        if (!("leftBehind" in answer)) {
          return answer;
        }
        const now = to.you
          ? `You own ${vault.name} now.`
          : `${to.sign_in_name} owns ${vault.name} now.`;
        onGiven(
          answer.leftBehind
            ? `${now} Some of the old folder could not be removed: ${answer.leftBehind}`
            : now,
        );
        return null;
      }}
      done={null}
      onDone={onClose}
      onCancel={onClose}
    >
      <label className="settings-field">
        <span className="settings-row-label">New owner</span>
        <select
          className="settings-input"
          value={to.id}
          onChange={(event) => setPicked(event.target.value)}
        >
          {others.map((person) => (
            <option key={person.id} value={person.id}>
              {shownName(person)}
            </option>
          ))}
        </select>
      </label>
      <p>
        The new owner decides who else gets in. Everyone it is shared with keeps
        it.
        {access.owner?.you
          ? " You lose it unless they share it with you."
          : null}
      </p>
      <div className="settings-notice settings-notice-warn">
        Its folder moves to the new owner's home folder on the server. Obsidian
        or a sync app that uses the folder today will no longer find it.
      </div>
    </ProvedDialog>
  );
}
