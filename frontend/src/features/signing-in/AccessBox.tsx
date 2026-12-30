import {
  useEffect,
  useId,
  useRef,
  useState,
  type ReactNode,
  type Ref,
} from "react";

import { Brand, ThemeCycler } from "../../components/Brand";
import { UiButton } from "../../components/ui";
import { useHelp, type HelpLocation } from "../help";
import { onlyDigits } from "./digits";

type FootLink = { label: string; onClick: () => void };

/** The page every part of signing in is drawn on: the brand, one box, and a
 * line of text links under it. */
export function AccessPage({
  title,
  step,
  takesFocus = false,
  children,
  footLink,
  otherLink,
}: {
  title: string;
  /** "Step 1 of 3", on a setup page. */
  step?: string;
  /** The title takes the focus when no field did, on a page that comes after
   * another one. */
  takesFocus?: boolean;
  children: ReactNode;
  /** The text link at the left, under the box. */
  footLink?: FootLink;
  /** The one at the right, in place of Help. */
  otherLink?: FootLink;
}) {
  const { openHelp } = useHelp();
  const titleId = useId();
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    if (takesFocus && document.activeElement === document.body) {
      heading.current?.focus();
    }
  }, [takesFocus]);
  const right = otherLink ?? { label: "Help", onClick: () => openHelp() };
  useEffect(() => {
    // Whatever note was open, its title goes from the tab with it.
    const before = document.title;
    document.title = "Hatchdoor";
    return () => {
      document.title = before;
    };
  }, []);
  return (
    <main className="access-page" aria-labelledby={titleId}>
      <ThemeCycler />
      <div className="access-column">
        <Brand />
        <div className="modal-panel access-box">
          {step ? <p className="access-step">{step}</p> : null}
          <h2 id={titleId} ref={heading} tabIndex={takesFocus ? -1 : undefined}>
            {title}
          </h2>
          {children}
        </div>
        <div className="access-foot">
          {footLink ? (
            <button
              type="button"
              className="help-link"
              onClick={footLink.onClick}
            >
              {footLink.label}
            </button>
          ) : (
            <span />
          )}
          <button type="button" className="help-link" onClick={right.onClick}>
            {right.label}
          </button>
        </div>
      </div>
    </main>
  );
}

/** A text link that opens the manual at `to`. */
export function ManualLink({
  to,
  children,
}: {
  to: HelpLocation;
  children: ReactNode;
}) {
  const { openHelp } = useHelp();
  return (
    <button
      type="button"
      className="help-link"
      onClick={() => openHelp(to.page, to.heading)}
    >
      {children}
    </button>
  );
}

export function AccessError({ message }: { message: string | null }) {
  return message ? (
    <p className="access-error" role="alert">
      {message}
    </p>
  ) : null;
}

export function NameField({
  value,
  onChange,
  inputRef,
  hint,
}: {
  value: string;
  onChange: (value: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  hint?: string;
}) {
  const id = useId();
  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        Sign-in name
      </label>
      <input
        ref={inputRef}
        id={id}
        className="field-input"
        type="text"
        name="username"
        autoComplete="username"
        autoCapitalize="none"
        autoCorrect="off"
        spellCheck={false}
        autoFocus
        aria-describedby={hint ? `${id}-hint` : undefined}
        value={value}
        onChange={(event) => onChange(event.target.value)}
      />
      {hint ? (
        <p id={`${id}-hint`} className="access-hint">
          {hint}
        </p>
      ) : null}
    </div>
  );
}

export function PasswordField({
  value,
  onChange,
  inputRef,
  fresh = false,
  autoFocus = false,
  hint,
}: {
  value: string;
  onChange: (value: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  /** A password being chosen, which a password manager may offer to make. */
  fresh?: boolean;
  autoFocus?: boolean;
  hint?: string;
}) {
  const id = useId();
  const [shown, setShown] = useState(false);
  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        Password
      </label>
      <div className="access-password">
        <input
          ref={inputRef}
          id={id}
          className="field-input"
          type={shown ? "text" : "password"}
          name="password"
          autoComplete={fresh ? "new-password" : "current-password"}
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          autoFocus={autoFocus}
          aria-describedby={hint ? `${id}-hint` : undefined}
          value={value}
          onChange={(event) => onChange(event.target.value)}
        />
        <button
          type="button"
          className="help-link"
          aria-label={shown ? "Hide the password" : "Show the password"}
          onClick={() => setShown((current) => !current)}
        >
          {shown ? "Hide" : "Show"}
        </button>
      </div>
      {hint ? (
        <p id={`${id}-hint`} className="access-hint">
          {hint}
        </p>
      ) : null}
    </div>
  );
}

/** The six digits an authenticator app shows. */
export function DigitsField({
  value,
  onChange,
  inputRef,
  autoFocus = false,
}: {
  value: string;
  onChange: (value: string) => void;
  inputRef?: Ref<HTMLInputElement>;
  autoFocus?: boolean;
}) {
  const id = useId();
  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        Six digits
      </label>
      <input
        ref={inputRef}
        id={id}
        className="field-input access-digits"
        type="text"
        name="one-time-code"
        inputMode="numeric"
        autoComplete="one-time-code"
        placeholder="000000"
        autoFocus={autoFocus}
        value={value}
        onChange={(event) => onChange(onlyDigits(event.target.value))}
      />
    </div>
  );
}

export function KeepSignedIn({
  checked,
  onChange,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label className="access-tick">
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span>
        Keep me signed in on this device
        <small>For 30 days. Leave it off on a computer you share.</small>
      </span>
    </label>
  );
}

export function SubmitButton({
  busy = false,
  children,
}: {
  busy?: boolean;
  children: ReactNode;
}) {
  return (
    <UiButton
      type="submit"
      className="is-primary access-submit"
      disabled={busy}
    >
      {children}
    </UiButton>
  );
}
