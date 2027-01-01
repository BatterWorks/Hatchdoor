import { useRef, useState, type FormEvent } from "react";

import { SettingsPart, type Back } from "../settings";
import {
  ErrorLine,
  FormButtons,
  ProofField,
  say,
  onDay,
  useProof,
  useStillHere,
  type OwnPage,
  type Refusal,
} from "../signing-in";
import {
  areSameVaults,
  changeKey,
  givesMore,
  madeOn,
  makeKey,
  type AgentKey,
  type AgentSwitches,
  type KeyDraft,
  type KeyOwner,
  type MadeKey,
} from "./agentKeys";
import { CancelKey } from "./CancelKey";
import { KeyBlock } from "./KeyBlock";
import { KeyFields } from "./KeyFields";
import { Clear } from "./KeyLines";
import {
  endIn,
  formOf,
  NEW_KEY,
  vaultsIn,
  wrongIn,
  type KeyForm,
  type WrongKey,
} from "./keyForm";

/** What the form of a key needs around its fields: the proof, what went wrong,
 * and sending it once. */
function useKeyForm(page: OwnPage, before: AgentKey | null = null) {
  const [form, setForm] = useState(before ? formOf(before) : NEW_KEY);
  const proof = useProof(
    page,
    !before || givesMore(before, { level: form.level, vaults: vaultsIn(form) }),
  );
  const [wrong, setWrong] = useState<WrongKey | null>(null);
  const [busy, setBusy] = useState(false);
  const nameField = useRef<HTMLInputElement>(null);

  const isWrong = (what: WrongKey) => {
    setWrong(what);
    if (what.at === "name") {
      nameField.current?.focus();
    }
  };
  /** `run` gives the refusal, or `null` once it is done. */
  const submit = async (
    event: FormEvent,
    run: (proof?: string) => Promise<Refusal | null>,
  ) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    const missing = wrongIn(form, before);
    if (missing) {
      isWrong(missing);
      return;
    }
    setWrong(null);
    if (!proof.ready()) {
      return;
    }
    setBusy(true);
    const refusal = await run(proof.given());
    setBusy(false);
    if (refusal && !proof.refused(refusal)) {
      isWrong({
        at:
          refusal.field === "name"
            ? "name"
            : refusal.field === "vaults" || refusal.code === "vault_not_found"
              ? "vaults"
              : refusal.field === "ends_at"
                ? "end"
                : null,
        message: refusal.message,
      });
    }
  };
  return {
    form,
    change: (next: KeyForm) => {
      setForm(next);
      setWrong(null);
    },
    wrong,
    busy,
    nameField,
    proof,
    submit,
  };
}

/** The page that makes a key, for the reader's own agent or, for an admin,
 * for somebody else's. It ends on the key itself, shown this once. */
export function MakeKey({
  page,
  owner,
  back,
}: {
  page: OwnPage;
  owner: KeyOwner;
  /** Also where the page goes once it is done. */
  back: Back;
}) {
  const { form, change, wrong, busy, nameField, proof, submit } =
    useKeyForm(page);
  const [made, setMade] = useState<MadeKey | null>(null);
  if (made) {
    return (
      <SettingsPart key="made" title={`The key for ${made.name}`} back={back}>
        <div className="settings-form is-page">
          <p>
            <b>You see this key only now.</b>{" "}
            {owner.you
              ? "Paste it into the agent, not into a note or a chat."
              : `Pass it to ${owner.name} yourself, in a way nobody else reads.`}{" "}
            If it gets lost, make a new one.
          </p>
          <KeyBlock made={made} onDone={back.onClick} />
        </div>
      </SettingsPart>
    );
  }
  return (
    <SettingsPart
      key="make"
      title={
        owner.you ? "Make an agent key" : `Make an agent key for ${owner.name}`
      }
      back={back}
    >
      <form
        className="settings-form is-page"
        onSubmit={(event) =>
          void submit(event, async (given) => {
            const answer = await makeKey(
              owner,
              {
                name: form.name.trim(),
                level: form.level,
                vaults: vaultsIn(form),
                ends_at: endIn(form) ?? null,
              },
              given,
            );
            if ("key" in answer) {
              setMade(answer);
              return null;
            }
            return answer;
          })
        }
        noValidate
      >
        {owner.you ? null : (
          <p>
            Their agent works as {owner.name}, never as you. You see the key
            once and pass it on yourself.
          </p>
        )}
        <NewKeyNotice switches={page.agents} />
        <KeyFields
          form={form}
          onChange={change}
          owner={owner}
          isAdmin={page.admin}
          wrong={wrong}
          nameField={nameField}
        />
        <ProofField proof={proof} />
        <ErrorLine message={wrong?.at === null ? wrong.message : null} />
        <FormButtons
          busy={busy}
          wait={proof.slowed.wait}
          isRefusedOnADemo={proof.isRefusedOnADemo}
          action="Make the key"
          onCancel={back.onClick}
        />
      </form>
    </SettingsPart>
  );
}

/** What the server's switches make of a key that is made now. */
function NewKeyNotice({ switches }: { switches: AgentSwitches }) {
  return switches.connect && switches.change_notes ? null : (
    <div className="settings-notice">
      {switches.connect
        ? "Agents may only read on this server right now, so any key only reads until an admin changes that."
        : "Agents can't connect to this server right now, so any key only works once an admin switches that back on."}
    </div>
  );
}

/** The page that changes a key of the reader's own, or cancels it. */
export function ChangeKey({
  page,
  agentKey,
  owner,
  back,
}: {
  page: OwnPage;
  agentKey: AgentKey;
  owner: KeyOwner;
  /** Also where the page goes once it is done. */
  back: Back;
}) {
  // As it was when the page was opened: a change reads the list again before
  // the page is left.
  const [before] = useState(agentKey);
  const { form, change, wrong, busy, nameField, proof, submit } = useKeyForm(
    page,
    before,
  );
  const stillHere = useStillHere();
  const [isCancelling, setIsCancelling] = useState(false);

  const save = async (given?: string): Promise<Refusal | null> => {
    const name = form.name.trim();
    const vaults = vaultsIn(form);
    const ends = endIn(form);
    const changes: Partial<KeyDraft> = {
      ...(name === before.name ? {} : { name }),
      ...(form.level === before.level ? {} : { level: form.level }),
      ...(areSameVaults(vaults, before.vaults) ? {} : { vaults }),
      ...(ends === undefined ? {} : { ends_at: ends }),
    };
    const isChanged = Object.keys(changes).length > 0;
    const refusal = isChanged ? await changeKey(before, changes, given) : null;
    if (!refusal) {
      if (stillHere.current) {
        back.onClick();
      }
      if (isChanged) {
        say(`${name} is changed. It works like this at once.`);
      }
    }
    return refusal;
  };
  return (
    <SettingsPart title={`Change ${before.name}`} back={back}>
      <form
        className="settings-form is-page"
        onSubmit={(event) => void submit(event, save)}
        noValidate
      >
        <p>
          {before.from_2x
            ? "All your 2.x agents share this one. You can only take away from it: it can't get a later end date or do more than now."
            : `The agent keeps the same key, so you don't have to paste anything again. It was ${madeOn(before)}.`}
        </p>
        <KeyFields
          form={form}
          onChange={change}
          owner={owner}
          isAdmin={page.admin}
          wrong={wrong}
          changing={before}
          nameField={nameField}
        />
        <ProofField proof={proof} />
        <ErrorLine message={wrong?.at === null ? wrong.message : null} />
        <FormButtons
          busy={busy}
          wait={proof.slowed.wait}
          isRefusedOnADemo={proof.isRefusedOnADemo}
          action="Save"
          onCancel={back.onClick}
        >
          <button
            type="button"
            className="settings-btn settings-btn-danger"
            disabled={busy}
            onClick={() => setIsCancelling(true)}
          >
            Cancel this key
          </button>
        </FormButtons>
      </form>
      {isCancelling ? (
        <CancelKey
          agentKey={before}
          owner={owner}
          onDone={back.onClick}
          onClose={() => setIsCancelling(false)}
        />
      ) : null}
    </SettingsPart>
  );
}

/** The page of a key that has ended, where all that is left is to take it off
 * the list. */
export function EndedKey({
  agentKey: key,
  back,
}: {
  agentKey: AgentKey;
  back: Back;
}) {
  return (
    <SettingsPart title={key.name} back={back}>
      <div className="settings-form is-page">
        <p>
          It ended on {onDay(key.ends_at ?? "")}. The agent that used it no
          longer gets in. It was {madeOn(key)}.
        </p>
        <div className="settings-modal-actions">
          <Clear
            agentKey={key}
            you
            className="settings-btn"
            onDone={back.onClick}
          />
        </div>
      </div>
    </SettingsPart>
  );
}
