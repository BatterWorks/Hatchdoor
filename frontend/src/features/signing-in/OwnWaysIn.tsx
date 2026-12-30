import { useEffect, useRef, useState, type FormEvent } from "react";

import { useIsMobile } from "../../hooks/useIsMobile";
import { SettingsLine } from "../settings";
import { PasswordField } from "./AccessBox";
import { AddAuthenticator } from "./AddAuthenticator";
import { nameOf, onDay, othersOf } from "./deviceWords";
import { isWholeCode, NOT_A_CODE } from "./digits";
import { ErrorLine } from "./ErrorLine";
import { ListOf } from "./ListOf";
import {
  changePassword,
  offerAuthenticator,
  proofStands,
  replaceAuthenticator,
  say,
  type OwnPage,
} from "./ownPage";
import { missingChars, passwordHint, tooShort } from "./passwordRules";
import { ProofDialog, ProofField } from "./Proof";
import type { NewAuthenticator } from "./signInApi";
import { useProof } from "./useProof";
import { useStillHere } from "./useStillHere";

export function OwnWaysIn({
  page,
  onChangePassword,
  onNewPhone,
}: {
  page: OwnPage;
  onChangePassword: () => void;
  onNewPhone: () => void;
}) {
  const changed = page.password?.changed_at;
  const added = page.authenticator?.added_at;
  return (
    <>
      <SettingsLine
        title="Password"
        control={
          <button
            type="button"
            className="settings-mini"
            aria-label="Change your password"
            onClick={onChangePassword}
          >
            Change
          </button>
        }
      >
        {changed ? `Changed on ${onDay(changed)}. ` : ""}It is your only way in,
        so it can't be removed.
      </SettingsLine>
      <SettingsLine
        title="Code from your phone"
        control={
          <button type="button" className="settings-mini" onClick={onNewPhone}>
            New phone
          </button>
        }
      >
        {added ? `Set up on ${onDay(added)}. ` : ""}Asked after your password,
        and before a change like the ones on this page.
      </SettingsLine>
    </>
  );
}

/** Whether the change signs the other devices out, asked when there are any. */
function SignOutOthers({
  page,
  checked,
  onChange,
}: {
  page: OwnPage;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  const others = othersOf(page);
  return others.length > 0 ? (
    <label className="access-tick">
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span>
        Sign out my other devices
        <small>
          <ListOf names={others.map(nameOf)} />
        </small>
      </span>
    </label>
  ) : null;
}

const alsoSignedOut = (page: OwnPage, signOutOthers: boolean) =>
  signOutOthers && othersOf(page).length > 0
    ? " Your other devices are signed out."
    : "";

export function ChangePassword({
  page,
  onDone,
  onCancel,
}: {
  page: OwnPage;
  onDone: () => void;
  onCancel: () => void;
}) {
  const proof = useProof(page);
  const stillHere = useStillHere();
  const [current, setCurrent] = useState("");
  const [fresh, setFresh] = useState("");
  const [signOutOthers, setSignOutOthers] = useState(true);
  const [wrong, setWrong] = useState<{
    at: "current" | "fresh" | null;
    message: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const onPhone = useIsMobile(640);
  const currentField = useRef<HTMLInputElement>(null);
  const freshField = useRef<HTMLInputElement>(null);

  const isWrong = (at: "current" | "fresh", message: string) => {
    setWrong({ at, message });
    (at === "current" ? currentField : freshField).current?.focus();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    if (current === "") {
      isWrong("current", "Type the password you have now.");
      return;
    }
    if (missingChars(fresh) > 0) {
      isWrong("fresh", tooShort());
      return;
    }
    setWrong(null);
    if (!proof.ready()) {
      return;
    }
    setBusy(true);
    const refusal = await changePassword({
      current,
      fresh,
      signOutOthers,
      proof: proof.given(),
    });
    setBusy(false);
    if (!refusal) {
      if (stillHere.current) {
        onDone();
      }
      say(`Your password is changed.${alsoSignedOut(page, signOutOthers)}`);
    } else if (proof.refused(refusal)) {
      return;
    } else if (refusal.field === "current_password") {
      setCurrent("");
      isWrong("current", refusal.message);
    } else if (refusal.field === "new_password") {
      isWrong("fresh", refusal.message);
    } else {
      setWrong({ at: null, message: refusal.message });
    }
  };
  const at = (field: "current" | "fresh") =>
    wrong?.at === field ? wrong.message : null;
  return (
    <form
      className="settings-form is-page"
      onSubmit={(event) => void submit(event)}
      noValidate
    >
      {/* For a password manager, which keeps the two together. */}
      <input
        type="text"
        name="username"
        autoComplete="username"
        value={page.sign_in_name}
        readOnly
        hidden
      />
      <PasswordField
        label="Current password"
        value={current}
        onChange={setCurrent}
        inputRef={currentField}
        autoFocus={!onPhone}
        error={at("current")}
        look="settings"
      />
      <PasswordField
        label="New password"
        value={fresh}
        onChange={setFresh}
        inputRef={freshField}
        fresh
        hint={passwordHint(fresh)}
        error={at("fresh")}
        look="settings"
      />
      <SignOutOthers
        page={page}
        checked={signOutOthers}
        onChange={setSignOutOthers}
      />
      <ProofField proof={proof} />
      <ErrorLine message={wrong?.at === null ? wrong.message : null} />
      <FormButtons busy={busy} action="Change password" onCancel={onCancel} />
    </form>
  );
}

/** Take the codes from another phone. The proof comes first: it is a code of
 * the old one, which may be out of reach by the end. */
export function NewPhone({
  page,
  onDone,
  onCancel,
}: {
  page: OwnPage;
  onDone: () => void;
  onCancel: () => void;
}) {
  const stillHere = useStillHere();
  const [asking, setAsking] = useState(() => !proofStands(page));
  const [authenticator, setAuthenticator] = useState<NewAuthenticator | null>(
    null,
  );
  const [digits, setDigits] = useState("");
  const [signOutOthers, setSignOutOthers] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [notOffered, setNotOffered] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const digitsField = useRef<HTMLInputElement>(null);

  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let gone = false;
    void offerAuthenticator().then((offered) => {
      if (gone) {
        return;
      }
      if ("key" in offered) {
        setNotOffered(null);
        setAuthenticator(offered);
      } else {
        setNotOffered(offered.message);
      }
    });
    return () => {
      gone = true;
    };
  }, [attempt]);

  const finish = async () => {
    if (busy || !authenticator) {
      return;
    }
    if (!isWholeCode(digits)) {
      setError(NOT_A_CODE);
      digitsField.current?.focus();
      return;
    }
    setError(null);
    setBusy(true);
    const refusal = await replaceAuthenticator({
      key: authenticator.key,
      digits,
      signOutOthers,
    });
    setBusy(false);
    if (!refusal) {
      if (stillHere.current) {
        onDone();
      }
      say(
        `Codes now come from the new phone. The old one no longer works.${alsoSignedOut(page, signOutOthers)}`,
      );
    } else if (refusal.code === "proof_needed") {
      setAsking(true);
    } else {
      setError(refusal.message);
      if (refusal.code === "wrong_authenticator_code") {
        setDigits("");
        digitsField.current?.focus();
      }
    }
  };
  return (
    <>
      {asking ? (
        <ProofDialog onProved={() => setAsking(false)} onCancel={onCancel} />
      ) : null}
      <form
        className="settings-form is-page"
        onSubmit={(event) => {
          event.preventDefault();
          void finish();
        }}
        noValidate
      >
        <p>Your old phone keeps working until you finish here.</p>
        {authenticator && !asking ? (
          <AddAuthenticator
            authenticator={authenticator}
            digits={digits}
            onDigits={(typed) => {
              setDigits(typed);
              setError(null);
            }}
            digitsRef={digitsField}
            error={error}
            replacing
          />
        ) : null}
        {notOffered ? (
          <div className="settings-notice settings-notice-err" role="alert">
            {notOffered}{" "}
            <button
              type="button"
              className="settings-link"
              onClick={() => setAttempt(attempt + 1)}
            >
              Try again
            </button>
          </div>
        ) : null}
        {asking ? null : (
          <>
            <SignOutOthers
              page={page}
              checked={signOutOthers}
              onChange={setSignOutOthers}
            />
            <FormButtons
              busy={busy || !authenticator}
              action="Use the new phone"
              onCancel={onCancel}
            />
          </>
        )}
      </form>
    </>
  );
}

function FormButtons({
  busy,
  action,
  onCancel,
}: {
  busy: boolean;
  action: string;
  onCancel: () => void;
}) {
  return (
    <div className="settings-modal-actions">
      <button
        type="submit"
        className="settings-btn settings-btn-hot"
        disabled={busy}
      >
        {action}
      </button>
      <button type="button" className="settings-btn" onClick={onCancel}>
        Cancel
      </button>
    </div>
  );
}
