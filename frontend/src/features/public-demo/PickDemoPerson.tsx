import { useId, useState, type FormEvent } from "react";

import {
  ErrorLine,
  FormButtons,
  ProofField,
  say,
  useProof,
  useStillHere,
  type OwnPage,
} from "../signing-in";
import { CouldNotRead } from "./CouldNotRead";
import {
  pickDemoPerson,
  usePublicDemo,
  type Candidate,
  type DemoReport,
} from "./publicDemo";
import { WhatVisitorsSee } from "./WhatVisitorsSee";

type Props = {
  page: OwnPage | null;
  onDone: () => void;
  onCancel: () => void;
};

/** Picks whom visitors look around as. What they would see changes with the
 * person, before anything is saved. */
export function PickDemoPerson(props: Props) {
  const { report, readAgain } = usePublicDemo();
  if (!report) {
    return report === null ? <CouldNotRead onAgain={readAgain} /> : null;
  }
  return <Picker {...props} report={report} />;
}

const optionFor = (
  { sign_in_name: name, admin, joined }: Candidate,
  yours?: string,
) =>
  `${name}${name === yours ? " (you)" : ""}${admin ? ", admin" : joined ? "" : ", invited"}`;

function Picker({
  report,
  page,
  onDone,
  onCancel,
}: Props & { report: DemoReport }) {
  const id = useId();
  const proof = useProof(page);
  const stillHere = useStillHere();
  const [personId, setPersonId] = useState(report.person_id);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const person = report.people.find((each) => each.id === personId) ?? null;
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    setError(null);
    if (!proof.ready()) {
      return;
    }
    setBusy(true);
    const refusal = await pickDemoPerson(personId, proof.given());
    setBusy(false);
    if (refusal) {
      if (!proof.refused(refusal)) {
        setError(refusal.message);
      }
      return;
    }
    if (stillHere.current) {
      onDone();
    }
    say(
      person
        ? `Saved. The next time this server is a demo, visitors look around as ${person.sign_in_name}.`
        : "Saved. Nobody is picked any more.",
    );
  };
  return (
    <form
      className="settings-form demo-pick"
      onSubmit={(event) => void submit(event)}
      noValidate
    >
      <p>
        Visitors see the app exactly as this person does. An admin shows the
        most.
      </p>
      <div className="settings-field">
        <label className="settings-row-label" htmlFor={id}>
          Person
        </label>
        <select
          id={id}
          className="settings-input"
          aria-invalid={error !== null || undefined}
          aria-describedby={error ? `${id}-error` : undefined}
          value={personId ?? ""}
          onChange={(event) => {
            setPersonId(event.target.value || null);
            setError(null);
          }}
        >
          <option value="">Nobody: only the notes, of every Vault</option>
          {report.people.map((each) => (
            <option key={each.id} value={each.id}>
              {optionFor(each, page?.sign_in_name)}
            </option>
          ))}
        </select>
        <ErrorLine id={`${id}-error`} message={error} />
      </div>
      <WhatVisitorsSee report={report} person={person} />
      <ProofField proof={proof} />
      <FormButtons
        busy={busy}
        wait={proof.slowed.wait}
        isRefusedOnADemo={proof.isRefusedOnADemo}
        action="Save"
        onCancel={onCancel}
      />
    </form>
  );
}
