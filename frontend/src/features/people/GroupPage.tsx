import { useState, type ReactNode } from "react";

import { refreshVaultCollection } from "../../vaults";
import { SettingsLine, SettingsPart, type Back } from "../settings";
import { ProvedDialog, say } from "../signing-in";
import {
  EffectList,
  effectsOf,
  useHeldEffects,
  useKnownVaults,
  withoutGrant,
} from "../vault-access";
import { NameDialog } from "./NameDialog";
import {
  membersOf,
  removeGroup,
  renameGroup,
  type ListedGroup,
  type ListedPerson,
} from "./people";
import { useMembership } from "./useMembership";
import { VaultsOfGroup } from "./VaultLines";
import { shownName } from "./words";

/** One group: who is in it, what it opens and, for an admin, everything done
 * to it. */
export function GroupPage({
  group,
  people,
  isAdmin,
  notice,
  back,
  onOpenVault,
  onRemoved,
}: {
  group: ListedGroup;
  people: ListedPerson[];
  isAdmin: boolean;
  notice: ReactNode;
  back: Back;
  onOpenVault: (vaultId: string) => void;
  onRemoved: () => void;
}) {
  const [asking, setAsking] = useState<"rename" | "remove" | null>(null);
  const move = useMembership();
  const members = membersOf(group, people);
  const others = people.filter(({ id }) => !group.people.includes(id));
  const ask = (question: "rename" | "remove") => {
    say(null);
    setAsking(question);
  };
  const close = () => setAsking(null);
  return (
    <SettingsPart
      title={group.name}
      blurb="A list of people you can share a Vault with in one go."
      notice={notice}
      back={back}
    >
      <p className="settings-group-label">People in it</p>
      {members.length === 0 ? (
        <p className="settings-muted settings-line-empty">
          Nobody is in this group yet. It can already be given Vaults.
        </p>
      ) : null}
      {members.map((person) => (
        <SettingsLine
          key={person.id}
          title={shownName(person)}
          control={
            isAdmin ? (
              <button
                type="button"
                className="settings-mini"
                aria-label={`Take ${person.sign_in_name} out`}
                onClick={() => void move(group, person)}
              >
                Take out
              </button>
            ) : null
          }
        >
          {person.invite ? "Has not signed in yet" : null}
        </SettingsLine>
      ))}
      {isAdmin && others.length > 0 ? (
        <AddToGroup
          others={others}
          onAdd={(person) => void move(group, person)}
        />
      ) : null}
      <VaultsOfGroup group={group} isAdmin={isAdmin} onOpen={onOpenVault} />
      {isAdmin ? (
        <div className="settings-vault-actions person-actions">
          <button
            type="button"
            className="settings-btn"
            onClick={() => ask("rename")}
          >
            Rename
          </button>
          <button
            type="button"
            className="settings-btn settings-btn-danger"
            onClick={() => ask("remove")}
          >
            Remove group
          </button>
        </div>
      ) : null}
      {asking === "rename" ? (
        <RenameGroup group={group} onClose={close} />
      ) : asking === "remove" ? (
        <RemoveGroup group={group} onCancel={close} onRemoved={onRemoved} />
      ) : null}
    </SettingsPart>
  );
}

function AddToGroup({
  others,
  onAdd,
}: {
  others: ListedPerson[];
  onAdd: (person: ListedPerson) => void;
}) {
  const [picked, setPicked] = useState<string | null>(null);
  const chosen = others.find(({ id }) => id === picked) ?? others[0];
  return (
    <form
      className="vault-access-add"
      onSubmit={(event) => {
        event.preventDefault();
        onAdd(chosen);
      }}
    >
      <select
        className="settings-input"
        aria-label="Person to add"
        value={chosen.id}
        onChange={(event) => setPicked(event.target.value)}
      >
        {others.map((person) => (
          <option key={person.id} value={person.id}>
            {shownName(person)}
          </option>
        ))}
      </select>
      <button type="submit" className="settings-btn">
        Add to group
      </button>
    </form>
  );
}

function RenameGroup({
  group,
  onClose,
}: {
  group: ListedGroup;
  onClose: () => void;
}) {
  // As it was when the question came up: it is another one once it is done.
  const [{ name }] = useState(group);
  return (
    <NameDialog
      kind="group"
      title={`Rename ${name}`}
      label="Name"
      initial={name}
      action="Rename"
      onCancel={onClose}
      run={async (wanted) => {
        const refusal = await renameGroup(group, wanted);
        if (!refusal) {
          onClose();
          say(wanted === name ? null : `${name} is now called ${wanted}.`);
        }
        return refusal;
      }}
    >
      <p>Its people and its Vaults stay the same.</p>
    </NameDialog>
  );
}

function RemoveGroup({
  group,
  onCancel,
  onRemoved,
}: {
  group: ListedGroup;
  onCancel: () => void;
  onRemoved: () => void;
}) {
  const { vaults, isListRead } = useKnownVaults();
  const { effects, hold, letGo } = useHeldEffects(
    effectsOf(vaults, (access) => withoutGrant(access, { group_id: group.id })),
  );
  return (
    <ProvedDialog
      className="person-dialog"
      title={`Remove ${group.name}?`}
      action="Remove group"
      page={null}
      isProofAsked={false}
      run={async () => {
        if (!isListRead) {
          return {
            code: "vaults_not_read",
            message:
              "Nothing was removed, because the list of Vaults was not read yet.",
          };
        }
        hold();
        const refusal = await removeGroup(group);
        // Gone meanwhile, which is what was asked for.
        if (!refusal || refusal.code === "group_not_found") {
          return null;
        }
        letGo();
        return refusal;
      }}
      done={`${group.name} was removed.`}
      onDone={onRemoved}
      onCancel={onCancel}
    >
      {!isListRead ? (
        <p>
          Could not read the list of Vaults, so this can't say who would lose
          one.{" "}
          <button
            type="button"
            className="settings-link"
            onClick={() => void refreshVaultCollection()}
          >
            Try again
          </button>
        </p>
      ) : effects.length > 0 ? (
        <>
          <p>
            Nobody is removed from the server and no note is deleted. This is
            what changes:
          </p>
          <EffectList effects={effects} />
        </>
      ) : (
        <p>Nobody loses a Vault by this.</p>
      )}
    </ProvedDialog>
  );
}
