import { useEffect, useRef, useState, type FormEvent } from "react";

import { useIsMobile } from "../../hooks/useIsMobile";
import { isDemoRefusal, sayNothingChanges } from "../../lib/nothingChanges";
import { isVisitor } from "../../lib/visiting";
import { SettingsLine } from "../settings";
import { PasswordField } from "./AccessBox";
import { AddAuthenticator } from "./AddAuthenticator";
import { nameOf, onDay, othersOf } from "./deviceWords";
import { isWholeCode, NOT_A_CODE } from "./digits";
import { ErrorLine } from "./ErrorLine";
import { FormButtons } from "./FormButtons";
import { ListOf } from "./ListOf";
import {
  addPassword,
  changePassword,
  giveUpCode,
  mayStopCodes,
  offerAuthenticator,
  proofStands,
  removePassword,
  replaceAuthenticator,
  say,
  workingTie,
  type OwnPage,
} from "./ownPage";
import {
  ALONE,
  missingChars,
  passwordHint,
  tooShort,
  WITH_A_CODE,
} from "./passwordRules";
import { OwnServiceLines, SignedOutWithIt } from "./OwnService";
import { ProofDialog, ProofField, ProvedDialog } from "./Proof";
import type { NewAuthenticator } from "./signInApi";
import { useProof } from "./useProof";
import { useStillHere } from "./useStillHere";

export function OwnWaysIn({
  page,
  onChangePassword,
  onRemovePassword,
  onNewPhone,
  onNoCode,
  onTie,
  onUntie,
}: {
  page: OwnPage;
  /** Or choose one, for someone who has none. */
  onChangePassword: () => void;
  onRemovePassword: () => void;
  onNewPhone: () => void;
  /** Someone an admin excused from a code stops using theirs. */
  onNoCode: () => void;
  onTie: () => void;
  onUntie: () => void;
}) {
  const changed = page.password?.changed_at;
  const added = page.authenticator?.added_at;
  const service = workingTie(page);
  const isWithoutPassword = page.password === null;
  return (
    <>
      <SettingsLine
        title="Password"
        control={
          <>
            <button
              type="button"
              className="settings-mini"
              aria-label={
                isWithoutPassword
                  ? "Choose one: a password"
                  : "Change your password"
              }
              onClick={onChangePassword}
            >
              {isWithoutPassword ? "Choose one" : "Change"}
            </button>
            {service && !isWithoutPassword ? (
              <button
                type="button"
                className="settings-mini"
                aria-label="Remove your password"
                onClick={onRemovePassword}
              >
                Remove
              </button>
            ) : null}
          </>
        }
      >
        {isWithoutPassword
          ? `You have none. ${page.tie?.service ?? "The sign-in service"} is your only way in.`
          : `${changed ? `Changed on ${onDay(changed)}. ` : ""}${
              service ? "" : "It is your only way in, so it can't be removed."
            }`}
      </SettingsLine>
      <SettingsLine
        title="Code from your phone"
        control={
          <>
            {page.authenticator || page.password ? (
              <button
                type="button"
                className="settings-mini"
                onClick={onNewPhone}
              >
                {page.authenticator ? "New phone" : "Set one up"}
              </button>
            ) : null}
            {mayStopCodes(page) ? (
              <button
                type="button"
                className="settings-mini"
                onClick={onNoCode}
              >
                Stop using it
              </button>
            ) : null}
          </>
        }
      >
        {page.authenticator
          ? `${added ? `Set up on ${onDay(added)}. ` : ""}${
              isWithoutPassword
                ? "Asked before a change like the ones on this page, and when you sign in without a passkey or a second step."
                : "Asked after your password, and before a change like the ones on this page."
            }`
          : isWithoutPassword
            ? `Not needed. ${page.tie?.service ?? "The sign-in service"} does its own check.`
            : page.code_needed
              ? "None yet. You set one up the next time you sign in."
              : `An admin decided you don't need one. With a code, a password of ${WITH_A_CODE} characters is enough.`}
      </SettingsLine>
      <OwnServiceLines page={page} onTie={onTie} onUntie={onUntie} />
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
  onForgotten,
  onDone,
  onCancel,
}: {
  page: OwnPage;
  /** To take it off instead, for someone who still gets in without it. */
  onForgotten: () => void;
  onDone: () => void;
  onCancel: () => void;
}) {
  // Without a code the current password is the proof as well.
  const isAlone = !page.authenticator;
  const service = workingTie(page);
  const proof = useProof(page, !isAlone);
  const stillHere = useStillHere();
  const least = isAlone ? ALONE : WITH_A_CODE;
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
    // Nobody types a password on a demo, and the server refuses the change.
    if (current === "" && !isVisitor()) {
      isWrong("current", "Type the password you have now.");
      return;
    }
    if (missingChars(fresh, least) > 0 && !isVisitor()) {
      isWrong("fresh", tooShort(least));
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
      proof: isAlone ? current : proof.given(),
    });
    setBusy(false);
    if (!refusal) {
      if (stillHere.current) {
        onDone();
      }
      say(`Your password is changed.${alsoSignedOut(page, signOutOthers)}`);
    } else if (isAlone && refusal.code === "wrong_proof") {
      setCurrent("");
      isWrong("current", refusal.message);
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
      {service ? (
        <p className="settings-row-help">
          Forgot it? You still get in with {service}, so you can{" "}
          <button type="button" className="settings-link" onClick={onForgotten}>
            remove it
          </button>{" "}
          and choose a new one.
        </p>
      ) : null}
      <PasswordField
        label="New password"
        value={fresh}
        onChange={setFresh}
        inputRef={freshField}
        fresh
        hint={passwordHint(fresh, least)}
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
      <FormButtons
        busy={busy}
        wait={proof.slowed.wait}
        isRefusedOnADemo={proof.isRefusedOnADemo}
        action="Change password"
        onCancel={onCancel}
      />
    </form>
  );
}

/** Choose a password beside the outside sign-in service, which was the only way
 * in until now. */
export function AddPassword({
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
  const least = page.authenticator || page.code_needed ? WITH_A_CODE : ALONE;
  const [fresh, setFresh] = useState("");
  const [wrong, setWrong] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const onPhone = useIsMobile(640);
  const field = useRef<HTMLInputElement>(null);
  const isWrong = (message: string) => {
    setWrong(message);
    field.current?.focus();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    setError(null);
    if (missingChars(fresh, least) > 0 && !isVisitor()) {
      isWrong(tooShort(least));
      return;
    }
    setWrong(null);
    if (!proof.ready()) {
      return;
    }
    setBusy(true);
    const refusal = await addPassword(fresh, proof.given());
    setBusy(false);
    if (!refusal) {
      if (stillHere.current) {
        onDone();
      }
      say("Your password is saved. You can now sign in with it too.");
    } else if (proof.refused(refusal)) {
      return;
    } else if (refusal.field === "new_password") {
      isWrong(refusal.message);
    } else {
      setError(refusal.message);
    }
  };
  return (
    <form
      className="settings-form is-page"
      onSubmit={(event) => void submit(event)}
      noValidate
    >
      <p>
        With a password you can also sign in when{" "}
        {page.tie?.service ?? "the sign-in service"} is down.
        {page.code_needed && !page.authenticator
          ? " Hatchdoor then also asks for a code from your phone, which you set up at your next sign-in with the password."
          : null}
      </p>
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
        value={fresh}
        onChange={setFresh}
        inputRef={field}
        fresh
        autoFocus={!onPhone}
        hint={passwordHint(fresh, least)}
        error={wrong}
        look="settings"
      />
      <ProofField proof={proof} />
      <ErrorLine message={error} />
      <FormButtons
        busy={busy}
        wait={proof.slowed.wait}
        isRefusedOnADemo={proof.isRefusedOnADemo}
        action="Save password"
        onCancel={onCancel}
      />
    </form>
  );
}

export function RemovePassword({
  page,
  service: serviceNow,
  onDone,
  onCancel,
}: {
  page: OwnPage;
  /** Which lets them in from then on. */
  service: string;
  onDone: () => void;
  onCancel: () => void;
}) {
  // As they were when the question came up.
  const [service] = useState(serviceNow);
  const [signedOut] = useState(() =>
    othersOf(page)
      .filter((signIn) => signIn.way_in === "password")
      .map(nameOf),
  );
  return (
    <ProvedDialog
      title="Remove your password?"
      action="Remove password"
      page={page}
      run={removePassword}
      done={`Your password is removed. You sign in with ${service}.`}
      onDone={onDone}
      onCancel={onCancel}
      className="own-dialog"
    >
      <p>
        From then on you sign in with {service} only. Nobody can guess a
        password you don't have. You can choose a new one here any time.
      </p>
      <p>
        If {service} stops working,{" "}
        {page.admin
          ? "you need another admin, or the command on the server, to get in."
          : "an admin has to help you in."}
      </p>
      <SignedOutWithIt devices={signedOut} came="with" />
    </ProvedDialog>
  );
}

/** Stop being asked for a code. The password stands alone from then on, so a
 * longer one comes with it. */
export function StopUsingCode({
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
  const [fresh, setFresh] = useState("");
  const [signOutOthers, setSignOutOthers] = useState(true);
  const [wrong, setWrong] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const onPhone = useIsMobile(640);
  const field = useRef<HTMLInputElement>(null);
  const isWrong = (message: string) => {
    setWrong(message);
    field.current?.focus();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) {
      return;
    }
    if (missingChars(fresh, ALONE) > 0 && !isVisitor()) {
      isWrong(tooShort(ALONE));
      return;
    }
    setWrong(null);
    setError(null);
    if (!proof.ready()) {
      return;
    }
    setBusy(true);
    const refusal = await giveUpCode({
      fresh,
      signOutOthers,
      proof: proof.given(),
    });
    setBusy(false);
    if (!refusal) {
      if (stillHere.current) {
        onDone();
      }
      say(
        `Hatchdoor no longer asks you for a code. Your new password is saved.${alsoSignedOut(page, signOutOthers)}`,
      );
    } else if (proof.refused(refusal)) {
      return;
    } else if (refusal.field === "new_password") {
      isWrong(refusal.message);
    } else {
      setError(refusal.message);
    }
  };
  return (
    <form
      className="settings-form is-page"
      onSubmit={(event) => void submit(event)}
      noValidate
    >
      <p>
        Then your password alone lets you in, so it has to be longer. Choose one
        of at least {ALONE} characters.
      </p>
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
        label="New password"
        value={fresh}
        onChange={setFresh}
        inputRef={field}
        fresh
        autoFocus={!onPhone}
        hint={passwordHint(fresh, ALONE)}
        error={wrong}
        look="settings"
      />
      <SignOutOthers
        page={page}
        checked={signOutOthers}
        onChange={setSignOutOthers}
      />
      <ProofField proof={proof} />
      <ErrorLine message={error} />
      <FormButtons
        busy={busy}
        wait={proof.slowed.wait}
        isRefusedOnADemo={proof.isRefusedOnADemo}
        action="Stop using it"
        isDanger
        onCancel={onCancel}
      />
    </form>
  );
}

/** Take the codes from another phone, or from the first one. The proof comes
 * first: it can be a code of the old one, which may be out of reach by the
 * end. */
export function NewPhone({
  page,
  onDone,
  onCancel,
  onRefused,
}: {
  page: OwnPage;
  onDone: () => void;
  onCancel: () => void;
  /** A demo gives no key to scan, so there is no form. */
  onRefused: () => void;
}) {
  const stillHere = useStillHere();
  // It is on the page from the moment it counts, before this form is gone.
  const [isFirst] = useState(!page.authenticator);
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
  const [isRefusedOnADemo, setIsRefusedOnADemo] = useState(false);
  const leave = useRef(onRefused);
  useEffect(() => {
    leave.current = onRefused;
  });

  useEffect(() => {
    let gone = false;
    void offerAuthenticator().then((offered) => {
      if (gone) {
        return;
      }
      if ("key" in offered) {
        setNotOffered(null);
        setAuthenticator(offered);
      } else if (isDemoRefusal(offered)) {
        sayNothingChanges();
        leave.current();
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
        `${
          isFirst
            ? "Hatchdoor asks for a code from now on."
            : "Codes now come from the new phone. The old one no longer works."
        }${alsoSignedOut(page, signOutOthers)}`,
      );
    } else if (refusal.code === "proof_needed") {
      setAsking(true);
    } else if (isDemoRefusal(refusal)) {
      setIsRefusedOnADemo(true);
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
        <ProofDialog
          page={page}
          onProved={() => setAsking(false)}
          onCancel={onCancel}
        />
      ) : null}
      <form
        className="settings-form is-page"
        onSubmit={(event) => {
          event.preventDefault();
          void finish();
        }}
        noValidate
      >
        <p>
          {isFirst
            ? "Besides your password, Hatchdoor then asks for six digits that only your phone shows."
            : "Your old phone keeps working until you finish here."}
        </p>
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
            look="settings"
            isAnother={!isFirst}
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
              isRefusedOnADemo={isRefusedOnADemo}
              action={isFirst ? "Start using codes" : "Use the new phone"}
              onCancel={onCancel}
            />
          </>
        )}
      </form>
    </>
  );
}
