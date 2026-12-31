import { useRef, useState } from "react";
import { useNavigate } from "react-router-dom";

import type { Grant, GrantLevel, VaultAccess, VaultSummary } from "../../types";
import { loadPeople, usePeople } from "../people";
import { SettingsModal } from "../settings";
import { ErrorLine, ProvedDialog, type Refusal } from "../signing-in";
import { AccessList } from "./AccessList";
import { LEVELS, share, stopSharing } from "./vaultAccess";

type Shared = { vault: VaultSummary; access: VaultAccess };

/** The window that says who can open a Vault, for whoever decides about it.
 * Every choice in it is saved at once. */
export function ShareVault({
  vault,
  access,
  onClose,
}: Shared & { onClose: () => void }) {
  const [stopping, setStopping] = useState<Grant | null>(null);
  // What was just chosen for somebody, until the list says it too.
  const [chosen, setChosen] = useState<Record<string, GrantLevel>>({});
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);

  const change = async (
    personId: string,
    level: GrantLevel,
  ): Promise<Refusal | null> => {
    setError(null);
    setBusy(true);
    setChosen({ [personId]: level });
    const refusal = await share(vault.vault_id, personId, level);
    setChosen({});
    setBusy(false);
    setError(refusal?.message ?? null);
    return refusal;
  };

  if (stopping) {
    return (
      <StopSharing
        vault={vault}
        grant={stopping}
        onClose={() => setStopping(null)}
      />
    );
  }
  const title = `Share ${vault.name}`;
  return (
    <SettingsModal
      label={title}
      className="vault-access-dialog"
      onClose={onClose}
      initialFocus={heading}
    >
      <h3 ref={heading} tabIndex={-1}>
        {title}
      </h3>
      <AddSomebody access={access} busy={busy} onAdd={change} />
      <ErrorLine message={error} />
      <AccessList
        access={access}
        control={(grant) => (
          <>
            <LevelChoice
              label={`Level for ${grant.sign_in_name}`}
              level={chosen[grant.person_id] ?? grant.level}
              disabled={busy}
              onChange={(level) => void change(grant.person_id, level)}
            />
            <button
              type="button"
              className="settings-mini"
              aria-label={`Stop sharing with ${grant.sign_in_name}`}
              disabled={busy}
              onClick={() => {
                setError(null);
                setStopping(grant);
              }}
            >
              Stop
            </button>
          </>
        )}
      />
      {access.shared_with.length === 0 ? (
        <p className="vault-access-alone">
          Nobody else can open this Vault. Admins can't read it either, unless
          they give themselves access, and then you see them here.
        </p>
      ) : null}
      <div className="settings-modal-actions">
        <button
          type="button"
          className="settings-btn settings-btn-hot"
          onClick={onClose}
        >
          Done
        </button>
      </div>
    </SettingsModal>
  );
}

function LevelChoice({
  label,
  level,
  disabled,
  onChange,
}: {
  label: string;
  level: GrantLevel;
  disabled: boolean;
  onChange: (level: GrantLevel) => void;
}) {
  return (
    <select
      className="settings-input"
      aria-label={label}
      value={level}
      disabled={disabled}
      onChange={(event) => onChange(event.target.value as GrantLevel)}
    >
      {Object.entries(LEVELS).map(([value, name]) => (
        <option key={value} value={value}>
          {name}
        </option>
      ))}
    </select>
  );
}

function AddSomebody({
  access,
  busy,
  onAdd,
}: {
  access: VaultAccess;
  busy: boolean;
  onAdd: (personId: string, level: GrantLevel) => Promise<Refusal | null>;
}) {
  const { people, answered } = usePeople();
  const navigate = useNavigate();
  const [picked, setPicked] = useState<string | null>(null);
  const [level, setLevel] = useState<GrantLevel>("read");

  if (!people) {
    return answered ? (
      <div className="settings-notice settings-notice-err" role="alert">
        Could not read who is on this server.{" "}
        <button
          type="button"
          className="settings-link"
          onClick={() => void loadPeople()}
        >
          Try again
        </button>
      </div>
    ) : null;
  }
  if (people.length === 1) {
    return (
      <div className="settings-notice">
        You are the only person on this server, so there is nobody to share with
        yet.{" "}
        {people[0].admin ? (
          <button
            type="button"
            className="settings-link"
            onClick={() => void navigate("/settings?page=people")}
          >
            Add a person
          </button>
        ) : null}
      </div>
    );
  }
  const inIt = new Set(access.shared_with.map((grant) => grant.person_id));
  const others = people.filter(
    ({ id }) => id !== access.owner?.person_id && !inIt.has(id),
  );
  if (others.length === 0) {
    return null;
  }
  const chosen = others.find(({ id }) => id === picked) ?? others[0];
  return (
    <form
      className="vault-access-add"
      onSubmit={(event) => {
        event.preventDefault();
        void onAdd(chosen.id, level).then((refusal) => {
          if (!refusal) {
            setLevel("read");
          }
        });
      }}
    >
      <select
        className="settings-input"
        aria-label="Person"
        value={chosen.id}
        disabled={busy}
        onChange={(event) => setPicked(event.target.value)}
      >
        {others.map(({ id, sign_in_name: name, you }) => (
          <option key={id} value={id}>
            {you ? `${name} (you)` : name}
          </option>
        ))}
      </select>
      <LevelChoice
        label="Level"
        level={level}
        disabled={busy}
        onChange={setLevel}
      />
      <button
        type="submit"
        className="settings-btn settings-btn-hot"
        disabled={busy}
      >
        Share
      </button>
    </form>
  );
}

function StopSharing({
  vault,
  grant: { person_id: id, sign_in_name: name, you },
  onClose,
}: {
  vault: VaultSummary;
  grant: Grant;
  onClose: () => void;
}) {
  return (
    <ProvedDialog
      className="vault-access-dialog"
      title={`Stop sharing with ${you ? "yourself" : name}?`}
      action="Stop sharing"
      page={null}
      isProofAsked={false}
      run={() => stopSharing(vault.vault_id, id)}
      done={null}
      onDone={onClose}
      onCancel={onClose}
    >
      <p>
        {you
          ? "You can no longer read this Vault. You can still manage it."
          : `${name} loses this Vault at once.`}
      </p>
    </ProvedDialog>
  );
}
