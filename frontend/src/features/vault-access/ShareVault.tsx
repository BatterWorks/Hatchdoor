import { useRef, useState } from "react";
import { useNavigate } from "react-router-dom";

import { isDemoRefusal } from "../../lib/nothingChanges";
import type { Grant, GrantLevel, VaultAccess, VaultSummary } from "../../types";
import { loadPeople, shownName, usePeople } from "../people";
import { SettingsModal } from "../settings";
import {
  DemoRefusal,
  ErrorLine,
  ProvedDialog,
  type Refusal,
} from "../signing-in";
import { AccessList } from "./AccessList";
import { EffectList } from "./EffectList";
import { effectsOf, useHeldEffects } from "./effects";
import {
  isGroup,
  keyOf,
  nameOf,
  throughGroup,
  withoutGrant,
  type Holder,
} from "./reach";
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
  const [refused, setRefused] = useState<Refusal | null>(null);
  const [busy, setBusy] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);

  const change = async (
    holder: Holder,
    level: GrantLevel,
  ): Promise<Refusal | null> => {
    setRefused(null);
    setBusy(true);
    setChosen({ [keyOf(holder)]: level });
    const refusal = await share(vault.vault_id, holder, level);
    setChosen({});
    setBusy(false);
    setRefused(refusal);
    return refusal;
  };

  if (stopping) {
    return (
      <StopSharing
        vault={vault}
        access={access}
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
      {isDemoRefusal(refused) ? (
        <DemoRefusal />
      ) : (
        <ErrorLine message={refused?.message ?? null} />
      )}
      <AccessList
        access={access}
        control={(grant) => (
          <>
            <LevelChoice
              label={`Level for ${nameOf(grant)}`}
              level={chosen[keyOf(grant)] ?? grant.level}
              disabled={busy}
              onChange={(level) => void change(grant, level)}
            />
            <button
              type="button"
              className="settings-mini"
              aria-label={`Stop sharing with ${nameOf(grant)}`}
              disabled={busy}
              onClick={() => {
                setRefused(null);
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
  onAdd: (holder: Holder, level: GrantLevel) => Promise<Refusal | null>;
}) {
  const { people, groups, answered } = usePeople();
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
  if (people.length === 1 && groups.length === 0) {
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
  const inIt = new Set(access.shared_with.map(keyOf));
  const offered = (holder: Holder, name: string) => ({
    holder,
    name,
    key: keyOf(holder),
  });
  const parts = [
    {
      title: "Groups",
      others: groups.map(({ id, name }) => offered({ group_id: id }, name)),
    },
    {
      title: "People",
      others: people
        .filter(({ id }) => id !== access.owner?.person_id)
        .map((person) => offered({ person_id: person.id }, shownName(person))),
    },
  ]
    .map(({ title, others }) => ({
      title,
      others: others.filter(({ key }) => !inIt.has(key)),
    }))
    .filter(({ others }) => others.length > 0);
  if (parts.length === 0) {
    return null;
  }
  const all = parts.flatMap(({ others }) => others);
  const chosen = all.find(({ key }) => key === picked) ?? all[0];
  return (
    <form
      className="vault-access-add"
      onSubmit={(event) => {
        event.preventDefault();
        void onAdd(chosen.holder, level).then((refusal) => {
          if (!refusal) {
            setLevel("read");
          }
        });
      }}
    >
      <select
        className="settings-input"
        aria-label="Person or group"
        value={chosen.key}
        disabled={busy}
        onChange={(event) => setPicked(event.target.value)}
      >
        {parts.map(({ title, others }) => (
          <optgroup key={title} label={title}>
            {others.map(({ key, name }) => (
              <option key={key} value={key}>
                {name}
              </option>
            ))}
          </optgroup>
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
  access,
  grant,
  onClose,
}: Shared & {
  grant: Grant;
  onClose: () => void;
}) {
  const { effects, hold, letGo } = useHeldEffects(
    effectsOf([vault], () => withoutGrant(access, grant)),
  );
  const name = nameOf(grant);
  const you = !isGroup(grant) && grant.you;
  const through = isGroup(grant)
    ? undefined
    : throughGroup(access, grant.person_id);
  return (
    <ProvedDialog
      className="vault-access-dialog"
      title={`Stop sharing with ${you ? "yourself" : name}?`}
      action="Stop sharing"
      page={null}
      isProofAsked={false}
      run={async () => {
        hold();
        const refusal = await stopSharing(vault.vault_id, grant);
        if (refusal) {
          letGo();
        }
        return refusal;
      }}
      done={null}
      onDone={onClose}
      onCancel={onClose}
    >
      {isGroup(grant) ? (
        effects.length > 0 ? (
          <>
            <p>This is what changes, at once and for their agents too:</p>
            <EffectList effects={effects} />
          </>
        ) : (
          <p>
            {grant.people.length > 0
              ? "Nobody loses the Vault: they all get in another way."
              : "Nobody is in this group, so nobody loses the Vault."}
          </p>
        )
      ) : through ? (
        <div className="settings-notice settings-notice-warn">
          {you ? "You still get" : `${name} still gets`} in through{" "}
          {through.name}, at {LEVELS[through.level].toLowerCase()}. To keep{" "}
          {you ? "yourself" : "them"} out, stop sharing with {through.name} too.
        </div>
      ) : (
        <p>
          {you
            ? "You and your agents can no longer read this Vault. You can still manage it."
            : `${name} loses this Vault at once, and so do their agents.`}
        </p>
      )}
    </ProvedDialog>
  );
}
