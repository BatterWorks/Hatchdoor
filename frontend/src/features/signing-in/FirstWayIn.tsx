import type { ReactNode } from "react";

import {
  AccessError,
  AccessPage,
  KeepSignedIn,
  PasswordField,
  SubmitButton,
} from "./AccessBox";
import { AddAuthenticator } from "./AddAuthenticator";
import { passwordHint } from "./passwordRules";
import type { JoiningSteps } from "./useFirstWayIn";

/** The two pages on which someone who comes in by a one-time link chooses a
 * password and adds their authenticator app. */
export function FirstWayIn({
  joining,
  name,
  steps: [passwordStep, phoneStep],
  welcome,
  isReset = false,
  endsWithPassword = false,
  end,
  onBack,
}: {
  joining: JoiningSteps;
  /** Their sign-in name. */
  name: string;
  /** "Step 2 of 3" on each of them. */
  steps: [string, string];
  /** What the first says before it asks anything, when nothing came before
   * it. */
  welcome?: { title: string; text: ReactNode };
  /** Whether the password takes the place of one they had. */
  isReset?: boolean;
  /** Whether nothing comes after it. */
  endsWithPassword?: boolean;
  /** What the last button says. */
  end: string;
  /** To what came before the password. */
  onBack?: () => void;
}) {
  const { busy, error, slowed } = joining;
  const ask = isReset ? "Choose a new password" : "Choose a password";
  // Not while an answer is on its way, which says itself where to go.
  const back = (go: () => void) => ({
    label: "Back",
    onClick: () => {
      if (!busy) {
        go();
      }
    },
  });
  if (joining.step === "phone" && joining.authenticator) {
    return (
      <AccessPage
        key="phone"
        step={phoneStep}
        title="Add a code from your phone"
        takesFocus
        footLink={back(joining.backToPassword)}
      >
        <form onSubmit={joining.takeDigits} noValidate>
          <AccessError message={error} slowed={slowed} />
          <AddAuthenticator
            authenticator={joining.authenticator}
            digits={joining.digits}
            onDigits={joining.setDigits}
            digitsRef={joining.digitsField}
          />
          <KeepSignedIn checked={joining.keep} onChange={joining.setKeep} />
          <SubmitButton busy={busy} wait={slowed.wait}>
            {end}
          </SubmitButton>
        </form>
      </AccessPage>
    );
  }
  return (
    <AccessPage
      key="password"
      step={passwordStep}
      title={welcome?.title ?? ask}
      footLink={onBack && back(onBack)}
    >
      {welcome?.text}
      <form onSubmit={joining.takePassword} noValidate>
        {welcome ? <h3 className="access-ask">{ask}</h3> : null}
        <AccessError message={error} slowed={slowed} />
        {/* For a password manager, which saves the two together. */}
        <input
          type="text"
          name="username"
          autoComplete="username"
          value={name}
          readOnly
          hidden
        />
        <PasswordField
          label={isReset ? "New password" : undefined}
          value={joining.password}
          onChange={joining.setPassword}
          inputRef={joining.passwordField}
          fresh
          autoFocus
          hint={passwordHint(joining.password)}
        />
        {isReset ? (
          <p className="access-hint">Your other devices get signed out.</p>
        ) : null}
        {endsWithPassword ? (
          <KeepSignedIn checked={joining.keep} onChange={joining.setKeep} />
        ) : null}
        <SubmitButton busy={busy} wait={slowed.wait}>
          {endsWithPassword ? end : "Next"}
        </SubmitButton>
      </form>
    </AccessPage>
  );
}
