import { useEffect, useState } from "react";

import { HiddenInDemo } from "../../components/HiddenInDemo";
import {
  formatWhen,
  KeptNotice,
  SettingsLine,
  SettingsPart,
} from "../settings";
import { ProvedDialog, say, useOwnPage } from "../signing-in";
import {
  bringBack,
  deleteFiles,
  takeOffTheList,
  type RemovedVault,
} from "./removedVaults";

type Asked = { what: "back" | "delete" | "forget"; vault: RemovedVault };

/** "Removed Vaults" in Settings, for an admin: every Vault that was removed,
 * until its files are deleted or it is taken off the list. */
export function RemovedVaults({
  removed,
  reload,
}: {
  removed: RemovedVault[];
  reload: () => Promise<void>;
}) {
  const { page, said } = useOwnPage();
  const [asked, setAsked] = useState<Asked | null>(null);
  // What the last change did stays until it is closed or the reader goes on.
  useEffect(() => () => say(null), []);
  const ask = (what: Asked["what"], vault: RemovedVault) => {
    say(null);
    setAsked({ what, vault });
  };
  const settled = async () => {
    setAsked(null);
    await reload();
  };
  return (
    <SettingsPart
      title="Removed Vaults"
      blurb="Nobody can open these any more. Removing a Vault leaves its files on the server."
      notice={
        said ? <KeptNotice said={said} onClose={() => say(null)} /> : null
      }
    >
      {removed.length === 0 ? (
        <p className="settings-muted">No Vault is waiting here.</p>
      ) : null}
      <div className="vault-access-list">
        {removed.map((vault) => (
          <SettingsLine
            key={vault.vault_id}
            title={vault.name}
            control={
              <>
                <button
                  type="button"
                  className="settings-mini"
                  onClick={() => ask("back", vault)}
                >
                  Bring back
                </button>
                {vault.folder_present ? (
                  <button
                    type="button"
                    className="settings-mini settings-btn-danger"
                    onClick={() => ask("delete", vault)}
                  >
                    Delete files
                  </button>
                ) : (
                  <button
                    type="button"
                    className="settings-mini"
                    onClick={() => ask("forget", vault)}
                  >
                    Take off the list
                  </button>
                )}
              </>
            }
          >
            {vault.owner ? `${vault.owner.sign_in_name} owned it` : "No owner"}{" "}
            · removed {formatWhen(vault.removed_at)}
            <span className="vault-access-folder">
              {vault.folder_present ? "" : "Its folder is not there any more: "}
              {vault.folder ? <code>{vault.folder}</code> : <HiddenInDemo />}
            </span>
          </SettingsLine>
        ))}
      </div>
      {asked?.what === "back" ? (
        <BringBack
          vault={asked.vault}
          onCancel={() => setAsked(null)}
          onDone={() => void settled()}
        />
      ) : asked?.what === "forget" ? (
        <ProvedDialog
          className="vault-access-dialog"
          title={`Take ${asked.vault.name} off the list?`}
          action="Take it off"
          isDanger={false}
          page={null}
          isProofAsked={false}
          run={() => takeOffTheList(asked.vault)}
          done={`${asked.vault.name} is off the list.`}
          onDone={() => void settled()}
          onCancel={() => setAsked(null)}
        >
          <p>
            Hatchdoor doesn't find its folder <Folder of={asked.vault} />. If
            that is on a disk that is not connected, connect it first. Taken off
            the list, the Vault can't be brought back from here, and Hatchdoor
            forgets its settings.
          </p>
        </ProvedDialog>
      ) : asked ? (
        <ProvedDialog
          className="vault-access-dialog"
          title={`Delete the files of ${asked.vault.name}?`}
          action="Delete the files"
          page={page}
          run={(proof) => deleteFiles(asked.vault, proof)}
          done={`The files of ${asked.vault.name} were deleted.`}
          onDone={() => void settled()}
          onCancel={() => setAsked(null)}
        >
          <p>
            This deletes the folder <Folder of={asked.vault} /> and everything
            in it from the server. Nobody can bring the Vault back after that.
          </p>
        </ProvedDialog>
      ) : null}
    </SettingsPart>
  );
}

const Folder = ({ of: { folder } }: { of: RemovedVault }) =>
  folder ? (
    <code className="vault-access-path">{folder}</code>
  ) : (
    <HiddenInDemo />
  );

function BringBack({
  vault,
  onCancel,
  onDone,
}: {
  vault: RemovedVault;
  onCancel: () => void;
  onDone: () => void;
}) {
  const owner = vault.owner?.sign_in_name;
  return (
    <ProvedDialog
      className="vault-access-dialog"
      title={`Bring ${vault.name} back?`}
      action="Bring it back"
      isDanger={false}
      page={null}
      isProofAsked={false}
      run={() => bringBack(vault)}
      done={`${vault.name} is back.`}
      onDone={onDone}
      onCancel={onCancel}
    >
      <p>
        {owner
          ? `It goes back to ${owner}, with its notes and settings as they are. Whoever it was shared with stays out until ${owner} shares it again.`
          : "Its owner was removed, so it comes back without one and the admins look after it. Its notes and settings are as they were. Whoever it was shared with stays out until an admin shares it again."}
      </p>
      {vault.folder_present ? null : (
        <div className="settings-notice settings-notice-warn">
          Its folder is not on the server now, so nobody can open it until the
          folder is there again.
        </div>
      )}
    </ProvedDialog>
  );
}
